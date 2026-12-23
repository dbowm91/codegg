//! File-tree commands.
//!
//! Every entry point resolves authority from the active project tab through
//! `project_execution_context()` and issues a daemon-owned
//! `WorkspaceDirectoryList` request. The TUI never walks its own filesystem:
//! only daemon-origin metadata keyed to the echoed workspace identity and the
//! existing generation/root/request fencing is displayed. There is no local
//! `read_dir` fallback, including in standalone mode.
//!
//! Opening a listed entry goes through [`crate::commands::editor::open_editor`],
//! the only path that attaches a document. [`handle_panel_key`] owns the tree
//! keymap; `l`/`h` peek in place and slide the scope only at the listing
//! window's edge.

use std::path::PathBuf;

use crate::app::state::dialog::{PendingWorkspaceFileDelete, WorkspaceFileDeleteKind};
use crate::app::state::file_tree::{
    parent_path, FileMutationHistoryDirection, InlineEditKind, PeekStep, PeekUp, TreePanelMode,
};
use crate::app::App;
use crate::file_tree::TreeNodeKind;
use crate::task_lifecycle::TuiTaskKind;
use codegg_protocol::workspace_files::{
    WorkspaceFileIgnoreTargetDto, WorkspaceFileMutationOutcomeDto, WorkspaceFileMutationRequestDto,
    WorkspaceFileMutationResultDto, WorkspaceFileOperationDto, WorkspaceFileRedoRequestDto,
    WorkspaceFileUndoRequestDto,
};

use super::editor::open_editor;

/// Show or hide the tree pane, rebuilding it when it becomes visible. Hiding
/// keeps the last listing so re-showing is instant; only an explicit refresh
/// re-requests.
pub fn toggle_tree(app: &mut App) {
    let visible = !app.file_tree_state.visible;
    app.file_tree_state.visible = visible;
    app.ui_state.tree_focused = visible;
    // Focus moved: a prefix armed over the buffer disarms with its surface.
    app.editor_state.disarm_prefix();
    if !visible {
        app.file_tree_state.selected = None;
        app.file_tree_state.cancel_inline_edit();
        return;
    }
    crate::commands::workspace_changes::refresh(app);
    if app.file_tree_state.rows().is_empty() {
        rebuild(app);
    }
}

/// Request the daemon-owned directory listing under single-flight admission.
///
/// At most one round-trip is in flight; newer rebuilds coalesce into one
/// latest pending intent until it completes. The request carries the tab's
/// project/workspace binding and the response must echo the daemon's
/// workspace identity. The newest request shows `Waiting` while the prior
/// one drains.
pub fn rebuild(app: &mut App) {
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot list files: {error}"));
            return;
        }
    };
    // The local `workspace_root` is fencing state only, never walked or authoritative.
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state
            .toasts
            .warning("Cannot list files: the selected project has no canonical checkout binding.");
        return;
    };
    let root = context.workspace_root.clone();
    let tab_id = app.active_tab_id().map(|id| id.to_string());
    let (generation, request_id) = app.file_tree_state.begin_rebuild(root.clone());

    // No command channel means nowhere to report back; fail explicitly, never block or stay Loading.
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.file_tree_state.apply_error(
            generation,
            request_id,
            &root,
            "file-tree refresh requires a running command channel; retry when the event loop is up"
                .to_string(),
        );
        app.file_tree_state.cancel_in_flight();
        app.file_tree_coordinator.clear_pending();
        return;
    };

    // No core client means no daemon to ask; never fall back to local filesystem entries.
    let Some(core_client) = app.core_client.clone() else {
        app.file_tree_state.apply_error(
            generation,
            request_id,
            &root,
            "file-tree refresh requires an attached core client; directory listing is daemon-owned and has no local fallback".to_string(),
        );
        app.file_tree_state.cancel_in_flight();
        app.file_tree_coordinator.clear_pending();
        return;
    };

    let request = crate::file_tree_coordinator::ScanRequest {
        generation,
        request_id,
        root: root.clone(),
        tab_id: tab_id.clone(),
        project_id: project_id.clone(),
        workspace_id: workspace_id.clone(),
    };
    match app.file_tree_coordinator.try_admit(request) {
        crate::file_tree_coordinator::Admit::Run => {
            // No active request: reap finished workers, then issue exactly one.
            app.task_registry.reap_finished();
            // Read after `begin_rebuild`, which normalizes the root history.
            let prefix = app.file_tree_state.root_prefix().to_string();
            spawn_listing(
                app,
                tx,
                core_client,
                generation,
                request_id,
                root,
                prefix,
                tab_id,
                project_id,
                workspace_id,
            );
        }
        crate::file_tree_coordinator::Admit::Queued => {
            // Active request: coalesce as pending without aborting the active waiter; report Waiting.
            app.file_tree_state.status = crate::app::state::file_tree::FileTreeStatus::Waiting;
            tracing::debug!("{}", app.file_tree_coordinator.diagnostics());
        }
    }
}

/// Issue one daemon listing round-trip for an admitted request.
///
/// Tracks round-trip entry/exit for instrumentation only; admission state is
/// cleared on the event loop when completion arrives, never on waiter abort.
#[allow(clippy::too_many_arguments)]
fn spawn_listing(
    app: &mut App,
    tx: tokio::sync::mpsc::Sender<crate::app::TuiCommand>,
    core_client: std::sync::Arc<dyn codegg::core::CoreClient>,
    generation: u64,
    request_id: u64,
    root: std::path::PathBuf,
    prefix: String,
    tab_id: Option<String>,
    project_id: String,
    workspace_id: String,
) {
    let coordinator = app.file_tree_coordinator.clone();
    crate::async_cmd::spawn_scoped_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::FileTree,
        "file_tree_listing",
        tab_id,
        None,
        None,
        async move {
            // Released on return and panic unwind; never logs paths or entry names.
            let _running = coordinator.track_enter();
            // Scope travels with the request and is echoed back; there is no client-side filter.
            let request = codegg::core::new_request(
                format!("file-tree-{request_id}"),
                codegg::protocol::core::CoreRequest::WorkspaceDirectoryList {
                    request: codegg_protocol::document::WorkspaceDirectoryListRequestDto {
                        project_id,
                        workspace_id: workspace_id.clone(),
                        prefix,
                    },
                },
            );
            match core_client.request(request).await {
                Ok(codegg::protocol::core::CoreResponse::WorkspaceDirectoryList { result }) => {
                    if result.workspace_id != workspace_id {
                        // Wrong scope in the answer (stale worker or confused deputy): discard loudly.
                        return Some(crate::TuiCommand::FileTreeFailed {
                            request_id,
                            generation,
                            root,
                            message: "daemon directory listing answered for a different workspace; discarded without rendering".to_string(),
                        });
                    }
                    Some(crate::TuiCommand::FileTreeListed {
                        request_id,
                        generation,
                        root,
                        listing: listing_from_daemon(&result),
                    })
                }
                Ok(codegg::protocol::core::CoreResponse::Error { code, message }) => {
                    Some(crate::TuiCommand::FileTreeFailed {
                        request_id,
                        generation,
                        root,
                        message: format!(
                            "cannot list files: {message} ({code}); no local fallback is used"
                        ),
                    })
                }
                Ok(_) => Some(crate::TuiCommand::FileTreeFailed {
                    request_id,
                    generation,
                    root,
                    message: "directory listing unavailable: unexpected daemon response; no local fallback is used".to_string(),
                }),
                Err(error) => Some(crate::TuiCommand::FileTreeFailed {
                    request_id,
                    generation,
                    root,
                    message: format!(
                        "directory listing unavailable: {error}; this daemon cannot serve a daemon-owned listing and no local fallback is used"
                    ),
                }),
            }
        },
    );
}

/// Convert a scope-checked daemon result into presentation state.
///
/// Advisory statuses (`busy`, truncation) stay visible; non-displayable
/// metadata never reaches this function.
fn listing_from_daemon(
    result: &codegg_protocol::document::WorkspaceDirectoryListResultDto,
) -> crate::file_tree::TreeListing {
    use codegg_protocol::document::WorkspaceDirectoryListStatusDto;
    match result.status {
        WorkspaceDirectoryListStatusDto::Ready => crate::file_tree::TreeListing {
            prefix: result.prefix.clone(),
            nodes: result
                .nodes
                .iter()
                .cloned()
                .map(crate::file_tree::from_shared_node)
                .collect(),
            truncated: result.truncated,
            truncated_reason: result.truncated_reason.clone(),
            examined: result.examined,
        },
        WorkspaceDirectoryListStatusDto::Busy => crate::file_tree::TreeListing {
            truncated: true,
            truncated_reason: Some(
                "daemon directory scan is busy; press Ctrl+r to retry".to_string(),
            ),
            ..Default::default()
        },
        WorkspaceDirectoryListStatusDto::Unavailable => crate::file_tree::TreeListing {
            truncated: true,
            truncated_reason: Some(
                "directory listing unavailable from the daemon; no local fallback is used"
                    .to_string(),
            ),
            ..Default::default()
        },
    }
}

/// Launch a taken pending request after the active request completes.
///
/// `pending` was removed by `finish_active`; revalidate generation and root
/// before issuing so a reset cannot list the wrong workspace.
fn launch_taken_pending(app: &mut App, pending: crate::file_tree_coordinator::ScanRequest) {
    let current_generation = app.file_tree_state.generation;
    let current_root = app.file_tree_state.root.clone();
    let Some(current_root) = current_root else {
        // View reset: drop the taken pending.
        return;
    };
    if pending.generation != current_generation || pending.root != current_root {
        // Stale pending: drop rather than listing the wrong workspace.
        return;
    }
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.file_tree_state.apply_error(
            pending.generation,
            pending.request_id,
            &pending.root,
            "file-tree refresh requires a running command channel; retry when the event loop is up"
                .to_string(),
        );
        app.file_tree_state.cancel_in_flight();
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.file_tree_state.apply_error(
            pending.generation,
            pending.request_id,
            &pending.root,
            "file-tree refresh requires an attached core client; directory listing is daemon-owned and has no local fallback".to_string(),
        );
        app.file_tree_state.cancel_in_flight();
        return;
    };
    // Promote the taken pending to active; it must admit, so a Queued result fails closed.
    match app.file_tree_coordinator.try_admit(pending.clone()) {
        crate::file_tree_coordinator::Admit::Run => {
            app.file_tree_state.status = crate::app::state::file_tree::FileTreeStatus::Loading;
            app.task_registry.reap_finished();
            let tab_id = app.active_tab_id().map(|id| id.to_string());
            spawn_listing(
                app,
                tx,
                core_client,
                pending.generation,
                pending.request_id,
                pending.root,
                app.file_tree_state.root_prefix().to_string(),
                tab_id,
                pending.project_id,
                pending.workspace_id,
            );
        }
        crate::file_tree_coordinator::Admit::Queued => {
            // Unreachable on the event loop; keep waiting rather than issuing a second request.
            app.file_tree_state.status = crate::app::state::file_tree::FileTreeStatus::Waiting;
            tracing::warn!("{}", app.file_tree_coordinator.diagnostics());
        }
    }
}

/// Release the single-flight permit after any completion and drive the
/// coalesced pending request, if any. A late completion after shutdown yields `None`.
fn release_after_completion(app: &mut App, generation: u64, request_id: u64) {
    if let Some(pending) = app
        .file_tree_coordinator
        .finish_active(generation, request_id)
    {
        launch_taken_pending(app, pending);
    }
}

/// Apply a completed daemon listing; stale completions are discarded rather
/// than rendered. Releases the single-flight permit and drives the coalesced
/// pending request. A stale completion is not cancelled — cancelling would
/// bump the request id and invalidate the queued latest intent.
pub fn apply_listing(
    app: &mut App,
    request_id: u64,
    generation: u64,
    root: PathBuf,
    listing: crate::file_tree::TreeListing,
) {
    app.file_tree_state
        .apply_listing(generation, request_id, root, listing);
    // Release the permit even for a stale completion; a late completion after shutdown yields None.
    release_after_completion(app, generation, request_id);
    // No mirror here: the frame pass pushes state into every mounted /files surface.
}

/// Apply a failed daemon listing: record the error, release the permit and
/// drive the pending request. Failures are fail-visible; there is no local walk.
pub fn apply_failure(
    app: &mut App,
    request_id: u64,
    generation: u64,
    root: PathBuf,
    message: String,
) {
    app.file_tree_state
        .apply_error(generation, request_id, &root, message);
    release_after_completion(app, generation, request_id);
}

/// Open the inline name field for a new file (`n`).
pub fn start_new_file(app: &mut App) {
    start_inline_create(app, InlineEditKind::NewFile);
}

/// Open the inline name field for a new directory (`d`).
pub fn start_new_directory(app: &mut App) {
    start_inline_create(app, InlineEditKind::NewDirectory);
}

fn start_inline_create(app: &mut App, kind: InlineEditKind) {
    if app.file_tree_state.inline_edit.is_some() {
        return;
    }
    app.file_tree_state.begin_inline_create(kind);
}

/// Open the inline rename field for the selected row (`r`). No selection is
/// a no-op: rename never invents a target.
pub fn start_rename(app: &mut App) {
    if app.file_tree_state.inline_edit.is_some() {
        return;
    }
    app.file_tree_state.begin_inline_rename();
}

/// Type one character into the inline name field.
pub fn inline_edit_push(app: &mut App, ch: char) {
    app.file_tree_state.inline_push(ch);
}

/// Delete the last character of the inline name field.
pub fn inline_edit_backspace(app: &mut App) {
    app.file_tree_state.inline_backspace();
}

/// Cancel the inline name field without issuing a request.
pub fn cancel_inline_edit(app: &mut App) {
    app.file_tree_state.cancel_inline_edit();
}

/// Handle one key while the inline name field is open; every key is consumed.
///
/// Printable characters (including space) edit, `Backspace` deletes, `Enter`
/// submits and `Esc` cancels. Navigation, paging and the space menu are
/// unreachable until the field closes.
pub fn handle_inline_edit_key(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};
    if app.file_tree_state.inline_edit.is_none() {
        return false;
    }
    match key.code {
        KeyCode::Esc => cancel_inline_edit(app),
        KeyCode::Enter => submit_inline_edit(app),
        KeyCode::Backspace => inline_edit_backspace(app),
        KeyCode::Char(character)
            if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
        {
            inline_edit_push(app, character);
        }
        _ => {}
    }
    true
}

/// Local shape feedback for an inline name before asking the daemon.
///
/// The daemon remains the authority for containment, collisions and other rules.
fn validate_inline_name(name: &str) -> Result<(), &'static str> {
    if name == "." || name == ".." {
        return Err("a file name cannot be `.` or `..`");
    }
    if name.contains('/') || name.contains(char::from(92)) {
        return Err("a file name cannot contain `/` or a backslash");
    }
    if name.chars().any(char::is_control) {
        return Err("a file name cannot contain control characters");
    }
    Ok(())
}

/// Submit the inline name field on `Enter`.
///
/// A blank name or unchanged rename cancels without a request; a valid name
/// closes the field and asks the daemon to execute the mutation.
pub fn submit_inline_edit(app: &mut App) {
    let Some(edit) = app.file_tree_state.inline_edit.clone() else {
        return;
    };
    let name = edit.buffer.clone();
    if name.trim().is_empty() {
        app.file_tree_state.cancel_inline_edit();
        return;
    }
    if let Err(message) = validate_inline_name(&name) {
        app.messages_state.toasts.warning(message);
        return;
    }
    match edit.kind {
        InlineEditKind::Rename => {
            let Some(original) = edit.original.clone() else {
                app.file_tree_state.cancel_inline_edit();
                return;
            };
            let current = original
                .rsplit('/')
                .next()
                .unwrap_or(original.as_str())
                .to_string();
            if name == current {
                app.file_tree_state.cancel_inline_edit();
                return;
            }
            app.file_tree_state.take_inline_edit();
            request_workspace_file_request(
                app,
                WorkspaceFileRequest::Mutation(WorkspaceFileOperationDto::Rename {
                    from: original,
                    to: name,
                }),
            );
        }
        InlineEditKind::NewFile | InlineEditKind::NewDirectory => {
            let target = crate::app::state::file_tree::join_relative_name(&edit.parent, &name);
            let operation = if edit.kind == InlineEditKind::NewFile {
                WorkspaceFileOperationDto::CreateFile {
                    relative_path: target,
                }
            } else {
                WorkspaceFileOperationDto::CreateDirectory {
                    relative_path: target,
                }
            };
            app.file_tree_state.take_inline_edit();
            request_workspace_file_request(app, WorkspaceFileRequest::Mutation(operation));
        }
    }
}

/// Undo the latest daemon-journaled file rename (`u`).
pub fn undo_file_change(app: &mut App) {
    request_workspace_file_request(app, WorkspaceFileRequest::Undo);
}

/// Redo the latest undone file rename (`Shift+U`).
pub fn redo_file_change(app: &mut App) {
    request_workspace_file_request(app, WorkspaceFileRequest::Redo);
}

/// The selected row's workspace-relative path, when it is not the root.
pub(crate) fn selected_relative_path(app: &App) -> Option<String> {
    app.file_tree_state
        .selected_row()
        .map(|row| row.path)
        .filter(|path| !path.trim().is_empty())
}

/// The workspace root the active tab is bound to, when available.
///
/// Display-only: never sent to the daemon and never resolved against the process cwd.
pub(crate) fn files_bound_workspace_root(app: &App) -> Option<PathBuf> {
    let context = app.project_execution_context().ok()?;
    if context.project_id.is_none() || context.workspace_id.is_none() {
        return None;
    }
    if context.workspace_root.as_os_str().is_empty() {
        return None;
    }
    Some(context.workspace_root)
}

/// Duplicate the selected row in its parent (`Shift+D`).
///
/// The daemon applies the free ` copy` suffix; the panel selects the produced
/// path once the completion lands.
pub fn duplicate_selected(app: &mut App) {
    let Some(from) = selected_relative_path(app) else {
        return;
    };
    request_workspace_file_request(
        app,
        WorkspaceFileRequest::Mutation(WorkspaceFileOperationDto::Duplicate { from }),
    );
}

/// Copy the selected row's name to the clipboard and mark it for paste
/// (`Shift+C`).
///
/// Clipboard failure still marks the paste source and reports it rather than
/// pretending the name was copied.
pub fn copy_selected_name(app: &mut App) {
    let Some(path) = selected_relative_path(app) else {
        return;
    };
    let name = path.rsplit('/').next().unwrap_or(path.as_str()).to_string();
    let copied = write_clipboard_text(&name);
    app.file_tree_state.mark_paste_source(&path);
    if copied {
        app.messages_state
            .toasts
            .success(&name_copied_message(&name, &path));
    } else {
        app.messages_state
            .toasts
            .info(&clipboard_unavailable_message(&name, &path));
    }
}

/// The status shown when `Shift+C` copied a row's name and marked it.
fn name_copied_message(name: &str, path: &str) -> String {
    format!("Copied name {name} and marked {path} for paste")
}

/// Informational status when the clipboard is unavailable; the paste marker is still set.
fn clipboard_unavailable_message(name: &str, path: &str) -> String {
    format!("Clipboard unavailable; name {name} was not copied; {path} marked for paste")
}

/// Paste the marked source into the selected directory (`Shift+P`).
///
/// The target is the selected directory, a selected file's parent, or the
/// scope root; no marked source is a no-op. The daemon decides the name,
/// duplicates into the source's parent with a ` copy` suffix, and refuses
/// cross-directory collisions. The marked source stays set for repeated pastes.
pub fn paste_into_selected(app: &mut App) {
    let Some(from) = app
        .file_tree_state
        .paste_source
        .clone()
        .filter(|path| !path.trim().is_empty())
    else {
        return;
    };
    let into_directory = match app.file_tree_state.selected_row() {
        Some(row) if row.kind == TreeNodeKind::Directory => row.path,
        Some(row) => parent_path(&row.path),
        None => app.file_tree_state.root_prefix().to_string(),
    };
    request_workspace_file_request(
        app,
        WorkspaceFileRequest::Mutation(WorkspaceFileOperationDto::Copy {
            from,
            into_directory,
        }),
    );
}

/// Write `text` to the system clipboard; presentation only. Returns success.
fn write_clipboard_text(text: &str) -> bool {
    #[cfg(feature = "arboard")]
    {
        if let Ok(mut clipboard) = arboard::Clipboard::new() {
            return clipboard.set_text(text.to_owned()).is_ok();
        }
        false
    }
    #[cfg(not(feature = "arboard"))]
    {
        let _ = text;
        false
    }
}

/// Compose the display-only `<root>/<relative>` path without resolving the filesystem.
fn compose_full_path(root: &std::path::Path, relative: &str) -> String {
    let root = root.to_string_lossy();
    format!(
        "{}/{}",
        root.trim_end_matches('/'),
        relative.trim_start_matches('/')
    )
}

/// Copy the selected row's full display path to the clipboard (`space p f`).
pub fn copy_selected_full_path(app: &mut App) {
    let Some(relative) = selected_relative_path(app) else {
        return;
    };
    let Some(root) = files_bound_workspace_root(app) else {
        return;
    };
    let full = compose_full_path(&root, &relative);
    if write_clipboard_text(&full) {
        app.messages_state
            .toasts
            .success(&format!("Copied full path {full}"));
    } else {
        app.messages_state
            .toasts
            .info(&format!("Clipboard unavailable; full path: {full}"));
    }
}

/// Copy the selected row's workspace-relative path (`space p r`).
pub fn copy_selected_relative_path(app: &mut App) {
    let Some(relative) = selected_relative_path(app) else {
        return;
    };
    if write_clipboard_text(&relative) {
        app.messages_state
            .toasts
            .success(&format!("Copied relative path {relative}"));
    } else {
        app.messages_state
            .toasts
            .info(&format!("Clipboard unavailable; relative path: {relative}"));
    }
}

/// Ask the daemon to append the selected row to `.gitignore` or `info/exclude` (`space g i` / `space g e`).
pub fn append_ignore_selected(app: &mut App, target: WorkspaceFileIgnoreTargetDto) {
    let Some(relative_path) = selected_relative_path(app) else {
        return;
    };
    request_workspace_file_request(
        app,
        WorkspaceFileRequest::Mutation(WorkspaceFileOperationDto::AppendIgnore {
            relative_path,
            target,
        }),
    );
}

/// Open the confirmation for a recoverable delete (`Delete`).
pub fn confirm_trash_selected(app: &mut App) {
    confirm_workspace_file_delete(app, WorkspaceFileDeleteKind::MoveToTrash);
}

/// Open the confirmation for a permanent delete (`Shift+Delete`).
pub fn confirm_permanent_delete_selected(app: &mut App) {
    confirm_workspace_file_delete(app, WorkspaceFileDeleteKind::DeletePermanent);
}

/// The title and message a delete confirmation shows.
fn delete_confirmation_text(kind: WorkspaceFileDeleteKind, path: &str) -> (String, String) {
    match kind {
        WorkspaceFileDeleteKind::MoveToTrash => (
            format!("Move {path} to the system trash?"),
            "Recoverable: undo can restore it from the trash while the daemon is running."
                .to_string(),
        ),
        WorkspaceFileDeleteKind::DeletePermanent => (
            format!("Permanently delete {path}?"),
            "This is not recoverable and cannot be undone.".to_string(),
        ),
    }
}

/// Open a delete confirmation and record the typed pending payload it answers.
///
/// The payload records selection and workspace binding; confirmation validates both again.
fn confirm_workspace_file_delete(app: &mut App, kind: WorkspaceFileDeleteKind) {
    let Some(path) = selected_relative_path(app) else {
        return;
    };
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot delete files: {error}"));
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state.toasts.warning(
            "Cannot delete files: the selected project has no canonical checkout binding.",
        );
        return;
    };
    let pending = PendingWorkspaceFileDelete {
        kind,
        path: path.clone(),
        project_id,
        workspace_id,
        root: context.workspace_root,
    };
    let (title, message) = delete_confirmation_text(kind, &path);
    app.push_dialog(
        crate::app::Dialog::Confirm,
        Box::new(crate::components::dialogs::confirm::ConfirmDialog::new(
            title, message,
        )),
    );
    // `push_dialog` clears any previous pending payload; record this one only if it opened.
    app.dialog_state.pending_workspace_file_delete =
        (app.ui_state.dialog == crate::app::Dialog::Confirm).then_some(pending);
}

/// Apply a confirmed files-panel delete.
///
/// If selection or workspace binding moved since opening, send nothing and
/// report cancellation; a stale confirmation never deletes the new selection.
pub fn apply_pending_delete_confirmation(app: &mut App, pending: PendingWorkspaceFileDelete) {
    let current = app.project_execution_context().ok();
    let selection = selected_relative_path(app);
    let still_same = current.as_ref().is_some_and(|context| {
        context.project_id.as_deref() == Some(pending.project_id.as_str())
            && context.workspace_id.as_deref() == Some(pending.workspace_id.as_str())
            && context.workspace_root == pending.root
    }) && selection.as_deref() == Some(pending.path.as_str());
    if !still_same {
        app.messages_state.toasts.warning(
            "Delete cancelled: the selection or active checkout changed before confirmation",
        );
        return;
    }
    let operation = match pending.kind {
        WorkspaceFileDeleteKind::MoveToTrash => WorkspaceFileOperationDto::MoveToTrash {
            relative_path: pending.path,
        },
        WorkspaceFileDeleteKind::DeletePermanent => WorkspaceFileOperationDto::DeletePermanent {
            relative_path: pending.path,
        },
    };
    request_workspace_file_request(app, WorkspaceFileRequest::Mutation(operation));
}

/// What one daemon workspace-file request asks for.
enum WorkspaceFileRequest {
    Mutation(WorkspaceFileOperationDto),
    Undo,
    Redo,
}

/// Issue one workspace file mutation, undo or redo through the daemon client.
///
/// Completion routes back through [`apply_workspace_file_mutation`]; there is
/// no local filesystem call on this path.
fn request_workspace_file_request(app: &mut App, request: WorkspaceFileRequest) {
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot change files: {error}"));
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state.toasts.warning(
            "Cannot change files: the selected project has no canonical checkout binding.",
        );
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.messages_state.toasts.warning(
            "Cannot change files: no command channel is running; retry when the event loop is up.",
        );
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state.toasts.warning(
            "Cannot change files: no daemon core client is attached; file changes are daemon-owned.",
        );
        return;
    };
    let root = context.workspace_root.clone();
    let requested_operation = match &request {
        WorkspaceFileRequest::Mutation(operation) => Some(operation.clone()),
        WorkspaceFileRequest::Undo | WorkspaceFileRequest::Redo => None,
    };
    let (serial, request_id) = match &request {
        WorkspaceFileRequest::Mutation(_) => app
            .file_tree_state
            .begin_pending_mutation(root.clone(), requested_operation),
        WorkspaceFileRequest::Undo => app
            .file_tree_state
            .begin_pending_history(root.clone(), FileMutationHistoryDirection::Undo),
        WorkspaceFileRequest::Redo => app
            .file_tree_state
            .begin_pending_history(root.clone(), FileMutationHistoryDirection::Redo),
    };
    let session_id = context.session_id.clone();
    let core_request = match request {
        WorkspaceFileRequest::Mutation(operation) => codegg::core::new_request(
            request_id.clone(),
            codegg::protocol::core::CoreRequest::WorkspaceFileMutation {
                request: WorkspaceFileMutationRequestDto {
                    project_id,
                    workspace_id,
                    session_id,
                    request_id: request_id.clone(),
                    operation,
                },
            },
        ),
        WorkspaceFileRequest::Undo => codegg::core::new_request(
            request_id.clone(),
            codegg::protocol::core::CoreRequest::WorkspaceFileUndo {
                request: WorkspaceFileUndoRequestDto {
                    project_id,
                    workspace_id,
                    session_id,
                    request_id: request_id.clone(),
                },
            },
        ),
        WorkspaceFileRequest::Redo => codegg::core::new_request(
            request_id.clone(),
            codegg::protocol::core::CoreRequest::WorkspaceFileRedo {
                request: WorkspaceFileRedoRequestDto {
                    project_id,
                    workspace_id,
                    session_id,
                    request_id: request_id.clone(),
                },
            },
        ),
    };
    let tab_id = app.active_tab_id().map(|id| id.to_string());
    crate::async_cmd::spawn_scoped_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::FileTree,
        "workspace_file_mutation",
        tab_id,
        None,
        None,
        async move {
            let (result, error) = match core_client.request(core_request).await {
                Ok(codegg::protocol::core::CoreResponse::WorkspaceFileMutationResult {
                    result,
                }) => (Some(result), None),
                Ok(codegg::protocol::core::CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some(
                        "unexpected daemon response; file changes are daemon-owned and no local fallback is used"
                            .to_string(),
                    ),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(crate::app::TuiCommand::WorkspaceFileMutationFinished {
                request_id,
                serial,
                root,
                result,
                error,
            })
        },
    );
}

/// Apply a completed workspace file mutation, undo or redo.
///
/// Applies only when the pending fence (serial, request id, root) matches and
/// the tree is still bound to that root; stale answers are dropped. A
/// completion refreshes the listing and selects the resulting path. Refusals
/// show the daemon's message without an absolute path.
pub fn apply_workspace_file_mutation(
    app: &mut App,
    request_id: String,
    serial: u64,
    root: PathBuf,
    result: Option<WorkspaceFileMutationResultDto>,
    error: Option<String>,
) {
    let Some((requested_operation, history_direction)) = app
        .file_tree_state
        .finish_pending_mutation_with_history(serial, &request_id, &root)
    else {
        return;
    };
    let Some(result) = result else {
        let message = error.unwrap_or_else(|| "the daemon returned no result".to_string());
        app.messages_state
            .toasts
            .warning(&format!("File operation failed: {message}"));
        return;
    };
    app.file_tree_state
        .set_mutation_availability(result.undo_available, result.redo_available);
    if result.outcome == WorkspaceFileMutationOutcomeDto::Completed {
        let reconciliation_operation = result.operation.as_ref().or(requested_operation.as_ref());
        app.file_tree_state.reconcile_paste_source(
            reconciliation_operation,
            result.path.as_deref(),
            history_direction,
        );
        if let Some(path) = result.path.as_deref() {
            if !path.is_empty() {
                app.file_tree_state.set_pending_cursor(path);
            }
        }
        report_workspace_file_completion(app, requested_operation.as_ref(), &result);
        rebuild(app);
        crate::commands::workspace_changes::refresh(app);
        return;
    }
    let detail = result
        .message
        .unwrap_or_else(|| "the daemon refused the file operation".to_string());
    let message = match result.path.as_deref() {
        Some(path) if !path.is_empty() => format!("{detail}: {path}"),
        _ => detail,
    };
    app.messages_state.toasts.warning(&message);
}

/// Report a completed mutation's user-visible outcome.
///
/// Only outcomes the refreshed listing does not show carry a status: trash
/// undo availability, permanent delete, and the ignore target. Duplicate,
/// copy, create, rename, undo and redo stay silent.
fn report_workspace_file_completion(
    app: &mut App,
    requested_operation: Option<&WorkspaceFileOperationDto>,
    result: &WorkspaceFileMutationResultDto,
) {
    match requested_operation {
        Some(WorkspaceFileOperationDto::MoveToTrash { relative_path }) => {
            let message = if result.undo_available {
                format!("Moved {relative_path} to the system trash; undo is available (u)")
            } else {
                format!("Moved {relative_path} to the system trash")
            };
            app.messages_state.toasts.info(&message);
        }
        Some(WorkspaceFileOperationDto::DeletePermanent { relative_path }) => {
            app.messages_state
                .toasts
                .info(&format!("Permanently deleted {relative_path}"));
        }
        Some(WorkspaceFileOperationDto::AppendIgnore {
            relative_path,
            target,
        }) => {
            let target_path = match target {
                WorkspaceFileIgnoreTargetDto::GitIgnore => ".gitignore",
                WorkspaceFileIgnoreTargetDto::GitInfoExclude => ".git/info/exclude",
            };
            let message = result
                .message
                .clone()
                .unwrap_or_else(|| format!("Updated {target_path} for {relative_path}"));
            app.messages_state.toasts.info(&message);
        }
        _ => {}
    }
}

/// Move the tree selection.
pub fn move_selection(app: &mut App, delta: isize) {
    app.file_tree_state.move_selection(delta);
}

/// Page the tree selection: `Ctrl+d` down, `Ctrl+u` up, by the measured
/// viewport rows ([`FileTreeState::viewport_rows`]).
pub fn page_selection(app: &mut App, direction: isize) {
    app.file_tree_state.page_selection(direction);
}

/// Peek at `path`: the `l`/right-arrow verb.
///
/// A non-directory path does nothing. A directory whose children fit the
/// listing window opens in place with the cursor kept on it; only a directory
/// at the window's edge slides the scope. A file opens like `Enter`.
pub fn descend_to(app: &mut App, path: &str) {
    apply_peek_step(app, app.file_tree_state.peek_into(path));
}

/// The `Enter` verb: toggle a directory in place without moving the cursor; on a file, open it.
pub fn toggle_selected(app: &mut App) {
    let Some(path) = app.file_tree_state.selected_row().map(|row| row.path) else {
        return;
    };
    toggle_path(app, &path);
}

/// The toggle verb for a named path, the form the box can carry as an intent.
pub fn toggle_path(app: &mut App, path: &str) {
    match app.file_tree_state.peek_into(path) {
        PeekStep::Enter { directory } => app.file_tree_state.collapse(&directory),
        other => apply_peek_step(app, other),
    }
}

fn apply_peek_step(app: &mut App, step: PeekStep) {
    match step {
        PeekStep::Expand { directory } => {
            app.file_tree_state.expand_in_place(&directory);
            app.file_tree_state.select(&directory);
            // Re-request the listing for the current scope so it is not pre-edit state.
            rebuild(app);
        }
        PeekStep::Enter { directory } => {
            app.file_tree_state.enter_directory(&directory);
        }
        PeekStep::Slide { scope, directory } => {
            if !app.file_tree_state.set_root_prefix(&scope) {
                return;
            }
            // The scope moved: expand the chain down to the directory and select it after relist.
            app.file_tree_state.expand_ancestors_of(&scope, &directory);
            app.file_tree_state.expand_and_select(&directory);
            app.file_tree_state.set_pending_cursor(&directory);
            rebuild(app);
        }
        PeekStep::Open { path } => {
            open_file(app, &path);
        }
        PeekStep::None => {}
    }
}

/// Open a file from a `/files` surface and hand the keyboard to the editor.
/// One path for both `Enter` and `l`; the handoff is armed before the open.
pub fn open_file(app: &mut App, path: &str) {
    app.file_tree_state.set_pending_editor_handoff(path);
    open_editor(app, path);
}

/// Close the mounted `/files` dialog and nothing else; a docked panel is inert.
pub fn close_files_box(app: &mut App) {
    if app.focus_manager.active_dialog_type() != crate::components::component::DialogType::Files {
        return;
    }
    app.close_dialog();
}

/// Make `path` the pane's selection, recorded by path rather than row index.
pub fn select_path(app: &mut App, path: &str) {
    app.file_tree_state.select(path);
}

/// The `h`/left-arrow verb, mirroring [`descend_to`] but not its inverse.
///
/// Closes an open directory where the cursor stands; any other row goes up
/// one level (parent row, collapsed), or slides the scope up at top level.
/// Resolved against the unfiltered row set.
pub fn ascend_one_level(app: &mut App, path: &str) {
    match app.file_tree_state.peek_up(path) {
        PeekUp::Leave { parent } => {
            app.file_tree_state.leave_into(&parent);
        }
        PeekUp::Slide { scope, root } => {
            if !app.file_tree_state.set_root_prefix(&scope) {
                return;
            }
            // The old scope root becomes an expanded top-level row of the new scope.
            app.file_tree_state.expand_and_select(&root);
            rebuild(app);
        }
        PeekUp::Collapse { directory } => {
            app.file_tree_state.collapse(&directory);
        }
        PeekUp::None => {}
    }
}

/// Move focus into or out of the tree.
///
/// Focusing parks the route in Normal: the tree has no text buffer, so Insert
/// would type into the document and the tree keys own navigation. `Esc` leaves
/// focus so the composer stays reachable. Focus and mode are set together.
pub fn set_focus(app: &mut App, focused: bool) {
    let focused = focused && app.file_tree_state.visible;
    app.ui_state.tree_focused = focused;
    if !focused {
        app.file_tree_state.cancel_inline_edit();
    }
    // Disarm before the Normal-mode coercion below, same rule as `toggle_tree`.
    app.editor_state.disarm_prefix();
    if focused {
        app.ui_state.input_mode = crate::input::InputMode::Normal;
        if let Some(session) = app.editor_state.session.as_mut() {
            session.presentation_mut().mode = crate::editor::EditorMode::Normal;
        }
        crate::commands::workspace_changes::refresh(app);
    } else if super::editor::is_editor_view_active(app) {
        crate::commands::workspace_changes::refresh(app);
    }
}

/// Handle one key while the file-tree pane holds focus.
///
/// Returns `true` only for keys the tree owns; everything else falls through
/// to the editor and composer unchanged.
///
/// Keys: `j`/`k`/arrows move; `l`/`h` peek down/up; `Enter` toggles a
/// directory or opens a file; `n`/`d` create file/directory; `r` rename;
/// `Shift+D` duplicate; `Shift+C` copy name; `Shift+P` paste; `Delete`/
/// `Shift+Delete` trash/permanent delete; `u`/`Shift+U` undo/redo; `Ctrl+r`
/// re-list; `Ctrl+d`/`Ctrl+u` page; `i` live filter; `Esc` leaves insert
/// mode or cancels the inline field; `Shift+Q` leaves the tree. An inline name
/// field consumes every key. The panel's mode is panel-local.

pub fn handle_panel_key(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};
    // The inline name field consumes every key: a name being typed is text, not a chord.
    if app.file_tree_state.inline_edit.is_some() {
        return handle_inline_edit_key(app, key);
    }
    // Check paging before character arms: Ctrl+d/u carry Char('d')/Char('u').
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('d') => {
                page_selection(app, 1);
                return true;
            }
            KeyCode::Char('u') => {
                page_selection(app, -1);
                return true;
            }
            KeyCode::Char('r') => {
                rebuild(app);
                return true;
            }
            _ => {}
        }
    }
    // Insert mode owns printable keys; paging stays available in both modes.
    if app.file_tree_state.panel_mode == TreePanelMode::Insert {
        return handle_panel_insert_key(app, key);
    }
    match key.code {
        // Esc leaves insert mode and keeps the filter; Shift+Q is the way out.
        KeyCode::Esc => {
            if app.file_tree_state.filter_clear() {
                app.file_tree_state.reanchor_selection();
            }
            true
        }
        KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            set_focus(app, false);
            true
        }
        KeyCode::Char('j') | KeyCode::Down => {
            move_selection(app, 1);
            true
        }
        KeyCode::Char('k') | KeyCode::Up => {
            move_selection(app, -1);
            true
        }
        KeyCode::Char('l') | KeyCode::Right => {
            peek_into_selected(app);
            true
        }
        KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => {
            let Some(path) = app.file_tree_state.selected.clone() else {
                return true;
            };
            ascend_one_level(app, &path);
            true
        }
        KeyCode::Enter => {
            toggle_selected(app);
            true
        }
        KeyCode::Char('d') if key.modifiers.is_empty() => {
            start_new_directory(app);
            true
        }
        KeyCode::Char('n') if key.modifiers.is_empty() => {
            start_new_file(app);
            true
        }
        KeyCode::Char('r') if key.modifiers.is_empty() => {
            start_rename(app);
            true
        }
        KeyCode::Char('D') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            duplicate_selected(app);
            true
        }
        KeyCode::Char('C') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            copy_selected_name(app);
            true
        }
        KeyCode::Char('P') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            paste_into_selected(app);
            true
        }
        KeyCode::Delete if key.modifiers.contains(KeyModifiers::SHIFT) => {
            confirm_permanent_delete_selected(app);
            true
        }
        KeyCode::Delete if key.modifiers.is_empty() => {
            confirm_trash_selected(app);
            true
        }
        KeyCode::Char('u') if key.modifiers.is_empty() => {
            undo_file_change(app);
            true
        }
        KeyCode::Char('U') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            redo_file_change(app);
            true
        }
        KeyCode::Char('i') => {
            app.file_tree_state.set_panel_mode(TreePanelMode::Insert);
            true
        }
        _ => false,
    }
}

/// Handle one key while the panel's filter is being typed.
fn handle_panel_insert_key(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};
    match key.code {
        KeyCode::Esc => {
            app.file_tree_state.set_panel_mode(TreePanelMode::Normal);
            true
        }
        KeyCode::Backspace => {
            app.file_tree_state.filter_pop();
            app.file_tree_state.reanchor_selection();
            true
        }
        KeyCode::Enter => {
            app.file_tree_state.set_panel_mode(TreePanelMode::Normal);
            true
        }
        KeyCode::Char(character)
            if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT =>
        {
            app.file_tree_state.filter_push(character);
            app.file_tree_state.reanchor_selection();
            true
        }
        _ => false,
    }
}

/// The `l`/right motion on the current selection; a file is a no-op.
pub fn peek_into_selected(app: &mut App) {
    let Some(path) = app.file_tree_state.selected_row().map(|row| row.path) else {
        return;
    };
    descend_to(app, &path);
}

/// Move the keyboard from the tree to the editor after a document open.
///
/// The open is asynchronous: the intent is recorded at key time and completed
/// with the daemon's answer. Failure keeps focus in the tree.
pub fn complete_editor_open_handoff(app: &mut App, succeeded: bool) {
    let Some(path) = app.file_tree_state.take_pending_editor_handoff() else {
        return;
    };
    if !succeeded {
        return;
    }
    // Only hand off if the completion matches the open the tree requested.
    if app.editor_state.path.as_deref() != Some(path.as_str()) {
        return;
    }
    hand_off_to_editor(app);
}

/// Give the keyboard to the editor: the tree and side panel lose focus, and the editor is put in Normal.
/// Select would keep extending a stale selection.
pub fn hand_off_to_editor(app: &mut App) {
    set_focus(app, false);
    super::panels::blur_panel(app);
    // A /files box is modal and must close so it does not cover the opened document; a docked panel is inert.
    close_files_box(app);
    super::editor::enter_editor_normal(app);
}

pub(crate) fn dispatch_tree(app: &mut App) {
    app.ui_state.command_mode = false;
    app.open_tree_dialog();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::file_tree::FileTreeStatus;

    /// The `h` verb from the authority's own selection.
    fn ascend(app: &mut App) {
        let Some(path) = app.file_tree_state.selected.clone() else {
            return;
        };
        ascend_one_level(app, &path);
    }

    /// The `l` verb from the authority's own selection.
    fn descend_selected(app: &mut App) {
        let Some(path) = app.file_tree_state.selected.clone() else {
            return;
        };
        descend_to(app, &path);
    }
    use crate::app::state::project_tabs::{ProjectTabId, ProjectTabState};
    use crate::file_tree::TreeNodeKind;
    use codegg_protocol::document::{
        WorkspaceDirectoryListResultDto, WorkspaceDirectoryListStatusDto,
        WorkspaceDirectoryNodeDto, WorkspaceDirectoryNodeKindDto,
    };
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    /// Scripted daemon answering `WorkspaceDirectoryList` from canned results;
    /// never touches the filesystem. Scoped answers are consulted before the
    /// workspace-wide table.
    struct FakeListingClient {
        results: Mutex<HashMap<String, WorkspaceDirectoryListResultDto>>,
        /// Answers keyed by listing prefix, consulted before the workspace-wide table.
        scoped: Mutex<HashMap<String, WorkspaceDirectoryListResultDto>>,
        /// Every `(workspace_id, prefix)` pair actually requested.
        prefixes: Mutex<Vec<(String, String)>>,
        requests: std::sync::atomic::AtomicUsize,
    }

    impl FakeListingClient {
        fn with_result(workspace_id: &str, result: WorkspaceDirectoryListResultDto) -> Self {
            let mut results = HashMap::new();
            results.insert(workspace_id.to_owned(), result);
            Self {
                results: Mutex::new(results),
                scoped: Mutex::new(HashMap::new()),
                prefixes: Mutex::new(Vec::new()),
                requests: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn with_scoped(&self, prefix: &str, result: WorkspaceDirectoryListResultDto) {
            self.scoped
                .lock()
                .expect("scoped lock")
                .insert(prefix.to_owned(), result);
        }

        fn requested_prefixes(&self) -> Vec<String> {
            self.prefixes
                .lock()
                .expect("prefixes lock")
                .iter()
                .map(|(_, prefix)| prefix.clone())
                .collect()
        }

        fn ready_listing(workspace_id: &str, names: &[&str]) -> WorkspaceDirectoryListResultDto {
            WorkspaceDirectoryListResultDto {
                workspace_id: workspace_id.to_owned(),
                prefix: String::new(),
                nodes: names
                    .iter()
                    .map(|name| WorkspaceDirectoryNodeDto {
                        name: name.to_string(),
                        path: name.to_string(),
                        depth: 1,
                        kind: WorkspaceDirectoryNodeKindDto::File,
                        children: None,
                    })
                    .collect(),
                truncated: false,
                truncated_reason: None,
                examined: names.len(),
                status: WorkspaceDirectoryListStatusDto::Ready,
            }
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for FakeListingClient {
        async fn request(
            &self,
            request: codegg_protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
        ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
            self.requests
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let codegg::protocol::core::CoreRequest::WorkspaceDirectoryList { request } =
                request.payload
            else {
                return Ok(codegg::protocol::core::CoreResponse::Error {
                    code: "unsupported_in_test".to_string(),
                    message: "fake listing client".to_string(),
                });
            };
            self.prefixes
                .lock()
                .expect("prefixes lock")
                .push((request.workspace_id.clone(), request.prefix.clone()));
            self.scoped
                .lock()
                .expect("scoped lock")
                .get(&request.prefix)
                .cloned()
                .or_else(|| {
                    self.results
                        .lock()
                        .expect("results lock")
                        .get(&request.workspace_id)
                        .cloned()
                })
                .map(
                    |result| codegg::protocol::core::CoreResponse::WorkspaceDirectoryList {
                        result,
                    },
                )
                .ok_or_else(|| {
                    codegg::error::AppError::Other(anyhow::anyhow!("no scripted result"))
                })
        }

        fn subscribe(
            &self,
        ) -> tokio::sync::mpsc::Receiver<
            codegg_protocol::core::EventEnvelope<codegg_protocol::core::CoreEvent>,
        > {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    fn app_with_root(root: &std::path::Path) -> App {
        let mut app = App::new_for_testing(root.display().to_string());
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "project".into());
        tab.project_id = Some("project-test".into());
        tab.workspace_id = Some("workspace-test".into());
        tab.workspace_root = Some(root.to_path_buf());
        app.project_tabs.add_and_activate(tab);
        app
    }

    fn app_with_listing_client(
        root: &std::path::Path,
        result: WorkspaceDirectoryListResultDto,
    ) -> (App, std::sync::Arc<FakeListingClient>) {
        let mut app = app_with_root(root);
        let client = std::sync::Arc::new(FakeListingClient::with_result("workspace-test", result));
        app.set_core_client(client.clone());
        (app, client)
    }

    /// Drive one rebuild to its completion through the real channel.
    async fn rebuild_once(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::Receiver<crate::app::TuiCommand>,
    ) {
        rebuild(app);
        drain_completion(app, rx).await;
    }

    async fn drain_completion(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::Receiver<crate::app::TuiCommand>,
    ) {
        loop {
            let completion = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
                .await
                .expect("the listing round-trip completes")
                .expect("channel open");
            match completion {
                crate::app::TuiCommand::WorkspaceChangesLoaded {
                    generation,
                    project_id,
                    workspace_id,
                    result,
                    error,
                } => crate::commands::workspace_changes::apply_loaded(
                    app,
                    generation,
                    project_id,
                    workspace_id,
                    result,
                    error,
                ),
                crate::app::TuiCommand::FileTreeListed {
                    request_id,
                    generation,
                    root,
                    listing,
                } => {
                    apply_listing(app, request_id, generation, root, listing);
                    return;
                }
                crate::app::TuiCommand::FileTreeFailed {
                    request_id,
                    generation,
                    root,
                    message,
                } => {
                    apply_failure(app, request_id, generation, root, message);
                    return;
                }
                other => panic!("expected a file-tree completion, got {other:?}"),
            }
        }
    }

    /// A workspace listing containing one directory and one file.
    fn root_listing_with_a_directory() -> WorkspaceDirectoryListResultDto {
        WorkspaceDirectoryListResultDto {
            nodes: vec![
                WorkspaceDirectoryNodeDto {
                    name: "src".to_string(),
                    path: "src".to_string(),
                    depth: 1,
                    kind: WorkspaceDirectoryNodeKindDto::Directory,
                    children: Some(vec![WorkspaceDirectoryNodeDto {
                        name: "lib.rs".to_string(),
                        path: "src/lib.rs".to_string(),
                        depth: 2,
                        kind: WorkspaceDirectoryNodeKindDto::File,
                        children: None,
                    }]),
                },
                WorkspaceDirectoryNodeDto {
                    name: "top.rs".to_string(),
                    path: "top.rs".to_string(),
                    depth: 1,
                    kind: WorkspaceDirectoryNodeKindDto::File,
                    children: None,
                },
            ],
            examined: 2,
            ..FakeListingClient::ready_listing("workspace-test", &[])
        }
    }

    /// The subtree listing the daemon answers `l` with.
    fn scoped_listing(prefix: &str, names: &[&str]) -> WorkspaceDirectoryListResultDto {
        WorkspaceDirectoryListResultDto {
            prefix: prefix.to_string(),
            nodes: names
                .iter()
                .map(|name| WorkspaceDirectoryNodeDto {
                    name: (*name).to_string(),
                    path: format!("{prefix}/{name}"),
                    depth: 1,
                    kind: WorkspaceDirectoryNodeKindDto::File,
                    children: None,
                })
                .collect(),
            examined: names.len(),
            ..FakeListingClient::ready_listing("workspace-test", &[])
        }
    }

    /// Daemon answer for the workspace root; the three-level window ends at
    /// `src/tui/app`, whose child is outside and forces the scope slide.
    fn worked_example_root() -> WorkspaceDirectoryListResultDto {
        WorkspaceDirectoryListResultDto {
            nodes: vec![
                WorkspaceDirectoryNodeDto {
                    name: "src".to_string(),
                    path: "src".to_string(),
                    depth: 1,
                    kind: WorkspaceDirectoryNodeKindDto::Directory,
                    children: Some(vec![WorkspaceDirectoryNodeDto {
                        name: "tui".to_string(),
                        path: "src/tui".to_string(),
                        depth: 2,
                        kind: WorkspaceDirectoryNodeKindDto::Directory,
                        children: Some(vec![
                            WorkspaceDirectoryNodeDto {
                                name: "editor.rs".to_string(),
                                path: "src/tui/editor.rs".to_string(),
                                depth: 3,
                                kind: WorkspaceDirectoryNodeKindDto::File,
                                children: None,
                            },
                            WorkspaceDirectoryNodeDto {
                                name: "app".to_string(),
                                path: "src/tui/app".to_string(),
                                depth: 3,
                                kind: WorkspaceDirectoryNodeKindDto::Directory,
                                children: None,
                            },
                        ]),
                    }]),
                },
                WorkspaceDirectoryNodeDto {
                    name: "Cargo.toml".to_string(),
                    path: "Cargo.toml".to_string(),
                    depth: 1,
                    kind: WorkspaceDirectoryNodeKindDto::File,
                    children: None,
                },
            ],
            examined: 5,
            ..FakeListingClient::ready_listing("workspace-test", &[])
        }
    }

    /// The daemon's answer for the `src` scope: `tui` and its children.
    fn worked_example_src_scope() -> WorkspaceDirectoryListResultDto {
        WorkspaceDirectoryListResultDto {
            prefix: "src".to_string(),
            nodes: vec![WorkspaceDirectoryNodeDto {
                name: "tui".to_string(),
                path: "src/tui".to_string(),
                depth: 1,
                kind: WorkspaceDirectoryNodeKindDto::Directory,
                children: Some(vec![
                    WorkspaceDirectoryNodeDto {
                        name: "editor.rs".to_string(),
                        path: "src/tui/editor.rs".to_string(),
                        depth: 2,
                        kind: WorkspaceDirectoryNodeKindDto::File,
                        children: None,
                    },
                    WorkspaceDirectoryNodeDto {
                        name: "app".to_string(),
                        path: "src/tui/app".to_string(),
                        depth: 2,
                        kind: WorkspaceDirectoryNodeKindDto::Directory,
                        children: Some(vec![WorkspaceDirectoryNodeDto {
                            name: "mod.rs".to_string(),
                            path: "src/tui/app/mod.rs".to_string(),
                            depth: 3,
                            kind: WorkspaceDirectoryNodeKindDto::File,
                            children: None,
                        }]),
                    },
                ]),
            }],
            examined: 4,
            ..FakeListingClient::ready_listing("workspace-test", &[])
        }
    }

    /// The row paths the pane is showing.
    fn shown(app: &App) -> Vec<String> {
        app.file_tree_state
            .rows()
            .iter()
            .map(|row| row.path.clone())
            .collect()
    }

    #[tokio::test]
    async fn peeking_into_a_directory_expands_it_in_place_and_keeps_the_scope() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client) =
            app_with_listing_client(root.path(), root_listing_with_a_directory());
        client.with_scoped("src", scoped_listing("src", &["lib.rs", "app.rs"]));
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);

        rebuild_once(&mut app, &mut rx).await;
        assert_eq!(app.file_tree_state.root_prefix(), "");
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "the walk is unscripted as a directory first"
        );

        descend_to(&mut app, "src");
        assert_eq!(
            app.file_tree_state.root_prefix(),
            "",
            "peeking does not re-root the pane: the parent and the siblings stay"
        );
        drain_completion(&mut app, &mut rx).await;

        assert_eq!(
            client.requested_prefixes(),
            vec!["".to_string(), "".to_string()],
            "the listing is re-requested for the scope the pane is showing"
        );
        assert_eq!(
            shown(&app),
            vec![
                "src".to_string(),
                "src/lib.rs".to_string(),
                "top.rs".to_string()
            ],
            "the directory is expanded in place"
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "opening a folder leaves the cursor where it was"
        );
    }

    #[tokio::test]
    async fn peeking_at_something_that_is_not_a_directory_issues_no_request() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client) =
            app_with_listing_client(root.path(), root_listing_with_a_directory());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        rebuild_once(&mut app, &mut rx).await;

        let before = client.requests.load(std::sync::atomic::Ordering::SeqCst);
        descend_to(&mut app, "top.rs");
        descend_to(&mut app, "not-in-the-listing");
        assert_eq!(
            client.requests.load(std::sync::atomic::Ordering::SeqCst),
            before,
            "a peek that cannot happen must not round-trip"
        );
        assert!(rx.try_recv().is_err(), "and must leave nothing pending");
    }

    #[tokio::test]
    async fn ascending_from_a_top_level_row_slides_the_scope_up() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client) =
            app_with_listing_client(root.path(), root_listing_with_a_directory());
        client.with_scoped("src", scoped_listing("src", &["lib.rs"]));
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        rebuild_once(&mut app, &mut rx).await;

        assert!(app.file_tree_state.set_root_prefix("src"));
        rebuild_once(&mut app, &mut rx).await;
        assert_eq!(app.file_tree_state.root_prefix(), "src");

        ascend(&mut app);
        assert_eq!(
            app.file_tree_state.root_prefix(),
            "",
            "the scope slides up to the parent of the scope root"
        );
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "the cursor lands on the old scope root"
        );
        assert!(
            app.file_tree_state.expanded.contains("src"),
            "the old scope root is expanded in the new scope"
        );
        assert_eq!(
            client.requested_prefixes(),
            vec!["".to_string(), "src".to_string(), "".to_string()],
            "the scope travels with the request"
        );
    }

    #[test]
    fn ascending_at_the_workspace_root_collapses_the_selected_directory_in_place() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_root(root.path());
        let listing = crate::file_tree::TreeListing {
            nodes: vec![crate::file_tree::TreeNode {
                name: "src".to_string(),
                path: "src".to_string(),
                depth: 1,
                kind: TreeNodeKind::Directory,
                children: Some(Vec::new()),
            }],
            examined: 1,
            ..Default::default()
        };
        let (generation, request_id) = app.file_tree_state.begin_rebuild(root.path().to_path_buf());
        assert!(app.file_tree_state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            listing
        ));
        app.file_tree_state.expand_and_select("src");

        ascend(&mut app);
        assert!(
            app.file_tree_state.at_workspace_root(),
            "there is no level above the workspace root"
        );
        assert_eq!(app.file_tree_state.status, FileTreeStatus::Ready);
        assert!(
            !app.file_tree_state.expanded.contains("src"),
            "the selected directory collapses where it stands"
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "`h` must not become a key that does nothing at the top"
        );
    }

    /// The peek design worked end to end: `l` opens in place then steps in,
    /// the window's edge slides scope to the grandparent, and `h` closes,
    /// leaves, or slides the scope up at top level.
    #[tokio::test]
    async fn the_peek_motion_walks_the_worked_example() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client) = app_with_listing_client(root.path(), worked_example_root());
        client.with_scoped("src", worked_example_src_scope());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);

        rebuild_once(&mut app, &mut rx).await;
        assert_eq!(app.file_tree_state.root_prefix(), "");
        assert_eq!(
            shown(&app),
            vec!["src".to_string(), "Cargo.toml".to_string()],
            "start: the scope's own children"
        );
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("src"));

        descend_selected(&mut app);
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(app.file_tree_state.root_prefix(), "");
        assert_eq!(
            shown(&app),
            vec![
                "src".to_string(),
                "src/tui".to_string(),
                "Cargo.toml".to_string()
            ]
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "opening a folder is not a move: the cursor stays on the folder"
        );

        descend_selected(&mut app);
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src/tui"),
            "an open folder is entered, and the cursor goes with it"
        );
        assert_eq!(
            shown(&app),
            vec![
                "src".to_string(),
                "src/tui".to_string(),
                "Cargo.toml".to_string()
            ],
            "stepping into an open folder changes no row"
        );

        descend_selected(&mut app);
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(app.file_tree_state.root_prefix(), "");
        assert_eq!(
            shown(&app),
            vec![
                "src".to_string(),
                "src/tui".to_string(),
                "src/tui/editor.rs".to_string(),
                "src/tui/app".to_string(),
                "Cargo.toml".to_string()
            ]
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src/tui"),
            "the cursor stays on the folder it opened"
        );

        // At the window edge, scope slides to the grandparent and expands the chain down.
        move_selection(&mut app, 2);
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("src/tui/app"));
        descend_selected(&mut app);
        assert_eq!(
            app.file_tree_state.root_prefix(),
            "src",
            "the scope slides to the directory's grandparent"
        );
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            shown(&app),
            vec![
                "src/tui".to_string(),
                "src/tui/editor.rs".to_string(),
                "src/tui/app".to_string(),
                "src/tui/app/mod.rs".to_string()
            ],
            "the target's children are visible in the new scope"
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src/tui/app"),
            "the cursor stays on the directory the scope slid to"
        );

        ascend(&mut app);
        assert_eq!(app.file_tree_state.root_prefix(), "src");
        assert_eq!(
            shown(&app),
            vec![
                "src/tui".to_string(),
                "src/tui/editor.rs".to_string(),
                "src/tui/app".to_string()
            ]
        );
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("src/tui/app"));
        assert!(
            !app.file_tree_state.expanded.contains("src/tui/app"),
            "the directory under the cursor is collapsed"
        );

        ascend(&mut app);
        assert_eq!(app.file_tree_state.root_prefix(), "src");
        assert_eq!(shown(&app), vec!["src/tui".to_string()]);
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("src/tui"));

        // A top-level row slides the scope up, with the old scope root expanded.
        ascend(&mut app);
        assert_eq!(app.file_tree_state.root_prefix(), "");
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            shown(&app),
            vec![
                "src".to_string(),
                "src/tui".to_string(),
                "Cargo.toml".to_string()
            ]
        );
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("src"));

        assert_eq!(
            client.requested_prefixes(),
            vec![
                "".to_string(),
                "".to_string(),
                "".to_string(),
                "src".to_string(),
                "".to_string()
            ],
            "the scope travels with the request, and only the slides change it"
        );
    }

    #[test]
    fn rebuild_without_a_command_channel_fails_explicitly_without_requesting() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_root(root.path());
        assert!(app.tui_cmd_tx.is_none());

        rebuild(&mut app);

        let FileTreeStatus::Error(message) = &app.file_tree_state.status else {
            panic!(
                "expected an explicit error, got {:?}",
                app.file_tree_state.status
            );
        };
        assert!(
            message.contains("command channel"),
            "the error must say what is missing, got: {message}"
        );
        assert!(
            app.file_tree_state.nodes.is_empty(),
            "no request may issue on the event loop"
        );
    }

    #[test]
    fn rebuild_without_a_core_client_fails_explicitly_with_no_local_fallback() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(root.path().join("local-only.txt"), b"x").expect("write");
        let mut app = app_with_root(root.path());
        let (tx, _rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        assert!(app.core_client.is_none());

        rebuild(&mut app);

        let FileTreeStatus::Error(message) = &app.file_tree_state.status else {
            panic!(
                "a missing core client must fail closed, got {:?}",
                app.file_tree_state.status
            );
        };
        assert!(
            message.contains("no local fallback"),
            "the error must disclaim the local fallback, got: {message}"
        );
        assert!(
            app.file_tree_state.nodes.is_empty(),
            "a present local file must never render without the daemon"
        );
        assert_eq!(app.task_registry.active_count(), 0, "no request may spawn");
    }

    /// Remote-only case: the workspace root does not exist on this host, yet
    /// the daemon listing renders.
    #[tokio::test]
    async fn rebuild_lists_through_the_daemon_for_a_remote_only_root() {
        let missing = std::path::PathBuf::from("/nonexistent-workspace-root-for-test");
        let (mut app, _client) = app_with_listing_client(
            &missing,
            FakeListingClient::ready_listing("workspace-test", &["daemon.txt"]),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);

        rebuild_once(&mut app, &mut rx).await;

        assert_eq!(app.file_tree_state.status, FileTreeStatus::Ready);
        assert!(
            app.file_tree_state
                .rows()
                .iter()
                .any(|row| row.name == "daemon.txt"),
            "the daemon listing must render for a remote-only root"
        );
    }

    /// Decoy proof: a same-spelled local directory exists, but only daemon-origin
    /// entries render; the local tree is never scanned.
    #[tokio::test]
    async fn daemon_listing_never_reads_the_local_decoy_tree() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(root.path().join("local-decoy.txt"), b"x").expect("write");
        let (mut app, _client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["daemon-only.txt"]),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);

        rebuild_once(&mut app, &mut rx).await;

        let rows = app.file_tree_state.rows();
        assert!(
            rows.iter().any(|row| row.name == "daemon-only.txt"),
            "daemon entries must render"
        );
        assert!(
            rows.iter().all(|row| row.name != "local-decoy.txt"),
            "the local decoy must never render"
        );
    }

    /// Scope fencing: a daemon answer keyed to another workspace
    /// (`workspace-foreign` for a `workspace-test` tab) is discarded loudly.
    #[tokio::test]
    async fn listing_for_another_workspace_is_discarded_without_rendering() {
        let root = tempfile::tempdir().expect("tempdir");
        let foreign = FakeListingClient::ready_listing("workspace-foreign", &["foreign.txt"]);
        let (mut app, _client) = app_with_listing_client(root.path(), foreign);
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);

        rebuild_once(&mut app, &mut rx).await;

        let FileTreeStatus::Error(message) = &app.file_tree_state.status else {
            panic!(
                "a foreign-workspace answer must fail closed, got {:?}",
                app.file_tree_state.status
            );
        };
        assert!(
            message.contains("different workspace"),
            "the error must name the scope mismatch, got: {message}"
        );
        assert!(
            app.file_tree_state
                .rows()
                .iter()
                .all(|row| row.name != "foreign.txt"),
            "foreign entries must never render"
        );
    }

    /// Advisory statuses stay visible with an explicit reason, never a silent empty tree.
    #[tokio::test]
    async fn busy_and_unavailable_answer_with_visible_reasons() {
        let root = tempfile::tempdir().expect("tempdir");
        for (status, needle) in [
            (WorkspaceDirectoryListStatusDto::Busy, "busy"),
            (WorkspaceDirectoryListStatusDto::Unavailable, "unavailable"),
        ] {
            let (mut app, _client) = app_with_listing_client(
                root.path(),
                WorkspaceDirectoryListResultDto {
                    workspace_id: "workspace-test".to_owned(),
                    prefix: String::new(),
                    nodes: Vec::new(),
                    truncated: false,
                    truncated_reason: None,
                    examined: 0,
                    status,
                },
            );
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            app.tui_cmd_tx = Some(tx);

            rebuild_once(&mut app, &mut rx).await;

            let reason = app.file_tree_state.truncated.clone();
            assert!(
                reason.as_deref().is_some_and(|r| r.contains(needle)),
                "{status:?} must carry a visible reason, got {reason:?}"
            );
            assert!(
                app.file_tree_state.nodes.is_empty(),
                "no entries may render for {status:?}"
            );
        }
    }

    /// Transport failures, daemon errors and unexpected responses are explicit errors,
    /// never a silent empty tree or local fallback.
    #[tokio::test]
    async fn daemon_errors_fail_closed_with_no_local_fallback() {
        /// Scripted daemon that answers with one canned outcome.
        enum Outcome {
            TransportFailure,
            DaemonError,
            UnexpectedVariant,
        }

        struct FailingClient(Mutex<VecDeque<Outcome>>);

        #[async_trait::async_trait]
        impl codegg::core::CoreClient for FailingClient {
            async fn request(
                &self,
                _request: codegg_protocol::core::RequestEnvelope<
                    codegg::protocol::core::CoreRequest,
                >,
            ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
                match self.0.lock().expect("outcomes lock").pop_front() {
                    Some(Outcome::TransportFailure) => Err(codegg::error::AppError::Other(
                        anyhow::anyhow!("daemon socket closed"),
                    )),
                    Some(Outcome::DaemonError) => Ok(codegg::protocol::core::CoreResponse::Error {
                        code: "document_not_found".to_string(),
                        message: "workspace not found".to_string(),
                    }),
                    Some(Outcome::UnexpectedVariant) => {
                        Ok(codegg::protocol::core::CoreResponse::Ack)
                    }
                    None => Err(codegg::error::AppError::Other(anyhow::anyhow!(
                        "no scripted outcome"
                    ))),
                }
            }

            fn subscribe(
                &self,
            ) -> tokio::sync::mpsc::Receiver<
                codegg_protocol::core::EventEnvelope<codegg_protocol::core::CoreEvent>,
            > {
                let (_tx, rx) = tokio::sync::mpsc::channel(1);
                rx
            }
        }

        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(root.path().join("local-only.txt"), b"x").expect("write");
        for outcome in [
            Outcome::TransportFailure,
            Outcome::DaemonError,
            Outcome::UnexpectedVariant,
        ] {
            let mut app = app_with_root(root.path());
            let client = std::sync::Arc::new(FailingClient(Mutex::new(VecDeque::from([outcome]))));
            app.set_core_client(client);
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            app.tui_cmd_tx = Some(tx);

            rebuild_once(&mut app, &mut rx).await;

            let FileTreeStatus::Error(message) = &app.file_tree_state.status else {
                panic!(
                    "daemon failures must fail closed, got {:?}",
                    app.file_tree_state.status
                );
            };
            assert!(
                message.contains("no local fallback"),
                "the error must disclaim the local fallback, got: {message}"
            );
            assert!(
                app.file_tree_state.nodes.is_empty(),
                "a present local file must never render on daemon failure"
            );
        }
    }

    #[tokio::test]
    async fn a_completion_from_before_a_project_switch_is_refused() {
        let first = tempfile::tempdir().expect("tempdir");
        let second = tempfile::tempdir().expect("tempdir");

        let (mut app, _client) = app_with_listing_client(
            first.path(),
            FakeListingClient::ready_listing("workspace-test", &["from-first.txt"]),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        rebuild(&mut app);
        let first_completion = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("the first request completes")
            .expect("channel open");
        let crate::app::TuiCommand::FileTreeListed {
            request_id,
            generation,
            root,
            listing,
        } = first_completion
        else {
            panic!("expected a FileTreeListed completion");
        };

        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "second".into());
        tab.project_id = Some("project-second".into());
        tab.workspace_id = Some("workspace-second".into());
        tab.workspace_root = Some(second.path().to_path_buf());
        app.project_tabs.add_and_activate(tab);
        rebuild(&mut app);

        apply_listing(&mut app, request_id, generation, root, listing);
        assert!(
            app.file_tree_state
                .rows()
                .iter()
                .all(|row| row.name != "from-first.txt"),
            "a listing from before the switch must never render"
        );
    }

    #[tokio::test]
    async fn a_hundred_rapid_rebuilds_keep_one_live_task() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["file.txt"]),
        );
        let (tx, _rx) = tokio::sync::mpsc::channel(256);
        app.tui_cmd_tx = Some(tx);
        // Keep the receiver alive so completions can land without pumping the loop.

        let before = app.file_tree_state.generation;
        // Hold the first round-trip unread to keep admission held.
        for _ in 0..100 {
            rebuild(&mut app);
        }
        assert_eq!(app.file_tree_state.generation, before + 100);
        assert_eq!(
            app.task_registry.active_count(),
            1,
            "the hard concurrency limit is one live FileTree task"
        );
        let _ = client;
    }

    /// Single-flight proof over the daemon transport: one held round-trip plus
    /// 100 rebuilds yields one active waiter, one queued latest intent, a
    /// `Waiting` state, and no second concurrent request.
    #[tokio::test]
    async fn c004_held_scan_plus_100_rebuilds_keeps_one_worker_one_pending() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["file.txt"]),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        app.tui_cmd_tx = Some(tx);

        rebuild(&mut app);
        assert!(app.file_tree_coordinator.has_active());
        let first_generation = app.file_tree_state.generation;

        for _ in 0..100 {
            rebuild(&mut app);
        }
        assert_eq!(app.file_tree_state.generation, first_generation + 100);
        assert_eq!(
            app.task_registry.active_count(),
            1,
            "only the first rebuild may issue while it is held"
        );
        assert!(app.file_tree_coordinator.has_active());
        assert!(app.file_tree_coordinator.has_queued());
        assert_eq!(app.file_tree_coordinator.superseded_count(), 100);
        assert_eq!(
            app.file_tree_coordinator
                .pending()
                .expect("pending")
                .generation,
            app.file_tree_state.generation,
            "only the latest intent survives"
        );
        assert_eq!(
            app.file_tree_state.status,
            FileTreeStatus::Waiting,
            "the newest request must report waiting, not silent loading"
        );
        // peak <= 1 proves no second concurrent daemon request issued.
        assert!(
            app.file_tree_coordinator.running_scan_count() <= 1,
            "running must be 0 or 1, got {}",
            app.file_tree_coordinator.running_scan_count()
        );
        assert!(
            app.file_tree_coordinator.peak_running() <= 1,
            "peak concurrent requests must be <= 1, got {}",
            app.file_tree_coordinator.peak_running()
        );

        let first = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("first completion arrives")
            .expect("channel open");
        match first {
            crate::app::TuiCommand::FileTreeListed {
                request_id,
                generation,
                root: completed_root,
                listing,
            } => apply_listing(&mut app, request_id, generation, completed_root, listing),
            crate::app::TuiCommand::FileTreeFailed {
                request_id,
                generation,
                root: completed_root,
                message,
            } => apply_failure(&mut app, request_id, generation, completed_root, message),
            other => panic!("expected a file-tree completion, got {other:?}"),
        }
        assert!(app.file_tree_coordinator.has_active());
        assert!(!app.file_tree_coordinator.has_queued());
        assert_eq!(app.file_tree_state.status, FileTreeStatus::Loading);

        let second = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("pending completion arrives")
            .expect("channel open");
        let crate::app::TuiCommand::FileTreeListed {
            request_id,
            generation,
            root: completed_root,
            listing,
        } = second
        else {
            panic!("expected a FileTreeListed completion");
        };
        apply_listing(&mut app, request_id, generation, completed_root, listing);
        assert_eq!(app.file_tree_state.status, FileTreeStatus::Ready);
        assert!(
            app.file_tree_state
                .rows()
                .iter()
                .any(|row| row.name == "file.txt"),
            "the latest valid tree must render"
        );
        assert!(
            app.file_tree_coordinator.peak_running() <= 1,
            "peak must stay <= 1 across the handoff, got {}",
            app.file_tree_coordinator.peak_running()
        );
        assert!(
            !app.file_tree_coordinator.diagnostics().contains("file.txt"),
            "diagnostics must not leak names"
        );
        assert_eq!(
            client.requests.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "exactly two daemon requests issued: the held first plus the driven pending"
        );
    }

    /// Project switch: a held A request plus a B rebuild shows only B; late A
    /// is discarded, and `/files` sees the same generation-guarded state.
    #[tokio::test]
    async fn c004_switch_from_a_to_b_shows_only_b() {
        let first = tempfile::tempdir().expect("tempdir");
        let second = tempfile::tempdir().expect("tempdir");

        let (mut app, _client) = app_with_listing_client(
            first.path(),
            FakeListingClient::ready_listing("workspace-test", &["from-first.txt"]),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        rebuild(&mut app);

        // Switch workspaces before A completes; B queues behind A and is fenced by generation/root.
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "second".into());
        tab.project_id = Some("project-test".into());
        tab.workspace_id = Some("workspace-test".into());
        tab.workspace_root = Some(second.path().to_path_buf());
        app.project_tabs.add_and_activate(tab);
        rebuild(&mut app);
        assert_eq!(app.file_tree_state.status, FileTreeStatus::Waiting);
        assert!(app.file_tree_coordinator.has_queued());

        let stale = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("A completes")
            .expect("channel open");
        let crate::app::TuiCommand::FileTreeListed {
            request_id,
            generation,
            root,
            listing,
        } = stale
        else {
            panic!("expected a FileTreeListed completion");
        };
        apply_listing(&mut app, request_id, generation, root, listing);
        assert!(
            app.file_tree_state
                .rows()
                .iter()
                .all(|row| row.name != "from-first.txt"),
            "late A must never render after the switch"
        );

        let current = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("B completes")
            .expect("channel open");
        let crate::app::TuiCommand::FileTreeListed {
            request_id,
            generation,
            root,
            listing,
        } = current
        else {
            panic!("expected a FileTreeListed completion");
        };
        apply_listing(&mut app, request_id, generation, root, listing);
        assert!(
            app.file_tree_state
                .rows()
                .iter()
                .any(|row| row.name == "from-first.txt"),
            "B renders the current workspace binding"
        );
        assert!(
            app.file_tree_coordinator.peak_running() <= 1,
            "peak must stay <= 1 across the switch"
        );
        let dialog_rows = app.file_tree_state.rows();
        assert!(
            dialog_rows.iter().any(|row| row.name == "from-first.txt"),
            "/files and Ctrl+T share the one guarded state"
        );
    }

    /// Shutdown clears admission and discards a late completion without
    /// relaunching; it never claims the worker was joined.
    #[tokio::test]
    async fn c004_shutdown_discards_late_completion_without_relaunch() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["file.txt"]),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        rebuild(&mut app);
        assert!(app.file_tree_coordinator.has_active());

        // Shutdown force-clears active and aborts waiters; an in-flight round-trip is not joined.
        app.prepare_shutdown();
        assert!(!app.file_tree_coordinator.has_active());
        assert!(!app.file_tree_coordinator.has_queued());

        // A late completion mismatches and is discarded without relaunch.
        let late = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await;
        if let Ok(Some(msg)) = late {
            match msg {
                crate::app::TuiCommand::FileTreeListed {
                    request_id,
                    generation,
                    root,
                    listing,
                } => apply_listing(&mut app, request_id, generation, root, listing),
                crate::app::TuiCommand::FileTreeFailed {
                    request_id,
                    generation,
                    root,
                    message,
                } => apply_failure(&mut app, request_id, generation, root, message),
                other => panic!("expected a file-tree completion, got {other:?}"),
            }
            assert!(
                !app.file_tree_coordinator.has_active(),
                "shutdown must not resurrect a request"
            );
            assert!(
                !app.file_tree_coordinator.has_queued(),
                "shutdown must not queue"
            );
            assert_eq!(
                app.task_registry.active_count(),
                0,
                "no new worker may spawn after shutdown"
            );
        }
        assert!(
            app.file_tree_coordinator.peak_running() <= 1,
            "peak must stay <= 1 through shutdown"
        );
    }

    /// Truncated panic-converted completion still releases the permit and
    /// drives the queued latest intent.
    #[tokio::test]
    async fn c004_truncated_panic_completion_still_drives_pending() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["file.txt"]),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);

        rebuild(&mut app);
        assert!(!app.file_tree_coordinator.has_queued());
        let (first_gen, first_req) = {
            (
                app.file_tree_state.generation,
                app.file_tree_state.request.request_id(),
            )
        };
        rebuild(&mut app);
        assert!(app.file_tree_coordinator.has_queued());

        // Simulate panic conversion with a truncated listing and the same fence.
        let panic_listing = crate::file_tree::TreeListing {
            truncated: true,
            truncated_reason: Some("tree walk task was aborted".to_string()),
            ..Default::default()
        };
        // Drain the real first completion unread; drive with the synthetic truncated one.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("first completion arrives");
        apply_listing(
            &mut app,
            first_req,
            first_gen,
            root.path().to_path_buf(),
            panic_listing,
        );
        assert!(
            app.file_tree_coordinator.has_active(),
            "a panic-converted completion must still promote the pending request"
        );

        let second = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("pending completes")
            .expect("channel open");
        let crate::app::TuiCommand::FileTreeListed {
            request_id,
            generation,
            root: completed_root,
            listing,
        } = second
        else {
            panic!("expected a FileTreeListed completion");
        };
        apply_listing(&mut app, request_id, generation, completed_root, listing);
        assert_eq!(app.file_tree_state.status, FileTreeStatus::Ready);
        assert!(app.file_tree_coordinator.peak_running() <= 1);
    }

    /// A wire-cap empty listing stays visibly truncated, distinct from an
    /// empty project.
    #[test]
    fn c006_wire_cap_empty_truncated_stays_visible_not_empty_success() {
        use codegg_protocol::document::{
            WorkspaceDirectoryListResultDto, WorkspaceDirectoryListStatusDto,
        };

        let emptied = WorkspaceDirectoryListResultDto {
            workspace_id: "workspace-test".to_owned(),
            prefix: String::new(),
            nodes: Vec::new(),
            truncated: true,
            truncated_reason: Some(
                "listing trimmed to fit the 524288-byte response budget".to_owned(),
            ),
            examined: 10_000,
            status: WorkspaceDirectoryListStatusDto::Ready,
        };
        let rendered = listing_from_daemon(&emptied);
        assert!(rendered.nodes.is_empty());
        assert!(
            rendered.truncated,
            "wire-cap empty must stay truncated, never silent empty"
        );
        assert!(
            rendered
                .truncated_reason
                .as_deref()
                .is_some_and(|r| r.contains("response budget")),
            "the wire-cap reason must reach the pane, got {:?}",
            rendered.truncated_reason
        );

        let genuinely_empty = WorkspaceDirectoryListResultDto {
            workspace_id: "workspace-test".to_owned(),
            prefix: String::new(),
            nodes: Vec::new(),
            truncated: false,
            truncated_reason: None,
            examined: 3,
            status: WorkspaceDirectoryListStatusDto::Ready,
        };
        let rendered_empty = listing_from_daemon(&genuinely_empty);
        assert!(rendered_empty.nodes.is_empty());
        assert!(
            !rendered_empty.truncated,
            "genuinely empty must not claim truncation"
        );
        assert!(rendered_empty.truncated_reason.is_none());
    }

    /// A key event with no modifiers.
    fn key(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE)
    }

    /// One node of a hand-built listing.
    fn node(
        path: &str,
        depth: usize,
        kind: TreeNodeKind,
        children: Option<Vec<crate::file_tree::TreeNode>>,
    ) -> crate::file_tree::TreeNode {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        crate::file_tree::TreeNode {
            name,
            path: path.to_string(),
            depth,
            kind,
            children,
        }
    }

    /// An app whose tree shows `nodes` and holds the focus.
    fn app_with_tree(root: &std::path::Path, nodes: Vec<crate::file_tree::TreeNode>) -> App {
        let mut app = app_with_root(root);
        apply_listing_to_tree(&mut app, root, nodes);
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app
    }

    /// Put `nodes` in the pane, as a completed daemon listing would.
    fn apply_listing_to_tree(
        app: &mut App,
        root: &std::path::Path,
        nodes: Vec<crate::file_tree::TreeNode>,
    ) {
        let listing = crate::file_tree::TreeListing {
            nodes,
            examined: 0,
            ..Default::default()
        };
        let (generation, request_id) = app.file_tree_state.begin_rebuild(root.to_path_buf());
        assert!(app.file_tree_state.apply_listing(
            generation,
            request_id,
            root.to_path_buf(),
            listing
        ));
    }

    /// Panel insert mode: printable keys filter, navigation stops, and the
    /// filter survives leaving insert mode.
    #[test]
    fn the_panel_filter_is_typed_in_insert_mode_and_survives_esc() {
        use crossterm::event::KeyCode;
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_tree(
            root.path(),
            vec![
                node("Main.rs", 1, TreeNodeKind::File, None),
                node("other.txt", 1, TreeNodeKind::File, None),
            ],
        );
        assert_eq!(app.file_tree_state.rows().len(), 2);

        assert!(handle_panel_key(&mut app, key(KeyCode::Char('i'))));
        assert_eq!(app.file_tree_state.panel_mode, TreePanelMode::Insert);
        assert_eq!(
            app.ui_state.input_mode,
            crate::input::InputMode::Normal,
            "the composer badge must not report a panel-local insert"
        );

        assert!(handle_panel_key(&mut app, key(KeyCode::Char('m'))));
        assert!(handle_panel_key(&mut app, key(KeyCode::Char('a'))));
        assert_eq!(app.file_tree_state.filter, "ma");
        assert_eq!(
            app.file_tree_state.rows().len(),
            1,
            "the filter narrows the rows the pane shows"
        );

        assert!(handle_panel_key(&mut app, key(KeyCode::Char('j'))));
        assert_eq!(app.file_tree_state.filter, "maj");

        assert!(handle_panel_key(&mut app, key(KeyCode::Backspace)));
        assert_eq!(app.file_tree_state.filter, "ma");

        assert!(handle_panel_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(app.file_tree_state.panel_mode, TreePanelMode::Normal);
        assert_eq!(app.file_tree_state.filter, "ma", "the filter survives");
        assert_eq!(
            app.file_tree_state.rows().len(),
            1,
            "and so does the filter"
        );
    }

    /// `Enter` twice is a round trip: open, then close, cursor unmoved.
    #[tokio::test]
    async fn enter_on_a_directory_toggles_in_place() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client) =
            app_with_listing_client(root.path(), root_listing_with_a_directory());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        rebuild_once(&mut app, &mut rx).await;
        app.file_tree_state.selected = Some("src".to_string());

        toggle_selected(&mut app);
        assert!(
            app.file_tree_state.expanded.contains("src"),
            "the directory is opened"
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "the cursor stays on the folder, which a bare toggle never did"
        );
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "the relist keeps the cursor on the folder"
        );

        toggle_selected(&mut app);
        assert!(
            !app.file_tree_state.expanded.contains("src"),
            "the second press closes the folder"
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src"),
            "and the cursor is still on the folder, one row down from where it started"
        );

        descend_to(&mut app, "src");
        app.file_tree_state.expand_in_place("src");
        descend_to(&mut app, "src");
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("src/lib.rs"),
            "an open folder is entered by `l`, not by `Enter`"
        );
    }

    /// Opening a file hands focus to the editor only once the document is attached.
    #[tokio::test]
    async fn opening_a_file_hands_the_keyboard_to_the_editor_after_the_open_succeeds() {
        use crate::editor::EditorMode;
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["lib.rs"]),
        );
        let (tx, _rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("lib.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("lib.rs".to_string());

        toggle_selected(&mut app);
        assert!(
            app.ui_state.tree_focused,
            "the keyboard waits for the document to arrive"
        );
        assert_eq!(
            app.file_tree_state.pending_editor_handoff.as_deref(),
            Some("lib.rs"),
            "the handoff is pending"
        );

        // The handoff overrides an editor already in Insert to Normal.
        let session = app
            .editor_state
            .session
            .as_mut()
            .expect("the open installed a session");
        session.presentation_mut().mode = EditorMode::Insert;

        // The /files box must close so it does not cover the opened document.
        app.open_dialog(crate::app::Dialog::Files);
        complete_editor_open_handoff(&mut app, true);
        assert!(
            app.focus_manager.active_dialog_type()
                != crate::components::component::DialogType::Files,
            "opening a document must put the /files box away"
        );
        assert!(
            !app.ui_state.tree_focused,
            "the keyboard belongs to the editor now"
        );
        assert_eq!(
            app.editor_state
                .session
                .as_ref()
                .expect("the session is still there")
                .presentation()
                .mode,
            EditorMode::Normal,
            "the editor is in Normal, not merely out of Insert"
        );
        assert_eq!(app.ui_state.input_mode, crate::input::InputMode::Normal);
        assert!(app.file_tree_state.pending_editor_handoff.is_none());
    }

    /// A failed open keeps the keyboard in the tree.
    #[tokio::test]
    async fn a_failed_open_keeps_the_keyboard_in_the_tree() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["lib.rs"]),
        );
        let (tx, _rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("lib.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("lib.rs".to_string());

        toggle_selected(&mut app);
        complete_editor_open_handoff(&mut app, false);

        assert!(
            app.ui_state.tree_focused,
            "a failed open does not move the keyboard"
        );
        assert!(app.file_tree_state.pending_editor_handoff.is_none());
    }

    /// The side panel is a **second** holder of the keyboard.
    #[tokio::test]
    async fn the_editor_handoff_releases_the_docked_panel() {
        use crate::editor::EditorMode;
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client) = app_with_listing_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["lib.rs"]),
        );
        let (tx, _rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("lib.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("lib.rs".to_string());
        app.panel_host.adopt(
            crate::panels::SidePanelId::Files,
            Box::new(crate::components::dialogs::files::FilesDialog::new(
                std::sync::Arc::clone(&app.ui_state.theme),
            )),
        );
        assert!(
            app.panel_host.focus(),
            "the docked panel takes the keyboard"
        );
        assert!(app.panel_host.is_focused(), "the panel holds it");

        toggle_selected(&mut app);
        assert_eq!(
            app.editor_state
                .session
                .as_ref()
                .expect("the open installed a session")
                .presentation()
                .mode,
            EditorMode::Normal,
            "the document lands in Normal: a finding, not a defect"
        );
        complete_editor_open_handoff(&mut app, true);

        assert!(
            !app.panel_host.is_focused(),
            "the handoff released the docked panel: the editor has the keyboard"
        );
        assert!(
            !app.ui_state.tree_focused,
            "the handoff released the tree pane too"
        );
        assert_eq!(
            app.editor_state
                .session
                .as_ref()
                .expect("the session is still there")
                .presentation()
                .mode,
            EditorMode::Normal,
            "the editor is in Normal, not merely out of Insert"
        );
    }

    /// The exit verb never pops an unrelated modal.
    #[test]
    fn the_files_exit_verb_leaves_an_unrelated_modal_alone() {
        use crate::components::component::DialogType;
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_root(root.path());

        app.focus_manager.push(Box::new(
            crate::components::dialogs::files::FilesDialog::new(std::sync::Arc::clone(
                &app.ui_state.theme,
            )),
        ));
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            DialogType::Files,
            "the box is mounted"
        );

        app.open_dialog(crate::app::Dialog::Tree);
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            DialogType::Tree,
            "the unrelated modal is on top"
        );

        close_files_box(&mut app);

        assert_eq!(
            app.focus_manager.active_dialog_type(),
            DialogType::Tree,
            "the exit verb popped nothing: the unrelated modal is still mounted"
        );
        assert_eq!(app.focus_manager.len(), 2, "both modals are still mounted");
    }

    use codegg_protocol::workspace_files::{
        WorkspaceFileMutationOutcomeDto, WorkspaceFileMutationRequestDto,
        WorkspaceFileMutationResultDto, WorkspaceFileOperationDto, WorkspaceFileRedoRequestDto,
        WorkspaceFileUndoRequestDto,
    };
    use crossterm::event::KeyCode;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum RecordedRequest {
        List {
            workspace_id: String,
            prefix: String,
        },
        Mutation(WorkspaceFileMutationRequestDto),
        Undo(WorkspaceFileUndoRequestDto),
        Redo(WorkspaceFileRedoRequestDto),
    }

    #[derive(Debug, Clone)]
    enum ScriptedAnswer {
        Result(WorkspaceFileMutationResultDto),
        Error { code: String, message: String },
        Unexpected,
        Transport(String),
    }

    /// Scripted daemon for file mutations; never touches the filesystem.
    struct MutationClient {
        listing: Mutex<WorkspaceDirectoryListResultDto>,
        requests: Mutex<Vec<RecordedRequest>>,
        answer: Mutex<ScriptedAnswer>,
    }

    impl MutationClient {
        fn new(listing: WorkspaceDirectoryListResultDto) -> Self {
            Self {
                listing: Mutex::new(listing),
                requests: Mutex::new(Vec::new()),
                answer: Mutex::new(ScriptedAnswer::Result(completed_result(None, false, false))),
            }
        }

        fn set_listing(&self, listing: WorkspaceDirectoryListResultDto) {
            *self.listing.lock().expect("listing lock") = listing;
        }

        fn set_answer(&self, answer: ScriptedAnswer) {
            *self.answer.lock().expect("answer lock") = answer;
        }

        fn recorded(&self) -> Vec<RecordedRequest> {
            self.requests.lock().expect("requests lock").clone()
        }

        fn mutations(&self) -> Vec<WorkspaceFileOperationDto> {
            self.recorded()
                .into_iter()
                .filter_map(|request| match request {
                    RecordedRequest::Mutation(request) => Some(request.operation),
                    _ => None,
                })
                .collect()
        }

        fn list_prefixes(&self) -> Vec<String> {
            self.recorded()
                .into_iter()
                .filter_map(|request| match request {
                    RecordedRequest::List { prefix, .. } => Some(prefix),
                    _ => None,
                })
                .collect()
        }

        fn scripted_response(
            &self,
        ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
            let answer = self.answer.lock().expect("answer lock").clone();
            match answer {
                ScriptedAnswer::Result(result) => Ok(
                    codegg::protocol::core::CoreResponse::WorkspaceFileMutationResult { result },
                ),
                ScriptedAnswer::Error { code, message } => {
                    Ok(codegg::protocol::core::CoreResponse::Error { code, message })
                }
                ScriptedAnswer::Unexpected => Ok(
                    codegg::protocol::core::CoreResponse::WorkspaceDirectoryList {
                        result: FakeListingClient::ready_listing("other-workspace", &[]),
                    },
                ),
                ScriptedAnswer::Transport(message) => {
                    Err(codegg::error::AppError::Other(anyhow::anyhow!(message)))
                }
            }
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for MutationClient {
        async fn request(
            &self,
            request: codegg_protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
        ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
            use codegg::protocol::core::CoreRequest;
            use codegg::protocol::core::CoreResponse;
            let response = match request.payload {
                CoreRequest::WorkspaceDirectoryList { request } => {
                    self.requests
                        .lock()
                        .expect("requests lock")
                        .push(RecordedRequest::List {
                            workspace_id: request.workspace_id.clone(),
                            prefix: request.prefix.clone(),
                        });
                    CoreResponse::WorkspaceDirectoryList {
                        result: self.listing.lock().expect("listing lock").clone(),
                    }
                }
                CoreRequest::WorkspaceFileMutation { request } => {
                    self.requests
                        .lock()
                        .expect("requests lock")
                        .push(RecordedRequest::Mutation(request));
                    self.scripted_response()?
                }
                CoreRequest::WorkspaceFileUndo { request } => {
                    self.requests
                        .lock()
                        .expect("requests lock")
                        .push(RecordedRequest::Undo(request));
                    self.scripted_response()?
                }
                CoreRequest::WorkspaceFileRedo { request } => {
                    self.requests
                        .lock()
                        .expect("requests lock")
                        .push(RecordedRequest::Redo(request));
                    self.scripted_response()?
                }
                _ => CoreResponse::Error {
                    code: "unsupported_in_test".to_string(),
                    message: "scripted mutation client".to_string(),
                },
            };
            Ok(response)
        }

        fn subscribe(
            &self,
        ) -> tokio::sync::mpsc::Receiver<
            codegg_protocol::core::EventEnvelope<codegg_protocol::core::CoreEvent>,
        > {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    fn completed_result(
        path: Option<&str>,
        undo_available: bool,
        redo_available: bool,
    ) -> WorkspaceFileMutationResultDto {
        WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: None,
            path: path.map(str::to_owned),
            message: None,
            undo_available,
            redo_available,
        }
    }

    fn app_with_mutation_client(
        root: &std::path::Path,
        listing: WorkspaceDirectoryListResultDto,
    ) -> (
        App,
        std::sync::Arc<MutationClient>,
        tokio::sync::mpsc::Receiver<crate::app::TuiCommand>,
    ) {
        let mut app = app_with_root(root);
        let client = std::sync::Arc::new(MutationClient::new(listing));
        app.set_core_client(client.clone());
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        (app, client, rx)
    }

    async fn drain_mutation_completion(
        app: &mut App,
        rx: &mut tokio::sync::mpsc::Receiver<crate::app::TuiCommand>,
    ) {
        loop {
            let completion = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
                .await
                .expect("the mutation round-trip completes")
                .expect("channel open");
            match completion {
                crate::app::TuiCommand::WorkspaceChangesLoaded {
                    generation,
                    project_id,
                    workspace_id,
                    result,
                    error,
                } => crate::commands::workspace_changes::apply_loaded(
                    app,
                    generation,
                    project_id,
                    workspace_id,
                    result,
                    error,
                ),
                crate::app::TuiCommand::WorkspaceFileMutationFinished {
                    request_id,
                    serial,
                    root,
                    result,
                    error,
                } => {
                    apply_workspace_file_mutation(app, request_id, serial, root, result, error);
                    return;
                }
                other => panic!("expected a workspace file completion, got {other:?}"),
            }
        }
    }

    fn type_inline(app: &mut App, name: &str) {
        for character in name.chars() {
            inline_edit_push(app, character);
        }
    }

    fn latest_toast(app: &App) -> String {
        app.messages_state
            .toasts
            .history()
            .next()
            .map(|record| record.message.clone())
            .unwrap_or_default()
    }

    fn shifted(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::SHIFT)
    }

    #[tokio::test]
    async fn inline_create_emits_daemon_mutations_for_root_and_selected_directory() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) =
            app_with_mutation_client(root.path(), root_listing_with_a_directory());
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![
                node(
                    "src",
                    1,
                    TreeNodeKind::Directory,
                    Some(vec![node("src/lib.rs", 2, TreeNodeKind::File, None)]),
                ),
                node("top.rs", 1, TreeNodeKind::File, None),
            ],
        );
        app.file_tree_state.visible = true;

        app.file_tree_state.selected = Some("top.rs".to_string());
        start_new_file(&mut app);
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| (edit.kind, edit.parent.as_str())),
            Some((InlineEditKind::NewFile, "")),
            "a selected file opens the field in its parent directory"
        );
        type_inline(&mut app, "alpha.rs");
        submit_inline_edit(&mut app);
        assert!(
            app.file_tree_state.inline_edit.is_none(),
            "submitting closes the field"
        );
        drain_mutation_completion(&mut app, &mut rx).await;
        drain_completion(&mut app, &mut rx).await;

        let requests = client.recorded();
        assert!(
            matches!(
                requests.first(),
                Some(RecordedRequest::Mutation(request))
                    if request.project_id == "project-test"
                        && request.workspace_id == "workspace-test"
                        && request.operation
                            == WorkspaceFileOperationDto::CreateFile {
                                relative_path: "alpha.rs".to_string()
                            }
                        && request.request_id == "workspace-file-1"
            ),
            "the create is a typed daemon request with the authority fence: {requests:?}"
        );
        assert_eq!(
            client.list_prefixes(),
            vec!["".to_string()],
            "a completed mutation refreshes the listing"
        );

        app.file_tree_state.selected = Some("src".to_string());
        start_new_directory(&mut app);
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| (edit.kind, edit.parent.as_str())),
            Some((InlineEditKind::NewDirectory, "src"))
        );
        type_inline(&mut app, "nested");
        submit_inline_edit(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        drain_completion(&mut app, &mut rx).await;

        assert_eq!(
            client.mutations(),
            vec![
                WorkspaceFileOperationDto::CreateFile {
                    relative_path: "alpha.rs".to_string()
                },
                WorkspaceFileOperationDto::CreateDirectory {
                    relative_path: "src/nested".to_string()
                },
            ]
        );
        assert_eq!(client.list_prefixes().len(), 2);

        let empty_root = tempfile::tempdir().expect("empty tempdir");
        let mut empty = app_with_tree(empty_root.path(), Vec::new());
        start_new_directory(&mut empty);
        assert_eq!(
            empty
                .file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| (edit.kind, edit.parent.as_str())),
            Some((InlineEditKind::NewDirectory, "")),
            "an empty tree opens the field at the workspace root"
        );
    }

    #[tokio::test]
    async fn completed_mutation_refreshes_and_selects_the_returned_relative_path() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["top.rs"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::CreateFile {
                relative_path: "alpha.rs".to_string(),
            }),
            path: Some("alpha.rs".to_string()),
            message: None,
            undo_available: false,
            redo_available: false,
        }));
        start_new_file(&mut app);
        type_inline(&mut app, "alpha.rs");
        submit_inline_edit(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["alpha.rs", "top.rs"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("alpha.rs"),
            "the relist selects the path the daemon reported"
        );
    }

    #[tokio::test]
    async fn rename_undo_and_redo_emit_typed_requests_and_mirror_availability() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["lib.rs"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("lib.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        app.file_tree_state.selected = Some("lib.rs".to_string());
        app.file_tree_state.mark_paste_source("lib.rs");

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::Rename {
                from: "lib.rs".to_string(),
                to: "lib.rs2".to_string(),
            }),
            path: Some("lib.rs2".to_string()),
            message: None,
            undo_available: true,
            redo_available: false,
        }));
        start_rename(&mut app);
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| (edit.original.clone(), edit.buffer.clone())),
            Some((Some("lib.rs".to_string()), "lib.rs".to_string())),
            "rename starts from the selected row's own name"
        );
        inline_edit_push(&mut app, '2');
        submit_inline_edit(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["lib.rs2"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert!(app.file_tree_state.undo_available);
        assert!(!app.file_tree_state.redo_available);
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("lib.rs2"));
        assert_eq!(app.file_tree_state.paste_source.as_deref(), Some("lib.rs2"));

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::Rename {
                from: "lib.rs".to_string(),
                to: "lib.rs2".to_string(),
            }),
            path: Some("lib.rs".to_string()),
            message: None,
            undo_available: false,
            redo_available: true,
        }));
        undo_file_change(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["lib.rs"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert!(!app.file_tree_state.undo_available);
        assert!(app.file_tree_state.redo_available);
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("lib.rs"));
        assert_eq!(app.file_tree_state.paste_source.as_deref(), Some("lib.rs"));

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::Rename {
                from: "lib.rs".to_string(),
                to: "lib.rs2".to_string(),
            }),
            path: Some("lib.rs2".to_string()),
            message: None,
            undo_available: true,
            redo_available: false,
        }));
        redo_file_change(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["lib.rs2"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert!(app.file_tree_state.undo_available);
        assert!(!app.file_tree_state.redo_available);
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("lib.rs2"));
        assert_eq!(app.file_tree_state.paste_source.as_deref(), Some("lib.rs2"));

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::Copy {
                from: "lib.rs2".to_string(),
                into_directory: String::new(),
            }),
            path: Some("lib.rs2 copy".to_string()),
            message: None,
            undo_available: true,
            redo_available: false,
        }));
        app.file_tree_state.selected = None;
        paste_into_selected(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["lib.rs2", "lib.rs2 copy"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations().last(),
            Some(&WorkspaceFileOperationDto::Copy {
                from: "lib.rs2".to_string(),
                into_directory: String::new(),
            }),
            "paste after rename uses the remapped source"
        );

        let requests = client.recorded();
        assert!(
            matches!(
                requests.first(),
                Some(RecordedRequest::Mutation(request))
                    if request.operation
                        == WorkspaceFileOperationDto::Rename {
                            from: "lib.rs".to_string(),
                            to: "lib.rs2".to_string(),
                        }
                        && request.request_id == "workspace-file-1"
            ),
            "rename sends from plus the new single-component name: {requests:?}"
        );
        assert!(
            matches!(
                requests.get(2),
                Some(RecordedRequest::Undo(request))
                    if request.project_id == "project-test"
                        && request.workspace_id == "workspace-test"
                        && request.request_id == "workspace-file-2"
            ),
            "undo is a typed daemon request: {requests:?}"
        );
        assert!(
            matches!(
                requests.get(4),
                Some(RecordedRequest::Redo(request))
                    if request.project_id == "project-test"
                        && request.workspace_id == "workspace-test"
                        && request.request_id == "workspace-file-3"
            ),
            "redo is a typed daemon request: {requests:?}"
        );
    }

    #[tokio::test]
    async fn blank_cancelled_and_unchanged_names_issue_no_request_and_never_delete() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, _rx) =
            app_with_mutation_client(root.path(), root_listing_with_a_directory());
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![
                node("top.rs", 1, TreeNodeKind::File, None),
                node("dir", 1, TreeNodeKind::Directory, None),
            ],
        );
        app.file_tree_state.visible = true;

        app.file_tree_state.selected = Some("top.rs".to_string());
        start_rename(&mut app);
        for _ in 0.."top.rs".len() {
            inline_edit_backspace(&mut app);
        }
        submit_inline_edit(&mut app);
        assert!(app.file_tree_state.inline_edit.is_none());
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("top.rs"));
        assert!(
            client.recorded().is_empty(),
            "blank rename never sends a request"
        );

        start_new_file(&mut app);
        type_inline(&mut app, "draft.rs");
        assert!(handle_inline_edit_key(&mut app, key(KeyCode::Esc)));
        assert!(app.file_tree_state.inline_edit.is_none());
        assert!(client.recorded().is_empty());

        start_new_directory(&mut app);
        assert!(handle_inline_edit_key(&mut app, key(KeyCode::Enter)));
        assert!(app.file_tree_state.inline_edit.is_none());
        assert!(client.recorded().is_empty());

        start_new_file(&mut app);
        type_inline(&mut app, "   ");
        submit_inline_edit(&mut app);
        assert!(app.file_tree_state.inline_edit.is_none());
        assert!(client.recorded().is_empty());

        app.file_tree_state.selected = Some("dir".to_string());
        start_rename(&mut app);
        submit_inline_edit(&mut app);
        assert!(app.file_tree_state.inline_edit.is_none());
        assert!(client.recorded().is_empty());

        start_rename(&mut app);
        for _ in 0.."dir".len() {
            inline_edit_backspace(&mut app);
        }
        type_inline(&mut app, "bad/name");
        submit_inline_edit(&mut app);
        assert!(
            app.file_tree_state.inline_edit.is_some(),
            "an invalid name keeps the field open"
        );
        assert!(latest_toast(&app).contains("cannot contain"));
        assert!(client.recorded().is_empty());
    }

    #[test]
    fn inline_edit_owns_every_key_before_navigation_and_space_menu() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_tree(
            root.path(),
            vec![
                node("a.rs", 1, TreeNodeKind::File, None),
                node("b.rs", 1, TreeNodeKind::File, None),
            ],
        );
        app.file_tree_state.selected = Some("a.rs".to_string());
        start_new_file(&mut app);

        assert!(handle_inline_edit_key(&mut app, key(KeyCode::Char(' '))));
        assert!(handle_inline_edit_key(&mut app, key(KeyCode::Char('j'))));
        assert!(handle_inline_edit_key(&mut app, key(KeyCode::Char('k'))));
        assert!(handle_inline_edit_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                KeyCode::Char('d'),
                crossterm::event::KeyModifiers::CONTROL
            )
        ));
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| edit.buffer.as_str()),
            Some(" jk"),
            "space is text and navigation keys are characters while naming"
        );
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("a.rs"));
        assert!(!app.ui_state.space_menu.is_open());
        assert!(handle_inline_edit_key(&mut app, key(KeyCode::Esc)));
        assert!(app.file_tree_state.inline_edit.is_none());
    }

    #[tokio::test]
    async fn panel_keys_drive_inline_editing_undo_redo_and_ctrl_r_refresh() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) =
            app_with_mutation_client(root.path(), root_listing_with_a_directory());
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("top.rs".to_string());

        assert!(handle_panel_key(&mut app, key(KeyCode::Char('r'))));
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| edit.kind),
            Some(InlineEditKind::Rename)
        );
        assert!(handle_panel_key(&mut app, key(KeyCode::Esc)));
        assert!(app.file_tree_state.inline_edit.is_none());

        assert!(handle_panel_key(&mut app, key(KeyCode::Char('d'))));
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| edit.kind),
            Some(InlineEditKind::NewDirectory)
        );
        assert!(handle_panel_key(&mut app, key(KeyCode::Char(' '))));
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| edit.buffer.as_str()),
            Some(" "),
            "a space in the inline field is text, never a menu toggle"
        );
        assert!(handle_panel_key(&mut app, key(KeyCode::Esc)));

        assert!(handle_panel_key(&mut app, key(KeyCode::Char('n'))));
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| edit.kind),
            Some(InlineEditKind::NewFile)
        );
        assert!(handle_panel_key(&mut app, key(KeyCode::Esc)));

        assert!(handle_panel_key(&mut app, key(KeyCode::Char('u'))));
        drain_mutation_completion(&mut app, &mut rx).await;
        drain_completion(&mut app, &mut rx).await;
        assert!(matches!(
            client.recorded().last(),
            Some(RecordedRequest::List { .. })
        ));
        let undo_requests: Vec<_> = client
            .recorded()
            .into_iter()
            .filter(|request| matches!(request, RecordedRequest::Undo(_)))
            .collect();
        assert_eq!(undo_requests.len(), 1, "u sends one undo request");

        assert!(handle_panel_key(&mut app, shifted(KeyCode::Char('U'))));
        drain_mutation_completion(&mut app, &mut rx).await;
        drain_completion(&mut app, &mut rx).await;
        let redo_requests: Vec<_> = client
            .recorded()
            .into_iter()
            .filter(|request| matches!(request, RecordedRequest::Redo(_)))
            .collect();
        assert_eq!(redo_requests.len(), 1, "Shift+U sends one redo request");

        let lists_before = client.list_prefixes().len();
        assert!(handle_panel_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                KeyCode::Char('r'),
                crossterm::event::KeyModifiers::CONTROL
            )
        ));
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.list_prefixes().len(),
            lists_before + 1,
            "Ctrl+r keeps refresh reachable after r became rename"
        );
    }

    #[tokio::test]
    async fn daemon_refusal_and_transport_failure_report_toasts_and_leave_the_listing() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) =
            app_with_mutation_client(root.path(), root_listing_with_a_directory());
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::AlreadyExists,
            operation: Some(WorkspaceFileOperationDto::CreateFile {
                relative_path: "top.rs".to_string(),
            }),
            path: Some("top.rs".to_string()),
            message: Some("a file or directory already exists at that path".to_string()),
            undo_available: false,
            redo_available: false,
        }));
        start_new_file(&mut app);
        type_inline(&mut app, "top.rs");
        submit_inline_edit(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        let toast = latest_toast(&app);
        assert!(toast.contains("already exists"), "got {toast:?}");
        assert!(
            toast.contains("top.rs"),
            "the refusal names the workspace-relative path: {toast:?}"
        );
        assert!(
            !toast.contains(root.path().to_str().expect("root path")),
            "no absolute daemon path appears in a refusal: {toast:?}"
        );
        assert!(
            client.list_prefixes().is_empty(),
            "a refusal leaves the listing in place"
        );
        assert_eq!(app.file_tree_state.rows().len(), 1);

        client.set_answer(ScriptedAnswer::Transport("connection reset".to_string()));
        start_new_file(&mut app);
        type_inline(&mut app, "other.rs");
        submit_inline_edit(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        let toast = latest_toast(&app);
        assert!(toast.contains("File operation failed"), "got {toast:?}");
        assert!(toast.contains("connection reset"), "got {toast:?}");
        assert!(client.list_prefixes().is_empty());
        assert_eq!(app.file_tree_state.rows().len(), 1);
    }

    #[tokio::test]
    async fn older_daemon_error_or_unexpected_response_is_reported_without_changing_state() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) =
            app_with_mutation_client(root.path(), root_listing_with_a_directory());
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        app.file_tree_state.selected = Some("top.rs".to_string());

        client.set_answer(ScriptedAnswer::Error {
            code: "unsupported_request".to_string(),
            message: "unknown request variant".to_string(),
        });
        start_new_file(&mut app);
        type_inline(&mut app, "alpha.rs");
        submit_inline_edit(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        let toast = latest_toast(&app);
        assert!(toast.contains("File operation failed"), "got {toast:?}");
        assert!(toast.contains("unknown request variant"), "got {toast:?}");
        assert!(client.list_prefixes().is_empty());
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("top.rs"));
        assert!(!app.file_tree_state.undo_available);
        assert!(!app.file_tree_state.redo_available);

        client.set_answer(ScriptedAnswer::Unexpected);
        start_new_directory(&mut app);
        type_inline(&mut app, "nested");
        submit_inline_edit(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        let toast = latest_toast(&app);
        assert!(toast.contains("File operation failed"), "got {toast:?}");
        assert!(
            toast.contains("unexpected daemon response"),
            "the TUI never falls back to a local call: {toast:?}"
        );
        assert!(client.list_prefixes().is_empty());
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("top.rs"));
    }

    #[tokio::test]
    async fn stale_or_foreign_mutation_completion_is_dropped() {
        let root = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("other workspace");
        let (mut app, client, mut rx) =
            app_with_mutation_client(root.path(), root_listing_with_a_directory());
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        client.set_answer(ScriptedAnswer::Result(completed_result(
            Some("alpha.rs"),
            true,
            true,
        )));
        start_new_file(&mut app);
        type_inline(&mut app, "alpha.rs");
        submit_inline_edit(&mut app);
        let fence = app
            .file_tree_state
            .pending_mutation
            .clone()
            .expect("an in-flight mutation is fenced");
        let before_selection = app.file_tree_state.selected.clone();
        let stale = completed_result(Some("alpha.rs"), true, true);

        apply_workspace_file_mutation(
            &mut app,
            "workspace-file-999".to_string(),
            fence.serial,
            root.path().to_path_buf(),
            Some(stale.clone()),
            None,
        );
        apply_workspace_file_mutation(
            &mut app,
            fence.request_id.clone(),
            fence.serial + 99,
            root.path().to_path_buf(),
            Some(stale.clone()),
            None,
        );
        apply_workspace_file_mutation(
            &mut app,
            fence.request_id.clone(),
            fence.serial,
            other.path().to_path_buf(),
            Some(stale),
            None,
        );
        assert_eq!(app.file_tree_state.selected, before_selection);
        assert!(!app.file_tree_state.undo_available);
        assert!(!app.file_tree_state.redo_available);
        assert!(
            client.list_prefixes().is_empty(),
            "a stale completion never refreshes or touches the panel"
        );
        assert_eq!(latest_toast(&app), "");

        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["alpha.rs", "top.rs"],
        ));
        drain_mutation_completion(&mut app, &mut rx).await;
        assert!(app.file_tree_state.undo_available);
        assert!(app.file_tree_state.redo_available);
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(client.list_prefixes(), vec!["".to_string()]);
        assert_eq!(app.file_tree_state.selected.as_deref(), Some("alpha.rs"));
    }

    #[tokio::test]
    async fn duplicate_selected_emits_duplicate_and_selects_the_returned_copy() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["foo.txt"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("foo.txt", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("foo.txt".to_string());

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::Duplicate {
                from: "foo.txt".to_string(),
            }),
            path: Some("foo copy.txt".to_string()),
            message: None,
            undo_available: false,
            redo_available: false,
        }));
        assert!(handle_panel_key(&mut app, shifted(KeyCode::Char('D'))));
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["foo copy.txt", "foo.txt"],
        ));
        drain_completion(&mut app, &mut rx).await;

        assert_eq!(
            client.mutations(),
            vec![WorkspaceFileOperationDto::Duplicate {
                from: "foo.txt".to_string()
            }]
        );
        assert_eq!(
            app.file_tree_state.selected.as_deref(),
            Some("foo copy.txt"),
            "the produced copy path is selected after the refresh"
        );
        assert_eq!(
            latest_toast(&app),
            "",
            "duplicate reports no toast; the refreshed selection shows the copy"
        );
    }

    #[tokio::test]
    async fn duplicate_paste_and_delete_without_a_selection_are_no_ops() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, _rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &[]),
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        assert_eq!(app.file_tree_state.selected, None);

        duplicate_selected(&mut app);
        copy_selected_name(&mut app);
        paste_into_selected(&mut app);
        confirm_trash_selected(&mut app);
        confirm_permanent_delete_selected(&mut app);
        append_ignore_selected(&mut app, WorkspaceFileIgnoreTargetDto::GitIgnore);
        copy_selected_full_path(&mut app);
        copy_selected_relative_path(&mut app);

        assert!(
            client.recorded().is_empty(),
            "no selection issues no request"
        );
        assert!(app.file_tree_state.paste_source.is_none());
        assert!(matches!(app.ui_state.dialog, crate::app::Dialog::None));
        assert_eq!(latest_toast(&app), "");
    }

    #[tokio::test]
    async fn copy_name_marks_paste_source_and_paste_resolves_the_target_directory() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["dir/tool.rs"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![
                node(
                    "dir",
                    1,
                    TreeNodeKind::Directory,
                    Some(vec![node("dir/tool.rs", 2, TreeNodeKind::File, None)]),
                ),
                node("top.rs", 1, TreeNodeKind::File, None),
            ],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("dir".to_string());

        assert!(handle_panel_key(&mut app, shifted(KeyCode::Char('C'))));
        assert_eq!(
            app.file_tree_state.paste_source.as_deref(),
            Some("dir"),
            "Shift+C marks the selected row as the paste source"
        );
        let copied = latest_toast(&app);
        assert!(
            copied.contains("dir") && copied.contains("paste"),
            "the status names the marked row whether or not the clipboard was available: {copied:?}"
        );
        assert_eq!(
            name_copied_message("dir", "dir"),
            "Copied name dir and marked dir for paste"
        );
        assert_eq!(
            clipboard_unavailable_message("dir", "dir"),
            "Clipboard unavailable; name dir was not copied; dir marked for paste"
        );
        assert!(
            client.recorded().is_empty(),
            "copying a name is presentation-only and sends no daemon request"
        );

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::Copy {
                from: "dir".to_string(),
                into_directory: "dir".to_string(),
            }),
            path: Some("dir copy".to_string()),
            message: None,
            undo_available: false,
            redo_available: false,
        }));
        assert!(handle_panel_key(&mut app, shifted(KeyCode::Char('P'))));
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["dir", "dir copy", "top.rs"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations(),
            vec![WorkspaceFileOperationDto::Copy {
                from: "dir".to_string(),
                into_directory: "dir".to_string()
            }],
            "same-directory paste asks the daemon for copy semantics"
        );
        assert_eq!(
            app.file_tree_state.paste_source.as_deref(),
            Some("dir"),
            "paste keeps the marked source so repeated pastes work"
        );

        app.file_tree_state.selected = Some("top.rs".to_string());
        paste_into_selected(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations().last(),
            Some(&WorkspaceFileOperationDto::Copy {
                from: "dir".to_string(),
                into_directory: String::new()
            })
        );

        app.file_tree_state.selected = None;
        paste_into_selected(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations().last(),
            Some(&WorkspaceFileOperationDto::Copy {
                from: "dir".to_string(),
                into_directory: String::new()
            })
        );
    }

    #[tokio::test]
    async fn paste_without_a_marked_source_is_a_quiet_no_op() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["top.rs"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("top.rs".to_string());

        assert!(handle_panel_key(&mut app, shifted(KeyCode::Char('P'))));
        assert!(
            client.recorded().is_empty(),
            "no marked source sends no request"
        );
        assert!(rx.try_recv().is_err(), "no completion was scheduled");
        assert_eq!(latest_toast(&app), "", "a no-op needs no status");
    }

    #[tokio::test]
    async fn delete_confirmations_require_confirmation_and_validate_selection_and_workspace() {
        let root = tempfile::tempdir().expect("tempdir");
        let other = tempfile::tempdir().expect("other");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["top.rs", "other.rs"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![
                node("top.rs", 1, TreeNodeKind::File, None),
                node("other.rs", 1, TreeNodeKind::File, None),
            ],
        );
        app.file_tree_state.visible = true;
        set_focus(&mut app, true);
        app.file_tree_state.selected = Some("top.rs".to_string());
        app.file_tree_state.mark_paste_source("top.rs");

        assert!(handle_panel_key(&mut app, key(KeyCode::Delete)));
        assert!(matches!(app.ui_state.dialog, crate::app::Dialog::Confirm));
        let pending = app
            .dialog_state
            .pending_workspace_file_delete
            .clone()
            .expect("the delete confirmation carries a typed pending payload");
        assert_eq!(pending.kind, WorkspaceFileDeleteKind::MoveToTrash);
        assert_eq!(pending.path, "top.rs");
        assert_eq!(pending.project_id, "project-test");
        assert_eq!(pending.workspace_id, "workspace-test");
        assert_eq!(pending.root, root.path().to_path_buf());
        assert_eq!(
            delete_confirmation_text(WorkspaceFileDeleteKind::MoveToTrash, "top.rs"),
            (
                "Move top.rs to the system trash?".to_string(),
                "Recoverable: undo can restore it from the trash while the daemon is running."
                    .to_string()
            )
        );
        assert!(
            client.recorded().is_empty(),
            "opening the dialog sends no request"
        );

        app.process_msg(crate::app::TuiMsg::ConfirmResult(Some(false)));
        assert!(matches!(app.ui_state.dialog, crate::app::Dialog::None));
        assert!(app.dialog_state.pending_workspace_file_delete.is_none());
        assert!(client.recorded().is_empty(), "cancel sends no request");

        assert!(handle_panel_key(&mut app, key(KeyCode::Delete)));
        assert!(app.dialog_state.pending_workspace_file_delete.is_some());
        app.file_tree_state.selected = Some("other.rs".to_string());
        app.process_msg(crate::app::TuiMsg::ConfirmResult(Some(true)));
        assert!(
            client.recorded().is_empty(),
            "a stale confirmation never targets the new selection"
        );
        let stale = latest_toast(&app);
        assert!(stale.contains("Delete cancelled"), "got {stale:?}");
        assert!(app.dialog_state.pending_workspace_file_delete.is_none());

        app.file_tree_state.selected = Some("top.rs".to_string());
        assert!(handle_panel_key(&mut app, key(KeyCode::Delete)));
        let mut other_tab = ProjectTabState::empty(ProjectTabId::new(), "other".into());
        other_tab.project_id = Some("project-test".into());
        other_tab.workspace_id = Some("workspace-test".into());
        other_tab.workspace_root = Some(other.path().to_path_buf());
        app.project_tabs.add_and_activate(other_tab);
        app.file_tree_state.selected = Some("top.rs".to_string());
        app.process_msg(crate::app::TuiMsg::ConfirmResult(Some(true)));
        assert!(
            client.recorded().is_empty(),
            "a confirmation never crosses a workspace change"
        );
        let moved = latest_toast(&app);
        assert!(moved.contains("Delete cancelled"), "got {moved:?}");

        let mut original_tab = ProjectTabState::empty(ProjectTabId::new(), "project".into());
        original_tab.project_id = Some("project-test".into());
        original_tab.workspace_id = Some("workspace-test".into());
        original_tab.workspace_root = Some(root.path().to_path_buf());
        app.project_tabs.add_and_activate(original_tab);
        app.file_tree_state.selected = Some("top.rs".to_string());
        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "top.rs".to_string(),
            }),
            path: Some("top.rs".to_string()),
            message: None,
            undo_available: true,
            redo_available: false,
        }));
        assert!(handle_panel_key(&mut app, key(KeyCode::Delete)));
        assert!(matches!(app.ui_state.dialog, crate::app::Dialog::Confirm));
        app.process_msg(crate::app::TuiMsg::ConfirmResult(Some(true)));
        drain_mutation_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations(),
            vec![WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "top.rs".to_string()
            }]
        );
        assert!(
            app.file_tree_state.paste_source.is_none(),
            "completed trash clears the marked source"
        );
        assert!(
            app.file_tree_state.undo_available,
            "the daemon's undo availability is mirrored"
        );
        assert_eq!(
            latest_toast(&app),
            "Moved top.rs to the system trash; undo is available (u)"
        );
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["other.rs"],
        ));
        drain_completion(&mut app, &mut rx).await;

        assert!(handle_panel_key(&mut app, shifted(KeyCode::Delete)));
        let pending = app
            .dialog_state
            .pending_workspace_file_delete
            .clone()
            .expect("pending permanent delete");
        assert_eq!(pending.kind, WorkspaceFileDeleteKind::DeletePermanent);
        assert_eq!(
            delete_confirmation_text(WorkspaceFileDeleteKind::DeletePermanent, "other.rs"),
            (
                "Permanently delete other.rs?".to_string(),
                "This is not recoverable and cannot be undone.".to_string()
            )
        );
        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "other.rs".to_string(),
            }),
            path: Some("other.rs".to_string()),
            message: None,
            undo_available: false,
            redo_available: false,
        }));
        app.process_msg(crate::app::TuiMsg::ConfirmResult(Some(true)));
        drain_mutation_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations().last(),
            Some(&WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "other.rs".to_string()
            })
        );
        assert_eq!(latest_toast(&app), "Permanently deleted other.rs");
        assert!(!app.file_tree_state.undo_available);
        client.set_listing(FakeListingClient::ready_listing("workspace-test", &[]));
        drain_completion(&mut app, &mut rx).await;
    }

    #[tokio::test]
    async fn undo_completion_stays_silent_while_refusals_report_the_daemon_message() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["top.rs"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        app.file_tree_state.mark_paste_source("top.rs");

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "top.rs".to_string(),
            }),
            path: Some("top.rs".to_string()),
            message: None,
            undo_available: false,
            redo_available: true,
        }));
        undo_file_change(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        assert_eq!(
            latest_toast(&app),
            "",
            "undo itself stays silent even when the journaled operation was a trash move"
        );
        assert!(app.file_tree_state.redo_available);
        assert_eq!(
            app.file_tree_state.paste_source.as_deref(),
            Some("top.rs"),
            "undo leaves the restored source available"
        );
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["top.rs"],
        ));
        drain_completion(&mut app, &mut rx).await;

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Refused,
            operation: Some(WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "top.rs".to_string(),
            }),
            path: Some("top.rs".to_string()),
            message: Some("cannot undo: the original path already exists".to_string()),
            undo_available: false,
            redo_available: true,
        }));
        redo_file_change(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        let toast = latest_toast(&app);
        assert!(toast.contains("cannot undo"), "got {toast:?}");
        assert!(
            toast.contains("top.rs"),
            "the refusal names the relative path: {toast:?}"
        );
        assert!(
            !toast.contains(root.path().to_str().expect("root")),
            "no absolute daemon path appears: {toast:?}"
        );
        assert_eq!(
            client.list_prefixes().len(),
            1,
            "a refusal leaves the listing in place"
        );
        assert_eq!(
            app.file_tree_state.paste_source.as_deref(),
            Some("top.rs"),
            "a refused redo keeps the marker"
        );

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "top.rs".to_string(),
            }),
            path: Some("top.rs".to_string()),
            message: None,
            undo_available: true,
            redo_available: false,
        }));
        redo_file_change(&mut app);
        drain_mutation_completion(&mut app, &mut rx).await;
        assert!(
            app.file_tree_state.paste_source.is_none(),
            "redo removes it again"
        );
    }

    #[test]
    fn superseded_delete_completion_cannot_reconcile_the_current_paste_source() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_root(root.path());
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("src", 1, TreeNodeKind::Directory, None)],
        );
        app.file_tree_state.mark_paste_source("src/file.rs");

        let (stale_serial, stale_request_id) = app.file_tree_state.begin_pending_mutation(
            root.path().to_path_buf(),
            Some(WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "src".to_string(),
            }),
        );
        let (newer_serial, newer_request_id) = app.file_tree_state.begin_pending_mutation(
            root.path().to_path_buf(),
            Some(WorkspaceFileOperationDto::Copy {
                from: "src/file.rs".to_string(),
                into_directory: String::new(),
            }),
        );
        assert!(newer_serial > stale_serial);

        apply_workspace_file_mutation(
            &mut app,
            stale_request_id,
            stale_serial,
            root.path().to_path_buf(),
            Some(WorkspaceFileMutationResultDto {
                outcome: WorkspaceFileMutationOutcomeDto::Completed,
                operation: Some(WorkspaceFileOperationDto::MoveToTrash {
                    relative_path: "src".to_string(),
                }),
                path: Some("src".to_string()),
                message: None,
                undo_available: true,
                redo_available: false,
            }),
            None,
        );
        assert_eq!(
            app.file_tree_state.paste_source.as_deref(),
            Some("src/file.rs")
        );
        assert_eq!(
            app.file_tree_state
                .pending_mutation
                .as_ref()
                .map(|pending| pending.request_id.as_str()),
            Some(newer_request_id.as_str()),
            "the newer request remains fenced after the stale completion"
        );
    }

    #[tokio::test]
    async fn append_ignore_completion_reports_the_daemon_message_or_target_fallback() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["build.log"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("build.log", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        app.file_tree_state.selected = Some("build.log".to_string());

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "build.log".to_string(),
                target: WorkspaceFileIgnoreTargetDto::GitIgnore,
            }),
            path: None,
            message: Some("added to .gitignore".to_string()),
            undo_available: false,
            redo_available: false,
        }));
        append_ignore_selected(&mut app, WorkspaceFileIgnoreTargetDto::GitIgnore);
        drain_mutation_completion(&mut app, &mut rx).await;
        assert_eq!(latest_toast(&app), "added to .gitignore");
        assert_eq!(
            client.mutations(),
            vec![WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "build.log".to_string(),
                target: WorkspaceFileIgnoreTargetDto::GitIgnore
            }]
        );
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["build.log"],
        ));
        drain_completion(&mut app, &mut rx).await;

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "build.log".to_string(),
                target: WorkspaceFileIgnoreTargetDto::GitInfoExclude,
            }),
            path: None,
            message: None,
            undo_available: false,
            redo_available: false,
        }));
        append_ignore_selected(&mut app, WorkspaceFileIgnoreTargetDto::GitInfoExclude);
        drain_mutation_completion(&mut app, &mut rx).await;
        assert_eq!(
            latest_toast(&app),
            "Updated .git/info/exclude for build.log"
        );
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["build.log"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations().last(),
            Some(&WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "build.log".to_string(),
                target: WorkspaceFileIgnoreTargetDto::GitInfoExclude
            })
        );
    }

    #[test]
    fn path_copy_composes_from_the_bound_root_and_never_guesses_when_unbound() {
        assert_eq!(
            compose_full_path(std::path::Path::new("/workspace/project/"), "src/lib.rs"),
            "/workspace/project/src/lib.rs"
        );
        assert_eq!(
            compose_full_path(std::path::Path::new("/workspace/project"), "/src/lib.rs"),
            "/workspace/project/src/lib.rs"
        );

        let root = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_tree(
            root.path(),
            vec![node("src/lib.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.selected = Some("src/lib.rs".to_string());
        assert_eq!(
            files_bound_workspace_root(&app),
            Some(root.path().to_path_buf())
        );
        let full = format!(
            "{}/src/lib.rs",
            root.path().to_string_lossy().trim_end_matches('/')
        );
        copy_selected_full_path(&mut app);
        let toast = latest_toast(&app);
        assert!(
            toast.contains(&full),
            "the status names the composed full path: {toast:?}"
        );
        copy_selected_relative_path(&mut app);
        let toast = latest_toast(&app);
        assert!(
            toast.contains("src/lib.rs"),
            "the status names the workspace-relative path: {toast:?}"
        );
        assert!(
            !toast.contains(root.path().to_str().expect("root")),
            "the relative copy never exposes the absolute root: {toast:?}"
        );

        let unbound = App::new_for_testing("/tmp".into());
        assert!(files_bound_workspace_root(&unbound).is_none());
    }

    #[test]
    fn delete_confirmation_dialogs_paint_the_recoverable_and_unrecoverable_wording() {
        use crate::components::component::Component;
        let theme = std::sync::Arc::new(crate::theme::Theme::dark());
        for (kind, expected_title, expected_message) in [
            (
                WorkspaceFileDeleteKind::MoveToTrash,
                "Move top.rs to the system trash?",
                "Recoverable: undo can restore it from the trash while the daemon is running.",
            ),
            (
                WorkspaceFileDeleteKind::DeletePermanent,
                "Permanently delete top.rs?",
                "This is not recoverable and cannot be undone.",
            ),
        ] {
            let (title, message) = delete_confirmation_text(kind, "top.rs");
            assert_eq!(title, expected_title);
            assert_eq!(message, expected_message);
            let mut dialog =
                crate::components::dialogs::confirm::ConfirmDialog::new(title, message);
            let screen = ratatui::layout::Rect::new(0, 0, 120, 30);
            let rect =
                crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
            let placed = ratatui::layout::Rect::new(0, 0, rect.width, rect.height);
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(
                placed.width,
                placed.height,
            ))
            .expect("terminal");
            terminal
                .draw(|frame| Component::render(&mut dialog, frame, placed, &theme))
                .expect("draw");
            let buffer = terminal.backend().buffer().clone();
            let mut drawn = String::new();
            for y in 0..placed.height {
                for x in 0..placed.width {
                    drawn.push_str(buffer[(x, y)].symbol());
                }
                drawn.push('\n');
            }
            assert!(
                drawn.contains(expected_title),
                "the dialog paints its title: {drawn}"
            );
            let painted_prefix: String = expected_message.chars().take(45).collect();
            assert!(
                drawn.contains(&painted_prefix),
                "the dialog paints its message: {drawn}"
            );
        }
    }

    #[tokio::test]
    async fn files_panel_messages_route_into_the_shared_copy_and_delete_commands() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_mutation_client(
            root.path(),
            FakeListingClient::ready_listing("workspace-test", &["top.rs"]),
        );
        apply_listing_to_tree(
            &mut app,
            root.path(),
            vec![node("top.rs", 1, TreeNodeKind::File, None)],
        );
        app.file_tree_state.visible = true;
        app.file_tree_state.selected = Some("top.rs".to_string());

        app.process_msg(crate::app::TuiMsg::FilesCopyName);
        assert_eq!(app.file_tree_state.paste_source.as_deref(), Some("top.rs"));

        client.set_answer(ScriptedAnswer::Result(WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Completed,
            operation: Some(WorkspaceFileOperationDto::Duplicate {
                from: "top.rs".to_string(),
            }),
            path: Some("top copy.rs".to_string()),
            message: None,
            undo_available: false,
            redo_available: false,
        }));
        app.process_msg(crate::app::TuiMsg::FilesDuplicate);
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["top copy.rs", "top.rs"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations(),
            vec![WorkspaceFileOperationDto::Duplicate {
                from: "top.rs".to_string()
            }]
        );

        app.process_msg(crate::app::TuiMsg::FilesTrashSelected);
        assert!(matches!(app.ui_state.dialog, crate::app::Dialog::Confirm));
        assert_eq!(
            app.dialog_state
                .pending_workspace_file_delete
                .as_ref()
                .map(|pending| pending.kind),
            Some(WorkspaceFileDeleteKind::MoveToTrash)
        );
        app.process_msg(crate::app::TuiMsg::ConfirmResult(Some(false)));
        assert!(app.dialog_state.pending_workspace_file_delete.is_none());
        assert_eq!(
            client.mutations().len(),
            1,
            "cancelling the trash confirmation sends no request"
        );

        app.process_msg(crate::app::TuiMsg::FilesDeletePermanent);
        assert_eq!(
            app.dialog_state
                .pending_workspace_file_delete
                .as_ref()
                .map(|pending| pending.kind),
            Some(WorkspaceFileDeleteKind::DeletePermanent)
        );
        app.process_msg(crate::app::TuiMsg::ConfirmResult(Some(false)));
        assert!(matches!(app.ui_state.dialog, crate::app::Dialog::None));
        assert!(app.dialog_state.pending_workspace_file_delete.is_none());

        app.file_tree_state.selected = None;
        app.process_msg(crate::app::TuiMsg::FilesPaste);
        drain_mutation_completion(&mut app, &mut rx).await;
        client.set_listing(FakeListingClient::ready_listing(
            "workspace-test",
            &["top copy.rs", "top.rs"],
        ));
        drain_completion(&mut app, &mut rx).await;
        assert_eq!(
            client.mutations().last(),
            Some(&WorkspaceFileOperationDto::Copy {
                from: "top.rs".to_string(),
                into_directory: String::new()
            })
        );
    }
}
