//! Session handler functions for the TUI.
//!
//! Contains start/apply async command pairs for session CRUD operations,
//! tree dialog loading, message loading, template creation, share/unshare,
//! and legacy test-only synchronous handlers.

use crate::app::send_tui;
use crate::app::App;
use crate::app::Dialog;
use crate::app::SessionMutationOp;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Production start/apply pairs
// ---------------------------------------------------------------------------

/// Re-read one session's metadata after the daemon reported an update.
///
/// Fallback for id-only `CoreEvent::SessionUpdated` events (agent/model
/// selection, legacy publishers). Auto-title events carry the title itself
/// and are applied directly by the event arm without calling this.
///
/// Bounded and generation-guarded: a stale completion is dropped rather than
/// overwriting a newer title. Skipped outright when there is no active
/// project context — the daemon rejects an empty `project_id` with
/// `project_context_required`, so sending one is a guaranteed failure.
pub(crate) fn start_refresh_session(app: &mut App, session_id: String) {
    if session_id.is_empty() {
        return;
    }
    // Same source as `start_reload_sessions`: the active tab's project key,
    // never process cwd. `None` (no tab/context yet) means skip, not `""`.
    let Some(project_id) = app.active_project_key().filter(|key| !key.is_empty()) else {
        tracing::debug!(%session_id, "session refresh skipped: no active project context");
        return;
    };
    let request_id = app.dialog_state.session_refresh_request.begin();
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let requested_id = session_id.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "refresh_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionRefreshed {
                    request_id,
                    session_id: requested_id,
                    title: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            // `SessionList` is the only bounded read that returns titles; a
            // single-session read is not on the wire protocol.
            let request = codegg::core::new_request(
                format!("session-refresh-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionList {
                    project_id,
                    show_archived: true,
                    limit: 200,
                },
            );
            let completion = match core_client.request(request).await {
                Ok(CoreResponse::SessionList { sessions }) => TuiCommand::SessionRefreshed {
                    request_id,
                    title: sessions
                        .into_iter()
                        .find(|s| s.id == requested_id)
                        .map(|s| s.title),
                    session_id: requested_id,
                    error: None,
                },
                Ok(CoreResponse::Error { code, message }) => TuiCommand::SessionRefreshed {
                    request_id,
                    session_id: requested_id,
                    title: None,
                    error: Some(format!("{code}: {message}")),
                },
                Ok(_) => TuiCommand::SessionRefreshed {
                    request_id,
                    session_id: requested_id,
                    title: None,
                    error: Some("Unexpected response while refreshing a session".to_string()),
                },
                Err(error) => TuiCommand::SessionRefreshed {
                    request_id,
                    session_id: requested_id,
                    title: None,
                    error: Some(error.to_string()),
                },
            };
            Some(completion)
        },
    );
}

/// Resolve the selected session through the daemon before changing any
/// active-tab execution context. `SessionList` is project-scoped and its
/// compatibility directory is not sufficient authority for rebinding.
pub(crate) async fn load_session_activation(
    core_client: &dyn codegg::core::CoreClient,
    session_id: &str,
) -> Result<(codegg::session::Session, std::path::PathBuf), String> {
    let request = codegg::core::new_request(
        format!("session-activate-{}", uuid::Uuid::new_v4()),
        CoreRequest::SessionLoad {
            session_id: session_id.to_string(),
        },
    );
    let mut dto = match core_client
        .request(request)
        .await
        .map_err(|error| error.to_string())?
    {
        CoreResponse::Session { session } => session,
        CoreResponse::Error { code, message } => return Err(format!("{code}: {message}")),
        _ => return Err("unexpected response while loading the session".into()),
    };
    if dto.id != session_id {
        return Err("daemon returned a different session than requested".into());
    }
    let binding = dto
        .binding
        .take()
        .ok_or_else(|| "session has no resolved workspace binding".to_string())?;
    let root = binding
        .compatibility_directory
        .filter(|root| !root.is_empty())
        .ok_or_else(|| "session workspace binding has no canonical directory".to_string())?;
    if binding.binding_state.as_deref() != Some("resolved") {
        return Err("session workspace binding is unavailable".into());
    }
    if dto.project_id != binding.project_id
        || dto.workspace_id.as_deref() != Some(binding.workspace_id.as_str())
    {
        return Err("daemon returned an inconsistent session binding".into());
    }
    let root = std::path::PathBuf::from(root);
    if !root.is_absolute() {
        return Err("daemon returned a non-absolute session workspace root".into());
    }
    dto.directory = root.to_string_lossy().into_owned();
    let session = codegg::protocol_conversions::dto_to_session(dto)
        .map_err(|error| format!("invalid daemon session data: {error}"))?;
    Ok((session, root))
}

pub(crate) fn start_activate_session(app: &mut App, session_id: String) {
    if session_id.is_empty() {
        return;
    }
    let Some(tab_id) = app.active_tab_id().map(|id| id.as_str().to_owned()) else {
        app.messages_state
            .toasts
            .error("Cannot switch sessions without an active project tab");
        return;
    };
    let request_id = app.dialog_state.session_activation_request.begin();
    let core_client = app.core_client.clone();
    spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "activate_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionActivated {
                    request_id,
                    tab_id,
                    session: None,
                    workspace_root: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let (session, workspace_root, error) =
                match load_session_activation(core_client.as_ref(), &session_id).await {
                    Ok((session, root)) => (Some(session), Some(root), None),
                    Err(error) => (None, None, Some(error)),
                };
            Some(TuiCommand::SessionActivated {
                request_id,
                tab_id,
                session,
                workspace_root,
                error,
            })
        },
    );
}

pub(crate) fn apply_session_activated(
    app: &mut App,
    request_id: u64,
    tab_id: String,
    session: Option<codegg::session::Session>,
    workspace_root: Option<std::path::PathBuf>,
    error: Option<String>,
) {
    if !app
        .dialog_state
        .session_activation_request
        .finish(request_id)
    {
        return;
    }
    if app
        .active_tab_id()
        .is_none_or(|active_tab| active_tab.as_str() != tab_id)
    {
        return;
    }
    if let Some(error) = error {
        app.messages_state
            .toasts
            .error(&format!("Could not switch sessions: {error}"));
        return;
    }
    let Some(session) = session else {
        app.messages_state
            .toasts
            .error("Could not switch sessions: daemon returned no session");
        return;
    };
    let Some(root) = workspace_root.filter(|root| root.is_absolute()) else {
        app.messages_state
            .toasts
            .error("Could not switch sessions: daemon returned no canonical workspace root");
        return;
    };
    app.set_session_with_workspace_root(session, Some(root));
}

/// Apply a `SessionRefreshed` completion.
///
/// Only the title is copied. `App::set_session` is deliberately NOT used:
/// it navigates and re-arms the event stream, which would steal focus and
/// restart subscriptions on a background metadata refresh.
pub(crate) fn apply_session_refreshed(
    app: &mut App,
    request_id: u64,
    session_id: String,
    title: Option<String>,
    error: Option<String>,
) {
    if !app.dialog_state.session_refresh_request.finish(request_id) {
        return;
    }
    if let Some(error) = error {
        tracing::debug!(%error, %session_id, "session refresh failed");
        return;
    }
    let Some(title) = title else {
        return;
    };
    // Project tab labels name the PROJECT, not the session, so they must not
    // be overwritten with a session title.
    if let Some(session) = app.session_state.session.as_mut() {
        if session.id == session_id {
            session.title = title.clone();
        }
    }
    // `open_dialog(Dialog::Session)` pushes a *clone* onto the focus manager
    // and `render_dialog` paints that instance, so both copies must move or
    // the visible title stays stale. See `apply_sessions_reloaded`.
    let retitle = |dialog: &mut crate::components::dialogs::session::SessionDialog| {
        for listed in dialog.sessions.iter_mut() {
            if listed.id == session_id {
                listed.title = title.clone();
            }
        }
    };
    retitle(&mut app.dialog_state.session_dialog);
    app.focus_manager
        .with_dialog_mut::<crate::components::dialogs::session::SessionDialog, _>(
            crate::components::component::DialogType::Session,
            retitle,
        );
}

/// Assign `app.session_state.session` from a session DTO. On conversion
/// failure the previous session is kept (never wiped to `None`) and an
/// error toast is shown; returns whether the assignment happened.
fn assign_session_from_dto(app: &mut App, dto: codegg::protocol::dto::Session) -> bool {
    match codegg::protocol_conversions::dto_to_session(dto) {
        Ok(session) => {
            app.session_state.session = Some(session);
            true
        }
        Err(e) => {
            tracing::error!(error = %e, "dto_to_session conversion failed");
            app.messages_state
                .toasts
                .error(&format!("Session update failed: {e}"));
            false
        }
    }
}

pub(crate) fn start_reload_sessions(app: &mut App) {
    app.dialog_state.session_dialog.set_loading(true);
    let request_id = app.dialog_state.session_reload_request.begin();

    let core_client = app.core_client.clone();
    let project_id = app.active_project_key().unwrap_or_default();
    let show_archived = app.dialog_state.session_dialog.show_archived;
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "reload_sessions",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionsReloaded {
                    request_id,
                    sessions: Vec::new(),
                    message_counts: std::collections::HashMap::new(),
                    checkouts: std::collections::HashMap::new(),
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };

            let request = codegg::core::new_request(
                format!("session-list-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionList {
                    project_id: project_id.clone(),
                    show_archived,
                    limit: 100,
                },
            );
            let sessions = match core_client.request(request).await {
                Ok(CoreResponse::SessionList { sessions }) => sessions,
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::SessionsReloaded {
                        request_id,
                        sessions: Vec::new(),
                        message_counts: std::collections::HashMap::new(),
                        checkouts: std::collections::HashMap::new(),
                        error: Some(format!("Session list failed ({}): {}", code, message)),
                    });
                }
                Ok(_other) => {
                    return Some(TuiCommand::SessionsReloaded {
                        request_id,
                        sessions: Vec::new(),
                        message_counts: std::collections::HashMap::new(),
                        checkouts: std::collections::HashMap::new(),
                        error: Some("Unexpected core response".to_string()),
                    });
                }
                Err(e) => {
                    return Some(TuiCommand::SessionsReloaded {
                        request_id,
                        sessions: Vec::new(),
                        message_counts: std::collections::HashMap::new(),
                        checkouts: std::collections::HashMap::new(),
                        error: Some(format!("Session list error: {}", e)),
                    });
                }
            };

            // M006: the managed checkouts, so the dialog can say where
            // each session runs. A failure here is not a failure of the
            // session list: the sessions are still worth showing, they
            // just do not carry a checkout annotation.
            let checkouts = match core_client
                .request(codegg::core::new_request(
                    format!("managed-worktree-list-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ManagedWorktreeList {
                        workspace_id: None,
                        repository_id: None,
                        run_id: None,
                        include_removed: false,
                    },
                ))
                .await
            {
                Ok(CoreResponse::ManagedWorktrees { worktrees }) => worktrees
                    .into_iter()
                    .map(|worktree| {
                        (
                            worktree.path.clone(),
                            crate::components::dialogs::session::CheckoutInfo {
                                workspace_id: Some(worktree.workspace_id.clone()),
                                worktree_id: Some(worktree.worktree_id.clone()),
                                branch: worktree.branch.clone(),
                                state: Some(worktree.state.clone()),
                                health: Some(worktree.health.clone()),
                            },
                        )
                    })
                    .collect(),
                _ => std::collections::HashMap::new(),
            };

            let session_ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
            let message_counts = if session_ids.is_empty() {
                std::collections::HashMap::new()
            } else {
                let count_request = codegg::core::new_request(
                    format!("session-message-counts-{}", uuid::Uuid::new_v4()),
                    CoreRequest::SessionMessageCounts {
                        session_ids: session_ids.clone(),
                    },
                );
                match core_client.request(count_request).await {
                    Ok(CoreResponse::SessionMessageCounts { counts }) => counts,
                    _ => std::collections::HashMap::new(),
                }
            };

            Some(TuiCommand::SessionsReloaded {
                request_id,
                sessions,
                message_counts,
                checkouts,
                error: None,
            })
        },
    );
}

pub(crate) fn apply_sessions_reloaded(
    app: &mut App,
    request_id: u64,
    sessions: Vec<codegg::protocol::dto::Session>,
    message_counts: std::collections::HashMap<String, usize>,
    checkouts: std::collections::HashMap<String, crate::components::dialogs::session::CheckoutInfo>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .session_reload_request
            .fail(request_id, err.clone())
        {
            return;
        }
        app.dialog_state.session_dialog.set_loading(false);
        app.messages_state.toasts.error(&err);
        return;
    }
    if !app.dialog_state.session_reload_request.finish(request_id) {
        return;
    }
    app.dialog_state.session_dialog.set_loading(false);

    let sessions = codegg::protocol_conversions::dtos_to_sessions(sessions).unwrap_or_else(|e| {
        tracing::error!(error = %e, "dtos_to_sessions conversion failed");
        Default::default()
    });
    let counts: Vec<(String, usize)> = message_counts.into_iter().collect();
    let active_session_id = app
        .session_state
        .session
        .as_ref()
        .map(|session| session.id.clone());
    let active_workspace_id = app.active_workspace_id().map(str::to_string);
    let project_context = app
        .active_project_display_context()
        .map(|context| format!("{context} · sessions in this project"));

    // `open_dialog(Dialog::Session)` pushes a *clone* of
    // `dialog_state.session_dialog` onto the focus manager, and
    // `render_dialog` draws whichever component the focus manager holds.
    // Filling only the App-owned field therefore left the painted dialog on
    // the empty clone captured at open time, so `/sessions` always listed
    // nothing no matter how many rows the daemon returned. Fill the live
    // focus-manager instance as well.
    let apply = |dialog: &mut crate::components::dialogs::session::SessionDialog| {
        dialog.load_sessions(sessions.clone());
        dialog.set_project_context(project_context.clone());
        if let Some(session_id) = active_session_id.as_deref() {
            dialog.select_session_id(session_id);
        }
        for (id, count) in &counts {
            dialog.set_message_count(id, *count);
        }
        // M006: the checkouts are set *after* the sessions, because
        // `load_sessions` clears the dialog's side maps.
        dialog.set_checkouts(checkouts.clone());
        // M005/M012: the scope is resolved from the tab, not from the list, so
        // a session in a checkout groups under the workspace that launched it.
        dialog.set_active_scope(active_workspace_id.clone(), active_session_id.clone());
    };
    apply(&mut app.dialog_state.session_dialog);
    app.focus_manager
        .with_dialog_mut::<crate::components::dialogs::session::SessionDialog, _>(
            crate::components::component::DialogType::Session,
            apply,
        );
    app.refresh_sessions_dialog_pending_rows();
}

/// M005: arm the counted cleanup of message-less historical sessions, and
/// delete exactly those on the second press.
///
/// The count is the confirmation: the first press names it and touches
/// nothing, the second deletes those ids and no others. The active session is
/// never among them, and hiding empty rows is a view setting, not a deletion.
pub(crate) fn start_empty_cleanup(app: &mut App) {
    if app.dialog_state.session_dialog.cleanup_arm.is_some() {
        let ids = app.dialog_state.session_dialog.empty_session_ids();
        app.dialog_state.session_dialog.clear_cleanup_arm();
        if ids.is_empty() {
            app.messages_state
                .toasts
                .info("No empty sessions to delete");
            return;
        }
        let count = ids.len();
        start_bulk_delete(app, ids);
        app.messages_state
            .toasts
            .info(&format!("Deleting {count} empty session(s)"));
        return;
    }
    match app.dialog_state.session_dialog.arm_empty_cleanup() {
        Some(count) => app.messages_state.toasts.warning(&format!(
            "Press C again to delete {count} empty session(s); the active session is kept"
        )),
        None => app
            .messages_state
            .toasts
            .info("No empty sessions to delete"),
    }
    app.refresh_sessions_dialog_pending_rows();
}

pub(crate) fn next_session_mutation_id(app: &mut App) -> u64 {
    app.dialog_state.session_mutation_request.begin()
}

pub(crate) fn apply_session_mutation_finished(
    app: &mut App,
    request_id: u64,
    op: SessionMutationOp,
    _affected_ids: Vec<String>,
    message: String,
    reload_after: bool,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .session_mutation_request
            .fail(request_id, err.clone())
        {
            return;
        }
        app.messages_state.toasts.error(&err);
        return;
    }

    if !app.dialog_state.session_mutation_request.finish(request_id) {
        return;
    }
    if !message.is_empty() {
        app.messages_state.toasts.info(&message);
    }
    if op == SessionMutationOp::UndoDelete {
        app.undo_session_id = None;
        app.undo_until = None;
    }
    if reload_after {
        start_reload_sessions(app);
    }
}

pub(crate) fn start_delete_session(app: &mut App, session_id: String) {
    let request_id = next_session_mutation_id(app);
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "delete_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Delete,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("session-delete-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionDelete {
                    session_id: session_id.clone(),
                    permanent: false,
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Ack) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Delete,
                    affected_ids: vec![session_id],
                    message: "Session deleted".to_string(),
                    reload_after: true,
                    error: None,
                }),
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::Delete,
                        affected_ids: vec![session_id],
                        message: String::new(),
                        reload_after: false,
                        error: Some(format!("Session delete failed ({}): {}", code, message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Delete,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Unexpected core response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Delete,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some(format!("Session delete error: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn start_archive_session(app: &mut App, session_id: String, unarchive: bool) {
    let request_id = next_session_mutation_id(app);
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "archive_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: if unarchive {
                        SessionMutationOp::Unarchive
                    } else {
                        SessionMutationOp::Archive
                    },
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("session-archive-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionArchive {
                    session_id: session_id.clone(),
                    unarchive,
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Ack) => {
                    let msg = if unarchive {
                        "Session unarchived"
                    } else {
                        "Session archived"
                    };
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: if unarchive {
                            SessionMutationOp::Unarchive
                        } else {
                            SessionMutationOp::Archive
                        },
                        affected_ids: vec![session_id],
                        message: msg.to_string(),
                        reload_after: true,
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: if unarchive {
                            SessionMutationOp::Unarchive
                        } else {
                            SessionMutationOp::Archive
                        },
                        affected_ids: vec![session_id],
                        message: String::new(),
                        reload_after: false,
                        error: Some(format!("Session archive failed ({}): {}", code, message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: if unarchive {
                        SessionMutationOp::Unarchive
                    } else {
                        SessionMutationOp::Archive
                    },
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Unexpected core response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: if unarchive {
                        SessionMutationOp::Unarchive
                    } else {
                        SessionMutationOp::Archive
                    },
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some(format!("Session archive error: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn start_fork_session(app: &mut App, session_id: String) {
    let request_id = next_session_mutation_id(app);
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "fork_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Fork,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("session-fork-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionFork {
                    session_id: session_id.clone(),
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Ack) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Fork,
                    affected_ids: vec![session_id],
                    message: "Session forked".to_string(),
                    reload_after: true,
                    error: None,
                }),
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::Fork,
                        affected_ids: vec![session_id],
                        message: String::new(),
                        reload_after: false,
                        error: Some(format!("Session fork failed ({}): {}", code, message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Fork,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Unexpected core response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Fork,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some(format!("Session fork error: {}", e)),
                }),
            }
        },
    );
}

/// M006: launch a session into an isolated checkout.
///
/// The placement is the caller's decision: a **new** managed checkout, or
/// a named one the session may reuse. Starting a session in an existing
/// linked worktree must not create another one, so the reuse path names
/// the checkout rather than asking for a new one.
///
/// The idempotency key is generated per request. It is what makes a
/// *repeated* launch converge on the same checkout and session instead of
/// allocating a second pair; a fresh key is a fresh launch, which is what
/// pressing the key twice means.
pub(crate) fn start_session_launch(
    app: &mut App,
    project_id: String,
    intent: codegg::protocol::core::SessionLaunchIntentDto,
    parent_session_id: Option<String>,
    placement: codegg::protocol::core::SessionLaunchPlacementDto,
    idempotency_key: String,
) {
    let request_id = next_session_mutation_id(app);
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "session_launch",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Launch,
                    affected_ids: Vec::new(),
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("session-launch-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionLaunch {
                    project_id: project_id.clone(),
                    intent,
                    parent_session_id: parent_session_id.clone(),
                    placement: placement.clone(),
                    idempotency_key: idempotency_key.clone(),
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::SessionLaunch {
                    session_id,
                    branch,
                    checkout_path,
                    ..
                }) => {
                    let message = match branch {
                        Some(branch) if !branch.is_empty() => {
                            format!("Launched session {session_id} in {checkout_path} on {branch}")
                        }
                        _ => format!("Launched session {session_id} in {checkout_path}"),
                    };
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::Launch,
                        affected_ids: vec![session_id],
                        message,
                        reload_after: true,
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::Launch,
                        affected_ids: Vec::new(),
                        message: String::new(),
                        reload_after: false,
                        error: Some(format!("Session launch failed ({}): {}", code, message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Launch,
                    affected_ids: Vec::new(),
                    message: String::new(),
                    reload_after: false,
                    error: Some("Unexpected core response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Launch,
                    affected_ids: Vec::new(),
                    message: String::new(),
                    reload_after: false,
                    error: Some(format!("Session launch error: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn start_bulk_delete(app: &mut App, session_ids: Vec<String>) {
    let request_id = next_session_mutation_id(app);
    let count = session_ids.len();
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "bulk_delete",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::BulkDelete,
                    affected_ids: session_ids,
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let mut succeeded = 0usize;
            let mut failed = 0usize;
            for id in &session_ids {
                let request = codegg::core::new_request(
                    format!("session-delete-{}", uuid::Uuid::new_v4()),
                    CoreRequest::SessionDelete {
                        session_id: id.clone(),
                        permanent: true,
                    },
                );
                match core_client.request(request).await {
                    Ok(CoreResponse::Ack) => succeeded += 1,
                    Ok(CoreResponse::Error { code, message }) => {
                        tracing::warn!(
                            "failed to permanently delete session {} via core ({}): {}",
                            id,
                            code,
                            message
                        );
                        failed += 1;
                    }
                    Ok(other) => {
                        tracing::warn!(
                            "unexpected core response for permanent session delete {}: {:?}",
                            id,
                            other
                        );
                        failed += 1;
                    }
                    Err(e) => {
                        tracing::warn!(
                            "failed to permanently delete session {} via core: {}",
                            id,
                            e
                        );
                        failed += 1;
                    }
                }
            }
            let (message, error) = if failed == 0 {
                (format!("{} sessions deleted", count), None)
            } else if succeeded == 0 {
                (
                    String::new(),
                    Some(format!("Failed to delete {} sessions", count)),
                )
            } else {
                (format!("Deleted {}/{} sessions", succeeded, count), None)
            };
            Some(TuiCommand::SessionMutationFinished {
                request_id,
                op: SessionMutationOp::BulkDelete,
                affected_ids: session_ids,
                message,
                reload_after: true,
                error,
            })
        },
    );
}

pub(crate) fn start_bulk_archive(app: &mut App, session_ids: Vec<String>, unarchive: bool) {
    let request_id = next_session_mutation_id(app);
    let count = session_ids.len();
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "bulk_archive",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: if unarchive {
                        SessionMutationOp::Unarchive
                    } else {
                        SessionMutationOp::BulkArchive
                    },
                    affected_ids: session_ids,
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let mut succeeded = 0usize;
            let mut failed = 0usize;
            for id in &session_ids {
                let request = codegg::core::new_request(
                    format!("session-archive-{}", uuid::Uuid::new_v4()),
                    CoreRequest::SessionArchive {
                        session_id: id.clone(),
                        unarchive,
                    },
                );
                match core_client.request(request).await {
                    Ok(CoreResponse::Ack) => succeeded += 1,
                    Ok(CoreResponse::Error { code, message }) => {
                        tracing::warn!(
                            "failed to archive session {} via core ({}): {}",
                            id,
                            code,
                            message
                        );
                        failed += 1;
                    }
                    Ok(other) => {
                        tracing::warn!(
                            "unexpected core response for session archive {}: {:?}",
                            id,
                            other
                        );
                        failed += 1;
                    }
                    Err(e) => {
                        tracing::warn!("failed to archive session {} via core: {}", id, e);
                        failed += 1;
                    }
                }
            }
            let op_name = if unarchive { "unarchived" } else { "archived" };
            let (message, error) = if failed == 0 {
                (format!("{} sessions {}", count, op_name), None)
            } else if succeeded == 0 {
                (
                    String::new(),
                    Some(format!("Failed to {} {} sessions", op_name, count)),
                )
            } else {
                (
                    format!("{} {}/{} sessions", op_name, succeeded, count),
                    None,
                )
            };
            Some(TuiCommand::SessionMutationFinished {
                request_id,
                op: if unarchive {
                    SessionMutationOp::Unarchive
                } else {
                    SessionMutationOp::BulkArchive
                },
                affected_ids: session_ids,
                message,
                reload_after: true,
                error,
            })
        },
    );
}

pub(crate) fn start_bulk_export(app: &mut App, session_ids: Vec<String>) {
    let request_id = next_session_mutation_id(app);
    let count = session_ids.len();
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // M007-D: the daemon owns the effect. Each exported session is the
    // catalog's `export` command, and the session it acts on travels as
    // the command's argument — so a bulk export opens one `Run` per
    // exported session, which is what it did.
    let scope = crate::command_route::scope_for(app);

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "bulk_export",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::BulkExport,
                    affected_ids: session_ids,
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let mut succeeded = 0usize;
            let mut failed = 0usize;
            // M007-D: the daemon owns the effect. Each exported session is
            // the catalog's `export` command, and the session it acts on
            // travels as the command's argument — so a bulk export opens
            // one `Run` per exported session, which is what it did.
            for id in &session_ids {
                match crate::command_route::send_command(
                    &core_client,
                    scope.clone(),
                    "export",
                    "",
                    id,
                )
                .await
                {
                    Ok(CoreResponse::Json { .. }) => {
                        tracing::info!("exported session {}", id);
                        succeeded += 1;
                    }
                    Ok(CoreResponse::Error { code, message }) => {
                        tracing::warn!(
                            "failed to export session {} via core ({}): {}",
                            id,
                            code,
                            message
                        );
                        failed += 1;
                    }
                    // A refusal that never reached the effect arrives as
                    // the command execution's own result.
                    Ok(CoreResponse::CommandExecute { result }) => {
                        let (code, message) = crate::command_route::refusal_parts(&result);
                        tracing::warn!(
                            "failed to export session {} via core ({}): {}",
                            id,
                            code,
                            message
                        );
                        failed += 1;
                    }
                    Ok(other) => {
                        tracing::warn!(
                            "unexpected core response for session export {}: {:?}",
                            id,
                            other
                        );
                        failed += 1;
                    }
                    Err(e) => {
                        tracing::warn!("failed to export session {} via core: {}", id, e);
                        failed += 1;
                    }
                }
            }
            let (message, error) = if failed == 0 {
                (format!("{} sessions exported", count), None)
            } else if succeeded == 0 {
                (
                    String::new(),
                    Some(format!("Failed to export {} sessions", count)),
                )
            } else {
                (format!("Exported {}/{} sessions", succeeded, count), None)
            };
            Some(TuiCommand::SessionMutationFinished {
                request_id,
                op: SessionMutationOp::BulkExport,
                affected_ids: session_ids,
                message,
                reload_after: false,
                error,
            })
        },
    );
}

pub(crate) fn start_rename_session(app: &mut App, session_id: String, new_title: String) {
    let request_id = next_session_mutation_id(app);
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "rename_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Rename,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("session-rename-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionRename {
                    session_id: session_id.clone(),
                    new_title,
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Session { .. }) | Ok(CoreResponse::Ack) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::Rename,
                        affected_ids: vec![session_id],
                        message: "Session renamed".to_string(),
                        reload_after: true,
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::Rename,
                        affected_ids: vec![session_id],
                        message: String::new(),
                        reload_after: false,
                        error: Some(format!("Failed to rename: {}", message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Rename,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Unexpected rename response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::Rename,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some(format!("Failed to rename: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn start_undo_delete(app: &mut App, session_id: String) {
    let request_id = next_session_mutation_id(app);
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "undo_delete",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::UndoDelete,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("session-restore-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionRestore {
                    session_id: session_id.clone(),
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Session { .. }) | Ok(CoreResponse::Ack) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::UndoDelete,
                        affected_ids: vec![session_id],
                        message: "Session restored successfully".to_string(),
                        reload_after: true,
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::SessionMutationFinished {
                        request_id,
                        op: SessionMutationOp::UndoDelete,
                        affected_ids: vec![session_id],
                        message: String::new(),
                        reload_after: false,
                        error: Some(format!("Failed to restore session: {}", message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::UndoDelete,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some("Unexpected session restore response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionMutationFinished {
                    request_id,
                    op: SessionMutationOp::UndoDelete,
                    affected_ids: vec![session_id],
                    message: String::new(),
                    reload_after: false,
                    error: Some(format!("Failed to restore session: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn start_share_session(app: &mut App, session_id: String) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // M007-D: the daemon owns the effect. The session the share acts on
    // is the one the caller named, so it travels as the command's
    // argument; the scope names where the share is made.
    let scope = crate::command_route::scope_for(app);
    let argument = session_id.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "share_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::ShareSessionFinished {
                    session_id,
                    session: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            match crate::command_route::send_command(&core_client, scope, "share", "", &argument)
                .await
            {
                Ok(CoreResponse::Session { session }) => Some(TuiCommand::ShareSessionFinished {
                    session_id,
                    session: Some(session),
                    error: None,
                }),
                Ok(CoreResponse::Error { message, .. }) => Some(TuiCommand::ShareSessionFinished {
                    session_id,
                    session: None,
                    error: Some(format!("Failed to share: {}", message)),
                }),
                // A refusal that never reached the effect arrives as the
                // command execution's own result.
                Ok(CoreResponse::CommandExecute { result }) => {
                    let (_code, message) = crate::command_route::refusal_parts(&result);
                    Some(TuiCommand::ShareSessionFinished {
                        session_id,
                        session: None,
                        error: Some(format!("Failed to share: {}", message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::ShareSessionFinished {
                    session_id,
                    session: None,
                    error: Some("Unexpected share response".to_string()),
                }),
                Err(e) => Some(TuiCommand::ShareSessionFinished {
                    session_id,
                    session: None,
                    error: Some(format!("Failed to share: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn apply_share_session_finished(
    app: &mut App,
    session_id: String,
    session: Option<codegg::protocol::dto::Session>,
    error: Option<String>,
) {
    if let Some(err) = error {
        app.messages_state.toasts.error(&err);
        return;
    }
    if let Some(shared) = session {
        if !assign_session_from_dto(app, shared.clone()) {
            return;
        }
        let url = shared.share_url.unwrap_or_default();
        let mut dialog =
            crate::components::dialogs::share::ShareDialog::new(Arc::clone(&app.ui_state.theme));
        dialog.set_theme(&app.ui_state.theme);
        dialog.set_url(url);
        app.dialog_state.share_dialog = Some(dialog);
        app.open_dialog(crate::app::Dialog::Share);
    }
    let _ = session_id;
}

pub(crate) fn start_unshare_session(app: &mut App, session_id: String) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // M007-D: the daemon owns the effect. The session the unshare acts
    // on is the one the caller named, so it travels as the command's
    // argument.
    let scope = crate::command_route::scope_for(app);
    let argument = session_id.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "unshare_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::UnshareSessionFinished {
                    session_id,
                    session: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            match crate::command_route::send_command(&core_client, scope, "unshare", "", &argument)
                .await
            {
                Ok(CoreResponse::Session { session }) => Some(TuiCommand::UnshareSessionFinished {
                    session_id,
                    session: Some(session),
                    error: None,
                }),
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::UnshareSessionFinished {
                        session_id,
                        session: None,
                        error: Some(format!("Failed to unshare: {}", message)),
                    })
                }
                // A refusal that never reached the effect arrives as the
                // command execution's own result.
                Ok(CoreResponse::CommandExecute { result }) => {
                    let (_code, message) = crate::command_route::refusal_parts(&result);
                    Some(TuiCommand::UnshareSessionFinished {
                        session_id,
                        session: None,
                        error: Some(format!("Failed to unshare: {}", message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::UnshareSessionFinished {
                    session_id,
                    session: None,
                    error: Some("Unexpected unshare response".to_string()),
                }),
                Err(e) => Some(TuiCommand::UnshareSessionFinished {
                    session_id,
                    session: None,
                    error: Some(format!("Failed to unshare: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn apply_unshare_session_finished(
    app: &mut App,
    _session_id: String,
    session: Option<codegg::protocol::dto::Session>,
    error: Option<String>,
) {
    if let Some(err) = error {
        app.messages_state.toasts.error(&err);
        return;
    }
    if let Some(dto) = session {
        if !assign_session_from_dto(app, dto) {
            return;
        }
        app.messages_state.toasts.info("Session unshared");
    }
}

pub(crate) fn start_export_session(app: &mut App, session_id: String) {
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // M007-D: the daemon owns the effect. The session the export acts
    // on is the one the caller named, so it travels as the command's
    // argument.
    let scope = crate::command_route::scope_for(app);
    let argument = session_id.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "export_session",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::ExportSessionFinished {
                    session_id,
                    json: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            match crate::command_route::send_command(&core_client, scope, "export", "", &argument)
                .await
            {
                Ok(CoreResponse::Json { data: export }) => {
                    let json = serde_json::to_string_pretty(&export).unwrap_or_default();
                    Some(TuiCommand::ExportSessionFinished {
                        session_id,
                        json: Some(json),
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::ExportSessionFinished {
                        session_id,
                        json: None,
                        error: Some(format!("Failed to export: {}", message)),
                    })
                }
                // A refusal that never reached the effect arrives as the
                // command execution's own result.
                Ok(CoreResponse::CommandExecute { result }) => {
                    let (_code, message) = crate::command_route::refusal_parts(&result);
                    Some(TuiCommand::ExportSessionFinished {
                        session_id,
                        json: None,
                        error: Some(format!("Failed to export: {}", message)),
                    })
                }
                Ok(_other) => Some(TuiCommand::ExportSessionFinished {
                    session_id,
                    json: None,
                    error: Some("Unexpected export response".to_string()),
                }),
                Err(e) => Some(TuiCommand::ExportSessionFinished {
                    session_id,
                    json: None,
                    error: Some(format!("Failed to export: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn apply_export_session_finished(
    app: &mut App,
    _session_id: String,
    json: Option<String>,
    error: Option<String>,
) {
    if let Some(err) = error {
        app.messages_state.toasts.error(&err);
        return;
    }
    if let Some(json) = json {
        match codegg::util::clipboard::copy_to_clipboard(&json) {
            Ok(_) => {
                app.messages_state
                    .toasts
                    .info("Session exported to clipboard");
            }
            Err(e) => {
                app.messages_state
                    .toasts
                    .error(&format!("Clipboard error: {}", e));
            }
        }
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_open_tree_dialog(app: &mut App) {
    use crate::components::dialogs::tree::TreeNode;
    use std::collections::HashMap;

    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("Core unavailable — check daemon status with /doctor");
        return;
    };
    let Some(current_session) = app.session_state.session.clone() else {
        app.dialog_state.tree_dialog.load_nodes(Vec::new(), None);
        return;
    };

    let list_request = codegg::core::new_request(
        format!("session-tree-list-{}", uuid::Uuid::new_v4()),
        CoreRequest::SessionList {
            project_id: app.active_project_key().unwrap_or_default(),
            show_archived: true,
            limit: 1000,
        },
    );
    let sessions = match core_client.request(list_request).await {
        Ok(CoreResponse::SessionList { sessions }) => sessions,
        Ok(CoreResponse::Error { message, .. }) => {
            app.messages_state
                .toasts
                .error(&format!("Failed to load tree sessions: {}", message));
            return;
        }
        Ok(_other) => {
            app.messages_state.toasts.error("Unexpected tree response");
            return;
        }
        Err(e) => {
            app.messages_state
                .toasts
                .error(&format!("Failed to load tree sessions: {}", e));
            return;
        }
    };

    let by_id: HashMap<String, codegg::session::Session> = sessions
        .iter()
        .cloned()
        .filter_map(|s| {
            let id = s.id.clone();
            codegg::protocol_conversions::dto_to_session(s)
                .map_err(|e| tracing::error!(error = %e, "dto_to_session conversion failed"))
                .ok()
                .map(|session| (id, session))
        })
        .collect();
    let mut root_id = current_session.id.clone();
    while let Some(parent_id) = by_id.get(&root_id).and_then(|s| s.parent_id.clone()) {
        if !by_id.contains_key(&parent_id) {
            break;
        }
        root_id = parent_id;
    }

    let mut children_map: HashMap<String, Vec<codegg::session::Session>> = HashMap::new();
    for session in &sessions {
        if let Some(parent_id) = &session.parent_id {
            if let Ok(s) = codegg::protocol_conversions::dto_to_session(session.clone()) {
                children_map.entry(parent_id.clone()).or_default().push(s);
            } else {
                tracing::error!(
                    "dto_to_session conversion failed for session {}",
                    session.id
                );
            }
        }
    }

    let counts_request = codegg::core::new_request(
        format!("session-tree-counts-{}", uuid::Uuid::new_v4()),
        CoreRequest::SessionMessageCounts {
            session_ids: sessions.iter().map(|s| s.id.clone()).collect(),
        },
    );
    let counts = match core_client.request(counts_request).await {
        Ok(CoreResponse::SessionMessageCounts { counts }) => counts,
        _ => HashMap::new(),
    };

    fn build_node(
        session: &codegg::session::Session,
        depth: usize,
        current_session_id: &str,
        children_map: &HashMap<String, Vec<codegg::session::Session>>,
        counts: &HashMap<String, usize>,
    ) -> TreeNode {
        let mut children = children_map.get(&session.id).cloned().unwrap_or_default();
        children.sort_by_key(|s| s.time_updated);
        let child_nodes = children
            .iter()
            .map(|child| build_node(child, depth + 1, current_session_id, children_map, counts))
            .collect();
        TreeNode {
            id: session.id.clone(),
            session_id: session.id.clone(),
            label: session.title.clone(),
            time_updated: session.time_updated,
            message_count: counts.get(&session.id).copied(),
            is_current: session.id == current_session_id,
            is_archived: session.time_archived.is_some(),
            children: child_nodes,
            depth,
        }
    }

    let tree_nodes = if let Some(root) = by_id.get(&root_id) {
        vec![build_node(
            root,
            0,
            &current_session.id,
            &children_map,
            &counts,
        )]
    } else {
        Vec::new()
    };
    app.dialog_state
        .tree_dialog
        .load_nodes(tree_nodes, Some(current_session.id));
}

pub(crate) fn start_open_tree_dialog(app: &mut App) {
    let Some(current_session) = app.session_state.session.clone() else {
        app.dialog_state.tree_dialog.load_nodes(Vec::new(), None);
        return;
    };

    app.dialog_state
        .tree_dialog
        .load_nodes(Vec::new(), Some(current_session.id.clone()));
    app.open_dialog(crate::app::Dialog::Tree);

    let core_client = app.core_client.clone();
    let project_dir = app.active_project_key().unwrap_or_default();
    let current_session_id = current_session.id.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "open_tree_dialog",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::TreeDialogLoaded {
                    current_session_id: Some(current_session_id),
                    nodes: Vec::new(),
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };

            let list_request = codegg::core::new_request(
                format!("session-tree-list-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionList {
                    project_id: project_dir,
                    show_archived: true,
                    limit: 1000,
                },
            );
            let sessions = match core_client.request(list_request).await {
                Ok(CoreResponse::SessionList { sessions }) => sessions,
                Ok(CoreResponse::Error { message, .. }) => {
                    return Some(TuiCommand::TreeDialogLoaded {
                        current_session_id: Some(current_session_id),
                        nodes: Vec::new(),
                        error: Some(format!("Failed to load tree sessions: {}", message)),
                    });
                }
                Ok(_other) => {
                    return Some(TuiCommand::TreeDialogLoaded {
                        current_session_id: Some(current_session_id),
                        nodes: Vec::new(),
                        error: Some("Unexpected tree response".to_string()),
                    });
                }
                Err(e) => {
                    return Some(TuiCommand::TreeDialogLoaded {
                        current_session_id: Some(current_session_id),
                        nodes: Vec::new(),
                        error: Some(format!("Failed to load tree sessions: {}", e)),
                    });
                }
            };

            let counts_request = codegg::core::new_request(
                format!("session-tree-counts-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionMessageCounts {
                    session_ids: sessions.iter().map(|s| s.id.clone()).collect(),
                },
            );
            let counts = match core_client.request(counts_request).await {
                Ok(CoreResponse::SessionMessageCounts { counts }) => counts,
                _ => std::collections::HashMap::new(),
            };

            let by_id: std::collections::HashMap<String, codegg::session::Session> = sessions
                .iter()
                .cloned()
                .filter_map(|s| {
                    let id = s.id.clone();
                    codegg::protocol_conversions::dto_to_session(s)
                        .map_err(
                            |e| tracing::error!(error = %e, "dto_to_session conversion failed"),
                        )
                        .ok()
                        .map(|session| (id, session))
                })
                .collect();

            let mut root_id = current_session_id.clone();
            while let Some(parent_id) = by_id.get(&root_id).and_then(|s| s.parent_id.clone()) {
                if !by_id.contains_key(&parent_id) {
                    break;
                }
                root_id = parent_id;
            }

            let mut children_map: std::collections::HashMap<String, Vec<codegg::session::Session>> =
                std::collections::HashMap::new();
            for session in &sessions {
                if let Some(parent_id) = &session.parent_id {
                    if let Ok(s) = codegg::protocol_conversions::dto_to_session(session.clone()) {
                        children_map.entry(parent_id.clone()).or_default().push(s);
                    } else {
                        tracing::error!(
                            "dto_to_session conversion failed for session {}",
                            session.id
                        );
                    }
                }
            }

            fn build_node(
                session: &codegg::session::Session,
                depth: usize,
                current_session_id: &str,
                children_map: &std::collections::HashMap<String, Vec<codegg::session::Session>>,
                counts: &std::collections::HashMap<String, usize>,
            ) -> crate::components::dialogs::tree::TreeNode {
                use crate::components::dialogs::tree::TreeNode;
                let mut children = children_map.get(&session.id).cloned().unwrap_or_default();
                children.sort_by_key(|s| s.time_updated);
                let child_nodes = children
                    .iter()
                    .map(|child| {
                        build_node(child, depth + 1, current_session_id, children_map, counts)
                    })
                    .collect();
                TreeNode {
                    id: session.id.clone(),
                    session_id: session.id.clone(),
                    label: session.title.clone(),
                    time_updated: session.time_updated,
                    message_count: counts.get(&session.id).copied(),
                    is_current: session.id == current_session_id,
                    is_archived: session.time_archived.is_some(),
                    children: child_nodes,
                    depth,
                }
            }

            let tree_nodes = if let Some(root) = by_id.get(&root_id) {
                vec![build_node(
                    root,
                    0,
                    &current_session_id,
                    &children_map,
                    &counts,
                )]
            } else {
                Vec::new()
            };

            Some(TuiCommand::TreeDialogLoaded {
                current_session_id: Some(current_session_id),
                nodes: tree_nodes,
                error: None,
            })
        },
    );
}

pub(crate) fn apply_tree_dialog_loaded(
    app: &mut App,
    current_session_id: Option<String>,
    nodes: Vec<crate::components::dialogs::tree::TreeNode>,
    error: Option<String>,
) {
    if let Some(err) = error {
        app.messages_state.toasts.error(&err);
        return;
    }
    app.dialog_state
        .tree_dialog
        .load_nodes(nodes, current_session_id);
}

/// Who wrote a persisted transcript message.
///
/// A recorded role is authoritative. Rows written before `role` existed —
/// including every compatibility import — fall back to inferring it from the
/// parts, which cannot distinguish a plain text reply from a prompt: both are
/// a single text part, so an assistant that never called a tool used to be
/// rendered as the user's own words.
fn transcript_role(
    msg: &codegg::session::message::Message,
) -> crate::components::messages::MessageRole {
    use crate::components::messages::MessageRole;

    if let Some(role) = msg.data.role {
        return match role {
            codegg::session::message::MessageRole::User => MessageRole::User,
            codegg::session::message::MessageRole::Assistant => MessageRole::Assistant,
        };
    }

    for part in &msg.data.parts {
        match &part.data {
            codegg::session::message::PartData::Reasoning { .. }
            | codegg::session::message::PartData::ToolCall { .. } => {
                return MessageRole::Assistant;
            }
            _ => {}
        }
    }
    MessageRole::User
}

/// Convert one persisted part into its transcript rendering.
fn transcript_part(p: &codegg::session::message::PartInfo) -> crate::components::messages::MsgPart {
    use crate::components::messages::MsgPart;

    match &p.data {
        codegg::session::message::PartData::Text { text } => MsgPart::Text {
            content: text.clone(),
        },
        codegg::session::message::PartData::Reasoning { reasoning } => MsgPart::Reasoning {
            content: reasoning.clone(),
            // A reasoning block is one row until the user asks for its body
            // (M003).
            collapsed: true,
        },
        codegg::session::message::PartData::ToolCall {
            id,
            name,
            input,
            output,
            status,
        } => MsgPart::ToolCall {
            id: id.clone(),
            name: name.clone(),
            input: serde_json::to_string(input).unwrap_or_default(),
            output: output.clone().unwrap_or_default(),
            status: status.clone(),
            duration_ms: None,
            started_at: None,
            exit_code: None,
            output_lines: None,
            expanded: false,
        },
        codegg::session::message::PartData::Image { url } => MsgPart::Image {
            data_uri: url.clone(),
            alt_text: "[Image]".to_string(),
            width: 0,
            height: 0,
        },
        codegg::session::message::PartData::File { .. } => MsgPart::Text {
            content: "[File]".to_string(),
        },
    }
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_load_session_messages(app: &mut App, session_id: String) {
    use crate::components::messages::{MessageRole, MsgPart, UIMessage};

    async fn load_via_core(
        app: &mut App,
        session_id: &str,
    ) -> Option<Vec<codegg::session::message::Message>> {
        let client = app.core_client.clone()?;
        let request = codegg::core::new_request(
            uuid::Uuid::new_v4().to_string(),
            CoreRequest::SessionMessagesLoad {
                session_id: session_id.to_string(),
            },
        );
        match client.request(request).await {
            Ok(CoreResponse::SessionMessages { messages, .. }) => {
                codegg::protocol_conversions::dtos_to_messages(messages)
                    .map_err(|e| tracing::error!(error = %e, "dtos_to_messages conversion failed"))
                    .ok()
            }
            Ok(CoreResponse::Error { message, .. }) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to load messages: {}", message));
                None
            }
            Ok(CoreResponse::Ack)
            | Ok(CoreResponse::SessionList { .. })
            | Ok(CoreResponse::Session { .. })
            | Ok(CoreResponse::SessionMessageCounts { .. })
            | Ok(CoreResponse::Json { .. })
            | Ok(CoreResponse::SnapshotSession { .. })
            | Ok(CoreResponse::SnapshotDaemon { .. })
            | Ok(CoreResponse::ModelsSnapshot { .. })
            | Ok(CoreResponse::Events { .. })
            | Ok(CoreResponse::ResyncRequired { .. })
            | Ok(CoreResponse::WorkspaceList { .. })
            | Ok(CoreResponse::WorkspaceSnapshot { .. })
            | Ok(CoreResponse::WorkspaceServicesSnapshot { .. })
            | Ok(CoreResponse::WorkspaceConfigReload { .. })
            | Ok(CoreResponse::RunList { .. })
            | Ok(CoreResponse::RunGet { .. })
            | Ok(CoreResponse::RunArtifactChunk { .. })
            | Ok(CoreResponse::JobGet { .. })
            | Ok(CoreResponse::JobList { .. })
            | Ok(CoreResponse::JobAttempts { .. })
            | Ok(CoreResponse::JobCancelResult { .. })
            | Ok(CoreResponse::JobSubmitted { .. })
            | Ok(CoreResponse::JobWaited { .. })
            | Ok(CoreResponse::SchedulerSnapshot { .. })
            | Ok(CoreResponse::JobRetryStarted { .. })
            | Ok(CoreResponse::ScheduleCreated { .. })
            | Ok(CoreResponse::ScheduleList { .. })
            | Ok(CoreResponse::ScheduleGet { .. })
            | Ok(CoreResponse::SchedulePaused { .. })
            | Ok(CoreResponse::ScheduleResumed { .. })
            | Ok(CoreResponse::ScheduleDeleted { .. })
            | Ok(CoreResponse::JobRecoveryReport { .. })
            | Ok(CoreResponse::EggpoolConnectionCreated { .. })
            | Ok(CoreResponse::EggpoolConnectionStatus { .. })
            | Ok(CoreResponse::EggpoolConnectionCancelled { .. })
            | Ok(CoreResponse::ProviderConnections { .. })
            | Ok(CoreResponse::ProviderConnectionModels { .. })
            | Ok(CoreResponse::SessionSelection { .. })
            | Ok(CoreResponse::SessionSelectionUpdated { .. })
            | Ok(CoreResponse::AssetRefresh { .. })
            | Ok(CoreResponse::AssetRefreshStatus { .. })
            | Ok(CoreResponse::AssetRefreshCapabilities { .. }) => None,
            Ok(_) => None,
            Err(e) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to load messages: {}", e));
                None
            }
        }
    }

    app.messages_state.messages.clear();

    let messages = if app.core_client.is_some() {
        match load_via_core(app, &session_id).await {
            Some(messages) => messages,
            None => return,
        }
    } else {
        app.messages_state
            .toasts
            .error("Core unavailable — check daemon status with /doctor");
        return;
    };

    for msg in messages {
        let role = transcript_role(&msg);
        let parts: Vec<MsgPart> = msg.data.parts.iter().map(transcript_part).collect();

        if !parts.is_empty() || role == MessageRole::Assistant {
            app.messages_state.messages.messages.push(UIMessage {
                role,
                parts,
                timestamp: None,
                is_plan_mode: None,
            });
        }
    }
}

pub(crate) fn start_load_session_messages(app: &mut App, session_id: String) {
    app.messages_state.toasts.info("Loading messages...");
    let request_id = app.dialog_state.session_messages_request.begin();

    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let sid = session_id.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "load_session_messages",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::SessionMessagesLoaded {
                    request_id,
                    session_id: sid,
                    messages: Vec::new(),
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };

            let request = codegg::core::new_request(
                uuid::Uuid::new_v4().to_string(),
                CoreRequest::SessionMessagesLoad {
                    session_id: sid.clone(),
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::SessionMessages { messages, .. }) => {
                    let messages = codegg::protocol_conversions::dtos_to_messages(messages)
                        .unwrap_or_else(|e| {
                            tracing::error!(error = %e, "dtos_to_messages conversion failed");
                            Default::default()
                        });
                    Some(TuiCommand::SessionMessagesLoaded {
                        request_id,
                        session_id: sid,
                        messages,
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::SessionMessagesLoaded {
                        request_id,
                        session_id: sid,
                        messages: Vec::new(),
                        error: Some(format!("Failed to load messages: {}", message)),
                    })
                }
                Ok(_) => Some(TuiCommand::SessionMessagesLoaded {
                    request_id,
                    session_id: sid,
                    messages: Vec::new(),
                    error: Some("Unexpected response".to_string()),
                }),
                Err(e) => Some(TuiCommand::SessionMessagesLoaded {
                    request_id,
                    session_id: sid,
                    messages: Vec::new(),
                    error: Some(format!("Failed to load messages: {}", e)),
                }),
            }
        },
    );
}

pub(crate) fn apply_session_messages_loaded(
    app: &mut App,
    request_id: u64,
    session_id: String,
    messages: Vec<codegg::session::message::Message>,
    error: Option<String>,
) {
    use crate::components::messages::{MessageRole, MsgPart, UIMessage};

    if let Some(err) = error {
        if !app
            .dialog_state
            .session_messages_request
            .fail(request_id, err.clone())
        {
            return;
        }
        app.messages_state.toasts.error(&err);
        return;
    }
    if !app.dialog_state.session_messages_request.finish(request_id) {
        return;
    }

    // Only update messages if this is still the active session
    if app.session_state.session.as_ref().map(|s| s.id.as_str()) != Some(&session_id) {
        return;
    }

    // An empty authoritative load must not destroy unsynced local state.
    //
    // A brand-new session returns zero rows: nothing has been persisted for it
    // yet, because the turn that would write the first one has not finished.
    // Clearing unconditionally erased the prompt the user had just sent, so the
    // transcript went blank mid-turn and looked like the message was lost. A
    // genuinely empty session has no local rows to protect, so skipping the
    // clear here cannot leave a stale transcript behind.
    if !messages.is_empty() || app.messages_state.messages.messages.is_empty() {
        app.messages_state.messages.clear();
    }

    for msg in messages {
        let role = transcript_role(&msg);
        let parts: Vec<MsgPart> = msg.data.parts.iter().map(transcript_part).collect();

        if !parts.is_empty() || role == MessageRole::Assistant {
            app.messages_state.messages.messages.push(UIMessage {
                role,
                parts,
                timestamp: None,
                is_plan_mode: None,
            });
        }
    }
}

/// Start a user-initiated new session (Ctrl+N, `/new`).
///
/// This is the fix for "Ctrl+N does nothing": the old handler only cleared
/// The draft entry point behind Ctrl+N, /new and a fresh launch.
///
/// It writes no durable row: the tab keeps its project and workspace
/// binding, and the first prompt creates the session through the lazy
/// path. This is the M005 reversal of eager creation, which wrote an empty
/// "Untitled" row on every launch and every keypress.
pub(crate) fn start_new_session(app: &mut App) {
    app.begin_draft_session();
    app.messages_state
        .toasts
        .info("New session — the first prompt creates it");
}

/// Apply a `NewSessionCreated` completion. Stale completions (mismatched
/// request id) are ignored so a slow creation cannot clobber a newer session.
pub(crate) fn apply_new_session_created(
    app: &mut App,
    request_id: u64,
    session: Option<codegg::protocol::dto::Session>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .new_session_request
            .fail(request_id, err.clone())
        {
            return;
        }
        app.messages_state
            .toasts
            .error(&format!("Failed to start a new session: {err}"));
        return;
    }
    if !app.dialog_state.new_session_request.finish(request_id) {
        return;
    }
    let Some(session) = session else {
        return;
    };
    // Creation returns a compatibility DTO; resolve the durable binding
    // before making the new session the tab's execution context.
    start_activate_session(app, session.id);
}

pub(crate) fn start_create_from_template(
    app: &mut App,
    _key: String,
    template: codegg::config::schema::SessionTemplate,
) {
    let request_id = app.dialog_state.template_create_request.begin();
    let core_client = app.core_client.clone();
    let project_dir = app.active_workspace_root().unwrap_or_default();
    let project_id = app.active_project_key().unwrap_or_default();
    let template_name = template.name.clone();
    let agent = template.agent.clone();
    let model = template.model.clone();
    let tx = app.tui_cmd_tx.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "create_from_template",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::TemplateSessionCreated {
                    request_id,
                    session: None,
                    agent,
                    model,
                    template_name,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            let request = codegg::core::new_request(
                format!("session-create-template-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionCreateFromTemplate {
                    template: codegg::protocol_conversions::session_template_to_dto(template)
                        .unwrap_or_default(),
                    project_id: Some(project_id),
                    directory: project_dir.to_string_lossy().into_owned(),
                    workspace_id: None,
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Session { session }) => Some(TuiCommand::TemplateSessionCreated {
                    request_id,
                    session: Some(session),
                    agent,
                    model,
                    template_name,
                    error: None,
                }),
                Ok(CoreResponse::Error { message, .. }) => {
                    Some(TuiCommand::TemplateSessionCreated {
                        request_id,
                        session: None,
                        agent,
                        model,
                        template_name,
                        error: Some(message),
                    })
                }
                Ok(_other) => Some(TuiCommand::TemplateSessionCreated {
                    request_id,
                    session: None,
                    agent,
                    model,
                    template_name,
                    error: Some("Unexpected core response".to_string()),
                }),
                Err(e) => Some(TuiCommand::TemplateSessionCreated {
                    request_id,
                    session: None,
                    agent,
                    model,
                    template_name,
                    error: Some(e.to_string()),
                }),
            }
        },
    );
}

pub(crate) fn apply_template_session_created(
    app: &mut App,
    request_id: u64,
    session: Option<codegg::protocol::dto::Session>,
    agent: Option<String>,
    model: Option<String>,
    template_name: String,
    error: Option<String>,
) {
    if let Some(err) = error {
        if !app
            .dialog_state
            .template_create_request
            .fail(request_id, err.clone())
        {
            return;
        }
        app.messages_state
            .toasts
            .error(&format!("Failed to create session from template: {}", err));
        return;
    }
    if !app.dialog_state.template_create_request.finish(request_id) {
        return;
    }
    let Some(session) = session else {
        return;
    };
    start_activate_session(app, session.id.clone());

    if let Some(agent_name) = agent {
        if let Some(idx) = app
            .agent_state
            .agents
            .iter()
            .position(|a| a.name == agent_name)
        {
            app.agent_state.current_agent = idx;
        }
    }
    if let Some(model_name) = model {
        if let Some(idx) = app.agent_state.models.iter().position(|m| m == &model_name) {
            app.agent_state.current_model = model_name.clone();
            app.agent_state.model_idx = idx;
        }
    }

    if let Some(ref tx) = app.tui_cmd_tx {
        let session_id = session.id.clone();
        if let Err(error) = tx.try_send(TuiCommand::LoadSessionMessages {
            session_id: session_id.clone(),
        }) {
            tracing::debug!(%session_id, ?error, "failed to queue session message load");
        }
    }
    app.messages_state.toasts.info(&format!(
        "Session '{}' created from template",
        template_name
    ));
}

#[allow(dead_code)]
#[cfg(test)]
pub(crate) async fn handle_create_from_template(
    app: &mut App,
    _key: String,
    template: codegg::config::schema::SessionTemplate,
) {
    let project_dir = app.active_workspace_root().unwrap_or_default();
    let project_id = app.active_project_key().unwrap_or_default();
    let template_name = template.name.clone();
    let agent = template.agent.clone();
    let model = template.model.clone();
    let created = if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-create-template-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionCreateFromTemplate {
                template: codegg::protocol_conversions::session_template_to_dto(template.clone())
                    .unwrap_or_default(),
                project_id: Some(project_id),
                directory: project_dir.to_string_lossy().into_owned(),
                workspace_id: None,
            },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Session { session }) => Ok(session),
            Ok(CoreResponse::Error { message, .. }) => Err(message),
            Ok(_other) => Err("Unexpected core response".to_string()),
            Err(e) => Err(e.to_string()),
        }
    } else {
        Err("Core unavailable — check daemon status with /doctor".to_string())
    };
    match created {
        Ok(session) => {
            if !assign_session_from_dto(app, session.clone()) {
                return;
            }
            app.ui_state
                .routes
                .navigate_to(crate::Route::Session(session.id.clone()));

            if let Some(agent_name) = agent {
                if let Some(idx) = app
                    .agent_state
                    .agents
                    .iter()
                    .position(|a| a.name == agent_name)
                {
                    app.agent_state.current_agent = idx;
                }
            }

            if let Some(model_name) = model {
                if let Some(idx) = app.agent_state.models.iter().position(|m| m == &model_name) {
                    app.agent_state.current_model = model_name.clone();
                    app.agent_state.model_idx = idx;
                }
            }

            if let Some(ref tx) = app.tui_cmd_tx {
                let session_id = session.id.clone();
                if let Err(error) = tx.try_send(TuiCommand::LoadSessionMessages {
                    session_id: session_id.clone(),
                }) {
                    tracing::debug!(%session_id, ?error, "failed to queue session message load");
                }
            }

            app.messages_state.toasts.info(&format!(
                "Session '{}' created from template",
                template_name
            ));
        }
        Err(e) => {
            app.messages_state
                .toasts
                .error(&format!("Failed to create session from template: {}", e));
        }
    }
}

// ---------------------------------------------------------------------------
// Legacy test-only handlers
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn reload_sessions(app: &mut App) {
    use std::collections::HashMap;

    let project_id = app.active_project_key().unwrap_or_default();
    let show_archived = app.dialog_state.session_dialog.show_archived;

    app.dialog_state.session_dialog.set_loading(true);

    let sessions = if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-list-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionList {
                project_id: project_id.clone(),
                show_archived,
                limit: 100,
            },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::SessionList { sessions }) => sessions,
            Ok(CoreResponse::Error { code, message }) => {
                tracing::warn!("failed to load sessions via core ({}): {}", code, message);
                return;
            }
            Ok(other) => {
                tracing::warn!("unexpected core response for session list: {:?}", other);
                return;
            }
            Err(e) => {
                tracing::warn!("failed to load sessions via core: {}", e);
                return;
            }
        }
    } else {
        tracing::warn!("core client unavailable for session list");
        return;
    };

    let session_ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
    let message_counts: HashMap<String, usize> = if session_ids.is_empty() {
        HashMap::new()
    } else if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-message-counts-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionMessageCounts {
                session_ids: session_ids.clone(),
            },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::SessionMessageCounts { counts }) => counts,
            Ok(CoreResponse::Error { code, message }) => {
                tracing::warn!(
                    "failed to load session message counts via core ({}): {}",
                    code,
                    message
                );
                HashMap::new()
            }
            Ok(other) => {
                tracing::warn!(
                    "unexpected core response for session message counts: {:?}",
                    other
                );
                HashMap::new()
            }
            Err(e) => {
                tracing::warn!("failed to load session message counts via core: {}", e);
                HashMap::new()
            }
        }
    } else {
        tracing::warn!("core client unavailable for session message counts");
        HashMap::new()
    };

    app.dialog_state.session_dialog.load_sessions(
        codegg::protocol_conversions::dtos_to_sessions(sessions).unwrap_or_else(|e| {
            tracing::error!(error = %e, "dtos_to_sessions conversion failed");
            Default::default()
        }),
    );
    for (id, count) in message_counts {
        app.dialog_state
            .session_dialog
            .set_message_count(&id, count);
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_delete_session(app: &mut App, session_id: String) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-delete-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionDelete {
                session_id: session_id.clone(),
                permanent: false,
            },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Ack) => {}
            Ok(CoreResponse::Error { code, message }) => {
                tracing::warn!("failed to delete session via core ({}): {}", code, message);
            }
            Ok(other) => {
                tracing::warn!("unexpected core response for session delete: {:?}", other);
            }
            Err(e) => {
                tracing::warn!("failed to delete session via core: {}", e);
            }
        }
    } else {
        tracing::warn!("core client unavailable for delete session");
    }
    app.messages_state.toasts.info("Session deleted");
    reload_sessions(app).await;
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_archive_session(app: &mut App, session_id: String, unarchive: bool) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-archive-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionArchive {
                session_id: session_id.clone(),
                unarchive,
            },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Ack) => {}
            Ok(CoreResponse::Error { code, message }) => {
                tracing::warn!("failed to archive session via core ({}): {}", code, message);
            }
            Ok(other) => {
                tracing::warn!("unexpected core response for session archive: {:?}", other);
            }
            Err(e) => {
                tracing::warn!("failed to archive session via core: {}", e);
            }
        }
    } else {
        tracing::warn!("core client unavailable for archive session");
    }
    let msg = if unarchive {
        "Session unarchived"
    } else {
        "Session archived"
    };
    app.messages_state.toasts.info(msg);
    reload_sessions(app).await;
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_fork_session(app: &mut App, session_id: String) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-fork-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionFork {
                session_id: session_id.clone(),
            },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Ack) => {}
            Ok(CoreResponse::Error { code, message }) => {
                tracing::warn!("failed to fork session via core ({}): {}", code, message);
            }
            Ok(other) => {
                tracing::warn!("unexpected core response for session fork: {:?}", other);
            }
            Err(e) => {
                tracing::warn!("failed to fork session via core: {}", e);
            }
        }
    } else {
        tracing::warn!("core client unavailable for fork session");
    }
    app.messages_state.toasts.info("Session forked");
    reload_sessions(app).await;
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_bulk_delete(app: &mut App, session_ids: Vec<String>) {
    let count = session_ids.len();
    if let Some(core_client) = app.core_client.clone() {
        for id in &session_ids {
            let request = codegg::core::new_request(
                format!("session-delete-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionDelete {
                    session_id: id.clone(),
                    permanent: true,
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Ack) => {}
                Ok(CoreResponse::Error { code, message }) => {
                    tracing::warn!(
                        "failed to permanently delete session {} via core ({}): {}",
                        id,
                        code,
                        message
                    );
                }
                Ok(other) => {
                    tracing::warn!(
                        "unexpected core response for permanent session delete {}: {:?}",
                        id,
                        other
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        "failed to permanently delete session {} via core: {}",
                        id,
                        e
                    );
                }
            }
        }
    } else {
        tracing::warn!("core client unavailable for bulk delete");
    }
    app.messages_state
        .toasts
        .info(&format!("{} sessions deleted", count));
    reload_sessions(app).await;
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_bulk_archive(app: &mut App, session_ids: Vec<String>, unarchive: bool) {
    let count = session_ids.len();
    if let Some(core_client) = app.core_client.clone() {
        for id in &session_ids {
            let request = codegg::core::new_request(
                format!("session-archive-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionArchive {
                    session_id: id.clone(),
                    unarchive,
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Ack) => {}
                Ok(CoreResponse::Error { code, message }) => {
                    tracing::warn!(
                        "failed to archive session {} via core ({}): {}",
                        id,
                        code,
                        message
                    );
                }
                Ok(other) => {
                    tracing::warn!(
                        "unexpected core response for session archive {}: {:?}",
                        id,
                        other
                    );
                }
                Err(e) => {
                    tracing::warn!("failed to archive session {} via core: {}", id, e);
                }
            }
        }
    } else {
        tracing::warn!("core client unavailable for bulk archive");
    }
    let msg = if unarchive {
        format!("{} sessions unarchived", count)
    } else {
        format!("{} sessions archived", count)
    };
    app.messages_state.toasts.info(&msg);
    reload_sessions(app).await;
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_bulk_export(app: &mut App, session_ids: Vec<String>) {
    let count = session_ids.len();
    if let Some(core_client) = app.core_client.clone() {
        for id in &session_ids {
            let request = codegg::core::new_request(
                format!("session-export-{}", uuid::Uuid::new_v4()),
                CoreRequest::SessionExport {
                    session_id: id.clone(),
                },
            );
            match core_client.request(request).await {
                Ok(CoreResponse::Json { .. }) => tracing::info!("exported session {}", id),
                Ok(CoreResponse::Error { code, message }) => {
                    tracing::warn!(
                        "failed to export session {} via core ({}): {}",
                        id,
                        code,
                        message
                    )
                }
                Ok(other) => tracing::warn!(
                    "unexpected core response for session export {}: {:?}",
                    id,
                    other
                ),
                Err(e) => tracing::warn!("failed to export session {} via core: {}", id, e),
            }
        }
    } else {
        tracing::warn!("core client unavailable for bulk export");
    }
    app.messages_state
        .toasts
        .info(&format!("{} sessions exported", count));
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_share_session(app: &mut App, session_id: String) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-share-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionShare { session_id },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Session { session: shared }) => {
                if !assign_session_from_dto(app, shared.clone()) {
                    return;
                }
                let url = shared.share_url.unwrap_or_default();
                let mut dialog = crate::components::dialogs::share::ShareDialog::new(Arc::clone(
                    &app.ui_state.theme,
                ));
                dialog.set_theme(&app.ui_state.theme);
                dialog.set_url(url);
                app.dialog_state.share_dialog = Some(dialog);
                app.open_dialog(crate::app::Dialog::Share);
            }
            Ok(CoreResponse::Error { message, .. }) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to share: {}", message));
            }
            Ok(_other) => {
                app.messages_state.toasts.error("Unexpected share response");
            }
            Err(e) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to share: {}", e));
            }
        }
    } else {
        app.messages_state
            .toasts
            .error("Core unavailable — check daemon status with /doctor");
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_unshare_session(app: &mut App, session_id: String) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-unshare-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionUnshare { session_id },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Session { session }) => {
                if !assign_session_from_dto(app, session) {
                    return;
                }
                app.messages_state.toasts.info("Session unshared");
            }
            Ok(CoreResponse::Error { message, .. }) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to unshare: {}", message));
            }
            Ok(_other) => {
                app.messages_state
                    .toasts
                    .error("Unexpected unshare response");
            }
            Err(e) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to unshare: {}", e));
            }
        }
    } else {
        app.messages_state
            .toasts
            .error("Core unavailable — check daemon status with /doctor");
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_export_session(app: &mut App, session_id: String) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-export-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionExport { session_id },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Json { data: export }) => {
                let json = serde_json::to_string_pretty(&export).unwrap_or_default();
                match codegg::util::clipboard::copy_to_clipboard(&json) {
                    Ok(_) => {
                        app.messages_state
                            .toasts
                            .info("Session exported to clipboard");
                    }
                    Err(e) => {
                        app.messages_state
                            .toasts
                            .error(&format!("Clipboard error: {}", e));
                    }
                }
            }
            Ok(CoreResponse::Error { message, .. }) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to export: {}", message));
            }
            Ok(_other) => {
                app.messages_state
                    .toasts
                    .error("Unexpected export response");
            }
            Err(e) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to export: {}", e));
            }
        }
    } else {
        app.messages_state
            .toasts
            .error("Core unavailable — check daemon status with /doctor");
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_rename_session(app: &mut App, session_id: String, new_title: String) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-rename-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionRename {
                session_id,
                new_title,
            },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Session { session }) => {
                if !assign_session_from_dto(app, session) {
                    return;
                }
                app.messages_state.toasts.info("Session renamed");
            }
            Ok(CoreResponse::Error { message, .. }) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to rename: {}", message));
            }
            Ok(_other) => {
                app.messages_state
                    .toasts
                    .error("Unexpected rename response");
            }
            Err(e) => {
                app.messages_state
                    .toasts
                    .error(&format!("Failed to rename: {}", e));
            }
        }
    } else {
        app.messages_state
            .toasts
            .error("Core unavailable — check daemon status with /doctor");
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn handle_undo_delete(app: &mut App, session_id: String) {
    if let Some(core_client) = app.core_client.clone() {
        let request = codegg::core::new_request(
            format!("session-restore-{}", uuid::Uuid::new_v4()),
            CoreRequest::SessionRestore { session_id },
        );
        match core_client.request(request).await {
            Ok(CoreResponse::Session { .. }) | Ok(CoreResponse::Ack) => {
                app.messages_state
                    .toasts
                    .success("Session restored successfully");
                reload_sessions(app).await;
            }
            Ok(CoreResponse::Error { message, .. }) => {
                tracing::error!("Failed to restore session: {}", message);
                app.messages_state
                    .toasts
                    .error(&format!("Restore failed: {}", message));
            }
            Ok(other) => {
                tracing::error!("Unexpected session restore response: {:?}", other);
                app.messages_state
                    .toasts
                    .error("Restore failed: unexpected response");
            }
            Err(e) => {
                tracing::error!("Failed to restore session: {}", e);
                app.messages_state
                    .toasts
                    .error(&format!("Restore failed: {}", e));
            }
        }
    } else {
        tracing::warn!("No core client available for undo");
    }
    app.undo_session_id = None;
    app.undo_until = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound_session(
        session_id: &str,
        project_id: &str,
        workspace_id: &str,
        root: &str,
    ) -> codegg::session::Session {
        codegg::session::Session {
            id: session_id.to_string(),
            project_id: project_id.to_string(),
            workspace_id: Some(workspace_id.to_string()),
            directory: root.to_string(),
            title: session_id.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn session_activation_rebinds_a_b_a_to_authoritative_worktree_roots() {
        let mut app = crate::app::App::new_for_testing("/workspace/a".to_string());
        let tab_id = app.active_tab_id().unwrap().as_str().to_owned();
        let in_flight_context = app.project_execution_context().unwrap();

        for (session_id, workspace_id, root) in [
            ("session-a", "workspace-a", "/workspace/a"),
            ("session-b", "workspace-b", "/worktrees/feature"),
            ("session-a", "workspace-a", "/workspace/a"),
        ] {
            let request_id = app.dialog_state.session_activation_request.begin();
            apply_session_activated(
                &mut app,
                request_id,
                tab_id.clone(),
                Some(bound_session(
                    session_id,
                    "project-shared",
                    workspace_id,
                    root,
                )),
                Some(std::path::PathBuf::from(root)),
                None,
            );
            let context = app.project_execution_context().unwrap();
            assert_eq!(context.session_id.as_deref(), Some(session_id));
            assert_eq!(context.project_id.as_deref(), Some("project-shared"));
            assert_eq!(context.workspace_id.as_deref(), Some(workspace_id));
            assert_eq!(context.workspace_root, std::path::PathBuf::from(root));
            assert_eq!(
                in_flight_context.workspace_root,
                std::path::PathBuf::from("/workspace/a"),
                "an already-captured execution context must remain bound to A"
            );
        }
    }

    #[test]
    fn session_activation_changes_projects_only_from_a_daemon_binding() {
        let mut app = crate::app::App::new_for_testing("/workspace/a".to_string());
        let tab_id = app.active_tab_id().unwrap().as_str().to_owned();
        let request_id = app.dialog_state.session_activation_request.begin();
        apply_session_activated(
            &mut app,
            request_id,
            tab_id,
            Some(bound_session(
                "session-c",
                "project-c",
                "workspace-c",
                "/workspace/c",
            )),
            Some(std::path::PathBuf::from("/workspace/c")),
            None,
        );
        let context = app.project_execution_context().unwrap();
        assert_eq!(context.project_id.as_deref(), Some("project-c"));
        assert_eq!(context.workspace_id.as_deref(), Some("workspace-c"));
        assert_eq!(
            context.workspace_root,
            std::path::PathBuf::from("/workspace/c")
        );
    }

    #[test]
    fn stale_or_unbound_session_activation_does_not_retarget_tab() {
        let mut app = crate::app::App::new_for_testing("/workspace/a".to_string());
        let tab_id = app.active_tab_id().unwrap().as_str().to_owned();
        let current = app.dialog_state.session_activation_request.begin();
        let _newer = app.dialog_state.session_activation_request.begin();
        assert!(app.project_execution_context().is_err());
        apply_session_activated(
            &mut app,
            current,
            tab_id.clone(),
            Some(bound_session(
                "stale",
                "project-b",
                "workspace-b",
                "/workspace/b",
            )),
            Some(std::path::PathBuf::from("/workspace/b")),
            None,
        );
        assert_eq!(
            app.project_tabs.active().unwrap().workspace_root,
            Some(std::path::PathBuf::from("/workspace/a"))
        );
        assert!(app.project_execution_context().is_err());

        let current = app.dialog_state.session_activation_request.request_id();
        apply_session_activated(
            &mut app,
            current,
            tab_id,
            Some(codegg::session::Session {
                id: "legacy-unbound".into(),
                ..Default::default()
            }),
            None,
            Some("session has no resolved workspace binding".into()),
        );
        assert_eq!(
            app.project_execution_context().unwrap().workspace_root,
            std::path::PathBuf::from("/workspace/a")
        );
        assert!(app
            .messages_state
            .toasts
            .history()
            .any(|toast| toast.message.contains("no resolved workspace binding")));
    }

    #[tokio::test]
    async fn activation_uses_session_load_and_ignores_the_compatibility_locator() {
        use async_trait::async_trait;
        use std::sync::Mutex;

        struct ActivationClient(Mutex<Option<CoreRequest>>);

        #[async_trait]
        impl codegg::core::CoreClient for ActivationClient {
            async fn request(
                &self,
                request: codegg::protocol::core::RequestEnvelope<CoreRequest>,
            ) -> Result<CoreResponse, codegg::error::AppError> {
                let session_id = match request.payload {
                    CoreRequest::SessionLoad { session_id } => {
                        *self.0.lock().unwrap() = Some(CoreRequest::SessionLoad {
                            session_id: session_id.clone(),
                        });
                        session_id
                    }
                    other => panic!("unexpected request: {other:?}"),
                };
                Ok(CoreResponse::Session {
                    session: codegg::protocol::dto::Session {
                        id: session_id,
                        project_id: "project-b".into(),
                        workspace_id: Some("workspace-b".into()),
                        directory: "/stale/list/locator".into(),
                        binding: Some(codegg::protocol::dto::SessionBindingDto {
                            project_id: "project-b".into(),
                            workspace_id: "workspace-b".into(),
                            repository_id: Some("repository-b".into()),
                            binding_state: Some("resolved".into()),
                            binding_revision: Some(2),
                            compatibility_directory: Some("/worktrees/feature".into()),
                        }),
                        ..Default::default()
                    },
                })
            }

            fn subscribe(
                &self,
            ) -> tokio::sync::mpsc::Receiver<
                codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
            > {
                let (_tx, rx) = tokio::sync::mpsc::channel(1);
                rx
            }
        }

        let client = ActivationClient(Mutex::new(None));
        let (session, root) = load_session_activation(&client, "session-b").await.unwrap();
        assert_eq!(session.directory, "/worktrees/feature");
        assert_eq!(root, std::path::PathBuf::from("/worktrees/feature"));
        assert!(matches!(
            client.0.lock().unwrap().as_ref(),
            Some(CoreRequest::SessionLoad { session_id }) if session_id == "session-b"
        ));
    }

    /// `/sessions` painted nothing because `open_dialog` pushes a *clone*
    /// of `dialog_state.session_dialog` onto the focus manager, while the
    /// reload path only filled the App-owned field. `render_dialog` draws
    /// whichever instance the focus manager holds, so the user always saw
    /// the empty snapshot captured at open time. Both instances must
    /// receive the rows.
    #[test]
    fn reload_fills_the_painted_focus_manager_instance() {
        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        app.open_dialog(crate::Dialog::Session);

        let session = codegg::protocol::dto::Session {
            id: "session-under-test-0001".to_string(),
            title: "ZZZ-unique-session-title".to_string(),
            ..Default::default()
        };
        let mut counts = std::collections::HashMap::new();
        counts.insert(session.id.clone(), 7usize);

        let request_id = app.dialog_state.session_reload_request.begin();
        apply_sessions_reloaded(
            &mut app,
            request_id,
            vec![session],
            counts,
            Default::default(),
            None,
        );

        assert_eq!(
            app.dialog_state.session_dialog.session_count(),
            1,
            "App-owned dialog was not filled"
        );
        assert!(app
            .dialog_state
            .session_dialog
            .project_context
            .as_deref()
            .is_some_and(|context| context.contains("sessions in this project")));

        let painted = app
            .focus_manager
            .with_dialog::<crate::components::dialogs::session::SessionDialog, _>(
                crate::components::component::DialogType::Session,
                |dialog| dialog.session_count(),
            )
            .expect("session dialog is on the focus stack");
        assert_eq!(
            painted, 1,
            "the painted focus-manager clone is empty; the user sees no sessions"
        );
    }

    /// The toggles must reach the painted clone, not just the App-owned copy.
    #[test]
    fn scope_and_empty_toggles_reach_the_painted_dialog() {
        use crate::components::component::DialogType;
        use crate::components::dialogs::session::{SessionDialog, SessionScope};

        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        app.open_dialog(crate::Dialog::Session);

        app.process_msg(crate::app::TuiMsg::ToggleSessionScope);
        app.process_msg(crate::app::TuiMsg::ToggleSessionShowEmpty);

        assert_eq!(
            app.dialog_state.session_dialog.scope,
            SessionScope::Project,
            "the App-owned dialog carries the new scope"
        );
        let painted = app
            .focus_manager
            .with_dialog::<SessionDialog, _>(DialogType::Session, |dialog| {
                (dialog.scope, dialog.show_empty)
            })
            .expect("session dialog is on the focus stack");
        assert_eq!(
            painted,
            (SessionScope::Project, true),
            "the painted clone must carry both toggles"
        );
    }

    /// Reopening must not leave the previous rows visible under the
    /// "loading" placeholder, and a second reload must replace rather than
    /// accumulate.
    #[test]
    fn reload_is_idempotent_across_repeated_opens() {
        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        for _ in 0..2 {
            app.open_dialog(crate::Dialog::Session);
            let session = codegg::protocol::dto::Session {
                title: "t".into(),
                ..Default::default()
            };
            let request_id = app.dialog_state.session_reload_request.begin();
            apply_sessions_reloaded(
                &mut app,
                request_id,
                vec![session],
                Default::default(),
                Default::default(),
                None,
            );
        }
        assert_eq!(
            app.dialog_state.session_dialog.session_count(),
            1,
            "a second reload must replace, not accumulate"
        );
    }

    /// A `SessionRefreshed` completion updates the visible title on the bound
    /// session. Regression: daemon auto-title wrote the title and published
    /// `CoreEvent::SessionUpdated`, but nothing consumed it, so the UI stayed
    /// on "Untitled" until a manual reload.
    #[test]
    fn refreshed_title_is_applied_to_the_bound_session() {
        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "sess-1".into(),
            title: "Untitled".into(),
            ..Default::default()
        });
        let request_id = app.dialog_state.session_refresh_request.begin();

        apply_session_refreshed(
            &mut app,
            request_id,
            "sess-1".into(),
            Some("Fix login redirect loop".into()),
            None,
        );

        assert_eq!(
            app.session_state.session.as_ref().map(|s| s.title.as_str()),
            Some("Fix login redirect loop"),
            "an auto-title must become visible without a manual reload"
        );
    }

    /// A superseded refresh must never clobber a newer title.
    #[test]
    fn stale_session_refresh_is_dropped() {
        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "sess-1".into(),
            title: "Newer title".into(),
            ..Default::default()
        });
        let stale = app.dialog_state.session_refresh_request.begin();
        // A newer request supersedes the first one.
        let _current = app.dialog_state.session_refresh_request.begin();

        apply_session_refreshed(
            &mut app,
            stale,
            "sess-1".into(),
            Some("Stale title".into()),
            None,
        );

        assert_eq!(
            app.session_state.session.as_ref().map(|s| s.title.as_str()),
            Some("Newer title"),
            "a stale completion must not overwrite the current title"
        );
    }

    /// A refresh targeting a different session must leave the bound one alone.
    #[test]
    fn session_refresh_ignores_other_sessions() {
        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "sess-1".into(),
            title: "Untitled".into(),
            ..Default::default()
        });
        let request_id = app.dialog_state.session_refresh_request.begin();

        apply_session_refreshed(
            &mut app,
            request_id,
            "other-session".into(),
            Some("Someone else".into()),
            None,
        );

        assert_eq!(
            app.session_state.session.as_ref().map(|s| s.title.as_str()),
            Some("Untitled"),
            "another session's title must not overwrite the bound session"
        );
    }

    /// Regression (011): `start_refresh_session` sent
    /// `SessionList { project_id: "" }`, which the daemon always rejects
    /// with `project_context_required`, so the completion carried an error
    /// and the UI stayed on "Untitled" until a manual reload. The request
    /// must carry the active tab's project key instead.
    #[tokio::test]
    async fn refresh_session_sends_active_project_context() {
        use async_trait::async_trait;
        use std::sync::Mutex;

        struct RecordingClient {
            seen_project_id: Mutex<Option<String>>,
        }

        #[async_trait]
        impl codegg::core::CoreClient for RecordingClient {
            async fn request(
                &self,
                request: codegg::protocol::core::RequestEnvelope<CoreRequest>,
            ) -> Result<CoreResponse, codegg::error::AppError> {
                match request.payload {
                    CoreRequest::SessionList { project_id, .. } => {
                        *self.seen_project_id.lock().unwrap() = Some(project_id);
                        Ok(CoreResponse::SessionList {
                            sessions: vec![codegg::protocol::dto::Session {
                                id: "sess-1".into(),
                                title: "Fix login redirect loop".into(),
                                ..Default::default()
                            }],
                        })
                    }
                    other => panic!("unexpected core request: {other:?}"),
                }
            }

            fn subscribe(
                &self,
            ) -> tokio::sync::mpsc::Receiver<
                codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
            > {
                let (_tx, rx) = tokio::sync::mpsc::channel(1);
                rx
            }
        }

        let client = std::sync::Arc::new(RecordingClient {
            seen_project_id: Mutex::new(None),
        });
        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        app.set_core_client(client.clone());

        start_refresh_session(&mut app, "sess-1".into());

        let completion = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("refresh completion arrives")
            .expect("channel stays open");
        match completion {
            TuiCommand::SessionRefreshed { title, error, .. } => {
                assert!(error.is_none(), "refresh must succeed, got {error:?}");
                assert_eq!(title.as_deref(), Some("Fix login redirect loop"));
            }
            other => panic!("expected SessionRefreshed, got {other:?}"),
        }
        let seen = client.seen_project_id.lock().unwrap().clone();
        assert!(
            seen.as_deref().is_some_and(|key| !key.is_empty()),
            "refresh must carry the active project key, not an empty id (got {seen:?})"
        );
    }

    /// An empty session id must not spawn background work.
    #[test]
    fn refresh_session_with_empty_id_spawns_nothing() {
        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        let before = app.task_registry.active_count();
        start_refresh_session(&mut app, String::new());
        assert_eq!(
            app.task_registry.active_count(),
            before,
            "an empty session id must not spawn a refresh task"
        );
    }

    /// An event-carried title applies directly with no `SessionList` round
    /// trip: the bound session, the App-owned dialog, and the painted
    /// focus-manager clone all move together.
    #[test]
    fn session_updated_event_with_title_applies_without_round_trip() {
        use codegg::protocol::core::CoreEvent;

        let mut app = crate::app::App::new_for_testing("/tmp".to_string());
        let untitled = codegg::session::Session {
            id: "sess-1".into(),
            title: "Untitled".into(),
            ..Default::default()
        };
        app.session_state.session = Some(untitled.clone());
        // Seed the dialog before opening so the focus-manager clone holds
        // the stale title too — both copies must move.
        app.dialog_state
            .session_dialog
            .load_sessions(vec![untitled]);
        app.open_dialog(crate::Dialog::Session);

        let handled = app.apply_core_event(CoreEvent::SessionUpdated {
            summary: None,
            session_id: "sess-1".into(),
            title: Some("Fix login redirect loop".into()),
        });

        assert!(handled, "SessionUpdated must be consumed");
        assert_eq!(
            app.task_registry.active_count(),
            0,
            "an event-carried title must not spawn a refetch task"
        );
        assert_eq!(
            app.session_state.session.as_ref().map(|s| s.title.as_str()),
            Some("Fix login redirect loop"),
            "the bound session must show the auto-title immediately"
        );
        assert!(
            app.dialog_state
                .session_dialog
                .sessions
                .iter()
                .any(|s| s.id == "sess-1" && s.title == "Fix login redirect loop"),
            "the App-owned dialog copy must move"
        );
        let painted = app
            .focus_manager
            .with_dialog::<crate::components::dialogs::session::SessionDialog, _>(
                crate::components::component::DialogType::Session,
                |dialog| {
                    dialog
                        .sessions
                        .iter()
                        .any(|s| s.id == "sess-1" && s.title == "Fix login redirect loop")
                },
            )
            .expect("session dialog is on the focus stack");
        assert!(painted, "the painted focus-manager clone must move too");
    }
}

/// Reloading a session must reproduce the conversation, not an empty one.
#[cfg(test)]
mod transcript_reload_tests {
    use super::*;
    use codegg::session::message::{Message, MessageData, MessageRole, PartData, PartInfo};

    fn persisted(
        session_id: &str,
        id: &str,
        role: MessageRole,
        text: &str,
        time_created: i64,
    ) -> Message {
        Message {
            id: id.to_string(),
            session_id: session_id.to_string(),
            time_created,
            time_updated: time_created,
            data: MessageData {
                id: id.to_string(),
                session_id: session_id.to_string(),
                message_id: id.to_string(),
                parts: vec![PartInfo {
                    id: format!("{id}_0"),
                    session_id: session_id.to_string(),
                    message_id: id.to_string(),
                    data: PartData::Text {
                        text: text.to_string(),
                    },
                }],
                role: Some(role),
            },
        }
    }

    #[test]
    fn reloading_a_session_restores_the_persisted_conversation() {
        let session_id = "reload-session";
        let mut app = App::new_for_testing("/tmp".into());
        app.session_state.session = Some(codegg::session::Session {
            id: session_id.into(),
            project_id: "/tmp".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.messages_state
            .messages
            .messages
            .push(crate::components::messages::UIMessage {
                role: crate::components::messages::MessageRole::User,
                parts: vec![],
                timestamp: None,
                is_plan_mode: None,
            });

        let request_id = app.dialog_state.session_messages_request.begin();
        apply_session_messages_loaded(
            &mut app,
            request_id,
            session_id.to_string(),
            vec![
                persisted(session_id, "m1", MessageRole::User, "fix the bug", 1_000),
                persisted(session_id, "m2", MessageRole::Assistant, "fixed it", 1_001),
            ],
            None,
        );

        let reloaded = &app.messages_state.messages.messages;
        assert_eq!(reloaded.len(), 2, "reload must not truncate the transcript");
        assert_eq!(
            reloaded[0].role,
            crate::components::messages::MessageRole::User
        );
        assert_eq!(
            reloaded[1].role,
            crate::components::messages::MessageRole::Assistant,
            "a text-only reply must not be reloaded as the user's own words"
        );
        assert!(matches!(
            &reloaded[1].parts[0],
            crate::components::messages::MsgPart::Text { content } if content == "fixed it"
        ));
    }

    #[test]
    fn a_legacy_row_without_a_role_still_infers_from_its_parts() {
        let session_id = "legacy-session";
        let mut app = App::new_for_testing("/tmp".into());
        app.session_state.session = Some(codegg::session::Session {
            id: session_id.into(),
            project_id: "/tmp".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });

        // A pre-`role` row: no role recorded, but it called a tool.
        let mut legacy = persisted(session_id, "m1", MessageRole::User, "run it", 1_000);
        legacy.data.role = None;
        legacy.data.parts = vec![PartInfo {
            id: "m1_0".to_string(),
            session_id: session_id.to_string(),
            message_id: "m1".to_string(),
            data: PartData::ToolCall {
                id: "call_1".to_string(),
                name: "read".to_string(),
                input: serde_json::json!({}),
                output: Some("contents".to_string()),
                status: codegg::session::message::ToolStatus::Completed,
            },
        }];

        let request_id = app.dialog_state.session_messages_request.begin();
        apply_session_messages_loaded(
            &mut app,
            request_id,
            session_id.to_string(),
            vec![legacy],
            None,
        );

        assert_eq!(
            app.messages_state.messages.messages[0].role,
            crate::components::messages::MessageRole::Assistant
        );
    }
}

pub(crate) fn dispatch_new(app: &mut App) {
    // `/new` (alias `/clear`) previously only cleared the message
    // list, which left the TUI attached to the old session and
    // never actually created a new one. Route it through the same
    // path as Ctrl+N so both produce a real new session.
    app.new_session();
}

pub(crate) fn dispatch_sessions(app: &mut App) {
    app.open_dialog(Dialog::Session);
}

pub(crate) fn dispatch_share(app: &mut App) {
    if let Some(ref session) = app.session_state.session {
        if let Some(ref existing) = session.share_url {
            let mut dialog = crate::components::dialogs::share::ShareDialog::new(Arc::clone(
                &app.ui_state.theme,
            ));
            dialog.set_theme(&app.ui_state.theme);
            dialog.set_url(existing.clone());
            app.dialog_state.share_dialog = Some(dialog);
            app.open_dialog(Dialog::Share);
        } else if app.tui_cmd_tx.is_some() {
            let session_id = session.id.clone();
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = send_tui(tx, TuiCommand::ShareSession { session_id });
            }
        } else {
            app.messages_state
                .toasts
                .error("Session store not available");
        }
    } else {
        app.messages_state.toasts.info("No active session to share");
    }
}

pub(crate) fn dispatch_unshare(app: &mut App) {
    // Dispatch a real unshare round-trip. This used to only
    // toast "Session unshared", leaving the share URL live
    // server-side while reporting success.
    if let Some(session) = app.session_state.session.as_ref() {
        let session_id = session.id.clone();
        app.enqueue_tui_command(TuiCommand::UnshareSession { session_id });
    } else {
        app.messages_state.toasts.info("No active session");
    }
}

pub(crate) fn dispatch_rename(app: &mut App) {
    app.messages_state
        .toasts
        .info("Use /sessions to rename - select and press Enter");
}

pub(crate) fn dispatch_export(app: &mut App, argument: &str) {
    let sub = argument;
    if sub == "handoff" {
        app.export_handoff();
    } else if let Some(session) = app.session_state.session.as_ref() {
        // Dispatch a real export round-trip. This used to
        // only toast "Exporting session - copy to clipboard"
        // without copying anything.
        let session_id = session.id.clone();
        app.enqueue_tui_command(TuiCommand::ExportSession { session_id });
    } else {
        app.messages_state.toasts.info("No active session");
    }
}

pub(crate) fn dispatch_fork(app: &mut App) {
    if let Some(idx) = app.messages_state.messages.sel_msg {
        app.messages_state.toasts.info(&format!(
            "Fork from message {} - use CLI --fork flag for now",
            idx
        ));
    } else {
        app.messages_state
            .toasts
            .info("Select a message with arrow keys first, then use /fork");
    }
}
