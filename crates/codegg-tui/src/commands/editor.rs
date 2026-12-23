//! TUI editor commands connecting the presentation model to `DocumentController`.
//!
//! No second text buffer: reads are scoped `try_snapshot()` borrows, all mutations go
//! through `apply_local`, and undo is a frontend-local inverse `TextTransaction`.
//! Every controller call is guarded by `request_id` and generation; stale completions
//! are discarded. Project/workspace ids come from the active tab's context, never cwd.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use codegg_client::{DocumentController, DocumentControllerError, DocumentState};
use codegg_protocol::document::DocumentScope;
use codegg_protocol::lsp::{
    LspCompletionApplicabilityDto, LspCompletionRequestDto, LspCompletionResultDto,
    LspCompletionUnsupportedReason, LspDiagnosticsResultDto, LspReadOperation, LspReadRequestDto,
    LspReadResultDto, LspReadStatus,
};

use crate::app::state::center_tabs::{CenterTabRef, FileTabId};
use crate::app::state::editor::{EditorNotice, EditorOperation, EditorState, EditorStatus};
use crate::app::{App, TuiCommand};
use crate::async_cmd::{spawn_registered_tui_task, spawn_scoped_registered_tui_task};
use crate::document_session::{
    JumplistPush, RecordedKey, RecorderBound, RegisterName, RegisterRefusal, RegisterWrite,
    TuiDocumentPresentation, TuiDocumentSession, MAX_JUMPLIST_ENTRIES,
};
use crate::editor::{self, EditorCommand, EditorCommandName, EditorMode, EditorPrefix};
use crate::editor_effect::{ClipboardVerb, EditorPendingEffect};
use crate::editor_keymap::{EditorKeyAction, KeyLookup, KeymapPath, MenuAction, MenuPath};
use crate::editor_lsp::EditorDiagnosticStep;
use crate::editor_palette::{EditorCommandPalette, PaletteRow};
use crate::task_lifecycle::TuiTaskKind;

use super::super::editor_completion::EditorCompletionScope;
use super::super::editor_lsp::EditorLspScope;

/// Maximum length of a workspace-relative path accepted by the open command.
pub const MAX_EDITOR_RELATIVE_PATH: usize = 512;

/// Maximum number of path components accepted by the open command.
const MAX_EDITOR_PATH_DEPTH: usize = 64;

/// Quiet period before re-requesting syntax highlighting after typing.
const SEMANTIC_REFRESH_QUIET_PERIOD: std::time::Duration = std::time::Duration::from_millis(600);

/// Idle wait before asking for Insert-mode completion suggestions.
const EDITOR_COMPLETION_DEBOUNCE: Duration = Duration::from_millis(200);
const EDITOR_SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);

fn schedule_editor_search(state: &mut EditorState, now: Instant) {
    let revision = state
        .session
        .as_ref()
        .and_then(|session| session.try_snapshot())
        .map(|snapshot| snapshot.revision());
    if let Some(revision) = revision {
        // Reuse the editor idle schedule: search lines route to `run_editor_search`, not completion.
        state.arm_completion_debounce(revision, now + EDITOR_SEARCH_DEBOUNCE);
    } else {
        state.cancel_completion_debounce();
    }
}

/// Issue any due syntax-highlight refresh on the existing render-pump cadence.
pub(crate) fn service_editor_semantic_refresh(app: &mut App, now: Instant) -> bool {
    let now = Instant::now().max(now);
    if app.editor_state.take_semantic_refresh_due(now) {
        request_editor_semantic_tokens(app);
        true
    } else {
        false
    }
}

pub(crate) fn is_editor_view_active(app: &App) -> bool {
    matches!(app.ui_state.routes.current(), crate::route::Route::Editor)
}

/// Normalize and validate a workspace-relative path lexically; no filesystem access.
/// Containment and authorization belong to the daemon's `DocumentOpen`.
pub fn normalize_relative_path(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("path is empty".to_string());
    }
    if trimmed.len() > MAX_EDITOR_RELATIVE_PATH {
        return Err(format!(
            "path is longer than {MAX_EDITOR_RELATIVE_PATH} bytes"
        ));
    }
    if trimmed.contains('\0') {
        return Err("path contains a NUL byte".to_string());
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err("path must be project-relative, not absolute".to_string());
    }
    // Reject Windows drive/UNC prefixes lexically on every platform.
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err("path must be project-relative, not drive-qualified".to_string());
    }
    let components: Vec<&str> = trimmed.split('/').collect();
    if components.len() > MAX_EDITOR_PATH_DEPTH {
        return Err(format!(
            "path has more than {MAX_EDITOR_PATH_DEPTH} components"
        ));
    }
    let mut normalized: Vec<&str> = Vec::with_capacity(components.len());
    for component in components {
        match component {
            "" => return Err("path has an empty component".to_string()),
            "." => continue,
            ".." => return Err("path escapes the project ('..' is not allowed)".to_string()),
            other => normalized.push(other),
        }
    }
    if normalized.is_empty() {
        return Err("path resolves to the project root, not a file".to_string());
    }
    Ok(normalized.join("/"))
}

fn open_document_as_tab(app: &mut App, path: &str, scope: DocumentScope) -> bool {
    let Some(tab_id) = app.ui_state.files.open_or_focus(path, scope) else {
        app.messages_state
            .toasts
            .warning("Cannot open document: the file tab limit is reached");
        return false;
    };
    app.activate_center_tab(CenterTabRef::File(tab_id));
    // Switching back to an already-open tab needs no new open.
    if app.editor_state.is_open()
        && app.editor_state.path.as_deref() == Some(path)
        && app.editor_state.scope == scope
    {
        enter_editor_normal(app);
        return false;
    }
    true
}

/// Open one workspace-relative document in the editor primary view.
pub(crate) fn open_editor(app: &mut App, raw_path: &str) {
    open_editor_in(app, raw_path, DocumentScope::Workspace);
}

/// Open one document confined to `scope`; one `DocumentOpen`, no attachment on failure.
/// The daemon decides scope containment; the TUI never resolves a root.
pub(crate) fn open_editor_in(app: &mut App, raw_path: &str, scope: DocumentScope) {
    app.cancel_lsp_diagnostics_stream();
    let path = match normalize_relative_path(raw_path) {
        Ok(path) => path,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot open document: {error}"));
            return;
        }
    };
    if !open_document_as_tab(app, &path, scope) {
        return;
    }
    // A different document closes any editable split; reopening the same keeps it.
    app.diff_view_state.close_editable();
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot open document: {error}"));
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state
            .toasts
            .warning("Cannot open document: the selected project has no bound checkout.");
        return;
    };

    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Cannot open document: daemon unavailable — check /doctor");
        return;
    };

    // Switching documents abandons the previous attachment, undo history, and completion.
    if app.editor_state.is_open() {
        app.editor_state.detach();
    }
    app.editor_state.bump_generation();
    let generation = app.editor_state.generation;
    let request_id = app.editor_state.request.begin();
    app.editor_state.operation = Some(EditorOperation::Open);
    app.editor_state.status = EditorStatus::Opening;
    app.editor_state.clear_notice();
    app.editor_state.locator_suppressed = false;
    app.editor_state.path = Some(path.clone());
    app.editor_state.scope = scope;

    let wants_writer = true;
    app.editor_state.wants_writer = wants_writer;

    let session = TuiDocumentSession::new(core_client);
    app.editor_state.session = Some(session);
    // Opening a file lands in Normal mode, matching `/terminal` and other readers.
    enter_editor_normal(app);
    if !matches!(app.ui_state.routes.current(), crate::route::Route::Editor) {
        app.close_space_menu();
        app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    }

    let controller = app
        .editor_state
        .session
        .as_ref()
        .expect("session was just installed")
        .controller();
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_open",
        tab_id,
        None,
        None,
        async move {
            let result = controller
                .open(project_id, workspace_id, path, wants_writer, scope)
                .await;
            Some(TuiCommand::EditorOpened {
                request_id,
                generation,
                result: match result {
                    Ok(()) => None,
                    Err(error) => Some(describe_error(&error)),
                },
                state: controller.state().await,
            })
        },
    );
    if task_id.is_none() {
        let _ = app
            .editor_state
            .request
            .fail(request_id, "TUI command channel unavailable".to_string());
        app.editor_state.operation = None;
        app.editor_state.status = EditorStatus::Closed;
        app.editor_state.detach();
        app.messages_state
            .toasts
            .warning("Cannot open document: TUI command channel unavailable");
    }
}

/// Open one document through the daemon's `open_document` command; scope comes from the session's canonical binding.
pub(crate) fn open_editor_via_command(app: &mut App, raw_path: &str) {
    app.cancel_lsp_diagnostics_stream();
    let path = match normalize_relative_path(raw_path) {
        Ok(path) => path,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot open document: {error}"));
            return;
        }
    };
    if !open_document_as_tab(app, &path, DocumentScope::Workspace) {
        return;
    }
    let scope = crate::command_route::scope_for(app);
    if scope.project_id.is_empty() || scope.workspace_id.is_empty() {
        app.messages_state
            .toasts
            .warning("Cannot open document: the selected project has no bound checkout.");
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Cannot open document: daemon unavailable — check /doctor");
        return;
    };

    // Switching documents abandons the previous attachment, undo history, and completion.
    if app.editor_state.is_open() {
        app.editor_state.detach();
    }
    app.editor_state.bump_generation();
    let generation = app.editor_state.generation;
    let request_id = app.editor_state.request.begin();
    app.editor_state.operation = Some(EditorOperation::Open);
    app.editor_state.status = EditorStatus::Opening;
    app.editor_state.clear_notice();
    app.editor_state.path = Some(path.clone());
    app.editor_state.scope = DocumentScope::Workspace;

    let wants_writer = true;
    app.editor_state.wants_writer = wants_writer;

    let session = TuiDocumentSession::new(core_client.clone());
    app.editor_state.session = Some(session);
    // Opening a file lands in Normal mode, matching `/terminal` and other readers.
    enter_editor_normal(app);
    if !matches!(app.ui_state.routes.current(), crate::route::Route::Editor) {
        app.close_space_menu();
        app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    }

    let controller = app
        .editor_state
        .session
        .as_ref()
        .expect("session was just installed")
        .controller();
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let project_id = scope.project_id.clone();
    let workspace_id = scope.workspace_id.clone();
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_open",
        tab_id,
        None,
        None,
        async move {
            let response =
                crate::command_route::send_command(&core_client, scope, "open_document", "", &path)
                    .await;
            let result = match response {
                Ok(response) => controller
                    .attach_opened(
                        project_id,
                        workspace_id,
                        path,
                        wants_writer,
                        DocumentScope::Workspace,
                        response,
                    )
                    .await
                    .err()
                    .map(|error| describe_error(&error)),
                Err(error) => Some(error.to_string()),
            };
            Some(TuiCommand::EditorOpened {
                request_id,
                generation,
                result,
                state: controller.state().await,
            })
        },
    );
    if task_id.is_none() {
        let _ = app
            .editor_state
            .request
            .fail(request_id, "TUI command channel unavailable".to_string());
        app.editor_state.operation = None;
        app.editor_state.status = EditorStatus::Closed;
        app.editor_state.detach();
        app.messages_state
            .toasts
            .warning("Cannot open document: TUI command channel unavailable");
    }
}

/// Delete one file confined to `scope`; a missing file is success.
pub(crate) fn delete_file_in(app: &mut App, raw_path: &str, scope: DocumentScope) {
    let path = match normalize_relative_path(raw_path) {
        Ok(path) => path,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot delete document: {error}"));
            return;
        }
    };
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot delete document: {error}"));
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state
            .toasts
            .warning("Cannot delete document: the selected project has no bound checkout.");
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Cannot delete document: daemon unavailable — check /doctor");
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let reported_path = path.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_delete",
        async move {
            let result = crate::document_session::TuiDocumentSession::delete_file(
                core_client,
                project_id,
                workspace_id,
                path,
                scope,
            )
            .await;
            Some(TuiCommand::DocumentDeleted {
                path: reported_path,
                scope,
                error: match result {
                    Ok(_) => None,
                    Err(error) => Some(describe_error(&error)),
                },
            })
        },
    );
}

/// Create one new file under `scope` without attaching a replica; completion reuses `DocumentDeleted`.
pub(crate) fn create_file_in(app: &mut App, raw_path: &str, content: &str, scope: DocumentScope) {
    let path = match normalize_relative_path(raw_path) {
        Ok(path) => path,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot write document: {error}"));
            return;
        }
    };
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot write document: {error}"));
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state
            .toasts
            .warning("Cannot write document: the selected project has no bound checkout.");
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Cannot write document: daemon unavailable — check /doctor");
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let reported_path = path.clone();
    let content = content.to_string();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_write",
        async move {
            let session = crate::document_session::TuiDocumentSession::new(core_client);
            let result = match session
                .create(project_id, workspace_id, path, content, scope)
                .await
            {
                Ok(()) => session
                    .close()
                    .await
                    .map_err(|error| describe_error(&error)),
                Err(error) => Err(describe_error(&error)),
            };
            Some(TuiCommand::DocumentDeleted {
                path: reported_path,
                scope,
                error: result.err(),
            })
        },
    );
}

/// Move one file from `source_scope` to `target_scope`: create at target, then delete source.
/// Content comes from the file the registry named.
pub(crate) fn move_file_in(
    app: &mut App,
    raw_source: &str,
    source_scope: DocumentScope,
    raw_target: &str,
    target_scope: DocumentScope,
    content: &str,
) {
    let source = match normalize_relative_path(raw_source) {
        Ok(path) => path,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot move document: {error}"));
            return;
        }
    };
    let target = match normalize_relative_path(raw_target) {
        Ok(path) => path,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot move document: {error}"));
            return;
        }
    };
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot move document: {error}"));
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state
            .toasts
            .warning("Cannot move document: the selected project has no bound checkout.");
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Cannot move document: daemon unavailable — check /doctor");
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let reported_target = target.clone();
    let content = content.to_string();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_move",
        async move {
            let session = crate::document_session::TuiDocumentSession::new(core_client.clone());
            let created = match session
                .create(
                    project_id.clone(),
                    workspace_id.clone(),
                    target,
                    content,
                    target_scope,
                )
                .await
            {
                Ok(()) => session
                    .close()
                    .await
                    .map_err(|error| describe_error(&error)),
                Err(error) => Err(describe_error(&error)),
            };
            if let Err(error) = created {
                return Some(TuiCommand::DocumentDeleted {
                    path: reported_target,
                    scope: target_scope,
                    error: Some(format!("{error} — the source file was left untouched")),
                });
            }
            let result = crate::document_session::TuiDocumentSession::delete_file(
                core_client,
                project_id,
                workspace_id,
                source,
                source_scope,
            )
            .await;
            Some(TuiCommand::DocumentDeleted {
                path: reported_target,
                scope: target_scope,
                error: match result {
                    Ok(_) => None,
                    Err(error) => Some(format!(
                        "{} — the agent now exists at both scopes; remove the source by hand",
                        describe_error(&error)
                    )),
                },
            })
        },
    );
}

/// Create a template file as a file tab; `provisional` marks a draft a close discards.
pub(crate) fn open_editor_template_in(
    app: &mut App,
    raw_path: &str,
    template: &str,
    scope: DocumentScope,
    provisional: bool,
) {
    let path = match normalize_relative_path(raw_path) {
        Ok(path) => path,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot create document: {error}"));
            return;
        }
    };
    if !open_document_as_tab(app, &path, scope) {
        return;
    }
    // A template replaces the route's document, so an editable split is closed.
    app.diff_view_state.close_editable();
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state
                .toasts
                .warning(&format!("Cannot create document: {error}"));
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state
            .toasts
            .warning("Cannot create document: the selected project has no bound checkout.");
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("Cannot create document: daemon unavailable — check /doctor");
        return;
    };

    if app.editor_state.is_open() {
        app.editor_state.detach();
    }
    app.editor_state.bump_generation();
    let generation = app.editor_state.generation;
    let request_id = app.editor_state.request.begin();
    app.editor_state.operation = Some(EditorOperation::Open);
    app.editor_state.status = EditorStatus::Opening;
    app.editor_state.clear_notice();
    app.editor_state.path = Some(path.clone());
    app.editor_state.scope = scope;
    app.editor_state.wants_writer = true;
    app.editor_state.provisional_create = provisional;

    let session = TuiDocumentSession::new(core_client);
    app.editor_state.session = Some(session);
    if !matches!(app.ui_state.routes.current(), crate::route::Route::Editor) {
        app.close_space_menu();
        app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    }
    // A fresh template has nothing to navigate, so Normal already fits.
    enter_editor_normal(app);

    let controller = app
        .editor_state
        .session
        .as_ref()
        .expect("session was just installed")
        .controller();
    let template = template.to_string();
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_create",
        tab_id,
        None,
        None,
        async move {
            let result = controller
                .create(project_id, workspace_id, path, template, scope)
                .await;
            Some(TuiCommand::EditorOpened {
                request_id,
                generation,
                result: match result {
                    Ok(()) => None,
                    Err(error) => Some(describe_error(&error)),
                },
                state: controller.state().await,
            })
        },
    );
    if task_id.is_none() {
        let _ = app
            .editor_state
            .request
            .fail(request_id, "TUI command channel unavailable".to_string());
        app.editor_state.operation = None;
        app.editor_state.status = EditorStatus::Closed;
        app.editor_state.detach();
        app.messages_state
            .toasts
            .warning("Cannot create document: TUI command channel unavailable");
    }
}

pub(crate) fn apply_pending_editor_presentation(app: &mut App) {
    let Some(pending) = app.pending_editor_presentation.take() else {
        return;
    };
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let len = snapshot.len_bytes();
    let max_line = snapshot.len_lines().saturating_sub(1);
    let mut cursor = pending.cursor_byte.min(len);
    while cursor > 0 && !snapshot.is_byte_boundary(cursor) {
        cursor -= 1;
    }
    let presentation = session.presentation_mut();
    presentation.cursor_byte = cursor;
    presentation.viewport_line = pending.viewport_line.min(max_line);
    presentation.view_scroll = pending.view_scroll.map(|value| value.min(max_line));
}

/// Apply a completed `DocumentOpen`; a failure detaches the session entirely.
pub(crate) fn apply_editor_opened(
    app: &mut App,
    request_id: u64,
    generation: u64,
    error: Option<String>,
    state: DocumentState,
) {
    if app.editor_state.generation != generation {
        // The open targets a document absent from the screen.
        let mut commit_failure: Option<String> = None;
        let mut commit_success = false;
        if let Some(editor) = app.editor_state_for_generation(generation) {
            let commit = editor.scope == DocumentScope::CommitMessage;
            if let Some(message) = error {
                let _ = editor.request.fail(request_id, message.clone());
                if commit {
                    commit_failure = Some(message);
                }
            } else {
                let _ = editor.request.finish(request_id);
                editor.status = EditorStatus::from_state(&state);
                if let Some(session) = editor.session.as_mut() {
                    session.presentation_mut().reset_for_open();
                }
                commit_success = commit;
            }
            editor.operation = None;
        }
        if let Some(message) = commit_failure {
            super::git_panel::on_commit_open_failed(app, &message);
        } else if commit_success {
            super::git_panel::after_commit_document_opened(app);
        }
        return;
    }
    let commit_document = app.editor_state.scope == DocumentScope::CommitMessage;
    if let Some(message) = error {
        let failure_text = if commit_document {
            Some(message.clone())
        } else {
            None
        };
        if !app.editor_state.request.fail(request_id, message) {
            return;
        }
        // The open failed, so the keyboard stays where it was.
        super::file_tree::complete_editor_open_handoff(app, false);
        app.editor_state.operation = None;
        app.editor_state.status = EditorStatus::Closed;
        app.editor_state.detach();
        app.retained_editor_locator = None;
        app.schedule_manifest_save();
        leave_editor_view(app);
        if let Some(message) = failure_text {
            super::git_panel::on_commit_open_failed(app, &message);
        } else {
            app.messages_state
                .toasts
                .warning("Cannot open document: see the editor status line");
        }
        return;
    }
    if !app.editor_state.request.finish(request_id) {
        return;
    }
    app.editor_state.operation = None;
    app.editor_state.status = EditorStatus::from_state(&state);
    if let Some(session) = app.editor_state.session.as_mut() {
        session.presentation_mut().reset_for_open();
    }
    if commit_document {
        // The commit message is daemon-owned: no clipboard seed, handoff, LSP sync, or manifest.
        app.schedule_manifest_save();
        super::git_panel::after_commit_document_opened(app);
        return;
    }
    apply_pending_editor_presentation(app);
    app.editor_state.locator_suppressed = false;
    app.schedule_manifest_save();
    // Seed the unnamed register from the system clipboard once at open.
    seed_register_from_clipboard(app, codegg::util::clipboard::read_from_clipboard());
    // Hand the keyboard off only after the open succeeds, not at request time.
    super::file_tree::complete_editor_open_handoff(app, true);
    app.editor_state.clear_notice();
    // Kick highlight asset loading off-thread so it overlaps diagnostics.
    crate::editor_highlight::ensure_highlight_assets();
    refresh_editor_diagnostics(app);
    app.editor_state.lsp.lsp_sync = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.controller().try_lsp_sync());
    start_editor_lsp_sync_settlement(app, generation);
    request_editor_semantic_tokens(app);
    crate::commands::workspace_changes::refresh(app);
}

/// Schedule at most one existing snapshot read to settle a Pending interactive open.
fn start_editor_lsp_sync_settlement(app: &mut App, generation: u64) {
    if app.editor_state.generation != generation {
        return;
    }
    let Some(session) = app.editor_state.session.as_ref() else {
        return;
    };
    let controller = session.controller();
    if controller.try_lsp_sync() != Some(codegg_protocol::core::DocumentLspSync::Pending) {
        return;
    }
    let Some(attachment) = controller.try_attachment_info() else {
        return;
    };
    if !app.editor_state.begin_lsp_sync_settlement(generation) {
        return;
    }

    let cancel = tokio_util::sync::CancellationToken::new();
    app.editor_state.lsp_sync_settlement_cancel = Some(cancel.clone());
    let task_cancel = cancel.clone();
    let document_id = attachment.document_id;
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_lsp_sync_settlement",
        tab_id,
        None,
        None,
        async move {
            let sync = tokio::select! {
                _ = task_cancel.cancelled() => return None,
                result = controller.settle_lsp_sync() => result.ok().flatten(),
            };
            if task_cancel.is_cancelled() {
                return None;
            }
            Some(TuiCommand::EditorLspSyncSettled {
                generation,
                document_id,
                sync,
            })
        },
    );
    if task_id.is_none() {
        if let Some(cancel) = app.editor_state.lsp_sync_settlement_cancel.take() {
            cancel.cancel();
        }
    }
}

pub(crate) fn apply_editor_lsp_sync_settled(
    app: &mut App,
    generation: u64,
    document_id: String,
    sync: Option<codegg_protocol::core::DocumentLspSync>,
) {
    if app.editor_state.generation != generation
        || app.editor_state.lsp_sync_settlement_generation != Some(generation)
    {
        return;
    }
    let current_document = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.attachment_info())
        .map(|attachment| attachment.document_id);
    if current_document.as_deref() == Some(document_id.as_str())
        && app.editor_state.lsp.lsp_sync == Some(codegg_protocol::core::DocumentLspSync::Pending)
    {
        if let Some(sync) = sync {
            app.editor_state.lsp.lsp_sync = Some(sync);
            if sync == codegg_protocol::core::DocumentLspSync::Synced
                && app.editor_state.lsp.diagnostics_status
                    != crate::editor_lsp::DiagnosticsViewStatus::Ready
            {
                // Permit one replacement diagnostics read after publication settles; never poll.
                app.editor_state.lsp_sync_settlement_diagnostics_retry = Some(generation);
                if !app.editor_state.lsp.diagnostics_loading {
                    app.editor_state.lsp_sync_settlement_diagnostics_retry = None;
                    refresh_editor_diagnostics(app);
                }
            }
        }
    }
    // Failure leaves Pending untouched; the one allowed attempt is complete.
    app.editor_state.lsp_sync_settlement_cancel = None;
}

pub(crate) fn current_lsp_scope(app: &App) -> Option<EditorLspScope> {
    let context = app.project_execution_context().ok()?;
    let session_id = context.session_id.clone().unwrap_or_default();
    let project_id = context.project_id?;
    let workspace_id = context.workspace_id?;
    let path = app.editor_state.path.clone()?;
    let attachment = app.editor_state.session.as_ref()?.attachment_info()?;
    if attachment.project_id != project_id
        || attachment.workspace_id != workspace_id
        || attachment.relative_path != path
    {
        return None;
    }
    Some(EditorLspScope {
        generation: app.editor_state.generation,
        session_id,
        project_id,
        workspace_id,
        path,
    })
}

/// Pull the authoritative diagnostics snapshot; only Ready replaces the display.
pub(crate) fn refresh_editor_diagnostics(app: &mut App) {
    let Some(scope) = current_lsp_scope(app) else {
        return;
    };
    let Some(attachment) = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.attachment_info())
    else {
        return;
    };
    let coordinator_scope = codegg_client::LspRequestScope {
        frontend_id: "tui".to_owned(),
        attachment_id: attachment.document_id.clone(),
        route_generation: scope.generation,
        connection_generation: app
            .core_client
            .as_ref()
            .map_or(0, |client| client.connection_generation()),
        project_id: scope.project_id.clone(),
        workspace_id: scope.workspace_id.clone(),
        session_id: scope.session_id.clone(),
        document_id: None,
        path: None,
        server_id: None,
    };
    let coordinator_key = codegg_client::LspRequestKey {
        scope: coordinator_scope.clone(),
        operation: codegg_client::LspRequestOperation::Diagnostics,
        document_generation: scope.generation,
        position: None,
        argument: None,
    };
    // The diagnostics panel takes the centered surface; dismiss the completion popup.
    app.editor_state.completion.dismiss();
    let Some(request_id) = app.editor_state.lsp.begin_diagnostics(&scope) else {
        return;
    };
    let coordinator = app.lsp_request_coordinator.clone();
    let ticket = match coordinator.begin(coordinator_key) {
        codegg_client::LspRequestStart::Started(ticket) => ticket,
        codegg_client::LspRequestStart::AlreadyInFlight
        | codegg_client::LspRequestStart::AtCapacity => {
            app.editor_state.lsp.diagnostics_loading = false;
            return;
        }
    };
    let Some(client) = app.core_client.clone() else {
        let _ = app
            .lsp_request_coordinator
            .finish(&ticket, &coordinator_scope, scope.generation);
        app.editor_state.lsp.diagnostics_loading = false;
        app.editor_state.lsp.diagnostics_status =
            crate::editor_lsp::DiagnosticsViewStatus::Unavailable;
        app.editor_state.lsp.diagnostics_stale = !app.editor_state.lsp.diagnostics.is_empty();
        return;
    };
    if let Some(cancel) = app.lsp_diagnostics_stream_cancel.take() {
        cancel.cancel();
    }
    let stream_cancel = tokio_util::sync::CancellationToken::new();
    app.lsp_diagnostics_stream_cancel = Some(stream_cancel.clone());
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|id| id.to_string());
    let response_ticket = ticket.clone();
    let response_scope = coordinator_scope.clone();
    let document_generation = scope.generation;
    let task_id = spawn_scoped_registered_tui_task(
        tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_lsp_diagnostics",
        tab_id,
        None,
        None,
        async move {
            let command_tx = tx?;
            let ticket_cancel = response_ticket.cancellation_token();
            // Install the receiver before the subscribe request so no published update falls into a gap.
            let mut events = client.subscribe_loss_aware();
            let mut first = true;
            loop {
                let request = codegg::core::new_request(
                    uuid::Uuid::new_v4().to_string(),
                    codegg::protocol::core::CoreRequest::LspDiagnosticsSubscribe {
                        request: codegg::protocol::lsp::LspDiagnosticsSubscribeRequestDto {
                            project_id: scope.project_id.clone(),
                            cursor: None,
                            projection_version:
                                codegg::protocol::projection::PROJECTION_PROTOCOL_VERSION,
                        },
                    },
                );
                let response = tokio::select! {
                    _ = stream_cancel.cancelled() => break,
                    _ = ticket_cancel.cancelled() => break,
                    response = client.request(request) => response,
                };
                let (subscription_id, descriptor, snapshot, cursor) = match response {
                    Ok(codegg::protocol::core::CoreResponse::ProjectionSubscribed {
                        subscription_id,
                        descriptor,
                        snapshot,
                        cursor,
                        ..
                    }) => (subscription_id, descriptor, snapshot, cursor),
                    Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                        if first {
                            let _ = coordinator.finish(
                                &response_ticket,
                                &response_scope,
                                document_generation,
                            );
                            let _ = command_tx
                                .send(TuiCommand::EditorDiagnosticsFinished {
                                    request_id,
                                    scope: scope.clone(),
                                    result: None,
                                    error: Some(message),
                                })
                                .await;
                        }
                        break;
                    }
                    Ok(other) => {
                        if first {
                            let _ = coordinator.finish(
                                &response_ticket,
                                &response_scope,
                                document_generation,
                            );
                            let _ = command_tx
                                .send(TuiCommand::EditorDiagnosticsFinished {
                                    request_id,
                                    scope: scope.clone(),
                                    result: None,
                                    error: Some(format!(
                                        "unexpected diagnostics subscription response: {other:?}"
                                    )),
                                })
                                .await;
                        }
                        break;
                    }
                    Err(error) => {
                        if first {
                            let _ = coordinator.finish(
                                &response_ticket,
                                &response_scope,
                                document_generation,
                            );
                            let _ = command_tx
                                .send(TuiCommand::EditorDiagnosticsFinished {
                                    request_id,
                                    scope: scope.clone(),
                                    result: None,
                                    error: Some(error.to_string()),
                                })
                                .await;
                        }
                        break;
                    }
                };
                let mut stream = match codegg_client::LspDiagnosticsStream::from_subscription(
                    &scope.project_id,
                    subscription_id.clone(),
                    &descriptor,
                    &snapshot,
                    &cursor,
                ) {
                    Ok(stream) => stream,
                    Err(error) => {
                        let _ = client
                            .request(codegg::core::new_request(
                                uuid::Uuid::new_v4().to_string(),
                                codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                                    subscription_id,
                                },
                            ))
                            .await;
                        if first {
                            let _ = coordinator.finish(
                                &response_ticket,
                                &response_scope,
                                document_generation,
                            );
                            let _ = command_tx
                                .send(TuiCommand::EditorDiagnosticsFinished {
                                    request_id,
                                    scope: scope.clone(),
                                    result: None,
                                    error: Some(error.to_string()),
                                })
                                .await;
                        }
                        break;
                    }
                };
                let pull = tokio::select! {
                    _ = stream_cancel.cancelled() => None,
                    _ = ticket_cancel.cancelled() => None,
                    response = client.request(codegg::core::new_request(
                        uuid::Uuid::new_v4().to_string(),
                        codegg::protocol::core::CoreRequest::LspDiagnosticsGet {
                            request: codegg::protocol::lsp::LspDiagnosticsGetRequestDto {
                                project_id: scope.project_id.clone(),
                                session_id: scope.session_id.clone(),
                            },
                        },
                    )) => Some(response),
                };
                let initial = match pull {
                    Some(Ok(codegg::protocol::core::CoreResponse::LspDiagnosticsGetResult {
                        result,
                    })) => result,
                    Some(Ok(codegg::protocol::core::CoreResponse::Error { message, .. })) => {
                        let _ = client
                            .request(codegg::core::new_request(
                                uuid::Uuid::new_v4().to_string(),
                                codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                                    subscription_id,
                                },
                            ))
                            .await;
                        if first {
                            let _ = coordinator.finish(
                                &response_ticket,
                                &response_scope,
                                document_generation,
                            );
                            let _ = command_tx
                                .send(TuiCommand::EditorDiagnosticsFinished {
                                    request_id,
                                    scope: scope.clone(),
                                    result: None,
                                    error: Some(message),
                                })
                                .await;
                        }
                        break;
                    }
                    Some(Err(error)) => {
                        let _ = client
                            .request(codegg::core::new_request(
                                uuid::Uuid::new_v4().to_string(),
                                codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                                    subscription_id,
                                },
                            ))
                            .await;
                        if first {
                            let _ = coordinator.finish(
                                &response_ticket,
                                &response_scope,
                                document_generation,
                            );
                            let _ = command_tx
                                .send(TuiCommand::EditorDiagnosticsFinished {
                                    request_id,
                                    scope: scope.clone(),
                                    result: None,
                                    error: Some(error.to_string()),
                                })
                                .await;
                        }
                        break;
                    }
                    _ => {
                        let _ = client
                            .request(codegg::core::new_request(
                                uuid::Uuid::new_v4().to_string(),
                                codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                                    subscription_id,
                                },
                            ))
                            .await;
                        break;
                    }
                };
                let _ = stream.apply_authoritative(initial.clone());
                let request_is_current =
                    coordinator.finish(&response_ticket, &response_scope, document_generation);
                if !request_is_current {
                    let _ = client
                        .request(codegg::core::new_request(
                            uuid::Uuid::new_v4().to_string(),
                            codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                                subscription_id,
                            },
                        ))
                        .await;
                    break;
                }
                if first {
                    first = false;
                    if command_tx
                        .send(TuiCommand::EditorDiagnosticsFinished {
                            request_id,
                            scope: scope.clone(),
                            result: Some(initial),
                            error: None,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                } else if command_tx
                    .send(TuiCommand::EditorDiagnosticsStreamUpdated {
                        scope: scope.clone(),
                        result: initial,
                        stale: false,
                    })
                    .await
                    .is_err()
                {
                    break;
                }

                let mut resubscribe = false;
                loop {
                    tokio::select! {
                        _ = stream_cancel.cancelled() => break,
                        _ = ticket_cancel.cancelled() => break,
                        event = events.recv() => match event {
                            Some(event) => match stream.accept_client_event(&event) {
                                codegg_client::DiagnosticsStreamUpdate::Updated(result) => {
                                    if command_tx.send(TuiCommand::EditorDiagnosticsStreamUpdated {
                                        scope: scope.clone(), result, stale: false,
                                    }).await.is_err() { break; }
                                }
                                codegg_client::DiagnosticsStreamUpdate::ReconcileRequired => {
                                    if let Some(current) = stream.current().cloned() {
                                        let _ = command_tx.send(TuiCommand::EditorDiagnosticsStreamUpdated {
                                            scope: scope.clone(), result: current, stale: true,
                                        }).await;
                                    }
                                    resubscribe = true;
                                    break;
                                }
                                codegg_client::DiagnosticsStreamUpdate::Ignored => {}
                            },
                            None => break,
                        }
                    }
                }
                let _ = client
                    .request(codegg::core::new_request(
                        uuid::Uuid::new_v4().to_string(),
                        codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                            subscription_id,
                        },
                    ))
                    .await;
                if !resubscribe || stream_cancel.is_cancelled() || ticket_cancel.is_cancelled() {
                    break;
                }
            }
            let _ = coordinator.finish(&response_ticket, &response_scope, document_generation);
            None
        },
    );
    if task_id.is_none() {
        let _ =
            app.lsp_request_coordinator
                .finish(&ticket, &coordinator_scope, document_generation);
        app.editor_state.lsp.diagnostics_loading = false;
        app.editor_state.lsp.diagnostics_status =
            crate::editor_lsp::DiagnosticsViewStatus::Unavailable;
        app.editor_state.lsp.diagnostics_stale = !app.editor_state.lsp.diagnostics.is_empty();
    }
}

pub(crate) fn apply_editor_diagnostics(
    app: &mut App,
    request_id: u64,
    scope: EditorLspScope,
    result: Option<LspDiagnosticsResultDto>,
    error: Option<String>,
) {
    if app.editor_state.generation != scope.generation
        || current_lsp_scope(app).as_ref() != Some(&scope)
    {
        return;
    }
    let applied = app
        .editor_state
        .lsp
        .apply_diagnostics(request_id, &scope, result, error);
    if applied
        && app.editor_state.lsp_sync_settlement_diagnostics_retry == Some(scope.generation)
        && !app.editor_state.lsp.diagnostics_loading
    {
        if app.editor_state.lsp.diagnostics_status
            == crate::editor_lsp::DiagnosticsViewStatus::Ready
        {
            app.editor_state.lsp_sync_settlement_diagnostics_retry = None;
        } else {
            app.editor_state.lsp_sync_settlement_diagnostics_retry = None;
            refresh_editor_diagnostics(app);
        }
    }
}

/// The one argument an LSP read may carry: `query` for workspace symbols,
/// `new_name` for rename preview, or a bounded range for semantic tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EditorLspReadArgument {
    None,
    Query(String),
    NewName(String),
    /// Bounded viewport window for a semantic-token read.
    Range(codegg_protocol::lsp::LspSemanticTokenRangeDto),
}

fn start_editor_lsp_read(
    app: &mut App,
    operation: LspReadOperation,
    argument: EditorLspReadArgument,
) {
    let (query, new_name, range) = match argument {
        EditorLspReadArgument::None => (None, None, None),
        EditorLspReadArgument::Query(query) => (Some(query), None, None),
        EditorLspReadArgument::NewName(name) => (None, Some(name), None),
        EditorLspReadArgument::Range(range) => (None, None, Some(range)),
    };
    let Some(scope) = current_lsp_scope(app) else {
        app.messages_state
            .toasts
            .warning("LSP is unavailable: no project document is open");
        return;
    };
    // Read result panels own the centered surface; dismiss the completion popup.
    app.editor_state.completion.dismiss();
    let Some(request_id) = app.editor_state.lsp.begin_read(&scope) else {
        return;
    };
    if operation == LspReadOperation::SemanticTokens {
        app.editor_state.lsp.semantic_revision = app
            .editor_state
            .session
            .as_ref()
            .and_then(|session| session.try_snapshot())
            .map(|snapshot| snapshot.revision().get());
    }
    let Some(client) = app.core_client.clone() else {
        app.editor_state.lsp.read_loading = false;
        app.editor_state.lsp.read_error = Some("daemon unavailable".to_string());
        if read_opens_panel(operation) {
            app.editor_state.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        }
        return;
    };
    let (line, column) = if operation.is_point() {
        let Some(session) = app.editor_state.session.as_ref() else {
            fail_lsp_read(app, operation, "document attachment unavailable");
            return;
        };
        let Some(snapshot) = session.try_snapshot() else {
            fail_lsp_read(app, operation, "document snapshot unavailable");
            return;
        };
        let cursor = session.presentation().cursor_byte;
        let line = crate::editor::cursor_line(&snapshot, cursor);
        let Some(start) = crate::editor::line_start(&snapshot, line) else {
            fail_lsp_read(app, operation, "cursor position is invalid");
            return;
        };
        let prefix = match snapshot.read_bytes(start, cursor.min(snapshot.len_bytes())) {
            Ok(prefix) => prefix,
            Err(_) => {
                fail_lsp_read(
                    app,
                    operation,
                    "cursor position is not a valid text boundary",
                );
                return;
            }
        };
        (
            Some(u32::try_from(line).unwrap_or(u32::MAX)),
            Some(u32::try_from(prefix.encode_utf16().count()).unwrap_or(u32::MAX)),
        )
    } else {
        (None, None)
    };
    let request = LspReadRequestDto {
        operation,
        session_id: scope.session_id.clone(),
        project_id: Some(scope.project_id.clone()),
        workspace_id: Some(scope.workspace_id.clone()),
        path: if operation == LspReadOperation::WorkspaceSymbols {
            String::new()
        } else {
            scope.path.clone()
        },
        line,
        column,
        query,
        // The daemon resolves the server from the target's extension; ambiguity is reported.
        server_id: None,
        new_name,
        range,
    };
    if let Err(error) = request.validate() {
        app.editor_state.lsp.read_loading = false;
        app.editor_state.lsp.read_error = Some(format!("invalid LSP query: {error:?}"));
        if read_opens_panel(operation) {
            app.editor_state.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        }
        return;
    }
    let Some(attachment) = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.attachment_info())
    else {
        fail_lsp_read(app, operation, "document attachment unavailable");
        return;
    };
    let document_generation = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.try_snapshot())
        .map_or(scope.generation, |snapshot| snapshot.revision().get());
    let coordinator_scope = codegg_client::LspRequestScope {
        frontend_id: "tui".to_owned(),
        attachment_id: attachment.document_id.clone(),
        route_generation: scope.generation,
        connection_generation: app
            .core_client
            .as_ref()
            .map_or(0, |client| client.connection_generation()),
        project_id: scope.project_id.clone(),
        workspace_id: scope.workspace_id.clone(),
        session_id: scope.session_id.clone(),
        document_id: Some(attachment.document_id),
        path: (!request.path.is_empty()).then(|| request.path.clone()),
        server_id: request.server_id.clone(),
    };
    let coordinator_key = codegg_client::LspRequestKey {
        scope: coordinator_scope.clone(),
        operation: codegg_client::LspRequestOperation::Read(operation),
        document_generation,
        position: line.zip(column),
        argument: request.query.clone().or_else(|| request.new_name.clone()),
    };
    let coordinator = app.lsp_request_coordinator.clone();
    let ticket = match coordinator.begin(coordinator_key) {
        codegg_client::LspRequestStart::Started(ticket) => ticket,
        codegg_client::LspRequestStart::AlreadyInFlight => return,
        codegg_client::LspRequestStart::AtCapacity => {
            fail_lsp_read(app, operation, "LSP request queue is full");
            return;
        }
    };
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|id| id.to_string());
    let response_ticket = ticket.clone();
    let response_scope = coordinator_scope.clone();
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_lsp_read",
        tab_id,
        None,
        None,
        async move {
            let cancellation = response_ticket.cancellation_token();
            if operation == LspReadOperation::Hover {
                tokio::select! {
                    _ = cancellation.cancelled() => {
                        let _ = coordinator.finish(&response_ticket, &response_scope, document_generation);
                        return None;
                    }
                    _ = tokio::time::sleep(codegg_client::LSP_INTERACTIVE_DEBOUNCE) => {}
                }
            }
            let request = codegg::core::new_request(
                uuid::Uuid::new_v4().to_string(),
                codegg::protocol::core::CoreRequest::LspReadGet { request },
            );
            let response = tokio::select! {
                _ = cancellation.cancelled() => {
                    let _ = coordinator.finish(&response_ticket, &response_scope, document_generation);
                    return None;
                },
                response = client.request(request) => response,
            };
            if !coordinator.finish(&response_ticket, &response_scope, document_generation) {
                return None;
            }
            let (result, error) = match response {
                Ok(codegg::protocol::core::CoreResponse::LspReadResult { result }) => {
                    (Some(result), None)
                }
                Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                    (None, Some(message))
                }
                Ok(other) => (None, Some(format!("unexpected LSP response: {other:?}"))),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::EditorLspReadFinished {
                request_id,
                scope,
                operation,
                document_revision: document_generation,
                request_position: line.zip(column),
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        let _ =
            app.lsp_request_coordinator
                .finish(&ticket, &coordinator_scope, document_generation);
        app.editor_state.lsp.read_loading = false;
        app.editor_state.lsp.read_error = Some("TUI command channel unavailable".to_string());
        if read_opens_panel(operation) {
            app.editor_state.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
        }
    }
}

/// Whether a read's outcome belongs in the result panel; ambient highlights never open it.
fn read_opens_panel(operation: LspReadOperation) -> bool {
    operation != LspReadOperation::SemanticTokens
}

fn fail_lsp_read(app: &mut App, operation: LspReadOperation, message: &str) {
    app.editor_state.lsp.read_loading = false;
    app.editor_state.lsp.read_error = Some(message.to_string());
    if read_opens_panel(operation) {
        app.editor_state.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
    }
}

pub(crate) fn apply_editor_lsp_read(
    app: &mut App,
    request_id: u64,
    scope: EditorLspScope,
    operation: LspReadOperation,
    result: Option<LspReadResultDto>,
    error: Option<String>,
) {
    if app.editor_state.generation != scope.generation
        || current_lsp_scope(app).as_ref() != Some(&scope)
    {
        return;
    }
    let (result, error) = match result {
        Some(result) if result.operation == operation => (Some(result), error),
        Some(_) => (None, Some("unexpected LSP response operation".to_string())),
        None => (None, error),
    };
    if operation == LspReadOperation::SemanticTokens {
        if !app
            .editor_state
            .lsp
            .apply_semantic_read(request_id, &scope, result, error)
        {
            return;
        }
        // Zero tokens is a valid empty highlight; NotReady/errors/wrong payloads clear.
        let ready = match app.editor_state.lsp.read_result.take() {
            Some(LspReadResultDto {
                status: LspReadStatus::Ready,
                payload:
                    Some(codegg::protocol::lsp::LspReadPayloadDto::SemanticTokens { tokens, truncated }),
                ..
            }) => Some((tokens, truncated)),
            _ => None,
        };
        let current_revision = app
            .editor_state
            .session
            .as_ref()
            .and_then(|session| session.try_snapshot())
            .map(|snapshot| snapshot.revision().get());
        match (ready, current_revision) {
            (Some((tokens, truncated)), Some(current))
                if Some(current) == app.editor_state.lsp.semantic_revision =>
            {
                match validate_semantic_tokens(app, tokens) {
                    Some(validated) => {
                        app.editor_state
                            .lsp
                            .store_semantic(current, validated, truncated);
                    }
                    None => {
                        // No snapshot to validate against: fail closed with no highlight.
                        app.editor_state.lsp.clear_semantic();
                    }
                }
            }
            (Some(_), _) => {
                // Late completion after edit, resync, reconnect, or switch is discarded.
                app.editor_state.lsp.clear_semantic();
            }
            (None, _) => {
                app.editor_state.lsp.clear_semantic();
            }
        }
        return;
    }
    if !app
        .editor_state
        .lsp
        .apply_read(request_id, &scope, result, error)
    {
        return;
    }
    app.editor_state.lsp.panel = Some(crate::editor_lsp::EditorLspPanel::ReadResult);
    // A preview carrying a candidate opens the change review; otherwise it stays in the panel.
    if let Some(candidate) = app.editor_state.lsp.preview_candidate.clone() {
        crate::commands::change_review::open_carried(app, candidate);
    }
}

pub(crate) fn apply_editor_lsp_read_fresh(
    app: &mut App,
    request_id: u64,
    scope: EditorLspScope,
    operation: LspReadOperation,
    document_revision: u64,
    request_position: Option<(u32, u32)>,
    result: Option<LspReadResultDto>,
    error: Option<String>,
) {
    let Some(session) = app.editor_state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    if snapshot.revision().get() != document_revision {
        return;
    }
    if request_position.is_some_and(|requested| editor_lsp_position(session) != Some(requested)) {
        return;
    }
    apply_editor_lsp_read(app, request_id, scope, operation, result, error);
    if operation == LspReadOperation::SelectionRange {
        app.editor_state.lsp.selection_range_revision = Some(document_revision);
        app.editor_state.lsp.selection_range_position = request_position;
        app.editor_state.lsp.selection_range_index = 0;
        if let Some(result) = app.editor_state.lsp.read_result.as_ref() {
            match result.status {
                LspReadStatus::NotReady => app
                    .messages_state
                    .toasts
                    .info("Language server is not ready for structural selection"),
                LspReadStatus::Unsupported => app
                    .messages_state
                    .toasts
                    .info("This language server does not support structural selection"),
                LspReadStatus::Ambiguous => app.messages_state.toasts.info(
                    "Several language servers are attached; structural selection is ambiguous",
                ),
                LspReadStatus::Ready => {}
            }
        }
        apply_structural_selection_at(app, 0);
    }
}

fn structural_selection_step(app: &mut App, expand: bool) {
    let Some(session) = app.editor_state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let revision = snapshot.revision().get();
    let position = editor_lsp_position(session);
    let current_matches = app.editor_state.lsp.selection_range_revision == Some(revision)
        && app.editor_state.lsp.selection_range_position == position
        && app
            .editor_state
            .lsp
            .read_result
            .as_ref()
            .is_some_and(|result| result.operation == LspReadOperation::SelectionRange);
    if !current_matches {
        if expand {
            start_editor_lsp_read(
                app,
                LspReadOperation::SelectionRange,
                EditorLspReadArgument::None,
            );
        } else {
            app.editor_state.notice = Some(EditorNotice::Note(
                "No current syntax selection to shrink".to_string(),
            ));
        }
        return;
    }
    let count = app
        .editor_state
        .lsp
        .read_result
        .as_ref()
        .and_then(|result| result.payload.as_ref())
        .and_then(|payload| match payload {
            codegg::protocol::lsp::LspReadPayloadDto::SelectionRanges { ranges, .. } => {
                Some(ranges.len())
            }
            _ => None,
        })
        .unwrap_or(0);
    let index = app.editor_state.lsp.selection_range_index;
    let next = if expand {
        index.checked_add(1).filter(|next| *next < count)
    } else {
        index.checked_sub(1)
    };
    let Some(next) = next else {
        let message = if expand {
            "No larger syntax range is available"
        } else {
            "No smaller syntax range is available"
        };
        app.editor_state.notice = Some(EditorNotice::Note(message.to_string()));
        return;
    };
    app.editor_state.lsp.selection_range_index = next;
    apply_structural_selection_at(app, next);
}

fn apply_structural_selection_at(app: &mut App, index: usize) {
    let Some(range) = app
        .editor_state
        .lsp
        .read_result
        .as_ref()
        .filter(|result| result.status == LspReadStatus::Ready)
        .and_then(|result| result.payload.as_ref())
        .and_then(|payload| match payload {
            codegg::protocol::lsp::LspReadPayloadDto::SelectionRanges { ranges, .. } => {
                ranges.get(index).cloned()
            }
            _ => None,
        })
    else {
        return;
    };
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let Some(start) = editor_lsp_offset(&snapshot, range.start_line, range.start_column, false)
    else {
        app.messages_state
            .toasts
            .info("The language server returned an invalid structural range");
        return;
    };
    let Some(end) = editor_lsp_offset(&snapshot, range.end_line, range.end_column, true) else {
        app.messages_state
            .toasts
            .info("The language server returned an invalid structural range");
        return;
    };
    if start > end {
        app.messages_state
            .toasts
            .info("The language server returned an inverted structural range");
        return;
    }
    let start = crate::editor::editor_point(&snapshot, start);
    let end = crate::editor::editor_point(&snapshot, end);
    let mut selection =
        crate::helix_selection::Selection::new(start, crate::helix_selection::SelectionMode::Char);
    selection.head = end;
    let presentation = session.presentation_mut();
    presentation.selections = vec![selection];
    presentation.primary_index = 0;
    app.editor_state.lsp.panel = None;
}

fn editor_lsp_offset(
    snapshot: &codegg_document::DocumentSnapshot,
    line: u32,
    utf16_column: u32,
    previous_character: bool,
) -> Option<usize> {
    let line = usize::try_from(line).ok()?;
    let start = crate::editor::line_start(snapshot, line)?;
    let end = crate::editor::line_content_end(snapshot, line)?;
    let text = snapshot.read_bytes(start, end).ok()?;
    let column = crate::editor_lsp::utf16_column_to_byte(&text, utf16_column)?;
    let column = if previous_character && column > 0 {
        text[..column].char_indices().next_back()?.0
    } else {
        column
    };
    Some(start + column)
}

fn editor_lsp_position(session: &TuiDocumentSession) -> Option<(u32, u32)> {
    let snapshot = session.try_snapshot()?;
    let cursor = session.presentation().cursor_byte.min(snapshot.len_bytes());
    let line = crate::editor::cursor_line(&snapshot, cursor);
    let start = crate::editor::line_start(&snapshot, line)?;
    let prefix = snapshot.read_bytes(start, cursor).ok()?;
    Some((
        u32::try_from(line).ok()?,
        u32::try_from(prefix.encode_utf16().count()).ok()?,
    ))
}

fn validate_semantic_tokens(
    app: &App,
    tokens: Vec<codegg::protocol::lsp::LspSemanticTokenDto>,
) -> Option<crate::editor_lsp::ValidatedSemanticTokens> {
    let snapshot = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.try_snapshot())?;
    Some(crate::editor_lsp::validate_semantic_tokens(
        &snapshot, tokens,
    ))
}

/// Ask for this document's semantic tokens; ambient, never opens or closes a panel.
/// Shares `begin_read` so a refresh waits while a panel or read is in flight.
pub(crate) fn request_editor_semantic_tokens(app: &mut App) {
    if current_lsp_scope(app).is_none() {
        return;
    }
    if app.editor_state.lsp.panel.is_some() || app.editor_state.lsp.read_loading {
        return;
    }
    let argument = match semantic_token_viewport_range(app) {
        Some(range) => EditorLspReadArgument::Range(range),
        None => EditorLspReadArgument::None,
    };
    start_editor_lsp_read(app, LspReadOperation::SemanticTokens, argument);
}

/// Lines one semantic-token read asks for from the viewport top, capped by `MAX_LSP_SEMANTIC_TOKENS`.
const SEMANTIC_TOKEN_VIEWPORT_LINES: u32 = 160;

/// Bounded viewport window for the current attachment; `None` keeps the legacy full read.
fn semantic_token_viewport_range(
    app: &App,
) -> Option<codegg_protocol::lsp::LspSemanticTokenRangeDto> {
    let session = app.editor_state.session.as_ref()?;
    Some(semantic_token_range_for_viewport(
        session.presentation().viewport_line,
    ))
}

/// Semantic-token range from a viewport top; end saturates and is never equal to start.
fn semantic_token_range_for_viewport(
    viewport_line: usize,
) -> codegg_protocol::lsp::LspSemanticTokenRangeDto {
    let start_line = u32::try_from(viewport_line).unwrap_or(u32::MAX - 1);
    codegg_protocol::lsp::LspSemanticTokenRangeDto {
        start_line,
        end_line: start_line.saturating_add(SEMANTIC_TOKEN_VIEWPORT_LINES),
    }
}

/// Why a completion scope could not be built for an explicit request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompletionScopeError {
    /// No bound session, attachment, snapshot, or read scope.
    Unavailable,
    /// Cursor is past the bounded position budget on a giant line; refused visibly.
    LineTooLong,
}

/// Build completion scope for an explicit request; errors leave the popup closed.
fn current_completion_scope(app: &App) -> Result<EditorCompletionScope, CompletionScopeError> {
    if app.editor_state.scope != DocumentScope::Workspace {
        return Err(CompletionScopeError::Unavailable);
    }
    let read_scope = current_lsp_scope(app).ok_or(CompletionScopeError::Unavailable)?;
    let session = app
        .editor_state
        .session
        .as_ref()
        .ok_or(CompletionScopeError::Unavailable)?;
    let attachment = session
        .attachment_info()
        .ok_or(CompletionScopeError::Unavailable)?;
    let snapshot = session
        .try_snapshot()
        .ok_or(CompletionScopeError::Unavailable)?;
    let cursor = session.presentation().cursor_byte.min(snapshot.len_bytes());
    let line = editor::cursor_line(&snapshot, cursor);
    let row_start = editor::line_start(&snapshot, line).ok_or(CompletionScopeError::Unavailable)?;
    let character = snapshot
        .utf16_column_bounded(row_start, cursor)
        .map_err(|error| {
            if error == codegg_document::DocumentError::CompletionPrefixTooLong {
                CompletionScopeError::LineTooLong
            } else {
                CompletionScopeError::Unavailable
            }
        })?;
    Ok(EditorCompletionScope {
        read_scope,
        document_id: attachment.document_id,
        revision: attachment.revision,
        line: u32::try_from(line).unwrap_or(u32::MAX),
        character,
    })
}

fn current_local_editor_revision(app: &App) -> Option<codegg_document::DocumentRevision> {
    app.editor_state
        .session
        .as_ref()
        .and_then(|session| session.try_snapshot())
        .map(|snapshot| snapshot.revision())
}

/// Service one due editor idle schedule: settle search or request completion suggestions.
pub(crate) fn service_editor_completion_debounce(app: &mut App, now: std::time::Instant) -> bool {
    let Some(schedule) = app
        .editor_state
        .take_completion_debounce_due(std::time::Instant::now().max(now))
    else {
        return false;
    };
    if schedule.generation != app.editor_state.generation
        || !is_editor_view_active(app)
        || current_local_editor_revision(app) != Some(schedule.local_revision)
    {
        return false;
    }
    let search_active = app
        .editor_state
        .session
        .as_ref()
        .is_some_and(|session| session.presentation().search_active);
    if search_active {
        run_editor_search(&mut app.editor_state, visible_line_estimate());
        return true;
    }
    if app.editor_state.mode() != EditorMode::Insert || current_completion_scope(app).is_err() {
        return false;
    }
    start_editor_completion(app);
    true
}

/// Start one completion request on explicit user action; re-trigger supersedes the prior request.
pub(crate) fn start_editor_completion(app: &mut App) {
    if !app.editor_state.keymap.completion_popup_enabled() {
        return;
    }
    app.editor_state.cancel_completion_debounce();
    let scope = match current_completion_scope(app) {
        Ok(scope) => scope,
        Err(CompletionScopeError::LineTooLong) => {
            app.messages_state
                .toasts
                .warning("Line too long for completion at this position");
            return;
        }
        Err(CompletionScopeError::Unavailable) => {
            app.messages_state
                .toasts
                .warning("Completion needs an open project document");
            return;
        }
    };
    let Some(client) = app.core_client.clone() else {
        app.messages_state.toasts.warning("daemon unavailable");
        return;
    };
    let request = LspCompletionRequestDto {
        session_id: scope.read_scope.session_id.clone(),
        project_id: Some(scope.read_scope.project_id.clone()),
        workspace_id: Some(scope.read_scope.workspace_id.clone()),
        path: scope.read_scope.path.clone(),
        document_id: scope.document_id.clone(),
        revision: scope.revision,
        line: scope.line,
        character: scope.character,
        trigger_character: None,
        max_candidates: codegg_protocol::lsp::MAX_LSP_COMPLETION_CANDIDATES as u32,
    };
    if let Err(error) = request.validate() {
        app.messages_state
            .toasts
            .warning(&format!("invalid completion request: {error:?}"));
        return;
    }
    let coordinator_scope = codegg_client::LspRequestScope {
        frontend_id: "tui".to_owned(),
        attachment_id: scope.document_id.clone(),
        route_generation: scope.read_scope.generation,
        connection_generation: app
            .core_client
            .as_ref()
            .map_or(0, |client| client.connection_generation()),
        project_id: scope.read_scope.project_id.clone(),
        workspace_id: scope.read_scope.workspace_id.clone(),
        session_id: scope.read_scope.session_id.clone(),
        document_id: Some(scope.document_id.clone()),
        path: Some(scope.read_scope.path.clone()),
        server_id: None,
    };
    let coordinator_key = codegg_client::LspRequestKey {
        scope: coordinator_scope.clone(),
        operation: codegg_client::LspRequestOperation::Completion,
        document_generation: scope.revision,
        position: Some((scope.line, scope.character)),
        argument: request.trigger_character.clone(),
    };
    let coordinator = app.lsp_request_coordinator.clone();
    let ticket = match coordinator.begin(coordinator_key) {
        codegg_client::LspRequestStart::Started(ticket) => ticket,
        codegg_client::LspRequestStart::AlreadyInFlight => return,
        codegg_client::LspRequestStart::AtCapacity => {
            app.messages_state
                .toasts
                .warning("LSP request queue is full");
            return;
        }
    };
    let request_id = app.editor_state.completion.begin(&scope);
    // Epoch travels with completion so a pre-reset answer cannot satisfy a post-reset request.
    let epoch = app.editor_state.completion.epoch();
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let task_scope = scope.clone();
    let response_ticket = ticket.clone();
    let response_scope = coordinator_scope.clone();
    let document_generation = scope.revision;
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_completion",
        tab_id,
        None,
        None,
        async move {
            let cancellation = response_ticket.cancellation_token();
            tokio::select! {
                _ = cancellation.cancelled() => {
                    let _ = coordinator.finish(&response_ticket, &response_scope, document_generation);
                    return None;
                }
                _ = tokio::time::sleep(codegg_client::LSP_INTERACTIVE_DEBOUNCE) => {}
            }
            let request = codegg::core::new_request(
                uuid::Uuid::new_v4().to_string(),
                codegg::protocol::core::CoreRequest::LspCompletionGet { request },
            );
            let response = tokio::select! {
                _ = cancellation.cancelled() => {
                    let _ = coordinator.finish(&response_ticket, &response_scope, document_generation);
                    return None;
                },
                response = client.request(request) => response,
            };
            if !coordinator.finish(&response_ticket, &response_scope, document_generation) {
                return None;
            }
            let (result, error) = match response {
                Ok(codegg::protocol::core::CoreResponse::LspCompletionResult { result }) => {
                    (Some(result), None)
                }
                Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                    (None, Some(message))
                }
                Ok(other) => (
                    None,
                    Some(format!("unexpected completion response: {other:?}")),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::EditorCompletionFinished {
                request_id,
                completion_epoch: epoch,
                scope: task_scope,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        let _ =
            app.lsp_request_coordinator
                .finish(&ticket, &coordinator_scope, document_generation);
        app.editor_state.completion.apply(
            request_id,
            epoch,
            &scope,
            None,
            Some("TUI command channel unavailable".to_string()),
        );
    }
}

/// Apply one finished completion request, fenced by generation, scope, and epoch.
pub(crate) fn apply_editor_completion(
    app: &mut App,
    request_id: u64,
    completion_epoch: u64,
    scope: EditorCompletionScope,
    result: Option<LspCompletionResultDto>,
    error: Option<String>,
) {
    if app.editor_state.generation != scope.read_scope.generation
        || current_lsp_scope(app).as_ref() != Some(&scope.read_scope)
    {
        return;
    }
    app.editor_state
        .completion
        .apply(request_id, completion_epoch, &scope, result, error);
}

/// Answer one completion key if the popup owns it: F8 opens/refreshes, Up/Down/j/k
/// move, Enter accepts, Esc dismisses, and any other key dismisses and falls through.
fn handle_completion_key(app: &mut App, key: KeyEvent) -> bool {
    if key.code == KeyCode::F(8) {
        start_editor_completion(app);
        return true;
    }
    // Ctrl-x triggers completion in Insert only; F8 remains the Normal trigger.
    if key.code == KeyCode::Char('x')
        && key.modifiers == KeyModifiers::CONTROL
        && app.editor_state.mode() == EditorMode::Insert
    {
        start_editor_completion(app);
        return true;
    }
    if !app.editor_state.completion.is_open() {
        return false;
    }
    let normal_mode = app.editor_state.mode() == EditorMode::Normal;
    match key.code {
        KeyCode::Esc => {
            app.editor_state.completion.dismiss();
            true
        }
        // Accepting rewrites text, so Enter accepts only in Normal mode.
        KeyCode::Enter if normal_mode => {
            accept_selected_completion(app);
            true
        }
        KeyCode::Up if normal_mode => {
            app.editor_state.completion.select_previous();
            true
        }
        KeyCode::Down if normal_mode => {
            app.editor_state.completion.select_next();
            true
        }
        KeyCode::Char('k') if normal_mode => {
            app.editor_state.completion.select_previous();
            true
        }
        KeyCode::Char('j') if normal_mode => {
            app.editor_state.completion.select_next();
            true
        }
        // In Insert, Tab/Shift-Tab move popup selection; Normal keeps Tab's meaning.
        KeyCode::Tab if !normal_mode => {
            app.editor_state.completion.select_next();
            true
        }
        KeyCode::BackTab if !normal_mode => {
            app.editor_state.completion.select_previous();
            true
        }
        // Any other key dismisses the popup and falls through to the mode table.
        _ => {
            app.editor_state.completion.dismiss();
            false
        }
    }
}

/// Accept the selected candidate only after re-validating scope, generation, identity, revision, and snapshot.
fn accept_selected_completion(app: &mut App) {
    let Some(scope) = app.editor_state.completion.scope.clone() else {
        app.editor_state.completion.dismiss();
        return;
    };
    if current_lsp_scope(app).as_ref() != Some(&scope.read_scope)
        || app.editor_state.generation != scope.read_scope.generation
    {
        app.editor_state.completion.clear();
        app.editor_state.notice = Some(EditorNotice::Note(
            "Completion expired — re-trigger to refresh".to_string(),
        ));
        return;
    }
    let candidate = app.editor_state.completion.selected_candidate().cloned();
    let Some(candidate) = candidate else {
        app.editor_state.notice = Some(EditorNotice::Note("No completion selected".to_string()));
        return;
    };
    let edit = match &candidate.applicability {
        LspCompletionApplicabilityDto::Applicable { edit } => edit.clone(),
        LspCompletionApplicabilityDto::NonApplicable { reason } => {
            let message = match reason {
                LspCompletionUnsupportedReason::Snippet => {
                    "Snippet completions can't be applied yet"
                }
                LspCompletionUnsupportedReason::AdditionalEdits => {
                    "Completion needs additional edits — not applied"
                }
                LspCompletionUnsupportedReason::Command => {
                    "Completion carries a server command — not applied"
                }
                LspCompletionUnsupportedReason::OutOfRange => {
                    "Completion range is outside the current text"
                }
                LspCompletionUnsupportedReason::EditTooLarge => "Completion edit is too large",
                LspCompletionUnsupportedReason::InsertAndReplace => {
                    "Completion range shape isn't supported yet"
                }
            };
            app.editor_state
                .set_notice(EditorNotice::Rejected(message.to_string()));
            return;
        }
    };
    let Some(session) = app.editor_state.session.as_ref() else {
        app.editor_state.completion.dismiss();
        return;
    };
    let attachment = session.attachment_info();
    let snapshot = session.try_snapshot();
    let (Some(attachment), Some(snapshot)) = (attachment, snapshot) else {
        app.editor_state.completion.dismiss();
        return;
    };
    if attachment.document_id != scope.document_id || attachment.revision != scope.revision {
        app.editor_state.completion.clear();
        app.editor_state.notice = Some(EditorNotice::Note(
            "Completion expired — re-trigger to refresh".to_string(),
        ));
        return;
    }
    let stay_insert = app.editor_state.mode() == EditorMode::Insert;
    let Some(resolved) = editor::resolve_completion_edit(&snapshot, &edit, stay_insert) else {
        app.editor_state.notice = Some(EditorNotice::Rejected(
            "Completion no longer applies to the current text".to_string(),
        ));
        return;
    };
    submit_edit(&mut app.editor_state, resolved);
    app.editor_state.completion.dismiss();
}

/// Close the attachment and leave the editor view; leaving happens immediately.
pub(crate) fn close_editor(app: &mut App) {
    app.cancel_lsp_diagnostics_stream();
    // Closing the document closes its file tab.
    if let Some(id) = app.ui_state.files.active_id().cloned() {
        close_file_tab(app, &id);
        leave_editor_view(app);
        return;
    }
    if app.editor_state.scope == DocumentScope::CommitMessage {
        // A tabless commit-message document keeps its attachment and undo history.
        if app.editor_state.is_open() || app.editor_state.session.is_some() {
            let state = std::mem::take(&mut app.editor_state);
            super::git_panel::retain_commit_state(app, state);
        }
        leave_editor_view(app);
        return;
    }
    if !app.editor_state.is_open() {
        leave_editor_view(app);
        return;
    }
    if app.editor_state.provisional_create {
        close_provisional_attached(app);
    } else {
        start_operation(
            app,
            EditorOperation::Close,
            "editor_document_close",
            move |controller| {
                Box::pin(async move {
                    let result = controller.close().await;
                    (result, controller.state().await)
                })
            },
        );
    }
    leave_editor_view(app);
}

/// No-tab fallback for a provisional close; removal rides the close task.
fn close_provisional_attached(app: &mut App) {
    if app.editor_state.is_busy() {
        app.editor_state.set_notice(EditorNotice::from_error(
            &DocumentControllerError::LifecycleBusy,
        ));
        return;
    }
    if !app.editor_state.is_writer() {
        app.editor_state
            .set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(session) = app.editor_state.session.as_ref() else {
        return;
    };
    let Some(info) = session.attachment_info() else {
        return;
    };
    let discard = DiscardTarget {
        project_id: info.project_id,
        workspace_id: info.workspace_id,
        path: info.relative_path,
        scope: info.scope,
    };
    let controller = session.controller();
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let scope_tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_close",
        scope_tab_id,
        None,
        None,
        async move { close_and_discard(controller, core_client, Some(discard)).await },
    );
    if task_id.is_none() {
        app.editor_state.set_notice(EditorNotice::from_transport(
            "TUI command channel unavailable".to_string(),
        ));
        return;
    }
    app.editor_state.detach();
}

struct DiscardTarget {
    project_id: String,
    workspace_id: String,
    path: String,
    scope: DocumentScope,
}

async fn close_and_discard(
    controller: Arc<DocumentController>,
    core_client: Option<Arc<dyn codegg::core::CoreClient>>,
    discard: Option<DiscardTarget>,
) -> Option<TuiCommand> {
    let Some(target) = discard else {
        let _ = controller.close().await;
        return None;
    };
    if let Err(error) = controller.close().await {
        return Some(TuiCommand::DocumentDeleted {
            path: target.path,
            scope: target.scope,
            error: Some(format!(
                "the unsaved new agent was kept: closing the document failed ({})",
                describe_error(&error)
            )),
        });
    }
    let Some(core_client) = core_client else {
        return Some(TuiCommand::DocumentDeleted {
            path: target.path,
            scope: target.scope,
            error: Some(
                "the unsaved new agent was kept: the daemon is unavailable, so it could not be \
                 discarded"
                    .to_string(),
            ),
        });
    };
    // Delete must follow the close round trip or it races the writer lease.
    let result = TuiDocumentSession::delete_file(
        core_client,
        target.project_id,
        target.workspace_id,
        target.path.clone(),
        target.scope,
    )
    .await;
    Some(TuiCommand::DocumentDeleted {
        path: target.path,
        scope: target.scope,
        error: result.err().map(|error| describe_error(&error)),
    })
}

pub(crate) fn close_file_tab(app: &mut App, id: &FileTabId) {
    if let Some(tab) = app.ui_state.files.get(id) {
        if tab.scope == DocumentScope::CommitMessage {
            // Commit message stays attached to the panel rather than closing on the daemon.
            super::git_panel::retain_commit_tab(app, id);
            return;
        }
    }
    if app.ui_state.files.active_id() == Some(id) {
        // Hand the document back to its tab so the close finds it in one place.
        app.swap_editor_state(None);
    }
    let Some(tab) = app.ui_state.files.remove_tab(id) else {
        return;
    };
    if app
        .retained_editor_locator
        .as_ref()
        .and_then(|locator| locator.path.as_deref())
        == Some(tab.path.as_str())
    {
        app.retained_editor_locator = None;
    }
    app.schedule_manifest_save();
    let Some(state) = tab.parked else {
        return;
    };
    let Some(session) = state.session else {
        return;
    };
    let controller = session.controller();
    let discard = if state.provisional_create {
        session.attachment_info().map(|info| DiscardTarget {
            project_id: info.project_id,
            workspace_id: info.workspace_id,
            path: info.relative_path,
            scope: info.scope,
        })
    } else {
        None
    };
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let scope_tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_document_close",
        scope_tab_id,
        None,
        None,
        async move { close_and_discard(controller, core_client, discard).await },
    );
}

/// Leave the editor route without touching the attachment.
fn leave_editor_view(app: &mut App) {
    if !matches!(app.ui_state.routes.current(), crate::route::Route::Editor) {
        return;
    }
    app.close_space_menu();
    if !app.ui_state.routes.back() {
        app.ui_state.routes.navigate_to(crate::route::Route::Home);
    }
    // Reset to Normal so side panels stay usable and the composer still types.
    app.ui_state.input_mode = crate::input::InputMode::Normal;
    app.editor_state.semantic_refresh_due_at = None;
    app.editor_state.cancel_completion_debounce();
    // Disarm the pending prefix so it cannot act on another buffer later.
    app.editor_state.disarm_prefix();
    // Clear the pending count for the same reason.
    clear_count(&mut app.editor_state);
    app.diff_view_state.close_editable();
}

/// Save the attached document; on conflict the draft is retained, never auto-reloaded.
pub(crate) fn save_editor(app: &mut App) {
    if app.editor_state.scope == DocumentScope::CommitMessage {
        app.editor_state.notice = Some(EditorNotice::Note(
            "Commit message is not saved to disk; it stays with this tab".to_string(),
        ));
        return;
    }
    start_operation(
        app,
        EditorOperation::Save,
        "editor_document_save",
        move |controller| {
            Box::pin(async move {
                let result = controller.save().await;
                (result, controller.state().await)
            })
        },
    );
}

/// Reload the attached document from disk, discarding the local draft.
pub(crate) fn reload_editor(app: &mut App) {
    start_operation(
        app,
        EditorOperation::Reload,
        "editor_document_reload",
        move |controller| {
            Box::pin(async move {
                let result = controller.reload_from_disk().await;
                (result, controller.state().await)
            })
        },
    );
}

/// Resync the replica after transport failure; divergent drafts are retained, never replayed.
pub(crate) fn resync_editor(app: &mut App) {
    start_operation(
        app,
        EditorOperation::Resync,
        "editor_document_resync",
        move |controller| {
            Box::pin(async move {
                let result = controller.resync().await;
                (result, controller.state().await)
            })
        },
    );
}

/// Start one guarded lifecycle operation against the attached controller.
fn start_operation<F>(app: &mut App, operation: EditorOperation, name: &'static str, run: F)
where
    F: FnOnce(
            Arc<DocumentController>,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = (Result<(), DocumentControllerError>, DocumentState),
                    > + Send,
            >,
        > + Send
        + 'static,
{
    if !app.editor_state.is_open() {
        return;
    }
    if app.editor_state.is_busy() {
        app.editor_state.set_notice(EditorNotice::from_error(
            &DocumentControllerError::LifecycleBusy,
        ));
        return;
    }
    if operation != EditorOperation::Save && !app.editor_state.is_writer() {
        app.editor_state
            .set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let controller = app
        .editor_state
        .session
        .as_ref()
        .expect("checked above")
        .controller();
    let request_id = app.editor_state.request.begin();
    let generation = app.editor_state.generation;
    app.editor_state.operation = Some(operation);
    app.editor_state.cancel_completion_debounce();
    // Save/reload/resync/close move text or binding under a popup; clear it at initiation.
    app.editor_state.completion.clear();
    if operation == EditorOperation::Save {
        app.editor_state.status = EditorStatus::Flushing;
    }
    app.editor_state.clear_notice();

    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        name,
        tab_id,
        None,
        None,
        async move {
            let (result, state) = run(controller).await;
            Some(TuiCommand::EditorOperationFinished {
                request_id,
                generation,
                operation,
                error: result.as_ref().err().map(describe_error),
                state,
            })
        },
    );
    if task_id.is_none() {
        let _ = app
            .editor_state
            .request
            .fail(request_id, "TUI command channel unavailable".to_string());
        app.editor_state.operation = None;
        app.editor_state.set_notice(EditorNotice::from_transport(
            "TUI command channel unavailable".to_string(),
        ));
    }
}

/// Apply one completed lifecycle operation.
pub(crate) fn apply_editor_operation_finished(
    app: &mut App,
    request_id: u64,
    generation: u64,
    operation: EditorOperation,
    error: Option<String>,
    state: DocumentState,
) {
    if app.editor_state.generation != generation {
        // A completed save on a parked document still has to make it permanent.
        if operation == EditorOperation::Save && error.is_none() {
            if let Some(editor) = app.editor_state_for_generation(generation) {
                editor.provisional_create = false;
            }
        }
        return;
    }
    if let Some(message) = error {
        if !app.editor_state.request.fail(request_id, message) {
            return;
        }
        app.editor_state.operation = None;
        app.editor_state.status = EditorStatus::from_state(&state);
        if operation == EditorOperation::Close {
            app.editor_state.detach();
        }
        return;
    }
    if !app.editor_state.request.finish(request_id) {
        return;
    }
    app.editor_state.operation = None;
    app.editor_state.status = EditorStatus::from_state(&state);
    if operation.clears_undo_history() {
        if let Some(session) = app.editor_state.session.as_mut() {
            editor::clear_history(session.presentation_mut());
        }
    }
    // A replaced revision leaves stale semantic spans; never paint them.
    if matches!(
        operation,
        EditorOperation::Reload | EditorOperation::Resync | EditorOperation::Save
    ) {
        app.editor_state.lsp.clear_semantic();
        if !app.editor_state.lsp.diagnostics.is_empty() {
            app.editor_state.lsp.diagnostics_stale = true;
        }
    }
    if operation == EditorOperation::Close {
        app.editor_state.detach();
    } else if operation == EditorOperation::Save {
        app.editor_state.provisional_create = false;
        refresh_editor_diagnostics(app);
        request_editor_semantic_tokens(app);
        crate::commands::workspace_changes::refresh(app);
        // Saved agent config refreshes the `/agents` registry through the same path as `/reload`.
        if let Some(path) = app.editor_state.path.clone() {
            // Scope-qualified: `build.toml` at a workspace path is not the global agent config.
            if crate::commands::agent_editor::is_agent_config_path(&path, app.editor_state.scope) {
                super::agents::refresh_assets_for_session(
                    app,
                    false,
                    super::agents::AssetRefreshTrigger::Internal,
                );
            }
        }
        // `:wq` closes only after the write succeeds.
        if app.editor_state.close_after_save {
            app.editor_state.close_after_save = false;
            close_editor(app);
        }
    }
}

/// Apply a completed workspace-file delete; a deleted agent config refreshes the registry.
pub(crate) fn apply_document_deleted(
    app: &mut App,
    path: String,
    scope: DocumentScope,
    error: Option<String>,
) {
    if let Some(message) = error {
        app.messages_state.toasts.error(&message);
        return;
    }
    if app.editor_state.path.as_deref() == Some(path.as_str()) && app.editor_state.scope == scope {
        app.editor_state.locator_suppressed = true;
    }
    if app
        .retained_editor_locator
        .as_ref()
        .and_then(|locator| locator.path.as_deref())
        == Some(path.as_str())
    {
        app.retained_editor_locator = None;
    }
    app.schedule_manifest_save();
    if crate::commands::agent_editor::is_agent_config_path(&path, scope) {
        super::agents::refresh_assets_for_session(
            app,
            false,
            super::agents::AssetRefreshTrigger::Internal,
        );
        // Both projections of the registry move together.
        crate::commands::agent_editor::reload_agents_rows(app);
    }
}

pub(crate) fn describe_error(error: &DocumentControllerError) -> String {
    EditorNotice::from_error(error).message()
}

/// Whether an edit leaves the cursor at the end of inserted text, so a typing run continues.
fn typing_run_continues(forward: &codegg_document::TextTransaction, cursor_after: usize) -> bool {
    if forward.edits.len() != 1 {
        return false;
    }
    let edit = &forward.edits[0];
    edit.range.start == edit.range.end && cursor_after == edit.range.start + edit.insert.len()
}

/// Submit one resolved edit through the controller and adopt the result; undo is recorded
/// only after acceptance. Returns whether the controller accepted the transaction.
pub(super) fn submit_edit(state: &mut EditorState, edit: editor::EditorEdit) -> bool {
    let editor::EditorEdit {
        transaction,
        inverse,
        bytes,
        cursor_after,
        stay_insert,
    } = edit;
    // Drop search matches on edits; their offsets refer to the pre-edit text.
    // Capture selections before the controller is asked so undo can restore them.
    let selections_before = state
        .session
        .as_ref()
        .map(|session| session.presentation().selections.clone())
        .unwrap_or_default();
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().cancel_search();
    }
    let forward = transaction.clone();
    // First edit byte seeds the highlighter prefix check; resolved to a line post-edit.
    let first_edit_byte = transaction.edits.first().map(|edit| edit.range.start);
    let Some(session) = state.session.as_ref() else {
        return false;
    };
    let controller = session.controller();
    let cursor_before = session.presentation().cursor_byte;
    match controller.apply_local(transaction) {
        Ok(_) => {
            // Clamp against the post-edit snapshot.
            let after = controller.try_snapshot().map(|(snapshot, _)| snapshot);
            if let (Some(byte), Some(snapshot)) = (first_edit_byte, after.as_ref()) {
                state
                    .highlight
                    .note_edit_from(editor::cursor_line(snapshot, byte));
            }
            let Some(session) = state.session.as_mut() else {
                return false;
            };
            let presentation = session.presentation_mut();
            match &after {
                Some(snapshot) => {
                    presentation.cursor_byte = editor::clamp_offset(snapshot, cursor_after);
                    presentation.viewport_line = presentation
                        .viewport_line
                        .min(snapshot.len_lines().saturating_sub(1));
                }
                None => presentation.cursor_byte = cursor_after,
            }
            // An accepted edit invalidates held selections; undo restores them from `selections_before`.
            presentation.clear_selections();
            // Clear the desired column because the edit changes its reference text.
            presentation.desired_column = None;
            if stay_insert {
                // Accepting an insert edit moves the presentation to Insert; caller mirrors input_mode.
                presentation.mode = EditorMode::Insert;
            }
            // A typing burst is one undo step; edits that do not continue the run are pushed alone.
            // Open-line verbs leave the cursor at the run's start, so they are their own undo step.
            let in_insert = presentation.mode == EditorMode::Insert;
            if in_insert
                && typing_run_continues(&forward, presentation.cursor_byte)
                && editor::absorb_insert_edit(
                    presentation,
                    &forward,
                    bytes,
                    cursor_before,
                    selections_before.clone(),
                )
            {
            } else {
                editor::commit_insert_session(presentation);
                editor::push_undo(
                    presentation,
                    forward,
                    inverse,
                    bytes,
                    cursor_before,
                    selections_before,
                );
            }
            // Spans bind to the old revision; clear and re-ask after the quiet period.
            state.lsp.clear_semantic();
            state.arm_semantic_refresh(std::time::Instant::now() + SEMANTIC_REFRESH_QUIET_PERIOD);
            // Any local edit invalidates the completion popup and pending request.
            state.completion.clear();
            if !state.lsp.diagnostics.is_empty() {
                state.lsp.diagnostics_stale = true;
            }
            state.status = EditorStatus::DirtyLocal;
            state.clear_notice();
            if state.inline_assist.invalidate_region() {
                state.set_notice(EditorNotice::Note(
                    "the document changed — the generated region was discarded".to_string(),
                ));
            }
            true
        }
        Err(error) => {
            // Destructive-phase and queue-full refusals leave local text and history alone.
            state.set_notice(EditorNotice::from_error(&error));
            false
        }
    }
}

/// Whether the editor may accept a local edit right now.
pub(super) fn editable(state: &EditorState) -> bool {
    state.is_open() && !state.is_busy() && state.is_writer() && !state.status.blocks_edits()
}

/// Delete `ranges` as one transaction through the one edit funnel; returns whether accepted.
/// `stay_insert` moves to Insert only on acceptance; `yank` writes only after acceptance.
fn submit_range_delete(
    state: &mut EditorState,
    ranges: Vec<std::ops::Range<usize>>,
    stay_insert: bool,
    yank: YankTarget,
) -> bool {
    let Some(session) = state.session.as_ref() else {
        return false;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return false;
    };
    let yanked = if matches!(yank, YankTarget::Unnamed) {
        read_range_text(&snapshot, &ranges)
    } else {
        String::new()
    };
    match editor::delete_ranges(&snapshot, ranges) {
        editor::RangeSetEdit::Edit(mut edit, _) => {
            edit.stay_insert = stay_insert;
            let accepted = submit_edit(state, edit);
            if accepted && !yanked.is_empty() {
                // Store after submission: `submit_edit` clears the notice on success.
                store_in_unnamed(state, &yanked);
            }
            accepted
        }
        editor::RangeSetEdit::Empty => false,
        // Refused, not truncated: a partial multi-cursor delete cannot be described by undo/redo.
        editor::RangeSetEdit::TooMany(count) => {
            state.set_notice(EditorNotice::Rejected(format!(
                "too many selections to delete at once: {count} (limit {max})",
                max = codegg_protocol::document::MAX_DOCUMENT_EDITS
            )));
            false
        }
    }
}

/// Bytes covered by `ranges`, concatenated; unreadable members are skipped.
pub(super) fn read_range_text(
    snapshot: &codegg_document::DocumentSnapshot,
    ranges: &[std::ops::Range<usize>],
) -> String {
    let mut text = String::new();
    for range in ranges {
        if let Ok(part) = snapshot.read_bytes(range.start, range.end) {
            text.push_str(&part);
        }
    }
    text
}

/// Write the unnamed register and disclose a truncated write.
fn store_in_unnamed(state: &mut EditorState, text: &str) {
    let outcome = state.session.as_mut().map(|session| {
        session
            .presentation_mut()
            .write_register(RegisterName::Unnamed, text)
    });
    if let Some(RegisterWrite::Truncated { stored, requested }) = outcome {
        state.set_notice(EditorNotice::Note(format!(
            "the unnamed register kept the first {stored} of {requested} bytes"
        )));
    }
}

/// Apply one motion command. Never touches text.
pub(crate) fn editor_motion(state: &mut EditorState, command: EditorCommand, visible_lines: usize) {
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let before = Some(session.presentation().cursor_byte);
    if let Some(session) = state.session.as_mut() {
        editor::apply_motion(
            session.presentation_mut(),
            &snapshot,
            command,
            visible_lines,
        );
    }
    // Lift motion notes each time so disclosures describe only the latest keystroke.
    lift_motion_notes(state);
    // Only named destinations record a jump, and only when they moved.
    if editor::is_named_destination(command) {
        note_jumplist_jump(state, before);
    }
}

/// Move a motion's disclosure from the presentation into the notice; read both notes
/// together and set or clear so a later motion cannot retain stale words.
fn lift_motion_notes(state: &mut EditorState) {
    let label = state
        .session
        .as_mut()
        .map(|session| {
            let presentation = session.presentation_mut();
            let paragraph = presentation.paragraph_note;
            presentation.paragraph_note = editor::ParagraphNote::None;
            let bracket = presentation.match_note;
            presentation.match_note = editor::MatchNote::None;
            paragraph.label().or_else(|| bracket.label())
        })
        .unwrap_or_default();
    match label {
        Some(label) => state.set_notice(EditorNotice::Note(label)),
        None => state.clear_notice(),
    }
}

/// Apply one normal-mode editing command.
pub(crate) fn editor_editing_command(state: &mut EditorState, command: EditorCommand) {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let Some(edit) = editor::resolve_edit(&snapshot, session.presentation(), command) else {
        return;
    };
    submit_edit(state, edit);
}

/// Apply one verb that acts on the held selection; selection invalidation lives in `submit_edit`.
fn editor_editing_verb(
    state: &mut EditorState,
    build: impl FnOnce(
        &codegg_document::DocumentSnapshot,
        &TuiDocumentPresentation,
    ) -> Option<editor::EditorEdit>,
) {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let edit = {
        let Some(session) = state.session.as_mut() else {
            return;
        };
        let Some(snapshot) = session.try_snapshot() else {
            return;
        };
        build(&snapshot, session.presentation())
    };
    let Some(edit) = edit else {
        return;
    };
    submit_edit(state, edit);
}

/// Read the clipboard and run one clipboard-backed verb (not register-aware).
fn run_clipboard_verb(app: &mut App, verb: ClipboardVerb) {
    apply_clipboard_text(app, verb, codegg::util::clipboard::read_from_clipboard());
}

/// Core of a clipboard verb with the read already performed; `None` means the system
/// refused. Read-only/busy, read failure, and empty clipboard are reported separately.
fn apply_clipboard_text(app: &mut App, verb: ClipboardVerb, read: Option<String>) {
    if !editable(&app.editor_state) {
        app.editor_state
            .set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(text) = read else {
        app.editor_state.notice = Some(EditorNotice::Note(
            "Clipboard unavailable — nothing to paste".to_string(),
        ));
        return;
    };
    if text.is_empty() {
        app.editor_state.notice = Some(EditorNotice::Note("Clipboard is empty".to_string()));
        return;
    }
    apply_paste_text(app, verb, &text);
}

/// Run one paste verb against the selected register's bytes; refusals name the reason.
fn apply_register_text(app: &mut App, verb: ClipboardVerb, register: RegisterName) {
    let read: Option<Result<String, RegisterRefusal>> =
        app.editor_state.session.as_ref().map(|session| {
            session
                .presentation()
                .read_register(register)
                .map(str::to_owned)
        });
    let Some(read) = read else {
        return;
    };
    match read {
        Err(refusal) => {
            app.editor_state.notice = Some(EditorNotice::Note(refusal.message()));
        }
        Ok(text) => apply_paste_text(app, verb, &text),
    }
}

/// Shared paste edit funnel for clipboard and register sources.
fn apply_paste_text(app: &mut App, verb: ClipboardVerb, text: &str) {
    editor_editing_verb(&mut app.editor_state, |snapshot, presentation| {
        verb.build(snapshot, presentation, text)
    });
}

/// Seed the unnamed register from the clipboard once at open; `read` is injected for tests.
fn seed_register_from_clipboard(app: &mut App, read: Option<String>) {
    let Some(text) = read else {
        return;
    };
    if let Some(session) = app.editor_state.session.as_mut() {
        session.presentation_mut().seed_unnamed_register(&text);
    }
}

/// Which way through the history a traversal moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryStep {
    Earlier,
    Later,
}

/// Whether traversal walks the history branch (`u`/`U`) or creation order (`Alt-u`/`Alt-U`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryWalk {
    Branch,
    CreationOrder,
}

impl HistoryWalk {
    fn reports(self) -> bool {
        matches!(self, Self::CreationOrder)
    }
}

/// Boundary sentence reported by creation-order walks; branch walks stay silent.
fn history_boundary(step: HistoryStep, walk: HistoryWalk) -> &'static str {
    match (walk, step) {
        (HistoryWalk::CreationOrder, HistoryStep::Earlier) => "no earlier state",
        (HistoryWalk::CreationOrder, HistoryStep::Later) => "no later state",
        (HistoryWalk::Branch, HistoryStep::Earlier) => "no parent state",
        (HistoryWalk::Branch, HistoryStep::Later) => "no branch state",
    }
}

/// Move the history cursor one step and the document with it; cursor moves only after
/// each transaction is accepted, and a partway refusal leaves it on the reached node.
fn traverse_history(state: &mut EditorState, step: HistoryStep, walk: HistoryWalk) {
    // Commit any open typing burst first so `u` sees the reader's own typing.
    {
        let Some(session) = state.session.as_mut() else {
            return;
        };
        editor::commit_insert_session(session.presentation_mut());
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let presentation = session.presentation();
    let target = match (walk, step) {
        (HistoryWalk::Branch, HistoryStep::Earlier) => {
            editor::history_node(presentation, presentation.history_cursor).map(|node| node.parent)
        }
        (HistoryWalk::Branch, HistoryStep::Later) => {
            editor::redo_entry(presentation).map(|node| node.created)
        }
        (HistoryWalk::CreationOrder, HistoryStep::Earlier) => {
            editor::creation_order_back(presentation)
        }
        (HistoryWalk::CreationOrder, HistoryStep::Later) => {
            editor::creation_order_forward(presentation)
        }
    };
    let edges = target
        .map(|to| editor::history_edges(presentation, to))
        .unwrap_or_default();
    if edges.is_empty() {
        // At the boundary, report only when this gesture reports.
        if walk.reports() {
            let message = history_boundary(step, walk);
            state.set_notice(EditorNotice::Note(message.to_string()));
        }
        return;
    }
    // Point the highlighter at the earliest touched byte, resolved post-edit.
    let controller = session.controller();
    let mut applied = 0usize;
    let mut refusal = None;
    for edge in &edges {
        match controller.apply_local(edge.transaction.clone()) {
            Ok(_) => applied += 1,
            Err(error) => {
                refusal = Some(error);
                break;
            }
        }
    }
    if applied == 0 {
        // First edge refused: nothing moved, so nothing is recorded.
        if let Some(error) = refusal {
            state.set_notice(EditorNotice::from_error(&error));
        }
        return;
    }
    let after = controller.try_snapshot().map(|(snapshot, _)| snapshot);
    let first_edit_byte = edges[..applied]
        .iter()
        .filter_map(|edge| edge.transaction.edits.first())
        .map(|edit| edit.range.start)
        .min();
    if let (Some(byte), Some(snapshot)) = (first_edit_byte, after.as_ref()) {
        state
            .highlight
            .note_edit_from(editor::cursor_line(snapshot, byte));
    }
    let Some(session) = state.session.as_mut() else {
        return;
    };
    let presentation = session.presentation_mut();
    // Cursor adopts the last edge that landed.
    let landed = edges[applied - 1].lands_on;
    match walk {
        // Branch walk records the child left for deterministic next U.
        HistoryWalk::Branch => {
            let moved = match step {
                HistoryStep::Earlier => editor::move_history_cursor_back(presentation),
                HistoryStep::Later => editor::move_history_cursor_forward(presentation),
            };
            debug_assert!(moved, "the edge was resolved from this cursor");
        }
        // Time jump records no branch entry.
        HistoryWalk::CreationOrder => {
            editor::set_history_cursor(presentation, landed);
        }
    }
    debug_assert_eq!(
        presentation.history_cursor, landed,
        "the cursor names the node the last applied edge landed on"
    );
    // The last edge restores the position recorded for its direction.
    let edge = &edges[applied - 1];
    let observed = editor::history_node(presentation, edge.entry).map(|node| {
        if edge.lands_on == node.created {
            (node.cursor_after, node.selections_after.clone())
        } else {
            (node.cursor_before, node.selections_before.clone())
        }
    });
    match (&after, observed) {
        (Some(snapshot), Some((cursor_before, selections))) => {
            presentation.cursor_byte = editor::clamp_offset(snapshot, cursor_before);
            presentation.restore_selections(&selections);
            presentation.viewport_line = presentation
                .viewport_line
                .min(snapshot.len_lines().saturating_sub(1));
        }
        (None, Some((cursor_before, selections))) => {
            presentation.cursor_byte = cursor_before;
            presentation.restore_selections(&selections);
        }
        _ => {}
    }
    presentation.mode = EditorMode::Normal;
    // Text changed under the cursor; see `submit_edit`.
    presentation.desired_column = None;
    state.lsp.clear_semantic();
    state.completion.clear();
    if !state.lsp.diagnostics.is_empty() {
        state.lsp.diagnostics_stale = true;
    }
    state.status = EditorStatus::DirtyLocal;
    // A partway refusal is reported; a completed path clears the row.
    match refusal {
        Some(error) => state.set_notice(EditorNotice::from_error(&error)),
        None => state.clear_notice(),
    }
}

/// Undo the newest local edit; walks the branch and is silent at the boundary.
pub(crate) fn editor_undo(state: &mut EditorState) {
    traverse_history(state, HistoryStep::Earlier, HistoryWalk::Branch);
}

/// Redo the newest undone edit; walks the branch and is silent at the boundary.
pub(crate) fn editor_redo(state: &mut EditorState) {
    traverse_history(state, HistoryStep::Later, HistoryWalk::Branch);
}

/// Step one node back in creation order across the fork; reports its boundary.
pub(crate) fn editor_history_earlier(state: &mut EditorState) {
    traverse_history(state, HistoryStep::Earlier, HistoryWalk::CreationOrder);
}

/// Step one node forward in creation order; reports its boundary.
pub(crate) fn editor_history_later(state: &mut EditorState) {
    traverse_history(state, HistoryStep::Later, HistoryWalk::CreationOrder);
}

/// Insert literal text at the cursor in insert mode.
pub(crate) fn editor_insert_literal(state: &mut EditorState, text: &str) {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let offset = session.presentation().cursor_byte;
    let Some(edit) = editor::insert_text(&snapshot, offset, text) else {
        return;
    };
    submit_edit(state, edit);
}

const INLINE_CONTEXT_BEFORE: u32 = 2_048;
const INLINE_CONTEXT_AFTER: u32 = 2_048;

pub(crate) fn open_inline_prompt(app: &mut App) {
    let Some(session) = app.editor_state.session.as_ref() else {
        return;
    };
    if session.try_snapshot().is_none() {
        return;
    }
    app.editor_state.inline_assist.open_field();
}

fn inline_effort_labels(app: &App) -> Vec<String> {
    crate::commands::reasoning::option_set(app)
        .options
        .iter()
        .filter_map(|option| match option {
            codegg::protocol::core::ReasoningMode::Effort(label) => Some(label.clone()),
            _ => None,
        })
        .collect()
}

fn handle_inline_prompt_key(app: &mut App, key: KeyEvent) -> bool {
    if key.code == KeyCode::Tab && key.modifiers == KeyModifiers::NONE {
        let models = app.agent_state.models.clone();
        if let Some(field) = app.editor_state.inline_assist.field_mut() {
            field.cycle_model(&models);
        }
        return true;
    }
    if key.code == KeyCode::BackTab {
        let efforts = inline_effort_labels(app);
        if let Some(field) = app.editor_state.inline_assist.field_mut() {
            field.cycle_reasoning(&efforts);
        }
        return true;
    }
    let Some(field) = app.editor_state.inline_assist.field_mut() else {
        return false;
    };
    match crate::editor_inline_assist::handle_field_key(field, key) {
        crate::editor_inline_assist::InlinePromptOutcome::Submit => {
            submit_inline_prompt(app);
            true
        }
        crate::editor_inline_assist::InlinePromptOutcome::Dismiss => {
            app.editor_state.inline_assist.dismiss_field();
            app.editor_state.set_notice(EditorNotice::Note(
                "the inline prompt was dismissed".to_string(),
            ));
            true
        }
        crate::editor_inline_assist::InlinePromptOutcome::Consumed => true,
        crate::editor_inline_assist::InlinePromptOutcome::Unhandled => {
            !(key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL)
        }
    }
}

fn submit_inline_prompt(app: &mut App) {
    let Some(field) = app.editor_state.inline_assist.field() else {
        return;
    };
    let instruction = field.instruction().trim().to_string();
    if instruction.is_empty() {
        app.editor_state.inline_assist.dismiss_field();
        app.editor_state.set_notice(EditorNotice::Note(
            "the inline prompt needs an instruction".to_string(),
        ));
        return;
    }
    let Some(session) = app.editor_state.session.as_ref() else {
        return;
    };
    let Some(info) = session.attachment_info() else {
        return;
    };
    let anchor = session.presentation().cursor_byte as u64;
    let choices = field.choices().clone();
    let Some(core_client) = app.core_client.clone() else {
        app.editor_state.set_notice(EditorNotice::Note(
            "the inline prompt needs the daemon".to_string(),
        ));
        return;
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    let generation = app.editor_state.generation;
    let document_id = info.document_id.clone();
    let document_revision = info.revision;
    app.editor_state.inline_assist.begin_request(
        crate::editor_inline_assist::InlineAssistRequest {
            request_id: request_id.clone(),
            document_id: document_id.clone(),
            document_revision,
            generation,
            anchor,
            instruction: instruction.clone(),
        },
    );
    app.editor_state.inline_assist.dismiss_field();
    app.editor_state.set_notice(EditorNotice::Note(
        "asking the model for an insertion".to_string(),
    ));
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    let project_id = info.project_id.clone();
    let workspace_id = info.workspace_id.clone();
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Editor,
        "editor_inline_generate",
        tab_id,
        None,
        None,
        async move {
            let request = codegg::core::new_request(
                uuid::Uuid::new_v4().to_string(),
                codegg::protocol::core::CoreRequest::EditorInlineGenerate {
                    request_id: request_id.clone(),
                    project_id,
                    workspace_id,
                    document_id: document_id.clone(),
                    document_revision,
                    anchor,
                    context_before: INLINE_CONTEXT_BEFORE,
                    context_after: INLINE_CONTEXT_AFTER,
                    instruction: instruction.clone(),
                    model: choices.model.clone(),
                    reasoning: choices.reasoning.clone(),
                },
            );
            let outcome = match core_client.request(request).await {
                Ok(codegg::protocol::core::CoreResponse::EditorInlineGenerated {
                    outcome, ..
                }) => outcome,
                Ok(codegg::protocol::core::CoreResponse::Error { code, .. }) => {
                    codegg::protocol::core::EditorInlineOutcome::Refused { code }
                }
                Ok(_) => codegg::protocol::core::EditorInlineOutcome::Refused {
                    code: "unexpected_response".to_string(),
                },
                Err(_) => codegg::protocol::core::EditorInlineOutcome::Refused {
                    code: "transport_error".to_string(),
                },
            };
            Some(TuiCommand::EditorInlineGenerated {
                request_id,
                generation,
                document_id,
                document_revision,
                outcome,
            })
        },
    );
    if task_id.is_none() {
        app.editor_state.inline_assist.cancel_request();
        app.editor_state.set_notice(EditorNotice::Note(
            "the inline prompt could not start".to_string(),
        ));
    }
}

pub(crate) fn apply_editor_inline_generated(
    app: &mut App,
    request_id: String,
    document_id: String,
    document_revision: u64,
    outcome: codegg::protocol::core::EditorInlineOutcome,
) {
    let answer = crate::editor_inline_assist::InlineAnswer {
        request_id,
        document_id,
        document_revision,
        outcome,
    };
    let result = app
        .editor_state
        .inline_assist
        .apply_answer(&answer, app.editor_state.generation);
    use crate::editor_inline_assist::InlineAnswerOutcome as Outcome;
    match result {
        Outcome::Accepted => {
            app.editor_state.inline_assist.cancel_request();
            app.editor_state.set_notice(EditorNotice::Note(
                "the model answered — review the generated region".to_string(),
            ));
        }
        Outcome::Refused(code) => {
            app.editor_state.inline_assist.cancel_request();
            app.editor_state.set_notice(EditorNotice::Rejected(format!(
                "the inline generation was refused ({code})"
            )));
        }
        Outcome::OverBudget => {
            app.editor_state.inline_assist.cancel_request();
            app.editor_state.set_notice(EditorNotice::Rejected(
                "the generated answer was too large to review".to_string(),
            ));
        }
        Outcome::StaleGeneration | Outcome::StaleRevision => {
            app.editor_state.inline_assist.cancel_request();
            app.editor_state.set_notice(EditorNotice::Note(
                "the document changed — the generated answer was dropped".to_string(),
            ));
        }
        Outcome::Superseded => {
            app.editor_state.set_notice(EditorNotice::Note(
                "a newer inline request superseded this one".to_string(),
            ));
        }
    }
}

pub(crate) fn approve_inline_region(app: &mut App) -> bool {
    let Some(session) = app.editor_state.session.as_ref() else {
        return false;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return false;
    };
    let Some(info) = session.attachment_info() else {
        return false;
    };
    let region = match app
        .editor_state
        .inline_assist
        .region_for_approval(&info.document_id, info.revision)
    {
        Ok(region) => region.clone(),
        Err(refusal) => {
            let notice = match refusal {
                crate::editor_inline_assist::InlineApprovalRefusal::NoRegion
                | crate::editor_inline_assist::InlineApprovalRefusal::StaleDocument => {
                    EditorNotice::Note(refusal.message())
                }
                crate::editor_inline_assist::InlineApprovalRefusal::StaleRevision { .. } => {
                    EditorNotice::Rejected(refusal.message())
                }
            };
            app.editor_state.set_notice(notice);
            return false;
        }
    };
    let Some(mut edit) =
        crate::editor::insert_text(&snapshot, region.anchor as usize, &region.generated_text)
    else {
        app.editor_state.set_notice(EditorNotice::Rejected(
            "the generated text could not be inserted here".to_string(),
        ));
        return false;
    };
    edit.stay_insert = false;
    edit.cursor_after = edit.cursor_after.saturating_sub(1);
    if !submit_edit(&mut app.editor_state, edit) {
        return false;
    }
    app.editor_state.set_notice(EditorNotice::Note(
        "the generated region was inserted".to_string(),
    ));
    true
}

fn inline_menu_is_open(app: &App) -> bool {
    let Some(session) = app.editor_state.session.as_ref() else {
        return false;
    };
    let Some(info) = session.attachment_info() else {
        return false;
    };
    let cursor = session.presentation().cursor_byte;
    let state = &app.editor_state.inline_assist;
    !state.is_generating()
        && !state.is_field_open()
        && state.region_is_reviewable(&info.document_id, info.revision, cursor)
}

fn handle_inline_menu_key(app: &mut App, key: KeyEvent) -> bool {
    if !inline_menu_is_open(app) {
        return false;
    }
    match key.code {
        KeyCode::Char('a') => {
            approve_inline_region(app);
            true
        }
        KeyCode::Char('d') => {
            discard_inline_region(app);
            true
        }
        KeyCode::Char('e') => {
            let instruction = app
                .editor_state
                .inline_assist
                .region()
                .map(|region| region.instruction.clone());
            if let Some(instruction) = instruction {
                app.editor_state
                    .inline_assist
                    .reopen_field_with(instruction);
                app.editor_state.set_notice(EditorNotice::Note(
                    "the region was discarded — edit the instruction and try again".to_string(),
                ));
            }
            true
        }
        _ => false,
    }
}

pub(crate) fn discard_inline_region(app: &mut App) -> bool {
    let discarded = app.editor_state.inline_assist.discard_region();
    if discarded {
        app.editor_state.set_notice(EditorNotice::Note(
            "the generated region was discarded".to_string(),
        ));
    }
    discarded
}

/// Delete backwards from the cursor in insert mode.
pub(crate) fn editor_delete_backward(state: &mut EditorState) {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let cursor = session.presentation().cursor_byte;
    if cursor == 0 {
        return;
    }
    let start = editor::prev_char_boundary(&snapshot, cursor);
    let Some(edit) = editor::delete_range(&snapshot, start..cursor) else {
        return;
    };
    submit_edit(state, edit);
}

/// Delete back to the start of the current line in Insert (Helix `kill_to_line_start`).
pub(crate) fn editor_kill_to_line_start(state: &mut EditorState) {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let cursor = session.presentation().cursor_byte;
    let Some(edit) = editor::kill_to_line_start(&snapshot, cursor) else {
        return;
    };
    submit_edit(state, edit);
}

/// Delete the word before the cursor in Insert, stopping at the line boundary.
pub(crate) fn editor_delete_word_backward(state: &mut EditorState) {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let cursor = session.presentation().cursor_byte;
    let Some(edit) = editor::delete_word_backward(&snapshot, cursor) else {
        return;
    };
    submit_edit(state, edit);
}

/// Delete the word after the cursor in Insert, stopping at the line boundary.
pub(crate) fn editor_delete_word_forward(state: &mut EditorState) {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return;
    }
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let cursor = session.presentation().cursor_byte;
    let Some(edit) = editor::delete_word_forward(&snapshot, cursor) else {
        return;
    };
    submit_edit(state, edit);
}

/// Return the keyboard to Helix verbs and the bottom input box; closes any held selection.
pub(crate) fn enter_editor_normal(app: &mut App) {
    app.ui_state.input_mode = crate::input::InputMode::Normal;
    leave_insert_mode(&mut app.editor_state);
}

/// Leave select mode while keeping the held selection visible.
pub(crate) fn leave_editor_select(app: &mut App) {
    if let Some(session) = app.editor_state.session.as_mut() {
        session.presentation_mut().mode = EditorMode::Normal;
    }
}

/// Leave Insert in the model and commit the typing burst as one undo step.
pub(crate) fn leave_insert_mode(state: &mut EditorState) {
    state.cancel_completion_debounce();
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.mode = EditorMode::Normal;
        presentation.clear_selections();
        // Commit the insert burst so undo after leaving Insert takes back the whole burst.
        editor::commit_insert_session(presentation);
    }
}

/// Handle one key while the file tree holds focus; returns false for keys the tree does not own.
fn handle_file_tree_key(app: &mut App, key: KeyEvent) -> bool {
    super::file_tree::handle_panel_key(app, key)
}

/// The recorder's single capture point: dispatch first, record after, so replay does
/// not record itself and refused keys are still recorded.
pub(crate) fn handle_editor_key(app: &mut App, key: KeyEvent) -> bool {
    let was_insert = app.editor_state.mode() == EditorMode::Insert;
    let revision_before = was_insert
        .then(|| current_local_editor_revision(app))
        .flatten();
    let viewport_before = current_viewport_line(app);
    let cursor_before = app
        .editor_state
        .session
        .as_ref()
        .map(|session| session.presentation().cursor_byte);
    let view_scroll_before = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.presentation().view_scroll);
    let consumed = dispatch_editor_key(app, key);
    // Scroll changes the semantic-token range; re-arm the same quiet period as edits.
    if viewport_before != current_viewport_line(app) {
        app.editor_state
            .arm_semantic_refresh(std::time::Instant::now() + SEMANTIC_REFRESH_QUIET_PERIOD);
    }
    if let (Some(before), Some(after)) = (revision_before, current_local_editor_revision(app)) {
        if before != after {
            // New edits supersede the prior idle schedule; an out-of-budget cursor is refused.
            app.editor_state.cancel_completion_debounce();
            if app.editor_state.mode() == EditorMode::Insert
                && is_editor_view_active(app)
                && current_completion_scope(app).is_ok()
            {
                app.editor_state.arm_completion_debounce(
                    after,
                    std::time::Instant::now() + EDITOR_COMPLETION_DEBOUNCE,
                );
            }
        }
    }
    capture_recorded_key(app, key);
    let cursor_after = app
        .editor_state
        .session
        .as_ref()
        .map(|session| session.presentation().cursor_byte);
    let view_scroll_after = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.presentation().view_scroll);
    if cursor_before != cursor_after
        || viewport_before != current_viewport_line(app)
        || view_scroll_before != view_scroll_after
    {
        app.schedule_manifest_save();
    }
    consumed
}

/// The top line of the editor viewport, when a document is attached.
fn current_viewport_line(app: &App) -> Option<usize> {
    app.editor_state
        .session
        .as_ref()
        .map(|session| session.presentation().viewport_line)
}

fn dispatch_editor_key(app: &mut App, key: KeyEvent) -> bool {
    if !is_editor_view_active(app) {
        return false;
    }
    // Adopt the active global vim_mode profile on the next key.
    app.editor_state.vim_mode = app.ui_state.vim_mode;
    // Tree pane claims only focused keys it owns; anything else falls through.
    // A count belongs to the buffer, so the tree has no gesture for one to complete.
    if app.ui_state.tree_focused {
        clear_count(&mut app.editor_state);
        // Inline name field owns tree keys: space is text, not the menu toggle.
        if app.file_tree_state.inline_edit.is_some() {
            return handle_file_tree_key(app, key);
        }
        // Files menu submenu keys and leaves run before close/pass-through.
        if app.space_menu_is_open_on(crate::app::state::space_menu::SpaceMenuSource::FilesTree)
            && app.handle_files_space_menu_key(key)
        {
            return true;
        }
        if app.space_menu_is_open_on(crate::app::state::space_menu::SpaceMenuSource::FilesTree) {
            if crate::app::space_menu_dispatch::is_bare_space(key)
                && app.file_tree_state.panel_mode
                    != crate::app::state::file_tree::TreePanelMode::Insert
            {
                app.close_space_menu();
                return true;
            }
            let action = crate::input::handle_key_with_bindings(
                key,
                Some(&app.ui_state.bindings),
                crate::input::InputMode::Normal,
            );
            if !crate::app::space_menu_dispatch::is_panel_navigation_action(action) {
                app.close_space_menu();
            }
        } else if crate::app::space_menu_dispatch::is_bare_space(key)
            && app.file_tree_state.panel_mode != crate::app::state::file_tree::TreePanelMode::Insert
        {
            app.open_space_menu_on(
                crate::app::state::space_menu::SpaceMenuSource::FilesTree,
                crate::editor_keymap::MenuPath::root(),
            );
            return true;
        }
    }
    if app.ui_state.tree_focused && handle_file_tree_key(app, key) {
        return true;
    }
    // Space closes the shared editor menu and disarms the prefix machine.
    if app.space_menu_is_open_on(crate::app::state::space_menu::SpaceMenuSource::Editor)
        && crate::app::space_menu_dispatch::is_bare_space(key)
        && app.ui_state.input_mode == crate::input::InputMode::Normal
    {
        app.close_space_menu();
        return true;
    }
    if app.editor_state.inline_assist.is_field_open() {
        return handle_inline_prompt_key(app, key);
    }
    // Ctrl-T toggles the pane from anywhere in the editor.
    if key.code == KeyCode::Char('t') && key.modifiers == KeyModifiers::CONTROL {
        super::file_tree::toggle_tree(app);
        return true;
    }
    // Esc dismisses the jumplist picker, completion popup, then LSP panel before mode.
    if handle_jumplist_picker_key(app, key) {
        return true;
    }
    if handle_inline_menu_key(app, key) {
        return true;
    }
    if handle_lsp_panel_key(app, key) {
        return true;
    }
    if handle_completion_key(app, key) {
        return true;
    }
    // Esc is a modal mode step, never an exit; close modal inputs/command line first.
    if key.code == KeyCode::Esc {
        // Esc clears a pending count.
        clear_count(&mut app.editor_state);
        if app.editor_state.session.as_ref().is_some_and(|session| {
            let presentation = session.presentation();
            presentation.command_active || presentation.search_active
        }) {
            let search_active = app
                .editor_state
                .session
                .as_ref()
                .is_some_and(|session| session.presentation().search_active);
            if let Some(session) = app.editor_state.session.as_mut() {
                let presentation = session.presentation_mut();
                if search_active {
                    presentation.cancel_search();
                } else {
                    presentation.close_command_line();
                }
            }
            if search_active {
                app.editor_state.cancel_completion_debounce();
            }
            return true;
        }
        // Palette closes before anything else so Esc undoes the most recent thing.
        if app
            .editor_state
            .session
            .as_ref()
            .is_some_and(|session| session.presentation().command_palette.is_some())
        {
            if let Some(session) = app.editor_state.session.as_mut() {
                session.presentation_mut().command_palette = None;
            }
            return true;
        }
        if app.ui_state.input_mode == crate::input::InputMode::Normal
            && app.diff_view_state.editable_split_active(&app.editor_state)
        {
            let return_to_git = app
                .diff_view_state
                .editable
                .as_ref()
                .is_some_and(|split| split.return_to_git);
            app.diff_view_state.close_editable();
            if return_to_git {
                super::diff_viewer::return_to_git_panel(app);
            }
            return true;
        }
        if app.ui_state.input_mode == crate::input::InputMode::Insert {
            enter_editor_normal(app);
            app.editor_state.clear_notice();
            if app.ui_state.vim_mode {
                super::editor_vim::finish_insert(&mut app.editor_state);
            }
        } else if app.ui_state.vim_mode {
            super::editor_vim::escape_normal(&mut app.editor_state);
        } else if app.editor_state.mode() == EditorMode::Select {
            // Esc leaves select mode but keeps the held highlight.
            leave_editor_select(app);
        }
        return true;
    }
    // No document: let keys fall through to the composer.
    if !app.editor_state.is_open() {
        return false;
    }
    // Directional pane gestures stay available before the buffer keymap in Normal non-vim.
    if app.ui_state.input_mode == crate::input::InputMode::Normal && !app.ui_state.vim_mode {
        if let Some(action) = app.editor_state.keymap.global_action_for(key) {
            if app.run_keymap_global_action(action) {
                return true;
            }
        }
        if let Some(action) = crate::input::handle_key_with_bindings(
            key,
            Some(&app.ui_state.bindings),
            crate::input::InputMode::Normal,
        ) {
            if super::panels::is_normal_only(&action)
                && super::panels::handle_normal_only_action(app, action)
            {
                return true;
            }
        }
    }
    match key.code {
        KeyCode::F(2) => {
            refresh_editor_diagnostics(app);
            app.editor_state.lsp.open_diagnostics_panel();
            return true;
        }
        KeyCode::F(3) => {
            start_editor_lsp_read(app, LspReadOperation::Hover, EditorLspReadArgument::None);
            return true;
        }
        KeyCode::F(4) => {
            start_editor_lsp_read(
                app,
                LspReadOperation::Definition,
                EditorLspReadArgument::None,
            );
            return true;
        }
        KeyCode::F(5) => {
            start_editor_lsp_read(
                app,
                LspReadOperation::References,
                EditorLspReadArgument::None,
            );
            return true;
        }
        KeyCode::F(6) => {
            start_editor_lsp_read(
                app,
                LspReadOperation::DocumentSymbols,
                EditorLspReadArgument::None,
            );
            return true;
        }
        KeyCode::F(7) => {
            let Some(query) = editor_word_at_cursor(&app.editor_state) else {
                app.editor_state.notice =
                    Some(EditorNotice::Note("No symbol at the cursor".to_string()));
                return true;
            };
            start_editor_lsp_read(
                app,
                LspReadOperation::WorkspaceSymbols,
                EditorLspReadArgument::Query(query),
            );
            return true;
        }
        // F9 toggles breakpoints in Normal; Insert keeps F9 as highlight refresh.
        KeyCode::F(9) => {
            if app.ui_state.input_mode == crate::input::InputMode::Normal {
                app.editor_state.pending_effect = Some(EditorPendingEffect::ToggleBreakpoint);
                if let Some(effect) = app.editor_state.pending_effect.take() {
                    run_editor_pending_effect(app, effect);
                }
            } else {
                request_editor_semantic_tokens(app);
            }
            return true;
        }
        _ => {}
    }
    // Drain the buffer's reported effect immediately so no LSP request stays parked.
    let consumed = match editor_buffer_key(&mut app.editor_state, app.ui_state.input_mode, key) {
        BufferKey::Consumed => true,
        // Normal mode returns Unhandled for keys it does not own, handing typing to the composer.
        BufferKey::Unhandled => false,
        BufferKey::RequestSave => {
            save_editor(app);
            true
        }
        BufferKey::RequestResync => {
            resync_editor(app);
            true
        }
        BufferKey::GlobalAction(action) => {
            app.run_keymap_global_action(action);
            true
        }
        BufferKey::RequestInlineApprove => {
            approve_inline_region(app);
            true
        }
        BufferKey::RequestInlineDiscard => {
            discard_inline_region(app);
            true
        }
        BufferKey::DeleteRanges { ranges, yank } => {
            // App layer submits ranges; refusal is already reported by the funnel.
            submit_range_delete(&mut app.editor_state, ranges, false, yank);
            true
        }
        // Delete first; move to Insert only when `submit_edit` accepted the transaction.
        BufferKey::ChangeRanges { ranges, yank } => {
            if submit_range_delete(&mut app.editor_state, ranges, true, yank) {
                app.ui_state.input_mode = crate::input::InputMode::Insert;
            }
            true
        }
        BufferKey::YankRanges { ranges, target } => {
            yank_editor_ranges(app, ranges, target);
            true
        }
        // Read register bytes at the App layer for bare paste verbs.
        BufferKey::Paste { verb, register } => {
            apply_register_text(app, verb, register);
            true
        }
        // Document took keyboard: adopt Insert mode across badge, cursor, and routing.
        BufferKey::EnterInsert => {
            app.ui_state.input_mode = crate::input::InputMode::Insert;
            true
        }
        BufferKey::RepeatInsert => {
            repeat_last_insert(app);
            true
        }
        BufferKey::RunCommand(command, argument) => {
            run_editor_command(app, command, argument);
            true
        }
        // App layer issues the LSP read named by the buffer.
        BufferKey::LspRead(operation) => {
            start_editor_lsp_read(app, operation, EditorLspReadArgument::None);
            true
        }
        BufferKey::ExpandSyntaxSelection => {
            structural_selection_step(app, true);
            true
        }
        BufferKey::ShrinkSyntaxSelection => {
            structural_selection_step(app, false);
            true
        }
    };
    if let Some(effect) = app.editor_state.pending_effect.take() {
        run_editor_pending_effect(app, effect);
    }
    consumed
}

/// Record one dispatched key if it belongs to an insert gesture; Esc ends without recording.
fn capture_recorded_key(app: &mut App, key: KeyEvent) {
    if !is_editor_view_active(app) {
        return;
    }
    let insert_now = app.ui_state.input_mode == crate::input::InputMode::Insert;
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    let recorder = &mut session.presentation_mut().recorder;
    if recorder.is_replaying() {
        return;
    }
    if recorder.is_recording() && !insert_now {
        // Esc ends the gesture; losing the keyboard abandons it.
        if key.code == KeyCode::Esc {
            recorder.finish();
        } else {
            recorder.discard();
        }
        return;
    }
    if !insert_now {
        return;
    }
    if !recorder.is_recording() {
        recorder.begin();
    }
    if recorder.record(RecordedKey::of(key)) == RecorderBound::ReachedCap {
        app.editor_state
            .set_notice(EditorNotice::Note(editor::recording_capped_notice()));
    }
}

/// Repeat the last insert gesture; with nothing recorded it is a silent no-op.
fn repeat_last_insert(app: &mut App) {
    let Some(keys) = app
        .editor_state
        .session
        .as_ref()
        .and_then(|session| session.presentation().recorder.last_insert())
        .map(<[RecordedKey]>::to_vec)
    else {
        return;
    };
    replay_recorded_keys(app, &keys);
}

/// Replay recorded keys through `handle_editor_key`; cannot record, cannot nest, and
/// stops at an Esc before dispatching it.
fn replay_recorded_keys(app: &mut App, keys: &[RecordedKey]) {
    if !begin_replay(app) {
        app.editor_state
            .set_notice(EditorNotice::Note(editor::REPLAY_IN_PROGRESS.to_string()));
        return;
    }
    // Refuse the whole repeat when the document cannot accept edits.
    if !editable(&app.editor_state) {
        let notice = if app.editor_state.is_writer() {
            EditorNotice::Note(editor::REPLAY_REFUSED.to_string())
        } else {
            EditorNotice::ReadOnly
        };
        app.editor_state.set_notice(notice);
        end_replay(app);
        return;
    }
    for recorded in keys {
        if replay_interrupted(app) {
            break;
        }
        if recorded.is_escape() {
            // Insert gestures never record their trailing Esc, so this is a replay interrupt.
            interrupt_replay(app);
            break;
        }
        handle_editor_key(app, recorded.event());
    }
    // Insert-mode replay ends in Normal with the burst committed as one undo step.
    if app.ui_state.input_mode == crate::input::InputMode::Insert {
        enter_editor_normal(app);
    }
    if app.ui_state.vim_mode {
        super::editor_vim::finish_insert(&mut app.editor_state);
    }
    end_replay(app);
}

fn begin_replay(app: &mut App) -> bool {
    app.editor_state
        .session
        .as_mut()
        .is_some_and(|session| session.presentation_mut().recorder.begin_replay())
}

fn end_replay(app: &mut App) {
    if let Some(session) = app.editor_state.session.as_mut() {
        session.presentation_mut().recorder.end_replay();
    }
}

fn interrupt_replay(app: &mut App) {
    if let Some(session) = app.editor_state.session.as_mut() {
        session.presentation_mut().recorder.interrupt_replay();
    }
}

fn replay_interrupted(app: &App) -> bool {
    app.editor_state
        .session
        .as_ref()
        .is_some_and(|session| session.presentation().recorder.replay_interrupted())
}

/// Step the cursor one diagnostic, wrapping; reports when none are loaded.
fn step_editor_diagnostic(app: &mut App, direction: EditorDiagnosticStep) {
    let count = app.editor_state.lsp.diagnostics.len();
    if count == 0 {
        app.editor_state.set_notice(EditorNotice::Note(
            "No diagnostics yet — run the diagnostics check first".to_string(),
        ));
        return;
    }
    let next = match direction {
        EditorDiagnosticStep::Forward => (app.editor_state.lsp.selected_index + 1) % count,
        // Use wrapping arithmetic; `selected_index` is usize, so `0 - 1` would underflow.
        EditorDiagnosticStep::Backward => (app.editor_state.lsp.selected_index + count - 1) % count,
    };
    app.editor_state.lsp.selected_index = next;
    jump_to_selected_diagnostic(&mut app.editor_state);
}

/// Run the editor effect one Helix leaf named; every arm reports something.
fn run_editor_pending_effect(app: &mut App, effect: EditorPendingEffect) {
    match effect {
        EditorPendingEffect::Read(LspReadOperation::WorkspaceSymbols) => {
            // No picker for workspace symbols: use the word under the cursor.
            let Some(query) = editor_word_at_cursor(&app.editor_state) else {
                app.editor_state.notice =
                    Some(EditorNotice::Note("No symbol at the cursor".to_string()));
                return;
            };
            start_editor_lsp_read(
                app,
                LspReadOperation::WorkspaceSymbols,
                EditorLspReadArgument::Query(query),
            );
        }
        EditorPendingEffect::Read(operation) => {
            start_editor_lsp_read(app, operation, EditorLspReadArgument::None)
        }
        EditorPendingEffect::OpenDiagnostics => {
            refresh_editor_diagnostics(app);
            app.editor_state.lsp.open_diagnostics_panel();
        }
        EditorPendingEffect::OpenWorkspaceDiagnostics => {
            refresh_editor_diagnostics(app);
            app.editor_state.lsp.panel =
                Some(crate::editor_lsp::EditorLspPanel::WorkspaceDiagnostics);
            app.editor_state.lsp.selected_index = 0;
        }
        EditorPendingEffect::DiagnosticStep(direction) => {
            step_editor_diagnostic(app, direction);
        }
        EditorPendingEffect::Unavailable(reason) => {
            app.editor_state
                .set_notice(EditorNotice::Note(reason.to_string()));
        }
        EditorPendingEffect::Clipboard(verb) => run_clipboard_verb(app, verb),
        EditorPendingEffect::YankPrimary => yank_primary_selection(app),
        EditorPendingEffect::OpenFilePicker => open_editor_file_picker(app),
        EditorPendingEffect::OpenCommandPalette => open_editor_command_palette(app),
        EditorPendingEffect::OpenJumplist => open_editor_jumplist_picker(app),
        EditorPendingEffect::RenamePrompt => open_editor_rename_prompt(app),
        EditorPendingEffect::RunCommand(command) => run_editor_command(app, command, None),
        EditorPendingEffect::ToggleBreakpoint => {
            crate::commands::debug_panel::toggle_editor_breakpoint(app);
        }
    }
}

/// Primary member's range for `space Y`, or `None` when nothing to yank.
fn primary_yank_range(session: &TuiDocumentSession) -> Option<std::ops::Range<usize>> {
    let snapshot = session.try_snapshot()?;
    editor::selection_range(session.presentation(), &snapshot)
}

/// Yank only the primary selection member to the clipboard; selection clears only on copy.
fn yank_primary_selection(app: &mut App) {
    let range = {
        let Some(session) = app.editor_state.session.as_ref() else {
            return;
        };
        primary_yank_range(session)
    };
    let mut ranges = Vec::new();
    if let Some(range) = range {
        if let Some(session) = app.editor_state.session.as_mut() {
            session.presentation_mut().clear_selections();
        }
        ranges.push(range);
    }
    // Empty range list reports "Nothing to yank" through the shared path.
    yank_editor_ranges(app, ranges, YankTarget::Clipboard);
}

/// Open the daemon-owned workspace file browser from the editor.
fn open_editor_file_picker(app: &mut App) {
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.editor_state.set_notice(EditorNotice::Note(format!(
                "file picker: no usable project root ({error})"
            )));
            return;
        }
    };
    if context.project_id.is_none() || context.workspace_id.is_none() {
        app.editor_state.set_notice(EditorNotice::Note(
            "file picker: the selected project has no canonical checkout binding".to_string(),
        ));
        return;
    }
    app.open_file_picker();
}

/// Open the editor command palette (distinct from the global `?` help).
fn open_editor_command_palette(app: &mut App) {
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    session.presentation_mut().command_palette = Some(EditorCommandPalette::default());
}

/// Cursor offset read before a jump moves it.
fn jump_start(state: &EditorState) -> Option<usize> {
    state
        .session
        .as_ref()
        .map(|session| session.presentation().cursor_byte)
}

/// Record a named jump start and disclose a prune.
fn note_jumplist_jump(state: &mut EditorState, before: Option<usize>) {
    let Some(before) = before else {
        return;
    };
    let outcome = {
        let Some(session) = state.session.as_mut() else {
            return;
        };
        let Some(identity) = session.jumplist_identity() else {
            return;
        };
        let presentation = session.presentation_mut();
        editor::record_jumplist_jump(presentation, &identity, before)
    };
    if let Some(JumplistPush::DroppedOldest) = outcome {
        state.set_notice(EditorNotice::Note(format!(
            "jumplist keeps {MAX_JUMPLIST_ENTRIES} positions: the oldest one was dropped"
        )));
    }
}

/// Open the jumplist picker; refuses with the filling gestures when empty.
fn open_editor_jumplist_picker(app: &mut App) {
    let empty = {
        let Some(session) = app.editor_state.session.as_mut() else {
            return;
        };
        let presentation = session.presentation_mut();
        // Opening the picker closes the palette so modal boxes do not stack.
        presentation.command_palette = None;
        if presentation.jumplist.is_empty() {
            true
        } else {
            presentation.jumplist.open_picker();
            false
        }
    };
    if empty {
        app.editor_state.set_notice(EditorNotice::Note(
            "jumplist: nothing recorded yet — jump with `gg`, `G`, `:goto`, a diagnostic, or a search"
                .to_string(),
        ));
    }
}

/// Picker keys while open: j/k walk, Enter jumps, Esc closes; modal over the buffer.
fn handle_jumplist_picker_key(app: &mut App, key: KeyEvent) -> bool {
    let normal_mode = app.editor_state.mode() == EditorMode::Normal;
    let mut select = false;
    {
        let Some(session) = app.editor_state.session.as_mut() else {
            return false;
        };
        let presentation = session.presentation_mut();
        if !presentation.jumplist.picker_open() {
            return false;
        }
        match key.code {
            KeyCode::Esc => presentation.jumplist.close_picker(),
            KeyCode::Char('j') | KeyCode::Down if normal_mode => {
                presentation.jumplist.move_cursor(1);
            }
            KeyCode::Char('k') | KeyCode::Up if normal_mode => {
                presentation.jumplist.move_cursor(-1);
            }
            KeyCode::Enter if normal_mode => select = true,
            _ => return false,
        }
    }
    if select {
        select_jumplist_entry(app);
    }
    true
}

/// Jump to the highlighted entry or report why it cannot be honoured; keeps the picker open on refusal.
fn select_jumplist_entry(app: &mut App) {
    let target = {
        let Some(session) = app.editor_state.session.as_mut() else {
            return;
        };
        let Some(identity) = session.jumplist_identity() else {
            return;
        };
        let Some(entry) = session.presentation().jumplist.selected().cloned() else {
            return;
        };
        let Some(snapshot) = session.try_snapshot() else {
            return;
        };
        let target = editor::jumplist_target(&identity, &entry, &snapshot);
        if let editor::JumplistTarget::Honour(byte) = target {
            let presentation = session.presentation_mut();
            editor::move_cursor_to(presentation, &snapshot, byte, visible_line_estimate());
            presentation.jumplist.close_picker();
        }
        target
    };
    match target {
        editor::JumplistTarget::Honour(_) => {}
        editor::JumplistTarget::OtherDocument => {
            app.editor_state.set_notice(EditorNotice::Note(
                "jumplist: that entry was recorded against a different document, so it is refused"
                    .to_string(),
            ));
        }
        editor::JumplistTarget::Stale => {
            app.editor_state.set_notice(EditorNotice::Note(
                "jumplist: that position is gone — the document is shorter than it was, so the entry is stale"
                    .to_string(),
            ));
        }
    }
}

/// Open the rename prompt prefilled on the `:` line; preview request issues on submit.
fn open_editor_rename_prompt(app: &mut App) {
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    session.presentation_mut().open_command_line(&format!(
        "{} ",
        editor::EditorCommandName::RenamePreview.spec()
    ));
}

/// Move the cursor to 1-based `line`, clearing any held selection.
fn goto_editor_line(app: &mut App, line: usize) {
    if line == 0 {
        app.editor_state.notice = Some(EditorNotice::Note(
            "`:0` is not a line — the first line is `:1`".to_string(),
        ));
        return;
    }
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let last_line = snapshot.len_lines().saturating_sub(1);
    // One-based in, zero-based in the document.
    let target = line.saturating_sub(1).min(last_line);
    let Some(offset) = editor::line_start(&snapshot, target) else {
        return;
    };
    let before = Some(session.presentation().cursor_byte);
    let presentation = session.presentation_mut();
    editor::move_cursor_to(presentation, &snapshot, offset, visible_line_estimate());
    note_jumplist_jump(&mut app.editor_state, before);
}

/// Execute one parsed `:` command; the single place a command becomes an App effect.
fn run_editor_command(app: &mut App, command: EditorCommandName, argument: Option<String>) {
    match command {
        EditorCommandName::Write | EditorCommandName::WriteAll => {
            if app.editor_state.scope == DocumentScope::CommitMessage {
                app.editor_state.notice = Some(EditorNotice::Note(
                    "Commit message is not saved to disk; it stays with this tab".to_string(),
                ));
                return;
            }
            save_editor(app)
        }
        EditorCommandName::Quit => {
            if app.editor_state.scope == DocumentScope::CommitMessage {
                close_editor(app);
                return;
            }
            // A refusal must prevent the close, not warn and close anyway.
            if !refuse_quit_with_unsaved_draft(app) {
                close_editor(app);
            }
        }
        EditorCommandName::WriteQuit => {
            if app.editor_state.scope == DocumentScope::CommitMessage {
                // The commit message is never written to disk; closing keeps the buffer with the panel.
                close_editor(app);
                return;
            }
            // Defer close to save completion so the draft is not discarded.
            app.editor_state.close_after_save = true;
            save_editor(app);
        }
        EditorCommandName::ForceQuit => close_editor(app),
        EditorCommandName::Reload => reload_editor(app),
        EditorCommandName::New => {
            // `:new` creates an agent config draft.
            crate::commands::agent_editor::create_agent_draft(
                app,
                argument.unwrap_or_default().as_str(),
                DocumentScope::Workspace,
            );
        }
        EditorCommandName::Open => {
            let Some(path) = argument else {
                app.editor_state.notice = Some(EditorNotice::Note(
                    "`:open` needs a project-relative path".to_string(),
                ));
                return;
            };
            open_editor(app, &path);
        }
        // `:goto <n>` is 1-based; `:0` is refused rather than clamped.
        EditorCommandName::GotoLine => {
            let Some(argument) = argument else {
                app.editor_state.notice = Some(EditorNotice::Note(
                    "`:goto` needs a line number".to_string(),
                ));
                return;
            };
            let trimmed = argument.trim();
            let Ok(line) = trimmed.parse::<usize>() else {
                app.editor_state.notice = Some(EditorNotice::Note(format!(
                    "`:{trimmed}` is not a line number"
                )));
                return;
            };
            goto_editor_line(app, line);
        }
        EditorCommandName::Complete => start_editor_completion(app),
        EditorCommandName::LlmInsert => open_inline_prompt(app),
        EditorCommandName::VimMode => super::editor_vim::switch_vim_profile(app, true),
        EditorCommandName::HelixMode => super::editor_vim::switch_vim_profile(app, false),
        // Regex verbs open the `:` line; `S`, `K`, and `Alt-K` prefill it.
        EditorCommandName::SplitRegex
        | EditorCommandName::KeepRegex
        | EditorCommandName::RemoveRegex
        | EditorCommandName::SelectRegex => {
            let Some(pattern) = argument.filter(|value| !value.trim().is_empty()) else {
                let message = format!("`:{}` needs a regex pattern", command.spec());
                app.editor_state.notice = Some(EditorNotice::Note(message));
                return;
            };
            run_selection_regex(&mut app.editor_state, command, pattern);
        }
        // `:rename-preview <name>` validates the name and issues a preview read; nothing is written.
        EditorCommandName::RenamePreview => {
            let name = match checked_new_name(argument.as_deref()) {
                Ok(name) => name,
                Err(reason) => {
                    app.editor_state.notice = Some(EditorNotice::Note(reason));
                    return;
                }
            };
            start_editor_lsp_read(
                app,
                LspReadOperation::RenamePreview,
                EditorLspReadArgument::NewName(name),
            );
        }
    }
}

/// Check a trimmed new name for emptiness/length before spending a request.
fn checked_new_name(name: Option<&str>) -> Result<String, String> {
    let Some(name) = name.map(str::trim).filter(|value| !value.is_empty()) else {
        return Err("`:rename-preview` needs a new name".to_string());
    };
    if name.len() > codegg_protocol::lsp::MAX_LSP_NEW_NAME_BYTES {
        return Err(format!(
            "`:rename-preview` name is longer than the {}-byte limit",
            codegg_protocol::lsp::MAX_LSP_NEW_NAME_BYTES
        ));
    }
    Ok(name.to_string())
}

/// Run one regex selection command against the open document.
fn run_selection_regex(state: &mut EditorState, command: EditorCommandName, pattern: String) {
    let verb = match command {
        EditorCommandName::KeepRegex => editor::HelixVerb::KeepSelections { pattern },
        EditorCommandName::RemoveRegex => editor::HelixVerb::RemoveSelections { pattern },
        EditorCommandName::SelectRegex => editor::HelixVerb::SelectSelectionMatches { pattern },
        _ => editor::HelixVerb::SplitSelection { pattern },
    };
    apply_helix_edit(state, verb);
}

/// Warn before plain `:q` discards an unflushed local draft; returns true when refused.
fn refuse_quit_with_unsaved_draft(app: &mut App) -> bool {
    if app.editor_state.status.blocks_edits() {
        return false;
    }
    if matches!(
        app.editor_state.status,
        crate::app::state::editor::EditorStatus::DirtyLocal
            | crate::app::state::editor::EditorStatus::Flushing
    ) {
        app.editor_state.notice = Some(EditorNotice::Note(
            "Unsaved changes — use `:w` to write first, or `:q!` to discard them".to_string(),
        ));
        return true;
    }
    false
}

fn handle_lsp_panel_key(app: &mut App, key: KeyEvent) -> bool {
    use crate::editor_lsp::EditorLspPanel;
    let Some(panel) = app.editor_state.lsp.panel else {
        return false;
    };
    // Panel verbs are Normal-mode actions; Insert must keep characters and Enter as text.
    let normal_mode = app.editor_state.mode() == EditorMode::Normal;
    match key.code {
        KeyCode::Esc => app.editor_state.lsp.close_panel(),
        KeyCode::Char('j') | KeyCode::Down if normal_mode => {
            let count = match panel {
                EditorLspPanel::Diagnostics => app.editor_state.lsp.diagnostics.len(),
                EditorLspPanel::WorkspaceDiagnostics => {
                    app.editor_state.lsp.workspace_diagnostics.len()
                }
                EditorLspPanel::ReadResult => lsp_result_count(&app.editor_state.lsp),
            };
            app.editor_state.lsp.selected_index = app
                .editor_state
                .lsp
                .selected_index
                .saturating_add(1)
                .min(count.saturating_sub(1));
        }
        KeyCode::Char('k') | KeyCode::Up if normal_mode => {
            app.editor_state.lsp.selected_index =
                app.editor_state.lsp.selected_index.saturating_sub(1)
        }
        KeyCode::Char('r')
            if normal_mode
                && matches!(
                    panel,
                    EditorLspPanel::Diagnostics | EditorLspPanel::WorkspaceDiagnostics
                ) =>
        {
            refresh_editor_diagnostics(app)
        }
        KeyCode::Enter if normal_mode && panel == EditorLspPanel::Diagnostics => {
            jump_to_selected_diagnostic(&mut app.editor_state)
        }
        KeyCode::Enter if normal_mode && panel == EditorLspPanel::WorkspaceDiagnostics => {
            let selected = app
                .editor_state
                .lsp
                .workspace_diagnostics
                .get(app.editor_state.lsp.selected_index)
                .cloned();
            let active_path = current_lsp_scope(&app).map(|scope| scope.path);
            if let Some(selected) = selected {
                if active_path.as_deref() == Some(selected.path.as_str()) {
                    if let Some(active_index) = app
                        .editor_state
                        .lsp
                        .diagnostics
                        .iter()
                        .position(|diagnostic| diagnostic == &selected.diagnostic)
                    {
                        app.editor_state.lsp.selected_index = active_index;
                        jump_to_selected_diagnostic(&mut app.editor_state);
                    }
                } else {
                    app.editor_state.set_notice(EditorNotice::Note(
                        "Workspace diagnostics are read-only; open the listed file to jump to it"
                            .to_string(),
                    ));
                }
            }
        }
        KeyCode::Enter if normal_mode && panel == EditorLspPanel::ReadResult => {
            open_selected_lsp_target(app)
        }
        _ => return false,
    }
    true
}

fn lsp_result_count(state: &crate::editor_lsp::EditorLspState) -> usize {
    use codegg::protocol::lsp::LspReadPayloadDto;
    match state
        .read_result
        .as_ref()
        .and_then(|result| result.payload.as_ref())
    {
        Some(LspReadPayloadDto::Locations { locations, .. }) => locations.len(),
        Some(LspReadPayloadDto::Symbols { symbols, .. }) => symbols.len(),
        Some(LspReadPayloadDto::Highlights { highlights, .. }) => highlights.len(),
        Some(LspReadPayloadDto::FormatPreview(preview)) => usize::from(!preview.diff.is_empty()),
        Some(LspReadPayloadDto::RenamePreview(preview)) => preview.files.len(),
        // Every code action is a row, including unapplicable ones.
        Some(LspReadPayloadDto::CodeActions { actions, .. }) => actions.len(),
        _ => 0,
    }
}

fn jump_to_selected_diagnostic(state: &mut EditorState) {
    let Some(diagnostic) = state.lsp.diagnostics.get(state.lsp.selected_index) else {
        return;
    };
    let Some(session) = state.session.as_ref() else {
        return;
    };
    let before = Some(session.presentation().cursor_byte);
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let Some(start) = editor::line_start(&snapshot, diagnostic.range.start_line as usize) else {
        return;
    };
    let Some(end) = editor::line_content_end(&snapshot, diagnostic.range.start_line as usize)
    else {
        return;
    };
    let Ok(line) = snapshot.read_bytes(start, end) else {
        return;
    };
    let Some(column) =
        crate::editor_lsp::utf16_column_to_byte(&line, diagnostic.range.start_column)
    else {
        return;
    };
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.cursor_byte = start + column;
        presentation.viewport_line = diagnostic.range.start_line as usize;
        presentation.desired_column = None;
    }
    note_jumplist_jump(state, before);
    state.lsp.close_panel();
}

fn open_selected_lsp_target(app: &mut App) {
    use codegg::protocol::lsp::LspReadPayloadDto;
    // Code actions open a change review; everything below opens a workspace-relative path.
    if matches!(
        app.editor_state
            .lsp
            .read_result
            .as_ref()
            .and_then(|result| result.payload.as_ref()),
        Some(LspReadPayloadDto::CodeActions { .. })
    ) {
        open_selected_code_action(app);
        return;
    }
    let target = app
        .editor_state
        .lsp
        .read_result
        .as_ref()
        .and_then(|result| match result.payload.as_ref()? {
            LspReadPayloadDto::Locations { locations, .. } => locations
                .get(app.editor_state.lsp.selected_index)?
                .workspace_relative_path
                .clone(),
            LspReadPayloadDto::Symbols { symbols, .. } => symbols
                .get(app.editor_state.lsp.selected_index)?
                .range
                .workspace_relative_path
                .clone(),
            // Highlights live in the current document; jump within it.
            LspReadPayloadDto::Highlights { highlights, .. } => highlights
                .get(app.editor_state.lsp.selected_index)?
                .range
                .workspace_relative_path
                .clone(),
            LspReadPayloadDto::RenamePreview(preview) => Some(
                preview
                    .files
                    .get(app.editor_state.lsp.selected_index)?
                    .path
                    .clone(),
            ),
            _ => None,
        });
    let Some(target) = target else {
        app.editor_state.notice = Some(EditorNotice::Note(
            "This result has no validated project-relative target".to_string(),
        ));
        return;
    };
    match normalize_relative_path(&target) {
        Ok(path) => open_editor(app, &path),
        Err(_) => app
            .messages_state
            .toasts
            .warning("LSP target path is invalid; result remains display-only"),
    }
}

/// Open the change review on the selected code action; unavailable actions stay in the panel.
fn open_selected_code_action(app: &mut App) {
    use codegg::protocol::lsp::LspReadPayloadDto;
    let Some(actions) = app
        .editor_state
        .lsp
        .read_result
        .as_ref()
        .and_then(|result| match result.payload.as_ref() {
            Some(LspReadPayloadDto::CodeActions { actions, .. }) => Some(actions),
            _ => None,
        })
    else {
        return;
    };
    let Some(action) = actions.get(app.editor_state.lsp.selected_index) else {
        app.editor_state.notice =
            Some(EditorNotice::Note("No code action is selected".to_string()));
        return;
    };
    if crate::editor_lsp::code_action_unavailable_reason(action).is_some() {
        return;
    }
    let Some(candidate) = action.candidate.clone() else {
        // Refuse rather than open a review of nothing.
        app.editor_state.notice = Some(EditorNotice::Note(
            "This code action carries no preview".to_string(),
        ));
        return;
    };
    crate::commands::change_review::open_carried(app, candidate);
}

fn editor_word_at_cursor(state: &EditorState) -> Option<String> {
    let session = state.session.as_ref()?;
    let snapshot = session.try_snapshot()?;
    let line_index = editor::cursor_line(&snapshot, session.presentation().cursor_byte);
    let start = editor::line_start(&snapshot, line_index)?;
    let end = editor::line_content_end(&snapshot, line_index)?;
    if end.saturating_sub(start) > 16 * 1024 {
        return None;
    }
    let line = snapshot.read_bytes(start, end).ok()?;
    let cursor = session
        .presentation()
        .cursor_byte
        .saturating_sub(start)
        .min(line.len());
    let begin = line[..cursor]
        .char_indices()
        .rev()
        .find(|(_, ch)| !ch.is_alphanumeric() && *ch != '_')
        .map_or(0, |(idx, ch)| idx + ch.len_utf8());
    let finish = line[cursor..]
        .char_indices()
        .find(|(_, ch)| !ch.is_alphanumeric() && *ch != '_')
        .map_or(line.len(), |(idx, _)| cursor + idx);
    let word = line.get(begin..finish)?.trim();
    (!word.is_empty()).then(|| word.chars().take(200).collect())
}

/// Where a yank's bytes go; shared by the yank chord and delete family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum YankTarget {
    /// `y` — selected register, unnamed register, and system clipboard.
    Selected(RegisterName),
    /// `d`/`c` — unnamed register only; system clipboard is never touched.
    Unnamed,
    /// `space y`/`Y` — system clipboard only.
    Clipboard,
    /// `Alt-d`/`Alt-c` — write nothing.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BufferKey {
    Consumed,
    /// The editor does not claim the key, so the composer may.
    Unhandled,
    RequestSave,
    RequestResync,
    GlobalAction(crate::input::ActionKey),
    /// `d` asked to delete ranges and yank their bytes to `yank`.
    DeleteRanges {
        ranges: Vec<std::ops::Range<usize>>,
        yank: YankTarget,
    },
    /// `c` asked to delete ranges and enter Insert only if the delete succeeds.
    ChangeRanges {
        ranges: Vec<std::ops::Range<usize>>,
        yank: YankTarget,
    },
    /// `y`/`space y` asked to yank ranges; the App layer owns the bytes.
    YankRanges {
        ranges: Vec<std::ops::Range<usize>>,
        target: YankTarget,
    },
    /// `p`/`P`/`R` insert from `register`; `space p` uses the clipboard effect.
    Paste {
        verb: ClipboardVerb,
        register: RegisterName,
    },
    /// An insertion entry took the keyboard; the App layer adopts Insert mode.
    EnterInsert,
    /// `.` asked to replay the last insert gesture.
    RepeatInsert,
    /// A `:` command was parsed; the App layer owns the round trip.
    RunCommand(EditorCommandName, Option<String>),
    /// An LSP read the App layer must issue (e.g. format preview).
    LspRead(LspReadOperation),
    ExpandSyntaxSelection,
    ShrinkSyntaxSelection,
    RequestInlineApprove,
    RequestInlineDiscard,
}

/// Handle one key while the command palette is open — modal, like the `:` line.
fn handle_palette_key(state: &mut EditorState, key: KeyEvent) -> BufferKey {
    match key.code {
        KeyCode::Esc => {
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().command_palette = None;
            }
            BufferKey::Consumed
        }
        KeyCode::Enter => {
            let selected = state
                .session
                .as_ref()
                .and_then(|session| session.presentation().command_palette.as_ref())
                .and_then(|palette| palette.selected_row());
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().command_palette = None;
            }
            match selected {
                Some(PaletteRow::Command(command)) if command.takes_argument() => {
                    if let Some(session) = state.session.as_mut() {
                        session
                            .presentation_mut()
                            .open_command_line(&format!("{} ", command.spec()));
                    }
                    BufferKey::Consumed
                }
                Some(PaletteRow::Command(command)) => BufferKey::RunCommand(command, None),
                Some(PaletteRow::Key { keys, .. }) => {
                    state.set_notice(EditorNotice::Rejected(format!(
                        "`{keys}` is a key, not a command — press it directly"
                    )));
                    BufferKey::Consumed
                }
                None => BufferKey::Consumed,
            }
        }
        KeyCode::Backspace => {
            if let Some(session) = state.session.as_mut() {
                if let Some(palette) = session.presentation_mut().command_palette.as_mut() {
                    palette.pop();
                }
            }
            BufferKey::Consumed
        }
        KeyCode::Down | KeyCode::Tab => {
            if let Some(session) = state.session.as_mut() {
                if let Some(palette) = session.presentation_mut().command_palette.as_mut() {
                    palette.move_selection(1);
                }
            }
            BufferKey::Consumed
        }
        KeyCode::Up | KeyCode::BackTab => {
            if let Some(session) = state.session.as_mut() {
                if let Some(palette) = session.presentation_mut().command_palette.as_mut() {
                    palette.move_selection(-1);
                }
            }
            BufferKey::Consumed
        }
        KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
            if let Some(session) = state.session.as_mut() {
                if let Some(palette) = session.presentation_mut().command_palette.as_mut() {
                    palette.push(ch);
                }
            }
            BufferKey::Consumed
        }
        _ => BufferKey::Consumed,
    }
}

/// Handle one key while the `:` line is open; modal and owns every key.
fn handle_command_line_key(state: &mut EditorState, key: KeyEvent) -> BufferKey {
    match key.code {
        KeyCode::Esc => {
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().close_command_line();
            }
            BufferKey::Consumed
        }
        KeyCode::Enter => {
            let Some(session) = state.session.as_mut() else {
                return BufferKey::Consumed;
            };
            let line = session.presentation().command_line.clone();
            // Close first so a command opening another document does not inherit the line.
            session.presentation_mut().close_command_line();
            match editor::parse_editor_command(&line) {
                Some((command, argument)) => BufferKey::RunCommand(command, argument),
                None => {
                    state.set_notice(EditorNotice::Rejected(format!(
                        "unknown command `:{}` — try :w, :q, or :wq",
                        line.trim()
                    )));
                    BufferKey::Consumed
                }
            }
        }
        KeyCode::Backspace => {
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().pop_command_char();
            }
            BufferKey::Consumed
        }
        KeyCode::Down | KeyCode::Tab => {
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().move_command_selection(1);
            }
            BufferKey::Consumed
        }
        KeyCode::Up | KeyCode::BackTab => {
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().move_command_selection(-1);
            }
            BufferKey::Consumed
        }
        KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().push_command_char(ch);
            }
            BufferKey::Consumed
        }
        _ => BufferKey::Consumed,
    }
}

/// Handle one key while the `/` search line is open; modal and searches as you type.
fn handle_search_line_key(
    state: &mut EditorState,
    key: KeyEvent,
    visible_lines: usize,
) -> BufferKey {
    match key.code {
        KeyCode::Esc => {
            state.cancel_completion_debounce();
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().cancel_search();
            }
            BufferKey::Consumed
        }
        KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => {
            state.cancel_completion_debounce();
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().cancel_search();
            }
            BufferKey::Consumed
        }
        KeyCode::Enter => {
            let flush = state.completion_debounce_is_armed();
            state.cancel_completion_debounce();
            let empty = state
                .session
                .as_ref()
                .is_none_or(|session| session.presentation().search_line.is_empty());
            if empty {
                if let Some(session) = state.session.as_mut() {
                    session.presentation_mut().cancel_search();
                }
            } else {
                if flush {
                    run_editor_search(state, visible_lines);
                }
                if let Some(session) = state.session.as_mut() {
                    session.presentation_mut().close_search_line();
                }
            }
            BufferKey::Consumed
        }
        KeyCode::Backspace => {
            let changed = if let Some(session) = state.session.as_mut() {
                let presentation = session.presentation_mut();
                let before = presentation.search_line.len();
                presentation.pop_search_char();
                presentation.search_line.len() != before
            } else {
                false
            };
            if changed {
                schedule_editor_search(state, Instant::now());
            }
            BufferKey::Consumed
        }
        KeyCode::Char(ch)
            if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT =>
        {
            let changed = state
                .session
                .as_mut()
                .is_some_and(|session| session.presentation_mut().push_search_char(ch));
            if changed {
                schedule_editor_search(state, Instant::now());
            }
            BufferKey::Consumed
        }
        _ => BufferKey::Consumed,
    }
}

/// Re-run the current search and park the cursor on the first match at or after it.
pub(super) fn run_editor_search(state: &mut EditorState, visible_lines: usize) {
    let Some(cursor) = state
        .session
        .as_ref()
        .map(|session| session.presentation().cursor_byte)
    else {
        return;
    };
    run_editor_search_from(state, visible_lines, cursor);
}

/// As `run_editor_search`, adopting from an explicit cursor.
fn run_editor_search_from(state: &mut EditorState, visible_lines: usize, cursor: usize) {
    state.cancel_completion_debounce();
    let Some(session) = state.session.as_mut() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let pattern = session.presentation().search_line.clone();
    let outcome = editor::find_matches(&snapshot, &pattern);
    // Read outcome before consuming: invalid pattern is a notice, bound names truncation.
    let notice = outcome
        .pattern_error
        .clone()
        .or_else(|| outcome.bound_note());
    let adopted = session.presentation_mut().adopt_search(outcome, cursor);
    let before = Some(session.presentation().cursor_byte);
    if let Some(offset) = adopted {
        let presentation = session.presentation_mut();
        editor::move_cursor_to(presentation, &snapshot, offset, visible_lines);
    }
    // Record the jump before the notice; a bad pattern has the more specific message.
    note_jumplist_jump(state, before);
    // Set the notice after adoption either way.
    if let Some(notice) = notice {
        state.set_notice(EditorNotice::Note(notice));
    }
}

/// Seed the search line from the main selection; silent with no selection.
fn editor_search_from_selection(state: &mut EditorState, visible_lines: usize, literal: bool) {
    let resolved = {
        let Some(session) = state.session.as_mut() else {
            return;
        };
        let Some(snapshot) = session.try_snapshot() else {
            return;
        };
        let start = editor::selection_range(session.presentation(), &snapshot)
            .map(|range| range.start)
            .unwrap_or_default();
        editor::selection_search_pattern(&snapshot, session.presentation(), literal)
            .map(|pattern| pattern.map(|pattern| (pattern, start)))
    };
    let (pattern, start) = match resolved {
        Ok(Some(resolved)) => resolved,
        Ok(None) => return,
        Err(reason) => {
            state.set_notice(EditorNotice::Note(reason));
            return;
        }
    };
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().open_search_line(&pattern, true);
    }
    run_editor_search_from(state, visible_lines, start);
}

/// Step the cursor to the next/previous `/` match, wrapping.
pub(super) fn step_editor_search(
    state: &mut EditorState,
    forward: bool,
    visible_lines: usize,
) -> bool {
    let Some(session) = state.session.as_mut() else {
        return false;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return false;
    };
    let Some(offset) = session.presentation_mut().step_search(forward) else {
        return false;
    };
    let before = Some(session.presentation().cursor_byte);
    let presentation = session.presentation_mut();
    editor::move_cursor_to(presentation, &snapshot, offset, visible_lines);
    note_jumplist_jump(state, before);
    true
}

/// Nominal viewport height for half-page motions.
fn visible_line_estimate() -> usize {
    NOMINAL_VISIBLE_LINES
}

/// Nominal rows assumed for a half-page motion.
const NOMINAL_VISIBLE_LINES: usize = 20;

fn handle_insert_key(state: &mut EditorState, key: KeyEvent, visible_lines: usize) -> bool {
    // Tuple match on (modifiers, code) because insert chords are modified; catch-all is last.
    match (key.modifiers, key.code) {
        // Helix insert-mode control chords; word deletions are line-clamped.
        (KeyModifiers::CONTROL, KeyCode::Char('h')) => {
            editor_delete_backward(state);
            true
        }
        (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
            editor_editing_command(state, EditorCommand::DeleteChar);
            true
        }
        (KeyModifiers::CONTROL, KeyCode::Char('j')) => {
            editor_insert_literal(state, "\n");
            true
        }
        (KeyModifiers::CONTROL, KeyCode::Char('k')) => {
            editor_editing_command(state, EditorCommand::DeleteToLineEnd);
            true
        }
        (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
            editor_kill_to_line_start(state);
            true
        }
        (KeyModifiers::CONTROL, KeyCode::Char('w')) => {
            editor_delete_word_backward(state);
            true
        }
        (KeyModifiers::ALT, KeyCode::Char('d')) => {
            editor_delete_word_forward(state);
            true
        }
        (KeyModifiers::ALT, KeyCode::Backspace) => {
            editor_delete_word_backward(state);
            true
        }
        (KeyModifiers::ALT, KeyCode::Delete) => {
            editor_delete_word_forward(state);
            true
        }
        // Plain keys accept only NONE/SHIFT (Shift-Backspace); modified keys fall through to globals.
        (KeyModifiers::NONE, KeyCode::Backspace) | (KeyModifiers::SHIFT, KeyCode::Backspace) => {
            editor_delete_backward(state);
            true
        }
        (KeyModifiers::NONE, KeyCode::Delete) | (KeyModifiers::SHIFT, KeyCode::Delete) => {
            editor_editing_command(state, EditorCommand::DeleteChar);
            true
        }
        (KeyModifiers::NONE, KeyCode::Left) | (KeyModifiers::SHIFT, KeyCode::Left) => {
            editor_motion(state, EditorCommand::MoveLeft, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::Right) | (KeyModifiers::SHIFT, KeyCode::Right) => {
            editor_motion(state, EditorCommand::MoveRight, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::Up) | (KeyModifiers::SHIFT, KeyCode::Up) => {
            editor_motion(state, EditorCommand::MoveUp, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::Down) | (KeyModifiers::SHIFT, KeyCode::Down) => {
            editor_motion(state, EditorCommand::MoveDown, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::Home) => {
            editor_motion(state, EditorCommand::LineStart, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::End) => {
            editor_motion(state, EditorCommand::LineEnd, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::PageUp) => {
            editor_motion(state, EditorCommand::PageUp, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::PageDown) => {
            editor_motion(state, EditorCommand::PageDown, visible_lines);
            true
        }
        (KeyModifiers::NONE, KeyCode::Enter) | (KeyModifiers::SHIFT, KeyCode::Enter) => {
            editor_insert_literal(state, "\n");
            true
        }
        (KeyModifiers::NONE, KeyCode::Tab) | (KeyModifiers::SHIFT, KeyCode::Tab) => {
            editor_insert_literal(state, "\t");
            true
        }
        (KeyModifiers::NONE, KeyCode::Char(ch)) | (KeyModifiers::SHIFT, KeyCode::Char(ch)) => {
            editor_insert_literal(state, &ch.to_string());
            true
        }
        _ => false,
    }
}

/// What one key did to the armed [`EditorPrefix`], if anything.
enum PrefixResolution {
    /// No prefix was armed — resolve the key against the keymap.
    Idle,
    /// The key completed the gesture and settled the buffer key itself.
    Handled(BufferKey),
    /// The prefix disarmed without consuming the key: resolve it normally.
    Retry,
    /// The prefix disarmed and took the key with it.
    Swallowed,
}

/// The character a pending capture should use, if `key` carries one; `:` and `/` without SHIFT are refused.
fn capture_char(key: KeyEvent) -> Option<char> {
    if key.modifiers == KeyModifiers::NONE
        && matches!(key.code, KeyCode::Char(':') | KeyCode::Char('/'))
    {
        return None;
    }
    match key.code {
        KeyCode::Char(target) => Some(target),
        _ => None,
    }
}

/// Leaf lookup character, accepting both terminal encodings of a shifted capital.
fn leaf_lookup_char(key: KeyEvent) -> Option<char> {
    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char(glyph)) => Some(glyph),
        (KeyModifiers::SHIFT, KeyCode::Char(glyph)) => Some(glyph.to_ascii_uppercase()),
        _ => None,
    }
}

/// `m`-grammar argument character; accepts both terminal encodings of a capital.
fn match_arg_char(key: KeyEvent) -> Option<char> {
    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char(':')) | (KeyModifiers::NONE, KeyCode::Char('/')) => None,
        (KeyModifiers::NONE, KeyCode::Char(target)) => Some(target),
        (KeyModifiers::SHIFT, KeyCode::Char(target)) => Some(target.to_ascii_uppercase()),
        _ => None,
    }
}

/// Register-name capture character; accepts all characters and both shifted encodings.
fn register_name_char(key: KeyEvent) -> Option<char> {
    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char(name)) => Some(name),
        (KeyModifiers::SHIFT, KeyCode::Char(name)) => Some(name),
        _ => None,
    }
}

/// Policy for a non-data key after a capture prefix: retry or swallow per prefix.
fn capture_mismatch(pending: EditorPrefix) -> PrefixResolution {
    if pending.swallows_unmatched() {
        PrefixResolution::Swallowed
    } else {
        PrefixResolution::Retry
    }
}

/// Arm the `"` grammar's second level with the captured register name.
fn arm_register_name(state: &mut EditorState, name: char) {
    if let Some(session) = state.session.as_mut() {
        session
            .presentation_mut()
            .arm_prefix(EditorPrefix::RegisterNamed(name));
    }
}

/// Resolve a captured register name; invalid names disarm and report the set.
fn resolve_register_name(state: &mut EditorState, name: char) -> PrefixResolution {
    if RegisterName::parse(name).is_none() {
        state.set_notice(EditorNotice::Note(
            "not a register: use a–z, `\"` for the unnamed one, `_` or `/`".to_string(),
        ));
        return PrefixResolution::Handled(BufferKey::Consumed);
    }
    arm_register_name(state, name);
    PrefixResolution::Handled(BufferKey::Consumed)
}

/// Resolve the verb consuming a selected register; other keys retry.
fn resolve_register_verb(
    state: &mut EditorState,
    register: RegisterName,
    key: KeyEvent,
) -> PrefixResolution {
    let none = KeyModifiers::NONE;
    let shift = KeyModifiers::SHIFT;
    match (key.modifiers, key.code) {
        (m, KeyCode::Char('y')) if m == none => yank_to_register(state, register),
        (m, KeyCode::Char('p')) if m == none => {
            paste_from_register(register, ClipboardVerb::PasteAfter)
        }
        (m, KeyCode::Char('P')) if m == none || m == shift => {
            paste_from_register(register, ClipboardVerb::PasteBefore)
        }
        (m, KeyCode::Char('R')) if m == none || m == shift => {
            paste_from_register(register, ClipboardVerb::Replace)
        }
        // Delete family ignores named registers except the blackhole.
        (m, KeyCode::Char('d')) if m == none => {
            match apply_helix(state, editor::HelixVerb::DeleteSelection) {
                editor::HelixVerbOutcome::DeleteRanges(ranges) => {
                    PrefixResolution::Handled(BufferKey::DeleteRanges {
                        ranges,
                        yank: delete_target(register),
                    })
                }
                _ => PrefixResolution::Handled(BufferKey::Consumed),
            }
        }
        (m, KeyCode::Char('c')) if m == none => {
            match apply_helix(state, editor::HelixVerb::ChangeSelection) {
                editor::HelixVerbOutcome::ChangeRanges(ranges) => {
                    PrefixResolution::Handled(BufferKey::ChangeRanges {
                        ranges,
                        yank: delete_target(register),
                    })
                }
                _ => PrefixResolution::Handled(BufferKey::Consumed),
            }
        }
        _ => PrefixResolution::Retry,
    }
}

/// `"<reg>y` — yank the held selection into `register`.
fn yank_to_register(state: &mut EditorState, register: RegisterName) -> PrefixResolution {
    let Some(session) = state.session.as_mut() else {
        return PrefixResolution::Handled(BufferKey::Consumed);
    };
    let ranges = yank_ranges(session);
    PrefixResolution::Handled(if ranges.is_empty() {
        BufferKey::Consumed
    } else {
        BufferKey::YankRanges {
            ranges,
            target: YankTarget::Selected(register),
        }
    })
}

/// `"<reg>p` / `P` / `R` — paste or replace from `register`.
fn paste_from_register(register: RegisterName, verb: ClipboardVerb) -> PrefixResolution {
    PrefixResolution::Handled(BufferKey::Paste { verb, register })
}

/// Where a delete's bytes go: unnamed register, except the blackhole writes nothing.
fn delete_target(register: RegisterName) -> YankTarget {
    match register {
        RegisterName::Blackhole => YankTarget::Nothing,
        _ => YankTarget::Unnamed,
    }
}

/// Arm the `m` grammar's second level with the captured argument.
fn arm_match_arg(state: &mut EditorState, arg: editor::MatchArg) {
    if let Some(session) = state.session.as_mut() {
        session
            .presentation_mut()
            .arm_prefix(EditorPrefix::MatchArg(arg));
    }
}

/// Resolve one `m` argument; unknown object characters retry to the composer.
fn resolve_match_arg(
    state: &mut EditorState,
    arg: editor::MatchArg,
    target: char,
) -> PrefixResolution {
    match arg {
        // Surround-replace takes two characters; the variant carries the first.
        editor::MatchArg::SurroundReplaceFrom => {
            arm_match_arg(state, editor::MatchArg::SurroundReplaceTo(target));
            PrefixResolution::Handled(BufferKey::Consumed)
        }
        editor::MatchArg::SurroundAdd => {
            apply_helix_edit(state, editor::HelixVerb::SurroundAdd { ch: target });
            PrefixResolution::Handled(BufferKey::Consumed)
        }
        editor::MatchArg::SurroundDelete => {
            apply_helix_edit(state, editor::HelixVerb::SurroundDelete { ch: target });
            PrefixResolution::Handled(BufferKey::Consumed)
        }
        editor::MatchArg::SurroundReplaceTo(from) => {
            apply_helix_edit(
                state,
                editor::HelixVerb::SurroundReplace { from, to: target },
            );
            PrefixResolution::Handled(BufferKey::Consumed)
        }
        editor::MatchArg::AroundObject | editor::MatchArg::InnerObject => {
            let Some(kind) = editor::ObjectKind::from_char(target) else {
                return PrefixResolution::Retry;
            };
            apply_helix(
                state,
                editor::HelixVerb::SelectObject {
                    kind,
                    around: matches!(arg, editor::MatchArg::AroundObject),
                },
            );
            PrefixResolution::Handled(BufferKey::Consumed)
        }
    }
}

/// Resolve a key against an armed contextual space menu; returns `None` when it has no path.
fn resolve_space_menu(
    state: &mut EditorState,
    pending: EditorPrefix,
    key: KeyEvent,
    visible_lines: usize,
) -> Option<PrefixResolution> {
    let path = pending.space_menu_path()?;
    let entry = {
        let menu = state.keymap.menu(&path.id())?;
        menu.entries
            .iter()
            .find(|entry| entry.key.matches(key))
            .cloned()
    }?;
    Some(match entry.action {
        MenuAction::Command(command) => {
            state.pending_effect = Some(EditorPendingEffect::RunCommand(command));
            PrefixResolution::Handled(BufferKey::Consumed)
        }
        MenuAction::KeyAction(action) => {
            PrefixResolution::Handled(execute_key_action(state, action, visible_lines))
        }
        MenuAction::Menu(child) => {
            arm_space_menu(state, child);
            PrefixResolution::Handled(BufferKey::Consumed)
        }
    })
}

fn arm_keymap_prefix(state: &mut EditorState, path: KeymapPath) {
    if let Some(session) = state.session.as_mut() {
        session
            .presentation_mut()
            .arm_prefix(EditorPrefix::Keymap(path));
    }
}

fn arm_space_menu(state: &mut EditorState, path: MenuPath) {
    if let Some(session) = state.session.as_mut() {
        session
            .presentation_mut()
            .arm_prefix(EditorPrefix::SpaceMenu(path));
    }
}

fn resolve_pending_prefix(
    state: &mut EditorState,
    key: KeyEvent,
    visible_lines: usize,
) -> PrefixResolution {
    // Read pending and disarm in one step, releasing the session borrow before recursing.
    let pending = {
        let Some(session) = state.session.as_mut() else {
            return PrefixResolution::Idle;
        };
        let pending = session.presentation().pending_prefix;
        if !pending.is_pending() {
            return PrefixResolution::Idle;
        }
        session.presentation_mut().disarm_prefix();
        pending
    };

    // Capture prefixes resolve before the leaf table because their next key is data.
    if pending.is_capture() {
        // A capture takes a key as data; clear any pending count so it cannot repeat the motion.
        clear_count(state);
        // The `"` grammar's first level: register name is a closed vocabulary.
        if pending.awaits_register_name() {
            let Some(name) = register_name_char(key) else {
                // Non-name key is a broken gesture; swallowing stops `"` then Tab from toggling.
                return capture_mismatch(pending);
            };
            return resolve_register_name(state, name);
        }
        // `m` grammar's second level has its own capture rule for shifted capitals.
        if let Some(arg) = pending.match_arg() {
            let Some(target) = match_arg_char(key) else {
                return capture_mismatch(pending);
            };
            return resolve_match_arg(state, arg, target);
        }
        let Some(target) = capture_char(key) else {
            return capture_mismatch(pending);
        };
        if pending.is_replace_char() {
            editor_editing_verb(state, |snapshot, presentation| {
                editor::replace_char(snapshot, presentation, target)
            });
        } else {
            let Some(kind) = pending.find_kind() else {
                // Unreachable: every capture kind is handled above; retry instead of panicking.
                return PrefixResolution::Retry;
            };
            helix_motion(
                state,
                editor::FindMotion { kind, target }.command(),
                visible_lines,
            );
        }
        return PrefixResolution::Handled(BufferKey::Consumed);
    }

    // `"` grammar's second level: this key is the verb consuming the selection.
    if let Some(name) = pending.register_name() {
        // Pending only ever holds a validated name; fall back rather than panic.
        let Some(register) = RegisterName::parse(name) else {
            return capture_mismatch(pending);
        };
        return resolve_register_verb(state, register, key);
    }

    if let EditorPrefix::Keymap(path) = pending {
        return match state.keymap.editor_normal_lookup(Some(path), key) {
            Some(KeyLookup::Action(action)) => {
                PrefixResolution::Handled(execute_key_action(state, action, visible_lines))
            }
            Some(KeyLookup::Pending(next)) => {
                arm_keymap_prefix(state, next);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            None => PrefixResolution::Retry,
        };
    }

    if let Some(resolved) = resolve_space_menu(state, pending, key, visible_lines) {
        return resolved;
    }

    // One lookup, N leaves; no leaf invents a new mismatch policy.
    let matched = leaf_lookup_char(key).and_then(|glyph| {
        pending
            .leaves()
            .iter()
            .find(|leaf| leaf.glyph == glyph)
            .copied()
    });
    if let Some(leaf) = matched {
        return match leaf.action {
            // Raw motion path: goto collapses the selection rather than extending it.
            editor::PrefixAction::Motion(command) => {
                note_motion(state, command);
                editor_motion(state, command, visible_lines);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            editor::PrefixAction::YankSelection => {
                let ranges = {
                    let Some(session) = state.session.as_mut() else {
                        return PrefixResolution::Handled(BufferKey::Consumed);
                    };
                    yank_ranges(session)
                };
                PrefixResolution::Handled(if ranges.is_empty() {
                    BufferKey::Consumed
                } else {
                    // `space y` is the clipboard family; not register-aware.
                    BufferKey::YankRanges {
                        ranges,
                        target: YankTarget::Clipboard,
                    }
                })
            }
            // Edit leaves go through the shared funnel (read-only gate, undo, transaction).
            // Deliberately not followed by `note_motion`: an edit is not a repeatable motion.
            editor::PrefixAction::Edit(command) => {
                editor_editing_command(state, command);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            // Two-level grammar: leaf names the argument being awaited; next key is data.
            editor::PrefixAction::Capture(arg) => {
                arm_match_arg(state, arg);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            // Comment toggles run through the verb path, never building a transaction here.
            editor::PrefixAction::ToggleComments { block } => {
                apply_helix_edit(state, editor::HelixVerb::ToggleComments { block });
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            // Name the request; the App layer with the core client performs it.
            // Deliberately not `note_motion`: an LSP read is not a repeatable motion.
            editor::PrefixAction::Effect(effect) => {
                state.pending_effect = Some(effect);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
        };
    }

    // Mismatch policy is per prefix: `g` consumes an arrow, `space` retries it.
    capture_mismatch(pending)
}

/// Handle one key while the editor buffer owns input; pure presentation plus an explicit App effect.
fn editor_buffer_key(
    state: &mut EditorState,
    mode: crate::input::InputMode,
    key: KeyEvent,
) -> BufferKey {
    // Modal command/search lines and palette outrank everything below, including Ctrl chords.
    if state
        .session
        .as_ref()
        .is_some_and(|session| session.presentation().command_palette.is_some())
    {
        return handle_palette_key(state, key);
    }
    if state
        .session
        .as_ref()
        .is_some_and(|session| session.presentation().search_active)
    {
        let visible_lines = visible_line_estimate();
        return handle_search_line_key(state, key, visible_lines);
    }
    if state
        .session
        .as_ref()
        .is_some_and(|session| session.presentation().command_active)
    {
        return handle_command_line_key(state, key);
    }
    // Chord ownership: the first stage that claims a chord owns it; check
    // `handle_normal_key`/`handle_insert_key` against this block. Enforced by
    // `scripts/check_tui_editor_key_authority.py`.
    if state.vim_mode
        && mode != crate::input::InputMode::Insert
        && key.modifiers == KeyModifiers::CONTROL
        && key.code == KeyCode::Char('r')
    {
        return super::editor_vim::vim_buffer_key(state, key, visible_line_estimate());
    }
    // Save and resync are mode-independent lifecycle requests.
    if key.code == KeyCode::Char('s') && key.modifiers == KeyModifiers::CONTROL {
        return BufferKey::RequestSave;
    }
    if key.code == KeyCode::Char('r') && key.modifiers == KeyModifiers::CONTROL {
        return BufferKey::RequestResync;
    }
    // `R` is replace-with-yanked; reload remains available through `:e`.
    let visible_lines = visible_line_estimate();
    if mode == crate::input::InputMode::Insert {
        return if handle_insert_key(state, key, visible_lines) {
            BufferKey::Consumed
        } else {
            BufferKey::Unhandled
        };
    }
    if state.vim_mode {
        if mode == crate::input::InputMode::Normal {
            if let Some(result) = vim_normal_keymap_key(state, key, visible_lines) {
                return result;
            }
        }
        return super::editor_vim::vim_buffer_key(state, key, visible_lines);
    }
    handle_normal_key(state, key, visible_lines)
}

/// Resolve configured editor bindings before VIM motions when no VIM gesture is pending.
fn vim_normal_keymap_key(
    state: &mut EditorState,
    key: KeyEvent,
    visible_lines: usize,
) -> Option<BufferKey> {
    if state.vim.visual != super::editor_vim::VimVisual::None
        || state.vim.pending != super::editor_vim::VimPending::None
        || state.vim.operator.is_some()
        || state.vim.operator_count.is_some()
        || state.vim.count.is_some()
        || state.vim.register.is_some()
    {
        return None;
    }

    let has_keymap_prefix = state.session.as_ref().is_some_and(|session| {
        matches!(
            session.presentation().pending_prefix,
            EditorPrefix::Keymap(_)
        )
    });
    if has_keymap_prefix {
        return match resolve_pending_prefix(state, key, visible_lines) {
            PrefixResolution::Handled(result) => Some(result),
            PrefixResolution::Swallowed => Some(BufferKey::Consumed),
            PrefixResolution::Idle | PrefixResolution::Retry => None,
        };
    }

    match state.keymap.editor_normal_lookup(None, key) {
        Some(KeyLookup::Action(action)) => Some(execute_key_action(state, action, visible_lines)),
        Some(KeyLookup::Pending(path)) => {
            arm_keymap_prefix(state, path);
            Some(BufferKey::Consumed)
        }
        None => None,
    }
}

/// Handle one Normal-mode key using the Helix dialect (`hjkl`, `v`, `x`, `d`, `space y`,
/// `u`/`U`); returns `Unhandled` for keys the bottom input box should receive.
fn handle_normal_key(state: &mut EditorState, key: KeyEvent, visible_lines: usize) -> BufferKey {
    // Resolve any armed prefix first and disarm it either way.
    match resolve_pending_prefix(state, key, visible_lines) {
        PrefixResolution::Idle | PrefixResolution::Retry => {}
        // Leaf consumed or left the count; clear it on the way out.
        PrefixResolution::Handled(settled) => {
            clear_count(state);
            return settled;
        }
        PrefixResolution::Swallowed => {
            clear_count(state);
            return BufferKey::Consumed;
        }
    }
    match state.keymap.editor_normal_lookup(None, key) {
        Some(KeyLookup::Action(action)) => {
            clear_count(state);
            return execute_key_action(state, action, visible_lines);
        }
        Some(KeyLookup::Pending(path)) => {
            arm_keymap_prefix(state, path);
            return BufferKey::Consumed;
        }
        None => {}
    }
    let Some(session) = state.session.as_mut() else {
        return BufferKey::Unhandled;
    };
    // Read the count once before the table so zero's count-vs-LineStart rule cannot change.
    let pending_count = session.presentation().pending_count;

    let none = KeyModifiers::NONE;
    let shift = KeyModifiers::SHIFT;
    let alt = KeyModifiers::ALT;
    // Exact bitmask for Alt+Shift, distinct from ALT alone.
    let alt_shift = KeyModifiers::ALT | KeyModifiers::SHIFT;
    let ctrl_alt = KeyModifiers::CONTROL | KeyModifiers::ALT;
    // Each arm is (modifiers, code); count_extended marks the key that extended a count.
    let mut count_extended = false;
    let settled = match (key.modifiers, key.code) {
        (m, KeyCode::Char('o')) if m == alt => BufferKey::ExpandSyntaxSelection,
        (m, KeyCode::Char('i')) if m == alt => BufferKey::ShrinkSyntaxSelection,
        // Paging resolves before bare chars: Ctrl+d/u versus bare `d` delete.
        (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
            helix_motion(state, EditorCommand::HalfPageDown, visible_lines);
            BufferKey::Consumed
        }
        (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
            helix_motion(state, EditorCommand::HalfPageUp, visible_lines);
            BufferKey::Consumed
        }
        (KeyModifiers::CONTROL, KeyCode::Char('b')) => {
            helix_motion(state, EditorCommand::PageUp, visible_lines);
            BufferKey::Consumed
        }
        (KeyModifiers::CONTROL, KeyCode::Char('f')) => {
            helix_motion(state, EditorCommand::PageDown, visible_lines);
            BufferKey::Consumed
        }
        (KeyModifiers::CONTROL, KeyCode::Char('a')) => {
            let count = pending_count.unwrap_or(1).clamp(1, editor::MAX_COUNT);
            super::editor_vim::increment_number_at_cursor(state, 1, count, visible_lines);
            BufferKey::Consumed
        }
        (KeyModifiers::CONTROL, KeyCode::Char('x')) => {
            let count = pending_count.unwrap_or(1).clamp(1, editor::MAX_COUNT);
            super::editor_vim::increment_number_at_cursor(state, -1, count, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('u')) if m == ctrl_alt => BufferKey::RequestInlineApprove,
        (m, KeyCode::Char('v')) if m == ctrl_alt => BufferKey::RequestInlineDiscard,
        (m, KeyCode::Char('j')) | (m, KeyCode::Down) if m == none || m == shift => {
            helix_motion(state, EditorCommand::MoveDown, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('k')) | (m, KeyCode::Up) if m == none || m == shift => {
            helix_motion(state, EditorCommand::MoveUp, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('h')) | (m, KeyCode::Left) if m == none || m == shift => {
            helix_motion(state, EditorCommand::MoveLeft, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('l')) | (m, KeyCode::Right) if m == none || m == shift => {
            helix_motion(state, EditorCommand::MoveRight, visible_lines);
            BufferKey::Consumed
        }

        (m, KeyCode::PageDown) if m == none => {
            helix_motion(state, EditorCommand::PageDown, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::PageUp) if m == none => {
            helix_motion(state, EditorCommand::PageUp, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Home) if m == none || m == shift => {
            helix_motion(state, EditorCommand::LineStart, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::End) if m == none || m == shift => {
            helix_motion(state, EditorCommand::LineEnd, visible_lines);
            BufferKey::Consumed
        }
        // Count arm precedes `0`: `0` begins LineStart when idle and extends a pending count.
        (m, KeyCode::Char(ch))
            if m == none && ch.is_ascii_digit() && (ch != '0' || pending_count.is_some()) =>
        {
            let clamped = session.presentation_mut().extend_count(ch);
            count_extended = true;
            if clamped {
                // Saturating a count is a refusal and must be reported.
                state.set_notice(EditorNotice::Note(format!(
                    "count stops at {max}",
                    max = editor::MAX_COUNT
                )));
            }
            BufferKey::Consumed
        }
        (m, KeyCode::Char('0')) if m == none => {
            helix_motion(state, EditorCommand::LineStart, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('$')) if m == none => {
            helix_motion(state, EditorCommand::LineEnd, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('G')) if m == none || m == shift => {
            helix_motion(state, EditorCommand::BufferEnd, visible_lines);
            BufferKey::Consumed
        }
        // `gg` arms the one prefix whose second key is consumed rather than retried.
        (m, KeyCode::Char('g')) if m == none => {
            session.presentation_mut().arm_prefix(EditorPrefix::Goto);
            BufferKey::Consumed
        }
        // `z` is Helix view mode: scrolls page without moving the cursor.
        (m, KeyCode::Char('z')) if m == none => {
            session.presentation_mut().arm_prefix(EditorPrefix::View);
            BufferKey::Consumed
        }
        // `m` match mode: first level chooses command, second captures argument.
        (m, KeyCode::Char('m')) if m == none => {
            session.presentation_mut().arm_prefix(EditorPrefix::Match);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('w')) if m == none => {
            helix_motion(state, EditorCommand::WordForward, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('b')) if m == none => {
            helix_motion(state, EditorCommand::WordBackward, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('e')) if m == none => {
            helix_motion(state, EditorCommand::WordEnd, visible_lines);
            BufferKey::Consumed
        }
        // Helix WORD motions: W/B/E classify by whitespace rather than word bytes.
        (m, KeyCode::Char('W')) if m == none || m == shift => {
            helix_motion(state, EditorCommand::LongWordForward, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('B')) if m == none || m == shift => {
            helix_motion(state, EditorCommand::LongWordBackward, visible_lines);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('E')) if m == none || m == shift => {
            helix_motion(state, EditorCommand::LongWordEnd, visible_lines);
            BufferKey::Consumed
        }
        // Character-finding motions arm a prefix whose next key is a target character.
        (m, KeyCode::Char('f')) if m == none => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::FindNext);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('F')) if m == none || m == shift => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::FindPrevious);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('t')) if m == none => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::FindTillNext);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('T')) if m == none || m == shift => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::FindTillPrevious);
            BufferKey::Consumed
        }
        // Alt-. repeats the last motion; claimed only while a motion exists.
        (m, KeyCode::Char('.')) if m == alt => {
            // Count on Alt-. is out of scope and discarded before repeat.
            clear_count(state);
            // Repeat slots are mutually exclusive; check newest kind first.
            if let Some(repeat) = selection_repeat(state) {
                apply_helix(state, repeat.verb());
                return BufferKey::Consumed;
            }
            if let Some(repeat) = unimpaired_repeat(state) {
                helix_motion(state, repeat, visible_lines);
                return BufferKey::Consumed;
            }
            let Some(repeat) = last_find(state) else {
                return BufferKey::Unhandled;
            };
            helix_motion(state, repeat.command(), visible_lines);
            BufferKey::Consumed
        }
        // `.` repeats the last insert (Alt-. repeats motion); silent no-op with none.
        (m, KeyCode::Char('.')) if m == none => BufferKey::RepeatInsert,
        // `v` is a mode and `x` is an action; both share the selection state machine.
        (m, KeyCode::Char('v')) if m == none => {
            apply_helix(state, editor::HelixVerb::SelectChar);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('x')) if m == none => {
            apply_helix(state, editor::HelixVerb::SelectLine);
            BufferKey::Consumed
        }
        // Line-shape verbs: X/_/Alt-x reshape without writing; J/Alt-J/>/< edit through
        // `apply_helix_edit`. Indent keys accept both shifted-glyph encodings.
        (m, KeyCode::Char('X')) if m == none || m == shift => {
            apply_helix(state, editor::HelixVerb::ExtendToLineBounds);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('x')) if m == alt => {
            apply_helix(state, editor::HelixVerb::ShrinkToLineBounds);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('_')) if m == none || m == shift => {
            apply_helix(state, editor::HelixVerb::TrimSelections);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('J')) if m == none || m == shift => {
            apply_helix_edit(
                state,
                editor::HelixVerb::JoinLines {
                    select_space: false,
                },
            );
            BufferKey::Consumed
        }
        (m, KeyCode::Char('J')) if m == alt => {
            apply_helix_edit(state, editor::HelixVerb::JoinLines { select_space: true });
            BufferKey::Consumed
        }
        (m, KeyCode::Char('>')) if m == none || m == shift => {
            apply_helix_edit(state, editor::HelixVerb::IndentSelection { outdent: false });
            BufferKey::Consumed
        }
        (m, KeyCode::Char('<')) if m == none || m == shift => {
            apply_helix_edit(state, editor::HelixVerb::IndentSelection { outdent: true });
            BufferKey::Consumed
        }
        // Selection-manipulation arms are the binding table only; geometry lives elsewhere.

        // `;` collapses the set to a single cursor; claimed even with nothing held.
        (m, KeyCode::Char(';')) if m == none => {
            apply_helix(state, editor::HelixVerb::CollapseSelection);
            BufferKey::Consumed
        }
        (m, KeyCode::Char(';')) if m == alt => {
            apply_helix(state, editor::HelixVerb::FlipSelections);
            BufferKey::Consumed
        }
        // Alt-: ensures every member is forward; bare `:` opens the command line.
        (m, KeyCode::Char(':')) if m == alt => {
            apply_helix(state, editor::HelixVerb::EnsureSelectionsForward);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('%')) if m == none || m == shift => {
            note_selection_motion(state, editor::SelectionMotion::SelectAll);
            apply_helix(state, editor::HelixVerb::SelectAll);
            BufferKey::Consumed
        }
        // Helix `,` keeps only the primary; `Alt-,` removes it.
        (m, KeyCode::Char(',')) if m == none => {
            apply_helix(state, editor::HelixVerb::KeepPrimarySelection);
            BufferKey::Consumed
        }
        (m, KeyCode::Char(',')) if m == alt => {
            apply_helix(state, editor::HelixVerb::RemovePrimarySelection);
            BufferKey::Consumed
        }
        // Helix `C`/`Alt-C` add a cursor on the next/previous line and are repeatable.
        (m, KeyCode::Char('C')) if m == none || m == shift => {
            note_selection_motion(state, editor::SelectionMotion::CopyOntoNextLine);
            apply_helix(
                state,
                editor::HelixVerb::CopySelectionOnLine { line_delta: 1 },
            );
            BufferKey::Consumed
        }
        (m, KeyCode::Char('C')) if m == alt => {
            note_selection_motion(state, editor::SelectionMotion::CopyOntoPreviousLine);
            apply_helix(
                state,
                editor::HelixVerb::CopySelectionOnLine { line_delta: -1 },
            );
            BufferKey::Consumed
        }
        // `(`/`)` select the primary; `Alt-(`/`Alt-)` rotate member contents.
        (m, KeyCode::Char('(')) if m == none || m == shift => {
            apply_helix(
                state,
                editor::HelixVerb::RotateSelections { member_delta: -1 },
            );
            BufferKey::Consumed
        }
        (m, KeyCode::Char(')')) if m == none || m == shift => {
            apply_helix(
                state,
                editor::HelixVerb::RotateSelections { member_delta: 1 },
            );
            BufferKey::Consumed
        }
        (m, KeyCode::Char('(')) if m == alt => {
            apply_helix_edit(
                state,
                editor::HelixVerb::RotateSelectionContents { member_delta: -1 },
            );
            BufferKey::Consumed
        }
        (m, KeyCode::Char(')')) if m == alt => {
            apply_helix_edit(
                state,
                editor::HelixVerb::RotateSelectionContents { member_delta: 1 },
            );
            BufferKey::Consumed
        }
        (m, KeyCode::Char('&')) if m == none || m == shift => {
            apply_helix_edit(state, editor::HelixVerb::AlignSelections);
            BufferKey::Consumed
        }
        // `Alt-minus` merges all selections; `Alt-_` merges only adjacent ones.
        (m, KeyCode::Char('-')) if m == alt => {
            apply_helix(state, editor::HelixVerb::MergeSelections);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('_')) if m == alt => {
            apply_helix(state, editor::HelixVerb::MergeConsecutiveSelections);
            BufferKey::Consumed
        }
        // S/K/Alt-K open the `:` line prefilled with the regex selection command.
        (m, KeyCode::Char('S')) if m == none || m == shift => {
            session.presentation_mut().open_command_line(&format!(
                "{} ",
                editor::EditorCommandName::SplitRegex.spec()
            ));
            BufferKey::Consumed
        }
        (m, KeyCode::Char('K')) if m == none || m == shift => {
            session
                .presentation_mut()
                .open_command_line(&format!("{} ", editor::EditorCommandName::KeepRegex.spec()));
            BufferKey::Consumed
        }
        (m, KeyCode::Char('K')) if m == alt => {
            session.presentation_mut().open_command_line(&format!(
                "{} ",
                editor::EditorCommandName::RemoveRegex.spec()
            ));
            BufferKey::Consumed
        }
        // `s` selects regex matches in each selection; gated by `grows_selection`.
        (m, KeyCode::Char('s')) if m == none => {
            session.presentation_mut().open_command_line(&format!(
                "{} ",
                editor::EditorCommandName::SelectRegex.spec()
            ));
            BufferKey::Consumed
        }
        (m, KeyCode::Char('s')) if m == alt => {
            apply_helix(state, editor::HelixVerb::SplitSelectionOnNewlines);
            BufferKey::Consumed
        }
        // `=` shows a format preview and opens the change review when a candidate is known (ADR-0008).
        (m, KeyCode::Char('=')) if m == none => BufferKey::LspRead(LspReadOperation::FormatPreview),
        // `d` is claimed even with nothing selected; bytes go to the unnamed register, never the clipboard.
        (m, KeyCode::Char('d')) if m == none => {
            match apply_helix(state, editor::HelixVerb::DeleteSelection) {
                editor::HelixVerbOutcome::DeleteRanges(ranges) => BufferKey::DeleteRanges {
                    ranges,
                    yank: YankTarget::Unnamed,
                },
                _ => BufferKey::Consumed,
            }
        }
        // `c` deletes first and moves to Insert only on acceptance.
        (m, KeyCode::Char('c')) if m == none => {
            match apply_helix(state, editor::HelixVerb::ChangeSelection) {
                editor::HelixVerbOutcome::ChangeRanges(ranges) => BufferKey::ChangeRanges {
                    ranges,
                    yank: YankTarget::Unnamed,
                },
                _ => BufferKey::Consumed,
            }
        }
        // Alt-c/Alt-d are the explicit no-yank spellings (target `Nothing`).
        (m, KeyCode::Char('c')) if m == alt => {
            match apply_helix(state, editor::HelixVerb::ChangeSelection) {
                editor::HelixVerbOutcome::ChangeRanges(ranges) => BufferKey::ChangeRanges {
                    ranges,
                    yank: YankTarget::Nothing,
                },
                _ => BufferKey::Consumed,
            }
        }
        (m, KeyCode::Char('d')) if m == alt => {
            match apply_helix(state, editor::HelixVerb::DeleteSelection) {
                editor::HelixVerbOutcome::DeleteRanges(ranges) => BufferKey::DeleteRanges {
                    ranges,
                    yank: YankTarget::Nothing,
                },
                _ => BufferKey::Consumed,
            }
        }
        // Bare `y` writes the selected register and system clipboard, and drops the selection like `space y`.
        (m, KeyCode::Char('y')) if m == none => {
            let ranges = yank_ranges(session);
            if ranges.is_empty() {
                BufferKey::Consumed
            } else {
                BufferKey::YankRanges {
                    ranges,
                    target: YankTarget::Selected(RegisterName::Unnamed),
                }
            }
        }
        // `p`/`P`/`R` paste after/before/replace from the selected register; claimed even if the read refuses.
        (m, KeyCode::Char('p')) if m == none => BufferKey::Paste {
            verb: ClipboardVerb::PasteAfter,
            register: RegisterName::Unnamed,
        },
        (m, KeyCode::Char('P')) if m == none || m == shift => BufferKey::Paste {
            verb: ClipboardVerb::PasteBefore,
            register: RegisterName::Unnamed,
        },
        // `R` is replace-with-yanked; `space R` uses the clipboard; reload remains `:e`.
        (m, KeyCode::Char('R')) if m == none || m == shift => BufferKey::Paste {
            verb: ClipboardVerb::Replace,
            register: RegisterName::Unnamed,
        },
        // `"` arms a capture of the register name, re-arming as `RegisterNamed`.
        (m, KeyCode::Char('"')) if m == none || m == shift => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::Register);
            BufferKey::Consumed
        }
        // `~` switches case; accept NONE and SHIFT encodings.
        (m, KeyCode::Char('~')) if m == none || m == shift => {
            editor_editing_verb(state, editor::switch_case);
            BufferKey::Consumed
        }
        // Backtick/Alt-backtick set rather than flip case; accept NONE and SHIFT.
        (m, KeyCode::Char('`')) if m == none || m == shift => {
            editor_editing_verb(state, editor::switch_to_lower);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('`')) if m == alt => {
            editor_editing_verb(state, editor::switch_to_upper);
            BufferKey::Consumed
        }
        // `r` arms a prefix whose next key is the replacement character.
        (m, KeyCode::Char('r')) if m == none => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::ReplaceChar);
            BufferKey::Consumed
        }
        // `D` accepts SHIFT and NONE encodings; bare `d` is already claimed.
        (m, KeyCode::Char('D')) if m == shift || m == none => {
            editor_editing_command(state, EditorCommand::DeleteToLineEnd);
            BufferKey::Consumed
        }
        // Space prefix is remembered (two legacy events); unmatched key disarms and retries.
        (m, KeyCode::Char(' ')) if m == none => {
            session.presentation_mut().arm_prefix(EditorPrefix::Space);
            BufferKey::Consumed
        }
        // `[` and `]` arm unimpaired prefixes; leaves resolve ahead of bare-key arms.
        (m, KeyCode::Char('[')) if m == none => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::OpenBracket);
            BufferKey::Consumed
        }
        (m, KeyCode::Char(']')) if m == none => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::CloseBracket);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('u')) if m == none => {
            editor_undo(state);
            BufferKey::Consumed
        }
        // `U` redoes in Normal; claimed even with nothing to redo so it never reaches the composer.
        (m, KeyCode::Char('U')) if m == none || m == shift => {
            editor_redo(state);
            BufferKey::Consumed
        }
        // Alt-u/Alt-U walk creation order and report boundaries; three arms cover terminal encodings.
        (m, KeyCode::Char('u')) if m == alt => {
            editor_history_earlier(state);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('U')) if m == alt || m == alt_shift => {
            editor_history_later(state);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('u')) if m == alt_shift => {
            editor_history_later(state);
            BufferKey::Consumed
        }
        // Insertion entries move the cursor and hand the keyboard to the document.
        (m, KeyCode::Char('i')) if m == none => enter_insert(state, EditorCommand::InsertBefore),
        (m, KeyCode::Char('a')) if m == none => enter_insert(state, EditorCommand::InsertAfter),
        (m, KeyCode::Char('I')) if m == none || m == shift => {
            enter_insert(state, EditorCommand::InsertLineStart)
        }
        (m, KeyCode::Char('A')) if m == none || m == shift => {
            enter_insert(state, EditorCommand::InsertLineEnd)
        }
        // `o`/`O` write through the shared edit funnel, then enter Insert.
        (m, KeyCode::Char('o')) if m == none => {
            editor_open_line(state, EditorCommand::OpenLineBelow)
        }
        (m, KeyCode::Char('O')) if m == none || m == shift => {
            editor_open_line(state, EditorCommand::OpenLineAbove)
        }
        // `:` opens the command line in Normal only; in Insert colon is text.
        (m, KeyCode::Char(':')) if m == none => {
            session.presentation_mut().open_command_line("");
            BufferKey::Consumed
        }
        // `/` searches the document in Normal only; in Insert slash is text.
        (m, KeyCode::Char('/')) if m == none => {
            let snapshot = session.try_snapshot();
            let cursor = session.presentation().cursor_byte;
            let seed = snapshot
                .and_then(|snapshot| editor::word_at(&snapshot, cursor))
                .unwrap_or_default();
            session.presentation_mut().open_search_line(&seed, true);
            if !seed.is_empty() {
                run_editor_search(state, visible_lines);
            }
            BufferKey::Consumed
        }
        // `?` searches backwards, reopening with the accepted pattern.
        (m, KeyCode::Char('?')) if m == none || m == shift => {
            let seed = session.presentation().search_line.clone();
            session.presentation_mut().open_search_line(&seed, false);
            if !seed.is_empty() {
                // First step is strict; later keystrokes re-adopt inclusively.
                step_editor_search(state, false, visible_lines);
                run_editor_search(state, visible_lines);
            }
            BufferKey::Consumed
        }
        // `*` seeds a regex-escaped selection search; `Alt-*` is unescaped.
        (m, KeyCode::Char('*')) if m == none || m == shift => {
            editor_search_from_selection(state, visible_lines, true);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('*')) if m == alt => {
            editor_search_from_selection(state, visible_lines, false);
            BufferKey::Consumed
        }
        // n/N walk existing search results; claimed only when a search exists.
        (m, KeyCode::Char('n')) if m == none && session.presentation().has_search() => {
            if step_editor_search(state, true, visible_lines) {
                BufferKey::Consumed
            } else {
                BufferKey::Unhandled
            }
        }
        (m, KeyCode::Char('N')) if m == shift && session.presentation().has_search() => {
            if step_editor_search(state, false, visible_lines) {
                BufferKey::Consumed
            } else {
                BufferKey::Unhandled
            }
        }
        _ => BufferKey::Unhandled,
    };
    // A count survives only the digit extending it and a key that arms a carrying prefix.
    let carries_count = state
        .session
        .as_ref()
        .is_some_and(|session| session.presentation().pending_prefix.is_pending());
    if !count_extended && !carries_count {
        clear_count(state);
    }
    settled
}

/// Run one configured editor Normal-mode action through the standard motion/edit/insert funnels.
fn execute_key_action(
    state: &mut EditorState,
    action: EditorKeyAction,
    visible_lines: usize,
) -> BufferKey {
    match action {
        EditorKeyAction::Command(command) => {
            state.pending_effect = Some(EditorPendingEffect::RunCommand(command));
            BufferKey::Consumed
        }
        EditorKeyAction::Motion(command) => {
            helix_motion(state, command, visible_lines);
            BufferKey::Consumed
        }
        EditorKeyAction::Insert(command) => enter_insert(state, command),
        EditorKeyAction::OpenLine(command) => editor_open_line(state, command),
        EditorKeyAction::Verb(verb) => {
            let is_edit = matches!(
                verb,
                editor::HelixVerb::JoinLines { .. }
                    | editor::HelixVerb::IndentSelection { .. }
                    | editor::HelixVerb::ToggleComments { .. }
                    | editor::HelixVerb::RotateSelectionContents { .. }
                    | editor::HelixVerb::AlignSelections
            );
            if is_edit {
                let _ = apply_helix_edit(state, verb);
            } else {
                let _ = apply_helix(state, verb);
            }
            BufferKey::Consumed
        }
        EditorKeyAction::Delete => match apply_helix(state, editor::HelixVerb::DeleteSelection) {
            editor::HelixVerbOutcome::DeleteRanges(ranges) => BufferKey::DeleteRanges {
                ranges,
                yank: YankTarget::Unnamed,
            },
            _ => BufferKey::Consumed,
        },
        EditorKeyAction::Change => match apply_helix(state, editor::HelixVerb::ChangeSelection) {
            editor::HelixVerbOutcome::ChangeRanges(ranges) => BufferKey::ChangeRanges {
                ranges,
                yank: YankTarget::Unnamed,
            },
            _ => BufferKey::Consumed,
        },
        EditorKeyAction::Yank => {
            let ranges = state.session.as_mut().map(yank_ranges).unwrap_or_default();
            if ranges.is_empty() {
                BufferKey::Consumed
            } else {
                BufferKey::YankRanges {
                    ranges,
                    target: YankTarget::Selected(RegisterName::Unnamed),
                }
            }
        }
        EditorKeyAction::PasteAfter => BufferKey::Paste {
            verb: ClipboardVerb::PasteAfter,
            register: RegisterName::Unnamed,
        },
        EditorKeyAction::PasteBefore => BufferKey::Paste {
            verb: ClipboardVerb::PasteBefore,
            register: RegisterName::Unnamed,
        },
        EditorKeyAction::PasteReplace => BufferKey::Paste {
            verb: ClipboardVerb::Replace,
            register: RegisterName::Unnamed,
        },
        EditorKeyAction::Undo => {
            editor_undo(state);
            BufferKey::Consumed
        }
        EditorKeyAction::Redo => {
            editor_redo(state);
            BufferKey::Consumed
        }
        EditorKeyAction::Search => {
            let Some(session) = state.session.as_mut() else {
                return BufferKey::Consumed;
            };
            let snapshot = session.try_snapshot();
            let cursor = session.presentation().cursor_byte;
            let seed = snapshot
                .and_then(|snapshot| editor::word_at(&snapshot, cursor))
                .unwrap_or_default();
            session.presentation_mut().open_search_line(&seed, true);
            if !seed.is_empty() {
                run_editor_search(state, visible_lines);
            }
            BufferKey::Consumed
        }
        EditorKeyAction::SearchBackward => {
            let Some(session) = state.session.as_mut() else {
                return BufferKey::Consumed;
            };
            let seed = session.presentation().search_line.clone();
            session.presentation_mut().open_search_line(&seed, false);
            if !seed.is_empty() {
                step_editor_search(state, false, visible_lines);
                run_editor_search(state, visible_lines);
            }
            BufferKey::Consumed
        }
        EditorKeyAction::CommandLine => {
            if let Some(session) = state.session.as_mut() {
                session.presentation_mut().open_command_line("");
            }
            BufferKey::Consumed
        }
        EditorKeyAction::Save => BufferKey::RequestSave,
        EditorKeyAction::Resync => BufferKey::RequestResync,
        EditorKeyAction::RepeatInsert => BufferKey::RepeatInsert,
        EditorKeyAction::FormatPreview => BufferKey::LspRead(LspReadOperation::FormatPreview),
        EditorKeyAction::ExpandSyntaxSelection => BufferKey::ExpandSyntaxSelection,
        EditorKeyAction::ShrinkSyntaxSelection => BufferKey::ShrinkSyntaxSelection,
        EditorKeyAction::InlineApprove => BufferKey::RequestInlineApprove,
        EditorKeyAction::InlineDiscard => BufferKey::RequestInlineDiscard,
        EditorKeyAction::Global(action) => BufferKey::GlobalAction(action),
    }
}
/// Take the pending count down, if there is one.
fn clear_count(state: &mut EditorState) {
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().clear_count();
    }
}

/// The find motion `Alt-.` would repeat, if there is one.
fn last_find(state: &EditorState) -> Option<editor::FindMotion> {
    state
        .session
        .as_ref()
        .and_then(|session| session.presentation().last_find)
}

/// The repeatable selection motion, if one is held.
fn selection_repeat(state: &EditorState) -> Option<editor::SelectionMotion> {
    state
        .session
        .as_ref()
        .and_then(|session| session.presentation().last_selection_motion)
}

/// The repeatable unimpaired motion, if one is held.
fn unimpaired_repeat(state: &EditorState) -> Option<EditorCommand> {
    state
        .session
        .as_ref()
        .and_then(|session| session.presentation().last_unimpaired)
}

/// Record a repeatable selection motion, clearing the find slot.
fn note_selection_motion(state: &mut EditorState, motion: editor::SelectionMotion) {
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.forget_find();
        // One repeat slot; claiming selection verbs clears unimpaired.
        presentation.last_unimpaired = None;
        presentation.last_selection_motion = Some(motion);
    }
}

/// Forget the repeatable motion unless `command` itself is a find or paragraph motion.
fn note_motion(state: &mut EditorState, command: EditorCommand) {
    if command.is_find_motion() {
        // A find claims the slot and clears other motions.
        if let Some(session) = state.session.as_mut() {
            let presentation = session.presentation_mut();
            presentation.last_selection_motion = None;
            presentation.last_unimpaired = None;
        }
        return;
    }
    if command.is_paragraph_motion() {
        if let Some(session) = state.session.as_mut() {
            let presentation = session.presentation_mut();
            presentation.forget_find();
            presentation.last_selection_motion = None;
            presentation.last_unimpaired = Some(command);
        }
        return;
    }
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.forget_find();
        // Plain motion disarms selection and unimpaired repeats too.
        presentation.last_selection_motion = None;
        presentation.last_unimpaired = None;
        presentation.paragraph_note = editor::ParagraphNote::None;
    }
}

/// Move the cursor through the Helix selection rules.
fn helix_motion(state: &mut EditorState, command: EditorCommand, _visible_lines: usize) {
    let before = jump_start(state);
    note_motion(state, command);
    apply_helix(state, editor::HelixVerb::Moved(command));
    // Lift motion notes here too; the repeat path must not discard a refusal.
    lift_motion_notes(state);
    // Named destinations record their jump start when they moved.
    if editor::is_named_destination(command) {
        note_jumplist_jump(state, before);
    }
}

/// Apply a Helix verb; only selection-growing verbs are refused on read-only buffers.
fn apply_helix(state: &mut EditorState, verb: editor::HelixVerb) -> editor::HelixVerbOutcome {
    if (grows_selection(&verb) || mutates_buffer(&verb)) && !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return editor::HelixVerbOutcome::Handled;
    }
    // Comment toggle resolves its token from the attachment's grammar; others read snapshot/presentation.
    let outcome = match verb {
        editor::HelixVerb::ToggleComments { block } => comment_toggle_outcome(state, block),
        verb => {
            let Some(session) = state.session.as_mut() else {
                return editor::HelixVerbOutcome::Handled;
            };
            let Some(snapshot) = session.try_snapshot() else {
                return editor::HelixVerbOutcome::Handled;
            };
            editor::apply_helix_verb(&snapshot, session.presentation_mut(), verb)
        }
    };
    if let editor::HelixVerbOutcome::NothingToDo(reason) = &outcome {
        // Report each refusal once where the outcome is read.
        state.set_notice(EditorNotice::Note(reason.clone()));
    }
    outcome
}

/// Resolve a comment toggle against the attachment grammar; refusals name what is missing.
fn comment_toggle_outcome(state: &EditorState, block: bool) -> editor::HelixVerbOutcome {
    let refuse = |reason: String| editor::HelixVerbOutcome::NothingToDo(reason);
    let Some(session) = state.session.as_ref() else {
        return refuse("no document is open".to_string());
    };
    let Some(snapshot) = session.try_snapshot() else {
        return refuse("the document is not attached".to_string());
    };
    let Some(path) = session.attachment_info().map(|info| info.relative_path) else {
        return refuse("toggle comment: the document is not attached".to_string());
    };
    let extension = comment_extension(&path);
    let Some(tokens) = crate::editor_highlight::comment_tokens_for(&path) else {
        return refuse(format!(
            "toggle comment: {extension} declares no comment syntax, so the buffer is unchanged"
        ));
    };
    let Some(style) = tokens.style(block) else {
        return refuse(format!(
            "toggle block comment: {extension} has no block comment pair, so the buffer is \
             unchanged"
        ));
    };
    match editor::toggle_comments(&snapshot, session.presentation(), style) {
        Ok(outcome) => outcome,
        Err(reason) => refuse(reason),
    }
}

/// The extension a refusal names, or the absence of one.
fn comment_extension(path: &str) -> String {
    std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| !extension.is_empty())
        .map(|extension| format!("`.{extension}`"))
        .unwrap_or_else(|| "a path with no extension".to_string())
}

/// Apply a verb that edits the buffer through `submit_edit` so undo/staleness rules share one funnel.
fn apply_helix_edit(state: &mut EditorState, verb: editor::HelixVerb) -> editor::HelixVerbOutcome {
    let outcome = apply_helix(state, verb);
    match outcome {
        editor::HelixVerbOutcome::Edit(edit, note) => {
            submit_edit(state, edit);
            // Report any note after submission because `submit_edit` clears the notice on success.
            if let Some(note) = note {
                state.set_notice(EditorNotice::Note(note));
            }
            editor::HelixVerbOutcome::Handled
        }
        // Apply produced selections after submission; `submit_edit` clears selections on success.
        editor::HelixVerbOutcome::EditAndSelect(edit, note, selections) => {
            submit_edit(state, edit);
            if let Some(note) = note {
                state.set_notice(EditorNotice::Note(note));
            }
            if let Some(session) = state.session.as_mut() {
                let presentation = session.presentation_mut();
                presentation.selections = selections;
                // Primary is the member whose head holds the cursor; hardcoding 0 would drift.
                let primary = presentation
                    .selections
                    .iter()
                    .position(|member| member.head.byte == presentation.cursor_byte)
                    .unwrap_or_default();
                presentation.primary_index = primary;
            }
            editor::HelixVerbOutcome::Handled
        }
        other => other,
    }
}

/// Whether this verb can enlarge a selection; `Moved` is excluded so navigation works read-only.
fn grows_selection(verb: &editor::HelixVerb) -> bool {
    matches!(
        verb,
        editor::HelixVerb::SelectChar
            | editor::HelixVerb::SelectLine
            // Text objects enlarge what the reader holds and are refused read-only.
            | editor::HelixVerb::SelectObject { .. }
            | editor::HelixVerb::ExtendToLineBounds
            // Shape family refuses read-only, except Alt-x narrowing which stays available.
            | editor::HelixVerb::TrimSelections
            | editor::HelixVerb::SelectSelectionMatches { .. }
            | editor::HelixVerb::SplitSelectionOnNewlines
    )
}

/// Whether this verb writes to the buffer (refused on read-only attachments).
fn mutates_buffer(verb: &editor::HelixVerb) -> bool {
    matches!(
        verb,
        editor::HelixVerb::AlignSelections
            | editor::HelixVerb::RotateSelectionContents { .. }
            | editor::HelixVerb::SurroundAdd { .. }
            | editor::HelixVerb::SurroundDelete { .. }
            | editor::HelixVerb::SurroundReplace { .. }
            | editor::HelixVerb::JoinLines { .. }
            | editor::HelixVerb::IndentSelection { .. }
            | editor::HelixVerb::ToggleComments { .. }
            | editor::HelixVerb::ChangeSelection
    )
}

/// Resolve the held selection set to yankable ranges; the App layer owns the copy.
fn yank_ranges(session: &mut TuiDocumentSession) -> Vec<std::ops::Range<usize>> {
    let Some(snapshot) = session.try_snapshot() else {
        return Vec::new();
    };
    let ranges = editor::selection_ranges(session.presentation(), &snapshot);
    if ranges.is_empty() {
        return Vec::new();
    }
    session.presentation_mut().clear_selections();
    ranges
}

/// Yank every range to `target` in one gesture; failure is reported and bytes are read once.
fn yank_editor_ranges(app: &mut App, ranges: Vec<std::ops::Range<usize>>, target: YankTarget) {
    yank_editor_ranges_with(
        app,
        ranges,
        target,
        codegg::util::clipboard::copy_to_clipboard,
    );
}

/// Core yank with the clipboard write supplied; `copy` is injected for tests.
fn yank_editor_ranges_with(
    app: &mut App,
    ranges: Vec<std::ops::Range<usize>>,
    target: YankTarget,
    copy: impl FnOnce(&str) -> Result<(), codegg::error::AppError>,
) {
    let Some(session) = app.editor_state.session.as_ref() else {
        return;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return;
    };
    let text = read_range_text(&snapshot, &ranges);
    if text.is_empty() {
        app.editor_state.notice = Some(EditorNotice::Note("Nothing to yank".to_string()));
        return;
    }
    publish_yank(app, target, &text, copy);
}

/// Write register first, mirror to unnamed on a named yank, then clipboard last.
fn publish_yank(
    app: &mut App,
    target: YankTarget,
    text: &str,
    copy: impl FnOnce(&str) -> Result<(), codegg::error::AppError>,
) {
    let bytes = text.len();
    let mut written: Option<RegisterName> = None;
    let mut truncation: Option<(RegisterName, usize, usize)> = None;
    let copies = match target {
        YankTarget::Nothing => return,
        YankTarget::Clipboard => true,
        YankTarget::Unnamed => {
            let outcome = store_register(app, RegisterName::Unnamed, text);
            note_truncation(&mut truncation, RegisterName::Unnamed, outcome);
            written = Some(RegisterName::Unnamed);
            false
        }
        YankTarget::Selected(register) => match register {
            // Blackhole writes nothing: no unnamed mirror, no clipboard.
            RegisterName::Blackhole => return,
            // `/` is a projection of the search line; refuse instead of lying.
            RegisterName::Search => {
                app.editor_state.notice = Some(EditorNotice::Rejected(
                    "the search register is read-only — it holds the last search pattern"
                        .to_string(),
                ));
                return;
            }
            named => {
                let outcome = store_register(app, named, text);
                note_truncation(&mut truncation, named, outcome);
                written = Some(named);
                if named != RegisterName::Unnamed {
                    let mirror = store_register(app, RegisterName::Unnamed, text);
                    note_truncation(&mut truncation, RegisterName::Unnamed, mirror);
                }
                // Every yank also keeps the system clipboard in step.
                true
            }
        },
    };
    let clipboard = if copies {
        copy(text).err().map(|error| error.to_string())
    } else {
        None
    };
    report_yank(app, bytes, written, truncation, clipboard);
}

/// Write one register through the presentation, if a document is attached.
fn store_register(app: &mut App, register: RegisterName, text: &str) -> Option<RegisterWrite> {
    app.editor_state
        .session
        .as_mut()
        .map(|session| session.presentation_mut().write_register(register, text))
}

/// Record a truncation, if the write had one.
fn note_truncation(
    truncation: &mut Option<(RegisterName, usize, usize)>,
    register: RegisterName,
    outcome: Option<RegisterWrite>,
) {
    if let Some(RegisterWrite::Truncated { stored, requested }) = outcome {
        // One disclosure for a truncated named register and its unnamed mirror.
        truncation.get_or_insert((register, stored, requested));
    }
}

/// Record a yank refusal in the editor's notice surface; success needs no echo.
fn report_yank(
    app: &mut App,
    bytes: usize,
    written: Option<RegisterName>,
    truncation: Option<(RegisterName, usize, usize)>,
    clipboard: Option<String>,
) {
    if let Some((register, stored, requested)) = truncation {
        let mut message = format!(
            "{} kept the first {stored} of {requested} bytes",
            register.label()
        );
        if let Some(error) = clipboard {
            message.push_str(&format!("; clipboard unavailable: {error}"));
        }
        app.editor_state.notice = Some(EditorNotice::Rejected(message));
        return;
    }
    if let Some(error) = clipboard {
        let message = match written {
            Some(register) => format!(
                "Copied {bytes} bytes to {}; clipboard unavailable: {error}",
                register.label()
            ),
            None => format!("Clipboard unavailable: {error}"),
        };
        app.editor_state.notice = Some(EditorNotice::Rejected(message));
    }
}

/// Move for an insertion entry and return `EnterInsert` only when the document accepts it;
/// a read-only refusal is reported and stays `Unhandled` for the composer.
fn enter_insert(state: &mut EditorState, command: EditorCommand) -> BufferKey {
    if !editable(state) {
        return BufferKey::Unhandled;
    }
    let Some(session) = state.session.as_ref() else {
        return BufferKey::Unhandled;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return BufferKey::Unhandled;
    };
    let Some(session) = state.session.as_mut() else {
        return BufferKey::Unhandled;
    };
    let presentation = session.presentation_mut();
    let cursor = editor::clamp_offset(&snapshot, presentation.cursor_byte);
    let next = match command {
        EditorCommand::InsertBefore => cursor,
        EditorCommand::InsertAfter => {
            editor::next_char_boundary(&snapshot, cursor).unwrap_or(cursor)
        }
        EditorCommand::InsertLineStart => {
            editor::line_start(&snapshot, editor::cursor_line(&snapshot, cursor)).unwrap_or(0)
        }
        EditorCommand::InsertLineEnd => {
            let line = editor::cursor_line(&snapshot, cursor);
            editor::line_content_end(&snapshot, line).unwrap_or(cursor)
        }
        _ => cursor,
    };
    presentation.cursor_byte = editor::clamp_offset(&snapshot, next);
    // Insert re-places the cursor; a remembered desired column is stale.
    presentation.desired_column = None;
    presentation.mode = EditorMode::Insert;
    BufferKey::EnterInsert
}

/// Open a line (`o`/`O`) through the shared edit funnel, then hand the keyboard to Insert.
/// A read-only refusal is reported and claimed, unlike `enter_insert`'s `Unhandled` fallthrough.
pub(super) fn editor_open_line(state: &mut EditorState, command: EditorCommand) -> BufferKey {
    if !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return BufferKey::Consumed;
    }
    let Some(session) = state.session.as_ref() else {
        return BufferKey::Consumed;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return BufferKey::Consumed;
    };
    let Some(edit) = editor::resolve_edit(&snapshot, session.presentation(), command) else {
        return BufferKey::Consumed;
    };
    if !submit_edit(state, edit) {
        // Controller refused; `submit_edit` already reported why and the keyboard stays put.
        return BufferKey::Consumed;
    }
    // On acceptance return EnterInsert so App and presentation modes agree.
    BufferKey::EnterInsert
}

pub(crate) fn dispatch_editor(app: &mut App) {
    app.open_external_editor();
}

pub(crate) fn dispatch_open_document(app: &mut App, argument: &str) {
    // `/Open <workspace-relative path>`: with no argument the composer keeps the key to type it.
    let path = argument;
    if path.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /open <project-relative path> (e.g. /open src/lib.rs)".to_string()],
        );
    } else {
        crate::commands::editor::open_editor_via_command(app, path);
    }
}

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;
