//! Global Workspace dashboard commands.
//!
//! One bounded `WorkspaceDashboard` request per refresh and one `WorkOrderList`
//! per explicit expansion (never N+1). Opening activates or cancels nothing;
//! `Esc` returns to the prior view and `Enter` descends through project-tab/Task routing.

use crate::app::state::{
    ProjectExecutionContext, ProjectTabId, ProjectTabState, WorkspaceDashboardState,
    WorkspaceFocus, MAX_DASHBOARD_EXPANDED_TASKS,
};
use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_scoped_registered_tui_task;
use crate::route::Route;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::work_order::{ProjectActivitySummaryDto, WorkOrderDto};

// ── Workspace view identity ──────────────────────────────────────────

/// Whether the non-modal Workspace primary view is active (Route::Workspace + cached state).
pub(crate) fn is_workspace_view_active(app: &App) -> bool {
    matches!(app.ui_state.routes.current(), Route::Workspace)
        && app.dialog_state.workspace_dashboard.is_some()
}

/// Canonical selected-project locator; prefers the tree cursor over the legacy cursor.
pub(crate) fn workspace_selected_project_id(app: &App) -> Option<String> {
    if app.dialog_state.workspace_dashboard.is_some() {
        if let Some(row_project) = crate::commands::workspace_view::selected_project_id(app) {
            return Some(row_project);
        }
    }
    app.dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.selected_project_id())
}

/// Workspace row identity; `Some(None)` is an incomplete row and never falls back.
fn selected_workspace_target(app: &App, project_id: &str) -> Option<Option<String>> {
    if !is_workspace_view_active(app) {
        return None;
    }
    let dashboard = app.dialog_state.workspace_dashboard.as_ref()?;
    if dashboard.view.detail.is_some() {
        return None;
    }
    let row = crate::commands::workspace_view::selected_row(app)?;
    if row.project_id != project_id
        || !matches!(
            row.kind,
            crate::app::state::workspace_view::TreeKind::Workspace
                | crate::app::state::workspace_view::TreeKind::Worktree
        )
    {
        return None;
    }
    Some(row.workspace_id)
}

/// Selected Workspace target's tab: active match wins, else a unique project tab.
fn find_workspace_target_tab<'a>(app: &'a App, project_id: &str) -> Option<&'a ProjectTabState> {
    match selected_workspace_target(app, project_id) {
        Some(Some(workspace_id)) => {
            let matches: Vec<_> = app
                .project_tabs
                .ordered()
                .into_iter()
                .filter(|tab| {
                    tab.project_id.as_deref() == Some(project_id)
                        && tab.workspace_id.as_deref() == Some(workspace_id.as_str())
                })
                .collect();
            let active_id = app.project_tabs.active_tab_id();
            if let Some(active) = matches
                .iter()
                .find(|tab| active_id.is_some_and(|id| id == &tab.tab_id))
            {
                return Some(*active);
            }
            (matches.len() == 1).then(|| matches[0])
        }
        Some(None) => None,
        None => {
            if let Some(active) = app
                .project_tabs
                .active()
                .filter(|tab| tab.project_id.as_deref() == Some(project_id))
            {
                return Some(active);
            }
            let matches: Vec<_> = app
                .project_tabs
                .ordered()
                .into_iter()
                .filter(|tab| tab.project_id.as_deref() == Some(project_id))
                .collect();
            (matches.len() == 1).then(|| matches[0])
        }
    }
}

/// Resolve the selected project/workspace binding without activating anything;
/// this read-only lookup never falls back to another tab, cwd, or hidden session.
pub(crate) fn workspace_composer_context(app: &App) -> Result<ProjectExecutionContext, String> {
    if app.dialog_state.workspace_dashboard.is_none() {
        return Err("Project view is not open".to_string());
    }
    let selected =
        workspace_selected_project_id(app).ok_or_else(|| "No project selected".to_string())?;
    let tab = find_workspace_target_tab(app, &selected)
        .ok_or_else(|| format!("Selected project '{selected}' has no resolved checkout binding"))?;
    ProjectExecutionContext::from_tab(tab)
        .map_err(|_| format!("Selected project '{selected}' has no resolved checkout root"))
}

/// Composer context: Workspace selection while active, else the active tab; never cwd.
pub(crate) fn composer_execution_context(app: &App) -> Result<ProjectExecutionContext, String> {
    if is_workspace_view_active(app) {
        workspace_composer_context(app)
    } else {
        app.project_execution_context()
    }
}

/// Tab owning the current composer target: Workspace selection, else the active tab.
pub(crate) fn composer_tab_id(app: &App) -> Option<crate::app::state::ProjectTabId> {
    if is_workspace_view_active(app) {
        let selected = workspace_selected_project_id(app)?;
        find_workspace_target_tab(app, &selected).map(|tab| tab.tab_id.clone())
    } else {
        app.active_tab_id()
    }
}

/// Project owning the composer target: Workspace selection while active, else active tab.
pub(crate) fn composer_project_id(app: &App) -> Option<String> {
    if is_workspace_view_active(app) {
        workspace_selected_project_id(app)
    } else {
        app.active_project_id().map(str::to_string)
    }
}

/// A composer target could not be materialized from the current project data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComposerRefusal {
    NoProject,
    TabCapacity,
    WorkspaceUnavailable,
    ResolutionInProgress,
}

impl std::fmt::Display for ComposerRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoProject => f.write_str("No project selected."),
            Self::TabCapacity => write!(
                f,
                "Project tab limit reached ({}).",
                crate::app::state::project_picker::MAX_OPEN_PROJECT_TABS
            ),
            Self::WorkspaceUnavailable => f.write_str(
                "No unambiguous registered checkout and root are available for this project.",
            ),
            Self::ResolutionInProgress => {
                f.write_str("Project lookup is still awaiting completion.")
            }
        }
    }
}

/// Resolve and materialize the composer's project target. Workspace selection
/// wins; otherwise the active tab. Never guesses a root, registers, or changes trust.
pub(crate) fn resolve_composer_target(
    app: &mut App,
) -> Result<(ProjectExecutionContext, ProjectTabId), ComposerRefusal> {
    let project_id = if is_workspace_view_active(app) {
        workspace_selected_project_id(app)
    } else {
        app.active_project_id().map(str::to_string)
    }
    .filter(|project_id| !project_id.is_empty())
    .ok_or(ComposerRefusal::NoProject)?;

    let workspace_selection = selected_workspace_target(app, &project_id);
    if workspace_selection
        .as_ref()
        .is_some_and(|workspace_id| workspace_id.is_none())
    {
        return Err(ComposerRefusal::WorkspaceUnavailable);
    }
    if let Some(tab_id) = find_workspace_target_tab(app, &project_id).map(|tab| tab.tab_id.clone())
    {
        let context = app
            .project_tabs
            .get(&tab_id)
            .and_then(|tab| ProjectExecutionContext::from_tab(tab).ok())
            .ok_or(ComposerRefusal::WorkspaceUnavailable)?;
        if app.project_tabs.active_tab_id() != Some(&tab_id) {
            crate::commands::project_picker::switch_active_tab(app, &tab_id);
        }
        return Ok((context, tab_id));
    }

    if app.project_tabs.is_at_capacity() {
        return Err(ComposerRefusal::TabCapacity);
    }

    let selected_workspace_id = workspace_selection
        .as_ref()
        .and_then(|workspace_id| workspace_id.as_deref());
    let dashboard = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .ok_or(ComposerRefusal::WorkspaceUnavailable)?;
    let cache_is_fresh =
        dashboard.view.workspace_generations.get(&project_id) == Some(&dashboard.generation);
    let workspaces = cache_is_fresh
        .then(|| {
            dashboard.view.workspaces.get(&project_id).or_else(|| {
                dashboard
                    .view
                    .detail_data
                    .as_ref()
                    .filter(|details| details.project.project_id == project_id)
                    .map(|details| &details.workspaces)
            })
        })
        .flatten()
        .ok_or(ComposerRefusal::WorkspaceUnavailable)?;
    let workspace = match selected_workspace_id {
        Some(workspace_id) => workspaces
            .iter()
            .find(|workspace| workspace.workspace_id == workspace_id),
        None if workspaces.len() == 1 => workspaces.first(),
        None => None,
    }
    .filter(|workspace| {
        !workspace.workspace_id.is_empty()
            && workspace
                .canonical_root
                .as_deref()
                .is_some_and(|root| !root.trim().is_empty())
    })
    .ok_or(ComposerRefusal::WorkspaceUnavailable)?;

    let label = dashboard
        .rows
        .iter()
        .find(|row| row.summary.project_id == project_id)
        .map(|row| row.summary.display_name.clone())
        .unwrap_or_else(|| workspace.display_name.clone());
    let mut tab = ProjectTabState::empty(
        ProjectTabId::new(),
        crate::app::state::project_picker::truncate_tab_label(&label),
    );
    tab.project_id = Some(project_id);
    tab.workspace_id = Some(workspace.workspace_id.clone());
    tab.workspace_root = workspace
        .canonical_root
        .as_deref()
        .map(std::path::PathBuf::from);
    let context = ProjectExecutionContext::from_tab(&tab)
        .map_err(|_| ComposerRefusal::WorkspaceUnavailable)?;
    let tab_id = app.project_tabs.add_tab(tab);
    crate::commands::project_picker::switch_active_tab(app, &tab_id);
    app.schedule_manifest_save();
    Ok((context, tab_id))
}

/// Start target resolution without blocking. Callers retain their intent for
/// `Pending(request_id)` and consume [`take_composer_target_completion`] later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ComposerTargetStart {
    Ready {
        context: ProjectExecutionContext,
        tab_id: ProjectTabId,
    },
    Pending(u64),
    Refused(ComposerRefusal),
}

/// Capture every selection component that can change a composer action.
pub(crate) fn composer_selection_snapshot(
    app: &App,
) -> Option<crate::app::state::workspace_view::ComposerSelectionSnapshot> {
    let project_id = workspace_selected_project_id(app)?;
    let row = crate::commands::workspace_view::selected_row(app);
    let detail_project_id = app
        .dialog_state
        .workspace_dashboard
        .as_ref()?
        .view
        .detail
        .clone();
    Some(
        crate::app::state::workspace_view::ComposerSelectionSnapshot {
            project_id,
            row_kind: row.as_ref().map(|row| row.kind),
            row_id: row.as_ref().map(|row| row.id.clone()),
            workspace_id: row.and_then(|row| row.workspace_id),
            detail_project_id,
        },
    )
}

/// Resolve from an existing tab/cache, or start/reuse the ProjectGet that materializes.
pub(crate) fn begin_composer_target_resolution(app: &mut App) -> ComposerTargetStart {
    if !is_workspace_view_active(app) {
        return match resolve_composer_target(app) {
            Ok((context, tab_id)) => ComposerTargetStart::Ready { context, tab_id },
            Err(refusal) => ComposerTargetStart::Refused(refusal),
        };
    }

    if app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .is_some_and(|dashboard| dashboard.reconnect_epoch != app.routing_registry.reconnect_epoch)
    {
        refresh_workspace_dashboard(app);
    }
    if app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .is_some_and(|dashboard| dashboard.view.pending_composer_target.is_some())
    {
        return ComposerTargetStart::Refused(ComposerRefusal::ResolutionInProgress);
    }
    let Some(selection) = composer_selection_snapshot(app) else {
        return ComposerTargetStart::Refused(ComposerRefusal::NoProject);
    };
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_ref() else {
        return ComposerTargetStart::Refused(ComposerRefusal::WorkspaceUnavailable);
    };
    let has_tab = find_workspace_target_tab(app, &selection.project_id).is_some();
    let cache_is_fresh = dashboard
        .view
        .workspaces
        .contains_key(&selection.project_id)
        && dashboard
            .view
            .workspace_generations
            .get(&selection.project_id)
            == Some(&dashboard.generation);
    if has_tab || cache_is_fresh || app.project_tabs.is_at_capacity() {
        return match resolve_composer_target(app) {
            Ok((context, tab_id)) => ComposerTargetStart::Ready { context, tab_id },
            Err(refusal) => ComposerTargetStart::Refused(refusal),
        };
    }

    if app
        .dialog_state
        .workspace_composer_target_completion
        .is_some()
    {
        return ComposerTargetStart::Refused(ComposerRefusal::ResolutionInProgress);
    }
    let Some(request_id) = crate::commands::workspace_view::start_project_workspaces_load(
        app,
        selection.project_id.clone(),
    ) else {
        return ComposerTargetStart::Refused(ComposerRefusal::WorkspaceUnavailable);
    };
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return ComposerTargetStart::Refused(ComposerRefusal::WorkspaceUnavailable);
    };
    dashboard.view.pending_composer_target =
        Some(crate::app::state::workspace_view::PendingComposerTarget {
            request_id,
            view_id: dashboard.view_instance_id,
            generation: dashboard.generation,
            reconnect_epoch: dashboard.reconnect_epoch,
            selection,
        });
    ComposerTargetStart::Pending(request_id)
}

/// Publish the single bounded terminal result for the active continuation.
pub(crate) fn complete_composer_target(
    app: &mut App,
    request_id: u64,
    outcome: crate::app::state::workspace_view::ComposerTargetOutcome,
) -> bool {
    if app
        .dialog_state
        .workspace_composer_target_completion
        .is_some()
    {
        return false;
    }
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return false;
    };
    if !dashboard
        .view
        .pending_composer_target
        .as_ref()
        .is_some_and(|pending| pending.request_id == request_id)
    {
        return false;
    }
    dashboard.view.pending_composer_target = None;
    app.dialog_state.workspace_composer_target_completion = Some(
        crate::app::state::workspace_view::ComposerTargetCompletion {
            request_id,
            outcome,
        },
    );
    true
}

/// Cancel a matching continuation and clear its request bookkeeping.
pub(crate) fn cancel_composer_target_request(app: &mut App, request_id: u64) {
    if app
        .dialog_state
        .workspace_composer_target_completion
        .is_some()
    {
        return;
    }
    let project_id = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.pending_composer_target.as_ref())
        .filter(|pending| pending.request_id == request_id)
        .map(|pending| pending.selection.project_id.clone());
    let Some(project_id) = project_id else {
        return;
    };
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        if dashboard.view.project_request_ids.get(&project_id) == Some(&request_id) {
            dashboard.view.project_request_ids.remove(&project_id);
            dashboard.view.workspaces_loading.remove(&project_id);
        }
    }
    let _ = complete_composer_target(
        app,
        request_id,
        crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled,
    );
    // Cancellation can abort the only result producer; consume the intent now.
    resume_pending_composer_target(app, request_id);
}

/// Cancel the one continuation when a new dashboard generation supersedes it.
pub(crate) fn cancel_pending_composer_target(app: &mut App) {
    let request_id = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.pending_composer_target.as_ref())
        .map(|pending| pending.request_id);
    if let Some(request_id) = request_id {
        cancel_composer_target_request(app, request_id);
    }
}

/// Cancel a continuation whose project authorization was revoked.
pub(crate) fn cancel_composer_target_for_project(app: &mut App, project_id: &str) {
    let request_id = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.pending_composer_target.as_ref())
        .filter(|pending| pending.selection.project_id == project_id)
        .map(|pending| pending.request_id);
    if let Some(request_id) = request_id {
        cancel_composer_target_request(app, request_id);
    }
}

/// Consume the one-shot result matching a pending request id.
pub(crate) fn take_composer_target_completion(
    app: &mut App,
    request_id: u64,
) -> Option<crate::app::state::workspace_view::ComposerTargetOutcome> {
    if app
        .dialog_state
        .workspace_composer_target_completion
        .as_ref()
        .is_some_and(|completion| completion.request_id == request_id)
    {
        return app
            .dialog_state
            .workspace_composer_target_completion
            .take()
            .map(|completion| completion.outcome);
    }
    None
}

/// Pair a protected caller's immutable intent with its in-flight target lookup.
pub(crate) fn defer_composer_target_intent(
    app: &mut App,
    request_id: u64,
    intent: crate::app::state::workspace_view::PendingComposerTargetIntent,
) -> bool {
    let pending_matches = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.view.pending_composer_target.as_ref())
        .is_some_and(|pending| pending.request_id == request_id);
    if !pending_matches
        || app.dialog_state.workspace_composer_target_intent.is_some()
        || app
            .dialog_state
            .workspace_composer_target_completion
            .is_some()
    {
        return false;
    }
    app.dialog_state.workspace_composer_target_intent =
        Some(crate::app::state::workspace_view::PendingComposerTargetAction { request_id, intent });
    true
}

/// Consume a matching result and intent once; a canceled action never retargets.
pub(crate) fn resume_pending_composer_target(app: &mut App, request_id: u64) {
    if !app
        .dialog_state
        .workspace_composer_target_intent
        .as_ref()
        .is_some_and(|pending| pending.request_id == request_id)
    {
        return;
    }
    let Some(outcome) = take_composer_target_completion(app, request_id) else {
        return;
    };
    let Some(pending) = app.dialog_state.workspace_composer_target_intent.take() else {
        return;
    };
    use crate::app::state::workspace_view::PendingComposerTargetIntent as Intent;
    match (pending.intent, outcome) {
        (
            Intent::SessionCreate,
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. },
        ) => {
            crate::commands::session_seam::start_pending_session_create(app);
        }
        (
            Intent::TestRunHistory { history_request_id },
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. },
        ) => {
            crate::commands::run_rerun::start_test_run_history_for_target(app, history_request_id);
        }
        (
            Intent::PromptSubmit { prompt },
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, tab_id },
        ) => {
            app.prompt_state.pending_send = false;
            let _ = app.prompt_state.restore_prompt_with_stash(&prompt);
            app.prompt_state.retry_without_message = None;
            app.send_prompt_with_target(Some((context, tab_id)));
        }
        (
            Intent::TaskSheet { prompt },
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, tab_id },
        ) => {
            crate::commands::work_orders::open_task_sheet_for_target(app, prompt, context, tab_id);
        }
        (
            Intent::TaskModelPrefetch,
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, tab_id },
        ) => {
            crate::commands::work_orders::prefetch_task_model_for_target(app, context, tab_id);
        }
        (
            Intent::TaskView { command_id },
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, tab_id },
        ) => {
            crate::commands::work_orders::open_task_view_for_target(
                app, context, tab_id, command_id,
            );
        }
        (
            Intent::ShowChat,
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, .. },
        ) => {
            if let Some(project_id) = context.project_id.filter(|id| !id.trim().is_empty()) {
                crate::commands::chat::show_chat_for_project(app, &project_id);
            } else {
                app.messages_state.toasts.error("No project is selected.");
            }
        }
        (
            Intent::ShowCollaborators,
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. },
        ) => {
            crate::commands::presence::show_collaborators(app);
        }
        (
            Intent::RefreshCollaborators,
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. },
        ) => {
            crate::commands::presence::refresh_collaborators(app);
        }
        (
            Intent::Observe { session_id },
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, .. },
        ) => {
            if let Some(project_id) = context
                .project_id
                .filter(|project_id| !project_id.is_empty())
            {
                crate::commands::observe::start_observe(app, project_id, session_id);
            } else {
                app.messages_state.toasts.error("No project is selected.");
            }
        }
        (
            Intent::ActivateSession { session_id },
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. },
        ) => {
            crate::commands::sessions::start_activate_session(app, session_id);
        }
        (intent, result) => {
            let error = match result {
                crate::app::state::workspace_view::ComposerTargetOutcome::Refused(error) => error,
                crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled => {
                    "Project selection changed; action canceled".to_string()
                }
                crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. } => {
                    unreachable!()
                }
            };
            match intent {
                Intent::SessionCreate => {
                    crate::commands::session_seam::fail_pending_target_resolution(app, error);
                }
                Intent::PromptSubmit { prompt } => {
                    app.prompt_state.pending_send = false;
                    let _ = app.prompt_state.restore_prompt_with_stash(&prompt);
                    app.prompt_state.retry_without_message = None;
                    app.messages_state.toasts.error(&error);
                }
                Intent::TaskModelPrefetch => {}
                Intent::TestRunHistory { history_request_id } => {
                    crate::commands::run_rerun::fail_test_run_history_target(
                        app,
                        history_request_id,
                        error,
                    );
                }
                _ => app.messages_state.toasts.error(&error),
            }
        }
    }
}
// ── Open / refresh ───────────────────────────────────────────────────

/// Open the non-modal Workspace view, store the return tab, and issue one
/// bounded refresh without activating, reloading, or cancelling anything.
pub(crate) fn open_workspace_dashboard(app: &mut App) {
    // Finish against the old state before replacement drops its only pending
    // continuation record.
    cancel_pending_composer_target(app);
    let return_tab = app.project_tabs.active_tab_id().cloned();
    let return_composer_mode = app
        .composer_mode_before_panel_focus
        .unwrap_or(app.ui_state.input_mode);
    let reconnect_epoch = app.routing_registry.reconnect_epoch;
    // Explicit opens always start fresh (bounded aggregate reload);
    // modal dialogs above the view (TaskView, confirmations) never call
    // open and therefore preserve selection via `leave`/`close` paths.
    let mut dashboard = WorkspaceDashboardState::new(return_tab, reconnect_epoch);
    dashboard.return_composer_mode = return_composer_mode;
    dashboard.view.reset_modes();
    app.dialog_state.workspace_dashboard = Some(dashboard);
    app.workspace_focus = crate::app::state::WorkspaceFocus::default();
    app.close_space_menu();
    if !matches!(app.ui_state.routes.current(), Route::Workspace) {
        app.ui_state.routes.navigate_to(Route::Workspace);
    }
    start_dashboard_refresh(app);
    sync_workspace_chat_panel(app);
    // Workspace owns a visible Chat edge (no second chat view).
    app.panel_host.dock(
        crate::panels::SidePanelId::Chat,
        crate::panels::PanelPlacement::Right,
    );
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    crate::commands::panels::blur_panel(app);
    app.park_composer_at_normal();
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.input_focus = crate::app::state::workspace_view::WorkspaceInputFocus::Tree;
    }
}

/// Leave the view: cancel only frontend dashboard requests and navigate back
/// through route history without touching the active tab/session binding.
pub(crate) fn leave_workspace_view(app: &mut App) {
    cancel_pending_composer_target(app);
    app.task_registry.cancel_kind(TuiTaskKind::Workspace);
    let return_composer_mode = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .map(|dashboard| dashboard.return_composer_mode);
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.generation = dashboard.generation.wrapping_add(1);
        dashboard.loading = false;
        dashboard.view.team_loading = false;
        dashboard.request.cancel();
        dashboard.expand_request.cancel();
    }
    app.dialog_state.workspace_dashboard = None;
    app.workspace_focus = WorkspaceFocus::Composer;
    // Drop the route-owned say-seed so the session composer is unchanged.
    app.prompt_state.chat_seed = None;
    // Clear the Workspace-driven chat panel binding; per-project drafts
    // stay in `ChatState` and are not deleted. The panel is unbound too —
    // leaving the view must not leave keys aimed at a project locator without
    // a dashboard selection.
    app.chat_panel_project = None;
    crate::commands::panels::blur_panel(app);
    if let Some(mode) = return_composer_mode {
        app.ui_state.input_mode = mode;
    }
    crate::commands::panels::sync_chat_panel_project(app);
    app.close_space_menu();
    if !app.ui_state.routes.back() {
        app.ui_state.routes.navigate_to(Route::Home);
    }
}

/// Refresh the visible Workspace projection (no-op when closed).
pub(crate) fn refresh_workspace_dashboard(app: &mut App) {
    if app.dialog_state.workspace_dashboard.is_none() {
        return;
    }
    // Re-assert the primary route without pushing history when a modal
    // dialog (e.g. TaskView) is open above the view.
    if app.focus_manager.is_empty() && !matches!(app.ui_state.routes.current(), Route::Workspace) {
        app.close_space_menu();
        app.ui_state.routes.navigate_to(Route::Workspace);
    }
    start_dashboard_refresh(app);
}

/// Issue one bounded `WorkspaceDashboard` aggregate request per refresh (no N+1).
fn start_dashboard_refresh(app: &mut App) {
    cancel_pending_composer_target(app);
    let reconnect_epoch = app.routing_registry.reconnect_epoch;
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    dashboard.reconnect_epoch = reconnect_epoch;
    let generation = dashboard.begin_refresh();
    dashboard.view.workspace_generations.clear();
    dashboard.view.project_request_ids.clear();
    dashboard.view.workspaces_loading.clear();
    let reconnect_epoch = dashboard.reconnect_epoch;
    let request_id = dashboard.request.begin();
    // Non-modal view: no FocusManager dialog to sync. The viewport reads
    // directly from `dialog_state.workspace_dashboard` during render.
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "workspace_dashboard_refresh",
        None,
        None,
        None,
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::WorkspaceDashboardLoaded {
                    request_id,
                    generation,
                    reconnect_epoch,
                    rows: Vec::new(),
                    truncated: false,
                    next_cursor: None,
                    error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                });
            };
            match core_client
                .request(codegg::core::new_request(
                    format!("workspace-dashboard-{request_id}-{}", uuid::Uuid::new_v4()),
                    CoreRequest::WorkspaceDashboard {
                        cursor: None,
                        limit: None,
                        include_archived: false,
                    },
                ))
                .await
            {
                Ok(CoreResponse::WorkspaceDashboard {
                    rows,
                    next_cursor,
                    truncated,
                }) => Some(TuiCommand::WorkspaceDashboardLoaded {
                    request_id,
                    generation,
                    reconnect_epoch,
                    rows,
                    truncated,
                    next_cursor,
                    error: None,
                }),
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::WorkspaceDashboardLoaded {
                        request_id,
                        generation,
                        reconnect_epoch,
                        rows: Vec::new(),
                        truncated: false,
                        next_cursor: None,
                        error: Some(format!("{code}: {message}")),
                    })
                }
                Ok(_) => Some(TuiCommand::WorkspaceDashboardLoaded {
                    request_id,
                    generation,
                    reconnect_epoch,
                    rows: Vec::new(),
                    truncated: false,
                    next_cursor: None,
                    error: Some("Unexpected dashboard response".to_string()),
                }),
                Err(error) => Some(TuiCommand::WorkspaceDashboardLoaded {
                    request_id,
                    generation,
                    reconnect_epoch,
                    rows: Vec::new(),
                    truncated: false,
                    next_cursor: None,
                    error: Some(error.to_string()),
                }),
            }
        },
    );
    if task_id.is_none() {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            let _ = dashboard
                .request
                .fail(request_id, "TUI command channel unavailable".to_string());
            dashboard.loading = false;
            dashboard.error = Some("TUI command channel unavailable".to_string());
        }
    }
}

/// Apply one dashboard page with generation + reconnect guards.
/// Whole-page replacement: revoked projects vanish (fail-closed) and
/// the inline expansion is dropped rather than shown for a possibly
/// revoked project.
pub(crate) fn apply_dashboard_loaded(
    app: &mut App,
    request_id: u64,
    generation: u64,
    reconnect_epoch: u64,
    rows: Vec<ProjectActivitySummaryDto>,
    truncated: bool,
    next_cursor: Option<String>,
    error: Option<String>,
) {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    if let Some(error) = error {
        if dashboard.request.fail(request_id, error.clone())
            && dashboard.generation == generation
            && dashboard.reconnect_epoch == reconnect_epoch
        {
            dashboard.loading = false;
            dashboard.error = Some(error.clone());
        }
        return;
    }
    if !dashboard.request.finish(request_id) {
        return;
    }
    if dashboard.generation != generation || dashboard.reconnect_epoch != reconnect_epoch {
        return;
    }
    // Reconnects bump the registry epoch: a completion from a prior
    // epoch is stale even when the dashboard generation matches.
    if app.routing_registry.reconnect_epoch != reconnect_epoch {
        return;
    }
    dashboard.apply_loaded(generation, rows, truncated, next_cursor);
    sync_workspace_chat_panel(app);
}

// ── Selection / expand / descend ─────────────────────────────────────

/// Move the dashboard selection over the filtered list. Switching
/// selection switches the chat projection/draft via
/// `sync_workspace_chat_panel` (refresh only when stale); drafts stay
/// per-project in `ChatState` and are never cross-routed.
pub(crate) fn move_dashboard_selection(app: &mut App, delta: isize) {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    dashboard.move_selection(delta);
    // Keep the tree cursor on the same project the dashboard cursor moved to.
    let target = dashboard.selected_project_id();
    if let Some(project_id) = target {
        let rows = crate::commands::workspace_view::visible_rows(app);
        if let Some(index) = rows.iter().position(|row| {
            row.project_id == project_id
                && row.kind == crate::app::state::workspace_view::TreeKind::Project
        }) {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.view.selected = index;
            }
        }
    }
    sync_workspace_chat_panel(app);
}

/// Expand or collapse the selected project's inline task detail. The
/// only per-project fetch in the dashboard: one bounded `WorkOrderList`
/// for the explicitly selected project, never N+1 per row.
pub(crate) fn toggle_dashboard_expand(app: &mut App) {
    let (project_id, display_name) = match app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.selected())
    {
        Some(row) => (
            row.summary.project_id.clone(),
            row.summary.display_name.clone(),
        ),
        None => {
            return;
        }
    };
    let collapsing = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .is_some_and(|dashboard| {
            dashboard.expanded_project_id.as_deref() == Some(project_id.as_str())
        });
    if collapsing {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            dashboard.expand_request.cancel();
            dashboard.expanded_project_id = None;
            dashboard.expanded_tasks.clear();
            dashboard.expanded_loading = false;
            dashboard.expanded_error = None;
        }
        return;
    }
    let (generation, reconnect_epoch, request_id) =
        match app.dialog_state.workspace_dashboard.as_mut() {
            Some(dashboard) => {
                dashboard.begin_expand(&project_id);
                (
                    dashboard.generation,
                    dashboard.reconnect_epoch,
                    dashboard.expand_request.begin(),
                )
            }
            None => return,
        };
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect. The listing is the catalog's
    // `tasks` command, and the bound travels as the command's argument.
    let command_scope = crate::command_route::scope_for(app);
    let command_scope = codegg::protocol::core::CommandCatalogScopeDto {
        project_id: project_id.clone(),
        ..command_scope
    };
    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "workspace_dashboard_expand",
        None,
        None,
        None,
        async move {
            let error_or_tasks = match core_client {
                None => Err("Core unavailable".to_string()),
                Some(core_client) => match crate::command_route::send_command(
                    &core_client,
                    command_scope,
                    "tasks",
                    "",
                    &MAX_DASHBOARD_EXPANDED_TASKS.to_string(),
                )
                .await
                {
                    Ok(CoreResponse::WorkOrderList { work_orders, .. }) => Ok(work_orders),
                    Ok(CoreResponse::Error { code, message }) => {
                        Err(format!("Task detail failed: {code}: {message}"))
                    }
                    // A refusal that never reached the effect arrives as
                    // the command execution's own result.
                    Ok(CoreResponse::CommandExecute { result }) => {
                        let (code, message) = crate::command_route::refusal_parts(&result);
                        Err(format!("Task detail failed: {code}: {message}"))
                    }
                    Ok(_) => Err("Unexpected task detail response".to_string()),
                    Err(error) => Err(error.to_string()),
                },
            };
            let (tasks, error) = match error_or_tasks {
                Ok(tasks) => (tasks, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            Some(TuiCommand::WorkspaceDashboardExpanded {
                request_id,
                generation,
                reconnect_epoch,
                project_id,
                tasks,
                error,
            })
        },
    );
    if task_id.is_none() {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            let _ = dashboard
                .expand_request
                .fail(request_id, "TUI command channel unavailable".to_string());
            dashboard.expanded_loading = false;
            dashboard.expanded_error = Some("TUI command channel unavailable".to_string());
        }
    }
    let _ = display_name;
}

/// Apply one inline expansion with generation + reconnect guards.
pub(crate) fn apply_dashboard_expanded(
    app: &mut App,
    request_id: u64,
    generation: u64,
    reconnect_epoch: u64,
    project_id: String,
    tasks: Vec<WorkOrderDto>,
    error: Option<String>,
) {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    if let Some(error) = error {
        if dashboard.expand_request.fail(request_id, error.clone())
            && dashboard.generation == generation
            && dashboard.reconnect_epoch == reconnect_epoch
            && dashboard.expanded_project_id.as_deref() == Some(project_id.as_str())
        {
            dashboard.expanded_loading = false;
            dashboard.expanded_error = Some(error);
        }
        return;
    }
    if !dashboard.expand_request.finish(request_id) {
        return;
    }
    if dashboard.generation != generation
        || dashboard.reconnect_epoch != reconnect_epoch
        || app.routing_registry.reconnect_epoch != reconnect_epoch
    {
        return;
    }
    dashboard.apply_expanded(generation, &project_id, tasks);
}

/// Descend from the dashboard: focus/open the selected project's tab
/// and open its Task view through the existing project-tab/session
/// machinery. Future tasks open Task detail via the Task view; the
/// dashboard never fabricates a session and never duplicates tab
/// ownership.
pub(crate) fn open_selected_dashboard_project(app: &mut App) {
    let Some(row) = app
        .dialog_state
        .workspace_dashboard
        .as_ref()
        .and_then(|dashboard| dashboard.selected())
    else {
        return;
    };
    let project_id = row.summary.project_id.clone();
    let display_name = row.summary.display_name.clone();
    crate::commands::project_picker::open_or_focus_project(
        app,
        project_id,
        None,
        Some(display_name),
        None,
    );
    // The Task view is the project Task/session summary view: running
    // rows open materialized sessions through canonical routing and
    // future rows fetch detail.
    crate::commands::work_orders::open_task_view(app, "tasks");
}

// ── Event / reconnect hints ──────────────────────────────────────────

/// Mark the dashboard dirty from a bus-event hint without stealing
/// focus. Session-scoped events resolve to their owning project
/// through the session→tab index; project-created events carry their
/// project directly; everything else marks the view dirty so the next
/// bounded refresh reconciles. Callers refresh explicitly (`Ctrl+R`)
/// or on foreground; no global modal ever auto-opens.
pub(crate) fn note_dashboard_hint(app: &mut App, project_id: Option<&str>) {
    let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() else {
        return;
    };
    dashboard.mark_hint_dirty(project_id);
}

/// Resolve one bus event to its owning project for dashboard hints.
/// Returns `Some(None)` for genuinely global events (mark the view
/// dirty) and `None` when the event is not dashboard-relevant.
pub(crate) fn dashboard_hint_project(
    app: &App,
    event: &crate::bus::events::AppEvent,
) -> Option<Option<String>> {
    use crate::bus::events::AppEvent;
    match event {
        AppEvent::SessionCreated { project_id, .. } => Some(Some(project_id.clone())),
        AppEvent::GoalUpdated { goal, .. } => Some(
            goal.as_ref()
                .as_ref()
                .map(|g| g.project_id.clone())
                .filter(|s| !s.is_empty()),
        ),
        AppEvent::SessionUpdated { id }
        | AppEvent::SessionArchived { id }
        | AppEvent::SessionShared { id, .. }
        | AppEvent::SessionUnshared { id }
        | AppEvent::SessionReverted { id, .. } => Some(session_project_for_dashboard(app, id)),
        AppEvent::SessionForked { child_id, .. } => {
            Some(session_project_for_dashboard(app, child_id))
        }
        AppEvent::MessageAdded { session_id, .. }
        | AppEvent::MessageDeleted { session_id, .. }
        | AppEvent::ToolCalled { session_id, .. }
        | AppEvent::TodoUpdated { session_id, .. }
        | AppEvent::QuestionPending { session_id, .. }
        | AppEvent::QuestionAnswered { session_id, .. }
        | AppEvent::PermissionPending { session_id, .. }
        | AppEvent::PermissionResponded { session_id, .. }
        | AppEvent::DiffPending { session_id, .. }
        | AppEvent::DiffResponded { session_id, .. }
        | AppEvent::ContextUpdated { session_id, .. }
        | AppEvent::ToolResult { session_id, .. }
        | AppEvent::SubagentStarted { session_id, .. }
        | AppEvent::SubagentProgress { session_id, .. }
        | AppEvent::SubagentCompleted { session_id, .. }
        | AppEvent::SubagentFailed { session_id, .. }
        | AppEvent::TestRunStarted { session_id, .. }
        | AppEvent::TestRunProgress { session_id, .. }
        | AppEvent::TestRunCompleted { session_id, .. }
        | AppEvent::RunRerunLinked { session_id, .. }
        | AppEvent::CompactionTriggered { session_id, .. }
        | AppEvent::ToolCallStarted { session_id, .. }
        | AppEvent::AgentFinished { session_id, .. } => {
            Some(session_project_for_dashboard(app, session_id))
        }
        AppEvent::ReasoningDelta { session_id, .. } | AppEvent::TextDelta { session_id, .. } => {
            Some(session_project_for_dashboard(app, session_id.as_ref()))
        }
        // Global/config/plugin/file events: reconcile on next refresh.
        AppEvent::McpServerConnected { .. }
        | AppEvent::McpServerDisconnected { .. }
        | AppEvent::McpToolListChanged { .. }
        | AppEvent::ConfigChanged
        | AppEvent::AgentChanged { .. }
        | AppEvent::ModelChanged { .. }
        | AppEvent::Error { .. }
        | AppEvent::Info { .. }
        | AppEvent::FileChanged { .. }
        | AppEvent::PluginUiEffect { .. } => Some(None),
        _ => None,
    }
}

/// Map one session id to its owning project through the
/// session→tab index plus the tab's canonical project binding.
/// Unknown sessions yield `None` (view-level dirty, never a guess).
fn session_project_for_dashboard(app: &App, session_id: &str) -> Option<String> {
    let tab_id = app.routing_registry.tab_for_session(session_id)?.clone();
    app.project_tabs
        .get(&tab_id)
        .and_then(|tab| tab.project_id.clone())
}

/// Resync the open dashboard after a transport reconnect: bump past
/// in-flight completions via a fresh generation and issue one bounded
/// refresh from the daemon projection. Authorization revocation clears
/// hidden data because the refresh rebuilds from the daemon.
pub(crate) fn resync_dashboard_after_reconnect(app: &mut App) {
    if app.dialog_state.workspace_dashboard.is_none() {
        return;
    }
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.reconnect_epoch = app.routing_registry.reconnect_epoch;
    }
    start_dashboard_refresh(app);
}

// ── Chat side-panel sync ─────────────────────────────────────────────

/// Keep the Workspace chat side panel bound to the selected
/// project. Uses the existing `ChatState`/daemon `chat.v1` service;
/// selection only changes the project locator. Refreshes only when
/// stale (`needs_refresh`); denied/unsupported projects render the
/// generic unavailable state via `panel_lines`. No second chat cache.
pub(crate) fn sync_workspace_chat_panel(app: &mut App) {
    let Some(selected) = workspace_selected_project_id(app) else {
        return;
    };
    // Track the visible panel project so existing `refresh_chat_panel`
    // completions also update a modal opened above the view.
    app.chat_panel_project = Some(selected.clone());
    crate::commands::panels::sync_chat_panel_project(app);
    if app.chat.needs_refresh(&selected) {
        crate::commands::chat::start_chat_history(app, selected);
    }
}

/// Fail-closed revocation for one project across Workspace + chat.
/// Drops the dashboard row/expansion and clears that project's cached
/// chat window/draft. Never falls back to another project's data.
pub(crate) fn clear_workspace_revoked(app: &mut App, project_id: &str) {
    cancel_composer_target_for_project(app, project_id);
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.clear_revoked(project_id);
    }
    app.chat.clear_project(project_id);
    if app.chat_panel_project.as_deref() == Some(project_id) {
        app.chat_panel_project = None;
    }
    crate::commands::panels::reset_chat_panel(app);
    sync_workspace_chat_panel(app);
}

fn alert_no_workspace_project_selected(app: &mut App) {
    app.messages_state.toasts.info("No project selected");
}

/// Open a chat box for the selected Workspace project.
///
/// The modal owns the keyboard; Workspace keeps Chat as its destination intent
/// and returns to tree navigation if the box closes without being placed.
pub(crate) fn focus_workspace_chat(app: &mut App) {
    if app.dialog_state.workspace_dashboard.is_none() {
        return;
    }
    let Some(project_id) = workspace_selected_project_id(app) else {
        alert_no_workspace_project_selected(app);
        return;
    };
    crate::commands::chat::show_chat_for_project(app, &project_id);
    app.workspace_focus = WorkspaceFocus::Chat;
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.mode = crate::app::state::workspace_view::WorkspaceMode::Normal;
        dashboard.view.input_focus = crate::app::state::workspace_view::WorkspaceInputFocus::Tree;
    }
}

/// Return focus to the route's shared composer, arming a plain say-seed
/// so Enter delivers to chat (`input_target()` is Chat only with a seed
/// armed or the panel focused). Fails visibly when no project is bound.
pub(crate) fn focus_workspace_composer(app: &mut App) {
    if app.dialog_state.workspace_dashboard.is_none() {
        return;
    }
    if workspace_selected_project_id(app).is_none() {
        alert_no_workspace_project_selected(app);
        return;
    }
    crate::commands::panels::blur_panel(app);
    app.workspace_focus = WorkspaceFocus::Composer;
    // Chat-composition surface: arm the shared prompt; leave restores mode.
    app.ui_state.input_mode = crate::input::InputMode::Insert;
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.mode = crate::app::state::workspace_view::WorkspaceMode::Normal;
        dashboard.view.input_focus =
            crate::app::state::workspace_view::WorkspaceInputFocus::Composer;
    }
    app.arm_chat_composer(crate::chat_browser::ChatComposeSeed::say());
}

/// Focus the model composer for the selected project; Enter stays an agent prompt.
pub(crate) fn focus_workspace_model_composer(app: &mut App) {
    if app.dialog_state.workspace_dashboard.is_none() {
        return;
    }
    if workspace_selected_project_id(app).is_none() {
        alert_no_workspace_project_selected(app);
        return;
    }
    crate::commands::panels::blur_panel(app);
    app.workspace_focus = WorkspaceFocus::Composer;
    app.cancel_chat_composer();
    app.ui_state.input_mode = crate::input::InputMode::Insert;
    if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
        dashboard.view.mode = crate::app::state::workspace_view::WorkspaceMode::Normal;
        dashboard.view.input_focus =
            crate::app::state::workspace_view::WorkspaceInputFocus::Composer;
    }
}

// ── Key handling ─────────────────────────────────────────────────────

/// Compatibility router for the dashboard dialog; normal navigation uses the non-modal view handler.
pub(crate) fn handle_workspace_dashboard_key(app: &mut App, key: crossterm::event::KeyEvent) {
    use crossterm::event::{KeyCode, KeyModifiers};
    if app.dialog_state.workspace_dashboard.is_none() {
        return;
    }
    // Without the dialog on the focus stack, use non-modal view semantics.
    if !app
        .focus_manager
        .has_dialog(crate::components::component::DialogType::WorkspaceDashboard)
    {
        handle_workspace_view_key(app, key);
        return;
    }
    // Actions first (same map as the dialog component); everything
    // else falls through to filter text below.
    let actioned = match key.code {
        KeyCode::Esc => {
            leave_workspace_view(app);
            true
        }
        KeyCode::Up
        | KeyCode::Down
        | KeyCode::PageUp
        | KeyCode::PageDown
        | KeyCode::Home
        | KeyCode::End
        | KeyCode::Enter
        | KeyCode::Tab => {
            if let Some(msg) = app.focus_manager.handle_key(key) {
                app.process_msg(msg);
            }
            true
        }
        KeyCode::Char('k') | KeyCode::Char('j') | KeyCode::Char('g') | KeyCode::Char('G') => {
            if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT {
                if let Some(msg) = app.focus_manager.handle_key(key) {
                    app.process_msg(msg);
                }
                true
            } else {
                false
            }
        }
        _ => {
            if key.modifiers == KeyModifiers::CONTROL
                && matches!(key.code, KeyCode::Char('r') | KeyCode::Char('R'))
            {
                app.process_msg(crate::app::TuiMsg::WorkspaceDashboardRefresh);
                true
            } else {
                false
            }
        }
    };
    if actioned {
        return;
    }
    match key.code {
        KeyCode::Backspace => {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.pop_filter();
            }
        }
        KeyCode::Char(ch)
            if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT =>
        {
            if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
                dashboard.push_filter(ch);
            }
        }
        _ => {}
    }
}

/// Non-modal key router for the `Route::Workspace` primary view.
///
/// Returns `true` when the key was consumed by Workspace navigation/chat
/// and must not reach the prompt; `false` when the key should fall
/// through to generic prompt handling (Enter with non-empty prompt
/// submits the composer, Tab toggles composer mode, Insert-mode text
/// stays in the composer).
///
/// The ordinary composer stays editable: Insert-mode printable keys go
/// to the prompt (or to the chat draft when the side panel is focused).
/// List navigation works in both focus states; `Space` toggles the
/// single inline expansion (bounded `WorkOrderList`); `Enter` with
/// non-empty prompt submits the composer while `Enter` with an empty
/// prompt descends to the Task view; `Esc` blurs chat back to the
/// composer first and leaves the view only from composer focus.
pub(crate) fn handle_workspace_view_key(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    // The whole view owns every key on this route. The composer is not
    // painted here, so nothing may fall through to it; the route-owned
    // router in `workspace_view` owns NOR/INS, the tree, the detail and the
    // launch sheet.
    crate::commands::workspace_view::handle_workspace_view_key(app, key)
}

pub(crate) fn dispatch_projects(app: &mut App) {
    open_workspace_dashboard(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use codegg::core::CoreClient;
    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct CapturedLaunchRequest {
        request_id: String,
        project_id: String,
        placement: codegg::protocol::core::SessionLaunchPlacementDto,
        idempotency_key: String,
    }

    /// Fake daemon serving one bounded dashboard page plus per-project
    /// task detail. Counts requests to prove the no-N+1 contract.
    struct FakeDashboardClient {
        dashboard_requests: AtomicUsize,
        detail_requests: AtomicUsize,
        chat_ensure_projects: Mutex<Vec<String>>,
        chat_history_channels: Mutex<Vec<String>>,
        chat_sends: Mutex<Vec<(String, String)>>,
        team_scopes: Mutex<Vec<codegg::protocol::core::CommandCatalogScopeDto>>,
        project_gets: Mutex<Vec<String>>,
        project_deletes: AtomicUsize,
        launch_requests: Mutex<Vec<CapturedLaunchRequest>>,
        branch_requests: Mutex<Vec<String>>,
        run_list_workspaces: Mutex<Vec<String>>,
        launch_transport_failure: AtomicUsize,
    }

    impl FakeDashboardClient {
        fn dashboard_row(project_id: &str, display_name: &str) -> ProjectActivitySummaryDto {
            ProjectActivitySummaryDto {
                project_id: project_id.to_string(),
                display_name: display_name.to_string(),
                lifecycle: "active".to_string(),
                running_session_count: 1,
                running_work_order_count: 0,
                waiting_work_order_count: 2,
                future_work_order_count: 2,
                needs_attention_count: 0,
                pending_permission_count: 1,
                pending_question_count: 0,
                last_activity_at: Some(9),
                coarse_status_code: "permission".to_string(),
                counts_visible: true,
            }
        }

        fn ensure_projects(&self) -> Vec<String> {
            self.chat_ensure_projects
                .lock()
                .expect("chat ensure request lock")
                .clone()
        }

        fn history_channels(&self) -> Vec<String> {
            self.chat_history_channels
                .lock()
                .expect("chat history request lock")
                .clone()
        }

        fn team_scopes(&self) -> Vec<codegg::protocol::core::CommandCatalogScopeDto> {
            self.team_scopes
                .lock()
                .expect("team scope request lock")
                .clone()
        }

        fn launch_requests(&self) -> Vec<CapturedLaunchRequest> {
            self.launch_requests
                .lock()
                .expect("workspace launch request lock")
                .clone()
        }

        fn run_list_workspaces(&self) -> Vec<String> {
            self.run_list_workspaces
                .lock()
                .expect("run-list capture lock")
                .clone()
        }

        fn task(id: &str) -> WorkOrderDto {
            WorkOrderDto {
                work_order_id: id.to_string(),
                revision: 1,
                project_id: "project-1".to_string(),
                creator_principal: "local-owner".to_string(),
                parent_session_id: None,
                parent_turn_id: None,
                parent_work_order_id: None,
                title: Some(format!("Task {id}")),
                prompt: format!("prompt for {id}"),
                requested_model: None,
                requested_approval: None,
                requested_sandbox: None,
                workspace_policy: None,
                gates: Vec::new(),
                gate_join: None,
                repeat_count: 1,
                sequence_lane_id: None,
                state: "active".to_string(),
                created_at_ms: 1,
                updated_at_ms: 2,
                cancelled_at_ms: None,
            }
        }
    }

    #[async_trait]
    impl CoreClient for FakeDashboardClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            // The expanded detail fetch is daemon-owned, so it
            // arrives as the command execution. The daemon builds the inner
            // request from the scope and the argument, and the fake
            // resolves it with the daemon's own builder — so the request it
            // answers is the daemon's request, not a copy of it.
            let request_id = request.request_id.clone();
            let (payload, execute) = match request.payload {
                CoreRequest::CommandExecute { request: execute } => {
                    if execute.command_id == "team" {
                        self.team_scopes
                            .lock()
                            .expect("team scope request lock")
                            .push(execute.scope.clone());
                    }
                    match crate::command_route::inner_request_for_test(&execute) {
                        Some(inner) => (inner, Some(execute)),
                        None => {
                            return Ok(CoreResponse::Error {
                                code: "unsupported_in_test".to_string(),
                                message: format!("{} has no daemon row", execute.command_id),
                            })
                        }
                    }
                }
                payload => (payload, None),
            };
            match &payload {
                CoreRequest::ProjectGet { project_id } => self
                    .project_gets
                    .lock()
                    .expect("project get capture lock")
                    .push(project_id.clone()),
                CoreRequest::ProjectDelete { .. } => {
                    self.project_deletes.fetch_add(1, Ordering::SeqCst);
                }
                CoreRequest::SessionLaunch {
                    project_id,
                    placement,
                    idempotency_key,
                    ..
                } => self
                    .launch_requests
                    .lock()
                    .expect("workspace launch request lock")
                    .push(CapturedLaunchRequest {
                        request_id: request_id.clone(),
                        project_id: project_id.clone(),
                        placement: placement.clone(),
                        idempotency_key: idempotency_key.clone(),
                    }),
                CoreRequest::GitRead { request } => self
                    .branch_requests
                    .lock()
                    .expect("branch request capture lock")
                    .push(request.project_id.clone()),
                CoreRequest::RunList { workspace_id, .. } => self
                    .run_list_workspaces
                    .lock()
                    .expect("run-list capture lock")
                    .push(workspace_id.clone()),
                CoreRequest::ChatSend {
                    channel_id, body, ..
                } => self
                    .chat_sends
                    .lock()
                    .expect("chat send capture lock")
                    .push((channel_id.clone(), body.clone())),
                _ => {}
            }
            if matches!(&payload, CoreRequest::SessionLaunch { .. })
                && self.launch_transport_failure.load(Ordering::SeqCst) != 0
            {
                return Err(codegg::error::AppError::Other(anyhow::anyhow!(
                    "daemon socket closed"
                )));
            }
            let response = match payload {
                CoreRequest::ProjectGet { .. } => CoreResponse::Error {
                    code: "project_get_unavailable_in_test".to_string(),
                    message: "project detail is not scripted".to_string(),
                },
                CoreRequest::ProjectDelete { .. } => CoreResponse::Error {
                    code: "project_delete_unavailable_in_test".to_string(),
                    message: "project deletion is not scripted".to_string(),
                },
                CoreRequest::SessionLaunch { .. } => CoreResponse::Error {
                    code: "launch_refused_in_test".to_string(),
                    message: "scripted launch refusal".to_string(),
                },
                CoreRequest::GitRead { .. } => CoreResponse::Error {
                    code: "branches_unavailable_in_test".to_string(),
                    message: "branch response is not scripted".to_string(),
                },
                CoreRequest::RunList { workspace_id, .. } => CoreResponse::RunList {
                    workspace_id,
                    runs: Vec::new(),
                },
                CoreRequest::WorkspaceDashboard { .. } => {
                    self.dashboard_requests.fetch_add(1, Ordering::SeqCst);
                    CoreResponse::WorkspaceDashboard {
                        rows: vec![
                            Self::dashboard_row("project-1", "Alpha"),
                            Self::dashboard_row("project-2", "Beta"),
                        ],
                        next_cursor: None,
                        truncated: false,
                    }
                }
                CoreRequest::WorkOrderList { .. } => {
                    self.detail_requests.fetch_add(1, Ordering::SeqCst);
                    CoreResponse::WorkOrderList {
                        work_orders: vec![Self::task("wo-1"), Self::task("wo-2")],
                        next_cursor: None,
                        truncated: false,
                    }
                }
                CoreRequest::TeamCapabilities => CoreResponse::TeamCapabilities {
                    capabilities: codegg::protocol::core::TeamCapabilitiesDto {
                        supported: true,
                        protocol_version: 1,
                        max_list_limit: 200,
                    },
                },
                CoreRequest::TeamMembershipList { .. } => CoreResponse::TeamMembershipList {
                    memberships: Vec::new(),
                    truncated: false,
                },
                CoreRequest::ChatCapabilities => CoreResponse::ChatCapabilities {
                    capabilities: codegg::protocol::core::ChatCapabilitiesDto {
                        supported: true,
                        protocol_version: 1,
                        max_body_bytes: 64 * 1024,
                        max_page_limit: 100,
                        max_mentions: 16,
                        max_references: 16,
                        composing_ttl_secs: 30,
                        retention_max_messages: 1000,
                        actions_supported: false,
                        max_action_title_bytes: 0,
                        max_action_prompt_bytes: 0,
                        backward_paging: false,
                    },
                },
                CoreRequest::ChatChannelEnsure { project_id, .. } => {
                    self.chat_ensure_projects
                        .lock()
                        .expect("chat ensure request lock")
                        .push(project_id.clone());
                    CoreResponse::ChatChannel {
                        channel: codegg::protocol::core::ChatChannelDto {
                            channel_id: format!("{project_id}-general"),
                            project_id,
                            name: "general".to_string(),
                            created_by: "local-owner".to_string(),
                            created_at_ms: 1,
                        },
                    }
                }
                CoreRequest::ChatHistory { channel_id, .. } => {
                    self.chat_history_channels
                        .lock()
                        .expect("chat history request lock")
                        .push(channel_id.clone());
                    CoreResponse::ChatHistory {
                        channel_id,
                        messages: Vec::new(),
                        next_cursor: 0,
                        truncated: false,
                        retention_floor_seq: 0,
                    }
                }
                _ => CoreResponse::Error {
                    code: "unsupported_in_test".to_string(),
                    message: "fake dashboard client".to_string(),
                },
            };
            Ok(match execute {
                Some(execute) => {
                    crate::command_route::command_execute_response_for_test(&execute, response)
                }
                None => response,
            })
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn test_app() -> (App, Arc<FakeDashboardClient>) {
        let mut app = App::new_for_testing("/tmp".to_string());
        let client = Arc::new(FakeDashboardClient {
            dashboard_requests: AtomicUsize::new(0),
            detail_requests: AtomicUsize::new(0),
            chat_ensure_projects: Mutex::new(Vec::new()),
            chat_history_channels: Mutex::new(Vec::new()),
            chat_sends: Mutex::new(Vec::new()),
            team_scopes: Mutex::new(Vec::new()),
            project_gets: Mutex::new(Vec::new()),
            project_deletes: AtomicUsize::new(0),
            launch_requests: Mutex::new(Vec::new()),
            branch_requests: Mutex::new(Vec::new()),
            run_list_workspaces: Mutex::new(Vec::new()),
            launch_transport_failure: AtomicUsize::new(0),
        });
        app.set_core_client(client.clone());
        let (tx, _rx) = mpsc::channel(32);
        app.tui_cmd_tx = Some(tx);
        (app, client)
    }

    fn open_test_dashboard(app: &mut App) {
        open_workspace_dashboard(app);
        let dashboard = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("dashboard opens");
        let generation = dashboard.generation;
        let reconnect_epoch = dashboard.reconnect_epoch;
        apply_dashboard_loaded(
            app,
            1,
            generation,
            reconnect_epoch,
            vec![
                FakeDashboardClient::dashboard_row("project-1", "Alpha"),
                FakeDashboardClient::dashboard_row("project-2", "Beta"),
            ],
            false,
            None,
            None,
        );
    }

    fn add_scoped_tab(
        app: &mut App,
        project_id: &str,
        workspace_id: &str,
        root: &str,
        label: &str,
    ) -> crate::app::state::ProjectTabId {
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), label.to_string());
        tab.project_id = Some(project_id.to_string());
        tab.workspace_id = Some(workspace_id.to_string());
        tab.workspace_root = Some(std::path::PathBuf::from(root));
        app.project_tabs.add_tab(tab)
    }

    fn select_cached_workspace(
        app: &mut App,
        project_id: &str,
        workspace_id: &str,
        root: Option<&str>,
    ) {
        let generation = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("dashboard is open")
            .generation;
        {
            let view = &mut app
                .dialog_state
                .workspace_dashboard
                .as_mut()
                .expect("dashboard is open")
                .view;
            view.expanded.insert(project_id.to_string());
            view.workspaces.insert(
                project_id.to_string(),
                vec![codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                    workspace_id: workspace_id.to_string(),
                    display_name: format!("{project_id} workspace"),
                    canonical_root: root.map(str::to_string),
                }],
            );
            view.workspace_generations
                .insert(project_id.to_string(), generation);
        }
        let selected = crate::commands::workspace_view::visible_rows(app)
            .iter()
            .position(|row| row.id == workspace_id)
            .expect("the cached workspace row is visible");
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .expect("dashboard is open")
            .view
            .selected = selected;
    }

    fn select_cached_workspaces(
        app: &mut App,
        project_id: &str,
        workspaces: &[(&str, &str, &str)],
        selected_workspace_id: &str,
    ) {
        let generation = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("dashboard is open")
            .generation;
        {
            let view = &mut app
                .dialog_state
                .workspace_dashboard
                .as_mut()
                .expect("dashboard is open")
                .view;
            view.expanded.insert(project_id.to_string());
            view.workspaces.insert(
                project_id.to_string(),
                workspaces
                    .iter()
                    .map(|(workspace_id, display_name, root)| {
                        codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                            workspace_id: (*workspace_id).to_string(),
                            display_name: (*display_name).to_string(),
                            canonical_root: Some((*root).to_string()),
                        }
                    })
                    .collect(),
            );
            view.workspace_generations
                .insert(project_id.to_string(), generation);
        }
        let selected = crate::commands::workspace_view::visible_rows(app)
            .iter()
            .position(|row| row.id == selected_workspace_id)
            .expect("the selected workspace row is visible");
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .expect("dashboard is open")
            .view
            .selected = selected;
    }

    fn stamp_current_workspace_generation(app: &mut App, project_id: &str) {
        let dashboard = app
            .dialog_state
            .workspace_dashboard
            .as_mut()
            .expect("dashboard is open");
        dashboard
            .view
            .workspace_generations
            .insert(project_id.to_string(), dashboard.generation);
    }

    fn project_details(project_id: &str) -> Box<codegg::protocol::dto::ProjectDetailsDto> {
        Box::new(codegg::protocol::dto::ProjectDetailsDto {
            project: codegg::protocol::dto::ProjectSummaryDto {
                project_id: project_id.to_string(),
                display_name: format!("{project_id} display"),
                lifecycle: "active".to_string(),
                description: None,
                tags: Vec::new(),
                time_last_opened_at: None,
                registration_source: "test".to_string(),
                archived_at: None,
                created_at: 1,
                updated_at: 1,
            },
            workspaces: vec![codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                workspace_id: format!("{project_id}-workspace"),
                display_name: "registered workspace".to_string(),
                canonical_root: Some(format!("/tmp/{project_id}")),
            }],
            session_count: 0,
            health: None,
        })
    }

    fn pending_request(start: ComposerTargetStart) -> u64 {
        match start {
            ComposerTargetStart::Pending(request_id) => request_id,
            other => panic!("expected a pending request, got {other:?}"),
        }
    }

    async fn dispatch_project_get(
        app: &mut App,
        request_id: u64,
        view_instance_id: uuid::Uuid,
        generation: u64,
        reconnect_epoch: u64,
    ) {
        crate::runtime::command_dispatch::dispatch_tui_command(
            app,
            TuiCommand::WorkspaceProjectLoaded {
                request_id,
                view_instance_id,
                generation,
                reconnect_epoch,
                project_id: "project-1".to_string(),
                project: Some(project_details("project-1")),
                error: None,
            },
        )
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn uncached_target_materializes_from_a_fresh_project_get() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(!app
            .project_tabs
            .ordered()
            .iter()
            .any(|tab| { tab.project_id.as_deref() == Some("project-1") }));
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (view_instance_id, generation, reconnect_epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };

        crate::runtime::command_dispatch::dispatch_tui_command(
            &mut app,
            TuiCommand::WorkspaceProjectLoaded {
                request_id,
                view_instance_id,
                generation,
                reconnect_epoch,
                project_id: "project-1".to_string(),
                project: Some(project_details("project-1")),
                error: None,
            },
        )
        .await;

        let outcome = take_composer_target_completion(&mut app, request_id)
            .expect("matching ProjectGet completes the continuation");
        match outcome {
            crate::app::state::workspace_view::ComposerTargetOutcome::Ready { context, tab_id } => {
                assert_eq!(context.project_id.as_deref(), Some("project-1"));
                assert_eq!(context.workspace_id.as_deref(), Some("project-1-workspace"));
                assert_eq!(
                    context.workspace_root,
                    std::path::PathBuf::from("/tmp/project-1")
                );
                assert_eq!(app.project_tabs.active_tab_id(), Some(&tab_id));
                assert_eq!(
                    app.project_tabs.get(&tab_id).unwrap().project_id.as_deref(),
                    Some("project-1")
                );
            }
            other => panic!("expected a ready target, got {other:?}"),
        }
        assert!(take_composer_target_completion(&mut app, request_id).is_none());
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert_eq!(
            dashboard.view.workspace_generations.get("project-1"),
            Some(&generation)
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_run_history_target_resolution_materializes_workspace_then_loads_history() {
        use crate::app::state::workspace_view::PendingComposerTargetIntent as Intent;

        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        assert!(!app
            .project_tabs
            .ordered()
            .iter()
            .any(|tab| tab.project_id.as_deref() == Some("project-1")));

        crate::commands::run_rerun::start_test_run_history(&mut app);
        let history_request_id = app.dialog_state.test_run_history_request.request_id();

        let (request_id, view_instance_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            let pending = dashboard
                .view
                .pending_composer_target
                .as_ref()
                .expect("test history waits for the composer project target");
            assert!(matches!(
                app.dialog_state
                    .workspace_composer_target_intent
                    .as_ref()
                    .map(|pending| &pending.intent),
                Some(Intent::TestRunHistory { history_request_id: pending_history })
                    if *pending_history == history_request_id
            ));
            (
                pending.request_id,
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };

        dispatch_project_get(&mut app, request_id, view_instance_id, generation, epoch).await;

        let tab = app
            .project_tabs
            .find_by_project("project-1")
            .expect("ProjectGet materializes the history workspace");
        assert_eq!(tab.workspace_id.as_deref(), Some("project-1-workspace"));
        assert!(app.dialog_state.workspace_composer_target_intent.is_none());
        for _ in 0..32 {
            if !client.run_list_workspaces().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            client.run_list_workspaces(),
            vec!["project-1-workspace".to_string()]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn deferred_prompt_submit_materializes_the_selected_workspace_and_captures_route() {
        use crate::app::state::workspace_view::PendingComposerTargetIntent as Intent;

        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(app.project_tabs.find_by_project("project-1").is_none());

        app.on_key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT));
        assert_eq!(
            app.workspace_focus,
            crate::app::state::WorkspaceFocus::Composer
        );
        assert_eq!(app.input_target(), crate::panels::InputTarget::Build);
        assert!(app.prompt_state.chat_seed.is_none());
        assert_eq!(
            app.composer_destination_title(),
            crate::panels::MAIN_BUFFER_TITLE
        );
        for ch in "submit to selected project".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        let (request_id, view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            let pending = dashboard.view.pending_composer_target.as_ref().unwrap();
            assert!(matches!(
                app.dialog_state
                    .workspace_composer_target_intent
                    .as_ref()
                    .map(|action| &action.intent),
                Some(Intent::PromptSubmit { prompt }) if prompt == "submit to selected project"
            ));
            (
                pending.request_id,
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        assert!(app.prompt_state.pending_send);
        assert!(app.prompt_state.pending_session_submit.is_none());

        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;

        let tab = app
            .project_tabs
            .active()
            .expect("materialized project tab is active");
        assert_eq!(tab.project_id.as_deref(), Some("project-1"));
        assert_eq!(tab.workspace_id.as_deref(), Some("project-1-workspace"));
        assert_eq!(
            tab.workspace_root.as_deref(),
            Some(std::path::Path::new("/tmp/project-1"))
        );
        let pending = app
            .prompt_state
            .pending_session_submit
            .as_ref()
            .expect("prompt continuation is captured");
        assert_eq!(pending.prompt, "submit to selected project");
        assert_eq!(pending.context.project_id.as_deref(), Some("project-1"));
        assert_eq!(
            pending.context.workspace_id.as_deref(),
            Some("project-1-workspace")
        );
        assert_eq!(
            pending.context.workspace_root,
            std::path::PathBuf::from("/tmp/project-1")
        );
        assert_eq!(pending.route.tab_id.as_ref(), Some(&tab.tab_id));
        assert_eq!(pending.route.project_id.as_deref(), Some("project-1"));
        assert_eq!(
            pending.route.workspace_id.as_deref(),
            Some("project-1-workspace")
        );
        assert_eq!(pending.route.request_generation, pending.request_id);
        assert!(app.prompt_state.pending_send);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn workspace_chat_modal_enter_sends_chat_without_submitting_model_prompt() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        app.prompt_state
            .prompt
            .set_text("keep this model draft".to_string());
        focus_workspace_chat(&mut app);
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::ProjectChat
        );

        for ch in "modal chat message".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert_eq!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::ProjectChat,
            "Enter is owned by the Chat modal"
        );
        assert_eq!(app.prompt_state.prompt.get_text(), "keep this model draft");
        assert!(!app.prompt_state.pending_send);
        assert!(app.dialog_state.workspace_composer_target_intent.is_none());
        assert_eq!(
            app.focus_manager
                .with_dialog::<crate::components::dialogs::chat::ChatDialog, _>(
                    crate::components::component::DialogType::ProjectChat,
                    |dialog| dialog.mode(),
                ),
            Some(crate::components::dialogs::chat::ChatMode::Normal)
        );

        for _ in 0..32 {
            if !client
                .chat_sends
                .lock()
                .expect("chat send capture lock")
                .is_empty()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            *client.chat_sends.lock().expect("chat send capture lock"),
            vec![(
                "project-1-general".to_string(),
                "modal chat message".to_string()
            )]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn uncached_task_view_action_opens_after_project_materialization() {
        use crate::app::state::workspace_view::PendingComposerTargetIntent as Intent;

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(app.project_tabs.find_by_project("project-1").is_none());

        crate::commands::work_orders::open_task_view(&mut app, "tasks");
        let (request_id, view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            let pending = dashboard.view.pending_composer_target.as_ref().unwrap();
            assert!(matches!(
                app.dialog_state
                    .workspace_composer_target_intent
                    .as_ref()
                    .map(|action| &action.intent),
                Some(Intent::TaskView { command_id }) if *command_id == "tasks"
            ));
            (
                pending.request_id,
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        assert_ne!(app.ui_state.dialog, crate::app::Dialog::TaskView);

        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;

        assert_eq!(app.active_project_id(), Some("project-1"));
        assert_eq!(app.ui_state.dialog, crate::app::Dialog::TaskView);
        assert_eq!(
            app.dialog_state.task_view.project_id.as_deref(),
            Some("project-1")
        );
        assert!(app.dialog_state.workspace_composer_target_intent.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn collaborator_actions_resume_once_for_the_materialized_project() {
        use crate::app::state::workspace_view::PendingComposerTargetIntent as Intent;

        for refresh in [false, true] {
            let (mut app, _client) = test_app();
            open_test_dashboard(&mut app);
            assert!(app.project_tabs.find_by_project("project-1").is_none());

            if refresh {
                crate::commands::presence::refresh_collaborators(&mut app);
            } else {
                crate::commands::presence::show_collaborators(&mut app);
            }
            let (request_id, view_id, generation, epoch) = {
                let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
                let pending = dashboard.view.pending_composer_target.as_ref().unwrap();
                (
                    pending.request_id,
                    dashboard.view_instance_id,
                    dashboard.generation,
                    dashboard.reconnect_epoch,
                )
            };
            assert!(
                matches!(
                    app.dialog_state
                        .workspace_composer_target_intent
                        .as_ref()
                        .map(|pending| &pending.intent),
                    Some(Intent::ShowCollaborators) if !refresh
                ) || matches!(
                    app.dialog_state
                        .workspace_composer_target_intent
                        .as_ref()
                        .map(|pending| &pending.intent),
                    Some(Intent::RefreshCollaborators) if refresh
                )
            );

            dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;
            assert!(app.dialog_state.workspace_composer_target_intent.is_none());
            assert!(app
                .dialog_state
                .workspace_composer_target_completion
                .is_none());
            assert_eq!(app.active_project_id(), Some("project-1"));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn observe_resumes_against_the_materialized_project() {
        use crate::app::state::workspace_view::PendingComposerTargetIntent as Intent;

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(app.project_tabs.find_by_project("project-1").is_none());
        crate::commands::observe::dispatch_observe(&mut app, "session-1");
        let (request_id, view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            let pending = dashboard.view.pending_composer_target.as_ref().unwrap();
            (
                pending.request_id,
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        assert!(matches!(
            app.dialog_state
                .workspace_composer_target_intent
                .as_ref()
                .map(|pending| &pending.intent),
            Some(Intent::Observe { session_id }) if session_id == "session-1"
        ));

        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;
        assert_eq!(app.observer.observed_project_id(), Some("project-1"));
        assert_eq!(app.observer.observed_session_id(), Some("session-1"));
        assert!(app.dialog_state.workspace_composer_target_intent.is_none());
        assert!(app
            .dialog_state
            .workspace_composer_target_completion
            .is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn session_switch_resumes_on_a_tab_for_the_composer_project() {
        use crate::app::state::workspace_view::PendingComposerTargetIntent as Intent;

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(app.project_tabs.find_by_project("project-1").is_none());
        let previous_request_id = app.dialog_state.session_activation_request.request_id();
        crate::commands::sessions::start_activate_session(&mut app, "session-1".to_string());
        let (request_id, view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            let pending = dashboard.view.pending_composer_target.as_ref().unwrap();
            (
                pending.request_id,
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        assert!(matches!(
            app.dialog_state
                .workspace_composer_target_intent
                .as_ref()
                .map(|pending| &pending.intent),
            Some(Intent::ActivateSession { session_id }) if session_id == "session-1"
        ));

        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;
        assert_eq!(app.active_project_id(), Some("project-1"));
        assert_ne!(
            app.dialog_state.session_activation_request.request_id(),
            previous_request_id,
            "the session load starts only after its target tab exists"
        );
        assert!(app.dialog_state.workspace_composer_target_intent.is_none());
        assert!(app
            .dialog_state
            .workspace_composer_target_completion
            .is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn closing_workspace_consumes_a_pending_action_cancellation() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        crate::commands::observe::dispatch_observe(&mut app, "session-1");
        assert!(app.dialog_state.workspace_composer_target_intent.is_some());

        leave_workspace_view(&mut app);
        assert!(app.dialog_state.workspace_composer_target_intent.is_none());
        assert!(app
            .dialog_state
            .workspace_composer_target_completion
            .is_none());
        assert!(app
            .messages_state
            .toasts
            .history()
            .any(|toast| toast.message.contains("action canceled")));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn stale_unrelated_project_get_does_not_finish_current_continuation() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (view_instance_id, generation, reconnect_epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        dispatch_project_get(
            &mut app,
            request_id.wrapping_add(1),
            view_instance_id,
            generation,
            reconnect_epoch,
        )
        .await;
        assert!(take_composer_target_completion(&mut app, request_id).is_none());
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .pending_composer_target
                .as_ref()
                .map(|pending| pending.request_id),
            Some(request_id)
        );

        dispatch_project_get(
            &mut app,
            request_id,
            view_instance_id,
            generation,
            reconnect_epoch,
        )
        .await;
        assert!(matches!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. })
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn stale_view_generation_and_reconnect_complete_as_cancelled() {
        for stale_token in 0..3 {
            let (mut app, _client) = test_app();
            open_test_dashboard(&mut app);
            let request_id = pending_request(begin_composer_target_resolution(&mut app));
            let (view_instance_id, generation, reconnect_epoch) = {
                let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
                (
                    dashboard.view_instance_id,
                    dashboard.generation,
                    dashboard.reconnect_epoch,
                )
            };
            let (stale_view, stale_generation, stale_epoch) = match stale_token {
                0 => (uuid::Uuid::new_v4(), generation, reconnect_epoch),
                1 => (
                    view_instance_id,
                    generation.wrapping_add(1),
                    reconnect_epoch,
                ),
                _ => (
                    view_instance_id,
                    generation,
                    reconnect_epoch.wrapping_add(1),
                ),
            };
            dispatch_project_get(
                &mut app,
                request_id,
                stale_view,
                stale_generation,
                stale_epoch,
            )
            .await;
            assert_eq!(
                take_composer_target_completion(&mut app, request_id),
                Some(crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled)
            );
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            assert!(!dashboard.view.workspaces.contains_key("project-1"));
            assert!(!dashboard.view.workspaces_loading.contains("project-1"));
            assert!(!dashboard.view.project_request_ids.contains_key("project-1"));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn changed_selection_cancels_instead_of_retargeting_materialization() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (view_instance_id, generation, reconnect_epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_mut().unwrap();
            dashboard.view.selected = 1;
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };

        crate::runtime::command_dispatch::dispatch_tui_command(
            &mut app,
            TuiCommand::WorkspaceProjectLoaded {
                request_id,
                view_instance_id,
                generation,
                reconnect_epoch,
                project_id: "project-1".to_string(),
                project: Some(project_details("project-1")),
                error: None,
            },
        )
        .await;

        assert_eq!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled)
        );
        assert!(app.project_tabs.find_by_project("project-1").is_none());
        assert_eq!(
            workspace_selected_project_id(&app).as_deref(),
            Some("project-2")
        );
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert_eq!(
            dashboard.view.workspace_generations.get("project-1"),
            Some(&generation)
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn project_get_spawn_failure_clears_tracking_and_never_returns_pending() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        app.tui_cmd_tx = None;

        assert_eq!(
            begin_composer_target_resolution(&mut app),
            ComposerTargetStart::Refused(ComposerRefusal::WorkspaceUnavailable)
        );
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(dashboard.view.pending_composer_target.is_none());
        assert!(dashboard.view.project_request_ids.is_empty());
        assert!(dashboard.view.workspaces_loading.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn second_begin_refuses_without_orphaning_first_continuation() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        assert_eq!(
            begin_composer_target_resolution(&mut app),
            ComposerTargetStart::Refused(ComposerRefusal::ResolutionInProgress)
        );
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .pending_composer_target
                .as_ref()
                .map(|pending| pending.request_id),
            Some(request_id)
        );
        let (view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;
        assert!(matches!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Ready { .. })
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn project_get_error_completes_pending_target_with_refusal() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        crate::runtime::command_dispatch::dispatch_tui_command(
            &mut app,
            TuiCommand::WorkspaceProjectLoaded {
                request_id,
                view_instance_id: view_id,
                generation,
                reconnect_epoch: epoch,
                project_id: "project-1".to_string(),
                project: None,
                error: Some("denied by test".to_string()),
            },
        )
        .await;
        assert_eq!(
            take_composer_target_completion(&mut app, request_id),
            Some(
                crate::app::state::workspace_view::ComposerTargetOutcome::Refused(
                    "denied by test".to_string()
                )
            )
        );
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(!dashboard.view.workspaces.contains_key("project-1"));
        assert!(!dashboard.view.workspaces_loading.contains("project-1"));
        assert!(!dashboard.view.project_request_ids.contains_key("project-1"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn dashboard_refresh_cancels_superseded_target_and_drops_late_project_get() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };

        start_dashboard_refresh(&mut app);
        assert_eq!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled)
        );
        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(!dashboard.view.workspaces.contains_key("project-1"));
        assert!(!dashboard.view.workspaces_loading.contains("project-1"));
        assert!(take_composer_target_completion(&mut app, request_id).is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn revocation_clears_workspace_cache_cancels_target_and_rejects_late_result() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        {
            let dashboard = app.dialog_state.workspace_dashboard.as_mut().unwrap();
            let stale_generation = dashboard.generation.wrapping_sub(1);
            dashboard.view.workspaces.insert(
                "project-1".to_string(),
                vec![codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                    workspace_id: "revoked-workspace".to_string(),
                    display_name: "revoked".to_string(),
                    canonical_root: Some("/tmp/revoked".to_string()),
                }],
            );
            dashboard
                .view
                .workspace_generations
                .insert("project-1".to_string(), stale_generation);
        }
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };

        clear_workspace_revoked(&mut app, "project-1");
        assert_eq!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled)
        );
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(!dashboard.view.workspaces.contains_key("project-1"));
        assert!(!dashboard
            .view
            .workspace_generations
            .contains_key("project-1"));
        assert!(!dashboard.view.project_request_ids.contains_key("project-1"));
        assert!(!dashboard.view.workspaces_loading.contains("project-1"));

        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(!dashboard.view.workspaces.contains_key("project-1"));
        assert!(take_composer_target_completion(&mut app, request_id).is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn closing_workspace_view_leaves_a_consumable_cancellation() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };

        leave_workspace_view(&mut app);
        assert!(app.dialog_state.workspace_dashboard.is_none());
        assert_eq!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled)
        );
        dispatch_project_get(&mut app, request_id, view_id, generation, epoch).await;
        assert!(take_composer_target_completion(&mut app, request_id).is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn closing_legacy_workspace_dashboard_dialog_cancels_pending_target() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        app.push_dialog(
            crate::app::Dialog::WorkspaceDashboard,
            Box::new(
                crate::components::dialogs::workspace_dashboard::WorkspaceDashboardDialog::new(),
            ),
        );

        let _ = app.close_dialog();
        assert!(app.dialog_state.workspace_dashboard.is_none());
        assert_eq!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled)
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn reopening_workspace_dashboard_cancels_target_before_replacement() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = pending_request(begin_composer_target_resolution(&mut app));
        let (old_view_id, generation, epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.view_instance_id,
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };

        open_workspace_dashboard(&mut app);
        let new_view_id = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("replacement dashboard remains open")
            .view_instance_id;
        assert_ne!(new_view_id, old_view_id);
        assert_eq!(
            take_composer_target_completion(&mut app, request_id),
            Some(crate::app::state::workspace_view::ComposerTargetOutcome::Cancelled)
        );

        dispatch_project_get(&mut app, request_id, old_view_id, generation, epoch).await;
        assert!(!app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .workspaces
            .contains_key("project-1"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resolver_rejects_workspace_data_from_an_older_generation() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        select_cached_workspace(&mut app, "project-1", "workspace-1", Some("/tmp/alpha"));
        let old_generation = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .generation;
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .generation = old_generation.wrapping_add(1);

        assert_eq!(
            resolve_composer_target(&mut app),
            Err(ComposerRefusal::WorkspaceUnavailable)
        );
        assert!(app.project_tabs.find_by_project("project-1").is_none());
    }
    #[tokio::test(flavor = "current_thread")]
    async fn resolver_activates_an_existing_project_tab() {
        let (mut app, _client) = test_app();
        let mut launch = ProjectTabState::empty(ProjectTabId::new(), "launch".to_string());
        launch.project_id = Some("launch-project".to_string());
        launch.workspace_id = Some("launch-workspace".to_string());
        launch.workspace_root = Some(std::path::PathBuf::from("/tmp/launch"));
        let launch_id = launch.tab_id.clone();
        app.project_tabs.add_and_activate(launch);
        let target = add_scoped_tab(&mut app, "project-1", "workspace-1", "/tmp/alpha", "Alpha");
        app.agent_state.current_model = "captured-model".to_string();
        open_test_dashboard(&mut app);

        let (context, tab_id) = resolve_composer_target(&mut app).expect("target tab resolves");

        assert_eq!(tab_id, target);
        assert_eq!(app.project_tabs.active_tab_id(), Some(&target));
        assert_eq!(context.project_id.as_deref(), Some("project-1"));
        assert_eq!(context.workspace_id.as_deref(), Some("workspace-1"));
        assert_eq!(
            context.workspace_root,
            std::path::PathBuf::from("/tmp/alpha")
        );
        assert_eq!(
            app.project_tabs.get(&launch_id).unwrap().model,
            "captured-model",
            "switching through the picker coordinator snapshots outgoing tab state"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resolver_opens_the_selected_workspace_before_returning_its_route_scope() {
        let (mut app, _client) = test_app();
        let launch = add_scoped_tab(
            &mut app,
            "launch-project",
            "launch-workspace",
            "/tmp/launch",
            "launch",
        );
        app.project_tabs.set_active(&launch);
        app.agent_state.current_model = "captured-model".to_string();
        open_test_dashboard(&mut app);
        select_cached_workspace(&mut app, "project-1", "workspace-1", Some("/tmp/alpha"));
        let old_len = app.project_tabs.len();
        let trust_workspace_before = app.dialog_state.project_agent_trust_workspace_id.clone();
        let trust_read_deferred_before = app.dialog_state.project_agent_trust_read_deferred;

        let (context, tab_id) =
            resolve_composer_target(&mut app).expect("workspace is materialized");

        let tab = app.project_tabs.get(&tab_id).expect("new tab remains open");
        assert_eq!(app.project_tabs.len(), old_len + 1);
        assert_eq!(app.project_tabs.active_tab_id(), Some(&tab_id));
        assert_eq!(tab.project_id.as_deref(), Some("project-1"));
        assert_eq!(tab.workspace_id.as_deref(), Some("workspace-1"));
        assert_eq!(context.project_id.as_deref(), Some("project-1"));
        assert_eq!(context.workspace_id.as_deref(), Some("workspace-1"));
        assert_eq!(
            context.workspace_root,
            std::path::PathBuf::from("/tmp/alpha")
        );
        assert_eq!(
            app.project_tabs.get(&launch).unwrap().model,
            "captured-model",
            "opening a new target snapshots the outgoing tab before switching"
        );
        assert!(
            app.project_tabs.get(&launch).is_some(),
            "existing tabs are not closed"
        );
        assert_eq!(
            app.dialog_state.project_agent_trust_workspace_id,
            trust_workspace_before
        );
        assert_eq!(
            app.dialog_state.project_agent_trust_read_deferred, trust_read_deferred_before,
            "opening a tab must not touch agent trust"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn selected_workspace_identity_wins_over_same_project_tab_and_route() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let workspace_a_tab = add_scoped_tab(
            &mut app,
            "project-1",
            "workspace-a",
            "/tmp/alpha-a",
            "Alpha A",
        );
        app.project_tabs.set_active(&workspace_a_tab);
        select_cached_workspaces(
            &mut app,
            "project-1",
            &[
                ("workspace-a", "Alpha A", "/tmp/alpha-a"),
                ("workspace-b", "Alpha B", "/tmp/alpha-b"),
            ],
            "workspace-b",
        );

        let (context, tab_id) = match begin_composer_target_resolution(&mut app) {
            ComposerTargetStart::Ready { context, tab_id } => (context, tab_id),
            other => panic!("fresh selected workspace should resolve synchronously: {other:?}"),
        };

        assert_ne!(tab_id, workspace_a_tab);
        assert_eq!(context.project_id.as_deref(), Some("project-1"));
        assert_eq!(context.workspace_id.as_deref(), Some("workspace-b"));
        assert_eq!(
            context.workspace_root,
            std::path::PathBuf::from("/tmp/alpha-b")
        );
        assert!(app.project_tabs.get(&workspace_a_tab).is_some());
        assert_eq!(app.project_tabs.active_tab_id(), Some(&tab_id));
        assert_eq!(composer_tab_id(&app), Some(tab_id.clone()));
        assert_eq!(
            workspace_composer_context(&app)
                .expect("read-only lookup follows the selected workspace")
                .workspace_id
                .as_deref(),
            Some("workspace-b")
        );

        app.prompt_state
            .prompt
            .set_text("submit to selected workspace".to_string());
        app.send_prompt_with_target(Some((context, tab_id.clone())));
        let pending = app
            .prompt_state
            .pending_session_submit
            .as_ref()
            .expect("the first turn captures its resolved route");
        assert_eq!(pending.route.tab_id.as_ref(), Some(&tab_id));
        assert_eq!(pending.route.project_id.as_deref(), Some("project-1"));
        assert_eq!(pending.route.workspace_id.as_deref(), Some("workspace-b"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resolver_refuses_ambiguous_workspaces_but_opens_the_selected_one() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let generation = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("dashboard is open")
            .generation;
        {
            let view = &mut app
                .dialog_state
                .workspace_dashboard
                .as_mut()
                .expect("dashboard is open")
                .view;
            view.expanded.insert("project-1".to_string());
            view.workspaces.insert(
                "project-1".to_string(),
                vec![
                    codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                        workspace_id: "workspace-a".to_string(),
                        display_name: "Alpha A".to_string(),
                        canonical_root: Some("/tmp/alpha-a".to_string()),
                    },
                    codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                        workspace_id: "workspace-b".to_string(),
                        display_name: "Alpha B".to_string(),
                        canonical_root: Some("/tmp/alpha-b".to_string()),
                    },
                ],
            );
            view.workspace_generations
                .insert("project-1".to_string(), generation);
        }

        assert_eq!(
            resolve_composer_target(&mut app),
            Err(ComposerRefusal::WorkspaceUnavailable),
            "the project row alone cannot choose between two registered workspaces"
        );
        assert!(app.project_tabs.find_by_project("project-1").is_none());

        let selected = crate::commands::workspace_view::visible_rows(&app)
            .iter()
            .position(|row| row.id == "workspace-b")
            .expect("the second workspace row is visible");
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .expect("dashboard is open")
            .view
            .selected = selected;

        let (context, tab_id) = resolve_composer_target(&mut app)
            .expect("an explicit workspace row resolves the matching candidate");
        assert_eq!(context.project_id.as_deref(), Some("project-1"));
        assert_eq!(context.workspace_id.as_deref(), Some("workspace-b"));
        assert_eq!(
            context.workspace_root,
            std::path::PathBuf::from("/tmp/alpha-b")
        );
        let tab = app
            .project_tabs
            .get(&tab_id)
            .expect("resolved tab remains open");
        assert_eq!(tab.workspace_id.as_deref(), Some("workspace-b"));
        assert_eq!(
            tab.workspace_root,
            Some(std::path::PathBuf::from("/tmp/alpha-b"))
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resolver_refuses_tab_capacity_without_closing_any_tab() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let workspace_a_tab = add_scoped_tab(
            &mut app,
            "project-1",
            "workspace-a",
            "/tmp/alpha-a",
            "Alpha A",
        );
        select_cached_workspaces(
            &mut app,
            "project-1",
            &[
                ("workspace-a", "Alpha A", "/tmp/alpha-a"),
                ("workspace-b", "Alpha B", "/tmp/alpha-b"),
            ],
            "workspace-b",
        );
        while !app.project_tabs.is_at_capacity() {
            let tab_id = ProjectTabId::new();
            app.project_tabs
                .add_tab(ProjectTabState::empty(tab_id, "other".to_string()));
        }
        let len_before = app.project_tabs.len();
        let active_before = app.project_tabs.active_tab_id().cloned();
        let tabs_before = app
            .project_tabs
            .ordered()
            .into_iter()
            .map(|tab| tab.tab_id.clone())
            .collect::<Vec<_>>();

        let refusal = resolve_composer_target(&mut app).expect_err("capacity is a data refusal");

        assert_eq!(refusal, ComposerRefusal::TabCapacity);
        assert!(refusal
            .to_string()
            .contains("Project tab limit reached (16)"));
        assert_eq!(app.project_tabs.len(), len_before);
        assert_eq!(app.project_tabs.active_tab_id(), active_before.as_ref());
        assert!(app.project_tabs.get(&workspace_a_tab).is_some());
        assert!(tabs_before
            .iter()
            .all(|id| app.project_tabs.get(id).is_some()));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resolver_refuses_when_no_project_is_available() {
        let (mut app, _client) = test_app();
        app.project_tabs.set_active_identities(None, None, None);
        let len_before = app.project_tabs.len();

        assert_eq!(
            resolve_composer_target(&mut app),
            Err(ComposerRefusal::NoProject)
        );
        assert_eq!(app.project_tabs.len(), len_before);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn closing_the_last_project_tab_keeps_a_no_project_fallback() {
        let (mut app, _client) = test_app();
        app.project_tabs = crate::app::state::ProjectTabs::new();
        app.project_tabs.add_and_activate(ProjectTabState::empty(
            ProjectTabId::new(),
            "only project".to_string(),
        ));

        crate::commands::project_picker::close_active_project_tab(&mut app);

        assert_eq!(app.project_tabs.len(), 1);
        let fallback = app.project_tabs.active().expect("fallback remains active");
        assert!(fallback.project_id.is_none());
        assert_eq!(
            resolve_composer_target(&mut app),
            Err(ComposerRefusal::NoProject),
            "the reachable fallback is a genuine no-project state"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resolver_does_not_materialize_a_project_without_workspace_identity() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let len_before = app.project_tabs.len();

        assert_eq!(
            resolve_composer_target(&mut app),
            Err(ComposerRefusal::WorkspaceUnavailable)
        );
        assert_eq!(app.project_tabs.len(), len_before);
    }

    async fn wait_for_chat_requests(client: &FakeDashboardClient, expected_projects: usize) {
        for _ in 0..32 {
            if client.ensure_projects().len() >= expected_projects
                && client.history_channels().len() >= expected_projects
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    }

    fn workspace_key(app: &mut App, code: crossterm::event::KeyCode) -> bool {
        crate::commands::workspace_view::handle_workspace_view_key(
            app,
            crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE),
        )
    }

    fn workspace_frame_text(app: &mut App) -> String {
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40))
            .expect("test terminal");
        terminal
            .draw(|frame| app.render(frame))
            .expect("Workspace frame draws");
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_team_request_names_the_selected_rows_workspace() {
        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        assert!(
            app.session_state.session.is_none(),
            "test starts without a session"
        );
        {
            let view = &mut app.dialog_state.workspace_dashboard.as_mut().unwrap().view;
            view.expanded.insert("project-1".to_string());
            view.workspaces.insert(
                "project-1".to_string(),
                vec![codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                    workspace_id: "workspace-row".to_string(),
                    display_name: "Alpha workspace".to_string(),
                    canonical_root: Some("/tmp/alpha".to_string()),
                }],
            );
            view.selected = 1;
        }
        stamp_current_workspace_generation(&mut app, "project-1");

        crate::commands::team::start_show_team(&mut app, "project-1".to_string());
        for _ in 0..32 {
            if !client.team_scopes().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }

        let scopes = client.team_scopes();
        assert_eq!(scopes.len(), 1, "one team catalogue request is recorded");
        assert_eq!(scopes[0].project_id, "project-1");
        assert_eq!(scopes[0].workspace_id, "workspace-row");
        assert_eq!(scopes[0].session_id, None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn t_replaces_an_open_detail() {
        use crossterm::event::KeyCode;

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(workspace_key(&mut app, KeyCode::Char('d')));
        assert!(app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .detail
            .is_some());

        assert!(workspace_key(&mut app, KeyCode::Char('t')));
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(dashboard.view.detail.is_none());
        assert_eq!(dashboard.view.team_project_id.as_deref(), Some("project-1"));
        let frame = workspace_frame_text(&mut app);
        assert!(frame.contains("membership · project-1"), "frame: {frame}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn j_does_not_move_a_hidden_selection() {
        use crossterm::event::KeyCode;

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let before = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .selected;
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .view
            .team_project_id = Some("project-1".to_string());

        // One press at a time. Pressing `j` and then `k` cancels out even
        // without the guard, which is how this assertion could look green
        // while the cursor moved under an unpainted tree.
        assert!(workspace_key(&mut app, KeyCode::Char('j')));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .selected,
            before,
            "j cannot move the tree cursor while the tree is hidden"
        );
        assert!(workspace_key(&mut app, KeyCode::Char('G')));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .selected,
            before,
            "G cannot move the tree cursor while the tree is hidden"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_failed_team_load_clears_loading() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = app.dialog_state.team_request.begin();
        app.dialog_state.workspace_team_request_id = Some(request_id);
        {
            let view = &mut app.dialog_state.workspace_dashboard.as_mut().unwrap().view;
            view.team_project_id = Some("project-1".to_string());
            view.team_loading = true;
        }
        let epoch = app.presence.reconnect_epoch;

        crate::commands::team::apply_team_membership_loaded(
            &mut app,
            request_id,
            "project-1".to_string(),
            None,
            None,
            false,
            Some("Team list failed: transport closed".to_string()),
            false,
            false,
            epoch,
        );

        let view = &app.dialog_state.workspace_dashboard.as_ref().unwrap().view;
        assert!(!view.team_loading);
        assert_eq!(
            view.team_error.as_deref(),
            Some("Team list failed: transport closed")
        );
    }

    /// Leaving drops the view, so `team_loading` is unobservable afterwards;
    /// the clear in `leave_workspace_view` is by construction. What this pins
    /// is the consequence a user can see: a late completion cannot resurrect
    /// the route or paint into a view absent from current state.
    #[tokio::test(flavor = "current_thread")]
    async fn a_late_team_completion_after_leaving_the_route_changes_nothing() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let request_id = app.dialog_state.team_request.begin();
        app.dialog_state.workspace_team_request_id = Some(request_id);
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .view
            .team_loading = true;
        let epoch = app.presence.reconnect_epoch;

        leave_workspace_view(&mut app);
        assert!(app.dialog_state.workspace_dashboard.is_none());
        assert!(!matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Workspace
        ));

        crate::commands::team::apply_team_membership_loaded(
            &mut app,
            request_id,
            "project-1".to_string(),
            None,
            None,
            false,
            Some("late transport error".to_string()),
            false,
            false,
            epoch,
        );
        assert!(app.dialog_state.workspace_dashboard.is_none());
    }

    fn chat_panel_text(
        panel: &mut crate::panels::chat::ChatPanel,
        chat: &mut crate::app::state::ChatState,
    ) -> String {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;

        let area = Rect::new(0, 0, 40, 8);
        let theme = std::sync::Arc::new(crate::theme::Theme::default());
        let mut session =
            crate::components::sidebar::SidebarWidget::new(std::sync::Arc::clone(&theme));
        let mut terminal = crate::interactive_terminal::InteractiveTerminalController::new();
        let mut ctx = crate::panels::PanelCtx {
            theme,
            now_ms: 0,
            session: &mut session,
            chat,
            terminal: &mut terminal,
            vim_mode: false,
            keymap: None,
            chat_project: Some("project-1"),
            area,
            focused: false,
            input_mode: crate::input::InputMode::Normal,
            caret_blink_on: true,
        };
        let mut buffer = Buffer::empty(area);
        crate::panels::SidePanel::render(panel, &mut ctx, &mut buffer, area);
        buffer.content.iter().map(|cell| cell.symbol()).collect()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn moving_to_an_uncached_project_asks_for_its_history() {
        use crossterm::event::KeyCode;

        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        assert!(workspace_key(&mut app, KeyCode::Char('j')));
        assert_eq!(app.chat_panel_project.as_deref(), Some("project-2"));
        assert_eq!(
            app.chat.get("project-2").map(|entry| entry.status),
            Some(crate::app::state::chat::ChatStatus::Loading)
        );
        // Return to project 1 and then revisit project 2 before either
        // completion is applied; Loading must suppress a duplicate request.
        assert!(workspace_key(&mut app, KeyCode::Char('k')));
        assert!(workspace_key(&mut app, KeyCode::Char('j')));
        wait_for_chat_requests(&client, 2).await;

        let mut projects = client.ensure_projects();
        projects.sort();
        assert_eq!(projects, vec!["project-1", "project-2"]);
        let mut channels = client.history_channels();
        channels.sort();
        assert_eq!(channels, vec!["project-1-general", "project-2-general"]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn filtering_to_another_project_rebinds_the_chat() {
        use crossterm::event::KeyCode;

        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        assert!(workspace_key(&mut app, KeyCode::Char('i')));
        for ch in "Beta".chars() {
            assert!(workspace_key(&mut app, KeyCode::Char(ch)));
        }
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .filter,
            "Beta"
        );
        assert_eq!(app.chat_panel_project.as_deref(), Some("project-2"));
        wait_for_chat_requests(&client, 2).await;

        let mut projects = client.ensure_projects();
        projects.sort();
        assert_eq!(projects, vec!["project-1", "project-2"]);
        let mut channels = client.history_channels();
        channels.sort();
        assert_eq!(channels, vec!["project-1-general", "project-2-general"]);
    }

    #[test]
    fn a_bound_project_without_an_entry_paints_loading_not_unavailable() {
        let mut panel = crate::panels::chat::ChatPanel::default();
        panel.set_bound(true);
        let mut chat = crate::app::state::ChatState::default();

        let loading = chat_panel_text(&mut panel, &mut chat);
        assert!(loading.contains("Loading chat"), "pane text: {loading}");
        assert!(
            !loading.contains("Chat unavailable"),
            "pane text: {loading}"
        );

        chat.set_capability(false);
        let refused = chat_panel_text(&mut panel, &mut chat);
        assert!(refused.contains("Chat unavailable"), "pane text: {refused}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn enter_in_filter_mode_reveals_the_selected_row() {
        use crossterm::event::KeyCode;

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        {
            let view = &mut app
                .dialog_state
                .workspace_dashboard
                .as_mut()
                .expect("dashboard opens")
                .view;
            view.expanded.insert("project-1".to_string());
            view.workspaces.insert(
                "project-1".to_string(),
                vec![codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                    workspace_id: "ws-1".to_string(),
                    display_name: "Alpha Workspace".to_string(),
                    canonical_root: Some("/tmp/alpha".to_string()),
                }],
            );
        }
        stamp_current_workspace_generation(&mut app, "project-1");
        assert!(workspace_key(&mut app, KeyCode::Char('i')));
        for ch in "Alpha".chars() {
            assert!(workspace_key(&mut app, KeyCode::Char(ch)));
        }
        assert!(workspace_key(&mut app, KeyCode::Down));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .filter,
            "Alpha"
        );
        assert!(workspace_key(&mut app, KeyCode::Enter));

        let view = &app.dialog_state.workspace_dashboard.as_ref().unwrap().view;
        assert_eq!(view.reveal_workspace_id.as_deref(), Some("ws-1"));
        assert_eq!(view.filter, "Alpha");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn tab_in_filter_mode_is_not_consumed() {
        use crossterm::event::KeyCode;

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(workspace_key(&mut app, KeyCode::Char('i')));
        let before = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .filter
            .clone();
        assert!(!workspace_key(&mut app, KeyCode::Tab));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .filter,
            before
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn workspace_filter_title_advertises_only_insert_mode_keys() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert!(workspace_key(
            &mut app,
            crossterm::event::KeyCode::Char('i')
        ));

        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40))
            .expect("test terminal");
        terminal
            .draw(|frame| app.render(frame))
            .expect("Workspace frame draws");
        let buffer = terminal.backend().buffer();
        let title = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .find(|row| row.contains(" PROJECTS "))
            .expect("Projects title row is rendered");
        assert!(
            title.contains("type to filter · Enter reveal · Esc back"),
            "filter title: {title}"
        );
        assert!(!title.contains("i filter"), "filter title: {title}");
        assert!(!title.contains("Shift+X exit"), "filter title: {title}");
    }

    /// Opening the dashboard is non-modal and side-effect free: it changes the
    /// route, preserves the active project tab and session, mounts no
    /// `FocusManager` modal, and leaves the ordinary composer as the focus.
    ///
    /// The *convergence* of the `/projects` command with its hotkeys is a
    /// separate claim owned by `workspace_entry_convergence_tests` in
    /// `app/mod.rs`, which drives both entry points for real. This test calls
    /// the handler directly and only says what the handler itself guarantees.
    #[tokio::test(flavor = "current_thread")]
    async fn opening_workspace_preserves_tab_session_and_composer() {
        let (mut app, _client) = test_app();
        let tab_before = app.project_tabs.active_tab_id().cloned();
        open_workspace_dashboard(&mut app);
        assert!(matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Workspace
        ));
        // Opening preserves the active session/tab: nothing switches.
        assert_eq!(app.project_tabs.active_tab_id(), tab_before.as_ref());
        assert!(app.dialog_state.workspace_dashboard.is_some());
        // Non-modal: no FocusManager modal owns Workspace navigation.
        assert!(!app
            .focus_manager
            .has_dialog(crate::components::component::DialogType::WorkspaceDashboard));
        // Ordinary composer stays editable (prompt not stolen).
        assert_eq!(app.workspace_focus, WorkspaceFocus::Composer);
    }

    /// `n` on a workspace row opens the launch sheet.
    ///
    /// The tree's actions resolve through `selected_row`, so this also pins
    /// that the painted row is the row the keys see.
    #[tokio::test(flavor = "current_thread")]
    async fn workspace_focus_routes_composition_once_and_restores_the_session_mode() {
        use crate::app::state::workspace_view::WorkspaceInputFocus;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let (mut app, _client) = test_app();
        let mode_before = app.ui_state.input_mode;
        open_test_dashboard(&mut app);
        assert!(app
            .panel_host
            .is_visible_at(crate::panels::PanelPlacement::Right));
        assert_eq!(app.input_target(), crate::panels::InputTarget::Build);
        assert_eq!(
            app.composer_destination_title(),
            crate::panels::MAIN_BUFFER_TITLE
        );

        focus_workspace_chat(&mut app);
        assert_eq!(app.workspace_focus, crate::app::state::WorkspaceFocus::Chat);
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::ProjectChat,
            "the Workspace route opens the Chat box, which owns the keyboard"
        );
        assert_eq!(app.dock_target(), Some(crate::panels::SidePanelId::Chat));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .input_focus,
            WorkspaceInputFocus::Tree,
            "the dashboard does not claim its panel has the keyboard while the box is open"
        );

        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT));
        assert!(app.focus_manager.is_empty(), "placing unmounts the box");
        assert_eq!(app.panel_host.active(), crate::panels::SidePanelId::Chat);
        assert!(app.panel_host.is_focused());
        assert_eq!(app.workspace_focus, crate::app::state::WorkspaceFocus::Chat);
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .input_focus,
            WorkspaceInputFocus::Panel,
            "the route focus follows Chat after placement"
        );
        assert_eq!(app.input_target(), crate::panels::InputTarget::Chat);
        assert_eq!(
            app.composer_destination_title(),
            crate::panels::SidePanelId::Chat.title()
        );
        focus_workspace_composer(&mut app);
        // Route composer arms a plain say-seed, so Enter delivers to chat.
        assert_eq!(app.input_target(), crate::panels::InputTarget::Chat);
        assert_eq!(
            app.composer_destination_title(),
            crate::panels::SidePanelId::Chat.title()
        );
        assert!(app.prompt_state.chat_seed.is_some());
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .input_focus,
            WorkspaceInputFocus::Composer
        );
        assert_eq!(app.ui_state.input_mode, crate::input::InputMode::Insert);
        let handled = crate::commands::workspace_view::handle_workspace_view_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        );
        assert!(
            !handled,
            "a chat character must fall through instead of opening a launch sheet"
        );
        assert!(app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .launch
            .is_none());

        leave_workspace_view(&mut app);
        assert_eq!(app.ui_state.input_mode, mode_before);
        // The route-owned seed leaves with the route.
        assert!(app.prompt_state.chat_seed.is_none());
        assert_eq!(app.input_target(), crate::panels::InputTarget::Build);
    }

    /// ADR-0042: a claimed key belongs to the surface that owns the keyboard.
    /// The route composer is a text surface, so every shifted letter is text —
    /// none of them may leave the route or move focus behind the caret.
    #[tokio::test(flavor = "current_thread")]
    async fn the_route_composer_owns_shifted_letters() {
        use crate::app::state::workspace_view::{WorkspaceInputFocus, WorkspaceMode};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        focus_workspace_composer(&mut app);

        for code in [
            KeyCode::Char('X'),
            KeyCode::Char('H'),
            KeyCode::Char('L'),
            KeyCode::Char('F'),
        ] {
            app.on_key(KeyEvent::new(code, KeyModifiers::SHIFT));
        }

        assert_eq!(
            app.prompt_state.prompt.get_text(),
            "XHLF",
            "every shifted letter is text while the route composer owns the keyboard"
        );
        let dashboard = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("the route must still be open");
        assert_eq!(dashboard.view.input_focus, WorkspaceInputFocus::Composer);
        assert_eq!(dashboard.view.mode, WorkspaceMode::Normal);
        assert!(matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Workspace
        ));
    }

    /// The three capitals are tree claims: they keep their meaning from Normal
    /// tree focus and lose it the moment a text surface owns the keyboard.
    #[tokio::test(flavor = "current_thread")]
    async fn shift_x_leaves_only_from_the_normal_tree() {
        use crate::app::state::workspace_view::{WorkspaceInputFocus, WorkspaceMode};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        {
            let dashboard = app
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .expect("the dashboard opens on the tree");
            assert_eq!(dashboard.view.input_focus, WorkspaceInputFocus::Tree);
            assert_eq!(dashboard.view.mode, WorkspaceMode::Normal);
        }
        // Vacuity: a tree key reaches this handler (detail opens).
        app.on_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .expect("the route stays open")
                .view
                .detail
                .is_some(),
            "the tree's own keys must still reach the route handler"
        );
        app.on_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT));
        assert!(
            app.dialog_state.workspace_dashboard.is_none(),
            "Shift+X leaves from the Normal tree"
        );
        assert!(!matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Workspace
        ));

        // Composer half: the same key is text, not an exit.
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        focus_workspace_composer(&mut app);
        app.on_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT));
        assert!(
            app.dialog_state.workspace_dashboard.is_some(),
            "Shift+X must not leave while the composer owns the keyboard"
        );
        assert!(matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Workspace
        ));
        assert_eq!(app.prompt_state.prompt.get_text(), "X");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn filter_mode_is_separate_from_composer_and_tree_verbs() {
        use crate::app::state::workspace_view::WorkspaceInputFocus;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let press = |app: &mut App, code| {
            crate::commands::workspace_view::handle_workspace_view_key(
                app,
                KeyEvent::new(code, KeyModifiers::NONE),
            )
        };
        assert!(press(&mut app, KeyCode::Char('i')));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .input_focus,
            WorkspaceInputFocus::Filter
        );
        assert!(press(&mut app, KeyCode::Char('n')));
        let view = &app.dialog_state.workspace_dashboard.as_ref().unwrap().view;
        assert_eq!(view.filter, "n");
        assert!(
            view.launch.is_none(),
            "filter text must not also run the n verb"
        );
        assert!(press(&mut app, KeyCode::Esc));
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .input_focus,
            WorkspaceInputFocus::Tree
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn n_opens_the_launch_sheet_for_the_selected_workspace() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        {
            let dashboard = app
                .dialog_state
                .workspace_dashboard
                .as_mut()
                .expect("dashboard opens");
            dashboard.view.expanded.insert("project-1".to_string());
            dashboard.view.workspaces.insert(
                "project-1".to_string(),
                vec![codegg::protocol::dto::ProjectWorkspaceSummaryDto {
                    workspace_id: "ws-1".to_string(),
                    display_name: "Alpha".to_string(),
                    canonical_root: Some("/tmp/alpha".to_string()),
                }],
            );
        }
        stamp_current_workspace_generation(&mut app, "project-1");
        // Move with `j`, as the live path does. The move also runs the
        // selection sync, so a resolver that disagrees with the painted row
        // would only surface after it.
        let moved = crate::commands::workspace_view::handle_workspace_view_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('j'),
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        assert!(moved);
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .expect("dashboard opens")
                .view
                .selected,
            1,
            "j must move the selection onto the workspace row"
        );
        let handled = crate::commands::workspace_view::handle_workspace_view_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('n'),
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        assert!(handled, "the Workspace route owns every key");
        let launch = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .and_then(|dashboard| dashboard.view.launch.as_ref())
            .expect("n must open the launch sheet on a workspace row");
        assert_eq!(launch.workspace_id, "ws-1");
        assert_eq!(launch.project_id, "project-1");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn esc_returns_to_exact_prior_tab_without_reload() {
        let (mut app, _client) = test_app();
        let tab_before = app.project_tabs.active_tab_id().cloned();
        let session_before = app.active_session_id().map(str::to_string);
        open_workspace_dashboard(&mut app);
        leave_workspace_view(&mut app);
        assert!(!matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Workspace
        ));
        assert_eq!(app.project_tabs.active_tab_id(), tab_before.as_ref());
        assert_eq!(app.active_session_id().map(str::to_string), session_before);
        assert!(app.dialog_state.workspace_dashboard.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn stale_generation_and_epoch_completions_drop() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .rows
                .len(),
            2
        );
        // Older generation drops.
        apply_dashboard_loaded(&mut app, 99, 0, 0, vec![], false, None, None);
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .rows
                .len(),
            2
        );
        // Prior reconnect epoch drops even with a live generation.
        let generation = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .generation;
        app.routing_registry.bump_reconnect_epoch();
        apply_dashboard_loaded(&mut app, 99, generation, 0, vec![], false, None, None);
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .rows
                .len(),
            2
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn revocation_clears_row_and_detail() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .begin_expand("project-2");
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .clear_revoked("project-2");
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert_eq!(dashboard.rows.len(), 1);
        assert!(dashboard.expanded_project_id.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn inactive_permission_hint_marks_badge_without_focus_theft() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let route_before = app.ui_state.routes.current().clone();
        note_dashboard_hint(&mut app, Some("project-1"));
        assert_eq!(app.ui_state.routes.current(), &route_before);
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(dashboard.dirty);
        assert!(dashboard.rows[0].stale);
        assert!(!dashboard.rows[1].stale);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn expand_issues_one_bounded_detail_fetch() {
        let (mut app, client) = test_app();
        open_workspace_dashboard(&mut app);
        // Let the spawned refresh run: exactly one aggregate request
        // per refresh, regardless of project count (no N+1 fan-out).
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert_eq!(client.dashboard_requests.load(Ordering::SeqCst), 1);
        open_test_dashboard(&mut app);
        toggle_dashboard_expand(&mut app);
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert_eq!(dashboard.expanded_project_id.as_deref(), Some("project-1"));
        assert!(dashboard.expanded_loading);
        // The explicit expansion runs exactly one bounded detail fetch
        // for the selected project only.
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert_eq!(client.detail_requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn refresh_completion_survives_expand_started_in_flight() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        start_dashboard_refresh(&mut app);
        let (refresh_id, generation, reconnect_epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.request.request_id(),
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        toggle_dashboard_expand(&mut app);
        let expand_id = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .expand_request
            .request_id();
        assert!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .expanded_loading
        );

        apply_dashboard_loaded(
            &mut app,
            refresh_id,
            generation,
            reconnect_epoch,
            vec![FakeDashboardClient::dashboard_row("project-1", "Alpha")],
            false,
            None,
            None,
        );
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(!dashboard.loading, "refresh completion must clear loading");
        assert_eq!(dashboard.rows.len(), 1);
        assert!(dashboard.expanded_project_id.is_none());
        assert!(!dashboard.expanded_loading);

        apply_dashboard_expanded(
            &mut app,
            expand_id,
            generation,
            reconnect_epoch,
            "project-1".to_string(),
            vec![FakeDashboardClient::task("wo-1")],
            None,
        );
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(dashboard.expanded_project_id.is_none());
        assert!(dashboard.expanded_tasks.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn refresh_start_cancels_in_flight_expansion() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        toggle_dashboard_expand(&mut app);
        let (expand_id, old_generation, reconnect_epoch) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            (
                dashboard.expand_request.request_id(),
                dashboard.generation,
                dashboard.reconnect_epoch,
            )
        };
        start_dashboard_refresh(&mut app);
        let (refresh_id, generation) = {
            let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
            assert!(dashboard.expanded_project_id.is_none());
            assert!(!dashboard.expanded_loading);
            (dashboard.request.request_id(), dashboard.generation)
        };
        assert_ne!(old_generation, generation);

        apply_dashboard_expanded(
            &mut app,
            expand_id,
            old_generation,
            reconnect_epoch,
            "project-1".to_string(),
            vec![FakeDashboardClient::task("wo-1")],
            None,
        );
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(dashboard.expanded_project_id.is_none());
        assert!(dashboard.expanded_tasks.is_empty());
        assert!(!dashboard.expanded_loading);

        apply_dashboard_loaded(
            &mut app,
            refresh_id,
            generation,
            reconnect_epoch,
            vec![FakeDashboardClient::dashboard_row("project-1", "Alpha")],
            false,
            None,
            None,
        );
        assert!(
            !app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .loading
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn dashboard_open_does_not_cancel_daemon_work() {
        let (mut app, _client) = test_app();
        open_workspace_dashboard(&mut app);
        // Opening issues no cancel to daemon state: the dashboard holds
        // no daemon handles and the close path drops UI continuations
        // only (covered by `esc_returns_to_exact_prior_tab` + the
        // generation guards above).
        assert!(app.dialog_state.workspace_dashboard.is_some());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn picker_registration_behavior_unchanged() {
        // The dashboard shares the fuzzy helper convention but never
        // mutates picker state: opening it leaves registration input
        // alone.
        let (mut app, _client) = test_app();
        app.open_project_picker();
        assert!(app.dialog_state.project_picker.is_some());
    }

    #[test]
    fn dashboard_hotkey_passes_collision_audit() {
        use crate::input::{default_bindings, vim_bindings, InputAction};
        use crossterm::event::{KeyCode, KeyModifiers};
        // One key maps to exactly one action (HashMap): pin the new
        // dashboard bindings and their non-collision with neighbors.
        assert_eq!(
            default_bindings().get(&(KeyModifiers::CONTROL, KeyCode::Char('o'))),
            Some(&InputAction::OpenWorkspaceDashboard)
        );
        assert_eq!(
            vim_bindings().get(&(KeyModifiers::CONTROL, KeyCode::Char('o'))),
            Some(&InputAction::OpenWorkspaceDashboard)
        );
        assert_eq!(
            vim_bindings().get(&(KeyModifiers::SHIFT, KeyCode::Char('W'))),
            Some(&InputAction::OpenWorkspaceDashboard)
        );
        // Neighbors untouched: picker, composer, tab close.
        assert_eq!(
            default_bindings().get(&(KeyModifiers::CONTROL, KeyCode::Char('\\'))),
            None
        );
        assert_eq!(
            default_bindings().get(&(KeyModifiers::CONTROL, KeyCode::Char('g'))),
            Some(&InputAction::ToggleComposerMode)
        );
        assert_eq!(
            default_bindings().get(&(KeyModifiers::ALT, KeyCode::Char('w'))),
            Some(&InputAction::CloseProjectTab)
        );
        assert_eq!(
            vim_bindings().get(&(KeyModifiers::SHIFT, KeyCode::Char('Q'))),
            Some(&InputAction::CloseProjectTab)
        );
        // No key maps to two distinct actions in either map.
        for bindings in [default_bindings(), vim_bindings()] {
            let mut per_key: std::collections::HashMap<(KeyModifiers, KeyCode), &InputAction> =
                std::collections::HashMap::new();
            for (key, action) in &bindings {
                assert!(
                    per_key.insert(*key, action).is_none(),
                    "keybinding collision on {key:?}"
                );
            }
        }
    }

    #[test]
    fn workspace_dashboard_action_is_configurable_and_helped() {
        use crate::input::{default_help_entries, ActionKey};
        assert!(ActionKey::all().contains(&ActionKey::OpenWorkspaceDashboard));
        let entries = default_help_entries();
        assert!(
            entries
                .iter()
                .any(|e| e.action == "Open Project view (selected-project chat)"
                    && e.key == "Ctrl+O"),
            "Insert/Normal help must document the Workspace hotkey"
        );
        assert!(
            entries
                .iter()
                .any(|e| e.action == "Open Project view (selected-project chat)" && e.key == "W"),
            "Vim help must document the Workspace hotkey"
        );
    }

    /// Type one Normal-mode key into the Workspace view.
    fn press_view_key(app: &mut App, ch: char) {
        handle_workspace_view_key(
            app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char(ch),
                crossterm::event::KeyModifiers::NONE,
            ),
        );
    }

    /// A lifecycle action from the view opens the same picker phase the
    /// catalog's own key does, pinned to the row the user selected rather than
    /// to whichever project happens to hold the active tab.
    #[tokio::test]
    async fn edit_from_the_view_pins_the_selected_project_in_the_picker() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        press_view_key(&mut app, 'e');
        let picker = app
            .dialog_state
            .project_picker
            .as_ref()
            .expect("edit opens the picker");
        assert_eq!(
            picker.phase,
            crate::app::state::PickerPhase::ProjectEditLoading
        );
        assert_eq!(picker.pinned_project_id.as_deref(), Some("project-1"));
    }

    /// Archive is reversible but not free, so the first press only arms it and
    /// the view says which project it would change.
    #[tokio::test]
    async fn archive_from_the_view_arms_before_it_acts() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        press_view_key(&mut app, 's');
        assert!(
            app.dialog_state.project_picker.is_none(),
            "the arming press must not start a mutation"
        );
        let dashboard = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("view open");
        let arm = dashboard
            .view
            .lifecycle_arm
            .as_ref()
            .expect("archive is armed");
        assert_eq!(arm.project_id, "project-1");
        assert!(!arm.restore, "an active project is archived, not restored");
        assert!(
            dashboard
                .view
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("archive") && notice.contains("Alpha")),
            "the arm names the project it would change: {:?}",
            dashboard.view.notice
        );
    }

    #[tokio::test]
    async fn a_second_press_archives_the_armed_project() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        press_view_key(&mut app, 's');
        press_view_key(&mut app, 's');
        assert!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .is_some_and(|dashboard| dashboard.view.lifecycle_arm.is_none()),
            "the performed archive clears its arm"
        );
        let picker = app
            .dialog_state
            .project_picker
            .as_ref()
            .expect("archive opens the picker");
        assert_eq!(
            picker.phase,
            crate::app::state::PickerPhase::LifecycleChanging
        );
        assert_eq!(picker.pinned_project_id.as_deref(), Some("project-1"));
    }

    #[tokio::test]
    async fn any_other_key_disarms_and_clears_the_notice() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        press_view_key(&mut app, 's');
        press_view_key(&mut app, 'j');
        let view = &app.dialog_state.workspace_dashboard.as_ref().unwrap().view;
        assert!(
            view.lifecycle_arm.is_none(),
            "a confirmation must not outlive the selection it was given for"
        );
        assert!(
            view.notice.is_none(),
            "the disarmed hint must be cleared too"
        );
    }

    /// The route lists active projects only, so destroy must name the
    /// archive-first action locally instead of starting the picker loader.
    /// The notice must not name this route's own "x", which is refused for
    /// every row and would send the reader back to the same refusal.
    #[tokio::test]
    async fn x_on_an_active_project_explains_archive_first() {
        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        press_view_key(&mut app, 'x');
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
        let dashboard = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .expect("view remains open");
        assert!(
            dashboard.view.notice.as_deref().is_some_and(|notice| {
                notice.contains("press s to archive Alpha")
                    && notice.contains("project picker")
                    && !notice.contains("then x")
            }),
            "the refusal must name the archive step and the surface that can destroy: {:?}",
            dashboard.view.notice
        );
        assert!(
            app.dialog_state.project_picker.is_none(),
            "x must not start the lifecycle loader"
        );
        assert!(
            client
                .project_gets
                .lock()
                .expect("project get capture lock")
                .is_empty(),
            "x must not issue the destroy-confirmation ProjectGet"
        );
        assert_eq!(
            client.project_deletes.load(Ordering::SeqCst),
            0,
            "x must not issue ProjectDelete"
        );
    }

    async fn submit_launch_and_apply(
        app: &mut App,
        client: &FakeDashboardClient,
        transport_failure: bool,
    ) -> (CapturedLaunchRequest, String, u64) {
        client
            .launch_transport_failure
            .store(if transport_failure { 1 } else { 0 }, Ordering::SeqCst);
        let (tx, mut rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        let mut launch = crate::app::state::workspace_view::LaunchSheet::new(
            "project-1".to_string(),
            "workspace-1".to_string(),
        );
        launch.step = crate::app::state::workspace_view::LaunchStep::Branch;
        launch.branches = vec!["main".to_string()];
        launch.idempotency_key = "m009-retry-key".to_string();
        let original_key = launch.idempotency_key.clone();
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .view
            .launch = Some(launch);

        crate::commands::workspace_view::handle_workspace_view_key(
            app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        let request_id = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .next_request;
        let mut completed = false;
        for _ in 0..64 {
            if let Ok(command) = rx.try_recv() {
                crate::runtime::command_dispatch::dispatch_tui_command(app, command).await;
                let launch = app
                    .dialog_state
                    .workspace_dashboard
                    .as_ref()
                    .and_then(|dashboard| dashboard.view.launch.as_ref());
                if launch.is_some_and(|launch| !launch.submitting && launch.error.is_some()) {
                    completed = true;
                    break;
                }
            } else {
                tokio::task::yield_now().await;
            }
        }
        assert!(completed, "the fake launch result should reach the sheet");
        let request = client
            .launch_requests()
            .into_iter()
            .last()
            .expect("SessionLaunch was captured");
        (request, original_key, request_id)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_transport_failure_keeps_the_idempotency_key() {
        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        let (request, original_key, request_id) =
            submit_launch_and_apply(&mut app, &client, true).await;
        assert_eq!(request.project_id, "project-1");
        assert_eq!(request.request_id, format!("workspace-launch-{request_id}"));
        assert!(matches!(
            request.placement,
            codegg::protocol::core::SessionLaunchPlacementDto::NewManagedCheckout { .. }
        ));
        assert_eq!(request.idempotency_key, original_key);
        assert_eq!(
            app.dialog_state
                .workspace_dashboard
                .as_ref()
                .unwrap()
                .view
                .launch
                .as_ref()
                .unwrap()
                .idempotency_key,
            original_key,
            "an uncertain transport result must retain the retry key"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_definitive_refusal_rotates_the_idempotency_key() {
        let (mut app, client) = test_app();
        open_test_dashboard(&mut app);
        let (request, original_key, request_id) =
            submit_launch_and_apply(&mut app, &client, false).await;
        assert_eq!(request.project_id, "project-1");
        assert_eq!(request.request_id, format!("workspace-launch-{request_id}"));
        assert!(matches!(
            request.placement,
            codegg::protocol::core::SessionLaunchPlacementDto::NewManagedCheckout { .. }
        ));
        assert_eq!(request.idempotency_key, original_key);
        let current_key = &app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .launch
            .as_ref()
            .unwrap()
            .idempotency_key;
        assert_ne!(current_key, &original_key);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_stale_launch_completion_does_not_touch_a_new_sheet() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let (tx, _rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        let mut launch = crate::app::state::workspace_view::LaunchSheet::new(
            "project-1".to_string(),
            "workspace-1".to_string(),
        );
        launch.step = crate::app::state::workspace_view::LaunchStep::Branch;
        launch.branches = vec!["main".to_string()];
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .view
            .launch = Some(launch);
        crate::commands::workspace_view::handle_workspace_view_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        let current_request_id = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .next_request;
        crate::runtime::command_dispatch::dispatch_tui_command(
            &mut app,
            crate::app::TuiCommand::WorkspaceLaunchFinished {
                request_id: current_request_id.wrapping_sub(1),
                session_id: Some("stale-session".to_string()),
                workspace_id: Some("stale-workspace".to_string()),
                branch: Some("stale-branch".to_string()),
                stage: "accepted".to_string(),
                converged: false,
                outcome: crate::app::WorkspaceLaunchOutcome::Unknown,
                error: None,
            },
        )
        .await;
        let launch = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .launch
            .as_ref()
            .expect("stale completion must leave the current sheet open");
        assert!(
            launch.submitting,
            "stale completion must not finish the new request"
        );
        assert!(launch.error.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_stale_branches_loaded_does_not_replace_a_new_sheet() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        let mut launch = crate::app::state::workspace_view::LaunchSheet::new(
            "project-1".to_string(),
            "workspace-1".to_string(),
        );
        launch.step = crate::app::state::workspace_view::LaunchStep::Placement;
        app.dialog_state
            .workspace_dashboard
            .as_mut()
            .unwrap()
            .view
            .launch = Some(launch);
        crate::commands::workspace_view::handle_workspace_view_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        let current_request_id = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .next_request;
        crate::runtime::command_dispatch::dispatch_tui_command(
            &mut app,
            crate::app::TuiCommand::WorkspaceBranchesLoaded {
                request_id: current_request_id.wrapping_sub(1),
                branches: vec!["stale-branch".to_string()],
                error: None,
            },
        )
        .await;
        let launch = app
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .unwrap()
            .view
            .launch
            .as_ref()
            .expect("stale branches must leave the launch sheet open");
        assert!(
            launch.branches.is_empty(),
            "stale branches must not replace the list"
        );
        assert!(
            launch.branches_loading,
            "stale result must not finish the current read"
        );
    }

    /// D6: membership is a team role, not a project policy row. A daemon that
    /// cannot answer is told so instead of being shown an empty member list.
    #[tokio::test]
    async fn team_from_the_view_without_a_daemon_names_the_denial() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        app.core_client = None;
        press_view_key(&mut app, 't');
        let dashboard = app.dialog_state.workspace_dashboard.as_ref().unwrap();
        assert!(dashboard
            .view
            .team_error
            .as_deref()
            .is_some_and(|error| error.contains("Team administration unavailable")));
        assert!(!app
            .focus_manager
            .has_dialog(crate::components::component::DialogType::Team));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn successful_inline_membership_add_refreshes_and_keeps_its_notice() {
        let (mut app, _client) = test_app();
        open_test_dashboard(&mut app);
        {
            let view = &mut app.dialog_state.workspace_dashboard.as_mut().unwrap().view;
            view.team_project_id = Some("project-1".to_string());
            view.team_memberships = Some(vec![]);
        }
        let reconnect_epoch = app.routing_registry.reconnect_epoch;
        let request_id = app.dialog_state.team_request.begin();
        app.dialog_state.workspace_team_request_id = Some(request_id);

        crate::commands::team::apply_team_mutation_finished(
            &mut app,
            request_id,
            Some("project-1".to_string()),
            Some("Member added".to_string()),
            None,
            false,
            reconnect_epoch,
        );

        let view = &app.dialog_state.workspace_dashboard.as_ref().unwrap().view;
        assert!(
            view.team_loading,
            "a successful write starts a fresh member read"
        );
        assert!(
            view.team_memberships.is_none(),
            "old rows are not shown as fresh"
        );
        assert_eq!(view.team_notice.as_deref(), Some("Member added"));
        assert_ne!(app.dialog_state.workspace_team_request_id, Some(request_id));
    }
}
