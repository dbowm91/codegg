//! TUI editor commands.
//!
//! Connects the editor presentation model to the shared
//! `DocumentController`.
//!
//! ## Invariants enforced here
//!
//! - **No second text buffer.** Every text read is a scoped
//!   `try_snapshot()` borrow dropped at the end of the statement. Every
//!   mutation goes through `apply_local`. Nothing here touches the
//!   filesystem: all bytes arrive through the daemon-authorized
//!   `document.v1` surface.
//! - **Undo is frontend-local.** An undo step is the inverse
//!   `TextTransaction` applied through `apply_local` — never a protocol
//!   operation, never a replay of a divergent draft.
//! - **Undo does not survive reconciliation.** History is cleared on
//!   open, reload, resync, reconnect, and close.
//! - **Async work is guarded.** Every controller call is spawned with
//!   `spawn_scoped_registered_tui_task` and carries a `request_id` plus a
//!   `generation`; a completion for a closed or switched document is
//!   discarded rather than applied.
//! - **Project authority is explicit.** The project and workspace ids come
//!   from the active tab's execution context, never from a path or cwd.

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

/// How long the editor waits for typing to pause before re-requesting syntax
/// highlighting.
///
/// Long enough that a fast typist produces one request, not one per
/// keystroke; short enough that the file is never colourless for long.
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
        // Reuse the editor's revision-bound idle schedule: it already arms
        // the event loop when otherwise idle. The completion service routes
        // an active search line to `run_editor_search` instead of requesting
        // Insert-mode completions.
        state.arm_completion_debounce(revision, now + EDITOR_SEARCH_DEBOUNCE);
    } else {
        state.cancel_completion_debounce();
    }
}

/// Issue any due syntax-highlight refresh from the existing render-pump
/// cadence. Search settling is serviced by the same editor idle schedule as
/// Insert-mode completion, so no separate timer or thread-local state exists.
pub(crate) fn service_editor_semantic_refresh(app: &mut App, now: Instant) -> bool {
    let now = Instant::now().max(now);
    if app.editor_state.take_semantic_refresh_due(now) {
        request_editor_semantic_tokens(app);
        true
    } else {
        false
    }
}

/// Whether the editor primary view is active.
pub(crate) fn is_editor_view_active(app: &App) -> bool {
    matches!(app.ui_state.routes.current(), crate::route::Route::Editor)
}

/// Normalize and validate one workspace-relative path for the open command.
///
/// This is a **lexical input check only**. It does no filesystem access and
/// resolves nothing: authoritative containment, `file.read` authorization,
/// and symlink policy all belong to the daemon's `DocumentOpen`, which is
/// the only thing that decides whether a document may be attached. The
/// check exists so an obviously malformed path produces an immediate,
/// specific message instead of a round trip.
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
    // Windows-style drive or UNC prefixes are rejected lexically so the
    // same input is refused on every platform.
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

// ── Open / close ─────────────────────────────────────────────────────────────

fn open_document_as_tab(app: &mut App, path: &str, scope: DocumentScope) -> bool {
    let Some(tab_id) = app.ui_state.files.open_or_focus(path, scope) else {
        app.messages_state
            .toasts
            .warning("Cannot open document: the file tab limit is reached");
        return false;
    };
    // Put the tab on screen; the previous document is parked in its own tab.
    app.activate_center_tab(CenterTabRef::File(tab_id));
    // A tab opened before still holds its attachment, so switching back to
    // it needs no new open.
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

/// Open one document confined to `scope`.
///
/// Navigates to `Route::Editor` and issues exactly one `DocumentOpen`. A
/// partial failure holds no attachment and shows no buffer: the session is
/// only kept when the daemon accepted the document.
///
/// `scope` selects the daemon's authority root. The TUI never resolves a root
/// itself — it names the scope and the daemon decides — so the containment
/// rule for a global agent lives in exactly one place.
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
    // A different document replaces any editable split; reopening the same
    // document returns above and keeps its split alive.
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

    // Switching documents abandons the previous attachment and its undo
    // history, and invalidates any in-flight completion for it.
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
    // Opening a file lands in **Normal**, matching `/terminal`'s viewing mode
    // and every other reader surface: the Helix verbs own the keyboard and
    // the bottom input box still takes typing.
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

/// Open one workspace-relative document in the editor, through the daemon.
///
/// The daemon owns the open, so the TUI sends the
/// `open_document` command and attaches the response. The scope comes from
/// the attached session's canonical binding — the daemon learns the project
/// and the workspace from that binding and never from the frontend's guess.
/// A form the daemon refuses renders the daemon's typed refusal.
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

    // Switching documents abandons the previous attachment and its undo
    // history, and invalidates any in-flight completion for it.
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
    // Opening a file lands in **Normal**, matching `/terminal`'s viewing mode
    // and every other reader surface: the Helix verbs own the keyboard and
    // the bottom input box still takes typing.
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

/// Delete one file confined to `scope`.
///
/// The daemon owns the unlink and its containment; the TUI names a scope and never
/// resolves a root. A missing file is success — the caller's intent already holds.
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

/// Write one new file under `scope` without attaching it to the editor: the
/// daemon's `DocumentCreate` under the same containment, with no replica kept.
/// Completion reuses [`TuiCommand::DocumentDeleted`], whose apply arm is the
/// write-finished fact both writers need; two variants for it would be two channels.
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

/// Move one file from `source_scope` to `target_scope` through the document path.
/// Order is the contract: **create at the target, then delete the source**, so a
/// failed delete reports "both scopes now hold the agent" rather than claiming
/// nothing happened. Content comes from the file the registry named.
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
    // A template document replaces the route's document, so an editable
    // split tied to the replaced document is closed with it.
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

/// Apply a completed `DocumentOpen`; a failure detaches the session entirely,
/// because the editor must never show a partially populated buffer and the
/// controller holds no attachment of its own after a failed open.
pub(crate) fn apply_editor_opened(
    app: &mut App,
    request_id: u64,
    generation: u64,
    error: Option<String>,
    state: DocumentState,
) {
    if app.editor_state.generation != generation {
        // The open belongs to a document that is no longer on screen.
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
        // The open failed, so the keyboard stays where it was: taking it would
        // hand the reader an editor with no document in it.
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
        // The commit message is a daemon-owned buffer: no clipboard seed,
        // no file-tree handoff, no LSP sync and no disk manifest entry.
        app.schedule_manifest_save();
        super::git_panel::after_commit_document_opened(app);
        return;
    }
    apply_pending_editor_presentation(app);
    app.editor_state.locator_suppressed = false;
    app.schedule_manifest_save();
    // D1: the unnamed register is seeded from the system clipboard **once**,
    // at open, so `p` pastes what the reader copied in another application.
    // The seed is here because the App layer owns the clipboard; the buffer
    // never reads it, and the paste path stays synchronous. A second read per
    // paste would put clipboard authority in the buffer.
    seed_register_from_clipboard(app, codegg::util::clipboard::read_from_clipboard());
    // The open succeeded, so the file tree hands the keyboard to the editor
    // and puts it in **Normal** mode.
    //
    // The handoff is here rather than at the request because the request is
    // not the outcome: handing the keyboard to an editor whose document has
    // not attached yet would show the reader an empty buffer.
    super::file_tree::complete_editor_open_handoff(app, true);
    app.editor_state.clear_notice();
    // The grammar/theme sets load off this thread; the first frames paint
    // plain text if the load has not landed, which is the same degradation as
    // a file with no bundled grammar. Kicking it here overlaps it with the
    // diagnostics pull instead of stalling the first highlighted frame.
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

/// Schedule at most one existing snapshot read to settle a Pending interactive
/// open. This is called from the open-completion path, never from rendering.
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
                // The existing diagnostics stream may have answered NotReady
                // before publication settled. Permit one replacement read;
                // never poll or create a second stream.
                app.editor_state.lsp_sync_settlement_diagnostics_retry = Some(generation);
                if !app.editor_state.lsp.diagnostics_loading {
                    app.editor_state.lsp_sync_settlement_diagnostics_retry = None;
                    refresh_editor_diagnostics(app);
                }
            }
        }
    }
    // Failure or a superseded controller read leaves the Pending witness
    // untouched, but the one allowed attempt is complete.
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

/// Pull the authoritative complete diagnostics snapshot. Missing or failed
/// results preserve the last complete display; only Ready replaces it.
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
    // The diagnostics panel takes the centered surface; a completion popup
    // underneath would be stale context, so the explicit gesture wins.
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
            // Install the event receiver before the subscribe request so an
            // update published after its snapshot cannot fall into the gap.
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

/// The one argument an LSP read may carry.
///
/// The protocol's coherence rule is that a read carries a `query` for and
/// only for workspace symbols, and a `new_name` for and only for the rename
/// preview. One enum makes that rule visible at the call site, and it keeps
/// two `Option<String>`s from being swapped for one another — a swap would
/// compile, and the protocol's own `validate()` would catch it, but the
/// editor should not spend a round trip discovering it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EditorLspReadArgument {
    /// No argument: every operation except the ones that take one.
    None,
    /// The workspace-symbols query.
    Query(String),
    /// The proposed identifier, for a rename preview.
    NewName(String),
    /// The bounded viewport window a semantic-token read asks for.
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
    // A read result panel takes the centered surface; see above.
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
        // The editor does not pin a server. The daemon resolves one from the
        // target's extension, and reports an ambiguity instead of guessing.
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

/// Whether a read's outcome belongs in the result panel. An explicit read's
/// answer opens it; an ambient semantic highlight never does.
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
        // A `Ready` with zero tokens is a valid empty highlight; `NotReady`,
        // errors, and wrong-operation payloads carry no semantic truth and
        // clear the presentation instead of masquerading as empty.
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
                        // No snapshot to validate against: fail closed with
                        // no highlight rather than painting unvalidated spans.
                        app.editor_state.lsp.clear_semantic();
                    }
                }
            }
            (Some(_), _) => {
                // Late completion after edit, resync, reconnect, or switch
                // is discarded without painting a different revision.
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
    // A preview that carries a candidate opens the review.
    //
    // The review is the step in front of the apply, and the apply is what
    // these chords now do: `=` and `space r` stopped showing what *would*
    // change and started doing it. A preview with no candidate — a truncated
    // rename, a preview with no edits — stays in the panel, which says why it
    // cannot be applied.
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

/// Ask the language server for this document's semantic tokens.
///
/// The daemon, the protocol, the validation, and the widget's span builder all
/// already existed; nothing ever *asked*. That is the whole reason the
/// editor had no syntax highlighting despite carrying a token renderer and a
/// `token_style` map — the pipeline was complete and unwired.
///
/// Two properties matter and are enforced here rather than at the call sites:
///
/// - It never opens or closes a panel. Highlighting is ambient — it arrives
///   without stealing the surface the user is reading — so a failure leaves
///   the document unhighlighted rather than throwing a modal over it, and a
///   refresh never takes a result or diagnostics panel away from the reader.
/// - It shares `begin_read` with hover/definition, so a refresh waits while
///   a panel is open or a read is in flight instead of starting a second
///   read over the one the reader is looking at. The next edit, scroll, or
///   open asks again once the surface is free.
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

/// Lines one semantic-token read asks for, counted from the viewport top.
///
/// A bounded window rather than the file: it covers the screen and a
/// screenful of scroll, so an ordinary 800-line file is no longer cut at the
/// 1000-token cap before the viewport is reached, and a scroll cannot turn
/// into a full-document read. The response still respects
/// `MAX_LSP_SEMANTIC_TOKENS`.
const SEMANTIC_TOKEN_VIEWPORT_LINES: u32 = 160;

/// The bounded viewport window for the current editor attachment.
///
/// `None` when nothing is attached; the read then stays the legacy full read,
/// which is the small-document path the plan keeps.
fn semantic_token_viewport_range(
    app: &App,
) -> Option<codegg_protocol::lsp::LspSemanticTokenRangeDto> {
    let session = app.editor_state.session.as_ref()?;
    Some(semantic_token_range_for_viewport(
        session.presentation().viewport_line,
    ))
}

/// The bounded window one semantic-token read asks for, from a viewport top.
///
/// Pure so the bound is testable without an editor fixture: the end line is
/// always `SEMANTIC_TOKEN_VIEWPORT_LINES` past the top, saturating rather than
/// wrapping, and never `start == end` (which the DTO would refuse).
fn semantic_token_range_for_viewport(
    viewport_line: usize,
) -> codegg_protocol::lsp::LspSemanticTokenRangeDto {
    let start_line = u32::try_from(viewport_line).unwrap_or(u32::MAX - 1);
    codegg_protocol::lsp::LspSemanticTokenRangeDto {
        start_line,
        end_line: start_line.saturating_add(SEMANTIC_TOKEN_VIEWPORT_LINES),
    }
}

// ── Completion ───────────────────────────────────────────────────────────────
/// Why a completion scope could not be built for an explicit request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompletionScopeError {
    /// No bound session, attachment, snapshot, or read scope.
    Unavailable,
    /// The cursor sits past the bounded position budget on a giant line.
    /// Refused visibly rather than allocating the whole prefix or sending
    /// a truncated/wrong UTF-16 cursor.
    LineTooLong,
}

/// Build the completion scope for an explicit user request.
///
/// The read scope proves session/project/workspace/path binding; the
/// attachment adds the real document identity and daemon revision; the
/// cursor resolves to the UTF-16 position the server will see through a
/// bounded rope-chunk walk, never by materializing a giant line
/// prefix. Returns an error when anything is missing or the line is over
/// budget, leaving the popup closed: a completion request without a bound
/// attachment is a client bug, and an over-budget line is an explicit
/// refusal — neither is ever sent half-formed.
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

/// Service one due editor idle schedule: settle a search line or ask for
/// Insert-mode completion suggestions.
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

/// Start one completion request on explicit user action.
///
/// Opens the popup in its loading state and issues the read through
/// the scoped task seam. A re-trigger supersedes the in-flight request: the
/// state guard drops the older answer on arrival. Nothing here polls,
/// retries, or auto-accepts.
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
    // The epoch travels with the completion so a pre-reset answer
    // can never satisfy a post-reset request, even when scope and request
    // id coincide after a clear, reconnect, or scope ping-pong.
    let epoch = app.editor_state.completion.epoch();
    let tx = app.tui_cmd_tx.clone();
    let tab_id = app.active_tab_id().map(|tab_id| tab_id.to_string());
    // The completion keeps `scope` for the spawn-failure path below; the
    // task gets its own clone.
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

/// Apply one finished completion request.
///
/// Generation-, scope-, and epoch-fenced like the read path: answers for a
/// moved cursor, an old revision, a previous attachment, or a pre-reset
/// epoch are dropped by the state guard rather than displayed. The epoch
/// is what survives a reconnect that leaves generation and scope
/// unchanged: `clear` on reconnect bumps it, so a queued pre-reconnect
/// answer can never satisfy the post-reconnect request.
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

/// Answer one key for the completion popup, if it owns the key.
///
/// Runs inside `handle_editor_key` after the LSP panel and before the F-key
/// match, so popup keys never reach buffer editing or global bindings:
/// - `F8` always starts a request: closed opens the popup, open supersedes
///   the in-flight answer with a fresh one. Dismissal is `Esc`'s job, so a
///   stale or warming state is one key away from a refresh.
/// - With the popup open, `Up`/`Down` (and `j`/`k` in Normal mode, where
///   they are navigation rather than text) move the selection, `Enter`
///   accepts the selected candidate, and `Esc` dismisses.
/// - Any other key dismisses the popup first and falls through, so typing
///   both clears the popup (clear-on-edit) and inserts normally. A
///   keystroke is never both typed and interpreted as popup input.
fn handle_completion_key(app: &mut App, key: KeyEvent) -> bool {
    if key.code == KeyCode::F(8) {
        start_editor_completion(app);
        return true;
    }
    // `Ctrl-x` is Helix's insert-mode completion trigger. It opens the same
    // popup and **stays** in insert mode, so the reader can look at the
    // candidates and keep typing. `F8` remains the normal-mode trigger.
    //
    // Insert mode only: in normal mode `Ctrl-x` is not the editor's to
    // take, and a chord the editor claims in a mode it does not serve is a
    // chord the global handler can no longer reach.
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
        // Accepting a candidate rewrites the text, so it is a normal-mode
        // action. In insert mode `Enter` is a newline — always.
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
        // Helix's completion menu moves the selection with `Tab` and
        // `Shift-Tab`. In insert mode the popup is the reader's window onto
        // the candidates, and `Tab` is the only key that moves the
        // selection without leaving insert mode. In normal mode `Tab` keeps
        // its old meaning and the popup is dismissed.
        KeyCode::Tab if !normal_mode => {
            app.editor_state.completion.select_next();
            true
        }
        KeyCode::BackTab if !normal_mode => {
            app.editor_state.completion.select_previous();
            true
        }
        // Everything else dismisses the popup and is handled by the mode's
        // own table. In insert mode that means the key **types**: a
        // printable is text, and it is never swallowed by a panel.
        _ => {
            app.editor_state.completion.dismiss();
            false
        }
    }
}

/// Accept the selected candidate after re-validating everything.
///
/// The popup is advisory: this re-checks scope, generation, attachment
/// identity, and revision against the CURRENT state, resolves the edit
/// against the CURRENT snapshot, and only then submits the single
/// transaction through the shared edit path — one undo unit on acceptance.
/// Anything stale, mismatched, non-applicable, or unresolvable is refused
/// with a notice and no text, disk, or history change.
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

/// Close the attachment and leave the editor view.
///
/// Leaving happens immediately so the user is not trapped in a route whose
/// attachment is going away; the close itself is a round trip.
pub(crate) fn close_editor(app: &mut App) {
    app.cancel_lsp_diagnostics_stream();
    // The document on screen belongs to a tab, so closing it closes the tab.
    if let Some(id) = app.ui_state.files.active_id().cloned() {
        close_file_tab(app, &id);
        leave_editor_view(app);
        return;
    }
    if app.editor_state.scope == DocumentScope::CommitMessage {
        // A commit-message document with no tab entry still keeps its
        // attachment and undo history when the view closes.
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

/// The no-tab fallback for a provisional close; removal rides the close task.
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
    // The delete must follow the close round trip, or it races the writer lease.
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
            // The commit message is retained with its attachment and undo
            // history rather than closed on the daemon.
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
///
/// Used when the editor has nothing attached, and after a failed open.
fn leave_editor_view(app: &mut App) {
    if !matches!(app.ui_state.routes.current(), crate::route::Route::Editor) {
        return;
    }
    app.close_space_menu();
    if !app.ui_state.routes.back() {
        app.ui_state.routes.navigate_to(crate::route::Route::Home);
    }
    // The route owned Insert while the document had the keyboard. Leaving it
    // set would silently disable every focused side panel on the destination:
    // a panel is consulted only in Normal mode, so "INS" carried over from a
    // closed editor is a panel that looks focused and takes no keys. The
    // composer is the only destination here, and it types regardless of mode.
    app.ui_state.input_mode = crate::input::InputMode::Normal;
    app.editor_state.semantic_refresh_due_at = None;
    app.editor_state.cancel_completion_debounce();
    // The route the pending prefix was armed for is no longer on screen. Left
    // armed, it would answer its second key against whatever buffer is open
    // when the route comes back.
    app.editor_state.disarm_prefix();
    // The count is the same kind of partial gesture, so it goes for the same
    // reason and in the same place.
    clear_count(&mut app.editor_state);
    app.diff_view_state.close_editable();
}

// ── Save / reload / resync ───────────────────────────────────────────────────

/// Save the attached document through the controller.
///
/// A disk conflict is surfaced with the retained draft. never
/// auto-reloads, auto-replays, or auto-discards.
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

/// Resync the replica against the daemon after a transport failure.
///
/// A divergent draft is retained by the controller in a recovery state; the
/// editor surfaces that and never replays or discards it.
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
    // Save, reload, resync, and close all move the text or the binding out
    // from under a popup: clear it at initiation, not at completion.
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
        // A save that completed for a parked document wrote its file, so it
        // still has to make that document permanent.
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
        // A saved agent config must become visible in `/agents` without a
        // second command, or `:wq` would not do what the user asked. This is
        // the daemon-owned refresh every `/reload` already uses.
        if let Some(path) = app.editor_state.path.clone() {
            // Scope-qualified: `build.toml` is a global agent config, while
            // `build.toml` at a workspace path is not. A save that refreshed
            // the registry for the wrong root would be a lie about state.
            if crate::commands::agent_editor::is_agent_config_path(&path, app.editor_state.scope) {
                super::agents::refresh_assets_for_session(
                    app,
                    false,
                    super::agents::AssetRefreshTrigger::Internal,
                );
            }
        }
        // `:wq` closes *after* the write succeeds, never before: closing
        // first would discard the very draft the user asked to keep.
        if app.editor_state.close_after_save {
            app.editor_state.close_after_save = false;
            close_editor(app);
        }
    }
}

/// Apply a completed workspace-file delete.
///
/// A deleted agent config has to disappear from `/agents`, so the daemon
/// refreshes its registry here for the same reason a save does — the user
/// asked for the agent to be gone, and a panel that still lists it is
/// reporting a state that no longer exists.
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
        // Two projections of one registry: the write moves both or the row lies.
        crate::commands::agent_editor::reload_agents_rows(app);
    }
}

pub(crate) fn describe_error(error: &DocumentControllerError) -> String {
    EditorNotice::from_error(error).message()
}

// ── Local edits ──────────────────────────────────────────────────────────────

/// Whether an edit leaves the cursor at the end of the text it inserted.
///
/// This is what makes an edit the **start of a typing run**: the next
/// keystroke continues at the end of the run so far, so a run whose text does
/// not end where the cursor is cannot be continued.
///
/// A deletion or a replacement never qualifies — their ranges are not empty,
/// and a run is one contiguous insertion by construction.
fn typing_run_continues(forward: &codegg_document::TextTransaction, cursor_after: usize) -> bool {
    if forward.edits.len() != 1 {
        return false;
    }
    let edit = &forward.edits[0];
    edit.range.start == edit.range.end && cursor_after == edit.range.start + edit.insert.len()
}

/// Submit one resolved edit through the controller and adopt the result.
///
/// The undo entry is recorded **only** after the controller accepts the
/// transaction, so a rejected edit never leaves a phantom inverse in
/// history. The pre-edit cursor and selection are captured before the
/// apply so undo restores the position the user actually left.
///
/// Returns whether the controller **accepted** the transaction. That is the
/// only honest answer to "did the document take this edit?", and the
/// open-line verbs need it: a mode transition decided on a rejected
/// transaction would leave the editor in Insert mode over an unchanged
/// document, which is a worse state than the one they are repairing.
pub(super) fn submit_edit(state: &mut EditorState, edit: editor::EditorEdit) -> bool {
    let editor::EditorEdit {
        transaction,
        inverse,
        bytes,
        cursor_after,
        stay_insert,
    } = edit;
    // A `/` search's matches are byte offsets into the text that was searched.
    // The moment an edit lands they describe a document that no longer
    // exists, and a match inside the *new* bounds would highlight whatever
    // text happens to sit there now — a search that quietly points at the
    // wrong words is worse than one that is gone. Drop it here, at the single
    // funnel every mutation passes through, rather than at each edit verb.
    //
    // The selection set is captured *before* the controller is asked, for the
    // same reason the cursor is: `u` has to restore the members the reader
    // had, and it can only know them while they are still there.
    let selections_before = state
        .session
        .as_ref()
        .map(|session| session.presentation().selections.clone())
        .unwrap_or_default();
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().cancel_search();
    }
    // The forward transaction is retained for redo; both directions are
    // bounded by the same depth/byte caps.
    let forward = transaction.clone();
    // Where the edit landed, for the highlighter's prefix check. The edits
    // are sorted, so the **first** one starts at a byte above which this
    // transaction changed nothing — which is exactly what makes it a safe
    // seed. It is resolved to a line against the post-edit snapshot below,
    // because an edit that inserts lines above itself moves every later
    // line index.
    let first_edit_byte = transaction.edits.first().map(|edit| edit.range.start);
    let Some(session) = state.session.as_ref() else {
        return false;
    };
    let controller = session.controller();
    let cursor_before = session.presentation().cursor_byte;
    match controller.apply_local(transaction) {
        Ok(_) => {
            // Clamp against the post-edit text, not the pre-edit snapshot.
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
            // An accepted edit invalidates every held selection: the members are
            // byte offsets into text that no longer exists, so leaving them
            // painted would highlight whatever now sits at those offsets.
            // Undo restores them from `selections_before`, which is why
            // clearing here is not losing them.
            presentation.clear_selections();
            // The text moved under the cursor, so any vertical run the reader
            // was in was measured against text that no longer exists. A
            // remembered column would aim the next `j` at an unrelated place
            // with nothing on screen to explain it.
            presentation.desired_column = None;
            if stay_insert {
                // The document took the keyboard, so the editor is in Insert
                // mode from here on. The App's own `input_mode` is set by the
                // `BufferKey::EnterInsert` the caller returns, and the caller
                // returns it **only** when this transaction was accepted — so
                // the two modes agree by construction, not by convention.
                presentation.mode = EditorMode::Insert;
            }
            // A typing burst is **one** undo step, not one per keystroke.
            // An insert session accumulates the edits and hands them over
            // as a single entry; the edit that does not fit the run — a
            // deletion, a replacement, an insertion anywhere but the end of
            // the run — ends the session and is pushed on its own.
            //
            // An edit only **starts** a run when the cursor ends where the
            // text it inserted ends: the next keystroke continues at the end
            // of the run so far, so a run whose text does not end where the
            // cursor is cannot be continued.
            //
            // The open-line verbs are why this is a separate check. `o`
            // inserts its newline at the **end** of the opened line and
            // leaves the cursor at its **start**, so the text the reader
            // types goes in before the newline. A run is one contiguous
            // insertion by construction, so the open-line edit is not part of
            // a run: it is its own undo step, and the typing that follows
            // opens the run.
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
                // The session owns this edit now; it is committed later.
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
            // Spans are bound to a revision this edit has moved past, so
            // they cannot paint any more. Re-asking is deferred to the pump's
            // quiet period instead of happening per keystroke.
            state.lsp.clear_semantic();
            state.arm_semantic_refresh(std::time::Instant::now() + SEMANTIC_REFRESH_QUIET_PERIOD);
            // Any local edit — including a completion accept — invalidates
            // the popup and its pending request: the text moved on.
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
            // A destructive phase in flight and a full queue are both
            // expected conditions. Neither disturbs the local text nor the
            // history, and the editor never retries internally.
            state.set_notice(EditorNotice::from_error(&error));
            false
        }
    }
}

/// Whether the editor may accept a local edit right now.
pub(super) fn editable(state: &EditorState) -> bool {
    state.is_open() && !state.is_busy() && state.is_writer() && !state.status.blocks_edits()
}

/// Delete `ranges` as one transaction, through the one edit funnel.
///
/// Returns whether the controller **accepted** the delete. `stay_insert` is the
/// change gesture's half of the promise: it asks `submit_edit` to move to Insert
/// mode, and that happens only inside the accepted branch — so a rejected
/// transaction cannot leave Insert mode over text that survived. The refused
/// range set answers `false` for the same reason: a caller that enters a mode on
/// an edit that did not land is in exactly the state this forbids.
///
/// `yank` is where the deleted bytes go: `d`/`c` report
/// [`YankTarget::Unnamed`], and `Alt-d`/`Alt-c` and the blackhole report
/// [`YankTarget::Nothing`]. The bytes are read **before** the delete — after it
/// they no longer exist — and written **after** the submission is accepted, so
/// a refused delete writes no register. the promise survives: no arm here
/// reaches the system clipboard, whatever the target says.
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
                // **After** the submission: `submit_edit` clears the notice on
                // success, so a truncation disclosure set before it would be
                // erased by the very edit it describes.
                store_in_unnamed(state, &yanked);
            }
            accepted
        }
        editor::RangeSetEdit::Empty => false,
        // Refused, not truncated. A partial multi-cursor delete is exactly the
        // state neither `u` nor redo can describe, so the notice names the
        // limit the reader hit.
        editor::RangeSetEdit::TooMany(count) => {
            state.set_notice(EditorNotice::Rejected(format!(
                "too many selections to delete at once: {count} (limit {max})",
                max = codegg_protocol::document::MAX_DOCUMENT_EDITS
            )));
            false
        }
    }
}

/// The bytes `ranges` cover, concatenated in the order given.
///
/// One read for every yank and every register-writing delete, so the two cannot
/// disagree about what "the selection's text" means. An unreadable member is
/// skipped rather than losing the whole verb: the alternative is a yank that
/// produces nothing for a selection the reader can plainly see highlighted.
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

/// Put `text` in the unnamed register and disclose a truncated write.
///
/// The unnamed register is what a bare `p` reads, so a delete that writes it is
/// the gesture that makes `d` then `p` move text without the clipboard. A write
/// past [`MAX_REGISTER_BYTES`] is reported: a paste from a truncated register
/// still pastes, and the reader must have been told at write time that it was
/// cut.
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
    // Read out and cleared in the same step, so the disclosure can only ever
    // describe the keystroke that just happened. Left in the presentation it
    // would be overwritten by the next `j` while the notice kept describing a
    // `]p` the reader never sent.
    lift_motion_notes(state);
    // `gg` walks through here as `BufferStart`. Only a named destination
    // records, and only when it moved — see `editor::is_named_destination`.
    if editor::is_named_destination(command) {
        note_jumplist_jump(state, before);
    }
}

/// Move a motion's disclosure from the presentation into the notice.
///
/// One function for every motion entry point, because a motion reaches the
/// presentation by either of two routes — [`editor_motion`] for a bare
/// `j`/`k`/`h`/`l` and a leaf, [`helix_motion`] for `Alt-.` and the page
/// keys — and a clear that only happened on one of them let a refusal outlive
/// its keystroke: `]p` at the last paragraph, then `h`, left "no next
/// paragraph" on screen beside a cursor that had since moved left.
///
/// The paragraph and the bracket notes are read **together**, because only one
/// motion can have run: a keystroke is either a `]p` or an `m m`, never
/// both, so at most one of the two notes is ever set. Reading them in one
/// place is what keeps that true — two separate lifts would let the second
/// clear the first's words.
///
/// Set **or** clear, so a motion with nothing to say takes the previous
/// motion's words down. That is safe because no motion path sets a notice
/// except this one; the read-only refusals belong to the *edit* funnels, which
/// never come through here.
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

/// Apply one verb that acts **on the held selection**.
///
/// Same gate, same snapshot, same funnel as [`editor_editing_command`] — and
/// one difference that is the whole reason this exists: a verb that resolved
/// its target *from* the selection invalidates it. The selection is dropped
/// by [`submit_edit`] once the edit lands, for **every** verb rather than for
/// these five, because a stale selection is a highlight painted over text that
/// is no longer there — and `u` puts the set back, so dropping it is not
/// losing it.
///
/// Keeping that rule in the funnel rather than in each verb is what stops `r`,
/// `R`, `~`, `p`, and `P` from drifting into "some of them clear it".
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

/// Read the clipboard and run one clipboard-backed verb.
///
/// The `space` family's entry point, and deliberately not register-aware:
/// `space p`, `space P` and `space R` mean the system clipboard whatever `"`
/// selected, which is what keeps cross-application paste predictable.
fn run_clipboard_verb(app: &mut App, verb: ClipboardVerb) {
    apply_clipboard_text(app, verb, codegg::util::clipboard::read_from_clipboard());
}

/// The core of a clipboard verb, with the read already performed.
///
/// `read` is `None` when the system refused. Taking it as a parameter is what
/// makes all three outcomes reachable in a test: `codegg::util::clipboard` has
/// no seam, so the only way to exercise "the clipboard refused" without a
/// test writing to — and stealing — the developer's real clipboard is to not
/// call it.
///
/// Three failures are possible here and each is reported separately, because
/// a `p` that silently does nothing is indistinguishable from a keypress that
/// was never delivered:
///
/// - a **read-only or busy buffer** — refused before the clipboard is even
///   consulted, with the same notice every other edit verb reports;
/// - a **clipboard read failure** (`None`) — the system refused, which is not
///   the same as an empty clipboard;
/// - an **empty clipboard** (`Some("")`) — a successful read of nothing.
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

/// Run one paste verb against the selected register's bytes.
///
/// The read is a **borrow** of the register store (or of the search line, for
/// `/`), cloned once into the edit because the presentation is borrowed again
/// by the verb. A refusal is reported with the reason the register gave — a
/// blackhole `"_p`, an empty slot, a `/` with no accepted search — rather than
/// inserting nothing silently, which is the one outcome a reader cannot tell
/// from a dropped keystroke.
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

/// The edit itself, shared by both paste sources.
///
/// One funnel, so a register paste inherits the read-only gate, the undo
/// entry, the selection-clearing rule and the transaction shape from the
/// clipboard paste — it is the same verb with different bytes.
fn apply_paste_text(app: &mut App, verb: ClipboardVerb, text: &str) {
    editor_editing_verb(&mut app.editor_state, |snapshot, presentation| {
        verb.build(snapshot, presentation, text)
    });
}

/// D1's seed: the unnamed register takes the clipboard's contents at open.
///
/// `read` is a parameter for the same reason `apply_clipboard_text`'s is: a
/// test that seeded the *real* clipboard would steal the developer's. The
/// production call site is `apply_editor_opened`, which is the only place a
/// document becomes current and therefore the only place a seed can be *the*
/// seed rather than a second one.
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
    /// Back — Helix's `earlier`.
    Earlier,
    /// Forward — Helix's `later`.
    Later,
}

/// Which of the history's two axes a traversal moves along.
///
/// They answer different questions, and the four gestures keep them apart:
/// `u`/`U` walk the **branch** — a parent, or the child last walked from here —
/// while `Alt-u`/`Alt-U` walk **creation order**, the node made before or after
/// this one, wherever in the tree it sits. The reporting rule rides on the axis
/// because it rides on the binding. Collapsing both into one silent-or-not flag
/// is how two axes become one indistinguishable movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryWalk {
    /// Parent / last-visited child — `u` and `U`.
    Branch,
    /// The neighbouring node in creation order — `Alt-u` and `Alt-U`.
    CreationOrder,
}

impl HistoryWalk {
    /// Whether this axis reports its boundary instead of failing silently.
    fn reports(self) -> bool {
        matches!(self, Self::CreationOrder)
    }
}

/// What a reporting gesture says when its walk has nowhere to go.
///
/// Two axes, two questions — "is there another node in time?" and "is there a
/// parent?" — so two sentences; one for both would teach that they are the
/// same movement. Only the creation-order sentences reach a key today: the
/// branch gestures are silent by convention, as `docs/tui.md` records.
fn history_boundary(step: HistoryStep, walk: HistoryWalk) -> &'static str {
    match (walk, step) {
        (HistoryWalk::CreationOrder, HistoryStep::Earlier) => "no earlier state",
        (HistoryWalk::CreationOrder, HistoryStep::Later) => "no later state",
        (HistoryWalk::Branch, HistoryStep::Earlier) => "no parent state",
        (HistoryWalk::Branch, HistoryStep::Later) => "no branch state",
    }
}

/// Move the history cursor one step, and the document with it.
///
/// The one traversal both axes run through. The step resolves to a **target
/// node**; [`editor::history_edges`] resolves the edges between the cursor and
/// that target — one for a branch step, a path over the fork for a time step —
/// and every edge's transaction goes through the one apply path this file has:
/// `controller.apply_local`.
///
/// The cursor moves **only after** the text does. A first edge that is refused
/// leaves the document, the history and the cursor exactly where they were: a
/// cursor that moved without a matching change of text would leave the history
/// describing a document that does not exist. A longer path refused part-way
/// leaves the cursor on the node the text actually reached.
///
/// Undo during a destructive phase fails exactly like any other edit: the
/// controller returns `LifecycleBusy`, the entry stays in history, and no
/// transaction is queued for a phase that will refuse it.
fn traverse_history(state: &mut EditorState, step: HistoryStep, walk: HistoryWalk) {
    // A typing burst that has not been closed is one undo step, so the
    // session is committed before the history is read. Otherwise the
    // reader's own typing would be invisible to the `u` they just pressed:
    // the burst would still be sitting in the session, and the `u` would
    // reach past it to whatever came before.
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
        // The boundary. Nothing moved and nothing changed, so the only thing
        // left to do is say so — when this gesture says so.
        if walk.reports() {
            let message = history_boundary(step, walk);
            state.set_notice(EditorNotice::Note(message.to_string()));
        }
        return;
    }
    // Undo and redo are edits too: the highlighter has to be told where this
    // one landed, or the next frame re-reads the whole scanned prefix to
    // discover a change it could have been pointed at. The seed is resolved
    // against the post-edit snapshot for the same reason `submit_edit`
    // resolves it there. A path over the fork lands several transactions, so
    // the seed is the earliest byte any of them touched — starting too late
    // would leave a change above the seed unscanned.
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
        // The first edge was refused: nothing moved, so nothing is recorded.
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
    // The cursor moves now, after the applies have been accepted. It names the
    // node the text actually reached: the last edge that landed.
    let landed = edges[applied - 1].lands_on;
    match walk {
        // The branch walk records the child it left as the one this node last
        // stood at, which is what makes the next `U` deterministic instead of
        // arbitrary. The edge and the cursor move are one step here.
        HistoryWalk::Branch => {
            let moved = match step {
                HistoryStep::Earlier => editor::move_history_cursor_back(presentation),
                HistoryStep::Later => editor::move_history_cursor_forward(presentation),
            };
            debug_assert!(moved, "the edge was resolved from this cursor");
        }
        // A time jump lands on the node it named. It is not a branch entry, so
        // it records nothing: the reader asked where they were in time, not
        // which child of this node they came from.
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
    // A path refused part-way still moved the text, so its refusal is what the
    // row says; a path that completed clears the row as every edit does.
    match refusal {
        Some(error) => state.set_notice(EditorNotice::from_error(&error)),
        None => state.clear_notice(),
    }
}

/// Undo the newest local edit by submitting its inverse transaction.
///
/// Walks the **branch**: the cursor moves to the parent of the node it names.
/// Silent at the boundary: `u` at the beginning of the history does nothing,
/// exactly as it always has.
pub(crate) fn editor_undo(state: &mut EditorState) {
    traverse_history(state, HistoryStep::Earlier, HistoryWalk::Branch);
}

/// Redo the newest undone local edit by re-submitting its forward
/// transaction.
///
/// Walks the **branch**: the cursor moves to the child it last walked from
/// here, so a node with two children still has one defined redo target.
/// Silent at the boundary, for the same reason [`editor_undo`] is.
pub(crate) fn editor_redo(state: &mut EditorState) {
    traverse_history(state, HistoryStep::Later, HistoryWalk::Branch);
}

/// Helix's `earlier` — step one node back in **creation order**.
///
/// Time, not structure: the node made before this one may sit on another
/// branch, so the movement climbs to the fork and descends that branch, one
/// transaction per edge. The explicit history gesture, so it **reports** its
/// boundary — "no earlier state" — rather than doing nothing silently. That is
/// a CodeGG convention rather than a Helix behaviour, and it is recorded as
/// one.
pub(crate) fn editor_history_earlier(state: &mut EditorState) {
    traverse_history(state, HistoryStep::Earlier, HistoryWalk::CreationOrder);
}

/// Helix's `later` — step one node forward in **creation order**.
///
/// The explicit history gesture, so it **reports** its boundary — "no later
/// state".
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

/// Delete from the cursor back to the start of its line in insert mode.
///
/// Helix's `kill_to_line_start`, the insert-mode `Ctrl-u`.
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

/// Delete the word before the cursor in insert mode, stopping at the line
/// boundary.
///
/// Helix's `delete_word_backward`, the insert-mode `Ctrl-w` and
/// `Alt-Backspace`. The line boundary is a hard stop: a `Ctrl-w` in column
/// zero deletes nothing rather than reaching into the line above.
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

/// Delete the word after the cursor in insert mode, stopping at the line
/// boundary.
///
/// Helix's `delete_word_forward`, the insert-mode `Alt-d` and
/// `Alt-Delete`.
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

// ── Mode ─────────────────────────────────────────────────────────────────────

/// Return the keyboard to the Helix verbs and the bottom input box.
///
/// Also closes a held selection, because leaving Insert with text selected
/// and then typing into the *composer* is the one combination where the
/// highlighted region and the place the text will land disagree.
pub(crate) fn enter_editor_normal(app: &mut App) {
    app.ui_state.input_mode = crate::input::InputMode::Normal;
    leave_insert_mode(&mut app.editor_state);
}

/// Leave select mode while keeping its held selection visible.
///
/// `Esc` is a **mode** step rather than an exit — the document stays open,
/// and a later Normal-mode movement is what collapses the selection.
pub(crate) fn leave_editor_select(app: &mut App) {
    if let Some(session) = app.editor_state.session.as_mut() {
        session.presentation_mut().mode = EditorMode::Normal;
    }
}

/// Leave insert mode: back to the Helix verbs, with the typing burst
/// committed as one undo step.
///
/// Split out of [`enter_editor_normal`] so the state-level path has one
/// name for "insert mode ended". The App version also moves the *keyboard*
/// out of insert mode; this one moves the *model*, and the two are the
/// same step seen from the two sides.
pub(crate) fn leave_insert_mode(state: &mut EditorState) {
    state.cancel_completion_debounce();
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.mode = EditorMode::Normal;
        presentation.clear_selections();
        // Leaving insert mode closes the typing burst, and a closed burst is
        // one undo step. Helix commits its undo checkpoint here, for the
        // same reason: the reader's `u` after leaving insert mode is
        // expected to take back the whole burst, not its last keystroke.
        editor::commit_insert_session(presentation);
    }
}

// ── Key handling ─────────────────────────────────────────────────────────────

/// Handle one key for the editor route.
///
/// Returns `true` when the key was consumed. The composer keeps every key
/// the editor does not claim, so session composition is unaffected while
/// the editor is open and unfocused.
/// Handle one key while the file tree holds focus.
///
/// Returns `true` only for keys the tree owns. Everything else returns
/// `false` so it falls through to the editor and composer unchanged — the
/// non-modal contract depends on this being a strict subset.
/// The file tree's own keymap, when the tree holds the keyboard.
///
/// The chords live in [`super::file_tree::handle_panel_key`] rather than here,
/// because the tree's verbs are the tree's: the peek motion, the insert-mode
/// filter, and the page verbs all change the *panel's* state, and a list of
/// them here would be a second copy of the panel's grammar.
fn handle_file_tree_key(app: &mut App, key: KeyEvent) -> bool {
    super::file_tree::handle_panel_key(app, key)
}

/// Handle one key for the editor route.
///
/// The recorder's **one capture point**. The key is dispatched first and
/// recorded after, so a replayed key is not recorded (a replay that recorded
/// itself would grow the log on every press) and a key the buffer refused is
/// still recorded (the reader pressed it, and the replay owes them the same
/// refusal). The wrapper is what makes that structural: every return path of
/// [`dispatch_editor_key`] passes here, so a new early return cannot skip the
/// capture.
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
    // A scroll moves the viewport the semantic-token range covers, so it
    // re-asks on the same quiet period an edit uses. Arming replaces the
    // deadline, so a scroll burst is one request.
    if viewport_before != current_viewport_line(app) {
        app.editor_state
            .arm_semantic_refresh(std::time::Instant::now() + SEMANTIC_REFRESH_QUIET_PERIOD);
    }
    if let (Some(before), Some(after)) = (revision_before, current_local_editor_revision(app)) {
        if before != after {
            // Every newer document edit supersedes the prior idle schedule. A
            // cursor position outside the bounded completion walk is a refusal,
            // not a schedule waiting to fail later.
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
    // The global profile is the source of truth: a document opened or restored
    // after `/vim` (or a config that started with `vim_mode = true`) follows
    // the active profile on its next key instead of falling back to Helix.
    app.editor_state.vim_mode = app.ui_state.vim_mode;
    // The tree pane claims keys only while it is focused, and only
    // the ones it owns. Anything else falls through, so a focused tree never
    // silently swallows composer or editor input.
    //
    // A count belongs to the buffer's keyboard, so a tree that owns the keys
    // has no gesture for one to complete: `3`, `Ctrl+T` must not leave a count
    // for the `j` that comes back to the document.
    if app.ui_state.tree_focused {
        clear_count(&mut app.editor_state);
        // An inline name field owns every tree key: a space typed into a name
        // is text, never the menu toggle, and the field's own handler routes
        // printable characters, Backspace, Enter and Esc.
        if app.file_tree_state.inline_edit.is_some() {
            return handle_file_tree_key(app, key);
        }
        // The files menu's own submenu keys and leaves run before the generic
        // close/pass-through logic; any other key returns `false` and keeps
        // the existing close-then-tree behaviour.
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
    // Space toggles the shared menu closed on the editor route, the same way
    // it toggles open. The prefix machine is disarmed with the menu so the
    // next key is an ordinary buffer key rather than a menu leaf.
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
    // Ctrl-T toggles the pane from anywhere in the editor, focused or not.
    if key.code == KeyCode::Char('t') && key.modifiers == KeyModifiers::CONTROL {
        super::file_tree::toggle_tree(app);
        return true;
    }
    // Esc is modal *within* the route, and the popup and the LSP result panel
    // outrank the mode step: while either is showing, Esc dismisses it and
    // nothing else happens. Answering the route first left Esc unable to
    // close a completion popup, which is the one dismissal the popup
    // documents as side-effect-free.
    //
    // The jumplist picker is ahead of both: it is the overlay the reader
    // opened last, and `Esc` must undo the most recent thing they asked for.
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
    // `Esc` is a *mode* step on this route, never an exit: Insert leaves to
    // Normal, and Normal says what closes it (`:q`).
    //
    // Answered ahead of every other editor key because it is modal over them:
    // in Normal the `:` command line is closed first, and in Insert a document
    // that is about to be typed into must not also be one keystroke from gone.
    if key.code == KeyCode::Esc {
        // `Esc` is the route's "undo the partial thing I am doing" key, and a
        // count is a partial thing: `3`, `Esc`, `j` moves one line.
        clear_count(&mut app.editor_state);
        // The two modal input lines close before the route steps mode, so
        // `Esc` always undoes the most recent thing the user asked for.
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
        // The palette closes before anything else, for the same reason the
        // two modal input lines do: `Esc` undoes the most recent thing the
        // user asked for, and the palette is a thing they asked for.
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
            // Select mode is a *verb* mode. `Esc` leaves it but keeps the held
            // highlight; the next Normal-mode movement collapses it.
            leave_editor_select(app);
        }
        return true;
    }
    // No document, no buffer verbs. Everything falls through to the composer
    // so browsing the tree before choosing a file still types normally.
    if !app.editor_state.is_open() {
        return false;
    }
    // With the editor on screen it has taken the place of the main
    // buffer, so the directional pane gestures stay available here — `Shift+L`
    // into the column, `Shift+H` back — and they are answered *before* the
    // buffer keymap, which would otherwise read `L`/`H` as an unknown
    // normal-mode verb. Normal mode only: in Insert those letters are
    // document text.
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
        // F9 toggles a daemon-stored breakpoint on the cursor line in Normal
        // mode. In Insert mode it keeps its original meaning: refresh syntax
        // highlighting, an explicit retry for a server that answered
        // `NotReady` while booting.
        //
        // F9, not F8: F8 is the completion trigger, and a highlight refresh
        // silently stealing it would make `:complete`-less invocation open a
        // popup instead. F2-F8 are already diagnostics/hover/def/refs/symbols/
        // workspace-symbols/completion, so F9 is the next free key.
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
    // Lifecycle round trips stay on the App layer, so the buffer handler
    // reports the request instead of performing it.
    //
    // Drained here, on the very next statement after the buffer handler
    // returns. A prefix leaf can therefore never leave an LSP request parked:
    // either this runs in the same keypress, or the scope change that reset
    // the editor's LSP state already discarded it.
    let consumed = match editor_buffer_key(&mut app.editor_state, app.ui_state.input_mode, key) {
        BufferKey::Consumed => true,
        // Normal mode deliberately returns `false` for a key it does not own.
        // That is what hands typing to the bottom input box while the buffer
        // keeps its Helix verbs: the editor claims navigation and editing, and
        // everything it does not recognise stays a composer keystroke.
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
            // The App layer owns the controller, so the buffer's reported
            // ranges are submitted here — and a refusal is already reported by
            // the funnel, so there is nothing to add.
            submit_range_delete(&mut app.editor_state, ranges, false, yank);
            true
        }
        // The change gesture, in the only order that is correct: the delete
        // lands first, and the keyboard moves **only** when the document took
        // it. `submit_edit` sets the presentation's mode inside its accepted
        // branch, so the App's `input_mode` has to move on the same answer —
        // two modes that disagree would route Insert-mode keys to the Normal
        // table (or the reverse) with nothing on screen to explain it.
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
        // The bytes are read here, once, at the layer that owns them: the
        // register the bare verbs named. The `space` family reaches the
        // clipboard through its own effect, not through this variant.
        BufferKey::Paste { verb, register } => {
            apply_register_text(app, verb, register);
            true
        }
        // The document took the keyboard: adopt Insert mode so the badge, the
        // cursor style, and the key routing all agree.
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
        // An LSP read is the App layer's, because the core client is. The
        // buffer named the operation; the App issues the request.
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

// ── The recorder's capture and replay ────────────────────────────────────────

/// Record one dispatched key, if it belongs to an insert gesture.
///
/// **After dispatch**, deliberately: see [`handle_editor_key`]. The capture
/// opens on the key that enters Insert (`i`, `a`, `o`, `c`, …) and closes on
/// the `Esc` that leaves it, so the gesture `.` repeats is the whole thing the
/// reader did — the entry key included, which is why `o` replays its newline.
///
/// The closing `Esc` is **not** recorded: it is the end of the gesture rather
/// than part of it, and an `Esc` left in the log would be read as a replay
/// interrupt.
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
        // `Esc` ended the gesture; anything else that took the keyboard away
        // (leaving the route, the tree, a document switch) abandoned it, and
        // an abandoned gesture must not become `.`'s next repeat.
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

/// Repeat the last insert gesture at the cursor. `.`'s whole body.
///
/// Nothing recorded is a no-op that reports nothing: the chord is claimed
/// unconditionally so it cannot reach the composer, and a reader who has not
/// inserted anything yet is told nothing rather than told off.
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

/// The one replay driver: `.` and, when D1 resolves to bind them, macros.
///
/// Feeds each key back through [`handle_editor_key`], so a replay produces the
/// effect, the notice and the **refusal** the same key pressed by the reader
/// would. Three properties are load-bearing:
///
/// - **It cannot record.** The recorder's `replaying` flag makes the capture
///   point skip every key of the replay, so a replay never adds to the log it
///   is reading.
/// - **It cannot nest.** [`KeyRecorder::begin_replay`] refuses a second
///   replay, so a log holding `.` could not recurse however it was written.
/// - **It is interruptible between keys.** An `Esc` in the log stops the
///   replay *before* it is dispatched; a key already dispatched completes, so
///   an interrupt never lands in the middle of an edit. Nothing is rolled
///   back: the keys before the interrupt are applied and are their own
///   history, exactly as they were when the reader typed them.
fn replay_recorded_keys(app: &mut App, keys: &[RecordedKey]) {
    if !begin_replay(app) {
        app.editor_state
            .set_notice(EditorNotice::Note(editor::REPLAY_IN_PROGRESS.to_string()));
        return;
    }
    // An insert gesture is edits through the same funnel as the keys that made
    // it, so a document that refuses edits refuses the whole repeat — instead
    // of running the log's Insert-mode *text* through Normal mode's verbs,
    // where `b` is a motion rather than a letter.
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
            // The insert gesture's own trailing `Esc` is never recorded, so an
            // `Esc` here can only be the reader stopping the replay.
            interrupt_replay(app);
            break;
        }
        handle_editor_key(app, recorded.event());
    }
    // An insert gesture ends where `Esc` would have left it: back to Normal,
    // with the replayed typing committed as the one undo step the gesture it
    // repeats produced.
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

/// Move the cursor one diagnostic along, in the direction the bracket said.
///
/// The selection index is the cursor through the list, and the jump itself is
/// [`jump_to_selected_diagnostic`]'s — the same code F2's panel selection uses.
/// Stepping past either end wraps, because a list you can walk off the end of
/// is a list that silently stops working at the last file; wrapping is also
/// what Helix does. With no diagnostics loaded it says so rather than doing
/// nothing, for the same reason an unbound leaf explains itself.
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
        // `selected_index` is a usize, so `0 - 1` is a debug panic and a
        // silent wrap to usize::MAX in release. The wrapping arithmetic is
        // done here instead.
        EditorDiagnosticStep::Backward => (app.editor_state.lsp.selected_index + count - 1) % count,
    };
    app.editor_state.lsp.selected_index = next;
    jump_to_selected_diagnostic(&mut app.editor_state);
}

/// Run the editor effect one Helix leaf named.
///
/// The App layer owns the core client, the task registry and the toasts, which
/// is exactly why the prefix resolver stops at naming the effect. Every arm
/// reports something: a leaf that neither answers nor explains would be the
/// silent no-op this dispatch must not produce.
fn run_editor_pending_effect(app: &mut App, effect: EditorPendingEffect) {
    match effect {
        EditorPendingEffect::Read(LspReadOperation::WorkspaceSymbols) => {
            // A workspace-symbol read is defined by its query, and there is no
            // picker to supply one. The token under the cursor is what F7
            // already uses, and it is the only query a keypress can carry.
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

/// The **primary** member's range — what `space Y` copies.
///
/// `None` when there is no member to copy, which is the same "nothing to
/// yank" answer `space y` gives for an empty selection.
fn primary_yank_range(session: &TuiDocumentSession) -> Option<std::ops::Range<usize>> {
    let snapshot = session.try_snapshot()?;
    editor::selection_range(session.presentation(), &snapshot)
}

/// Yank **only** the primary member of the selection set to the clipboard.
///
/// `space y` yanks every member; `space Y` is Helix's *main* selection — the
/// distinguished member alone. The two differ only when the set has more than
/// one member, which is exactly the case where guessing wrong is expensive:
/// pasting the whole set into a place that wanted one member.
///
/// The selection is cleared exactly as `space y` clears it, and only when
/// something was actually copied: a yank that dropped the selection and
/// copied nothing would leave the reader with neither the text nor the
/// highlight.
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
    // An empty range list is the same "Nothing to yank" report `space y`
    // gives, so the message lives in one place.
    yank_editor_ranges(app, ranges, YankTarget::Clipboard);
}

/// Open the workspace file browser from the editor.
///
/// The browser is daemon-owned: the listing is resolved from
/// the active tab's canonical project/workspace binding and the TUI never
/// walks its own filesystem. So the picker needs that binding, and says so
/// when there is none — a browser that opens empty is a key that appears to
/// do nothing, which is the failure mode in a new costume.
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

/// Open the editor's **command palette** — a centred box with a filter
/// bar, the way Helix's is.
///
/// The rows are [`EditorCommandName::ALL`], filtered as you type. It is
/// deliberately **not** the global `?` help dialog: bare `?` still opens the
/// help; `space ?` is the editor's list of what it can do.
fn open_editor_command_palette(app: &mut App) {
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    session.presentation_mut().command_palette = Some(EditorCommandPalette::default());
}

// ── The jumplist ───────────────────────────────────────────────────────────

/// The cursor's offset, read **before** a jump moves it.
///
/// Every push site takes this first and reports it after the move, because an
/// entry that recorded where the jump landed could not take the reader back.
fn jump_start(state: &EditorState) -> Option<usize> {
    state
        .session
        .as_ref()
        .map(|session| session.presentation().cursor_byte)
}

/// Record where a named jump started, and disclose a prune.
///
/// The push **rule** lives in [`editor::record_jumplist_jump`], so this only
/// supplies the attachment identity and turns the dropped-oldest outcome into
/// the disclosure the bound owes the reader.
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

/// Open the **jumplist picker** from `space j`.
///
/// Refused with a reason when nothing has been recorded: an empty picker is a
/// key that appears to do nothing, which is the failure mode. The reason
/// names the gestures that fill it, so the key is not a dead end either.
fn open_editor_jumplist_picker(app: &mut App) {
    let empty = {
        let Some(session) = app.editor_state.session.as_mut() else {
            return;
        };
        let presentation = session.presentation_mut();
        // The palette is the editor's modal box, so opening the picker
        // closes it rather than stacking two over the text.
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

/// The picker's own keys, while it is open.
///
/// Modal over the buffer for the same reason the LSP panel is: `j`/`k` walk
/// the rows, `Enter` jumps, `Esc` closes. In Insert a character is text, so
/// nothing here claims one — the picker cannot open from Insert, and a
/// reader who somehow is there keeps typing.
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

/// Jump to the picker's highlighted entry, or say why it cannot be honoured.
///
/// A jump is a **cursor move**: this reads the entry, checks it against the
/// text attached now, and moves. It writes nothing, asks the daemon for
/// nothing, and adds no gate — an entry that cannot be honoured is refused
/// with the reason rather than clamped to a nearby position.
///
/// A refusal leaves the picker **open**: a stale row is one row of a list,
/// and dismissing the list because one entry aged out would make the reader
/// reopen it to pick another.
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

/// Open the **rename prompt** — the `:` line, pre-filled with the rename
/// command and waiting for the new name.
///
/// The `:` command line is the established mechanism for an argument, not a
/// new input mode: the three regex verbs opened it already filled in, and
/// this is the same gesture with a different argument. The line the reader
/// sees is the one they could have typed by hand, the name has somewhere to
/// live, and `Esc` already knows how to abort.
///
/// The preview itself is a **read** — the request is issued when the line is
/// submitted, and only then, because it needs a name the reader has not
/// typed yet.
fn open_editor_rename_prompt(app: &mut App) {
    let Some(session) = app.editor_state.session.as_mut() else {
        return;
    };
    session.presentation_mut().open_command_line(&format!(
        "{} ",
        editor::EditorCommandName::RenamePreview.spec()
    ));
}

/// Move the cursor to `line`, counted from one.
///
/// The jump drops any held selection and re-anchors the view, because a jump
/// is a discontinuity rather than a step along a column — the same rule the
/// `/` search and the LSP jumps follow, so all three land the same way.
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

/// Execute one parsed `:` command.
///
/// The App layer owns every lifecycle round trip and route change, so the
/// buffer handler reports the command and this is the single place a `:` can
/// turn into an effect. `:w`/`:wq` share the save path, which is what makes
/// "save and the new agent appears" a single operation rather than two.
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
            // The refusal must actually *prevent* the close; warning and
            // closing anyway would discard the draft the warning exists to
            // protect, which is the worst of both.
            if !refuse_quit_with_unsaved_draft(app) {
                close_editor(app);
            }
        }
        EditorCommandName::WriteQuit => {
            if app.editor_state.scope == DocumentScope::CommitMessage {
                // The commit message is never written to disk; `:wq` closes
                // the view and keeps the buffer with the panel.
                close_editor(app);
                return;
            }
            // Defer the close to the save completion: closing here would
            // detach the controller and discard the unsaved draft.
            app.editor_state.close_after_save = true;
            save_editor(app);
        }
        EditorCommandName::ForceQuit => close_editor(app),
        EditorCommandName::Reload => reload_editor(app),
        EditorCommandName::New => {
            // `:new` creates an *agent* config, which is the file shape the
            // editor is currently useful for; a bare unnamed document would
            // need a separate template path.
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
        // `:goto <n>` / `:50` — jump to a line.
        //
        // The line number is **one-based**, because that is how a reader
        // counts the lines they are looking at. `:0` is refused rather than
        // clamped: line zero does not exist, and silently landing on line one
        // would be a jump to somewhere the reader did not ask for.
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
        // `:complete` takes no argument; the parser already refuses one.
        EditorCommandName::Complete => start_editor_completion(app),
        EditorCommandName::LlmInsert => open_inline_prompt(app),
        EditorCommandName::VimMode => super::editor_vim::switch_vim_profile(app, true),
        EditorCommandName::HelixMode => super::editor_vim::switch_vim_profile(app, false),
        // The three regex selection verbs. They are **commands** rather than a
        // prompt because a prompt would need its own input mode, its own
        // pending state, and its own disarm contract on buffer switch, reload
        // and focus change. A `:` line already has all three.
        //
        // `S`, `K` and `Alt-K` open this command's line already filled in, so
        // the chord is a shortcut rather than a second spelling: the line the
        // reader sees is the same one they could have typed.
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
        // `:rename-preview <name>` — the rename **preview**.
        //
        // The read is issued only once the name is known and known to be
        // usable: an empty name and an over-long one are refused here, so no
        // round trip is spent on a request the protocol would reject.
        //
        // A **preview**, not an apply. The request asks the server what
        // *would* change, the panel shows it, and nothing is written.
        //
        // The write path is not missing — ADR-0008 owns it — but it consumes
        // a *registered reviewable artifact*, and a rendered preview is not
        // one. So the gap is the bridge, not an authorization.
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

/// Check a proposed new name before a request is spent on it.
///
/// The **protocol** enforces the same bound
/// ([`MAX_LSP_NEW_NAME_BYTES`](codegg_protocol::lsp::MAX_LSP_NEW_NAME_BYTES)),
/// but the editor should not send a request it knows will be refused, and a
/// refusal that names the bound is a better answer than a round trip.
///
/// The name arrives already trimmed by the command parser, so this checks
/// emptiness and length and does not rewrite what the reader typed.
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

/// Run one of the three regex selection commands against the open document.
///
/// Split out from [`run_editor_command`] so the whole `S` path — chord, modal
/// command line, parse, verb — is drivable from a test without standing up an
/// `App`. The App layer stays the caller; only the effect lives here.
fn run_selection_regex(state: &mut EditorState, command: EditorCommandName, pattern: String) {
    let verb = match command {
        EditorCommandName::KeepRegex => editor::HelixVerb::KeepSelections { pattern },
        EditorCommandName::RemoveRegex => editor::HelixVerb::RemoveSelections { pattern },
        EditorCommandName::SelectRegex => editor::HelixVerb::SelectSelectionMatches { pattern },
        _ => editor::HelixVerb::SplitSelection { pattern },
    };
    // Every outcome is reported by `apply_helix` itself, including the
    // "matched nothing" case.
    apply_helix_edit(state, verb);
}

/// Warn before a plain `:q` discards an unflushed local draft.
///
/// Returns `true` when the quit was refused and the caller must **not**
/// close. `:q!` is the documented escape hatch, and it is only reachable
/// because this exists — an explicit, named way to lose work beats a quiet
/// one.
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
    // The panel's own verbs are normal-mode actions. In insert mode a bare
    // character is text and `Enter` is a newline, so the panel must not
    // claim either: a reader typing into a file with the panel open would
    // lose the character to a panel that has no claim on it.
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
        // One previewed file, so one entry — but only when it would actually
        // change something. A no-op format is not a result worth counting.
        Some(LspReadPayloadDto::FormatPreview(preview)) => usize::from(!preview.diff.is_empty()),
        Some(LspReadPayloadDto::RenamePreview(preview)) => preview.files.len(),
        // Every code action is a row, including the ones that cannot be
        // applied: the panel lists them so the reader can see what the
        // server offered and why one of them is not available.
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
        // A jump, not a step: see `move_cursor_to`.
        presentation.desired_column = None;
    }
    // One push for both entry points: `]d`/`[d` and the panel's `Enter` land
    // through this function, so the gesture records once however it was asked
    // for. The pre-jump offset was read above, before the cursor moved.
    note_jumplist_jump(state, before);
    state.lsp.close_panel();
}

fn open_selected_lsp_target(app: &mut App) {
    use codegg::protocol::lsp::LspReadPayloadDto;
    // A code action opens a **change review**, not a file. It is dispatched
    // first and returns, because everything below this point is about
    // opening a workspace-relative path.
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
            // Highlights always live in the requested file, and the daemon
            // stamped the relative locator on each one, so opening one jumps
            // within the current document rather than switching files.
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

/// Open the change review on the selected code action, or say why it cannot.
///
/// A code action is a **choice**, and the panel is where the choice is made:
/// `j`/`k` move the selection and `Enter` acts on the one selected. The
/// review it opens is the carried review, so the candidate reviewed is
/// the candidate applied.
///
/// An action with no candidate is not a failure. The panel already says why
/// it cannot be applied, so this keypress does not echo that reason in another
/// surface.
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
        // A daemon-minted action carries a candidate or a reason, never
        // neither. Refuse rather than open a review of nothing.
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

/// Where a yank's bytes go.
///
/// One closed set, shared by the yank chord and the delete family, because
/// "where does this text go" is the same question in both — only the answer
/// differs. It is **not** a fourth [`ClipboardVerb`]: that enum says where the
/// text is inserted, and a register is not a place in the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum YankTarget {
    /// `y` — the register `"` selected (the unnamed one when none was), the
    /// unnamed register, and the system clipboard. `_` discards all three and
    /// `/` is refused before anything is read.
    Selected(RegisterName),
    /// `d` / `c` — the unnamed register only. A delete is not
    /// register-targeted, so the system clipboard is never touched by one.
    Unnamed,
    /// `space y` / `space Y` — the system clipboard only. The `space` family
    /// is not register-aware, which is what keeps cross-application paste
    /// predictable.
    Clipboard,
    /// `Alt-d` / `Alt-c` — nothing at all. the no-yank spelling.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BufferKey {
    /// The editor handled the key; nothing else should see it.
    Consumed,
    /// The editor does not claim the key, so the composer may.
    ///
    /// This is what makes Normal mode usable rather than merely modal: the
    /// buffer claims navigation and editing, and every letter it does not own
    /// stays a keystroke for the bottom input box.
    Unhandled,
    /// The user asked to save; the App layer issues the round trip.
    RequestSave,
    /// The user asked to resync; the App layer issues the round trip.
    RequestResync,
    /// A configured editor binding named a global app action.
    GlobalAction(crate::input::ActionKey),
    /// `d` asked for these ranges to be deleted, and for their bytes to reach
    /// `yank`. The App layer submits the edit and performs the yank, because
    /// only it reaches the controller.
    DeleteRanges {
        ranges: Vec<std::ops::Range<usize>>,
        yank: YankTarget,
    },
    /// `c` asked for these ranges to be deleted **and** for the route to enter
    /// Insert. Separate from [`Self::DeleteRanges`] because the second half is
    /// conditional on the first succeeding, and the caller has to be able to
    /// tell the two apart to order them.
    ChangeRanges {
        ranges: Vec<std::ops::Range<usize>>,
        yank: YankTarget,
    },
    /// `y` or `space y` asked for these ranges to reach a yank destination.
    /// The App layer owns the bytes, because neither the clipboard nor a
    /// disclosed truncation is editor state.
    YankRanges {
        ranges: Vec<std::ops::Range<usize>>,
        target: YankTarget,
    },
    /// `p` / `P` / `R` — insert from `register`.
    ///
    /// The `space p`/`P`/`R` spelling never reaches here: it parks
    /// [`EditorPendingEffect::Clipboard`] instead, because the system clipboard
    /// is a different source. Keeping one source per variant is what stops a
    /// register paste from becoming a fourth [`ClipboardVerb`].
    Paste {
        verb: ClipboardVerb,
        register: RegisterName,
    },
    /// An insertion entry (`i`/`a`/`I`/`A`/`o`/`O`) took the keyboard. The App
    /// layer adopts Insert mode from this, because the route owns the mode
    /// and the document owns the cursor.
    EnterInsert,
    /// `.` asked for the last insert gesture to be replayed.
    ///
    /// Reported rather than performed: a replay feeds keys back through
    /// [`handle_editor_key`], which needs the `App`, and a second replay path
    /// inside the buffer would be a second keymap.
    RepeatInsert,
    /// The user ran a `:` command. The App layer owns every round trip and
    /// every route change, so the buffer reports the parsed command rather
    /// than performing it.
    RunCommand(EditorCommandName, Option<String>),
    /// An LSP read the App layer must issue.
    ///
    /// `=` — the format **preview** — is a Normal-mode chord rather than a
    /// prefix leaf, and the buffer holds no core client, so it reports the
    /// request the way the other Normal-mode verbs report their work.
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

/// Handle one key while the `:` command line is open.
///
/// The command line is a modal line: it owns every key while open, because a
/// leaked printable would insert into the document behind a line the user
/// believes is capturing it. `Esc` closes it without running anything, which
/// is the only way out that never has side effects.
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
            // Close first: a command that opens another document must not
            // inherit the finished line, and an unknown command should not
            // leave the user stuck retyping it.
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

/// Handle one key while the `/` search line is open.
///
/// Modal for the same reason the `:` line is: it owns *every* key, so a
/// leaked printable cannot silently edit the document behind a line the
/// user believes is capturing it.
///
/// It searches **as you type** rather than waiting for `Enter`, settling
/// after a short quiet period so rapid refinements do not rescan the document
/// on every key. `Enter` flushes the pending result immediately and leaves
/// the matches painted; `Esc` abandons the whole search, highlight included,
/// because the highlight is derived state the user has just disowned.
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

/// Re-run the search for the current pattern and park the cursor on the first
/// match at or after where it already is.
///
/// A pattern that matches nothing leaves the cursor exactly where it was: a
/// failed search is information, and yanking the reader to the top of the
/// file to deliver that information is not it.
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

/// The same, adopting from an explicit `cursor`.
///
/// Separate from [`run_editor_search`] because `*` and `Alt-*` adopt from the
/// **selection's start**: the cursor sits on the selection's head, so adopting
/// from it would skip past the very match the key was pressed on whenever the
/// selection is longer than one character.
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
    // Read before the outcome is consumed. A pattern that will not compile is
    // a notice naming the pattern and the compiler's reason — never a panic
    // and never a silent empty result — and a reached scan bound is named so
    // the count is not mistaken for the whole story.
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
    // Adoption is a named destination, so it records where the search started
    // — recorded before the notice below, because a search that also names a
    // bad pattern has the more specific message to give. The bound stays
    // disclosed in the picker itself.
    note_jumplist_jump(state, before);
    // After the adoption either way: an invalid pattern matches nothing, so it
    // adopts no offset, and the reason is the *only* thing the reader can act
    // on. Setting it inside the `Some` branch would silence exactly that.
    if let Some(notice) = notice {
        state.set_notice(EditorNotice::Note(notice));
    }
}

/// `*` / `Alt-*` — seed the search line from the main selection, then run it.
///
/// With no selection this reports **nothing**: a reader with a bare cursor
/// asked to search for nothing, and a notice would answer a question they did
/// not ask. A refusal — a multi-line selection, one past the pattern bound —
/// names its reason instead of searching for something close to what they
/// hold.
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

/// Half-page motion needs a viewport height. The widget resolves the exact
/// window at render time, so the key handler uses a nominal height: the
/// motion is resolved by line, and the viewport follows the cursor on the
/// next frame either way.
fn visible_line_estimate() -> usize {
    NOMINAL_VISIBLE_LINES
}

/// Nominal rows assumed for a half-page motion.
const NOMINAL_VISIBLE_LINES: usize = 20;

fn handle_insert_key(state: &mut EditorState, key: KeyEvent, visible_lines: usize) -> bool {
    // The insert table is a tuple match on (modifiers, key code), because
    // its chords are *modified* keys: `Ctrl-w`, `Alt-d` and their siblings
    // cannot be told from a plain character without looking at the modifier.
    //
    // The catch-all character arm is **last**, so an unmodified character
    // arm cannot shadow a modified chord.
    match (key.modifiers, key.code) {
        // Helix's insert-mode control chords. `Ctrl-h`, `Ctrl-d`, `Ctrl-j`
        // and `Ctrl-k` are Helix's own bindings; `Ctrl-u`, `Ctrl-w` and
        // `Alt-d` are deletions. The two word deletions are line-clamped;
        // see `editor::delete_word_backward`.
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
        // The plain keys keep their old meaning and accept no modifier
        // beyond `Shift`, which is how a terminal reports `Shift-Backspace`.
        // A modified plain key is no longer claimed here: an unclaimed
        // insert chord is a *global* action, and `Ctrl-Left` belongs to
        // whatever global movement the session offers rather than to the
        // editor's one-character step.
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

/// The character a pending capture should use, if `key` carries one.
///
/// A capture prefix — `f`/`t`/`F`/`T` and `r` — takes its next key as
/// **data**, not as a command, so this is the mirror image of
/// [`EditorPrefix::leaves`] and deliberately does not share its path: a key
/// that is a capture never resolves against the keymap, and a key that is a
/// leaf never becomes a character. Both grammars share this one function so
/// `r` and `f` cannot disagree about which keystrokes are capture-able.
///
/// `:` and `/` are refused with no modifier. On this route they open modal
/// lines that own the keyboard outright, and they must keep
/// outranking everything including a pending target — `f` then `:` opens the
/// command line rather than searching for a colon. With `SHIFT` they are
/// ordinary characters: the `:` arm does not accept `SHIFT`, so there is no
/// line for them to open, and refusing them there would only throw away a
/// usable target. The cost of that rule is that `r :` cannot replace a
/// character with a colon on this route; it is the same trade the find
/// grammar already made, and diverging here would make the two disagree.
///
/// Every other non-character key is refused too, and the prefix then *retries*
/// it rather than eating it. That is the whole hazard of this grammar: an
/// armed `f` that swallowed the arrow that follows it would be an arrow that
/// never reaches the composer.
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

/// The character a leaf lookup should use for `key`, if any.
///
/// A leaf glyph may be a capital, and terminals disagree about how they encode
/// one: some send `Char('S')` with no modifier, others send `Char('s')` plus
/// `SHIFT`. The leaf lookup accepts both spellings, matching
/// `PrefixLeaf::glyph` and the bare-key table; a key that works on one
/// terminal and not another silently does nothing.
///
/// `SHIFT` upper-cases rather than passing the raw glyph through, so a
/// terminal that reports `Char('s')` + `SHIFT` still reaches the `'S'` row.
/// Anything else — a control, alt, or a non-character key — is not a leaf.
fn leaf_lookup_char(key: KeyEvent) -> Option<char> {
    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char(glyph)) => Some(glyph),
        (KeyModifiers::SHIFT, KeyCode::Char(glyph)) => Some(glyph.to_ascii_uppercase()),
        _ => None,
    }
}

/// The character an `m`-grammar argument should use, if `key` carries one.
///
/// **Not** [`capture_char`]. The `m` grammar's object arguments include `W` —
/// the WORD object — and terminals disagree about how a capital is encoded:
/// some send `Char('W')` with no modifier, others send `Char('w')` plus
/// `SHIFT`. The find and replace captures take a character as data and have
/// no case to reconcile; the object arguments do, and a capital that arrived
/// as a lowercase `w` would name the *word* object instead of the *WORD* one.
fn match_arg_char(key: KeyEvent) -> Option<char> {
    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char(':')) | (KeyModifiers::NONE, KeyCode::Char('/')) => None,
        (KeyModifiers::NONE, KeyCode::Char(target)) => Some(target),
        (KeyModifiers::SHIFT, KeyCode::Char(target)) => Some(target.to_ascii_uppercase()),
        _ => None,
    }
}

/// The character a register name capture should use, if `key` carries one.
///
/// **Not** [`capture_char`]. That rule refuses an unmodified `:` so a find
/// target cannot open a modal line — but `/` is a *register* here (the search
/// register), and `:` is simply not one, which the resolver reports as an
/// invalid name rather than silently dropping. The accept set is therefore
/// every character, in both encodings a terminal uses for a shifted glyph:
/// `"` and `_` are shifted punctuation on most layouts, and some terminals
/// report the composed character with `NONE` while others keep `SHIFT`.
fn register_name_char(key: KeyEvent) -> Option<char> {
    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char(name)) => Some(name),
        (KeyModifiers::SHIFT, KeyCode::Char(name)) => Some(name),
        _ => None,
    }
}

/// What a capture prefix does with a key that cannot be its data.
///
/// The **one** answer, asked of the prefix rather than written at each capture
/// site, so a new capture grammar inherits the editor's mismatch policy
/// instead of inventing one. `f`/`t`/`F`/`T`, `r` and the `m` arguments retry
/// (their policy is `false`); the register name capture swallows — see
/// [`EditorPrefix::swallows_unmatched`].
fn capture_mismatch(pending: EditorPrefix) -> PrefixResolution {
    if pending.swallows_unmatched() {
        PrefixResolution::Swallowed
    } else {
        PrefixResolution::Retry
    }
}

/// Arm the second level of the `"` grammar.
///
/// The captured name rides in the variant, so the selection's lifetime is the
/// machine's: the next key either consumes it or the unconditional disarm
/// drops it.
fn arm_register_name(state: &mut EditorState, name: char) {
    if let Some(session) = state.session.as_mut() {
        session
            .presentation_mut()
            .arm_prefix(EditorPrefix::RegisterNamed(name));
    }
}

/// Resolve one captured register name.
///
/// A name outside the set **disarms and reports the set**. It never falls
/// through to the composer: the character was the argument, so `"D` must not
/// delete to the end of the line and `"A` must not enter Insert mode. That is
/// the destructive half of the closed-vocabulary rule — the other half is the
/// non-character key, which [`capture_mismatch`] swallows for this prefix.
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

/// Resolve the verb that consumes a selected register.
///
/// The four verbs that honour a register are `y`, `p`, `P` and `R`; `d` and
/// `c` are here only for the blackhole, because Helix's delete is not
/// register-targeted and `"_d` is the one spelling that must not yank. Every
/// other key retries: the register is dropped and the key does what it
/// normally does, which is Vim's answer to `"a` then `j`.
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
        // The delete family. `d`/`c` ignore a **named** selection — a delete
        // is not register-targeted — and honour the blackhole, which is the
        // whole point of `"_d`.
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

/// Where a delete's bytes go when `"` selected `register`.
///
/// Not register-targeted — Helix's `d` yanks into the unnamed register
/// whatever was selected — with **one** exception: the blackhole. `"_d` is the
/// explicit "delete and yank nothing" spelling, and a delete that ignored it
/// would make the only register whose purpose is refusing a write the one
/// register a delete writes anyway.
fn delete_target(register: RegisterName) -> YankTarget {
    match register {
        RegisterName::Blackhole => YankTarget::Nothing,
        _ => YankTarget::Unnamed,
    }
}

/// Arm the second level of the `m` grammar.
///
/// The one place the `m` sub-state is written, so the transition cannot be
/// spelled two ways.
fn arm_match_arg(state: &mut EditorState, arg: editor::MatchArg) {
    if let Some(session) = state.session.as_mut() {
        session
            .presentation_mut()
            .arm_prefix(EditorPrefix::MatchArg(arg));
    }
}

/// Resolve one `m`-grammar argument against the character it captured.
///
/// The argument's **command** decides what happens; the character is data.
/// The two object arguments are the exception: their vocabulary is fixed, and
/// a character outside it is not a slightly-wrong object but not an object
/// at all — so the key is handed back to the composer rather than eaten.
fn resolve_match_arg(
    state: &mut EditorState,
    arg: editor::MatchArg,
    target: char,
) -> PrefixResolution {
    match arg {
        // The replace takes **two** characters: the first is held while the
        // second is waited for, which is why the prefix's variant carries a
        // payload rather than being a plain flag.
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
                // Not an object. The key falls through to the composer rather
                // than being swallowed, and the machine is left disarmed —
                // the same rule every other capture follows.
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

/// Resolve `key` against the armed prefix, disarming it either way.
///
/// This is the single place prefix state is read or written on the dispatch
/// path, which is what lets a new grammar arrive as a leaf here instead of a
/// new flag on the presentation. Resolution is deliberately a separate
/// function rather than a block at the top of `handle_normal_key`:
/// `scripts/check_tui_editor_key_authority.py` scopes itself to that
/// function's first `match (key.modifiers, key.code)`, and a prefix
/// resolution shaped like a key table would make it parse the wrong table.
///
/// The disarm is unconditional and happens before the leaf is consulted, so
/// no gesture can leave the machine armed and a key must always be able to
/// recover it.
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
    // The armed prefix is read and the machine disarmed in one step, and the
    // session borrow is **released** before anything else happens. The
    // resolutions below call back into `state`, and a borrow that spanned
    // them would be a second mutable borrow of the same state.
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

    // Capture prefixes are resolved *before* the leaf table because their next
    // key is data, not a leaf: `EditorPrefix::leaves` is empty for all of
    // them, so reaching the leaf lookup would send a perfectly good target
    // down the mismatch path and out to the composer. One branch, not two:
    // `is_capture` is the classifier, each grammar's accept rule is a named
    // function, and the **mismatch** answer is `capture_mismatch`.
    if pending.is_capture() {
        // A capture takes the next key as **data**, and a count for it is out
        // of scope (repeating a find is `Alt-.`'s job). The count is taken
        // down here rather than at the resolver's exit because the find below
        // runs a motion, and a motion consumes the count: leaving it armed
        // would repeat `3f x` three times instead of discarding the `3`.
        clear_count(state);
        // The `"` grammar's first level. Its name is data, but the set is a
        // closed vocabulary, so it has its own accept rule and its own
        // mismatch answer — see `register_name_char` and `capture_mismatch`.
        if pending.awaits_register_name() {
            let Some(name) = register_name_char(key) else {
                // A key that cannot be a name is a broken gesture, not a
                // wrong target: swallowing it is what stops `"` then `Tab`
                // from toggling the composer.
                return capture_mismatch(pending);
            };
            return resolve_register_name(state, name);
        }
        // The `m` grammar's second level has its **own** capture rule, because
        // its object arguments include a capital and the terminals disagree
        // about how one is encoded. It is resolved first, and it owns its
        // whole branch, so the find and replace captures cannot grow a case
        // rule by accident.
        if let Some(arg) = pending.match_arg() {
            let Some(target) = match_arg_char(key) else {
                // Not a target: the prefix's own policy decides whether the
                // key is handed back or consumed with the gesture.
                return capture_mismatch(pending);
            };
            return resolve_match_arg(state, arg, target);
        }
        let Some(target) = capture_char(key) else {
            // Not a target: the prefix's own policy decides whether the key
            // is handed back or consumed with the gesture.
            return capture_mismatch(pending);
        };
        if pending.is_replace_char() {
            editor_editing_verb(state, |snapshot, presentation| {
                editor::replace_char(snapshot, presentation, target)
            });
        } else {
            let Some(kind) = pending.find_kind() else {
                // `is_capture` is "find, replace, register name, or `m`
                // argument", and every one of those is handled above, so this
                // is unreachable; returning rather than unwrapping keeps a
                // future variant from panicking the key handler if the
                // classifier ever grows an arm without a verb for it.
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

    // The `"` grammar's second level: the name was captured, and this key is
    // the verb that consumes the selection. It is not a capture and it is not
    // a leaf table — each verb it honours needs the captured name.
    if let Some(name) = pending.register_name() {
        // `pending` only ever holds a validated name: the capture refuses
        // everything outside the set. Returning rather than unwrapping keeps a
        // future caller from panicking the key handler if that ever stops
        // being true.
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

    // One lookup, N leaves. A prefix that has no row for this glyph takes the
    // mismatch path below, which is what `swallows_unmatched` then decides —
    // so adding a leaf never invents a new mismatch policy.
    let matched = leaf_lookup_char(key).and_then(|glyph| {
        pending
            .leaves()
            .iter()
            .find(|leaf| leaf.glyph == glyph)
            .copied()
    });
    if let Some(leaf) = matched {
        return match leaf.action {
            // The **raw** motion path, deliberately, not `helix_motion`. This is
            // how `gg` resolves: a goto collapses the selection and moves the
            // cursor, rather than extending a held character selection the way
            // a bare `j` or `w` does, matching Helix goto mode where every
            // goto leaf drops the selection.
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
                    // `space y` is the clipboard family: it is **not**
                    // register-aware, so `"` cannot redirect it.
                    BufferKey::YankRanges {
                        ranges,
                        target: YankTarget::Clipboard,
                    }
                })
            }
            // The shared edit funnel, not a new insertion path: `]Space` must
            // land in the same read-only gate, the same undo entry and the same
            // document-write transaction as `x`, `d` and `y`. A leaf that
            // edited on its own would have been the only verb in the editor
            // with its own idea of what an edit costs.
            //
            // Deliberately *not* followed by `note_motion`: an edit is not a
            // motion, and Helix's `Alt-.` repeats a motion. Recording one here
            // would make `]Space` then `Alt-.` insert a second newline.
            editor::PrefixAction::Edit(command) => {
                editor_editing_command(state, command);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            // The second level of a two-level grammar. The leaf does not run a
            // verb: it says **which argument is being waited for**, and the
            // argument itself is the key after it.
            editor::PrefixAction::Capture(arg) => {
                arm_match_arg(state, arg);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            // The comment toggles run through the **verb** path rather than
            // building a transaction here: `apply_helix` owns the read-only
            // gate and `apply_helix_edit` owns the submission, so a leaf that
            // resolved its own edit would be the one write with its own idea
            // of what a write costs. The leaf names the style; the verb names
            // nothing the grammar could not change under it.
            editor::PrefixAction::ToggleComments { block } => {
                apply_helix_edit(state, editor::HelixVerb::ToggleComments { block });
                PrefixResolution::Handled(BufferKey::Consumed)
            }
            // Name the request; do not perform it. Running an LSP read needs
            // the App's core client, task registry and toasts, none of which
            // this function can see — so the effect is parked on the editor's
            // own state and drained by `handle_editor_key` on the next line.
            //
            // Deliberately *not* `note_motion`: an LSP read is not a motion,
            // and recording one would make `space k` then `Alt-.` re-issue the
            // hover — the same mistake the edit arm documents.
            editor::PrefixAction::Effect(effect) => {
                state.pending_effect = Some(effect);
                PrefixResolution::Handled(BufferKey::Consumed)
            }
        };
    }

    // The policy comes from the prefix rather than from one shared rule: `g`
    // then an arrow consumes it, while `space` then an arrow moves the
    // cursor. A leaf-lookup miss and a capture miss are the same question, so
    // they get one answer from this function while each prefix keeps its
    // established mismatch behavior.
    capture_mismatch(pending)
}

/// Handle one key while the editor buffer owns input.
///
/// `mode` is the route's single keyboard axis, passed in rather than read
/// from a second stored fact — see [`EditorFocus`][gone] in
/// [`crate::editor`]. Pure presentation state plus an explicit request
/// for the effects that belong to the App layer; it never touches the
/// clipboard or the controller itself.
fn editor_buffer_key(
    state: &mut EditorState,
    mode: crate::input::InputMode,
    key: KeyEvent,
) -> BufferKey {
    // The `:` and `/` lines are both modal and outrank everything below
    // them, including the mode-independent Ctrl chords: a half-typed
    // `:q` must not be rewritten by `Ctrl+S` silently writing the file the
    // user was about to close. `/` is checked first only so the two input
    // lines can never both be open. The palette is modal too, and is
    // checked before them.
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
    // Chord ownership: **every chord has exactly one owner, and that owner is
    // the first stage that claims it.** The stages below are ordered, so a
    // chord declared in a later stage is dead the moment an earlier stage
    // claims it — the binding still compiles, still reads correctly, and
    // never runs.
    //
    // Before adding a chord here, check it against `handle_normal_key` and
    // `handle_insert_key`; before adding one there, check it against this
    // block. `scripts/check_tui_editor_key_authority.py` enforces the
    // disjointness mechanically, and the dispatch-path tests assert each
    // chord's observable effect, so a collision fails the suite instead of
    // quietly disabling a binding.
    //
    // VIM Normal/Visual owns `Ctrl+r` for redo; Insert keeps resync below.
    // The wrapped header keeps the line from matching the guard-block shape.
    if state.vim_mode
        && mode != crate::input::InputMode::Insert
        && key.modifiers == KeyModifiers::CONTROL
        && key.code == KeyCode::Char('r')
    {
        return super::editor_vim::vim_buffer_key(state, key, visible_line_estimate());
    }
    // Save and resync are mode-independent and always available. They are the
    // lifecycle round trips: the buffer reports the request and the App layer
    // issues it, so neither may depend on which mode the route is in.
    if key.code == KeyCode::Char('s') && key.modifiers == KeyModifiers::CONTROL {
        return BufferKey::RequestSave;
    }
    if key.code == KeyCode::Char('r') && key.modifiers == KeyModifiers::CONTROL {
        return BufferKey::RequestResync;
    }
    // `R` is Helix's `replace_with_yanked`; reload remains available through `:e`.
    // Handling it here would shadow the Normal-mode verb.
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

/// Handle one Normal-mode key against the buffer.
///
/// Speaks Helix, deliberately the same dialect `/terminal` speaks in its
/// viewing mode: `hjkl` and arrows move, `Ctrl+d`/`Ctrl+u` page, `e`/`b` jump
/// by word, `v` selects by character, `x` selects the whole line and grows one
/// line per press, `d` deletes the held selection, and `space y` yanks it. A
/// user who learned one learned the other.
///
/// vi's `dd`/`dw` are gone, and `x` then `d` is the same gesture in this
/// dialect. `D` stays as delete-to-end-of-line because it has no Helix meaning
/// here and is the only way to trim a line without selecting it first.
///
/// `u`/`U` are undo and redo, Helix's own pair. Every key listed here is
/// reached through this function, which means every key listed here is
/// reachable only if nothing above it claims the chord first — see the chord
/// ownership note on the guard block in [`editor_buffer_key`].
///
/// Returns [`BufferKey::Unhandled`] for a key the buffer does not own, which
/// is how the bottom input box keeps typing in this mode.
fn handle_normal_key(state: &mut EditorState, key: KeyEvent, visible_lines: usize) -> BufferKey {
    // One pending prefix, resolved first and disarmed either way. `gg` and
    // `space y` disagree about what an unmatched second key means, so that
    // decision belongs to the armed prefix — see
    // [`EditorPrefix::swallows_unmatched`]. Neither of the two bespoke
    // mechanisms this replaced had a leaf table: each inspected the key inline
    // and could only ever grow by adding another field.
    match resolve_pending_prefix(state, key, visible_lines) {
        PrefixResolution::Idle | PrefixResolution::Retry => {}
        // The leaf either consumed the count (a motion) or did not own it (an
        // edit, a yank, an effect, a capture). Taking it down on the way out
        // covers the second case, and is a no-op for the first — the motion
        // path already took it.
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
    // Read once, before the table: whether `0` begins or extends a count
    // depends on the answer, and it must not change between the arm's guard
    // and the clearing rule below the table.
    let pending_count = session.presentation().pending_count;

    let none = KeyModifiers::NONE;
    let shift = KeyModifiers::SHIFT;
    let alt = KeyModifiers::ALT;
    // The exact bitmask for Alt+Shift. It is a modifier of its own, not a
    // loose "an Alt with a shift on it": an arm that accepts `ALT` accepts
    // exactly `ALT`, and one that accepts `ALT | SHIFT` accepts exactly
    // that. The spelling matters because the two are different keys.
    let alt_shift = KeyModifiers::ALT | KeyModifiers::SHIFT;
    let ctrl_alt = KeyModifiers::CONTROL | KeyModifiers::ALT;
    // Each arm is `(modifiers, code)` so a bare letter and its uppercase twin
    // are one rule. Terminals disagree about how `D` is encoded, and both
    // spellings have to work.
    // Set by the count arm and by nothing else, so the tail below can tell the
    // one key that extends a count from every key that ends one.
    let mut count_extended = false;
    let settled = match (key.modifiers, key.code) {
        (m, KeyCode::Char('o')) if m == alt => BufferKey::ExpandSyntaxSelection,
        (m, KeyCode::Char('i')) if m == alt => BufferKey::ShrinkSyntaxSelection,
        // Paging resolves before the bare-char arms: `Ctrl+d`/`Ctrl+u` move a
        // viewport at a time, while bare `d` deletes a selection. They are
        // distinct events, not a shadowing pair.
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
        // ── The count ─────────────────────────────────────────────────────
        //
        // One arm, not nine, and **ahead of the `0` arm**: `0` begins no count
        // (with nothing pending it is `LineStart`, which the arm below still
        // owns) but extends one, so `10` is ten. `count_extended` tells the
        // tail this key was the count rather than something to clear it.
        (m, KeyCode::Char(ch))
            if m == none && ch.is_ascii_digit() && (ch != '0' || pending_count.is_some()) =>
        {
            let clamped = session.presentation_mut().extend_count(ch);
            count_extended = true;
            if clamped {
                // Saturation is a refusal, and an unseen refusal is a count the
                // reader trusts and is wrong about.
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
        // `gg` has no single-key spelling, so it arms the one prefix whose
        // second key is consumed rather than retried.
        (m, KeyCode::Char('g')) if m == none => {
            session.presentation_mut().arm_prefix(EditorPrefix::Goto);
            BufferKey::Consumed
        }
        // `z` — Helix's view mode. The page scrolls and the cursor stays put,
        // which is the one thing a cursor-bound viewport cannot do.
        (m, KeyCode::Char('z')) if m == none => {
            session.presentation_mut().arm_prefix(EditorPrefix::View);
            BufferKey::Consumed
        }
        // Helix's `m` — match mode. The **first** level of a two-level
        // grammar: the next key is the command (`m m`, `m s`, `m a`), and for
        // most of those commands the key after that is the argument.
        //
        // The second level rides in the prefix's own payload rather than in a
        // second field on the presentation, so the machine stays one prefix
        // wide — see `EditorPrefix::MatchArg`.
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
        // Helix `e`, matching the terminal panel's forward word jump.
        (m, KeyCode::Char('e')) if m == none => {
            helix_motion(state, EditorCommand::WordEnd, visible_lines);
            BufferKey::Consumed
        }
        // Helix's long-word motions. They exist because `w`/`b`/`e` classify
        // by byte — alphanumeric, `_`, or anything non-ASCII — which stops
        // being a distinction worth having once a line contains punctuation or
        // CJK. `W`/`B`/`E` classify by whitespace instead, so `foo.bar` is one
        // WORD for them and two words for `w`.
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
        // Character-finding motions. Each arms a prefix whose next key is a
        // *target character* rather than a leaf, resolved by
        // `resolve_pending_prefix`. They arm rather than move because there
        // is no one-key spelling: the target arrives on the following
        // keystroke, which in a legacy xterm is a separate event entirely.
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
        // Helix `Alt-.` — repeat the last motion. Claimed only while there is
        // a motion to repeat: an unconditional binding would swallow a
        // composer keystroke and do nothing, which is the same reason `n` is
        // gated on an existing search.
        (m, KeyCode::Char('.')) if m == alt => {
            // A count on `Alt-.` is deliberately out of scope: the repeat
            // repeats the *last* gesture, and a count typed before it would
            // otherwise multiply a motion the reader had already chosen.
            // Discarding it here is why the tail below is not the only clear
            // on this path: the repeat resolves a motion, which would consume
            // the count before the tail ever saw it.
            clear_count(state);
            // The three slots are mutually exclusive by construction — every
            // recorder clears the other two, per `note_motion`'s single-slot
            // rule — so the order of these three is not a precedence between
            // motions. It is written newest-kind-first only so a future second
            // recorder has to make that true rather than inherit it.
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
        // Helix `.` — repeat the last **insert**, and a different verb from
        // `Alt-.` above: that one repeats the last *motion*. The two are
        // separated by modifier (this arm is `NONE` only), so neither shadows
        // the other, and an unconditional claim is deliberate — with nothing
        // recorded it is a no-op that reports nothing, which is why `.` stops
        // typing a period into the composer.
        (m, KeyCode::Char('.')) if m == none => BufferKey::RepeatInsert,
        // Selection. `v` is a mode and `x` is an action; both delegate to the
        // shared state machine, so they cannot drift from the terminal.
        (m, KeyCode::Char('v')) if m == none => {
            apply_helix(state, editor::HelixVerb::SelectChar);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('x')) if m == none => {
            apply_helix(state, editor::HelixVerb::SelectLine);
            BufferKey::Consumed
        }
        // ── Line-shape verbs ───────────────────────────────────────────────
        //
        // `X`, `_` and `Alt-x` reshape the selection and write nothing; `J`,
        // `Alt-J`, `>` and `<` write, so they go through `apply_helix_edit` and
        // land as one undoable transaction per gesture. The two indent keys
        // take both spellings of a shifted punctuation glyph, the same rule the
        // punctuation arms below follow — a terminal that sends `Char('>')`
        // with `SHIFT` and one that sends it bare both have to work, or the key
        // is dead on half the keyboards in use.
        //
        // `Alt-x` is claimed before any `x` arm could see it: `x` itself is
        // `NONE` only, so the two are distinct events rather than a shadowing
        // pair. `Alt-_` stays the adjacent-merge verb; bare `_` is this family.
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
        // ── Selection manipulation ──────────────────────────────────────────
        //
        // Every chord below resolves a **set** of selections rather than one.
        // The pure set algebra is in `helix_selection` and the byte geometry
        // in `editor`; these arms are the binding table and nothing else, so
        // the keymap, the rules, and the geometry stay three separable things.
        //
        // Punctuation arms accept `NONE` **and** `SHIFT` where a shifted glyph
        // can arrive either way, and that is not decoration: a terminal that
        // sends `Char('&')` with `SHIFT` and one that sends it with `NONE`
        // both have to work, or `&` is dead on half the keyboards in use.
        // Letters follow the same rule for `C`, `S` and `K`.

        // Helix `;` — collapse the set to a single cursor at the primary's
        // head. Claimed with nothing held: an unclaimed `;` would escape to
        // the composer and start a word, which reads as nothing happening.
        (m, KeyCode::Char(';')) if m == none => {
            apply_helix(state, editor::HelixVerb::CollapseSelection);
            BufferKey::Consumed
        }
        // Helix `Alt-;` — flip every member's direction.
        (m, KeyCode::Char(';')) if m == alt => {
            apply_helix(state, editor::HelixVerb::FlipSelections);
            BufferKey::Consumed
        }
        // Helix `Alt-:` — ensure every member is forward. Distinct from the
        // bare `:` below by modifier, not by spelling: the bare colon opens
        // the command line and must keep doing so.
        (m, KeyCode::Char(':')) if m == alt => {
            apply_helix(state, editor::HelixVerb::EnsureSelectionsForward);
            BufferKey::Consumed
        }
        // Helix `%` — select the entire file.
        (m, KeyCode::Char('%')) if m == none || m == shift => {
            note_selection_motion(state, editor::SelectionMotion::SelectAll);
            apply_helix(state, editor::HelixVerb::SelectAll);
            BufferKey::Consumed
        }
        // Helix `,` — keep only the primary. `Alt-,` removes it instead.
        (m, KeyCode::Char(',')) if m == none => {
            apply_helix(state, editor::HelixVerb::KeepPrimarySelection);
            BufferKey::Consumed
        }
        (m, KeyCode::Char(',')) if m == alt => {
            apply_helix(state, editor::HelixVerb::RemovePrimarySelection);
            BufferKey::Consumed
        }
        // Helix `C` / `Alt-C` — add a cursor on the next / previous line.
        // Recorded as repeatable motions: they move the cursor, so `Alt-.`
        // repeats them the way it repeats a find.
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
        // Helix `(` / `)` move which member is the primary — no byte changes.
        // `Alt-(` / `Alt-)` rotate the members' **contents**, which does. The
        // two pairs are kept in one block and in one order so the difference
        // is visible at the call site rather than being a memory test.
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
        // Helix `&` — pad every selection out to the widest one's display
        // width. An **edit**, so it goes through `apply_helix_edit` and lands
        // as one undoable transaction.
        (m, KeyCode::Char('&')) if m == none || m == shift => {
            apply_helix_edit(state, editor::HelixVerb::AlignSelections);
            BufferKey::Consumed
        }
        // Helix `Alt-minus` merges every selection into one; `Alt-_` merges
        // only adjacent ones and leaves gaps alone. Written as two arms
        // because the glyphs are two and the meanings are two.
        (m, KeyCode::Char('-')) if m == alt => {
            apply_helix(state, editor::HelixVerb::MergeSelections);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('_')) if m == alt => {
            apply_helix(state, editor::HelixVerb::MergeConsecutiveSelections);
            BufferKey::Consumed
        }
        // Helix `S` / `K` / `Alt-K` take a regex, and there is no regex prompt
        // in this editor. Rather than build one — a new input mode, a new
        // pending field, and a new disarm contract on reload and buffer
        // switch — they open the `:` command line **already filled in**. The
        // line the reader sees is the one they could have typed by hand, the
        // pattern has somewhere to live, and `:` already knows how to abort.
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
        // Helix `s` — select the regex matches inside each selection. A
        // **selection** verb, so it opens the same `:` line `S` does and is
        // gated by `grows_selection` like `v` and `x`: on a read-only
        // attachment the reader is told, rather than handed a highlight they
        // could not act on.
        (m, KeyCode::Char('s')) if m == none => {
            session.presentation_mut().open_command_line(&format!(
                "{} ",
                editor::EditorCommandName::SelectRegex.spec()
            ));
            BufferKey::Consumed
        }
        // Helix `Alt-s` — split every selection on newlines. No pattern, so
        // no prompt: a line break is a byte, not a regex.
        (m, KeyCode::Char('s')) if m == alt => {
            apply_helix(state, editor::HelixVerb::SplitSelectionOnNewlines);
            BufferKey::Consumed
        }
        // Helix `=` formats the document. CodeGG's `=` shows the **preview** —
        // what the formatter *would* change — and opens the
        // change review on it when the whole change is known. The write path
        // is ADR-0008's, and the editor reaches it by carrying the candidate
        // to the one builder: nothing is registered, and the daemon's digest
        // check still binds the request to the reviewed change.
        //
        // The chord is a **Normal-mode** verb, not a prefix leaf, so it
        // reports the request the way the other Normal-mode verbs report
        // their work: the buffer decides *what* was asked for, and the App
        // layer — which holds the core client — does *how*.
        (m, KeyCode::Char('=')) if m == none => BufferKey::LspRead(LspReadOperation::FormatPreview),
        // Claimed even with nothing selected: an unclaimed `d` escapes to the
        // global `OpenDiff` binding, so the reader never gets "delete this".
        //
        // The deleted bytes go to the **unnamed register**, and never to
        // the system clipboard. That is the D1 discharged — `d` then `p`
        // moves text without clobbering what the reader copied elsewhere —
        // and the `Alt-d` arm below stays the spelling that writes nothing.
        (m, KeyCode::Char('d')) if m == none => {
            match apply_helix(state, editor::HelixVerb::DeleteSelection) {
                editor::HelixVerbOutcome::DeleteRanges(ranges) => BufferKey::DeleteRanges {
                    ranges,
                    yank: YankTarget::Unnamed,
                },
                _ => BufferKey::Consumed,
            }
        }
        // Helix `c` — change: delete, then type. Claimed even with nothing
        // selected, for the reason `d` is claimed: an unclaimed `c` reaches the
        // composer and types a `c` into whatever box has focus.
        //
        // The delete is resolved and submitted **before** the mode moves, and
        // the mode moves only on acceptance (the `ChangeRanges` drain in
        // `handle_editor_key`). Entering Insert first would leave the reader in
        // Insert on a buffer whose text survived a refused delete. A read-only
        // attachment is refused by `apply_helix` (`mutates_buffer`), which also
        // means this arm returns `Consumed` rather than a change request.
        (m, KeyCode::Char('c')) if m == none => {
            match apply_helix(state, editor::HelixVerb::ChangeSelection) {
                editor::HelixVerbOutcome::ChangeRanges(ranges) => BufferKey::ChangeRanges {
                    ranges,
                    yank: YankTarget::Unnamed,
                },
                _ => BufferKey::Consumed,
            }
        }
        // Helix `Alt-c` / `Alt-d` — the explicit **no-yank** spellings. They
        // resolve to the same delete as `c` and `d` and differ only in where
        // the bytes go: nowhere. The target is `Nothing`, so not even the
        // unnamed register is written, and the system clipboard was never in
        // reach.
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
        // Helix `y` — yank the held selection into the **selected register**,
        // which is the unnamed one unless `"` named another. Bare `y` reaches the
        // system clipboard (D1(a): every yank does) and additionally writes the
        // register, so
        // `y` then `p` round-trips through the unnamed register and `"ay`
        // reaches `a`. `space y` is the spelling that means the clipboard
        // alone.
        //
        // Helix keeps the selection after a yank; this editor drops it, and
        // `space y` already did. Two spellings of one verb that behaved
        // differently would be a worse surprise than either behaviour alone,
        // so bare `y` keeps its sibling's rule rather than Helix's.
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
        // Helix's paste round trip. `p` pastes after, `P` before, and `R`
        // replaces — all three read the **selected register** (the unnamed one
        // by default). The bytes are the App
        // layer's, so the buffer reports the verb and the source and lets it
        // read them. They are claimed even when that read refuses, because a
        // `p` that fell through to the composer would type a `p` into a
        // session name.
        (m, KeyCode::Char('p')) if m == none => BufferKey::Paste {
            verb: ClipboardVerb::PasteAfter,
            register: RegisterName::Unnamed,
        },
        (m, KeyCode::Char('P')) if m == none || m == shift => BufferKey::Paste {
            verb: ClipboardVerb::PasteBefore,
            register: RegisterName::Unnamed,
        },
        // Helix `R` is `replace_with_yanked`: replace the target with the
        // selected register's text. `space R` is the spelling that replaces
        // from the system clipboard.
        //
        // Reload remains available as `:e`.
        (m, KeyCode::Char('R')) if m == none || m == shift => BufferKey::Paste {
            verb: ClipboardVerb::Replace,
            register: RegisterName::Unnamed,
        },
        // `"` — Helix's register prefix. It arms a **capture**: the next key is
        // a register name, not a command, and the machine re-arms as
        // `RegisterNamed` so the verb after it can consume the selection. The
        // name is captured by `resolve_pending_prefix`, which also owns the
        // refusal for a character outside the set.
        (m, KeyCode::Char('"')) if m == none || m == shift => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::Register);
            BufferKey::Consumed
        }
        // Helix `~` — switch case. Accepts `NONE` and `SHIFT` because
        // terminals disagree about how a shifted backquote is encoded.
        (m, KeyCode::Char('~')) if m == none || m == shift => {
            editor_editing_verb(state, editor::switch_case);
            BufferKey::Consumed
        }
        // Helix `` ` `` / `` Alt-` `` — the same target, set rather than
        // flipped. `NONE` and `SHIFT` again, for the same reason.
        (m, KeyCode::Char('`')) if m == none || m == shift => {
            editor_editing_verb(state, editor::switch_to_lower);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('`')) if m == alt => {
            editor_editing_verb(state, editor::switch_to_upper);
            BufferKey::Consumed
        }
        // Helix `r` — replace the selection, or the character under the
        // cursor, with the character typed next. There is no single-key
        // spelling, so it arms a prefix whose next key is a *target
        // character*, resolved by `resolve_pending_prefix` exactly as `f` is.
        (m, KeyCode::Char('r')) if m == none => {
            session
                .presentation_mut()
                .arm_prefix(EditorPrefix::ReplaceChar);
            BufferKey::Consumed
        }
        // Terminals disagree on the encoding: some send `Char('D')` with
        // SHIFT, others `Char('D')` with NONE. Accept both, the same
        // rule the panel directionals and `/terminal`'s nav classifier
        // already follow. Only the capital is listed here — bare `d` is
        // already claimed by the DeleteSelection arm above, so a `Char('d')`
        // alternative here could never match.
        (m, KeyCode::Char('D')) if m == shift || m == none => {
            editor_editing_command(state, EditorCommand::DeleteToLineEnd);
            BufferKey::Consumed
        }
        // `space y` arrives as two events in legacy xterm encoding, so the
        // prefix is remembered state rather than a chord — the same reasoning
        // as the terminal panel's `prefix_pending`. Unlike `gg`, a second key
        // that is not `y` disarms the prefix and is then resolved normally.
        (m, KeyCode::Char(' ')) if m == none => {
            session.presentation_mut().arm_prefix(EditorPrefix::Space);
            BufferKey::Consumed
        }
        // Helix's unimpaired prefixes. They carry their non-ts leaves in
        // `editor::{OPEN,CLOSE}_BRACKET_LEAVES`, so this arm's whole job is to
        // arm; the leaves resolve through `resolve_pending_prefix`, which runs
        // ahead of every bare-key arm below — that ordering is what lets `]`
        // then `Space` be a newline rather than a second armed prefix.
        //
        // An unbound second key still disarms and is resolved against the
        // keymap, which is what keeps `[` followed by a letter reaching the
        // composer instead of being eaten.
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
        // `U` redoes, and that is the Helix spelling: Helix binds redo to
        // `U` and gives `Ctrl+r` to *Insert* mode only (`insert_register`),
        // so a Normal-mode redo arm on `Ctrl+r` was never the Helix chord
        // either — it was a chord the guard block above already owned.
        //
        // Claimed even with nothing to redo, for the same reason `d` is:
        // an unclaimed `U` would escape to the composer and read as the
        // start of a word rather than "redo".
        (m, KeyCode::Char('U')) if m == none || m == shift => {
            editor_redo(state);
            BufferKey::Consumed
        }
        // `Alt-u` and `Alt-U` are Helix's `earlier` and `later`: one node back
        // and forward through the history in **creation order** — time, not
        // structure — so either can cross a fork that `u`/`U` never leave.
        // They also **report** their boundary instead of doing nothing
        // silently. See `traverse_history`.
        //
        // Three chords, because the capital has two terminal spellings and
        // they differ in the **key code**, not only in the modifier: a
        // terminal that reports the shifted glyph sends `(ALT, Char('U'))`,
        // and one that reports the modifier sends `(ALT|SHIFT, Char('U'))` or
        // `(ALT|SHIFT, Char('u'))`. `Alt-u` is `(ALT, Char('u'))` — and it
        // must not be confused with the third arm, which is the same glyph
        // under a different modifier and means the *other* direction.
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
        // Insertion entries. They move the cursor *and* hand the keyboard to
        // the document, so they return the mode the App layer must adopt.
        (m, KeyCode::Char('i')) if m == none => enter_insert(state, EditorCommand::InsertBefore),
        (m, KeyCode::Char('a')) if m == none => enter_insert(state, EditorCommand::InsertAfter),
        (m, KeyCode::Char('I')) if m == none || m == shift => {
            enter_insert(state, EditorCommand::InsertLineStart)
        }
        (m, KeyCode::Char('A')) if m == none || m == shift => {
            enter_insert(state, EditorCommand::InsertLineEnd)
        }
        // `o` and `O` are the two verbs that **write** and then change mode:
        // Helix's `open_below` / `open_above` insert a line and put the cursor
        // on it in Insert mode. They go through the shared edit funnel, so the
        // line they open is one undo step and a read-only attachment refuses
        // them the way it refuses every other writing verb.
        (m, KeyCode::Char('o')) if m == none => {
            editor_open_line(state, EditorCommand::OpenLineBelow)
        }
        (m, KeyCode::Char('O')) if m == none || m == shift => {
            editor_open_line(state, EditorCommand::OpenLineAbove)
        }
        // `:` opens the command line. Normal mode only: in Insert the colon is
        // document text, and swallowing it would make it impossible to type a
        // URL into a file.
        (m, KeyCode::Char(':')) if m == none => {
            session.presentation_mut().open_command_line("");
            BufferKey::Consumed
        }
        // `/` searches the *document*, not the command catalog. On this route
        // the composer arms bare text with `:`, so an unclaimed `/` would
        // become `:/` and resolve to nothing. Normal mode only, for the same
        // reason `:` is: in Insert a slash is document text, and swallowing
        // it would make a URL untypeable.
        (m, KeyCode::Char('/')) if m == none => {
            // The snapshot is owned, so the seed lookup does not hold a
            // borrow of the session that `run_editor_search` would need.
            let snapshot = session.try_snapshot();
            let cursor = session.presentation().cursor_byte;
            let seed = snapshot
                .and_then(|snapshot| editor::word_at(&snapshot, cursor))
                .unwrap_or_default();
            session.presentation_mut().open_search_line(&seed, true);
            if !seed.is_empty() {
                // Seeded from the word under the cursor, so the matches that
                // word already has are highlighted before the first keystroke.
                run_editor_search(state, visible_lines);
            }
            BufferKey::Consumed
        }
        // Helix `?` — the same search, walking **backwards**. It reopens the
        // line with the pattern that is already accepted rather than an empty
        // one: the gesture is "the previous one of what I just searched for",
        // and making the reader retype it would be the whole cost of the key.
        // With no accepted pattern the line opens empty, which is what the
        // reader asked for rather than a key that silently did nothing.
        (m, KeyCode::Char('?')) if m == none || m == shift => {
            let seed = session.presentation().search_line.clone();
            session.presentation_mut().open_search_line(&seed, false);
            if !seed.is_empty() {
                // One **strict** step first: `?` means "the previous one", and
                // the cursor is usually sitting on the match `/` just
                // accepted. Every later keystroke re-adopts inclusively
                // instead, so refining the pattern stays where the reader is
                // rather than walking backwards off the match.
                step_editor_search(state, false, visible_lines);
                run_editor_search(state, visible_lines);
            }
            BufferKey::Consumed
        }
        // Helix `*` / `Alt-*` — seed the search from the main selection. `*`
        // escapes the text and wraps it in `\b`, so it searches for what is
        // selected rather than for a pattern that happens to match; `Alt-*`
        // is the deliberate unescaped spelling.
        (m, KeyCode::Char('*')) if m == none || m == shift => {
            editor_search_from_selection(state, visible_lines, true);
            BufferKey::Consumed
        }
        (m, KeyCode::Char('*')) if m == alt => {
            editor_search_from_selection(state, visible_lines, false);
            BufferKey::Consumed
        }
        // `n`/`N` walk the matches an accepted `/` search left behind.
        // Claimed only while there is a search to walk, so an `n` typed with
        // no search still reaches the composer as the start of a new session
        // name rather than being eaten.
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
    // The dispatch tail: a count survives exactly two keys — the digit that
    // extends it, and a key that arms a prefix that will carry it, so `3gg`
    // and `3ge` work. Everything else takes it down on the way out: a stray
    // `3` cannot arm the gesture after it, and a key the buffer does not claim
    // ends the count rather than leaving it for the composer.
    let carries_count = state
        .session
        .as_ref()
        .is_some_and(|session| session.presentation().pending_prefix.is_pending());
    if !count_extended && !carries_count {
        clear_count(state);
    }
    settled
}

/// Run one configured editor Normal-mode action.
///
/// The same funnels the built-in Helix arms use: motions through
/// `helix_motion`, edits through `apply_helix_edit`, insert entries through
/// `enter_insert`. Nothing here writes the document directly.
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
///
/// The one call site shape for every clearing path outside the motion body —
/// see [`TuiDocumentPresentation::clear_count`] for the contract.
fn clear_count(state: &mut EditorState) {
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().clear_count();
    }
}

/// `enter_insert`'s return value: the route mode to adopt.
///
/// A read-only document deliberately refuses insertion, and this reports
/// `None` for it — switching the route into Insert over a buffer that cannot
/// be typed into is how a user ends up in a dead Insert mode with no
/// explanation.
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
        // One repeat slot, every motion overwrites it: claiming the selection
        // verbs must disarm the unimpaired ones for the same reason.
        presentation.last_unimpaired = None;
        presentation.last_selection_motion = Some(motion);
    }
}

/// Forget the repeatable motion unless `command` is itself a find.
///
/// Helix's `Alt-.` is *repeat last motion*, backed by a single slot that
/// every motion overwrites — so `f x`, `j`, `Alt-.` repeats nothing, and
/// that gap is what makes the repeat predictable rather than surprising.
/// `editor::apply_motion` records a find; everything else's job is to clear
/// the slot on the way past.
///
/// Deliberately **not** folded into `editor_motion`: that is also Insert
/// mode's cursor nudge, and an arrow inside a sentence is not a gesture
/// `Alt-.` should forget — the user is not repeating a find from there.
///
/// A paragraph motion claims the slot rather than clearing it, for the same
/// reason a find does: Helix's own description of `Alt-.` names `]` and `[`
/// as repeatable motions, and a key that works only on its own chord would be
/// narrower than the surface it belongs to. Which slot it claims, and the two
/// it clears, is the same single-slot rule the rest of this function states.
fn note_motion(state: &mut EditorState, command: EditorCommand) {
    if command.is_find_motion() {
        // A find claims the slot; clear other motions so `Alt-.` repeats the
        // latest find instead of an older paragraph motion.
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
        // One repeat slot, so a plain motion disarms the selection verbs and
        // the unimpaired ones too.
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
    // The second route a paragraph motion takes. `]p` itself and the bare
    // `j`/`k`/`h`/`l` arrive via `editor_motion`; `Alt-.` and the page keys
    // arrive here. Without this a refusal disclosed through the repeat would
    // be resolved on the probe and then discarded with it.
    lift_motion_notes(state);
    // `G` walks through here as `BufferEnd`. Same rule as `editor_motion`'s:
    // a named destination that moved records where it started.
    if editor::is_named_destination(command) {
        note_jumplist_jump(state, before);
    }
}

/// Apply a Helix verb, returning a delete/yank effect when one is requested.
///
/// Read-only handling is **narrow on purpose**: [`editor::HelixVerb::Moved`]
/// is never gated, because a reader must be able to walk around a buffer they
/// cannot write. Only the verbs that *grow* a selection are refused, and they
/// report it with the same notice every other edit verb uses. Before this,
/// `v` and `x` armed and grew selections on a read-only buffer in silence —
/// the reader saw a highlight they could not do anything with.
fn apply_helix(state: &mut EditorState, verb: editor::HelixVerb) -> editor::HelixVerbOutcome {
    if (grows_selection(&verb) || mutates_buffer(&verb)) && !editable(state) {
        state.set_notice(EditorNotice::from_error(&DocumentControllerError::ReadOnly));
        return editor::HelixVerbOutcome::Handled;
    }
    // The comment toggle is the one verb whose *target* is resolved from the
    // attachment rather than from the text: its token is the buffer's
    // grammar's, and the grammar comes from the path. Every other verb is a
    // function of the snapshot and the presentation alone.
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
        // Reported once, here, where the outcome is read — so every caller
        // gets it and no caller can forget. A verb that reports nothing and
        // changes nothing is indistinguishable from a key that was never
        // delivered.
        state.set_notice(EditorNotice::Note(reason.clone()));
    }
    outcome
}

/// Resolve one comment toggle against the attachment's own grammar.
///
/// Every refusal names what is missing, and the two syntax refusals name the
/// extension: without it a reader cannot tell a file this build cannot comment
/// from a key that never arrived — the same failure an unbound leaf is.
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

/// Apply a verb that edits the buffer, submitting its transaction.
///
/// The single place an verb's text reaches the document. Going through
/// [`submit_edit`] rather than the controller directly is what makes undo, the
/// retained-bytes bound, LSP staleness, and the selection-clearing rule apply
/// to `&`, `Alt-(` and `Alt-)` for free rather than by a second
/// implementation that could disagree about any of them.
fn apply_helix_edit(state: &mut EditorState, verb: editor::HelixVerb) -> editor::HelixVerbOutcome {
    let outcome = apply_helix(state, verb);
    match outcome {
        editor::HelixVerbOutcome::Edit(edit, note) => {
            submit_edit(state, edit);
            // **After** the submission: `submit_edit` clears the notice on
            // success, so a disclosure set before it would be erased by the very
            // edit it describes. `&` uses this to say a selection was too wide to
            // measure exactly.
            if let Some(note) = note {
                state.set_notice(EditorNotice::Note(note));
            }
            editor::HelixVerbOutcome::Handled
        }
        // The surround verbs, which leave a selection behind.
        //
        // The order matters twice over. `submit_edit` clears every selection
        // on success — a selection is a set of byte offsets into text that
        // no longer exists — so the selection the verb produced is applied
        // **after** the submission, not before. And the members are in
        // post-edit coordinates, so they can only be right once the edit has
        // landed.
        editor::HelixVerbOutcome::EditAndSelect(edit, note, selections) => {
            submit_edit(state, edit);
            if let Some(note) = note {
                state.set_notice(EditorNotice::Note(note));
            }
            if let Some(session) = state.session.as_mut() {
                let presentation = session.presentation_mut();
                presentation.selections = selections;
                // The primary is the member whose head the cursor landed on.
                // `submit_edit` has already moved the cursor to the edit's
                // `cursor_after`, so asking the set which member names that
                // offset keeps "the cursor is the primary's head" true for
                // every verb that leaves a selection behind — `Alt-J`'s spaces
                // and the surround verbs alike. Hardcoding `0` would put the
                // two out of step the moment a verb left more than one member.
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

/// Whether this verb can enlarge a held selection.
///
/// `Moved` can — extending a character selection *is* a motion — but it is
/// deliberately excluded, because refusing it would take away navigation from
/// a reader looking at a file they cannot edit. That asymmetry is the whole
/// narrow reading: growth the reader asked for is refused, growth that is a
/// side effect of moving the cursor is not.
fn grows_selection(verb: &editor::HelixVerb) -> bool {
    matches!(
        verb,
        editor::HelixVerb::SelectChar
            | editor::HelixVerb::SelectLine
            // A text object is a selection the reader asked for by name, and
            // it is refused on a read-only attachment for the same reason `v`
            // and `x` are: it enlarges what the reader holds, and a reader
            // looking at a file they cannot write has no business enlarging
            // it.
            | editor::HelixVerb::SelectObject { .. }
            // `X` widens every member to whole lines, which is growth in the
            // strict sense.
            | editor::HelixVerb::ExtendToLineBounds
            // `_` only ever narrows a member, and it is refused with the rest
            // of the shape family; one answer for the family is easier to
            // predict than a per-key rule a reader has to memorise. `Alt-x`
            // is the deliberate exception — it is navigation-like narrowing
            // and stays available on a attachment the reader cannot write.
            | editor::HelixVerb::TrimSelections
            // `s` / `Alt-s` rebuild the held set from the text under it, so
            // they enlarge a selection the reader cannot act on. Claimed by
            // the same rule as `v` and `x` rather than by a new gate.
            | editor::HelixVerb::SelectSelectionMatches { .. }
            | editor::HelixVerb::SplitSelectionOnNewlines
    )
}

/// Whether this verb writes to the buffer.
///
/// Gated on read-only alongside [`grows_selection`], and for the same reason:
/// a reader on a document they cannot write may still walk it, flip
/// selections, merge them and add cursors — none of which changes a byte — but
/// a verb that would rewrite text has to say so rather than appear to work.
fn mutates_buffer(verb: &editor::HelixVerb) -> bool {
    matches!(
        verb,
        editor::HelixVerb::AlignSelections
            | editor::HelixVerb::RotateSelectionContents { .. }
            // The three surround verbs write: they insert, remove or replace
            // delimiters. They are gated here rather than only by the shared
            // edit funnel, so a reader on a read-only attachment is told the
            // gesture is not available instead of watching it appear to work.
            | editor::HelixVerb::SurroundAdd { .. }
            | editor::HelixVerb::SurroundDelete { .. }
            | editor::HelixVerb::SurroundReplace { .. }
            // `J` / `Alt-J` rewrite the lines they cover into one, and `>` /
            // `<` insert or remove indentation on each covered line. Both are
            // edits, so a reader on a read-only attachment is told the gesture
            // is unavailable rather than watching it appear to work.
            | editor::HelixVerb::JoinLines { .. }
            | editor::HelixVerb::IndentSelection { .. }
            // `space c` / `space C` insert or remove a comment token on every
            // covered line. Gated here for the same reason the two above are:
            // a reader on a read-only attachment is told the gesture is
            // unavailable instead of watching the buffer stay put.
            | editor::HelixVerb::ToggleComments { .. }
            // `c` / `Alt-c` delete. Refusing them here rather than only at the
            // controller is what keeps the change gesture's two halves
            // together: the refusal is reported and the route never reaches
            // the point where Insert would follow.
            | editor::HelixVerb::ChangeSelection
    )
}

/// Resolve the held selection set to yankable ranges, without performing the
/// copy. The App layer owns the clipboard, so the buffer only reports the
/// ranges — the same division of labour as the delete effect.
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

/// Yank every range to `target`, in one gesture.
///
/// A failed destination is reported rather than swallowed: the selection has
/// already been dropped by the time this runs, so a silent failure would look
/// exactly like the gesture doing nothing at all.
///
/// The bytes are read **once**, here, and then offered to one destination
/// through [`publish_yank`] — so the register and the clipboard receive the
/// same text and cannot disagree about what was yanked.
fn yank_editor_ranges(app: &mut App, ranges: Vec<std::ops::Range<usize>>, target: YankTarget) {
    yank_editor_ranges_with(
        app,
        ranges,
        target,
        codegg::util::clipboard::copy_to_clipboard,
    );
}

/// The core of a yank, with the clipboard write already supplied.
///
/// `copy` is injected for the same reason [`apply_clipboard_text`] takes its
/// read: `codegg::util::clipboard` has no seam, and the only way to prove that
/// `y` still reaches the system clipboard — without a test writing to, and
/// stealing, the developer's real clipboard — is to not call it. The
/// production entry point above is the one caller that passes the real
/// function.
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

/// Send one yank's bytes where the gesture said, and report what happened.
///
/// The order is load-bearing. The register is written **first**, so a reader
/// who cannot have the clipboard still gets the text; the unnamed register
/// then mirrors a named yank (a bare `p` after `"ay` pastes what was yanked,
/// exactly as Vim's unnamed register does); and the clipboard is written last,
/// because it is the one destination that can refuse.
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
        // Never reached from the keymap — the `Alt-d`/`Alt-c` write nothing
        // and report nothing — but the arm keeps the funnel total rather than
        // inventing a destination for a target that names none.
        YankTarget::Nothing => return,
        YankTarget::Clipboard => true,
        YankTarget::Unnamed => {
            let outcome = store_register(app, RegisterName::Unnamed, text);
            note_truncation(&mut truncation, RegisterName::Unnamed, outcome);
            written = Some(RegisterName::Unnamed);
            false
        }
        YankTarget::Selected(register) => match register {
            // The blackhole writes nothing and says nothing: discarding is
            // what the reader asked for. It must not mirror into the unnamed
            // register or reach the clipboard either.
            RegisterName::Blackhole => return,
            // `/` is a projection of the search line. A yank aimed at it is a
            // stated refusal, not a write to a register that would then lie
            // about the last search.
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
                // D1(a): every `y` also keeps the system clipboard in step, so
                // a copy made here still pastes in another application.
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
        // One disclosure, not two: the named register is the one the reader
        // asked for, and its mirror is the same bytes under another name.
        truncation.get_or_insert((register, stored, requested));
    }
}

/// Record a refusal in the editor's persistent notice surface.
///
/// A successful yank needs no echo: its text is already in the selected
/// register (and, when available, the clipboard). Failures stay visible in
/// the editor instead of producing a toast for the direct keypress.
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

/// Move the cursor for an insertion entry command and switch to insert mode.
///
/// Returns [`BufferKey::EnterInsert`] when the document actually took the
/// keyboard, and `Unhandled` when it refused. A read-only attachment refuses
/// on purpose, and refusing *silently* would leave the user pressing `i` in
/// what still looks like Normal mode with no way to tell why nothing happened,
/// so the refusal is reported rather than swallowed: the status row reads
/// "read-only", and the key stays unclaimed so a reader who meant to type
/// `i` into the agent's box still gets to.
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
    // Insert mode re-places the cursor and then walks it forward with
    // everything typed, so a column remembered from before `i` describes
    // nothing by the time Normal mode comes back.
    presentation.desired_column = None;
    presentation.mode = EditorMode::Insert;
    BufferKey::EnterInsert
}

/// Open a line and hand the keyboard to the document.
///
/// `o` and `O` are the one pair of Normal-mode verbs that **write** and then
/// change mode: Helix's `open_below` / `open_above` insert a line and put the
/// cursor on it in Insert mode. The insertion is [`editor::resolve_edit`]'s
/// job — the same one `]Space` uses, differing only in `stay_insert` — so
/// this function routes through the shared edit funnel rather than computing
/// a cursor position of its own.
///
/// The difference from [`enter_insert`] is the whole point. A mode transition
/// moves the cursor and hands over the keyboard, and an attachment that cannot
/// be written simply does not take the key. An open-line verb **writes**, so
/// a refusal has to be reported the way every writing verb reports it: the
/// key is claimed and the reason is shown. Returning `Unhandled` instead would
/// put the `o` in the composer, which reads as the editor ignoring a verb it
/// owns.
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
        // The controller refused the transaction. `submit_edit` has already
        // reported why, so the key is claimed and nothing else happens: the
        // document did not change, and the keyboard stays where it was.
        return BufferKey::Consumed;
    }
    // The document took the keyboard. The App adopts Insert mode on this
    // return value, which is what keeps `App::ui_state.input_mode` and the
    // presentation's own mode in agreement — `submit_edit` wrote the
    // presentation's side of it inside the accepted branch.
    BufferKey::EnterInsert
}

pub(crate) fn dispatch_editor(app: &mut App) {
    app.open_external_editor();
}

pub(crate) fn dispatch_open_document(app: &mut App, argument: &str) {
    // `/Open <workspace-relative path>`. With no
    // argument the composer keeps the key so the user can
    // type the path after the command.
    //
    // The daemon owns the open, so the
    // TUI sends the `open_document` command and attaches the
    // response. It issues no open request of its own.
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
