//! Daemon-owned workspace file mutations and bounded undo/redo history.
//!
//! ADR-0101 gives the daemon every filesystem mutation a files-panel action
//! can request. The handlers reuse the document path's authority sequence:
//! resolve the workspace from the durable project/workspace binding, hold the
//! workspace repository lock, re-check the checkout reservation and writer
//! fence, then mutate only paths contained inside the canonical workspace
//! root. Results carry workspace-relative paths and bounded messages; no
//! absolute daemon path is ever returned.
//!
//! Undo/redo history is in-memory, keyed by `(project_id, workspace_id)`,
//! bounded to [`MAX_WORKSPACE_FILE_UNDO_DEPTH`] entries per workspace, and
//! never durable across a daemon restart. A successful mutation clears the
//! redo branch; a conflicting undo/redo refuses without corrupting either
//! stack.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use codegg_core::authorization::AuthorizationDecision;
use codegg_core::transport_auth::RequestAuthorityContext;
use codegg_core::workspace::WorkspaceId;
use codegg_protocol::core::{CoreRequest, CoreResponse};
use codegg_protocol::workspace_files::{
    WorkspaceFileIgnoreTargetDto, WorkspaceFileMutationOutcomeDto, WorkspaceFileMutationRequestDto,
    WorkspaceFileMutationResultDto, WorkspaceFileOperationDto, WorkspaceFileRedoRequestDto,
    WorkspaceFileUndoRequestDto, MAX_WORKSPACE_FILE_COMPONENT_BYTES,
    MAX_WORKSPACE_FILE_PATH_COMPONENTS, MAX_WORKSPACE_FILE_RELATIVE_PATH_BYTES,
    MAX_WORKSPACE_FILE_UNDO_DEPTH,
};

use super::checkout_mediation::CheckoutWriterSink;
use super::daemon::CoreDaemon;
use super::daemon_workspace_trash::{default_custom_layout, TrashIdentity, WorkspaceTrashAdapter};

/// One journaled operation that can be undone and redone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkspaceFileJournalEntry {
    /// A same-parent rename recorded as the original `from` and `to` paths.
    Rename { from: String, to: String },
    /// A recoverable move to the system trash with its restore identity.
    MoveToTrash {
        original: String,
        identity: TrashIdentity,
    },
}

impl WorkspaceFileJournalEntry {
    /// The wire operation this entry reverses or reapplies.
    fn operation(&self) -> WorkspaceFileOperationDto {
        match self {
            Self::Rename { from, to } => WorkspaceFileOperationDto::Rename {
                from: from.clone(),
                to: to.clone(),
            },
            Self::MoveToTrash { original, .. } => WorkspaceFileOperationDto::MoveToTrash {
                relative_path: original.clone(),
            },
        }
    }
}

/// Bounded undo/redo stacks for one workspace.
#[derive(Debug, Default)]
pub(crate) struct WorkspaceFileJournal {
    pub(crate) undo: Vec<WorkspaceFileJournalEntry>,
    pub(crate) redo: Vec<WorkspaceFileJournalEntry>,
}

impl WorkspaceFileJournal {
    fn record(&mut self, entry: WorkspaceFileJournalEntry) {
        self.redo.clear();
        push_bounded(&mut self.undo, entry);
    }

    fn clear_redo(&mut self) {
        self.redo.clear();
    }
}

/// In-memory journal map shared by the daemon's mutation handlers.
pub(crate) type WorkspaceFileJournalMap = HashMap<(String, String), WorkspaceFileJournal>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryDirection {
    Undo,
    Redo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathRefusal {
    NotFound(&'static str),
    Refused(&'static str),
}

impl PathRefusal {
    fn outcome(self) -> WorkspaceFileMutationOutcomeDto {
        match self {
            Self::NotFound(_) => WorkspaceFileMutationOutcomeDto::NotFound,
            Self::Refused(_) => WorkspaceFileMutationOutcomeDto::Refused,
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::NotFound(message) | Self::Refused(message) => message,
        }
    }
}

struct ResolvedLeaf {
    parent: PathBuf,
    leaf: PathBuf,
    exists: bool,
}

impl CoreDaemon {
    /// Handle one `WorkspaceFileMutation` request.
    pub(crate) async fn handle_workspace_file_mutation(
        &self,
        request: WorkspaceFileMutationRequestDto,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        request_id: &str,
        audit_request: &CoreRequest,
    ) -> CoreResponse {
        let operation = request.operation.clone();
        let fail = |outcome: WorkspaceFileMutationOutcomeDto, message: &'static str| {
            CoreResponse::WorkspaceFileMutationResult {
                result: WorkspaceFileMutationResultDto {
                    outcome,
                    operation: Some(operation.clone()),
                    path: None,
                    message: Some(message.to_owned()),
                    undo_available: false,
                    redo_available: false,
                },
            }
        };
        let workspace_id = match WorkspaceId::parse(&request.workspace_id) {
            Ok(id) => id,
            Err(_) => {
                return fail(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    "workspace not found",
                )
            }
        };
        let Some(workspace) = self.workspaces.resolve(&workspace_id).await else {
            return fail(
                WorkspaceFileMutationOutcomeDto::NotFound,
                "workspace not found",
            );
        };
        if self
            .verify_project_workspace(&request.project_id, &workspace_id)
            .await
            .is_err()
        {
            return fail(
                WorkspaceFileMutationOutcomeDto::NotFound,
                "project or workspace not found",
            );
        }
        let scope = WorkspaceFileScope {
            project_id: &request.project_id,
            workspace_id: workspace_id.as_str(),
        };
        let services = match self.workspace_services.acquire(&workspace_id).await {
            Ok(services) => services,
            Err(_) => {
                return fail(
                    WorkspaceFileMutationOutcomeDto::Refused,
                    "workspace services unavailable",
                )
            }
        };
        let _workspace = services
            .locks()
            .acquire_repository(&workspace.canonical_root)
            .await;
        if let Err(conflict) = self
            .recheck_checkout_reservation(
                &super::daemon::CheckoutRefusalContext {
                    authority,
                    decision: authz_decision,
                    request_id,
                    request: audit_request,
                },
                CheckoutWriterSink::WorkspaceFileMutation,
                &workspace.canonical_root,
            )
            .await
        {
            return CoreResponse::Error {
                code: conflict.code().to_string(),
                message: conflict.to_string(),
            };
        }
        let result = apply_workspace_file_operation(
            &workspace.canonical_root,
            scope,
            &operation,
            &self.workspace_file_journal,
            &self.workspace_file_trash,
        );
        CoreResponse::WorkspaceFileMutationResult { result }
    }

    /// Handle one `WorkspaceFileUndo` request.
    pub(crate) async fn handle_workspace_file_undo(
        &self,
        request: WorkspaceFileUndoRequestDto,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        request_id: &str,
        audit_request: &CoreRequest,
    ) -> CoreResponse {
        self.handle_workspace_file_history(
            &request.project_id,
            &request.workspace_id,
            HistoryDirection::Undo,
            authority,
            authz_decision,
            request_id,
            audit_request,
        )
        .await
    }

    /// Handle one `WorkspaceFileRedo` request.
    pub(crate) async fn handle_workspace_file_redo(
        &self,
        request: WorkspaceFileRedoRequestDto,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        request_id: &str,
        audit_request: &CoreRequest,
    ) -> CoreResponse {
        self.handle_workspace_file_history(
            &request.project_id,
            &request.workspace_id,
            HistoryDirection::Redo,
            authority,
            authz_decision,
            request_id,
            audit_request,
        )
        .await
    }

    async fn handle_workspace_file_history(
        &self,
        project_id: &str,
        workspace_id_raw: &str,
        direction: HistoryDirection,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        request_id: &str,
        audit_request: &CoreRequest,
    ) -> CoreResponse {
        let fail = |outcome: WorkspaceFileMutationOutcomeDto, message: &'static str| {
            CoreResponse::WorkspaceFileMutationResult {
                result: WorkspaceFileMutationResultDto {
                    outcome,
                    operation: None,
                    path: None,
                    message: Some(message.to_owned()),
                    undo_available: false,
                    redo_available: false,
                },
            }
        };
        let workspace_id = match WorkspaceId::parse(workspace_id_raw) {
            Ok(id) => id,
            Err(_) => {
                return fail(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    "workspace not found",
                )
            }
        };
        let Some(workspace) = self.workspaces.resolve(&workspace_id).await else {
            return fail(
                WorkspaceFileMutationOutcomeDto::NotFound,
                "workspace not found",
            );
        };
        if self
            .verify_project_workspace(project_id, &workspace_id)
            .await
            .is_err()
        {
            return fail(
                WorkspaceFileMutationOutcomeDto::NotFound,
                "project or workspace not found",
            );
        }
        let services = match self.workspace_services.acquire(&workspace_id).await {
            Ok(services) => services,
            Err(_) => {
                return fail(
                    WorkspaceFileMutationOutcomeDto::Refused,
                    "workspace services unavailable",
                )
            }
        };
        let _workspace = services
            .locks()
            .acquire_repository(&workspace.canonical_root)
            .await;
        if let Err(conflict) = self
            .recheck_checkout_reservation(
                &super::daemon::CheckoutRefusalContext {
                    authority,
                    decision: authz_decision,
                    request_id,
                    request: audit_request,
                },
                CheckoutWriterSink::WorkspaceFileMutation,
                &workspace.canonical_root,
            )
            .await
        {
            return CoreResponse::Error {
                code: conflict.code().to_string(),
                message: conflict.to_string(),
            };
        }
        let result = apply_history_step(
            &workspace.canonical_root,
            WorkspaceFileScope {
                project_id,
                workspace_id: workspace_id.as_str(),
            },
            direction,
            &self.workspace_file_journal,
            &self.workspace_file_trash,
        );
        CoreResponse::WorkspaceFileMutationResult { result }
    }

    /// Drop every journal entry for a workspace (workspace archive).
    pub(crate) fn clear_workspace_file_journal(&self, workspace_id: &str) {
        self.workspace_file_journal
            .lock()
            .retain(|(_, id), _| id != workspace_id);
    }

    /// Test seam: route trash moves to an isolated root instead of the user trash.
    #[doc(hidden)]
    pub fn set_workspace_file_trash_root_for_tests(&self, root: PathBuf) {
        self.workspace_file_trash
            .set_custom(root, default_custom_layout());
    }

    /// Test seam: simulate a host with no trash adapter.
    #[doc(hidden)]
    pub fn set_workspace_file_trash_unsupported_for_tests(&self) {
        self.workspace_file_trash.set_unsupported_for_tests();
    }

    /// Test seam: return the trash adapter to the host platform mode.
    #[doc(hidden)]
    pub fn clear_workspace_file_trash_for_tests(&self) {
        self.workspace_file_trash.set_platform();
    }
}

#[derive(Clone, Copy)]
struct WorkspaceFileScope<'a> {
    project_id: &'a str,
    workspace_id: &'a str,
}

fn validate_component(component: &str) -> Result<(), &'static str> {
    if component.is_empty() {
        return Err("path cannot contain an empty component");
    }
    if component == "." || component == ".." {
        return Err("path cannot contain traversal components");
    }
    if component.len() > MAX_WORKSPACE_FILE_COMPONENT_BYTES {
        return Err("path component exceeds the length limit");
    }
    if component.chars().any(|ch| ch.is_control()) {
        return Err("path cannot contain control characters");
    }
    if component.trim().is_empty() {
        return Err("path component cannot be blank");
    }
    if component.eq_ignore_ascii_case(".git") {
        return Err("path may not target .git");
    }
    Ok(())
}

fn validate_relative_path(relative_path: &str) -> Result<Vec<&str>, &'static str> {
    if relative_path.trim().is_empty() {
        return Err("path cannot be blank");
    }
    if relative_path.len() > MAX_WORKSPACE_FILE_RELATIVE_PATH_BYTES {
        return Err("path exceeds the workspace path length limit");
    }
    if relative_path.starts_with('/')
        || relative_path.contains('\\')
        || relative_path.contains('\0')
    {
        return Err("path must be workspace-relative");
    }
    let components: Vec<&str> = relative_path.split('/').collect();
    if components.len() > MAX_WORKSPACE_FILE_PATH_COMPONENTS {
        return Err("path is deeper than the workspace limit");
    }
    for component in &components {
        validate_component(component)?;
    }
    Ok(components)
}

fn validate_new_name(name: &str) -> Result<(), &'static str> {
    if name.contains('/') || name.contains('\\') {
        return Err("new name must be a single file or directory name");
    }
    validate_component(name)?;
    if name.trim() != name {
        return Err("new name cannot start or end with whitespace");
    }
    Ok(())
}

/// Resolve a validated relative path against the canonical workspace root.
///
/// Ancestor components must already exist as real directories (no symlink is
/// traversed); the leaf is inspected with `symlink_metadata` so a dangling
/// symlink counts as existing and a rename operates on the link itself
/// rather than following it.
fn resolve_leaf(root: &Path, components: &[&str]) -> Result<ResolvedLeaf, PathRefusal> {
    let canonical_root = root
        .canonicalize()
        .map_err(|_| PathRefusal::Refused("workspace root is unavailable"))?;
    let Some((leaf_name, ancestors)) = components.split_last() else {
        return Err(PathRefusal::Refused("path cannot be blank"));
    };
    let mut current = canonical_root.clone();
    for component in ancestors {
        current.push(component);
        let metadata = match std::fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(PathRefusal::NotFound("parent directory does not exist"));
            }
            Err(_) => return Err(PathRefusal::Refused("could not inspect parent directory")),
        };
        if metadata.file_type().is_symlink() {
            return Err(PathRefusal::Refused("path traverses a symbolic link"));
        }
        if !metadata.is_dir() {
            return Err(PathRefusal::Refused("parent path is not a directory"));
        }
    }
    let parent = current
        .canonicalize()
        .map_err(|_| PathRefusal::Refused("parent directory is unavailable"))?;
    if !parent.starts_with(&canonical_root) {
        return Err(PathRefusal::Refused("path escapes the workspace root"));
    }
    let leaf = parent.join(leaf_name);
    let exists = match std::fs::symlink_metadata(&leaf) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err(PathRefusal::Refused("could not inspect target path")),
    };
    Ok(ResolvedLeaf {
        parent,
        leaf,
        exists,
    })
}

fn sync_parent(parent: &Path) {
    if let Ok(directory) = std::fs::File::open(parent) {
        let _ = directory.sync_all();
    }
}

fn push_bounded(stack: &mut Vec<WorkspaceFileJournalEntry>, entry: WorkspaceFileJournalEntry) {
    stack.push(entry);
    if stack.len() > MAX_WORKSPACE_FILE_UNDO_DEPTH {
        let overflow = stack.len() - MAX_WORKSPACE_FILE_UNDO_DEPTH;
        stack.drain(0..overflow);
    }
}

fn journal_availability(
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
    project_id: &str,
    workspace_id: &str,
) -> (bool, bool) {
    let guard = journal.lock();
    match guard.get(&(project_id.to_owned(), workspace_id.to_owned())) {
        Some(entry) => (!entry.undo.is_empty(), !entry.redo.is_empty()),
        None => (false, false),
    }
}

fn result_for(
    outcome: WorkspaceFileMutationOutcomeDto,
    operation: Option<WorkspaceFileOperationDto>,
    path: Option<String>,
    message: Option<&'static str>,
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
    scope: WorkspaceFileScope<'_>,
) -> WorkspaceFileMutationResultDto {
    let (undo_available, redo_available) =
        journal_availability(journal, scope.project_id, scope.workspace_id);
    WorkspaceFileMutationResultDto {
        outcome,
        operation,
        path,
        message: message.map(str::to_owned),
        undo_available,
        redo_available,
    }
}

fn refusal_for(
    error: PathRefusal,
    operation: Option<WorkspaceFileOperationDto>,
    path: Option<String>,
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
    scope: WorkspaceFileScope<'_>,
) -> WorkspaceFileMutationResultDto {
    result_for(
        error.outcome(),
        operation,
        path,
        Some(error.message()),
        journal,
        scope,
    )
}

fn completed_for(
    operation: WorkspaceFileOperationDto,
    path: String,
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
    scope: WorkspaceFileScope<'_>,
) -> WorkspaceFileMutationResultDto {
    result_for(
        WorkspaceFileMutationOutcomeDto::Completed,
        Some(operation),
        Some(path),
        None,
        journal,
        scope,
    )
}

fn relative_with_new_name(components: &[&str], new_name: &str) -> String {
    if components.len() <= 1 {
        return new_name.to_owned();
    }
    let parent = components[..components.len() - 1].join("/");
    format!("{parent}/{new_name}")
}

const MAX_COPY_ENTRIES: usize = 4096;
const MAX_COPY_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_COPY_DEPTH: usize = 128;
const MAX_COPY_SUFFIX_ATTEMPTS: u32 = 10_000;
const MAX_IGNORE_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug)]
struct OpError {
    outcome: WorkspaceFileMutationOutcomeDto,
    message: &'static str,
    path: Option<String>,
}

impl OpError {
    fn refused(message: &'static str) -> Self {
        Self {
            outcome: WorkspaceFileMutationOutcomeDto::Refused,
            message,
            path: None,
        }
    }

    fn exists(message: &'static str) -> Self {
        Self {
            outcome: WorkspaceFileMutationOutcomeDto::AlreadyExists,
            message,
            path: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    File,
    Directory,
}

#[derive(Debug, Default)]
struct CopyBounds {
    entries: usize,
    bytes: u64,
}

fn clear_redo(
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
    scope: WorkspaceFileScope<'_>,
) {
    if let Some(entry) = journal
        .lock()
        .get_mut(&(scope.project_id.to_owned(), scope.workspace_id.to_owned()))
    {
        entry.clear_redo();
    }
}

fn copy_candidate_name(original: &str, kind: EntryKind, index: u32) -> String {
    let suffix = if index <= 1 {
        " copy".to_owned()
    } else {
        format!(" copy {index}")
    };
    match kind {
        EntryKind::Directory => format!("{original}{suffix}"),
        EntryKind::File => match original.rfind('.') {
            Some(position) if position > 0 => {
                format!(
                    "{}{}{}",
                    &original[..position],
                    suffix,
                    &original[position..]
                )
            }
            _ => format!("{original}{suffix}"),
        },
    }
}

fn free_sibling_name(parent: &Path, original: &str, kind: EntryKind) -> Result<String, OpError> {
    for index in 1..=MAX_COPY_SUFFIX_ATTEMPTS {
        let candidate = copy_candidate_name(original, kind, index);
        if candidate.len() > MAX_WORKSPACE_FILE_COMPONENT_BYTES {
            return Err(OpError::refused("copy name exceeds the length limit"));
        }
        match std::fs::symlink_metadata(parent.join(&candidate)) {
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Err(_) => return Err(OpError::refused("could not inspect the copy target")),
        }
    }
    Err(OpError::refused("could not find an available copy name"))
}

fn copy_entry_bounded(
    source: &Path,
    destination: &Path,
    depth: usize,
    bounds: &mut CopyBounds,
) -> Result<(), &'static str> {
    if depth > MAX_COPY_DEPTH {
        return Err("directory tree exceeds the depth limit");
    }
    bounds.entries += 1;
    if bounds.entries > MAX_COPY_ENTRIES {
        return Err("directory tree exceeds the entry limit");
    }
    let metadata =
        std::fs::symlink_metadata(source).map_err(|_| "could not read the source entry")?;
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        let target = std::fs::read_link(source).map_err(|_| "could not read a symbolic link")?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&target, destination)
                .map_err(|_| "could not copy a symbolic link")?;
            return Ok(());
        }
        #[cfg(not(unix))]
        {
            let _ = target;
            return Err("could not copy a symbolic link");
        }
    }
    if file_type.is_dir() {
        std::fs::create_dir(destination).map_err(|_| "could not create a directory")?;
        let entries =
            std::fs::read_dir(source).map_err(|_| "could not read the source directory")?;
        for entry in entries {
            let entry = entry.map_err(|_| "could not read the source directory")?;
            copy_entry_bounded(
                &entry.path(),
                &destination.join(entry.file_name()),
                depth + 1,
                bounds,
            )?;
        }
        return Ok(());
    }
    if file_type.is_file() {
        bounds.bytes = bounds
            .bytes
            .checked_add(metadata.len())
            .ok_or("directory tree exceeds the size limit")?;
        if bounds.bytes > MAX_COPY_TOTAL_BYTES {
            return Err("directory tree exceeds the size limit");
        }
        let mut input =
            std::fs::File::open(source).map_err(|_| "could not read the source file")?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(|_| "could not copy the file")?;
        std::io::copy(&mut input, &mut output).map_err(|_| "could not copy the file")?;
        output.sync_all().map_err(|_| "could not copy the file")?;
        let _ = std::fs::set_permissions(destination, metadata.permissions());
        return Ok(());
    }
    Err("unsupported entry type")
}

fn remove_entry_quiet(path: &Path) {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            let _ = std::fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = std::fs::remove_file(path);
        }
        Err(_) => {}
    }
}

fn staging_path(parent: &Path) -> PathBuf {
    parent.join(format!(
        ".codegg-copy-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ))
}

fn copy_staged(
    source: &Path,
    destination_parent: &Path,
    final_name: &str,
) -> Result<PathBuf, OpError> {
    let target = destination_parent.join(final_name);
    match std::fs::symlink_metadata(&target) {
        Ok(_) => {
            return Err(OpError::exists(
                "a file or directory already exists at that path",
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(OpError::refused("could not inspect target path")),
    }
    let staging = staging_path(destination_parent);
    let mut bounds = CopyBounds::default();
    if let Err(message) = copy_entry_bounded(source, &staging, 0, &mut bounds) {
        remove_entry_quiet(&staging);
        return Err(OpError::refused(message));
    }
    match std::fs::symlink_metadata(&target) {
        Ok(_) => {
            remove_entry_quiet(&staging);
            return Err(OpError::exists(
                "a file or directory already exists at that path",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            remove_entry_quiet(&staging);
            return Err(OpError::refused("could not inspect target path"));
        }
    }
    match std::fs::rename(&staging, &target) {
        Ok(()) => {
            sync_parent(destination_parent);
            Ok(target)
        }
        Err(_) => {
            remove_entry_quiet(&staging);
            Err(OpError::refused("could not copy the entry"))
        }
    }
}

fn duplicate_entry(components: &[&str], resolved: &ResolvedLeaf) -> Result<String, OpError> {
    let original = *components
        .last()
        .ok_or_else(|| OpError::refused("path cannot be blank"))?;
    let metadata = std::fs::symlink_metadata(&resolved.leaf)
        .map_err(|_| OpError::refused("could not inspect the source entry"))?;
    let kind = if metadata.file_type().is_dir() {
        EntryKind::Directory
    } else {
        EntryKind::File
    };
    let name = free_sibling_name(&resolved.parent, original, kind)?;
    copy_staged(&resolved.leaf, &resolved.parent, &name)?;
    Ok(relative_with_new_name(components, &name))
}

fn scan_tree_bounds(path: &Path, depth: usize, bounds: &mut CopyBounds) -> Result<(), OpError> {
    if depth > MAX_COPY_DEPTH {
        return Err(OpError::refused("directory tree exceeds the depth limit"));
    }
    bounds.entries += 1;
    if bounds.entries > MAX_COPY_ENTRIES {
        return Err(OpError::refused("directory tree exceeds the entry limit"));
    }
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| OpError::refused("could not inspect the entry"))?;
    if metadata.file_type().is_dir() {
        let entries = std::fs::read_dir(path)
            .map_err(|_| OpError::refused("could not read the directory"))?;
        for entry in entries {
            let entry = entry.map_err(|_| OpError::refused("could not read the directory"))?;
            scan_tree_bounds(&entry.path(), depth + 1, bounds)?;
        }
    } else if metadata.file_type().is_file() {
        bounds.bytes = bounds
            .bytes
            .checked_add(metadata.len())
            .ok_or_else(|| OpError::refused("directory tree exceeds the size limit"))?;
        if bounds.bytes > MAX_COPY_TOTAL_BYTES {
            return Err(OpError::refused("directory tree exceeds the size limit"));
        }
    }
    Ok(())
}

fn remove_tree(path: &Path) -> Result<(), OpError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| OpError::refused("could not remove the entry"))?;
    if metadata.file_type().is_dir() {
        let entries = std::fs::read_dir(path)
            .map_err(|_| OpError::refused("could not read the directory"))?;
        for entry in entries {
            let entry = entry.map_err(|_| OpError::refused("could not read the directory"))?;
            remove_tree(&entry.path())?;
        }
        std::fs::remove_dir(path).map_err(|_| OpError::refused("could not remove the directory"))
    } else {
        std::fs::remove_file(path).map_err(|_| OpError::refused("could not remove the entry"))
    }
}

fn delete_permanent(target: &Path) -> Result<(), OpError> {
    let mut bounds = CopyBounds::default();
    scan_tree_bounds(target, 0, &mut bounds)?;
    remove_tree(target)?;
    if let Some(parent) = target.parent() {
        sync_parent(parent);
    }
    Ok(())
}

fn ensure_ignore_file_writable(path: &Path) -> Result<Option<std::fs::Metadata>, OpError> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err(OpError::refused("cannot append to a symbolic link"));
            }
            if !metadata.is_file() {
                return Err(OpError::refused("ignore path is not a regular file"));
            }
            if metadata.len() > MAX_IGNORE_FILE_BYTES {
                return Err(OpError::refused("ignore file exceeds the size limit"));
            }
            Ok(Some(metadata))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(OpError::refused("could not inspect the ignore file")),
    }
}

fn append_ignore(
    root: &Path,
    relative_path: &str,
    resolved: &ResolvedLeaf,
    target: WorkspaceFileIgnoreTargetDto,
) -> Result<&'static str, OpError> {
    let metadata = std::fs::symlink_metadata(&resolved.leaf)
        .map_err(|_| OpError::refused("could not inspect the entry"))?;
    let entry = if metadata.is_dir() {
        format!("{relative_path}/")
    } else {
        relative_path.to_owned()
    };
    let (ignore_path, added_message, listed_message) = match target {
        WorkspaceFileIgnoreTargetDto::GitIgnore => (
            root.join(".gitignore"),
            "added to .gitignore",
            "already listed in .gitignore",
        ),
        WorkspaceFileIgnoreTargetDto::GitInfoExclude => {
            let common_dir = super::daemon_projects::resolve_git_common_dir(root)
                .ok_or_else(|| OpError::refused("git repository metadata is unavailable"))?;
            let info_dir = common_dir.join("info");
            match std::fs::symlink_metadata(&info_dir) {
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                Ok(_) => return Err(OpError::refused("git metadata directory is unavailable")),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::create_dir(&info_dir)
                        .map_err(|_| OpError::refused("could not create the git info directory"))?;
                }
                Err(_) => return Err(OpError::refused("git metadata directory is unavailable")),
            }
            (
                info_dir.join("exclude"),
                "added to .git/info/exclude",
                "already listed in .git/info/exclude",
            )
        }
    };
    let existing_metadata = ensure_ignore_file_writable(&ignore_path)?;
    let existing = match &existing_metadata {
        Some(_) => {
            let bytes = std::fs::read(&ignore_path)
                .map_err(|_| OpError::refused("could not read the ignore file"))?;
            if bytes.len() as u64 > MAX_IGNORE_FILE_BYTES {
                return Err(OpError::refused("ignore file exceeds the size limit"));
            }
            String::from_utf8(bytes)
                .map_err(|_| OpError::refused("ignore file is not valid UTF-8"))?
        }
        None => String::new(),
    };
    if existing.lines().any(|line| line == entry) {
        return Ok(listed_message);
    }
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(&entry);
    updated.push('\n');
    if updated.len() as u64 > MAX_IGNORE_FILE_BYTES {
        return Err(OpError::refused("ignore file exceeds the size limit"));
    }
    let parent = ignore_path
        .parent()
        .ok_or_else(|| OpError::refused("ignore path is unavailable"))?;
    let staging = parent.join(format!(
        ".codegg-ignore-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging)?;
        file.write_all(updated.as_bytes())?;
        file.sync_all()?;
        if let Some(meta) = &existing_metadata {
            let _ = std::fs::set_permissions(&staging, meta.permissions());
        }
        std::fs::rename(&staging, &ignore_path)
    })();
    if write_result.is_err() {
        remove_entry_quiet(&staging);
        return Err(OpError::refused("could not update the ignore file"));
    }
    sync_parent(parent);
    Ok(added_message)
}

fn apply_workspace_file_operation(
    root: &Path,
    scope: WorkspaceFileScope<'_>,
    operation: &WorkspaceFileOperationDto,
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
    trash: &WorkspaceTrashAdapter,
) -> WorkspaceFileMutationResultDto {
    let op_echo = || Some(operation.clone());
    match operation {
        WorkspaceFileOperationDto::CreateFile { relative_path } => {
            let components = match validate_relative_path(relative_path) {
                Ok(components) => components,
                Err(message) => {
                    // A syntactically invalid path is never echoed back,
                    // including in the operation echo.
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope);
                }
            };
            let resolved = match resolve_leaf(root, &components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(error, op_echo(), None, journal, scope);
                }
            };
            if resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::AlreadyExists,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("a file or directory already exists at that path"),
                    journal,
                    scope,
                );
            }
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&resolved.leaf)
            {
                Ok(_) => {
                    sync_parent(&resolved.parent);
                    if let Some(entry) = journal
                        .lock()
                        .get_mut(&(scope.project_id.to_owned(), scope.workspace_id.to_owned()))
                    {
                        entry.clear_redo();
                    }
                    completed_for(operation.clone(), relative_path.clone(), journal, scope)
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => result_for(
                    WorkspaceFileMutationOutcomeDto::AlreadyExists,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("a file or directory already exists at that path"),
                    journal,
                    scope,
                ),
                Err(_) => result_for(
                    WorkspaceFileMutationOutcomeDto::Refused,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("could not create the file"),
                    journal,
                    scope,
                ),
            }
        }
        WorkspaceFileOperationDto::CreateDirectory { relative_path } => {
            let components = match validate_relative_path(relative_path) {
                Ok(components) => components,
                Err(message) => {
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope)
                }
            };
            let resolved = match resolve_leaf(root, &components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(error, op_echo(), None, journal, scope);
                }
            };
            if resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::AlreadyExists,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("a file or directory already exists at that path"),
                    journal,
                    scope,
                );
            }
            match std::fs::create_dir(&resolved.leaf) {
                Ok(()) => {
                    sync_parent(&resolved.parent);
                    if let Some(entry) = journal
                        .lock()
                        .get_mut(&(scope.project_id.to_owned(), scope.workspace_id.to_owned()))
                    {
                        entry.clear_redo();
                    }
                    completed_for(operation.clone(), relative_path.clone(), journal, scope)
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => result_for(
                    WorkspaceFileMutationOutcomeDto::AlreadyExists,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("a file or directory already exists at that path"),
                    journal,
                    scope,
                ),
                Err(_) => result_for(
                    WorkspaceFileMutationOutcomeDto::Refused,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("could not create the directory"),
                    journal,
                    scope,
                ),
            }
        }
        WorkspaceFileOperationDto::Rename { from, to } => {
            let from_components = match validate_relative_path(from) {
                Ok(components) => components,
                Err(message) => {
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope)
                }
            };
            if let Err(message) = validate_new_name(to) {
                return refusal_for(
                    PathRefusal::Refused(message),
                    None,
                    Some(from.clone()),
                    journal,
                    scope,
                );
            }
            let resolved = match resolve_leaf(root, &from_components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(error, op_echo(), Some(from.clone()), journal, scope);
                }
            };
            if !resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    op_echo(),
                    Some(from.clone()),
                    Some("entry does not exist"),
                    journal,
                    scope,
                );
            }
            let original_name = from_components.last().copied().unwrap_or_default();
            if to == original_name {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::Refused,
                    op_echo(),
                    Some(from.clone()),
                    Some("name is unchanged"),
                    journal,
                    scope,
                );
            }
            let target = resolved.parent.join(to);
            match std::fs::symlink_metadata(&target) {
                Ok(_) => {
                    return result_for(
                        WorkspaceFileMutationOutcomeDto::AlreadyExists,
                        op_echo(),
                        Some(from.clone()),
                        Some("a file or directory already exists at that path"),
                        journal,
                        scope,
                    )
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    return result_for(
                        WorkspaceFileMutationOutcomeDto::Refused,
                        op_echo(),
                        Some(from.clone()),
                        Some("could not inspect target path"),
                        journal,
                        scope,
                    )
                }
            }
            match std::fs::rename(&resolved.leaf, &target) {
                Ok(()) => {
                    sync_parent(&resolved.parent);
                    let new_relative = relative_with_new_name(&from_components, to);
                    {
                        let mut guard = journal.lock();
                        let entry = guard
                            .entry((scope.project_id.to_owned(), scope.workspace_id.to_owned()))
                            .or_default();
                        entry.record(WorkspaceFileJournalEntry::Rename {
                            from: from.clone(),
                            to: new_relative.clone(),
                        });
                    }
                    completed_for(operation.clone(), new_relative, journal, scope)
                }
                Err(_) => result_for(
                    WorkspaceFileMutationOutcomeDto::Refused,
                    op_echo(),
                    Some(from.clone()),
                    Some("could not rename the entry"),
                    journal,
                    scope,
                ),
            }
        }
        WorkspaceFileOperationDto::Duplicate { from } => {
            let components = match validate_relative_path(from) {
                Ok(components) => components,
                Err(message) => {
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope)
                }
            };
            let resolved = match resolve_leaf(root, &components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(error, op_echo(), Some(from.clone()), journal, scope);
                }
            };
            if !resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    op_echo(),
                    Some(from.clone()),
                    Some("entry does not exist"),
                    journal,
                    scope,
                );
            }
            match duplicate_entry(&components, &resolved) {
                Ok(new_relative) => {
                    clear_redo(journal, scope);
                    completed_for(operation.clone(), new_relative, journal, scope)
                }
                Err(error) => result_for(
                    error.outcome,
                    op_echo(),
                    Some(error.path.unwrap_or_else(|| from.clone())),
                    Some(error.message),
                    journal,
                    scope,
                ),
            }
        }
        WorkspaceFileOperationDto::Copy {
            from,
            into_directory,
        } => {
            let from_components = match validate_relative_path(from) {
                Ok(components) => components,
                Err(message) => {
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope)
                }
            };
            let destination_components: Vec<&str> = if into_directory.is_empty() {
                Vec::new()
            } else {
                match validate_relative_path(into_directory) {
                    Ok(components) => components,
                    Err(message) => {
                        return refusal_for(
                            PathRefusal::Refused(message),
                            None,
                            None,
                            journal,
                            scope,
                        )
                    }
                }
            };
            let resolved = match resolve_leaf(root, &from_components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(error, op_echo(), Some(from.clone()), journal, scope);
                }
            };
            if !resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    op_echo(),
                    Some(from.clone()),
                    Some("entry does not exist"),
                    journal,
                    scope,
                );
            }
            let canonical_root = match root.canonicalize() {
                Ok(path) => path,
                Err(_) => {
                    return result_for(
                        WorkspaceFileMutationOutcomeDto::Refused,
                        op_echo(),
                        Some(from.clone()),
                        Some("workspace root is unavailable"),
                        journal,
                        scope,
                    )
                }
            };
            let destination_dir = if destination_components.is_empty() {
                canonical_root.clone()
            } else {
                let destination_leaf = match resolve_leaf(root, &destination_components) {
                    Ok(leaf) => leaf,
                    Err(error) => {
                        return refusal_for(
                            error,
                            op_echo(),
                            Some(into_directory.clone()),
                            journal,
                            scope,
                        );
                    }
                };
                if !destination_leaf.exists {
                    return result_for(
                        WorkspaceFileMutationOutcomeDto::NotFound,
                        op_echo(),
                        Some(into_directory.clone()),
                        Some("destination directory does not exist"),
                        journal,
                        scope,
                    );
                }
                match std::fs::symlink_metadata(&destination_leaf.leaf) {
                    Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                    Ok(_) => {
                        return result_for(
                            WorkspaceFileMutationOutcomeDto::Refused,
                            op_echo(),
                            Some(into_directory.clone()),
                            Some("destination is not a directory"),
                            journal,
                            scope,
                        )
                    }
                    Err(_) => {
                        return result_for(
                            WorkspaceFileMutationOutcomeDto::Refused,
                            op_echo(),
                            Some(into_directory.clone()),
                            Some("destination is unavailable"),
                            journal,
                            scope,
                        )
                    }
                }
                match destination_leaf.leaf.canonicalize() {
                    Ok(path) if path.starts_with(&canonical_root) => path,
                    _ => {
                        return result_for(
                            WorkspaceFileMutationOutcomeDto::Refused,
                            op_echo(),
                            Some(into_directory.clone()),
                            Some("destination escapes the workspace root"),
                            journal,
                            scope,
                        )
                    }
                }
            };
            let source_parent = from_components[..from_components.len() - 1].join("/");
            let destination_relative = destination_components.join("/");
            if source_parent == destination_relative {
                match duplicate_entry(&from_components, &resolved) {
                    Ok(new_relative) => {
                        clear_redo(journal, scope);
                        completed_for(operation.clone(), new_relative, journal, scope)
                    }
                    Err(error) => result_for(
                        error.outcome,
                        op_echo(),
                        Some(error.path.unwrap_or_else(|| from.clone())),
                        Some(error.message),
                        journal,
                        scope,
                    ),
                }
            } else {
                let source_metadata = match std::fs::symlink_metadata(&resolved.leaf) {
                    Ok(meta) => meta,
                    Err(_) => {
                        return result_for(
                            WorkspaceFileMutationOutcomeDto::Refused,
                            op_echo(),
                            Some(from.clone()),
                            Some("could not inspect the source entry"),
                            journal,
                            scope,
                        )
                    }
                };
                let source_is_dir = source_metadata.file_type().is_dir();
                if source_is_dir
                    && destination_components.len() >= from_components.len()
                    && destination_components[..from_components.len()] == from_components[..]
                {
                    return result_for(
                        WorkspaceFileMutationOutcomeDto::Refused,
                        op_echo(),
                        Some(from.clone()),
                        Some("cannot copy a directory into itself"),
                        journal,
                        scope,
                    );
                }
                let original = from_components[from_components.len() - 1];
                let target_relative = if destination_relative.is_empty() {
                    original.to_owned()
                } else {
                    format!("{destination_relative}/{original}")
                };
                match copy_staged(&resolved.leaf, &destination_dir, original) {
                    Ok(_) => {
                        clear_redo(journal, scope);
                        completed_for(operation.clone(), target_relative, journal, scope)
                    }
                    Err(error) => result_for(
                        error.outcome,
                        op_echo(),
                        Some(error.path.unwrap_or(target_relative)),
                        Some(error.message),
                        journal,
                        scope,
                    ),
                }
            }
        }
        WorkspaceFileOperationDto::MoveToTrash { relative_path } => {
            let components = match validate_relative_path(relative_path) {
                Ok(components) => components,
                Err(message) => {
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope)
                }
            };
            let resolved = match resolve_leaf(root, &components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(
                        error,
                        op_echo(),
                        Some(relative_path.clone()),
                        journal,
                        scope,
                    );
                }
            };
            if !resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("entry does not exist"),
                    journal,
                    scope,
                );
            }
            match trash.trash(&resolved.leaf) {
                Ok(identity) => {
                    {
                        let mut guard = journal.lock();
                        guard
                            .entry((scope.project_id.to_owned(), scope.workspace_id.to_owned()))
                            .or_default()
                            .record(WorkspaceFileJournalEntry::MoveToTrash {
                                original: relative_path.clone(),
                                identity,
                            });
                    }
                    completed_for(operation.clone(), relative_path.clone(), journal, scope)
                }
                Err(failure) => result_for(
                    failure.outcome,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some(failure.message),
                    journal,
                    scope,
                ),
            }
        }
        WorkspaceFileOperationDto::DeletePermanent { relative_path } => {
            let components = match validate_relative_path(relative_path) {
                Ok(components) => components,
                Err(message) => {
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope)
                }
            };
            let resolved = match resolve_leaf(root, &components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(
                        error,
                        op_echo(),
                        Some(relative_path.clone()),
                        journal,
                        scope,
                    );
                }
            };
            if !resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("entry does not exist"),
                    journal,
                    scope,
                );
            }
            match delete_permanent(&resolved.leaf) {
                Ok(()) => {
                    clear_redo(journal, scope);
                    completed_for(operation.clone(), relative_path.clone(), journal, scope)
                }
                Err(error) => result_for(
                    error.outcome,
                    op_echo(),
                    Some(error.path.unwrap_or_else(|| relative_path.clone())),
                    Some(error.message),
                    journal,
                    scope,
                ),
            }
        }
        WorkspaceFileOperationDto::AppendIgnore {
            relative_path,
            target,
        } => {
            let components = match validate_relative_path(relative_path) {
                Ok(components) => components,
                Err(message) => {
                    return refusal_for(PathRefusal::Refused(message), None, None, journal, scope)
                }
            };
            let resolved = match resolve_leaf(root, &components) {
                Ok(resolved) => resolved,
                Err(error) => {
                    return refusal_for(
                        error,
                        op_echo(),
                        Some(relative_path.clone()),
                        journal,
                        scope,
                    );
                }
            };
            if !resolved.exists {
                return result_for(
                    WorkspaceFileMutationOutcomeDto::NotFound,
                    op_echo(),
                    Some(relative_path.clone()),
                    Some("entry does not exist"),
                    journal,
                    scope,
                );
            }
            match append_ignore(root, relative_path, &resolved, *target) {
                Ok(message) => {
                    clear_redo(journal, scope);
                    result_for(
                        WorkspaceFileMutationOutcomeDto::Completed,
                        op_echo(),
                        Some(relative_path.clone()),
                        Some(message),
                        journal,
                        scope,
                    )
                }
                Err(error) => result_for(
                    error.outcome,
                    op_echo(),
                    Some(error.path.unwrap_or_else(|| relative_path.clone())),
                    Some(error.message),
                    journal,
                    scope,
                ),
            }
        }
    }
}

fn apply_history_step(
    root: &Path,
    scope: WorkspaceFileScope<'_>,
    direction: HistoryDirection,
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
    trash: &WorkspaceTrashAdapter,
) -> WorkspaceFileMutationResultDto {
    let key = (scope.project_id.to_owned(), scope.workspace_id.to_owned());
    let entry = {
        let guard = journal.lock();
        match direction {
            HistoryDirection::Undo => guard
                .get(&key)
                .and_then(|journal| journal.undo.last().cloned()),
            HistoryDirection::Redo => guard
                .get(&key)
                .and_then(|journal| journal.redo.last().cloned()),
        }
    };
    let Some(entry) = entry else {
        let (undo_available, redo_available) =
            journal_availability(journal, scope.project_id, scope.workspace_id);
        return WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Refused,
            operation: None,
            path: None,
            message: Some(
                match direction {
                    HistoryDirection::Undo => "nothing to undo",
                    HistoryDirection::Redo => "nothing to redo",
                }
                .to_owned(),
            ),
            undo_available,
            redo_available,
        };
    };
    let applied = (|| -> Result<
        (String, Option<WorkspaceFileJournalEntry>),
        (WorkspaceFileMutationOutcomeDto, &'static str),
    > {
        match &entry {
            WorkspaceFileJournalEntry::Rename { from, to } => {
                let (
                    source_relative,
                    destination_relative,
                    destination_name,
                    missing_message,
                    exists_message,
                ) = match direction {
                    HistoryDirection::Undo => (
                        to.as_str(),
                        from.as_str(),
                        from.rsplit('/').next().unwrap_or(from.as_str()),
                        "cannot undo: the entry is no longer at its renamed path",
                        "cannot undo: the original path already exists",
                    ),
                    HistoryDirection::Redo => (
                        from.as_str(),
                        to.as_str(),
                        to.rsplit('/').next().unwrap_or(to.as_str()),
                        "cannot redo: the entry is no longer at its original path",
                        "cannot redo: the renamed path already exists",
                    ),
                };
                apply_history_rename(
                    root,
                    source_relative,
                    destination_relative,
                    destination_name,
                    missing_message,
                    exists_message,
                )?;
                Ok((destination_relative.to_owned(), None))
            }
            WorkspaceFileJournalEntry::MoveToTrash { original, identity } => match direction {
                HistoryDirection::Undo => {
                    let components = validate_relative_path(original)
                        .map_err(|message| (WorkspaceFileMutationOutcomeDto::Refused, message))?;
                    let resolved = resolve_leaf(root, &components).map_err(|_| {
                        (
                            WorkspaceFileMutationOutcomeDto::Refused,
                            "cannot undo: the original directory is unavailable",
                        )
                    })?;
                    if resolved.leaf != identity.original_path {
                        return Err((
                            WorkspaceFileMutationOutcomeDto::Refused,
                            "cannot undo: the original path is outside the workspace",
                        ));
                    }
                    trash
                        .restore(identity)
                        .map_err(|failure| (failure.outcome, failure.message))?;
                    Ok((original.clone(), None))
                }
                HistoryDirection::Redo => {
                    let components = validate_relative_path(original)
                        .map_err(|message| (WorkspaceFileMutationOutcomeDto::Refused, message))?;
                    let resolved = resolve_leaf(root, &components).map_err(|_| {
                        (
                            WorkspaceFileMutationOutcomeDto::Refused,
                            "cannot redo: the original directory is unavailable",
                        )
                    })?;
                    if !resolved.exists {
                        return Err((
                            WorkspaceFileMutationOutcomeDto::Refused,
                            "cannot redo: the entry is no longer at its original path",
                        ));
                    }
                    let identity = trash
                        .trash(&resolved.leaf)
                        .map_err(|failure| (failure.outcome, failure.message))?;
                    Ok((
                        original.clone(),
                        Some(WorkspaceFileJournalEntry::MoveToTrash {
                            original: original.clone(),
                            identity,
                        }),
                    ))
                }
            },
        }
    })();
    match applied {
        Ok((path, new_entry)) => {
            let next_entry = new_entry.unwrap_or_else(|| entry.clone());
            match direction {
                HistoryDirection::Undo => {
                    if let Some(journal) = journal.lock().get_mut(&key) {
                        journal.undo.pop();
                        push_bounded(&mut journal.redo, next_entry);
                    }
                }
                HistoryDirection::Redo => {
                    if let Some(journal) = journal.lock().get_mut(&key) {
                        journal.redo.pop();
                        push_bounded(&mut journal.undo, next_entry);
                    }
                }
            }
            let (undo_available, redo_available) =
                journal_availability(journal, scope.project_id, scope.workspace_id);
            WorkspaceFileMutationResultDto {
                outcome: WorkspaceFileMutationOutcomeDto::Completed,
                operation: Some(entry.operation()),
                path: Some(path),
                message: None,
                undo_available,
                redo_available,
            }
        }
        Err((outcome, message)) => {
            let (undo_available, redo_available) =
                journal_availability(journal, scope.project_id, scope.workspace_id);
            WorkspaceFileMutationResultDto {
                outcome,
                operation: Some(entry.operation()),
                path: None,
                message: Some(message.to_owned()),
                undo_available,
                redo_available,
            }
        }
    }
}

fn apply_history_rename(
    root: &Path,
    source_relative: &str,
    destination_relative: &str,
    destination_name: &str,
    missing_message: &'static str,
    exists_message: &'static str,
) -> Result<(), (WorkspaceFileMutationOutcomeDto, &'static str)> {
    let source_components = validate_relative_path(source_relative)
        .map_err(|message| (WorkspaceFileMutationOutcomeDto::Refused, message))?;
    validate_new_name(destination_name)
        .map_err(|message| (WorkspaceFileMutationOutcomeDto::Refused, message))?;
    let destination_components = validate_relative_path(destination_relative)
        .map_err(|message| (WorkspaceFileMutationOutcomeDto::Refused, message))?;
    let source_parent = &source_components[..source_components.len() - 1];
    let destination_parent = &destination_components[..destination_components.len() - 1];
    if source_parent != destination_parent {
        return Err((
            WorkspaceFileMutationOutcomeDto::Refused,
            "entry cannot be restored across directories",
        ));
    }
    let resolved = resolve_leaf(root, &source_components)
        .map_err(|error| (error.outcome(), error.message()))?;
    if !resolved.exists {
        return Err((WorkspaceFileMutationOutcomeDto::Refused, missing_message));
    }
    let target = resolved.parent.join(destination_name);
    match std::fs::symlink_metadata(&target) {
        Ok(_) => return Err((WorkspaceFileMutationOutcomeDto::Refused, exists_message)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err((
                WorkspaceFileMutationOutcomeDto::Refused,
                "could not inspect target path",
            ))
        }
    }
    std::fs::rename(&resolved.leaf, &target).map_err(|_| {
        (
            WorkspaceFileMutationOutcomeDto::Refused,
            "could not rename the entry",
        )
    })?;
    sync_parent(&resolved.parent);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope<'a>(project_id: &'a str, workspace_id: &'a str) -> WorkspaceFileScope<'a> {
        WorkspaceFileScope {
            project_id,
            workspace_id,
        }
    }

    fn fresh_journal() -> parking_lot::Mutex<WorkspaceFileJournalMap> {
        parking_lot::Mutex::new(WorkspaceFileJournalMap::new())
    }

    fn create_file(root: &Path, name: &str) {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(name))
            .expect("create fixture file");
    }

    #[test]
    fn workspace_file_relative_path_validation_rejects_escapes() {
        assert!(validate_relative_path("src/main.rs").is_ok());
        assert!(validate_relative_path("a b.txt").is_ok());
        for bad in [
            "",
            "   ",
            "/etc/passwd",
            "a\\b.txt",
            "../outside.txt",
            "a/../b.txt",
            "./a.txt",
            "a//b.txt",
            "a/.git/config",
            "a/.GIT/config",
            "a\0b",
            "a\tb.txt",
            "\u{7f}",
        ] {
            assert!(validate_relative_path(bad).is_err(), "must reject {bad:?}");
        }
        let deep = (0..17)
            .map(|i| format!("d{i}"))
            .collect::<Vec<_>>()
            .join("/");
        assert!(validate_relative_path(&deep).is_err());
        let long = "x".repeat(MAX_WORKSPACE_FILE_COMPONENT_BYTES + 1);
        assert!(validate_relative_path(&long).is_err());
    }

    #[test]
    fn workspace_file_new_name_validation_rejects_paths_and_blanks() {
        assert!(validate_new_name("notes copy.txt").is_ok());
        assert!(validate_new_name(".gitignore").is_ok());
        for bad in [
            "",
            "   ",
            ".",
            "..",
            ".git",
            "a/b",
            "a\\b",
            " leading.txt",
            "trailing.txt ",
            "tab\tname",
        ] {
            assert!(validate_new_name(bad).is_err(), "must reject {bad:?}");
        }
        let long = "x".repeat(MAX_WORKSPACE_FILE_COMPONENT_BYTES + 1);
        assert!(validate_new_name(&long).is_err());
    }

    #[test]
    fn workspace_file_create_and_rename_keep_paths_relative() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        let file = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "notes.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(file.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(file.path.as_deref(), Some("notes.txt"));
        assert!(root.join("notes.txt").is_file());
        assert!(!file.undo_available);
        let encoded = serde_json::to_string(&file).expect("serialize result");
        assert!(
            !encoded.contains(&root.to_string_lossy().to_string()),
            "result must not carry an absolute path: {encoded}"
        );
        let duplicate = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "notes.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(
            duplicate.outcome,
            WorkspaceFileMutationOutcomeDto::AlreadyExists
        );
        let directory = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::CreateDirectory {
                relative_path: "src".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(
            directory.outcome,
            WorkspaceFileMutationOutcomeDto::Completed
        );
        assert!(root.join("src").is_dir());
        let missing_parent = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "missing/child.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(
            missing_parent.outcome,
            WorkspaceFileMutationOutcomeDto::NotFound
        );
        let renamed = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Rename {
                from: "notes.txt".to_owned(),
                to: "renamed.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(renamed.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(renamed.path.as_deref(), Some("renamed.txt"));
        assert!(renamed.undo_available);
        assert!(root.join("renamed.txt").is_file());
        assert!(!root.join("notes.txt").exists());
    }

    #[test]
    fn workspace_file_undo_redo_round_trip_refuses_conflicts_and_clears_redo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        create_file(root, "a.txt");
        let renamed = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Rename {
                from: "a.txt".to_owned(),
                to: "b.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(renamed.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        // A recreated original path refuses undo without corrupting the stack.
        create_file(root, "a.txt");
        let conflict = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(conflict.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(conflict.undo_available);
        assert!(!conflict.redo_available);
        assert!(root.join("a.txt").is_file());
        assert!(root.join("b.txt").is_file());
        std::fs::remove_file(root.join("a.txt")).expect("remove conflict");
        let undone = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(undone.path.as_deref(), Some("a.txt"));
        assert!(!undone.undo_available);
        assert!(undone.redo_available);
        assert!(root.join("a.txt").is_file());
        assert!(!root.join("b.txt").exists());
        let redone = apply_history_step(root, scope, HistoryDirection::Redo, &journal, &trash);
        assert_eq!(redone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(redone.path.as_deref(), Some("b.txt"));
        assert!(redone.undo_available);
        assert!(!redone.redo_available);
        assert!(root.join("b.txt").is_file());
        apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        // A new mutation clears the redo branch.
        let created = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "c.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(created.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert!(!created.redo_available);
        let nothing = apply_history_step(root, scope, HistoryDirection::Redo, &journal, &trash);
        assert_eq!(nothing.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(nothing.message.as_deref(), Some("nothing to redo"));
        let empty = fresh_journal();
        let none = apply_history_step(root, scope, HistoryDirection::Undo, &empty, &trash);
        assert_eq!(none.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(none.message.as_deref(), Some("nothing to undo"));
    }

    #[test]
    fn workspace_file_journal_bound_evicts_oldest_and_clears_for_archived_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        let mut current = "f0.txt".to_owned();
        create_file(root, &current);
        for index in 1..=MAX_WORKSPACE_FILE_UNDO_DEPTH + 2 {
            let next = format!("f{index}.txt");
            let renamed = apply_workspace_file_operation(
                root,
                scope,
                &WorkspaceFileOperationDto::Rename {
                    from: current.clone(),
                    to: next.clone(),
                },
                &journal,
                &trash,
            );
            assert_eq!(renamed.outcome, WorkspaceFileMutationOutcomeDto::Completed);
            current = next;
        }
        {
            let guard = journal.lock();
            let entry = guard
                .get(&("project-1".to_owned(), "workspace-1".to_owned()))
                .expect("journal entry");
            assert_eq!(entry.undo.len(), MAX_WORKSPACE_FILE_UNDO_DEPTH);
        }
        // Undo everything in the bounded stack and confirm the oldest
        // evicted step is gone.
        for _ in 0..MAX_WORKSPACE_FILE_UNDO_DEPTH {
            let undone = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
            assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        }
        let exhausted = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(exhausted.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(exhausted.message.as_deref(), Some("nothing to undo"));
        assert!(root.join("f2.txt").is_file());
    }

    #[test]
    fn workspace_file_rename_refuses_symlink_escape_and_git_and_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("workspace");
        std::fs::create_dir(&root).expect("workspace dir");
        let outside = dir.path().join("outside");
        std::fs::create_dir(&outside).expect("outside dir");
        create_file(&outside, "secret.txt");
        std::os::unix::fs::symlink(&outside, root.join("link")).expect("symlink");
        std::fs::create_dir(root.join(".git")).expect("git dir");
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        let escape = apply_workspace_file_operation(
            &root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "link/child.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(escape.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(!outside.join("child.txt").exists());
        let git = apply_workspace_file_operation(
            &root,
            scope,
            &WorkspaceFileOperationDto::Rename {
                from: ".git".to_owned(),
                to: "moved".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(git.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        let blank = apply_workspace_file_operation(
            &root,
            scope,
            &WorkspaceFileOperationDto::Rename {
                from: "a.txt".to_owned(),
                to: "   ".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(blank.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        create_file(&root, "a.txt");
        let unsupported_trash = WorkspaceTrashAdapter::platform();
        unsupported_trash.set_unsupported_for_tests();
        let unsupported = apply_workspace_file_operation(
            &root,
            scope,
            &WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "a.txt".to_owned(),
            },
            &journal,
            &unsupported_trash,
        );
        assert_eq!(
            unsupported.outcome,
            WorkspaceFileMutationOutcomeDto::Unsupported
        );
        assert!(root.join("a.txt").is_file());
    }

    use super::super::daemon_workspace_trash::TrashLayout;

    fn custom_trash(dir: &Path) -> WorkspaceTrashAdapter {
        let trash = WorkspaceTrashAdapter::platform();
        trash.set_custom(dir.join("trash"), TrashLayout::MacFlat);
        trash
    }

    fn no_staging_entries(parent: &Path) -> bool {
        std::fs::read_dir(parent)
            .expect("read parent")
            .filter_map(|entry| entry.ok())
            .all(|entry| {
                !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".codegg-copy-")
                    && !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".codegg-ignore-")
            })
    }

    #[test]
    fn workspace_file_duplicate_uses_free_suffix_naming_rules() {
        assert_eq!(
            copy_candidate_name("foo.txt", EntryKind::File, 1),
            "foo copy.txt"
        );
        assert_eq!(
            copy_candidate_name("foo.txt", EntryKind::File, 2),
            "foo copy 2.txt"
        );
        assert_eq!(copy_candidate_name(".env", EntryKind::File, 1), ".env copy");
        assert_eq!(
            copy_candidate_name(".config.json", EntryKind::File, 1),
            ".config copy.json"
        );
        assert_eq!(
            copy_candidate_name("dir", EntryKind::Directory, 1),
            "dir copy"
        );
        assert_eq!(
            copy_candidate_name("dir", EntryKind::Directory, 3),
            "dir copy 3"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        std::fs::write(root.join("foo.txt"), "hello").expect("seed foo");
        std::fs::create_dir(root.join("src")).expect("seed src");
        std::fs::write(root.join("src/lib.rs"), "lib").expect("seed lib");
        let first = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Duplicate {
                from: "foo.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(first.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(first.path.as_deref(), Some("foo copy.txt"));
        assert_eq!(
            std::fs::read_to_string(root.join("foo copy.txt")).expect("copy content"),
            "hello"
        );
        let second = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Duplicate {
                from: "foo.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(second.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(second.path.as_deref(), Some("foo copy 2.txt"));
        let copied_dir = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Duplicate {
                from: "src".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(
            copied_dir.outcome,
            WorkspaceFileMutationOutcomeDto::Completed
        );
        assert_eq!(copied_dir.path.as_deref(), Some("src copy"));
        assert_eq!(
            std::fs::read_to_string(root.join("src copy/lib.rs")).expect("copied nested file"),
            "lib"
        );
        assert!(!copied_dir.undo_available);
        let missing = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Duplicate {
                from: "nope.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(missing.outcome, WorkspaceFileMutationOutcomeDto::NotFound);
        let git = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Duplicate {
                from: ".git".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(git.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(no_staging_entries(root));
    }

    #[test]
    fn workspace_file_copy_same_parent_duplicates_and_cross_dir_refuses_collision() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        std::fs::write(root.join("a.txt"), "source").expect("seed a");
        std::fs::create_dir(root.join("dest")).expect("seed dest");
        std::fs::create_dir(root.join("src")).expect("seed src");
        let same = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Copy {
                from: "a.txt".to_owned(),
                into_directory: String::new(),
            },
            &journal,
            &trash,
        );
        assert_eq!(same.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(same.path.as_deref(), Some("a copy.txt"));
        assert!(root.join("a copy.txt").is_file());
        assert!(matches!(
            same.operation,
            Some(WorkspaceFileOperationDto::Copy { .. })
        ));
        let cross = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Copy {
                from: "a.txt".to_owned(),
                into_directory: "dest".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(cross.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(cross.path.as_deref(), Some("dest/a.txt"));
        assert_eq!(
            std::fs::read_to_string(root.join("dest/a.txt")).expect("copied"),
            "source"
        );
        std::fs::write(root.join("dest/a.txt"), "existing").expect("replace dest fixture");
        let collision = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Copy {
                from: "a.txt".to_owned(),
                into_directory: "dest".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(
            collision.outcome,
            WorkspaceFileMutationOutcomeDto::AlreadyExists
        );
        assert_eq!(collision.path.as_deref(), Some("dest/a.txt"));
        assert_eq!(
            std::fs::read_to_string(root.join("dest/a.txt")).expect("collision kept"),
            "existing"
        );
        let missing_dir = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Copy {
                from: "a.txt".to_owned(),
                into_directory: "missing".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(
            missing_dir.outcome,
            WorkspaceFileMutationOutcomeDto::NotFound
        );
        let into_self = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Copy {
                from: "src".to_owned(),
                into_directory: "src".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(into_self.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(!root.join("src/src").exists());
        let absolute = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Copy {
                from: "a.txt".to_owned(),
                into_directory: "/tmp".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(absolute.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(absolute.path.is_none());
        assert!(no_staging_entries(root));
    }

    #[test]
    fn workspace_file_copy_bounds_depth_cleans_staging_and_links_are_not_followed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        let mut deep = root.join("deep");
        std::fs::create_dir(&deep).expect("deep root");
        for _ in 0..=MAX_COPY_DEPTH + 1 {
            deep = deep.join("d");
            std::fs::create_dir(&deep).expect("deep level");
        }
        let too_deep = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Duplicate {
                from: "deep".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(too_deep.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            too_deep.message.as_deref(),
            Some("directory tree exceeds the depth limit")
        );
        assert!(root.join("deep").is_dir());
        assert!(no_staging_entries(root));

        let outside = dir.path().join("outside");
        std::fs::create_dir(&outside).expect("outside");
        std::fs::write(outside.join("secret.txt"), "secret").expect("outside file");
        std::fs::create_dir(root.join("tree")).expect("tree");
        std::fs::write(root.join("tree/file.txt"), "value").expect("tree file");
        std::os::unix::fs::symlink(&outside, root.join("tree/link")).expect("symlink");
        let copied = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Duplicate {
                from: "tree".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(copied.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(copied.path.as_deref(), Some("tree copy"));
        let copied_link = std::fs::symlink_metadata(root.join("tree copy/link")).expect("link");
        assert!(copied_link.file_type().is_symlink());
        assert_eq!(
            std::fs::read_link(root.join("tree copy/link")).expect("link target"),
            outside
        );
        assert_eq!(
            std::fs::read_to_string(root.join("tree copy/file.txt")).expect("tree copy file"),
            "value"
        );
    }

    #[test]
    fn workspace_file_trash_undo_redo_conflicts_and_permanent_delete_history() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = custom_trash(root.parent().expect("temp root"));
        let scope = scope("project-1", "workspace-1");
        std::fs::write(root.join("gone.txt"), "payload").expect("seed gone");
        let move_result = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "gone.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(
            move_result.outcome,
            WorkspaceFileMutationOutcomeDto::Completed
        );
        assert_eq!(move_result.path.as_deref(), Some("gone.txt"));
        assert!(move_result.undo_available);
        assert!(!root.join("gone.txt").exists());
        let trash_root = root.parent().expect("temp root").join("trash");
        assert!(trash_root.join("gone.txt").is_file());
        let encoded = serde_json::to_string(&move_result).expect("serialize trash result");
        assert!(
            !encoded.contains(root.to_string_lossy().as_ref())
                && !encoded.contains(trash_root.to_string_lossy().as_ref()),
            "trash result must not disclose absolute paths: {encoded}"
        );

        let undone = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(undone.path.as_deref(), Some("gone.txt"));
        assert!(undone.redo_available);
        assert_eq!(
            std::fs::read_to_string(root.join("gone.txt")).expect("restored"),
            "payload"
        );
        assert!(!trash_root.join("gone.txt").exists());

        let redone = apply_history_step(root, scope, HistoryDirection::Redo, &journal, &trash);
        assert_eq!(redone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(redone.path.as_deref(), Some("gone.txt"));
        assert!(redone.undo_available);
        assert!(!root.join("gone.txt").exists());
        assert!(trash_root.join("gone.txt").is_file());

        std::fs::write(root.join("gone.txt"), "conflict").expect("seed conflict");
        let occupied = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(occupied.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            occupied.message.as_deref(),
            Some("cannot undo: the original path already exists")
        );
        assert!(occupied.undo_available);
        assert!(!occupied.redo_available);
        std::fs::remove_file(root.join("gone.txt")).expect("clear conflict");

        let undone = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(undone.path.as_deref(), Some("gone.txt"));
        assert_eq!(
            std::fs::read_to_string(root.join("gone.txt")).expect("restored again"),
            "payload"
        );
        assert!(!trash_root.join("gone.txt").exists());
        let redone = apply_history_step(root, scope, HistoryDirection::Redo, &journal, &trash);
        assert_eq!(redone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert!(trash_root.join("gone.txt").is_file());
        std::fs::remove_file(trash_root.join("gone.txt")).expect("external trash removal");
        let missing = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(missing.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            missing.message.as_deref(),
            Some("cannot undo: the trashed entry is no longer in the trash")
        );
        assert!(missing.undo_available);
        assert!(!root.join("gone.txt").exists());
    }

    #[test]
    fn workspace_file_delete_permanent_removes_tree_without_history() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        let outside = dir.path().join("outside");
        std::fs::create_dir(&outside).expect("outside");
        std::fs::write(outside.join("secret.txt"), "secret").expect("secret");
        std::fs::create_dir(root.join(".git")).expect("git dir");
        std::fs::write(root.join("perm.txt"), "gone").expect("perm");
        std::fs::create_dir(root.join("tree")).expect("tree");
        std::fs::write(root.join("tree/inner.txt"), "inner").expect("inner");
        std::os::unix::fs::symlink(&outside, root.join("tree/link")).expect("tree link");
        std::os::unix::fs::symlink(&outside, root.join("link")).expect("root link");

        let removed = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "perm.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(removed.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(removed.path.as_deref(), Some("perm.txt"));
        assert!(!removed.undo_available);
        assert!(!removed.redo_available);
        assert!(!root.join("perm.txt").exists());
        let none = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(none.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(none.message.as_deref(), Some("nothing to undo"));

        // Permanent delete clears a pending redo branch.
        std::fs::write(root.join("a.txt"), "a").expect("seed a");
        let renamed = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::Rename {
                from: "a.txt".to_owned(),
                to: "b.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(renamed.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        let undone = apply_history_step(root, scope, HistoryDirection::Undo, &journal, &trash);
        assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert!(undone.redo_available);
        let clear = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "a.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(clear.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert!(!clear.redo_available);
        let cleared = apply_history_step(root, scope, HistoryDirection::Redo, &journal, &trash);
        assert_eq!(cleared.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(cleared.message.as_deref(), Some("nothing to redo"));

        let tree = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "tree".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(tree.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert!(!root.join("tree").exists());
        assert!(outside.join("secret.txt").is_file());
        let link = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "link".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(link.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert!(outside.join("secret.txt").is_file());
        let git = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: ".git".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(git.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(root.join(".git").is_dir());
        let traversal = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "../outside/secret.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(traversal.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(outside.join("secret.txt").is_file());
        let missing = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "missing.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(missing.outcome, WorkspaceFileMutationOutcomeDto::NotFound);
        // Deleting through a symlink directory refuses and leaves the link.
        std::os::unix::fs::symlink(&outside, root.join("escape")).expect("escape link");
        let escape = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "escape/secret.txt".to_owned(),
            },
            &journal,
            &trash,
        );
        assert_eq!(escape.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(outside.join("secret.txt").is_file());
    }

    #[test]
    fn workspace_file_append_ignore_rules_for_gitignore_and_exclude() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        std::fs::create_dir(root.join("docs")).expect("docs");
        std::fs::write(root.join("docs/file.txt"), "x").expect("docs file");
        std::fs::write(root.join("note.txt"), "x").expect("note");
        let append = |relative_path: &str, target: WorkspaceFileIgnoreTargetDto| {
            apply_workspace_file_operation(
                root,
                scope,
                &WorkspaceFileOperationDto::AppendIgnore {
                    relative_path: relative_path.to_owned(),
                    target,
                },
                &journal,
                &trash,
            )
        };
        let first = append("docs/file.txt", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(first.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(first.message.as_deref(), Some("added to .gitignore"));
        assert_eq!(first.path.as_deref(), Some("docs/file.txt"));
        assert_eq!(
            std::fs::read_to_string(root.join(".gitignore")).expect("gitignore"),
            "docs/file.txt\n"
        );
        let listed = append("docs/file.txt", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(
            listed.message.as_deref(),
            Some("already listed in .gitignore")
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".gitignore")).expect("gitignore dedupe"),
            "docs/file.txt\n"
        );
        let directory = append("docs", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(
            directory.outcome,
            WorkspaceFileMutationOutcomeDto::Completed
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".gitignore")).expect("dir entry"),
            "docs/file.txt\ndocs/\n"
        );
        std::fs::write(root.join(".gitignore"), "existing").expect("no trailing newline");
        let appended = append("note.txt", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(appended.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(
            std::fs::read_to_string(root.join(".gitignore")).expect("newline fixed"),
            "existing\nnote.txt\n"
        );
        assert!(no_staging_entries(root));

        std::fs::write(root.join(".gitignore"), [0xff_u8, 0xfe]).expect("invalid utf8");
        let invalid = append("note.txt", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(invalid.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            invalid.message.as_deref(),
            Some("ignore file is not valid UTF-8")
        );

        let outside = dir.path().join("outside-ignore");
        std::fs::write(&outside, "outside").expect("outside ignore");
        std::fs::remove_file(root.join(".gitignore")).expect("clear invalid");
        std::os::unix::fs::symlink(&outside, root.join(".gitignore")).expect("ignore symlink");
        let symlink = append("note.txt", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(symlink.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            symlink.message.as_deref(),
            Some("cannot append to a symbolic link")
        );
        assert_eq!(
            std::fs::read_to_string(&outside).expect("outside unchanged"),
            "outside"
        );
        std::fs::remove_file(root.join(".gitignore")).expect("remove symlink");
        std::fs::create_dir(root.join(".gitignore")).expect("dir ignore");
        let not_file = append("note.txt", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(not_file.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            not_file.message.as_deref(),
            Some("ignore path is not a regular file")
        );
        std::fs::remove_dir(root.join(".gitignore")).expect("remove dir ignore");

        let missing = append("missing.txt", WorkspaceFileIgnoreTargetDto::GitIgnore);
        assert_eq!(missing.outcome, WorkspaceFileMutationOutcomeDto::NotFound);
        let traversal = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "../escape".to_owned(),
                target: WorkspaceFileIgnoreTargetDto::GitIgnore,
            },
            &journal,
            &trash,
        );
        assert_eq!(traversal.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(traversal.path.is_none());

        let no_repo = append("note.txt", WorkspaceFileIgnoreTargetDto::GitInfoExclude);
        assert_eq!(no_repo.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(
            no_repo.message.as_deref(),
            Some("git repository metadata is unavailable")
        );
        std::fs::create_dir(root.join(".git")).expect("git dir");
        let excluded = append("note.txt", WorkspaceFileIgnoreTargetDto::GitInfoExclude);
        assert_eq!(excluded.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(
            excluded.message.as_deref(),
            Some("added to .git/info/exclude")
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".git/info/exclude")).expect("exclude"),
            "note.txt\n"
        );
        let excluded_again = append("note.txt", WorkspaceFileIgnoreTargetDto::GitInfoExclude);
        assert_eq!(
            excluded_again.message.as_deref(),
            Some("already listed in .git/info/exclude")
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".git/info/exclude")).expect("exclude dedupe"),
            "note.txt\n"
        );
    }

    #[test]
    fn workspace_file_append_ignore_resolves_linked_worktree_common_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path();
        let workspace = base.join("worktree");
        let worktree_git = base.join("worktree_git");
        let common_git = base.join("common_git");
        std::fs::create_dir(&workspace).expect("workspace");
        std::fs::create_dir(&worktree_git).expect("worktree git dir");
        std::fs::create_dir(&common_git).expect("common git dir");
        std::fs::write(worktree_git.join("commondir"), "../common_git\n").expect("commondir");
        let pointer = std::fs::canonicalize(&worktree_git).expect("canonical worktree git");
        std::fs::write(
            workspace.join(".git"),
            format!("gitdir: {}\n", pointer.display()),
        )
        .expect("git pointer");
        std::fs::create_dir(workspace.join("src")).expect("src");
        let journal = fresh_journal();
        let trash = WorkspaceTrashAdapter::platform();
        let scope = scope("project-1", "workspace-1");
        let result = apply_workspace_file_operation(
            &workspace,
            scope,
            &WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "src".to_owned(),
                target: WorkspaceFileIgnoreTargetDto::GitInfoExclude,
            },
            &journal,
            &trash,
        );
        assert_eq!(result.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(
            result.message.as_deref(),
            Some("added to .git/info/exclude")
        );
        assert_eq!(
            std::fs::read_to_string(common_git.join("info/exclude")).expect("common exclude"),
            "src/\n"
        );
        assert!(!worktree_git.join("info/exclude").exists());
    }
}
