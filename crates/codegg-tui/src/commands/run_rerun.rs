//! TUI command path for test-run history and daemon-owned reruns.
//!
//! History is workspace-scoped: the validated RunList workspace travels in the
//! selected-run message. A rerun reuses only a current session bound to that
//! workspace; otherwise it creates an Action-session locator through its own
//! SessionCreate request and holds the per-parent reservation across both.

use std::sync::Arc;

use crate::app::state::{ProjectExecutionContext, RouteCheck, UiRouteToken};
use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::core::CoreClient;
use codegg::protocol::core::{CoreRequest, CoreResponse, SessionOrigin};

const TEST_RUN_HISTORY_LIMIT: usize = 50;
const TEST_RUN_HISTORY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Fetch recent test-run summaries through the daemon for the active workspace.
pub(crate) fn start_test_run_history(app: &mut App) {
    if app.dialog_state.test_run_history_request.is_loading() {
        return;
    }
    let request_id = app.dialog_state.test_run_history_request.begin();
    if app.ui_state.dialog == crate::app::Dialog::TaskView
        && crate::commands::work_orders::defer_task_view_action_if_needed(
            app,
            crate::app::state::PendingTaskViewAction::TestRunHistory {
                history_request_id: request_id,
            },
        )
    {
        if app
            .dialog_state
            .task_view
            .pending_project_resolution
            .is_none()
        {
            app.dialog_state.test_run_history_request.cancel();
        }
        return;
    }
    match crate::commands::workspace_dashboard::begin_composer_target_resolution(app) {
        crate::commands::workspace_dashboard::ComposerTargetStart::Ready { .. } => {}
        crate::commands::workspace_dashboard::ComposerTargetStart::Pending(target_request_id) => {
            if !crate::commands::workspace_dashboard::defer_composer_target_intent(
                app,
                target_request_id,
                crate::app::state::workspace_view::PendingComposerTargetIntent::TestRunHistory {
                    history_request_id: request_id,
                },
            ) {
                crate::commands::workspace_dashboard::cancel_composer_target_request(
                    app,
                    target_request_id,
                );
                fail_history_request(
                    app,
                    request_id,
                    "Test-run history could not be queued for project target resolution"
                        .to_string(),
                );
            }
            return;
        }
        crate::commands::workspace_dashboard::ComposerTargetStart::Refused(refusal) => {
            fail_history_request(app, request_id, refusal.to_string());
            return;
        }
    }
    start_test_run_history_for_target(app, request_id);
}

/// Resume one history request after any required project/workspace materialization.
pub(crate) fn start_test_run_history_for_target(app: &mut App, request_id: u64) {
    if !app
        .dialog_state
        .test_run_history_request
        .is_current(request_id)
        || !app.dialog_state.test_run_history_request.is_loading()
    {
        return;
    }
    let Some(tx) = app.tui_cmd_tx.clone() else {
        fail_history_request(
            app,
            request_id,
            "TUI command channel unavailable; cannot load test-run history".to_string(),
        );
        return;
    };
    let (workspace_id, route) = match capture_test_run_history_scope(app, request_id) {
        Ok(scope) => scope,
        Err(error) => {
            fail_history_request(app, request_id, error);
            return;
        }
    };
    let Some(core_client) = app.core_client.clone() else {
        fail_history_request(
            app,
            request_id,
            "Daemon connection unavailable; cannot load test-run history".to_string(),
        );
        return;
    };

    let expected_workspace_id = workspace_id;
    spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::TestRunHistory,
        "test_run_history",
        async move {
            let request = codegg::core::new_request(
                format!("test-run-history-{}", uuid::Uuid::new_v4()),
                CoreRequest::RunList {
                    workspace_id: expected_workspace_id.clone(),
                    query: codegg::protocol::dto::RunQueryDto {
                        kinds: vec!["test".to_string()],
                        limit: TEST_RUN_HISTORY_LIMIT,
                        ..Default::default()
                    },
                },
            );
            let runs =
                match tokio::time::timeout(TEST_RUN_HISTORY_TIMEOUT, core_client.request(request))
                    .await
                {
                    Ok(Ok(CoreResponse::RunList {
                        workspace_id: response_workspace_id,
                        runs,
                    })) => validate_test_run_history_response(
                        &expected_workspace_id,
                        &response_workspace_id,
                        runs,
                    ),
                    Ok(Ok(CoreResponse::Error { code, message })) => {
                        Err(format!("{code}: {message}"))
                    }
                    Ok(Ok(other)) => Err(format!("unexpected run-list response: {other:?}")),
                    Ok(Err(error)) => Err(format!("test-run history request failed: {error}")),
                    Err(_) => Err(format!(
                        "test-run history request timed out after {} seconds",
                        TEST_RUN_HISTORY_TIMEOUT.as_secs()
                    )),
                };
            Some(TuiCommand::TestRunHistoryLoaded {
                request_id,
                route,
                runs,
            })
        },
    );
}

fn fail_history_request(app: &mut App, request_id: u64, error: String) {
    if app
        .dialog_state
        .test_run_history_request
        .fail(request_id, error.clone())
    {
        app.messages_state.toasts.error(&error);
    }
}

pub(crate) fn fail_test_run_history_target(app: &mut App, request_id: u64, error: String) {
    fail_history_request(app, request_id, error);
}

fn capture_test_run_history_scope(
    app: &App,
    request_id: u64,
) -> Result<(String, UiRouteToken), String> {
    if app.ui_state.dialog == crate::app::Dialog::TaskView {
        let project_id = app
            .dialog_state
            .task_view
            .project_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| "The Task view has no captured project identity".to_string())?;
        let workspace_id = app
            .dialog_state
            .task_view
            .workspace_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| "The Task view has no captured workspace identity".to_string())?;
        let matching: Vec<_> = app
            .project_tabs
            .ordered()
            .into_iter()
            .filter(|tab| {
                tab.project_id.as_deref() == Some(project_id)
                    && tab.workspace_id.as_deref() == Some(workspace_id)
            })
            .collect();
        let active_id = app.project_tabs.active_tab_id();
        let tab = if let Some(active) = matching
            .iter()
            .copied()
            .find(|tab| active_id.is_some_and(|id| id == &tab.tab_id))
        {
            active
        } else if matching.len() == 1 {
            matching[0]
        } else if matching.is_empty() {
            return Err("The Task project workspace is not available".to_string());
        } else {
            return Err(
                "Task workspace has multiple open tabs; history scope is ambiguous".to_string(),
            );
        };
        let context = ProjectExecutionContext::from_tab(tab)?;
        if context.project_id.as_deref() != Some(project_id)
            || context.workspace_id.as_deref() != Some(workspace_id)
        {
            return Err(
                "The Task project workspace does not match its captured identity".to_string(),
            );
        }
        let route = UiRouteToken::new(
            Some(tab.tab_id.clone()),
            Some(project_id.to_string()),
            Some(workspace_id.to_string()),
            context.session_id,
            app.view_switch.active_view_epoch,
            app.routing_registry.reconnect_epoch,
            request_id,
        );
        return Ok((workspace_id.to_string(), route));
    }

    let context = crate::commands::workspace_dashboard::composer_execution_context(app)?;
    let workspace_id = context
        .workspace_id
        .clone()
        .filter(|workspace_id| !workspace_id.trim().is_empty())
        .ok_or_else(|| "The active project has no canonical workspace binding".to_string())?;
    let tab_id = crate::commands::workspace_dashboard::composer_tab_id(app)
        .ok_or_else(|| "Test-run history route identity is unavailable".to_string())?;
    let route = UiRouteToken::new(
        Some(tab_id),
        context
            .project_id
            .clone()
            .or_else(|| app.active_project_id().map(str::to_string)),
        Some(workspace_id.clone()),
        context
            .session_id
            .clone()
            .or_else(|| app.active_session_id().map(str::to_string)),
        app.view_switch.active_view_epoch,
        app.routing_registry.reconnect_epoch,
        request_id,
    );
    Ok((workspace_id, route))
}

fn current_test_run_history_route_check(app: &App, route: &UiRouteToken) -> Option<RouteCheck> {
    let tab_id = route.tab_id.as_ref()?;
    let tab = app.project_tabs.get(tab_id)?;
    let context = ProjectExecutionContext::from_tab(tab).ok()?;
    if context.project_id.as_deref() != route.project_id.as_deref()
        || context.workspace_id.as_deref() != route.workspace_id.as_deref()
    {
        return None;
    }
    Some(app.routing_registry.check_for(
        Some(tab_id),
        context.project_id.as_deref(),
        context.workspace_id.as_deref(),
        context.session_id.as_deref(),
        app.view_switch.active_view_epoch,
    ))
}

fn validate_test_run_history_response(
    expected_workspace_id: &str,
    response_workspace_id: &str,
    runs: Vec<codegg::protocol::dto::RunSummaryDto>,
) -> Result<Vec<codegg::protocol::dto::RunSummaryDto>, String> {
    if response_workspace_id != expected_workspace_id {
        return Err("Run history response belongs to a different workspace".to_string());
    }
    if runs.iter().any(|run| {
        run.workspace_id
            .as_deref()
            .is_some_and(|workspace_id| workspace_id != expected_workspace_id)
    }) {
        return Err("Run history contains a run from a different workspace".to_string());
    }
    Ok(runs.into_iter().filter(|run| run.kind == "test").collect())
}

/// Apply the guarded daemon completion and mount the history selector.
pub(crate) fn apply_test_run_history_loaded(
    app: &mut App,
    request_id: u64,
    route: UiRouteToken,
    runs: Result<Vec<codegg::protocol::dto::RunSummaryDto>, String>,
) {
    if !app
        .dialog_state
        .test_run_history_request
        .is_current(request_id)
        || !app.dialog_state.test_run_history_request.is_loading()
    {
        return;
    }
    let stale_error = || {
        "The active view changed while test-run history was loading; reopen /test history."
            .to_string()
    };
    let Some(check) = current_test_run_history_route_check(app, &route) else {
        app.dialog_state.test_run_history_request.cancel();
        app.messages_state.toasts.error(&stale_error());
        return;
    };
    if !route.matches(&check) {
        app.dialog_state.test_run_history_request.cancel();
        app.messages_state.toasts.error(&stale_error());
        return;
    }
    let Some(workspace_id) = route
        .workspace_id
        .clone()
        .filter(|workspace_id| !workspace_id.trim().is_empty())
    else {
        app.dialog_state.test_run_history_request.cancel();
        app.messages_state
            .toasts
            .error("Test-run history workspace identity is unavailable; reopen /test history.");
        return;
    };

    match runs {
        Ok(runs) => {
            if app.dialog_state.test_run_history_request.finish(request_id) {
                let dialog =
                    crate::components::dialogs::test_run_history::TestRunHistoryDialog::new(
                        workspace_id,
                        runs,
                    );
                app.push_dialog(crate::Dialog::TestRunHistory, Box::new(dialog));
            }
        }
        Err(error) => {
            if app
                .dialog_state
                .test_run_history_request
                .fail(request_id, error.clone())
            {
                app.messages_state.toasts.error(&error);
            }
        }
    }
}

/// Start a rerun for one parent run. Returns true when the request chain started
/// or was already in flight for this parent.
pub(crate) fn start_run_rerun(
    app: &mut App,
    parent_run_id: String,
    selected_workspace_id: Option<String>,
) -> bool {
    if app
        .dialog_state
        .run_rerun_in_flight
        .contains(&parent_run_id)
    {
        return false;
    }
    let Some(core_client) = app.core_client.clone() else {
        report_run_error(
            app,
            "Daemon connection unavailable; cannot rerun this run".to_string(),
        );
        return false;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        report_run_error(
            app,
            "TUI command channel unavailable; cannot rerun this run".to_string(),
        );
        return false;
    };
    let workspace_id = match resolve_rerun_workspace(app, selected_workspace_id) {
        Ok(workspace_id) => workspace_id,
        Err(error) => {
            report_run_error(app, error);
            return false;
        }
    };
    let reuse_session_id = app.session_state.session.as_ref().and_then(|session| {
        if session.id.is_empty() {
            return None;
        }
        (session.workspace_id.as_deref() == Some(workspace_id.as_str())).then(|| session.id.clone())
    });
    let action_context = if reuse_session_id.is_some() {
        None
    } else {
        match selected_workspace_context(app, &workspace_id) {
            Ok(context) => Some(context),
            Err(error) => {
                report_run_error(app, error);
                return false;
            }
        }
    };
    if !app
        .dialog_state
        .run_rerun_in_flight
        .insert(parent_run_id.clone())
    {
        return false;
    }

    spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Other,
        "run_rerun",
        async move {
            let parent_for_result = parent_run_id.clone();
            let completion = if let Some(session_id) = reuse_session_id {
                match request_run_rerun(
                    core_client.clone(),
                    workspace_id.clone(),
                    parent_run_id.clone(),
                    session_id,
                )
                .await
                {
                    RerunReply::Accepted(child_job_id) => TuiCommand::RunRerunFinished {
                        parent_run_id: parent_for_result,
                        child_job_id: Some(child_job_id),
                        error: None,
                        clear_in_flight: true,
                    },
                    RerunReply::Refused(detail) => TuiCommand::RunRerunFinished {
                        parent_run_id: parent_for_result,
                        child_job_id: None,
                        error: Some(format!("Rerun refused: {detail}")),
                        clear_in_flight: true,
                    },
                    RerunReply::Uncertain(detail) => TuiCommand::RunRerunFinished {
                        parent_run_id: parent_for_result,
                        child_job_id: None,
                        error: Some(format!(
                            "Rerun outcome is uncertain; retry is blocked to avoid a duplicate: {detail}"
                        )),
                        clear_in_flight: false,
                    },
                }
            } else {
                let context = action_context.expect("action locator context captured");
                create_locator_and_rerun(
                    core_client,
                    workspace_id,
                    parent_run_id,
                    parent_for_result,
                    context,
                )
                .await
            };
            Some(completion)
        },
    );
    true
}

fn resolve_rerun_workspace(app: &App, selected: Option<String>) -> Result<String, String> {
    if let Some(workspace_id) = selected.filter(|workspace_id| !workspace_id.trim().is_empty()) {
        return Ok(workspace_id);
    }
    if let Some(workspace_id) = app
        .session_state
        .session
        .as_ref()
        .and_then(|session| session.workspace_id.clone())
        .filter(|workspace_id| !workspace_id.trim().is_empty())
    {
        return Ok(workspace_id);
    }
    if let Some(workspace_id) = app
        .project_tabs
        .active()
        .and_then(|tab| tab.workspace_id.clone())
        .filter(|workspace_id| !workspace_id.trim().is_empty())
    {
        return Ok(workspace_id);
    }
    Err("The selected run's workspace could not be determined; open its project workspace before rerunning.".to_string())
}

fn selected_workspace_context(
    app: &App,
    workspace_id: &str,
) -> Result<ProjectExecutionContext, String> {
    if let Some(active) = app.project_tabs.active() {
        if active.workspace_id.as_deref() == Some(workspace_id) {
            if let Ok(context) = ProjectExecutionContext::from_tab(active) {
                if context
                    .project_id
                    .as_deref()
                    .is_some_and(|project_id| !project_id.trim().is_empty())
                {
                    return Ok(context);
                }
                return Err(
                    "The selected run's workspace has no project binding; reopen its project before rerunning."
                        .to_string(),
                );
            }
        }
    }
    let mut matching = Vec::new();
    for tab in app.project_tabs.ordered() {
        if tab.workspace_id.as_deref() != Some(workspace_id) {
            continue;
        }
        if let Ok(context) = ProjectExecutionContext::from_tab(tab) {
            if context
                .project_id
                .as_deref()
                .is_some_and(|project_id| !project_id.trim().is_empty())
            {
                matching.push(context);
            }
        }
    }
    match matching.len() {
        0 => Err(
            "The selected run's project workspace is not open; open its project before rerunning."
                .to_string(),
        ),
        1 => Ok(matching.remove(0)),
        _ => Err(
            "The selected run's workspace matches multiple project tabs; close one before rerunning."
                .to_string(),
        ),
    }
}

enum RerunReply {
    Accepted(String),
    Refused(String),
    Uncertain(String),
}

async fn request_run_rerun(
    core_client: Arc<dyn CoreClient>,
    workspace_id: String,
    parent_run_id: String,
    session_id: String,
) -> RerunReply {
    let request = codegg::core::new_request(
        format!("run-rerun-{}", uuid::Uuid::new_v4()),
        CoreRequest::RunRerun {
            workspace_id,
            parent_run_id,
            session_id: Some(session_id),
        },
    );
    match core_client.request(request).await {
        Ok(CoreResponse::RunRerunAccepted { child_job_id, .. }) => {
            RerunReply::Accepted(child_job_id)
        }
        Ok(CoreResponse::Error { code, message }) => {
            let detail = format!("{code}: {message}");
            if code == "authorization_denied" || code.starts_with("ineligible_") {
                RerunReply::Refused(detail)
            } else {
                RerunReply::Uncertain(detail)
            }
        }
        Ok(other) => RerunReply::Uncertain(format!("unexpected rerun response: {other:?}")),
        Err(error) => RerunReply::Uncertain(format!("rerun request failed: {error}")),
    }
}

async fn create_locator_and_rerun(
    core_client: Arc<dyn CoreClient>,
    workspace_id: String,
    parent_run_id: String,
    parent_for_result: String,
    context: ProjectExecutionContext,
) -> TuiCommand {
    let create_request = codegg::core::new_request(
        format!("run-rerun-locator-{}", uuid::Uuid::new_v4()),
        CoreRequest::SessionCreate {
            directory: context.workspace_root.to_string_lossy().into_owned(),
            title: None,
            project_id: context.project_id.clone(),
            workspace_id: Some(workspace_id.clone()),
            origin: SessionOrigin::Action,
        },
    );
    let locator_id = match core_client.request(create_request).await {
        Ok(CoreResponse::Session { session }) if !session.id.trim().is_empty() => session.id,
        Ok(CoreResponse::Session { .. }) => {
            return TuiCommand::RunRerunFinished {
                parent_run_id: parent_for_result,
                child_job_id: None,
                error: Some(format!(
                    "An action session may remain for workspace {workspace_id}; rerun was not started"
                )),
                clear_in_flight: false,
            };
        }
        Ok(CoreResponse::Error { code, message }) => {
            let definite_no_row = matches!(
                code.as_str(),
                "authorization_denied" | "missing_pool" | "project_context_required"
            );
            let (error, clear_in_flight) = if definite_no_row {
                (
                    format!("Session creation refused: {code}: {message}; rerun was not started"),
                    true,
                )
            } else {
                (
                    format!(
                        "Action session creation failed ({code}: {message}); an action session may remain for workspace {workspace_id}; rerun was not started"
                    ),
                    false,
                )
            };
            return TuiCommand::RunRerunFinished {
                parent_run_id: parent_for_result,
                child_job_id: None,
                error: Some(error),
                clear_in_flight,
            };
        }
        Ok(other) => {
            return TuiCommand::RunRerunFinished {
                parent_run_id: parent_for_result,
                child_job_id: None,
                error: Some(format!(
                    "Unexpected response while creating the rerun action session; an action session may remain for workspace {workspace_id}; rerun was not started: {other:?}"
                )),
                clear_in_flight: false,
            };
        }
        Err(error) => {
            return TuiCommand::RunRerunFinished {
                parent_run_id: parent_for_result,
                child_job_id: None,
                error: Some(format!(
                    "Action session creation request failed: {error}; an action session may remain for workspace {workspace_id}; rerun was not started"
                )),
                clear_in_flight: false,
            };
        }
    };

    match request_run_rerun(
        core_client,
        workspace_id.clone(),
        parent_run_id,
        locator_id.clone(),
    )
    .await
    {
        RerunReply::Accepted(child_job_id) => TuiCommand::RunRerunFinished {
            parent_run_id: parent_for_result,
            child_job_id: Some(child_job_id),
            error: None,
            clear_in_flight: true,
        },
        RerunReply::Refused(detail) => TuiCommand::RunRerunFinished {
            parent_run_id: parent_for_result,
            child_job_id: None,
            error: Some(format!(
                "Rerun refused: {detail}. Retained action session {locator_id} remains for workspace {workspace_id}."
            )),
            clear_in_flight: true,
        },
        RerunReply::Uncertain(detail) => TuiCommand::RunRerunFinished {
            parent_run_id: parent_for_result,
            child_job_id: None,
            error: Some(format!(
                "Rerun outcome is uncertain; retry is blocked to avoid a duplicate: {detail}. Retained action session {locator_id} remains for workspace {workspace_id}."
            )),
            clear_in_flight: false,
        },
    }
}

pub(crate) fn apply_run_rerun_finished(
    app: &mut App,
    parent_run_id: String,
    child_job_id: Option<String>,
    error: Option<String>,
    clear_in_flight: bool,
) {
    if clear_in_flight {
        app.dialog_state.run_rerun_in_flight.remove(&parent_run_id);
    }
    if let Some(error) = error {
        app.messages_state.toasts.error(&error);
    } else if let Some(child_job_id) = child_job_id {
        app.messages_state.toasts.info(&format!(
            "Rerun accepted for {parent_run_id}; child job {child_job_id} queued"
        ));
    }
}

fn report_run_error(app: &mut App, error: String) {
    app.messages_state.toasts.error(&error);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::component::DialogType;
    use crate::runtime::command_dispatch::dispatch_tui_command;
    use codegg::core::CoreClient;
    use codegg::error::AppError;
    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    #[derive(Clone)]
    enum Reply {
        Response(CoreResponse),
        Failure(String),
    }

    struct ScriptedClient {
        requests: Mutex<Vec<CoreRequest>>,
        replies: Mutex<VecDeque<Reply>>,
    }

    impl ScriptedClient {
        fn new(replies: Vec<Reply>) -> Arc<Self> {
            Arc::new(Self {
                requests: Mutex::new(Vec::new()),
                replies: Mutex::new(replies.into()),
            })
        }

        fn requests(&self) -> Vec<CoreRequest> {
            self.requests
                .lock()
                .expect("scripted client is not poisoned")
                .clone()
        }
    }

    #[async_trait::async_trait]
    impl CoreClient for ScriptedClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            self.requests
                .lock()
                .expect("scripted client is not poisoned")
                .push(request.payload);
            let reply = self
                .replies
                .lock()
                .expect("scripted client is not poisoned")
                .pop_front()
                .expect("scripted client received an unexpected request");
            match reply {
                Reply::Response(response) => Ok(response),
                Reply::Failure(message) => Err(AppError::Other(anyhow::anyhow!(message))),
            }
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            mpsc::channel(1).1
        }
    }

    struct NeverCompletes;

    #[async_trait::async_trait]
    impl CoreClient for NeverCompletes {
        async fn request(
            &self,
            _request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            std::future::pending::<Result<CoreResponse, AppError>>().await
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            mpsc::channel(1).1
        }
    }

    fn history_summary(
        kind: &str,
        workspace_id: Option<&str>,
        run_id: &str,
    ) -> codegg::protocol::dto::RunSummaryDto {
        codegg::protocol::dto::RunSummaryDto {
            run_id: run_id.to_string(),
            kind: kind.to_string(),
            status: "completed".to_string(),
            started_at_ms: 0,
            completed_at_ms: Some(1),
            command: "cargo test".to_string(),
            workspace_id: workspace_id.map(str::to_string),
        }
    }

    fn app_with_workspace(workspace_id: &str, project_id: &str) -> App {
        let mut app = App::new_for_testing("/tmp".into());
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active project tab");
        tab.project_id = Some(project_id.to_string());
        tab.workspace_id = Some(workspace_id.to_string());
        tab.workspace_root = Some(std::path::PathBuf::from("/tmp/rerun-workspace"));
        tab.session_id = None;
        app
    }

    fn bind_session(app: &mut App, session_id: &str, workspace_id: Option<&str>) {
        app.session_state.session = Some(codegg::session::Session {
            id: session_id.to_string(),
            project_id: "project-history".to_string(),
            workspace_id: workspace_id.map(str::to_string),
            ..Default::default()
        });
    }

    fn test_channel(app: &mut App) -> mpsc::Receiver<TuiCommand> {
        let (tx, rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        rx
    }

    async fn next_completion(rx: &mut mpsc::Receiver<TuiCommand>) -> TuiCommand {
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("completion arrives within the timeout")
            .expect("TUI command channel remains open")
    }

    fn rerun_fields(completion: &TuiCommand) -> (&str, Option<&str>, Option<&str>, bool) {
        match completion {
            TuiCommand::RunRerunFinished {
                parent_run_id,
                child_job_id,
                error,
                clear_in_flight,
            } => (
                parent_run_id.as_str(),
                child_job_id.as_deref(),
                error.as_deref(),
                *clear_in_flight,
            ),
            other => panic!("expected RunRerunFinished, got {other:?}"),
        }
    }

    fn created_session(id: &str, workspace_id: &str) -> CoreResponse {
        CoreResponse::Session {
            session: codegg::protocol::dto::Session {
                id: id.to_string(),
                directory: "/tmp/rerun-workspace".to_string(),
                project_id: "project-history".to_string(),
                workspace_id: Some(workspace_id.to_string()),
                ..Default::default()
            },
        }
    }

    fn accepted_rerun(workspace_id: &str, parent_run_id: &str, child_job_id: &str) -> CoreResponse {
        CoreResponse::RunRerunAccepted {
            workspace_id: workspace_id.to_string(),
            parent_run_id: parent_run_id.to_string(),
            child_job_id: child_job_id.to_string(),
        }
    }

    #[test]
    fn history_response_filters_non_test_runs() {
        let runs = vec![
            history_summary("test", Some("workspace-history"), "run-a"),
            history_summary("build", Some("workspace-history"), "run-b"),
        ];
        let filtered =
            validate_test_run_history_response("workspace-history", "workspace-history", runs)
                .unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].run_id, "run-a");
    }

    #[test]
    fn history_response_rejects_different_workspace_identity() {
        assert!(validate_test_run_history_response(
            "workspace-history",
            "workspace-other",
            Vec::new(),
        )
        .is_err());
        assert!(validate_test_run_history_response(
            "workspace-history",
            "workspace-history",
            vec![history_summary("test", Some("workspace-other"), "run-a")],
        )
        .is_err());
    }

    #[tokio::test]
    async fn history_completion_mounts_workspace_scoped_selector() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![Reply::Response(CoreResponse::RunList {
            workspace_id: "workspace-history".to_string(),
            runs: vec![
                history_summary("test", None, "run-a"),
                history_summary("build", Some("workspace-history"), "run-build"),
            ],
        })]);
        app.set_core_client(client.clone());

        start_test_run_history(&mut app);
        let completion = next_completion(&mut rx).await;
        let (request_id, route, loaded) = match completion {
            TuiCommand::TestRunHistoryLoaded {
                request_id,
                route,
                runs,
            } => (request_id, route, runs.expect("history response validates")),
            other => panic!("expected TestRunHistoryLoaded, got {other:?}"),
        };
        assert_eq!(request_id, 1);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].run_id, "run-a");
        let requests = client.requests();
        assert_eq!(requests.len(), 1);
        match &requests[0] {
            CoreRequest::RunList {
                workspace_id,
                query,
            } => {
                assert_eq!(workspace_id, "workspace-history");
                assert_eq!(query.kinds, vec!["test".to_string()]);
                assert_eq!(query.limit, TEST_RUN_HISTORY_LIMIT);
            }
            other => panic!("expected RunList, got {other:?}"),
        }
        dispatch_tui_command(
            &mut app,
            TuiCommand::TestRunHistoryLoaded {
                request_id,
                route,
                runs: Ok(loaded),
            },
        )
        .await;
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            DialogType::TestRunHistory
        );
        assert_eq!(app.ui_state.dialog, crate::app::Dialog::TestRunHistory);
        assert!(!app.dialog_state.test_run_history_request.is_loading());
    }

    #[tokio::test]
    async fn history_load_times_out_with_visible_error() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        app.set_core_client(Arc::new(NeverCompletes));

        start_test_run_history(&mut app);
        let completion =
            tokio::time::timeout(std::time::Duration::from_secs(5), next_completion(&mut rx))
                .await
                .expect("history timeout completes");
        match completion {
            TuiCommand::TestRunHistoryLoaded { runs, .. } => {
                let error = runs.expect_err("timed-out history load is an error");
                assert!(
                    error.contains("timed out after 3 seconds"),
                    "unexpected timeout error: {error}"
                );
            }
            other => panic!("expected TestRunHistoryLoaded, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn history_load_coalesces_duplicate_request() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![Reply::Response(CoreResponse::RunList {
            workspace_id: "workspace-history".to_string(),
            runs: Vec::new(),
        })]);
        app.set_core_client(client.clone());

        start_test_run_history(&mut app);
        assert!(app.dialog_state.test_run_history_request.is_loading());
        start_test_run_history(&mut app);
        let completion = next_completion(&mut rx).await;
        assert!(matches!(
            completion,
            TuiCommand::TestRunHistoryLoaded { .. }
        ));
        tokio::task::yield_now().await;
        assert_eq!(
            client.requests().len(),
            1,
            "a duplicate request while loading issues no second RunList"
        );
    }

    #[tokio::test]
    async fn history_completion_drops_when_active_view_changed() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![Reply::Response(CoreResponse::RunList {
            workspace_id: "workspace-history".to_string(),
            runs: vec![history_summary("test", None, "run-a")],
        })]);
        app.set_core_client(client);
        start_test_run_history(&mut app);
        let completion = next_completion(&mut rx).await;
        app.project_tabs
            .active_mut()
            .expect("active tab")
            .workspace_id = Some("workspace-other".to_string());

        dispatch_tui_command(&mut app, completion).await;

        assert_eq!(app.ui_state.dialog, crate::app::Dialog::None);
        let stale_message = app
            .messages_state
            .toasts
            .history()
            .next()
            .expect("stale completion reports a toast")
            .message
            .clone();
        assert!(
            stale_message.contains("active view changed"),
            "unexpected stale error: {stale_message}"
        );
        assert!(!app.dialog_state.test_run_history_request.is_loading());
    }

    #[tokio::test]
    async fn same_workspace_session_is_reused_for_selected_history_workspace() {
        let mut app = app_with_workspace("workspace-other", "project-other");
        bind_session(&mut app, "session-same", Some("workspace-history"));
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![Reply::Response(accepted_rerun(
            "workspace-history",
            "run-1",
            "job-1",
        ))]);
        app.set_core_client(client.clone());

        assert!(start_run_rerun(
            &mut app,
            "run-1".to_string(),
            Some("workspace-history".to_string()),
        ));
        let completion = next_completion(&mut rx).await;
        let (parent, child, error, clear) = rerun_fields(&completion);
        assert_eq!(parent, "run-1");
        assert_eq!(child, Some("job-1"));
        assert!(error.is_none());
        assert!(clear);
        let requests = client.requests();
        assert_eq!(requests.len(), 1);
        match &requests[0] {
            CoreRequest::RunRerun {
                workspace_id,
                parent_run_id,
                session_id,
            } => {
                assert_eq!(workspace_id, "workspace-history");
                assert_eq!(parent_run_id, "run-1");
                assert_eq!(session_id.as_deref(), Some("session-same"));
            }
            other => panic!("expected RunRerun, got {other:?}"),
        }
        assert!(!requests
            .iter()
            .any(|request| matches!(request, CoreRequest::SessionCreate { .. })));

        dispatch_tui_command(&mut app, completion).await;
        assert!(!app.dialog_state.run_rerun_in_flight.contains("run-1"));
    }

    #[tokio::test]
    async fn mismatched_bound_session_creates_action_locator_in_selected_workspace() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        bind_session(&mut app, "session-other", Some("workspace-other"));
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![
            Reply::Response(created_session("action-locator-1", "workspace-history")),
            Reply::Response(accepted_rerun("workspace-history", "run-1", "job-2")),
        ]);
        app.set_core_client(client.clone());

        assert!(start_run_rerun(
            &mut app,
            "run-1".to_string(),
            Some("workspace-history".to_string()),
        ));
        assert!(
            app.dialog_state.run_rerun_in_flight.contains("run-1"),
            "the in-flight marker is reserved before SessionCreate"
        );
        let completion = next_completion(&mut rx).await;
        let (_, child, error, clear) = rerun_fields(&completion);
        assert_eq!(child, Some("job-2"));
        assert!(error.is_none());
        assert!(clear);

        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        match &requests[0] {
            CoreRequest::SessionCreate {
                directory,
                project_id,
                workspace_id,
                origin,
                ..
            } => {
                assert_eq!(directory, "/tmp/rerun-workspace");
                assert_eq!(project_id.as_deref(), Some("project-history"));
                assert_eq!(workspace_id.as_deref(), Some("workspace-history"));
                assert_eq!(*origin, SessionOrigin::Action);
            }
            other => panic!("expected SessionCreate, got {other:?}"),
        }
        match &requests[1] {
            CoreRequest::RunRerun {
                workspace_id,
                parent_run_id,
                session_id,
            } => {
                assert_eq!(workspace_id, "workspace-history");
                assert_eq!(parent_run_id, "run-1");
                assert_eq!(session_id.as_deref(), Some("action-locator-1"));
            }
            other => panic!("expected RunRerun, got {other:?}"),
        }
        assert!(
            !requests.iter().any(|request| matches!(
                request,
                CoreRequest::RunRerun {
                    session_id: None,
                    ..
                }
            )),
            "the TUI never sends a sessionless RunRerun"
        );

        dispatch_tui_command(&mut app, completion).await;
        assert!(!app.dialog_state.run_rerun_in_flight.contains("run-1"));
    }

    #[tokio::test]
    async fn session_create_denial_stops_before_rerun_and_coalesces_parent() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![Reply::Response(CoreResponse::Error {
            code: "authorization_denied".to_string(),
            message: "session create denied".to_string(),
        })]);
        app.set_core_client(client.clone());

        assert!(start_run_rerun(
            &mut app,
            "run-1".to_string(),
            Some("workspace-history".to_string()),
        ));
        assert!(
            !start_run_rerun(
                &mut app,
                "run-1".to_string(),
                Some("workspace-history".to_string()),
            ),
            "a concurrent request for the same parent coalesces"
        );
        let completion = next_completion(&mut rx).await;
        let (_, child, error, clear) = rerun_fields(&completion);
        assert!(child.is_none());
        assert!(clear);
        let error = error.expect("creation denial reports an error");
        assert!(error.contains("Session creation refused"), "got {error}");
        assert!(error.contains("rerun was not started"), "got {error}");
        let requests = client.requests();
        assert_eq!(requests.len(), 1);
        assert!(matches!(requests[0], CoreRequest::SessionCreate { .. }));
    }

    #[tokio::test]
    async fn rerun_denial_after_action_create_reports_retained_locator_without_retry() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![
            Reply::Response(created_session("action-retained", "workspace-history")),
            Reply::Response(CoreResponse::Error {
                code: "authorization_denied".to_string(),
                message: "rerun denied".to_string(),
            }),
        ]);
        app.set_core_client(client.clone());

        assert!(start_run_rerun(
            &mut app,
            "run-1".to_string(),
            Some("workspace-history".to_string()),
        ));
        let completion = next_completion(&mut rx).await;
        let (_, child, error, clear) = rerun_fields(&completion);
        assert!(child.is_none());
        assert!(clear);
        let error = error.expect("rerun denial reports an error");
        assert!(error.contains("Rerun refused"), "got {error}");
        assert!(
            error.contains(
                "Retained action session action-retained remains for workspace workspace-history"
            ),
            "got {error}"
        );
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        assert!(matches!(requests[0], CoreRequest::SessionCreate { .. }));
        match &requests[1] {
            CoreRequest::RunRerun { session_id, .. } => {
                assert_eq!(session_id.as_deref(), Some("action-retained"));
            }
            other => panic!("expected RunRerun, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn action_create_persist_then_error_reports_uncertain_residue() {
        let replies = [
            Reply::Response(CoreResponse::Error {
                code: "session_asset_refresh_failed".to_string(),
                message: "refresh failed after persistence".to_string(),
            }),
            Reply::Failure("connection lost after send".to_string()),
        ];
        for reply in replies {
            let mut app = app_with_workspace("workspace-history", "project-history");
            let mut rx = test_channel(&mut app);
            let client = ScriptedClient::new(vec![reply]);
            app.set_core_client(client.clone());

            assert!(start_run_rerun(
                &mut app,
                "run-1".to_string(),
                Some("workspace-history".to_string()),
            ));
            let completion = next_completion(&mut rx).await;
            let (_, child, error, clear) = rerun_fields(&completion);
            assert!(child.is_none());
            assert!(!clear, "uncertain create keeps the in-flight marker");
            let error = error.expect("uncertain create reports an error");
            assert!(
                error.contains("an action session may remain for workspace workspace-history"),
                "got {error}"
            );
            assert!(app.dialog_state.run_rerun_in_flight.contains("run-1"));
            assert!(
                !start_run_rerun(
                    &mut app,
                    "run-1".to_string(),
                    Some("workspace-history".to_string()),
                ),
                "an uncertain create is not automatically replayed"
            );
            assert_eq!(client.requests().len(), 1);
        }
    }

    #[tokio::test]
    async fn uncertain_rerun_keeps_marker_and_reports_retained_locator() {
        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![
            Reply::Response(created_session("action-locator-2", "workspace-history")),
            Reply::Response(CoreResponse::Error {
                code: "scheduler_unavailable".to_string(),
                message: "submission unavailable".to_string(),
            }),
        ]);
        app.set_core_client(client.clone());

        assert!(start_run_rerun(
            &mut app,
            "run-1".to_string(),
            Some("workspace-history".to_string()),
        ));
        let completion = next_completion(&mut rx).await;
        let (_, child, error, clear) = rerun_fields(&completion);
        assert!(child.is_none());
        assert!(!clear);
        let error = error.expect("uncertain rerun reports an error");
        assert!(error.contains("Rerun outcome is uncertain"), "got {error}");
        assert!(
            error.contains(
                "Retained action session action-locator-2 remains for workspace workspace-history"
            ),
            "got {error}"
        );
        assert!(app.dialog_state.run_rerun_in_flight.contains("run-1"));
        assert!(
            !start_run_rerun(
                &mut app,
                "run-1".to_string(),
                Some("workspace-history".to_string()),
            ),
            "an uncertain rerun is not automatically replayed"
        );
        assert_eq!(client.requests().len(), 2);
    }

    #[tokio::test]
    async fn test_history_command_loads_and_rejects_extra_arguments() {
        use crate::command::BuiltinSlashAction;

        let mut app = app_with_workspace("workspace-history", "project-history");
        let mut rx = test_channel(&mut app);
        let client = ScriptedClient::new(vec![Reply::Response(CoreResponse::RunList {
            workspace_id: "workspace-history".to_string(),
            runs: Vec::new(),
        })]);
        app.set_core_client(client.clone());
        app.dispatch_builtin_command(BuiltinSlashAction::Test, Some("history"));
        let completion = next_completion(&mut rx).await;
        assert!(matches!(
            completion,
            TuiCommand::TestRunHistoryLoaded { .. }
        ));
        assert_eq!(client.requests().len(), 1);

        let mut invalid = app_with_workspace("workspace-history", "project-history");
        invalid.dispatch_builtin_command(BuiltinSlashAction::Test, Some("history extra"));
        assert!(!invalid.dialog_state.test_run_history_request.is_loading());
        let usage = invalid
            .messages_state
            .toasts
            .history()
            .next()
            .expect("extra arguments show usage")
            .message
            .clone();
        assert!(usage.contains("Usage: /test history"), "got {usage}");
    }
}
