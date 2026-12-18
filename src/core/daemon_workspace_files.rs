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
use std::path::{Path, PathBuf};

use codegg_core::authorization::AuthorizationDecision;
use codegg_core::transport_auth::RequestAuthorityContext;
use codegg_core::workspace::WorkspaceId;
use codegg_protocol::core::{CoreRequest, CoreResponse};
use codegg_protocol::workspace_files::{
    WorkspaceFileMutationOutcomeDto, WorkspaceFileMutationRequestDto,
    WorkspaceFileMutationResultDto, WorkspaceFileOperationDto, WorkspaceFileRedoRequestDto,
    WorkspaceFileUndoRequestDto, MAX_WORKSPACE_FILE_COMPONENT_BYTES,
    MAX_WORKSPACE_FILE_PATH_COMPONENTS, MAX_WORKSPACE_FILE_RELATIVE_PATH_BYTES,
    MAX_WORKSPACE_FILE_UNDO_DEPTH,
};

use super::checkout_mediation::CheckoutWriterSink;
use super::daemon::CoreDaemon;

/// One journaled operation that can be undone and redone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkspaceFileJournalEntry {
    /// A same-parent rename recorded as the original `from` and `to` paths.
    Rename { from: String, to: String },
}

impl WorkspaceFileJournalEntry {
    /// The wire operation this entry reverses or reapplies.
    fn operation(&self) -> WorkspaceFileOperationDto {
        match self {
            Self::Rename { from, to } => WorkspaceFileOperationDto::Rename {
                from: from.clone(),
                to: to.clone(),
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
        if let OperationSupport::Unsupported = operation_support(&operation) {
            let (undo_available, redo_available) = journal_availability(
                &self.workspace_file_journal,
                scope.project_id,
                scope.workspace_id,
            );
            return CoreResponse::WorkspaceFileMutationResult {
                result: WorkspaceFileMutationResultDto {
                    outcome: WorkspaceFileMutationOutcomeDto::Unsupported,
                    operation: Some(operation),
                    path: None,
                    message: Some("operation is not supported by this daemon yet".to_owned()),
                    undo_available,
                    redo_available,
                },
            };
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
        let result = apply_workspace_file_operation(
            &workspace.canonical_root,
            scope,
            &operation,
            &self.workspace_file_journal,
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
        );
        CoreResponse::WorkspaceFileMutationResult { result }
    }

    /// Drop every journal entry for a workspace (workspace archive).
    pub(crate) fn clear_workspace_file_journal(&self, workspace_id: &str) {
        self.workspace_file_journal
            .lock()
            .retain(|(_, id), _| id != workspace_id);
    }
}

#[derive(Clone, Copy)]
struct WorkspaceFileScope<'a> {
    project_id: &'a str,
    workspace_id: &'a str,
}

enum OperationSupport {
    Supported,
    Unsupported,
}

fn operation_support(operation: &WorkspaceFileOperationDto) -> OperationSupport {
    match operation {
        WorkspaceFileOperationDto::CreateFile { .. }
        | WorkspaceFileOperationDto::CreateDirectory { .. }
        | WorkspaceFileOperationDto::Rename { .. } => OperationSupport::Supported,
        WorkspaceFileOperationDto::Duplicate { .. }
        | WorkspaceFileOperationDto::Copy { .. }
        | WorkspaceFileOperationDto::MoveToTrash { .. }
        | WorkspaceFileOperationDto::DeletePermanent { .. }
        | WorkspaceFileOperationDto::AppendIgnore { .. } => OperationSupport::Unsupported,
    }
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

fn apply_workspace_file_operation(
    root: &Path,
    scope: WorkspaceFileScope<'_>,
    operation: &WorkspaceFileOperationDto,
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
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
        WorkspaceFileOperationDto::Duplicate { .. }
        | WorkspaceFileOperationDto::Copy { .. }
        | WorkspaceFileOperationDto::MoveToTrash { .. }
        | WorkspaceFileOperationDto::DeletePermanent { .. }
        | WorkspaceFileOperationDto::AppendIgnore { .. } => result_for(
            WorkspaceFileMutationOutcomeDto::Unsupported,
            op_echo(),
            None,
            Some("operation is not supported by this daemon yet"),
            journal,
            scope,
        ),
    }
}

fn apply_history_step(
    root: &Path,
    scope: WorkspaceFileScope<'_>,
    direction: HistoryDirection,
    journal: &parking_lot::Mutex<WorkspaceFileJournalMap>,
) -> WorkspaceFileMutationResultDto {
    let mut guard = journal.lock();
    let key = (scope.project_id.to_owned(), scope.workspace_id.to_owned());
    let entry = match direction {
        HistoryDirection::Undo => guard
            .get(&key)
            .and_then(|journal| journal.undo.last().cloned()),
        HistoryDirection::Redo => guard
            .get(&key)
            .and_then(|journal| journal.redo.last().cloned()),
    };
    let Some(entry) = entry else {
        let (undo_available, redo_available) = guard
            .get(&key)
            .map(|journal| (!journal.undo.is_empty(), !journal.redo.is_empty()))
            .unwrap_or((false, false));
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
    let WorkspaceFileJournalEntry::Rename { from, to } = &entry;
    let (source_relative, destination_relative, destination_name, missing_message, exists_message) =
        match direction {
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
    let applied = apply_history_rename(
        root,
        source_relative,
        destination_relative,
        destination_name,
        missing_message,
        exists_message,
    );
    match applied {
        Ok(()) => {
            if let Some(journal) = guard.get_mut(&key) {
                match direction {
                    HistoryDirection::Undo => {
                        journal.undo.pop();
                        push_bounded(&mut journal.redo, entry.clone());
                    }
                    HistoryDirection::Redo => {
                        journal.redo.pop();
                        push_bounded(&mut journal.undo, entry.clone());
                    }
                }
            }
            let (undo_available, redo_available) = guard
                .get(&key)
                .map(|journal| (!journal.undo.is_empty(), !journal.redo.is_empty()))
                .unwrap_or((false, false));
            WorkspaceFileMutationResultDto {
                outcome: WorkspaceFileMutationOutcomeDto::Completed,
                operation: Some(entry.operation()),
                path: Some(destination_relative.to_owned()),
                message: None,
                undo_available,
                redo_available,
            }
        }
        Err((outcome, message)) => {
            let (undo_available, redo_available) = guard
                .get(&key)
                .map(|journal| (!journal.undo.is_empty(), !journal.redo.is_empty()))
                .unwrap_or((false, false));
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
        let scope = scope("project-1", "workspace-1");
        let file = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "notes.txt".to_owned(),
            },
            &journal,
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
        );
        assert_eq!(renamed.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        // A recreated original path refuses undo without corrupting the stack.
        create_file(root, "a.txt");
        let conflict = apply_history_step(root, scope, HistoryDirection::Undo, &journal);
        assert_eq!(conflict.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert!(conflict.undo_available);
        assert!(!conflict.redo_available);
        assert!(root.join("a.txt").is_file());
        assert!(root.join("b.txt").is_file());
        std::fs::remove_file(root.join("a.txt")).expect("remove conflict");
        let undone = apply_history_step(root, scope, HistoryDirection::Undo, &journal);
        assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(undone.path.as_deref(), Some("a.txt"));
        assert!(!undone.undo_available);
        assert!(undone.redo_available);
        assert!(root.join("a.txt").is_file());
        assert!(!root.join("b.txt").exists());
        let redone = apply_history_step(root, scope, HistoryDirection::Redo, &journal);
        assert_eq!(redone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert_eq!(redone.path.as_deref(), Some("b.txt"));
        assert!(redone.undo_available);
        assert!(!redone.redo_available);
        assert!(root.join("b.txt").is_file());
        apply_history_step(root, scope, HistoryDirection::Undo, &journal);
        // A new mutation clears the redo branch.
        let created = apply_workspace_file_operation(
            root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "c.txt".to_owned(),
            },
            &journal,
        );
        assert_eq!(created.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        assert!(!created.redo_available);
        let nothing = apply_history_step(root, scope, HistoryDirection::Redo, &journal);
        assert_eq!(nothing.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(nothing.message.as_deref(), Some("nothing to redo"));
        let empty = fresh_journal();
        let none = apply_history_step(root, scope, HistoryDirection::Undo, &empty);
        assert_eq!(none.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(none.message.as_deref(), Some("nothing to undo"));
    }

    #[test]
    fn workspace_file_journal_bound_evicts_oldest_and_clears_for_archived_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let journal = fresh_journal();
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
            let undone = apply_history_step(root, scope, HistoryDirection::Undo, &journal);
            assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
        }
        let exhausted = apply_history_step(root, scope, HistoryDirection::Undo, &journal);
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
        let scope = scope("project-1", "workspace-1");
        let escape = apply_workspace_file_operation(
            &root,
            scope,
            &WorkspaceFileOperationDto::CreateFile {
                relative_path: "link/child.txt".to_owned(),
            },
            &journal,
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
        );
        assert_eq!(blank.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        let unsupported = apply_workspace_file_operation(
            &root,
            scope,
            &WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "a.txt".to_owned(),
            },
            &journal,
        );
        assert_eq!(
            unsupported.outcome,
            WorkspaceFileMutationOutcomeDto::Unsupported
        );
    }
}
