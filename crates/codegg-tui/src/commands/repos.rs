//! Request path for the daemon-owned repositories panel.
//!
//! One request path serves the panel snapshot tick, pin and remove mutations,
//! local repository registration, daemon-mediated directory browsing and
//! new-session option/start requests. The TUI never reads the filesystem
//! itself: every path here came from a daemon listing.

use std::time::Instant;

use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::dto::{
    ProjectRegisterRequestDto, ReposDirectoryEntryDto, ReposDirectoryListDto,
    ReposNewSessionOptionsDto, ReposPanelSnapshotDto, Session, WorkspaceRegisterRemoteRequestDto,
};

use crate::app::state::repos::{ReposMutationSlot, REPOS_REFRESH_INTERVAL, REPOS_SPINNER_INTERVAL};
use crate::app::{App, Dialog, TuiCommand};
use crate::components::component::DialogType;
use crate::components::dialogs::confirm::ConfirmDialog;
use crate::panels::{PanelPlacement, SidePanelId};
use crate::task_lifecycle::TuiTaskKind;

/// Whether a surface that displays the repos panel is currently open.
///
/// The focused component may be a confirmation pushed over the box, so the
/// modal test asks whether the Repos dialog is still mounted anywhere on the
/// focus stack rather than only at the top.
pub(crate) fn surface_open(app: &App) -> bool {
    app.ui_state.dialog == Dialog::Repos
        || app.focus_manager.has_dialog(DialogType::Repos)
        || PanelPlacement::ALL.iter().any(|placement| {
            app.panel_host.panel_at(*placement) == SidePanelId::Repos
                && app.panel_host.is_visible_at(*placement)
        })
}

/// The idle-loop interval while a repos surface is open.
///
/// While any row carries an active-turn spinner the loop repaints on the
/// shared 100 ms cadence; otherwise the snapshot refreshes once a second.
pub(crate) fn tick_interval(app: &App) -> Option<std::time::Duration> {
    if !surface_open(app) {
        return None;
    }
    if app.repos_state.has_active_turn() {
        Some(REPOS_SPINNER_INTERVAL)
    } else {
        Some(REPOS_REFRESH_INTERVAL)
    }
}

/// Request a fresh panel snapshot, bypassing the tick throttle.
pub(crate) fn refresh(app: &mut App) -> bool {
    refresh_at(app, Instant::now())
}

fn refresh_at(app: &mut App, now: Instant) -> bool {
    if !surface_open(app) {
        return false;
    }
    let Some(tx) = app.tui_cmd_tx.clone() else {
        return false;
    };
    let Some(core_client) = app.core_client.clone() else {
        return false;
    };
    let Some(generation) = app.repos_state.begin_snapshot_request(now) else {
        return false;
    };
    let request = codegg::core::new_request(
        format!("repos-panel-{generation}"),
        CoreRequest::ReposPanelQuery,
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_panel",
        async move {
            let (snapshot, error) = match core_client.request(request).await {
                Ok(CoreResponse::ReposPanelSnapshot { snapshot }) => (Some(snapshot), None),
                Ok(CoreResponse::Error { code, message }) => {
                    let message = if code == "daemon_unavailable" {
                        format!("daemon unavailable: {message}")
                    } else {
                        format!("{message} ({code})")
                    };
                    (None, Some(message))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for the repos panel".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::ReposSnapshotLoaded {
                generation,
                snapshot,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_snapshot_request(generation);
        return false;
    }
    true
}

/// Tick service: refresh the snapshot at most once per interval while a
/// repos surface is open. Returns true when a frame should repaint (a request
/// was spawned or a spinner is active).
pub(crate) fn service_refresh(app: &mut App, now: Instant) -> bool {
    if tick_interval(app).is_none() {
        return false;
    }
    let spinner = app.repos_state.has_active_turn();
    if !app.repos_state.refresh_due(now) {
        return spinner;
    }
    refresh_at(app, now) || spinner
}

pub(crate) fn apply_snapshot_loaded(
    app: &mut App,
    generation: u64,
    snapshot: Option<ReposPanelSnapshotDto>,
    error: Option<String>,
) {
    let accepted = app.repos_state.apply_snapshot(generation, snapshot, error);
    if accepted && app.repos_state.last_error().is_some() {
        tracing::debug!(
            target: "codegg::tui::repos",
            "repos panel snapshot read failed; keeping previous projection"
        );
    }
}

/// Pin or unpin one session (p).
pub(crate) fn toggle_pin(app: &mut App, session_id: String) {
    let Some(request_id) = app.repos_state.begin_slot(ReposMutationSlot::Pin) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app.repos_state.fail_slot(
            ReposMutationSlot::Pin,
            request_id,
            "Core unavailable".into(),
        ) {
            app.messages_state
                .toasts
                .error("Could not update pin: Core unavailable — check daemon status with /doctor");
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_pin",
        async move {
            let request = codegg::core::new_request(
                format!("repos-pin-{request_id}"),
                CoreRequest::ReposPinToggle { session_id },
            );
            let (snapshot, error) = match core_client.request(request).await {
                Ok(CoreResponse::ReposPanelSnapshot { snapshot }) => (Some(snapshot), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for pin toggle".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::ReposPinFinished {
                request_id,
                snapshot,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_slot(
            ReposMutationSlot::Pin,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

pub(crate) fn apply_pin_finished(
    app: &mut App,
    request_id: u64,
    snapshot: Option<ReposPanelSnapshotDto>,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .repos_state
            .fail_slot(ReposMutationSlot::Pin, request_id, error.clone())
        {
            app.messages_state
                .toasts
                .error(&format!("Could not update pin: {error}"));
        }
        return;
    }
    if !app
        .repos_state
        .finish_slot(ReposMutationSlot::Pin, request_id)
    {
        return;
    }
    if let Some(snapshot) = snapshot {
        app.repos_state.adopt_snapshot(snapshot);
    }
}

/// Remove one repository after confirmation (Delete on a repo header).
pub(crate) fn remove_project(app: &mut App, project_id: String) {
    let Some(request_id) = app.repos_state.begin_slot(ReposMutationSlot::Remove) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app.repos_state.fail_slot(
            ReposMutationSlot::Remove,
            request_id,
            "Core unavailable".into(),
        ) {
            app.messages_state.toasts.error(
                "Could not remove repository: Core unavailable — check daemon status with /doctor",
            );
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_remove_project",
        async move {
            let request = codegg::core::new_request(
                format!("repos-remove-{request_id}"),
                CoreRequest::ReposProjectRemove { project_id },
            );
            let (snapshot, error) = match core_client.request(request).await {
                Ok(CoreResponse::ReposPanelSnapshot { snapshot }) => (Some(snapshot), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for repository removal".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::ReposRemoveFinished {
                request_id,
                snapshot,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_slot(
            ReposMutationSlot::Remove,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

pub(crate) fn apply_remove_finished(
    app: &mut App,
    request_id: u64,
    snapshot: Option<ReposPanelSnapshotDto>,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .repos_state
            .fail_slot(ReposMutationSlot::Remove, request_id, error.clone())
        {
            app.messages_state
                .toasts
                .error(&format!("Could not remove repository: {error}"));
        }
        return;
    }
    if !app
        .repos_state
        .finish_slot(ReposMutationSlot::Remove, request_id)
    {
        return;
    }
    if let Some(snapshot) = snapshot {
        app.repos_state.adopt_snapshot(snapshot);
    }
    app.repos_state.request_flow_reset();
    refresh(app);
}

/// Register a local directory as a project/repository (Shift+A confirm).
pub(crate) fn register_local_repository(app: &mut App, path: String, label: String) {
    let Some(request_id) = app.repos_state.begin_slot(ReposMutationSlot::Register) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app.repos_state.fail_slot(
            ReposMutationSlot::Register,
            request_id,
            "Core unavailable".into(),
        ) {
            app.messages_state.toasts.error(
                "Could not add repository: Core unavailable — check daemon status with /doctor",
            );
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let display_name = {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            crate::app::state::repos::root_basename(&path).to_string()
        } else {
            trimmed.to_string()
        }
    };
    let task_display_name = display_name.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_register_repository",
        async move {
            let (_, error) = register_local_repository_request(
                core_client.as_ref(),
                request_id,
                path,
                task_display_name,
            )
            .await;
            Some(TuiCommand::ReposRegisterFinished {
                request_id,
                label,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_slot(
            ReposMutationSlot::Register,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

async fn register_local_repository_request(
    core_client: &dyn codegg::core::CoreClient,
    request_id: u64,
    path: String,
    display_name: String,
) -> (Option<String>, Option<String>) {
    let workspace_request = codegg::core::new_request(
        format!("repos-ws-register-{request_id}"),
        CoreRequest::WorkspaceRegister { root: path },
    );
    let workspace_id = match core_client.request(workspace_request).await {
        Ok(CoreResponse::WorkspaceSnapshot { workspace }) => workspace.workspace_id,
        Ok(CoreResponse::Error { code, message }) => {
            return (
                None,
                Some(format!("could not register checkout ({code}): {message}")),
            )
        }
        Ok(_) => {
            return (
                None,
                Some("unexpected daemon response for checkout registration".to_string()),
            )
        }
        Err(error) => return (None, Some(error.to_string())),
    };
    let project_request = codegg::core::new_request(
        format!("repos-project-register-{request_id}"),
        CoreRequest::ProjectRegister {
            request: ProjectRegisterRequestDto {
                workspace_id,
                display_name,
                description: None,
                tags: Vec::new(),
                repository_id: None,
                source: "repos_panel".to_string(),
            },
        },
    );
    match core_client.request(project_request).await {
        Ok(CoreResponse::ProjectRegistered { project }) => (Some(project.project_id), None),
        Ok(CoreResponse::Error { code, message }) => (
            None,
            Some(format!("could not register repository ({code}): {message}")),
        ),
        Ok(_) => (
            None,
            Some("unexpected daemon response for project registration".to_string()),
        ),
        Err(error) => (None, Some(error.to_string())),
    }
}

pub(crate) fn apply_register_finished(
    app: &mut App,
    request_id: u64,
    label: String,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .repos_state
            .fail_slot(ReposMutationSlot::Register, request_id, error.clone())
        {
            app.messages_state
                .toasts
                .error(&format!("Could not add repository: {error}"));
        }
        return;
    }
    if !app
        .repos_state
        .finish_slot(ReposMutationSlot::Register, request_id)
    {
        return;
    }
    let label = {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            "repository".to_string()
        } else {
            trimmed.to_string()
        }
    };
    app.messages_state
        .toasts
        .info(&format!("Added repository {label}"));
    app.repos_state.request_flow_reset();
    refresh(app);
}

/// Register a chosen remote directory as a remote workspace and project
/// (remote add confirmation). The daemon owns canonicalization and host
/// attachment; this path only carries the confirmed target.
pub(crate) fn register_remote_repository(
    app: &mut App,
    host_id: String,
    path: String,
    label: String,
) {
    let Some(request_id) = app.repos_state.begin_slot(ReposMutationSlot::Register) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app.repos_state.fail_slot(
            ReposMutationSlot::Register,
            request_id,
            "Core unavailable".into(),
        ) {
            app.messages_state.toasts.error(
                "Could not add repository: Core unavailable — check daemon status with /doctor",
            );
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_register_remote_repository",
        async move {
            let request = codegg::core::new_request(
                format!("repos-remote-register-{request_id}"),
                CoreRequest::WorkspaceRegisterRemote {
                    request: WorkspaceRegisterRemoteRequestDto {
                        host_id,
                        root: path,
                    },
                },
            );
            let error = match core_client.request(request).await {
                Ok(CoreResponse::WorkspaceRegisteredRemote { .. }) => None,
                Ok(CoreResponse::Error { code, message }) => Some(format!("{message} ({code})")),
                Ok(_) => Some(
                    "unexpected daemon response for remote repository registration".to_string(),
                ),
                Err(error) => Some(error.to_string()),
            };
            Some(TuiCommand::ReposRegisterFinished {
                request_id,
                label,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_slot(
            ReposMutationSlot::Register,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

/// Request daemon-resolved new-session options for one repository.
pub(crate) fn request_new_session_options(app: &mut App, project_id: String) -> bool {
    if project_id.trim().is_empty() {
        return false;
    }
    let Some(core_client) = app.core_client.clone() else {
        if let Some(generation) = app.repos_state.begin_options_request(&project_id) {
            app.repos_state.fail_options_request(generation);
        }
        return false;
    };
    let Some(generation) = app.repos_state.begin_options_request(project_id.as_str()) else {
        return false;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_new_session_options",
        async move {
            let request = codegg::core::new_request(
                format!("repos-options-{generation}"),
                CoreRequest::ReposNewSessionOptions {
                    project_id: project_id.clone(),
                },
            );
            let (options, error) = match core_client.request(request).await {
                Ok(CoreResponse::ReposNewSessionOptions { options }) => (Some(options), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for new-session options".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::ReposOptionsLoaded {
                generation,
                project_id,
                options,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_options_request(generation);
        return false;
    }
    true
}

pub(crate) fn apply_options_loaded(
    app: &mut App,
    generation: u64,
    project_id: String,
    options: Option<ReposNewSessionOptionsDto>,
    error: Option<String>,
) {
    if !app
        .repos_state
        .apply_options(generation, &project_id, options, error)
    {
        return;
    }
    if let Some(error) = app.repos_state.options_error() {
        tracing::debug!(
            target: "codegg::tui::repos",
            %error,
            "new-session options request failed"
        );
    }
}

/// Start a new session from the resolved three-option box selections.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_new_session(
    app: &mut App,
    project_id: String,
    worktree_kind: String,
    worktree_id: Option<String>,
    base_branch: Option<String>,
    target_branch: Option<String>,
) {
    let Some(request_id) = app.repos_state.begin_slot(ReposMutationSlot::NewSession) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app.repos_state.fail_slot(
            ReposMutationSlot::NewSession,
            request_id,
            "Core unavailable".into(),
        ) {
            app.messages_state.toasts.error(
                "Could not start session: Core unavailable — check daemon status with /doctor",
            );
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let completion_project_id = project_id.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_new_session_start",
        async move {
            let request = codegg::core::new_request(
                format!("repos-new-session-{request_id}"),
                CoreRequest::ReposNewSessionStart {
                    project_id,
                    worktree_kind,
                    worktree_id,
                    base_branch,
                    target_branch,
                    idempotency_key: Some(format!("repos-{}", uuid::Uuid::new_v4())),
                },
            );
            let (session, error) = match core_client.request(request).await {
                Ok(CoreResponse::Session { session }) => (Some(session), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for new session".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::ReposNewSessionStarted {
                request_id,
                project_id: completion_project_id,
                session,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_slot(
            ReposMutationSlot::NewSession,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

pub(crate) fn apply_new_session_started(
    app: &mut App,
    request_id: u64,
    project_id: String,
    session: Option<Session>,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .repos_state
            .fail_slot(ReposMutationSlot::NewSession, request_id, error.clone())
        {
            app.messages_state
                .toasts
                .error(&format!("Could not start session: {error}"));
        }
        return;
    }
    if !app
        .repos_state
        .finish_slot(ReposMutationSlot::NewSession, request_id)
    {
        return;
    }
    let Some(session) = session else {
        app.messages_state
            .toasts
            .error("Could not start session: daemon returned no session");
        return;
    };
    app.repos_state.set_last_worked_project_id(Some(project_id));
    app.repos_state.request_flow_reset();
    if app.focus_manager.active_dialog_type() == DialogType::Repos {
        let _ = app.close_dialog();
    }
    crate::commands::sessions::start_activate_session(app, session.id);
}

/// Request one bounded directory listing (target home when path is None).
/// A `host_id` browses that remote host's node; `None` browses the daemon's
/// local filesystem.
pub(crate) fn request_directory(app: &mut App, host_id: Option<String>, path: Option<String>) {
    let Some(core_client) = app.core_client.clone() else {
        let generation = app.repos_state.begin_directory_request(host_id.as_deref());
        app.repos_state.fail_directory_request(generation);
        return;
    };
    let generation = app.repos_state.begin_directory_request(host_id.as_deref());
    let tx = app.tui_cmd_tx.clone();
    let request_path = path.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_directory_list",
        async move {
            let request = codegg::core::new_request(
                format!("repos-directory-{generation}"),
                CoreRequest::ReposDirectoryList {
                    path: request_path,
                    host_id,
                },
            );
            let (listing, error) = match core_client.request(request).await {
                Ok(CoreResponse::ReposDirectoryList { listing }) => (Some(listing), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for directory listing".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::ReposDirectoryLoaded {
                generation,
                listing,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_directory_request(generation);
    }
}

pub(crate) fn apply_directory_loaded(
    app: &mut App,
    generation: u64,
    listing: Option<ReposDirectoryListDto>,
    error: Option<String>,
) {
    app.repos_state.apply_directory(generation, listing, error);
}

/// Create one directory under an explicit parent (d in the picker).
pub(crate) fn create_directory(
    app: &mut App,
    host_id: Option<String>,
    parent: String,
    name: String,
) {
    let name = name.trim().to_string();
    if name.is_empty() || parent.trim().is_empty() {
        return;
    }
    let Some(request_id) = app
        .repos_state
        .begin_slot(ReposMutationSlot::DirectoryCreate)
    else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.repos_state.fail_slot(
            ReposMutationSlot::DirectoryCreate,
            request_id,
            "Core unavailable".into(),
        );
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_parent = parent.clone();
    let task_host_id = host_id.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "repos_directory_create",
        async move {
            let request = codegg::core::new_request(
                format!("repos-mkdir-{request_id}"),
                CoreRequest::ReposDirectoryCreate {
                    parent: task_parent.clone(),
                    name,
                    host_id: task_host_id,
                },
            );
            let (entry, error) = match core_client.request(request).await {
                Ok(CoreResponse::ReposDirectoryCreated { entry }) => (Some(entry), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{message} ({code})")))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for directory creation".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::ReposDirectoryCreated {
                request_id,
                host_id,
                parent: task_parent,
                entry,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.repos_state.fail_slot(
            ReposMutationSlot::DirectoryCreate,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

pub(crate) fn apply_directory_created(
    app: &mut App,
    request_id: u64,
    host_id: Option<String>,
    parent: String,
    entry: Option<ReposDirectoryEntryDto>,
    error: Option<String>,
) {
    if let Some(error) = error {
        app.repos_state
            .fail_slot(ReposMutationSlot::DirectoryCreate, request_id, error);
        return;
    }
    if !app
        .repos_state
        .finish_slot(ReposMutationSlot::DirectoryCreate, request_id)
    {
        return;
    }
    // A create reply for a different target must not fold into the
    // current target's listing.
    if app.repos_state.directory_host_id() != host_id.as_deref() {
        return;
    }
    if let Some(entry) = entry {
        app.repos_state.absorb_created_directory(&parent, entry);
    }
}

/// Switch to a session chosen in the panel, closing the modal box if open.
pub(crate) fn activate_session(app: &mut App, session_id: String) {
    app.repos_state
        .set_last_worked_project_id(find_session_project(app, &session_id));
    if app.focus_manager.active_dialog_type() == DialogType::Repos {
        let _ = app.close_dialog();
    }
    crate::commands::sessions::start_activate_session(app, session_id);
}

fn find_session_project(app: &App, session_id: &str) -> Option<String> {
    let snapshot = app.repos_state.snapshot();
    if let Some(pinned) = snapshot
        .pinned
        .iter()
        .find(|pinned| pinned.session.session_id == session_id)
    {
        return Some(pinned.session.project_id.clone());
    }
    for repo in &snapshot.repositories {
        if repo
            .sessions
            .iter()
            .any(|session| session.session_id == session_id)
        {
            return Some(repo.project_id.clone());
        }
    }
    for host in &snapshot.remote_hosts {
        for repo in &host.repos {
            if repo
                .sessions
                .iter()
                .any(|session| session.session_id == session_id)
            {
                return Some(repo.project_id.clone());
            }
        }
    }
    None
}

/// Fork the selected session into its current workspace (f). The dialog
/// stays open so the refreshed snapshot can show the new sibling session.
pub(crate) fn fork_same_worktree(app: &mut App, session_id: String) {
    app.repos_state
        .set_last_worked_project_id(find_session_project(app, &session_id));
    crate::commands::sessions::start_fork_session(app, session_id);
}

/// Fork the selected session into a new managed checkout (Shift+F).
///
/// The project comes from the row, never from the active tab: the panel may
/// be showing a repository that is not the active one.
pub(crate) fn fork_new_worktree(app: &mut App, session_id: String, project_id: String) {
    app.repos_state
        .set_last_worked_project_id(Some(project_id.clone()));
    let Some(tx) = app.tui_cmd_tx.as_ref() else {
        app.messages_state
            .toasts
            .error("Internal error: command channel unavailable");
        return;
    };
    let _ = crate::app::send_tui(
        tx,
        TuiCommand::SessionLaunch {
            project_id,
            intent: codegg::protocol::core::SessionLaunchIntentDto::Fork,
            parent_session_id: Some(session_id),
            placement: codegg::protocol::core::SessionLaunchPlacementDto::NewManagedCheckout {
                base_ref: None,
                target_branch: None,
            },
            idempotency_key: format!("tui-launch-{}", uuid::Uuid::new_v4()),
        },
    );
}

/// Rename one session (r, submitted).
pub(crate) fn rename_session(app: &mut App, session_id: String, new_title: String) {
    let trimmed = new_title.trim();
    if trimmed.is_empty() {
        return;
    }
    app.repos_state
        .set_last_worked_project_id(find_session_project(app, &session_id));
    crate::commands::sessions::start_rename_session(app, session_id, trimmed.to_string());
}

/// Close the /repos modal box; inert in a docked panel.
pub(crate) fn close_repos_box(app: &mut App) {
    if app.focus_manager.active_dialog_type() != DialogType::Repos {
        return;
    }
    let _ = app.close_dialog();
}

/// Open the remove-repository confirmation over the mounted box.
pub(crate) fn request_remove_confirmation(app: &mut App, project_id: String, label: String) {
    let message = format!(
        "Remove repository {label}? Its sessions are archived; files and worktrees are not deleted. Add it again to restore."
    );
    app.push_dialog(
        Dialog::Confirm,
        Box::new(ConfirmDialog::new("Remove Repository".to_string(), message)),
    );
    app.dialog_state.pending_repos_action = (app.ui_state.dialog == Dialog::Confirm)
        .then_some(crate::app::state::dialog::PendingReposAction::RemoveProject { project_id });
}

/// Open the add-repository confirmation for one chosen local directory.
pub(crate) fn request_add_confirmation(app: &mut App, path: String, label: String) {
    let message = format!("Add {label} as a repository?");
    app.push_dialog(
        Dialog::Confirm,
        Box::new(ConfirmDialog::new("Add Repository".to_string(), message)),
    );
    app.dialog_state.pending_repos_action = (app.ui_state.dialog == Dialog::Confirm).then_some(
        crate::app::state::dialog::PendingReposAction::AddLocalRepository { path, label },
    );
}

/// Route one picked directory to the local or remote add confirmation.
pub(crate) fn request_directory_selection(
    app: &mut App,
    host_id: Option<String>,
    path: String,
    label: String,
) {
    match host_id {
        Some(host_id) => request_remote_add_confirmation(app, host_id, path, label),
        None => request_add_confirmation(app, path, label),
    }
}

/// Open the add-remote-repository confirmation for one directory chosen on a
/// remote host. The host label comes from the current panel snapshot.
pub(crate) fn request_remote_add_confirmation(
    app: &mut App,
    host_id: String,
    path: String,
    label: String,
) {
    let host_label = app
        .repos_state
        .snapshot()
        .remote_hosts
        .iter()
        .find(|host| host.host_id == host_id)
        .map(|host| host.label.clone())
        .unwrap_or_else(|| host_id.clone());
    let message = format!(
        "Add {label} on {host_label} as a remote repository? Sessions start at the remote root."
    );
    app.push_dialog(
        Dialog::Confirm,
        Box::new(ConfirmDialog::new(
            "Add Remote Repository".to_string(),
            message,
        )),
    );
    app.dialog_state.pending_repos_action = (app.ui_state.dialog == Dialog::Confirm).then_some(
        crate::app::state::dialog::PendingReposAction::AddRemoteRepository {
            host_id,
            path,
            label,
        },
    );
}

/// Open the /ssh add form above the mounted repos surface and remember that a
/// successful add should continue straight into the remote directory picker.
pub(crate) fn open_add_remote_host(app: &mut App) {
    app.repos_state.set_pending_remote_add(true);
    app.open_ssh_dialog();
    let _ = app
        .focus_manager
        .with_dialog_mut::<crate::components::dialogs::ssh::SshDialog, _>(
            DialogType::Ssh,
            |dialog| dialog.begin_add(),
        );
}

/// Move any mounted repos surface into the remote directory picker for one
/// host. The caller requests the listing after this returns.
pub(crate) fn open_remote_directory_picker(app: &mut App, host_id: &str) {
    let host_id = host_id.to_string();
    let _ = app
        .focus_manager
        .with_dialog_mut::<crate::components::dialogs::repos::ReposDialog, _>(
            DialogType::Repos,
            |dialog| dialog.open_remote_directory_picker(host_id.clone()),
        );
    let _ = app
        .panel_host
        .with_hosted_mut::<crate::components::dialogs::repos::ReposDialog, _>(
            SidePanelId::Repos,
            |dialog| dialog.open_remote_directory_picker(host_id),
        );
}

/// Apply a confirmed repos-panel action. Runs from ConfirmResult after the
/// confirmation dialog has already been popped.
pub(crate) fn apply_confirmed_action(
    app: &mut App,
    action: crate::app::state::dialog::PendingReposAction,
) {
    use crate::app::state::dialog::PendingReposAction;
    match action {
        PendingReposAction::RemoveProject { project_id } => {
            remove_project(app, project_id);
        }
        PendingReposAction::AddLocalRepository { path, label } => {
            register_local_repository(app, path, label);
        }
        PendingReposAction::AddRemoteRepository {
            host_id,
            path,
            label,
        } => {
            register_remote_repository(app, host_id, path, label);
        }
    }
}

/// Called after a session mutation settles so an open panel reflects it
/// without waiting for the next tick.
pub(crate) fn on_session_mutated(app: &mut App) {
    if surface_open(app) {
        refresh(app);
    }
}

/// Whether `ch` is one of the 24 pinned-session slot labels.
pub(crate) fn is_quick_switch_label(ch: char) -> bool {
    codegg::protocol::dto::REPOS_PIN_LABELS
        .iter()
        .any(|label| label.chars().next() == Some(ch) && label.chars().count() == 1)
}

/// Jump to the pinned session carrying slot label `label` (bare label in the
/// main composer's Normal mode). An empty slot is a deliberate no-op.
pub(crate) fn quick_switch(app: &mut App, label: char) {
    let label = label.to_string();
    let session_id = app
        .repos_state
        .snapshot()
        .pinned
        .iter()
        .find(|pinned| {
            pinned.label.as_deref() == Some(label.as_str())
                || pinned.session.pin_label.as_deref() == Some(label.as_str())
        })
        .map(|pinned| pinned.session.session_id.clone());
    if let Some(session_id) = session_id {
        activate_session(app, session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use codegg::protocol::core::{
        CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope,
    };
    use codegg::protocol::dto::{
        PanelSessionRowDto, PinnedSessionRowDto, ProjectSummaryDto, RemoteHostGroupDto,
        RepoGroupDto, RepoKindDto, ReposDirectoryEntryDto, ReposDirectoryListDto,
        ReposPanelSnapshotDto, SessionActivityDto, SessionActivityStateDto, WorkspaceSnapshot,
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use tokio::sync::mpsc;

    use crate::app::state::dialog::PendingReposAction;
    use crate::app::TuiMsg;
    use crate::input::{InputAction, InputMode};

    enum StubReply {
        Response(CoreResponse),
        Error(String),
    }

    struct ReposClient {
        replies: Mutex<VecDeque<StubReply>>,
        requests: Mutex<Vec<CoreRequest>>,
    }

    fn reply(response: CoreResponse) -> StubReply {
        StubReply::Response(response)
    }

    impl ReposClient {
        fn new(replies: Vec<StubReply>) -> Self {
            Self {
                replies: Mutex::new(VecDeque::from(replies)),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn requests(&self) -> Vec<CoreRequest> {
            self.requests.lock().expect("requests lock").clone()
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for ReposClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            self.requests
                .lock()
                .expect("requests lock")
                .push(request.payload);
            match self.replies.lock().expect("replies lock").pop_front() {
                Some(StubReply::Response(response)) => Ok(response),
                Some(StubReply::Error(message)) => Err(codegg::error::AppError::Tui(message)),
                None => Ok(CoreResponse::Ack),
            }
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn session_row(
        id: &str,
        title: &str,
        project: &str,
        state: SessionActivityStateDto,
        active_turn: bool,
    ) -> PanelSessionRowDto {
        PanelSessionRowDto {
            session_id: id.to_string(),
            title: title.to_string(),
            project_id: project.to_string(),
            workspace_id: None,
            directory: "/work/alpha".to_string(),
            updated_at: 1,
            pinned: false,
            pin_order: None,
            pin_label: None,
            activity: SessionActivityDto {
                state,
                active_turn,
                active_subagents: 0,
            },
        }
    }

    fn repo_group(project: &str, label: &str, sessions: Vec<PanelSessionRowDto>) -> RepoGroupDto {
        RepoGroupDto {
            project_id: project.to_string(),
            label: label.to_string(),
            root: format!("/work/{label}"),
            root_workspace_id: None,
            kind: RepoKindDto::Local,
            remote_host_id: None,
            sessions,
        }
    }

    fn snapshot(
        generation: u64,
        pinned: Vec<PinnedSessionRowDto>,
        repositories: Vec<RepoGroupDto>,
    ) -> ReposPanelSnapshotDto {
        ReposPanelSnapshotDto {
            generation,
            pinned,
            repositories,
            remote_hosts: Vec::new(),
        }
    }

    fn pinned_snapshot(label: &str, session_id: &str, project_id: &str) -> ReposPanelSnapshotDto {
        let mut row = session_row(
            session_id,
            "Pinned session",
            project_id,
            SessionActivityStateDto::Open,
            false,
        );
        row.pinned = true;
        row.pin_label = Some(label.to_string());
        snapshot(
            1,
            vec![PinnedSessionRowDto {
                ordinal: 0,
                label: Some(label.to_string()),
                session: row,
            }],
            vec![repo_group(project_id, "alpha", Vec::new())],
        )
    }

    fn remote_snapshot(generation: u64) -> ReposPanelSnapshotDto {
        ReposPanelSnapshotDto {
            generation,
            pinned: Vec::new(),
            repositories: Vec::new(),
            remote_hosts: vec![RemoteHostGroupDto {
                host_id: "rh_1".to_string(),
                label: "Build box".to_string(),
                status: "connected".to_string(),
                status_detail: None,
                repos: vec![RepoGroupDto {
                    project_id: "rp1".to_string(),
                    label: "beta".to_string(),
                    root: "/srv/beta".to_string(),
                    root_workspace_id: Some("ws-rp1".to_string()),
                    kind: RepoKindDto::Remote,
                    remote_host_id: Some("rh_1".to_string()),
                    sessions: Vec::new(),
                }],
            }],
        }
    }

    fn app_with_surface(
        replies: Vec<StubReply>,
    ) -> (App, mpsc::Receiver<TuiCommand>, Arc<ReposClient>) {
        let mut app = App::new_for_testing("/tmp/repos-command-test".to_string());
        // Open the surface before installing the channel so opening does not
        // consume a scripted reply with its initial snapshot request.
        app.open_repos_picker();
        let (tx, rx) = mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        let client = Arc::new(ReposClient::new(replies));
        app.core_client = Some(client.clone());
        (app, rx, client)
    }

    async fn next_command(rx: &mut mpsc::Receiver<TuiCommand>) -> TuiCommand {
        tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .expect("repos task completes")
            .expect("repos completion channel remains open")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn refresh_fences_snapshot_and_tick_follows_surface_and_activity() {
        let mut app = App::new_for_testing("/tmp/repos-refresh-test".to_string());
        assert!(tick_interval(&app).is_none());
        assert!(!refresh(&mut app));

        app.open_repos_picker();
        assert!(surface_open(&app));
        assert_eq!(tick_interval(&app), Some(REPOS_REFRESH_INTERVAL));

        let (tx, mut rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        let client = Arc::new(ReposClient::new(vec![reply(
            CoreResponse::ReposPanelSnapshot {
                snapshot: snapshot(7, Vec::new(), vec![repo_group("p1", "alpha", Vec::new())]),
            },
        )]));
        app.core_client = Some(client.clone());

        assert!(refresh(&mut app));
        assert!(!refresh(&mut app), "an in-flight refresh coalesces");
        let command = next_command(&mut rx).await;
        let (generation, snapshot_reply, error) = match command {
            TuiCommand::ReposSnapshotLoaded {
                generation,
                snapshot,
                error,
            } => (generation, snapshot, error),
            _ => panic!("expected a snapshot completion"),
        };
        assert!(error.is_none());
        apply_snapshot_loaded(&mut app, generation, snapshot_reply, error);
        assert_eq!(app.repos_state.snapshot_generation(), 7);
        assert_eq!(app.repos_state.snapshot().repositories[0].label, "alpha");
        assert!(!app.repos_state.is_in_flight());
        assert_eq!(client.requests().len(), 1);

        apply_snapshot_loaded(
            &mut app,
            generation.wrapping_add(99),
            Some(snapshot(99, Vec::new(), Vec::new())),
            None,
        );
        assert_eq!(
            app.repos_state.snapshot_generation(),
            7,
            "a stale completion is ignored"
        );

        app.repos_state.adopt_snapshot(snapshot(
            8,
            Vec::new(),
            vec![repo_group(
                "p1",
                "alpha",
                vec![session_row(
                    "s1",
                    "Working",
                    "p1",
                    SessionActivityStateDto::Open,
                    true,
                )],
            )],
        ));
        assert_eq!(tick_interval(&app), Some(REPOS_SPINNER_INTERVAL));
        app.close_dialog();
        assert!(!surface_open(&app));
        assert!(tick_interval(&app).is_none());
        assert!(!refresh(&mut app));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn pin_slot_is_fenced_and_errors_surface_without_replacing_snapshot() {
        let (mut app, mut rx, client) = app_with_surface(vec![
            reply(CoreResponse::ReposPanelSnapshot {
                snapshot: snapshot(3, Vec::new(), vec![repo_group("p1", "alpha", Vec::new())]),
            }),
            reply(CoreResponse::Error {
                code: "pin_denied".to_string(),
                message: "nope".to_string(),
            }),
            StubReply::Error("transport reset".to_string()),
        ]);

        toggle_pin(&mut app, "s1".to_string());
        assert!(app.repos_state.slot_loading(ReposMutationSlot::Pin));
        toggle_pin(&mut app, "s1".to_string());
        let command = next_command(&mut rx).await;
        let (request_id, snapshot_reply, error) = match command {
            TuiCommand::ReposPinFinished {
                request_id,
                snapshot,
                error,
            } => (request_id, snapshot, error),
            _ => panic!("expected a pin completion"),
        };
        assert!(error.is_none());
        apply_pin_finished(&mut app, request_id, snapshot_reply, error);
        assert!(!app.repos_state.slot_loading(ReposMutationSlot::Pin));
        assert_eq!(app.repos_state.snapshot_generation(), 3);
        let requests = client.requests();
        assert_eq!(requests.len(), 1, "a busy slot ignores the second toggle");
        assert!(matches!(
            &requests[0],
            CoreRequest::ReposPinToggle { session_id } if session_id == "s1"
        ));

        apply_pin_finished(
            &mut app,
            request_id.wrapping_add(50),
            Some(snapshot(50, Vec::new(), Vec::new())),
            None,
        );
        assert_eq!(
            app.repos_state.snapshot_generation(),
            3,
            "a stale pin completion is dropped"
        );

        toggle_pin(&mut app, "s1".to_string());
        let command = next_command(&mut rx).await;
        let (request_id, snapshot_reply, error) = match command {
            TuiCommand::ReposPinFinished {
                request_id,
                snapshot,
                error,
            } => (request_id, snapshot, error),
            _ => panic!("expected a pin completion"),
        };
        assert!(snapshot_reply.is_none());
        apply_pin_finished(&mut app, request_id, snapshot_reply, error);
        let slot_error = app
            .repos_state
            .slot_error(ReposMutationSlot::Pin)
            .unwrap_or_default();
        assert!(
            slot_error.contains("nope") && slot_error.contains("pin_denied"),
            "slot keeps the daemon error: {slot_error}"
        );
        assert_eq!(app.repos_state.snapshot_generation(), 3);

        toggle_pin(&mut app, "s1".to_string());
        let command = next_command(&mut rx).await;
        let (request_id, snapshot_reply, error) = match command {
            TuiCommand::ReposPinFinished {
                request_id,
                snapshot,
                error,
            } => (request_id, snapshot, error),
            _ => panic!("expected a pin completion"),
        };
        assert!(snapshot_reply.is_none());
        assert!(
            error
                .as_deref()
                .is_some_and(|message| message.contains("transport reset")),
            "transport error is propagated"
        );
        apply_pin_finished(&mut app, request_id, snapshot_reply, error);
        let slot_error = app
            .repos_state
            .slot_error(ReposMutationSlot::Pin)
            .unwrap_or_default();
        assert!(
            slot_error.contains("transport reset"),
            "slot keeps a transport error: {slot_error}"
        );
        assert_eq!(app.repos_state.snapshot_generation(), 3);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn new_session_success_closes_box_resets_flow_and_is_fenced() {
        let (mut app, mut rx, client) = app_with_surface(vec![reply(CoreResponse::Session {
            session: Session {
                id: "s-new".to_string(),
                project_id: "p1".to_string(),
                ..Default::default()
            },
        })]);
        let flow_before = app.repos_state.flow_revision();
        start_new_session(
            &mut app,
            "p1".to_string(),
            "new".to_string(),
            None,
            Some("main".to_string()),
            Some("feat".to_string()),
        );
        assert!(app.repos_state.slot_loading(ReposMutationSlot::NewSession));
        start_new_session(
            &mut app,
            "p1".to_string(),
            "new".to_string(),
            None,
            None,
            None,
        );
        let command = next_command(&mut rx).await;
        let (request_id, project_id, session, error) = match command {
            TuiCommand::ReposNewSessionStarted {
                request_id,
                project_id,
                session,
                error,
            } => (request_id, project_id, session, error),
            _ => panic!("expected a new-session completion"),
        };
        assert_eq!(project_id, "p1");
        assert!(error.is_none());
        let requests = client.requests();
        assert_eq!(requests.len(), 1, "a busy slot ignores the second start");
        match &requests[0] {
            CoreRequest::ReposNewSessionStart {
                project_id,
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
                idempotency_key,
            } => {
                assert_eq!(project_id, "p1");
                assert_eq!(worktree_kind, "new");
                assert!(worktree_id.is_none());
                assert_eq!(base_branch.as_deref(), Some("main"));
                assert_eq!(target_branch.as_deref(), Some("feat"));
                assert!(idempotency_key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("repos-")));
            }
            _ => panic!("expected a new-session start request"),
        }

        apply_new_session_started(&mut app, request_id, project_id, session, error);
        assert!(!app.repos_state.slot_loading(ReposMutationSlot::NewSession));
        assert_eq!(app.repos_state.last_worked_project_id(), Some("p1"));
        assert!(app.repos_state.flow_revision() > flow_before);
        assert_eq!(app.ui_state.dialog, Dialog::None);
        assert_eq!(app.focus_manager.active_dialog_type(), DialogType::None);

        apply_new_session_started(
            &mut app,
            request_id.wrapping_add(9),
            "p1".to_string(),
            None,
            None,
        );
        assert_eq!(app.repos_state.last_worked_project_id(), Some("p1"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn new_session_error_surfaces_on_slot_and_keeps_box_open() {
        let (mut app, mut rx, _client) = app_with_surface(vec![reply(CoreResponse::Error {
            code: "bad_branch".to_string(),
            message: "no such base".to_string(),
        })]);
        start_new_session(
            &mut app,
            "p1".to_string(),
            "new".to_string(),
            None,
            Some("missing".to_string()),
            None,
        );
        let command = next_command(&mut rx).await;
        let (request_id, project_id, session, error) = match command {
            TuiCommand::ReposNewSessionStarted {
                request_id,
                project_id,
                session,
                error,
            } => (request_id, project_id, session, error),
            _ => panic!("expected a new-session completion"),
        };
        assert!(session.is_none());
        assert!(error.as_deref().is_some_and(
            |message| message.contains("no such base") && message.contains("bad_branch")
        ));
        apply_new_session_started(&mut app, request_id, project_id, session, error);
        let slot_error = app
            .repos_state
            .slot_error(ReposMutationSlot::NewSession)
            .unwrap_or_default();
        assert!(
            slot_error.contains("no such base") && slot_error.contains("bad_branch"),
            "slot keeps the daemon error: {slot_error}"
        );
        assert_eq!(app.focus_manager.active_dialog_type(), DialogType::Repos);
        assert_eq!(app.repos_state.last_worked_project_id(), None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn registration_request_registers_workspace_then_project() {
        let workspace = WorkspaceSnapshot {
            workspace_id: "w1".to_string(),
            canonical_root: "/work/alpha".to_string(),
            display_name: "alpha".to_string(),
            target_kind: "local".to_string(),
            remote_host_id: None,
            remote_root: None,
            created_at: 1,
            last_opened_at: 1,
            archived_at: None,
            active_sessions: 0,
            services_active: false,
            active_leases: 0,
            config_revision: 0,
        };
        let project = ProjectSummaryDto {
            project_id: "p1".to_string(),
            display_name: "Alpha Repo".to_string(),
            lifecycle: "active".to_string(),
            description: None,
            tags: Vec::new(),
            time_last_opened_at: None,
            registration_source: "repos_panel".to_string(),
            archived_at: None,
            created_at: 1,
            updated_at: 1,
        };
        let client = ReposClient::new(vec![
            reply(CoreResponse::WorkspaceSnapshot { workspace }),
            reply(CoreResponse::ProjectRegistered { project }),
        ]);
        let (project_id, error) = register_local_repository_request(
            &client,
            9,
            "/work/alpha".to_string(),
            "Alpha Repo".to_string(),
        )
        .await;
        assert_eq!(project_id.as_deref(), Some("p1"));
        assert!(error.is_none());
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        match &requests[0] {
            CoreRequest::WorkspaceRegister { root } => assert_eq!(root, "/work/alpha"),
            _ => panic!("expected workspace registration first"),
        }
        match &requests[1] {
            CoreRequest::ProjectRegister { request } => {
                assert_eq!(request.workspace_id, "w1");
                assert_eq!(request.display_name, "Alpha Repo");
                assert_eq!(request.source, "repos_panel");
                assert!(request.repository_id.is_none());
            }
            _ => panic!("expected project registration second"),
        }

        let failing = ReposClient::new(vec![reply(CoreResponse::Error {
            code: "bad_root".to_string(),
            message: "not a directory".to_string(),
        })]);
        let (project_id, error) =
            register_local_repository_request(&failing, 3, "/nope".to_string(), "Nope".to_string())
                .await;
        assert!(project_id.is_none());
        let error = error.expect("registration error");
        assert!(
            error.contains("bad_root") && error.contains("not a directory"),
            "registration error keeps daemon context: {error}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn register_command_uses_path_basename_and_resets_flow() {
        let workspace = WorkspaceSnapshot {
            workspace_id: "w1".to_string(),
            canonical_root: "/work/alpha".to_string(),
            display_name: "alpha".to_string(),
            target_kind: "local".to_string(),
            remote_host_id: None,
            remote_root: None,
            created_at: 1,
            last_opened_at: 1,
            archived_at: None,
            active_sessions: 0,
            services_active: false,
            active_leases: 0,
            config_revision: 0,
        };
        let project = ProjectSummaryDto {
            project_id: "p1".to_string(),
            display_name: "alpha".to_string(),
            lifecycle: "active".to_string(),
            description: None,
            tags: Vec::new(),
            time_last_opened_at: None,
            registration_source: "repos_panel".to_string(),
            archived_at: None,
            created_at: 1,
            updated_at: 1,
        };
        let (mut app, mut rx, client) = app_with_surface(vec![
            reply(CoreResponse::WorkspaceSnapshot { workspace }),
            reply(CoreResponse::ProjectRegistered { project }),
        ]);
        let flow_before = app.repos_state.flow_revision();
        register_local_repository(&mut app, "/work/alpha/".to_string(), "   ".to_string());
        assert!(app.repos_state.slot_loading(ReposMutationSlot::Register));
        let command = next_command(&mut rx).await;
        let (request_id, label, error) = match command {
            TuiCommand::ReposRegisterFinished {
                request_id,
                label,
                error,
            } => (request_id, label, error),
            _ => panic!("expected a registration completion"),
        };
        assert!(error.is_none());
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        match &requests[1] {
            CoreRequest::ProjectRegister { request } => {
                assert_eq!(request.display_name, "alpha");
            }
            _ => panic!("expected project registration"),
        }
        apply_register_finished(&mut app, request_id, label, error);
        assert!(!app.repos_state.slot_loading(ReposMutationSlot::Register));
        assert!(app.repos_state.flow_revision() > flow_before);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn directory_picker_requests_and_creates_folders_through_daemon() {
        let listing = ReposDirectoryListDto {
            host_id: None,
            path: "/home/me".to_string(),
            parent: Some("/home".to_string()),
            entries: vec![ReposDirectoryEntryDto {
                name: "projects".to_string(),
                path: "/home/me/projects".to_string(),
                is_dir: true,
            }],
            truncated: false,
        };
        let created = ReposDirectoryEntryDto {
            name: "new".to_string(),
            path: "/home/me/new".to_string(),
            is_dir: true,
        };
        let (mut app, mut rx, client) = app_with_surface(vec![
            reply(CoreResponse::ReposDirectoryList { listing }),
            reply(CoreResponse::ReposDirectoryCreated { entry: created }),
        ]);

        request_directory(&mut app, None, None);
        assert!(app.repos_state.directory_loading());
        let command = next_command(&mut rx).await;
        let (generation, listing_reply, error) = match command {
            TuiCommand::ReposDirectoryLoaded {
                generation,
                listing,
                error,
            } => (generation, listing, error),
            _ => panic!("expected a directory listing completion"),
        };
        apply_directory_loaded(&mut app, generation, listing_reply, error);
        assert!(!app.repos_state.directory_loading());
        assert_eq!(
            app.repos_state
                .directory_listing()
                .map(|listing| listing.path.as_str()),
            Some("/home/me")
        );

        create_directory(
            &mut app,
            None,
            "/home/me".to_string(),
            "  new  ".to_string(),
        );
        assert!(app
            .repos_state
            .slot_loading(ReposMutationSlot::DirectoryCreate));
        let command = next_command(&mut rx).await;
        let (request_id, host_id, parent, entry, error) = match command {
            TuiCommand::ReposDirectoryCreated {
                request_id,
                host_id,
                parent,
                entry,
                error,
            } => (request_id, host_id, parent, entry, error),
            _ => panic!("expected a directory creation completion"),
        };
        assert_eq!(parent, "/home/me");
        assert!(host_id.is_none());
        assert!(error.is_none());
        apply_directory_created(&mut app, request_id, host_id, parent, entry, error);
        assert!(!app
            .repos_state
            .slot_loading(ReposMutationSlot::DirectoryCreate));
        let listing = app
            .repos_state
            .directory_listing()
            .expect("listing retained");
        assert!(listing
            .entries
            .iter()
            .any(|entry| entry.name == "new" && entry.is_dir));
        assert_eq!(
            app.repos_state.directory_highlight_path(),
            Some("/home/me/new")
        );

        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        match &requests[0] {
            CoreRequest::ReposDirectoryList { path, host_id } => {
                assert!(path.is_none());
                assert!(host_id.is_none());
            }
            _ => panic!("expected a directory listing request"),
        }
        match &requests[1] {
            CoreRequest::ReposDirectoryCreate {
                parent,
                name,
                host_id,
            } => {
                assert_eq!(parent, "/home/me");
                assert_eq!(name, "new");
                assert!(host_id.is_none());
            }
            _ => panic!("expected a directory creation request"),
        }

        create_directory(&mut app, None, "/home/me".to_string(), "   ".to_string());
        assert!(!app
            .repos_state
            .slot_loading(ReposMutationSlot::DirectoryCreate));
        assert_eq!(client.requests().len(), 2);
    }

    #[test]
    fn quick_switch_label_set_is_exactly_the_24_pin_slots() {
        let labels = codegg::protocol::dto::REPOS_PIN_LABELS;
        assert_eq!(labels.len(), 24);
        for label in labels {
            let mut chars = label.chars();
            let ch = chars.next().expect("slot label is not empty");
            assert!(chars.next().is_none(), "slot labels are one character");
            assert!(is_quick_switch_label(ch), "label {label} is accepted");
        }
        for rejected in ['z', 'A', '.', '/', ' '] {
            assert!(!is_quick_switch_label(rejected));
        }
    }

    #[test]
    fn quick_switch_matches_pinned_slot_labels_and_ignores_absent_slots() {
        let mut app = App::new_for_testing("/tmp/repos-quick-switch-test".to_string());
        app.repos_state
            .adopt_snapshot(pinned_snapshot("1", "s-pinned", "p1"));
        quick_switch(&mut app, '1');
        assert_eq!(app.repos_state.last_worked_project_id(), Some("p1"));

        let mut fallback = App::new_for_testing("/tmp/repos-quick-switch-test".to_string());
        let mut pinned = pinned_snapshot("1", "s-pinned", "p9");
        pinned.pinned[0].label = None;
        pinned.pinned[0].session.pin_label = Some("3".to_string());
        fallback.repos_state.adopt_snapshot(pinned);
        quick_switch(&mut fallback, '3');
        assert_eq!(fallback.repos_state.last_worked_project_id(), Some("p9"));

        let mut absent = App::new_for_testing("/tmp/repos-quick-switch-test".to_string());
        absent
            .repos_state
            .adopt_snapshot(pinned_snapshot("2", "s-pinned", "p1"));
        quick_switch(&mut absent, '1');
        assert_eq!(absent.repos_state.last_worked_project_id(), None);
    }

    #[test]
    fn quick_switch_key_is_consumed_only_in_main_composer_normal_mode() {
        let mut insert = App::new_for_testing("/tmp/repos-quick-switch-key".to_string());
        insert
            .repos_state
            .adopt_snapshot(pinned_snapshot("1", "s-pinned", "p1"));
        insert.ui_state.input_mode = InputMode::Insert;
        insert.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(insert.prompt_state.prompt.text(), "1");
        assert_eq!(insert.repos_state.last_worked_project_id(), None);

        let mut normal = App::new_for_testing("/tmp/repos-quick-switch-key".to_string());
        normal
            .repos_state
            .adopt_snapshot(pinned_snapshot("1", "s-pinned", "p1"));
        normal.ui_state.input_mode = InputMode::Normal;
        normal.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(normal.repos_state.last_worked_project_id(), Some("p1"));
        assert!(normal.prompt_state.prompt.text().is_empty());

        let mut shifted = App::new_for_testing("/tmp/repos-quick-switch-key".to_string());
        shifted
            .repos_state
            .adopt_snapshot(pinned_snapshot("!", "s-pinned", "p1"));
        shifted.ui_state.input_mode = InputMode::Normal;
        shifted.on_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::SHIFT));
        assert_eq!(shifted.repos_state.last_worked_project_id(), Some("p1"));

        let mut absent = App::new_for_testing("/tmp/repos-quick-switch-key".to_string());
        absent
            .repos_state
            .adopt_snapshot(pinned_snapshot("2", "s-pinned", "p1"));
        absent.ui_state.input_mode = InputMode::Normal;
        absent.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(absent.repos_state.last_worked_project_id(), None);
        assert!(
            absent.prompt_state.prompt.text().is_empty(),
            "an absent slot never leaks as typed text"
        );

        let mut bound = App::new_for_testing("/tmp/repos-quick-switch-key".to_string());
        bound
            .repos_state
            .adopt_snapshot(pinned_snapshot("1", "s-pinned", "p1"));
        bound.ui_state.input_mode = InputMode::Normal;
        bound
            .ui_state
            .bindings
            .insert((KeyModifiers::NONE, KeyCode::Char('1')), InputAction::Help);
        bound.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(
            bound.repos_state.last_worked_project_id(),
            None,
            "an explicit non-text binding keeps its binding"
        );

        let mut modal = App::new_for_testing("/tmp/repos-quick-switch-key".to_string());
        modal
            .repos_state
            .adopt_snapshot(pinned_snapshot("1", "s-pinned", "p1"));
        modal.ui_state.input_mode = InputMode::Normal;
        modal.open_repos_picker();
        modal.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(
            modal.repos_state.last_worked_project_id(),
            None,
            "an open dialog keeps the key out of the main composer"
        );
    }

    #[test]
    fn confirmations_capture_pending_repos_action_and_clear_on_push() {
        let mut app = App::new_for_testing("/tmp/repos-confirm-test".to_string());
        app.open_repos_picker();
        request_add_confirmation(&mut app, "/work/alpha".to_string(), "alpha".to_string());
        assert_eq!(app.ui_state.dialog, Dialog::Confirm);
        assert!(matches!(
            app.dialog_state.pending_repos_action,
            Some(PendingReposAction::AddLocalRepository { ref path, ref label })
                if path == "/work/alpha" && label == "alpha"
        ));
        request_remove_confirmation(&mut app, "p1".to_string(), "alpha".to_string());
        assert!(matches!(
            app.dialog_state.pending_repos_action,
            Some(PendingReposAction::RemoveProject { ref project_id }) if project_id == "p1"
        ));
        app.push_dialog(
            Dialog::Confirm,
            Box::new(ConfirmDialog::new(
                "Another".to_string(),
                "Confirmation".to_string(),
            )),
        );
        assert!(app.dialog_state.pending_repos_action.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_directory_and_registration_requests_carry_host_id() {
        let listing = ReposDirectoryListDto {
            host_id: Some("rh_1".to_string()),
            path: "/srv".to_string(),
            parent: Some("/".to_string()),
            entries: vec![ReposDirectoryEntryDto {
                name: "beta".to_string(),
                path: "/srv/beta".to_string(),
                is_dir: true,
            }],
            truncated: false,
        };
        let created = ReposDirectoryEntryDto {
            name: "new".to_string(),
            path: "/srv/new".to_string(),
            is_dir: true,
        };
        let workspace = WorkspaceSnapshot {
            workspace_id: "ws-new".to_string(),
            canonical_root: String::new(),
            display_name: "new".to_string(),
            target_kind: "ssh".to_string(),
            remote_host_id: Some("rh_1".to_string()),
            remote_root: Some("/srv/new".to_string()),
            created_at: 1,
            last_opened_at: 1,
            archived_at: None,
            active_sessions: 0,
            services_active: false,
            active_leases: 0,
            config_revision: 0,
        };
        let project = ProjectSummaryDto {
            project_id: "rp-new".to_string(),
            display_name: "new".to_string(),
            lifecycle: "active".to_string(),
            description: None,
            tags: Vec::new(),
            time_last_opened_at: None,
            registration_source: "remote-registration".to_string(),
            archived_at: None,
            created_at: 1,
            updated_at: 1,
        };
        let (mut app, mut rx, client) = app_with_surface(vec![
            reply(CoreResponse::ReposDirectoryList { listing }),
            reply(CoreResponse::ReposDirectoryCreated { entry: created }),
            reply(CoreResponse::WorkspaceRegisteredRemote { workspace, project }),
        ]);
        app.repos_state.adopt_snapshot(remote_snapshot(1));

        request_directory(&mut app, Some("rh_1".to_string()), None);
        let command = next_command(&mut rx).await;
        let (generation, listing_reply, error) = match command {
            TuiCommand::ReposDirectoryLoaded {
                generation,
                listing,
                error,
            } => (generation, listing, error),
            _ => panic!("expected a directory listing completion"),
        };
        assert!(error.is_none());
        apply_directory_loaded(&mut app, generation, listing_reply, error);
        assert_eq!(app.repos_state.directory_host_id(), Some("rh_1"));
        assert_eq!(
            app.repos_state
                .directory_listing()
                .and_then(|listing| listing.host_id.as_deref()),
            Some("rh_1")
        );

        create_directory(
            &mut app,
            Some("rh_1".to_string()),
            "/srv".to_string(),
            "new".to_string(),
        );
        let command = next_command(&mut rx).await;
        let (request_id, host_id, parent, entry, error) = match command {
            TuiCommand::ReposDirectoryCreated {
                request_id,
                host_id,
                parent,
                entry,
                error,
            } => (request_id, host_id, parent, entry, error),
            _ => panic!("expected a directory creation completion"),
        };
        assert_eq!(host_id.as_deref(), Some("rh_1"));
        assert_eq!(parent, "/srv");
        assert!(error.is_none());
        apply_directory_created(&mut app, request_id, host_id, parent, entry, error);
        assert!(app
            .repos_state
            .directory_listing()
            .is_some_and(|listing| listing.entries.iter().any(|entry| entry.name == "new")));
        assert_eq!(app.repos_state.directory_highlight_path(), Some("/srv/new"));

        request_directory_selection(
            &mut app,
            Some("rh_1".to_string()),
            "/srv/new".to_string(),
            "new".to_string(),
        );
        assert_eq!(app.ui_state.dialog, Dialog::Confirm);
        assert!(matches!(
            app.dialog_state.pending_repos_action,
            Some(PendingReposAction::AddRemoteRepository {
                ref host_id,
                ref path,
                ref label,
            }) if host_id == "rh_1" && path == "/srv/new" && label == "new"
        ));

        let flow_before = app.repos_state.flow_revision();
        apply_confirmed_action(
            &mut app,
            PendingReposAction::AddRemoteRepository {
                host_id: "rh_1".to_string(),
                path: "/srv/new".to_string(),
                label: "new".to_string(),
            },
        );
        assert!(app.repos_state.slot_loading(ReposMutationSlot::Register));
        let command = next_command(&mut rx).await;
        let (request_id, label, error) = match command {
            TuiCommand::ReposRegisterFinished {
                request_id,
                label,
                error,
            } => (request_id, label, error),
            _ => panic!("expected a registration completion"),
        };
        assert_eq!(label, "new");
        assert!(error.is_none());
        apply_register_finished(&mut app, request_id, label, error);
        assert!(!app.repos_state.slot_loading(ReposMutationSlot::Register));
        assert!(app.repos_state.flow_revision() > flow_before);

        let requests = client.requests();
        assert_eq!(requests.len(), 3);
        match &requests[0] {
            CoreRequest::ReposDirectoryList { path, host_id } => {
                assert!(path.is_none());
                assert_eq!(host_id.as_deref(), Some("rh_1"));
            }
            _ => panic!("expected a remote directory listing request"),
        }
        match &requests[1] {
            CoreRequest::ReposDirectoryCreate {
                parent,
                name,
                host_id,
            } => {
                assert_eq!(parent, "/srv");
                assert_eq!(name, "new");
                assert_eq!(host_id.as_deref(), Some("rh_1"));
            }
            _ => panic!("expected a remote directory creation request"),
        }
        match &requests[2] {
            CoreRequest::WorkspaceRegisterRemote { request } => {
                assert_eq!(request.host_id, "rh_1");
                assert_eq!(request.root, "/srv/new");
            }
            _ => panic!("expected a remote workspace registration request"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_directory_rejects_listing_for_another_host() {
        let (mut app, mut rx, _client) =
            app_with_surface(vec![reply(CoreResponse::ReposDirectoryList {
                listing: ReposDirectoryListDto {
                    host_id: None,
                    path: "/home/me".to_string(),
                    parent: None,
                    entries: Vec::new(),
                    truncated: false,
                },
            })]);
        app.repos_state.adopt_snapshot(remote_snapshot(1));
        request_directory(&mut app, Some("rh_1".to_string()), None);
        let command = next_command(&mut rx).await;
        let (generation, listing_reply, error) = match command {
            TuiCommand::ReposDirectoryLoaded {
                generation,
                listing,
                error,
            } => (generation, listing, error),
            _ => panic!("expected a directory listing completion"),
        };
        assert!(error.is_none());
        apply_directory_loaded(&mut app, generation, listing_reply, error);
        assert_eq!(app.repos_state.directory_host_id(), Some("rh_1"));
        assert!(app.repos_state.directory_listing().is_none());
        assert_eq!(
            app.repos_state.directory_error(),
            Some("the daemon returned a directory listing for another host")
        );
    }

    #[test]
    fn repos_add_host_handoff_opens_ssh_add_and_cancels_with_the_dialog() {
        let mut app = App::new_for_testing("/tmp/repos-add-host-handoff".to_string());
        app.open_repos_picker();
        open_add_remote_host(&mut app);
        assert!(app.repos_state.pending_remote_add());
        assert_eq!(app.focus_manager.active_dialog_type(), DialogType::Ssh);
        assert!(app.close_dialog().is_some());
        assert!(
            !app.repos_state.pending_remote_add(),
            "cancelling the /ssh box drops the repos add-host handoff"
        );
        assert_eq!(app.focus_manager.active_dialog_type(), DialogType::Repos);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_host_events_refresh_an_open_repos_panel() {
        let (mut app, mut rx, client) =
            app_with_surface(vec![reply(CoreResponse::ReposPanelSnapshot {
                snapshot: snapshot(2, Vec::new(), Vec::new()),
            })]);
        assert!(app.apply_core_event(CoreEvent::RemoteHostStatusChanged {
            host_id: "rh_1".to_string(),
            status: "connected".to_string(),
            status_detail: None,
            unauthenticated_fingerprints: Vec::new(),
        }));
        let command = next_command(&mut rx).await;
        let (generation, snapshot_reply, error) = match command {
            TuiCommand::ReposSnapshotLoaded {
                generation,
                snapshot,
                error,
            } => (generation, snapshot, error),
            _ => panic!("expected a repos snapshot refresh completion"),
        };
        assert!(error.is_none());
        apply_snapshot_loaded(&mut app, generation, snapshot_reply, error);
        assert_eq!(app.repos_state.snapshot_generation(), 2);
        assert_eq!(client.requests().len(), 1);

        let (mut app, mut rx, client) =
            app_with_surface(vec![reply(CoreResponse::ReposPanelSnapshot {
                snapshot: snapshot(3, Vec::new(), Vec::new()),
            })]);
        assert!(app.apply_core_event(CoreEvent::RemoteHostRemoved {
            host_id: "rh_1".to_string(),
        }));
        let command = next_command(&mut rx).await;
        let (generation, snapshot_reply, error) = match command {
            TuiCommand::ReposSnapshotLoaded {
                generation,
                snapshot,
                error,
            } => (generation, snapshot, error),
            _ => panic!("expected a repos snapshot refresh completion"),
        };
        assert!(error.is_none());
        apply_snapshot_loaded(&mut app, generation, snapshot_reply, error);
        assert_eq!(app.repos_state.snapshot_generation(), 3);
        assert_eq!(client.requests().len(), 1);
    }

    #[test]
    fn closing_confirm_dialog_clears_pending_repos_actions() {
        let mut app = App::new_for_testing("/tmp/repos-confirm-close-test".to_string());
        app.open_repos_picker();
        request_remove_confirmation(&mut app, "p1".to_string(), "alpha".to_string());
        assert_eq!(app.ui_state.dialog, Dialog::Confirm);
        assert!(app.dialog_state.pending_repos_action.is_some());
        app.process_msg(TuiMsg::CloseDialog);
        assert_eq!(app.ui_state.dialog, Dialog::Repos);
        assert!(app.dialog_state.pending_repos_action.is_none());

        let mut delete = App::new_for_testing("/tmp/repos-confirm-close-delete".to_string());
        delete.open_repos_picker();
        delete.process_msg(TuiMsg::ConfirmDeleteSession {
            session_id: "s1".to_string(),
        });
        assert_eq!(delete.ui_state.dialog, Dialog::Confirm);
        assert!(delete.dialog_state.pending_delete_session.is_some());
        delete.process_msg(TuiMsg::CloseDialog);
        assert_eq!(delete.ui_state.dialog, Dialog::Repos);
        assert!(delete.dialog_state.pending_delete_session.is_none());
    }
}
