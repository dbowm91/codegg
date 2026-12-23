//! Collaborator presence commands.
//!
//! The TUI owns no presence truth. Every refresh performs an explicit
//! `PresenceCapabilities` negotiation followed by a bounded presence read
//! through the daemon-owned `CoreClient`. Results land back on the event
//! loop as `TuiCommand::PresenceSnapshotLoaded` completions guarded by
//! per-project request id + reconnect epoch.
//!
//! A refresh a **user** asked for travels through the catalog's
//! `presence` form, so the daemon records it as a canonical `Run`. The
//! daemon's liveness hint does not. See [`PresenceRefresh`].

use crate::app::App;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::commands::close_command_mode;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse, PresenceSnapshotDto};

/// Why the presence snapshot is being re-read: the distinction is the
/// **`Run`**. A read a user asked for is a command effect the daemon audits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresenceRefresh {
    /// A user action: opening the panel, an explicit refresh, a reconnect,
    /// a tab or project switch. It travels through the catalog's form.
    User,
    /// The daemon's `PresenceUpdated` liveness hint.
    ///
    /// The hint answers a collaborator's presence heartbeat
    /// (`src/core/daemon_projection.rs:26-81`), which a client sends on a
    /// `lease_ttl / 3` cadence — every 30 seconds by default
    /// (`crates/codegg-core/src/presence.rs:148`). A read here is a read per
    /// heartbeat, so it stays on the direct request.
    Hint,
}

/// Read one project's presence snapshot. A user-triggered read travels
/// through the catalog's `presence` form; a hint-triggered one does not.
async fn read_presence_snapshot(
    core_client: &std::sync::Arc<dyn codegg::core::CoreClient>,
    scope: codegg::protocol::core::CommandCatalogScopeDto,
    project_id: &str,
    refresh: PresenceRefresh,
) -> Result<CoreResponse, codegg::error::AppError> {
    match refresh {
        PresenceRefresh::User => {
            crate::command_route::send_command(
                core_client,
                scope,
                "collaborators",
                "presence",
                project_id,
            )
            .await
        }
        PresenceRefresh::Hint => {
            let request = codegg::core::new_request(
                format!("presence-snapshot-{}", uuid::Uuid::new_v4()),
                CoreRequest::PresenceSnapshotGet {
                    project_id: project_id.to_string(),
                },
            );
            core_client.request(request).await
        }
    }
}

/// Turn the daemon's answer into the completion the reducer applies. Both
/// transports answer with the same response, so the completion is built in
/// one place.
fn presence_snapshot_completion(
    request_id: u64,
    project_id: String,
    reconnect_epoch: u64,
    answer: Result<CoreResponse, codegg::error::AppError>,
) -> TuiCommand {
    match answer {
        Ok(CoreResponse::PresenceSnapshot { snapshot }) => TuiCommand::PresenceSnapshotLoaded {
            request_id,
            project_id,
            snapshot: Some(snapshot),
            error: None,
            unauthorized: false,
            unsupported: false,
            reconnect_epoch,
        },
        Ok(CoreResponse::Error { code, message }) => TuiCommand::PresenceSnapshotLoaded {
            request_id,
            project_id,
            snapshot: None,
            error: Some(format!("{code}: {message}")),
            unauthorized: code == "project_not_found",
            unsupported: false,
            reconnect_epoch,
        },
        // A refusal that never reached the effect arrives as the command
        // execution's own result.
        Ok(CoreResponse::CommandExecute { result }) => {
            let (code, message) = crate::command_route::refusal_parts(&result);
            TuiCommand::PresenceSnapshotLoaded {
                request_id,
                project_id,
                snapshot: None,
                error: Some(format!("{code}: {message}")),
                unauthorized: code == "project_not_found",
                unsupported: false,
                reconnect_epoch,
            }
        }
        Ok(other) => TuiCommand::PresenceSnapshotLoaded {
            request_id,
            project_id,
            snapshot: None,
            error: Some(format!("Unexpected core response: {other:?}")),
            unauthorized: false,
            unsupported: false,
            reconnect_epoch,
        },
        Err(e) => TuiCommand::PresenceSnapshotLoaded {
            request_id,
            project_id,
            snapshot: None,
            error: Some(format!("Presence snapshot request failed: {e}")),
            unauthorized: false,
            unsupported: false,
            reconnect_epoch,
        },
    }
}

/// Kick off a presence refresh for `project_id`. Capability negotiation
/// happens first: an older daemon returns `supported: false` and the panel
/// renders the generic unavailable state.
pub(crate) fn start_refresh_presence(app: &mut App, project_id: String, refresh: PresenceRefresh) {
    if project_id.is_empty() {
        return;
    }
    if app.core_client.is_none() {
        // No daemon: the same unavailable shape as an old daemon.
        let request_id = app.presence.begin_refresh(&project_id);
        let epoch = app.presence.reconnect_epoch;
        apply_presence_snapshot_loaded(
            app,
            PresenceSnapshotCompletion {
                request_id,
                project_id,
                snapshot: None,
                error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                unauthorized: false,
                unsupported: true,
                reconnect_epoch: epoch,
            },
        );
        return;
    }
    // Coalesce: never start a duplicate fetch while one is in flight.
    if !app.presence.needs_refresh(&project_id) {
        return;
    }
    let request_id = app.presence.begin_refresh(&project_id);
    let reconnect_epoch = app.presence.reconnect_epoch;
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // The presence project travels in the argument: the panel reads the
    // **active tab's** project, not the attached session's.
    let scope = crate::command_route::scope_for(app);

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "presence_refresh",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::PresenceSnapshotLoaded {
                    request_id,
                    project_id,
                    snapshot: None,
                    error: Some("Core unavailable".to_string()),
                    unauthorized: false,
                    unsupported: true,
                    reconnect_epoch,
                });
            };

            // 1. Capability negotiation: an error or `supported: false`
            //    degrades to the generic unavailable panel.
            let cap_request = codegg::core::new_request(
                format!("presence-capabilities-{}", uuid::Uuid::new_v4()),
                CoreRequest::PresenceCapabilities,
            );
            let supported = match core_client.request(cap_request).await {
                Ok(CoreResponse::PresenceCapabilities { capabilities }) => capabilities.supported,
                Ok(CoreResponse::Error { .. }) => false,
                Ok(_) => false,
                Err(_) => false,
            };
            if !supported {
                return Some(TuiCommand::PresenceSnapshotLoaded {
                    request_id,
                    project_id,
                    snapshot: None,
                    error: None,
                    unauthorized: false,
                    unsupported: true,
                    reconnect_epoch,
                });
            }

            // 2. Bounded snapshot; denials arrive as `project_not_found`.
            let answer = read_presence_snapshot(&core_client, scope, &project_id, refresh).await;
            Some(presence_snapshot_completion(
                request_id,
                project_id,
                reconnect_epoch,
                answer,
            ))
        },
    );
}

/// One completed presence snapshot refresh.
///
/// The completion carries the request id and reconnect epoch the refresh was
/// issued under, so the applier can drop a stale answer without re-deriving
/// either fence. Frontend-local and never serialized.
pub struct PresenceSnapshotCompletion {
    /// The per-project request id the read was issued under.
    pub request_id: u64,
    /// The project the snapshot belongs to.
    pub project_id: String,
    /// The snapshot, when the read succeeded.
    pub snapshot: Option<PresenceSnapshotDto>,
    /// The failure message, when the read did not succeed.
    pub error: Option<String>,
    /// Whether the daemon refused the project as absent or unauthorized.
    pub unauthorized: bool,
    /// Whether the daemon advertised no presence capability.
    pub unsupported: bool,
    /// The reconnect epoch the read was issued under.
    pub reconnect_epoch: u64,
}

/// Apply a `PresenceSnapshotLoaded` completion, dropping stale ones.
pub(crate) fn apply_presence_snapshot_loaded(
    app: &mut App,
    completion: PresenceSnapshotCompletion,
) {
    let PresenceSnapshotCompletion {
        request_id,
        project_id,
        snapshot,
        error,
        unauthorized,
        unsupported,
        reconnect_epoch,
    } = completion;
    if unsupported {
        app.presence.set_capability(false);
        // Close this project's request binding even if the entry was
        // created after the capability flip.
        if let Some(entry) = app.presence.get(&project_id) {
            let _ = (entry, request_id);
        }
        // Close the in-flight binding so the loading flag clears.
        let _ = app.presence.apply_error(
            request_id,
            &project_id,
            String::new(),
            false,
            true,
            reconnect_epoch,
        );
        return;
    }
    // A transient error leaves the cached capability alone.
    if snapshot.is_some() && app.presence.capability_supported.is_none() {
        app.presence.set_capability(true);
    }
    if let Some(snapshot) = snapshot {
        let _ = app
            .presence
            .apply_snapshot(request_id, &project_id, &snapshot, reconnect_epoch);
    } else if let Some(err) = error {
        let _ = app.presence.apply_error(
            request_id,
            &project_id,
            err,
            unauthorized,
            false,
            reconnect_epoch,
        );
    }
}

fn resolve_collaborator_project(
    app: &mut App,
    intent: crate::app::state::workspace_view::PendingComposerTargetIntent,
) -> Option<String> {
    match crate::commands::workspace_dashboard::begin_composer_target_resolution(app) {
        crate::commands::workspace_dashboard::ComposerTargetStart::Ready { context, .. } => {
            match context
                .project_id
                .filter(|project_id| !project_id.is_empty())
            {
                Some(project_id) => Some(project_id),
                None => {
                    app.messages_state.toasts.error("No project is selected.");
                    None
                }
            }
        }
        crate::commands::workspace_dashboard::ComposerTargetStart::Pending(request_id) => {
            if !crate::commands::workspace_dashboard::defer_composer_target_intent(
                app, request_id, intent,
            ) {
                crate::commands::workspace_dashboard::cancel_composer_target_request(
                    app, request_id,
                );
                app.messages_state
                    .toasts
                    .error("Could not retain the pending collaborator action");
            }
            None
        }
        crate::commands::workspace_dashboard::ComposerTargetStart::Refused(refusal) => {
            app.messages_state.toasts.error(&refusal.to_string());
            None
        }
    }
}

/// Render the collaborator panel for the active project, fetching on demand
/// when the entry is missing or stale, then opening the scrollable dialog.
/// No session state is mutated.
pub(crate) fn show_collaborators(app: &mut App) {
    let Some(project_id) = resolve_collaborator_project(
        app,
        crate::app::state::workspace_view::PendingComposerTargetIntent::ShowCollaborators,
    ) else {
        return;
    };
    if app.presence.needs_refresh(&project_id) {
        start_refresh_presence(app, project_id.clone(), PresenceRefresh::User);
    }
    let lines = app.presence.panel_lines(&project_id);
    app.open_info_dialog(
        crate::components::dialogs::info::InfoType::Collaborators,
        lines,
    );
}

/// Explicit `/collaborators refresh` path.
pub(crate) fn refresh_collaborators(app: &mut App) {
    let Some(project_id) = resolve_collaborator_project(
        app,
        crate::app::state::workspace_view::PendingComposerTargetIntent::RefreshCollaborators,
    ) else {
        return;
    };
    // `start_refresh_presence` coalesces while loading; for an explicit user
    // refresh we still respect that. When the entry is Ready and fresh,
    // re-fetch anyway by beginning a new request directly.
    if !app.presence.needs_refresh(&project_id) {
        let request_id = app.presence.begin_refresh(&project_id);
        let reconnect_epoch = app.presence.reconnect_epoch;
        let core_client = app.core_client.clone();
        let tx = app.tui_cmd_tx.clone();
        let pid = project_id.clone();
        let scope = crate::command_route::scope_for(app);
        spawn_registered_tui_task(
            tx,
            &mut app.task_registry,
            TuiTaskKind::Command,
            "presence_refresh",
            async move {
                let Some(core_client) = core_client else {
                    return Some(TuiCommand::PresenceSnapshotLoaded {
                        request_id,
                        project_id: pid,
                        snapshot: None,
                        error: Some("Core unavailable".to_string()),
                        unauthorized: false,
                        unsupported: true,
                        reconnect_epoch,
                    });
                };
                let answer =
                    read_presence_snapshot(&core_client, scope, &pid, PresenceRefresh::User).await;
                Some(presence_snapshot_completion(
                    request_id,
                    pid,
                    reconnect_epoch,
                    answer,
                ))
            },
        );
        let lines = app.presence.panel_lines(&project_id);
        app.open_info_dialog(
            crate::components::dialogs::info::InfoType::Collaborators,
            lines,
        );
        return;
    }
    start_refresh_presence(app, project_id.clone(), PresenceRefresh::User);
    let lines = app.presence.panel_lines(&project_id);
    app.open_info_dialog(
        crate::components::dialogs::info::InfoType::Collaborators,
        lines,
    );
}

pub(crate) fn dispatch_collaborators(app: &mut App, argument: &str) {
    close_command_mode(app);
    // Subcommand: `/collaborators refresh` forces a re-fetch.
    // Bare `/collaborators` shows the bounded panel, fetching
    // on demand when missing or stale. Focus/key follows the
    // standard info-dialog convention (j/k scroll, Esc close)
    // and never mutates sessions.
    let arg = argument;
    if arg.eq_ignore_ascii_case("refresh") {
        crate::commands::presence::refresh_collaborators(app);
    } else {
        crate::commands::presence::show_collaborators(app);
    }
}

#[cfg(test)]
mod completion_tests {
    use super::*;
    use crate::app::state::PresenceStatus;
    use codegg::protocol::core::{PresenceActivityDto, PresencePrincipalDto};

    fn snapshot(project_id: &str, principal_id: &str) -> PresenceSnapshotDto {
        PresenceSnapshotDto {
            project_id: project_id.to_string(),
            as_of_ms: 1,
            principals: vec![PresencePrincipalDto {
                principal_id: principal_id.to_string(),
                activity: PresenceActivityDto::Active,
                client_count: 1,
                session_ids: vec!["s1".to_string()],
                last_active_ms: 1,
            }],
            truncated: false,
        }
    }

    #[test]
    fn snapshot_completion_carries_request_id_and_epoch() {
        let completion = presence_snapshot_completion(
            7,
            "proj".to_string(),
            3,
            Ok(CoreResponse::PresenceSnapshot {
                snapshot: snapshot("proj", "alice"),
            }),
        );
        match completion {
            TuiCommand::PresenceSnapshotLoaded {
                request_id,
                project_id,
                snapshot,
                error,
                unauthorized,
                unsupported,
                reconnect_epoch,
            } => {
                assert_eq!(request_id, 7);
                assert_eq!(project_id, "proj");
                assert!(snapshot.is_some());
                assert!(error.is_none());
                assert!(!unauthorized);
                assert!(!unsupported);
                assert_eq!(reconnect_epoch, 3);
            }
            other => panic!("unexpected completion: {other:?}"),
        }
    }

    #[test]
    fn typed_snapshot_completion_keeps_fences_and_drops_stale_answers() {
        let mut app = App::new_for_testing("/tmp/m004-presence".into());
        app.presence.set_capability(true);
        let epoch = app.presence.reconnect_epoch;
        let stale = app.presence.begin_refresh("proj");
        let current = app.presence.begin_refresh("proj");
        apply_presence_snapshot_loaded(
            &mut app,
            PresenceSnapshotCompletion {
                request_id: stale,
                project_id: "proj".into(),
                snapshot: Some(snapshot("proj", "stale")),
                error: None,
                unauthorized: false,
                unsupported: false,
                reconnect_epoch: epoch,
            },
        );
        let entry = app.presence.get("proj").expect("entry");
        assert_eq!(
            entry.principals.len(),
            0,
            "a stale request id must not overwrite the newer refresh"
        );
        assert_eq!(entry.status, PresenceStatus::Loading);

        apply_presence_snapshot_loaded(
            &mut app,
            PresenceSnapshotCompletion {
                request_id: current,
                project_id: "proj".into(),
                snapshot: Some(snapshot("proj", "fresh")),
                error: None,
                unauthorized: false,
                unsupported: false,
                reconnect_epoch: epoch,
            },
        );
        let entry = app.presence.get("proj").expect("entry");
        assert_eq!(entry.principals[0].principal_id, "fresh");

        let new_epoch = app.presence.on_reconnect();
        assert_ne!(new_epoch, epoch);
        let next = app.presence.begin_refresh("proj");
        apply_presence_snapshot_loaded(
            &mut app,
            PresenceSnapshotCompletion {
                request_id: next,
                project_id: "proj".into(),
                snapshot: Some(snapshot("proj", "pre-reconnect")),
                error: None,
                unauthorized: false,
                unsupported: false,
                reconnect_epoch: epoch,
            },
        );
        let entry = app.presence.get("proj").expect("entry");
        assert_eq!(
            entry.principals[0].principal_id, "fresh",
            "a pre-reconnect epoch must not replace state"
        );
        assert_eq!(entry.status, PresenceStatus::Loading);
    }
}
