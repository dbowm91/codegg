//! Deferred TUI actions that require a session.

use crate::app::state::UiRouteToken;
use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_scoped_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};

pub(crate) const MAX_DEFERRED_ACTIONS: usize = 8;

/// Session-scoped TUI actions that may be held until an initial session exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeferredAction {
    OpenConnectionSelection,
    OpenGoalPanel,
    OpenControlPanel,
    OpenQueue,
    ConsolidateMemory,
    ListTasksLegacy,
    ScheduleTask {
        interval_secs: u64,
        message: String,
    },
    SpawnSubagent {
        agent_name: String,
        prompt: String,
    },
    StopTurn,
    CompactSession,
    ApplyChangeReview {
        generation: u64,
    },
    ControlCommand(String),
    PromoteShellOutput {
        id: u64,
        mode: String,
        question: Option<String>,
    },
    AskShellQuestion {
        id: u64,
        run_id: String,
        question: String,
    },
}

/// Why a deferred action could not arm its SessionCreate request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionCreateRefusal {
    CoreClientUnavailable,
    ProjectContextUnavailable(String),
    CommandChannelUnavailable,
}

impl SessionCreateRefusal {
    fn message(&self) -> String {
        match self {
            Self::CoreClientUnavailable => {
                "Core client unavailable; cannot start the requested action".to_string()
            }
            Self::ProjectContextUnavailable(reason) => {
                format!("Cannot resolve the selected project context: {reason}")
            }
            Self::CommandChannelUnavailable => {
                "TUI command channel unavailable; cannot start the requested action".to_string()
            }
        }
    }
}

/// Run a session-scoped action now or enqueue it behind one coalesced create.
pub(crate) fn with_session(app: &mut App, action: DeferredAction) -> bool {
    if has_bound_session(app) {
        run_deferred_action(app, action);
        return true;
    }
    if app.is_ws_attach_transport() {
        app.messages_state
            .toasts
            .error("The attached session is not bound to the selected project and workspace");
        return false;
    }

    if app.pending_session_actions.len() >= MAX_DEFERRED_ACTIONS {
        app.messages_state.toasts.error(&format!(
            "Deferred-action queue is full (maximum {MAX_DEFERRED_ACTIONS} actions)"
        ));
        return false;
    }

    app.pending_session_actions.push_back(action);
    if !app.session_seam_create_started {
        start_pending_session_create(app);
    }
    app.session_seam_create_started
}

/// Start the one registered SessionCreate task for the queued actions.
pub(crate) fn start_pending_session_create(app: &mut App) {
    if app.session_seam_create_started || app.pending_session_actions.is_empty() {
        return;
    }
    if app
        .dialog_state
        .workspace_composer_target_intent
        .as_ref()
        .is_some_and(|pending| {
            matches!(
                pending.intent,
                crate::app::state::workspace_view::PendingComposerTargetIntent::SessionCreate
            )
        })
    {
        return;
    }

    let Some(core_client) = app.core_client.clone() else {
        refuse_pending_actions(app, SessionCreateRefusal::CoreClientUnavailable);
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        refuse_pending_actions(app, SessionCreateRefusal::CommandChannelUnavailable);
        return;
    };
    let (context, tab_id) =
        match crate::commands::workspace_dashboard::begin_composer_target_resolution(app) {
            crate::commands::workspace_dashboard::ComposerTargetStart::Ready {
                context,
                tab_id,
            } => (context, tab_id),
            crate::commands::workspace_dashboard::ComposerTargetStart::Pending(request_id) => {
                let stored = crate::commands::workspace_dashboard::defer_composer_target_intent(
                    app,
                    request_id,
                    crate::app::state::workspace_view::PendingComposerTargetIntent::SessionCreate,
                );
                if !stored {
                    crate::commands::workspace_dashboard::cancel_composer_target_request(
                        app, request_id,
                    );
                    refuse_pending_actions(
                        app,
                        SessionCreateRefusal::ProjectContextUnavailable(
                            "Could not retain the pending project action".to_string(),
                        ),
                    );
                }
                return;
            }
            crate::commands::workspace_dashboard::ComposerTargetStart::Refused(refusal) => {
                refuse_pending_actions(
                    app,
                    SessionCreateRefusal::ProjectContextUnavailable(refusal.to_string()),
                );
                return;
            }
        };
    let live_context = crate::commands::workspace_dashboard::composer_execution_context(app);
    let live_tab_id = crate::commands::workspace_dashboard::composer_tab_id(app);
    if live_context.as_ref() != Ok(&context)
        || live_tab_id.as_ref() != Some(&tab_id)
        || app.active_tab_id().as_ref() != Some(&tab_id)
    {
        refuse_pending_actions(
            app,
            SessionCreateRefusal::ProjectContextUnavailable(
                "The selected project context changed before the action could start".to_string(),
            ),
        );
        return;
    }
    if has_bound_session(app) {
        while let Some(action) = app.pending_session_actions.pop_front() {
            run_deferred_action(app, action);
        }
        return;
    }
    if app.is_ws_attach_transport() || context.session_id.is_some() {
        refuse_pending_actions(
            app,
            SessionCreateRefusal::ProjectContextUnavailable(
                "The selected context already names a session that is not bound here".to_string(),
            ),
        );
        return;
    }

    let request_id = app.session_seam_create_request.begin();
    let route = UiRouteToken::new(
        Some(tab_id.clone()),
        context.project_id.clone(),
        context.workspace_id.clone(),
        context.session_id.clone(),
        app.view_switch.active_view_epoch,
        app.routing_registry.reconnect_epoch,
        request_id,
    );
    let scope_tab_id = Some(tab_id.as_str().to_string());
    let scope_epoch = Some(route.active_view_epoch);
    app.session_seam_create_route = Some(route.clone());
    app.session_seam_create_context = Some(context.clone());
    app.session_seam_create_started = true;

    let task_id = spawn_scoped_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "deferred_session_create",
        scope_tab_id,
        None,
        scope_epoch,
        async move {
            let request = codegg::core::new_request(
                format!(
                    "session-create-deferred-{request_id}-{}",
                    uuid::Uuid::new_v4()
                ),
                CoreRequest::SessionCreate {
                    directory: context.workspace_root.to_string_lossy().into_owned(),
                    title: None,
                    project_id: context.project_id.clone(),
                    workspace_id: context.workspace_id.clone(),
                    origin: codegg::protocol::core::SessionOrigin::Action,
                },
            );

            let (session, error) = match core_client.request(request).await {
                Ok(CoreResponse::Session { session }) => (Some(session), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{code}: {message}")))
                }
                Ok(_) => (
                    None,
                    Some("Unexpected response while creating the requested session".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::SessionSeamCreated {
                request_id,
                session,
                error,
            })
        },
    );

    if task_id.is_none() {
        let error = "TUI command channel unavailable; cannot start the requested action";
        let _ = app
            .session_seam_create_request
            .fail(request_id, error.to_string());
        clear_pending_state(app);
        app.messages_state.toasts.error(error);
    }
}

/// Apply a SessionCreate completion, bind it to the captured workspace, then drain in order.
pub(crate) fn apply_pending_session_create(
    app: &mut App,
    request_id: u64,
    session: Option<codegg::protocol::dto::Session>,
    error: Option<String>,
) {
    if !app.session_seam_create_request.is_current(request_id)
        || app.session_seam_create_request.is_cancelled()
    {
        return;
    }

    let (Some(route), Some(context)) = (
        app.session_seam_create_route.clone(),
        app.session_seam_create_context.clone(),
    ) else {
        fail_current_create(
            app,
            request_id,
            "Deferred action lost its captured project route".to_string(),
        );
        return;
    };
    let Some(check) = current_route_check(app) else {
        fail_current_create(
            app,
            request_id,
            "Cannot resolve the active project context for the deferred action".to_string(),
        );
        return;
    };
    if !route.matches(&check)
        || route.tab_id != check.tab_id
        || route.project_id != check.project_id
        || route.workspace_id != check.workspace_id
        || route.session_id != check.session_id
        || has_bound_session(app)
    {
        fail_current_create(
            app,
            request_id,
            "Active project changed before the requested action could run".to_string(),
        );
        return;
    }

    if let Some(error) = error {
        fail_current_create(app, request_id, error);
        return;
    }
    let Some(session) = session else {
        fail_current_create(
            app,
            request_id,
            "SessionCreate returned no session".to_string(),
        );
        return;
    };
    if session.id.trim().is_empty() {
        fail_current_create(
            app,
            request_id,
            "SessionCreate returned an empty session identifier".to_string(),
        );
        return;
    }
    let session_project_id =
        (!session.project_id.is_empty()).then_some(session.project_id.as_str());
    if context.session_id.is_some()
        || context.project_id.as_deref() != session_project_id
        || context.workspace_id.as_deref() != session.workspace_id.as_deref()
    {
        fail_current_create(
            app,
            request_id,
            "SessionCreate returned a session outside the captured workspace".to_string(),
        );
        return;
    }

    let mut session = match codegg::protocol_conversions::dto_to_session(session) {
        Ok(session) => session,
        Err(error) => {
            fail_current_create(app, request_id, error.to_string());
            return;
        }
    };
    if !app.session_seam_create_request.finish(request_id) {
        return;
    }

    let workspace_root = context.workspace_root;
    session.directory = workspace_root.to_string_lossy().into_owned();
    clear_pending_state(app);
    app.set_session_with_workspace_root(session, Some(workspace_root));

    while let Some(action) = app.pending_session_actions.pop_front() {
        run_deferred_action(app, action);
    }
}

pub(crate) fn fail_pending_target_resolution(app: &mut App, error: String) {
    app.pending_session_actions.clear();
    clear_pending_state(app);
    app.messages_state.toasts.error(&error);
}

fn current_route_check(app: &App) -> Option<crate::app::state::RouteCheck> {
    let context = crate::commands::workspace_dashboard::composer_execution_context(app).ok()?;
    let tab_id = crate::commands::workspace_dashboard::composer_tab_id(app);
    Some(app.routing_registry.check_for(
        tab_id.as_ref(),
        context.project_id.as_deref(),
        context.workspace_id.as_deref(),
        context.session_id.as_deref(),
        app.view_switch.active_view_epoch,
    ))
}

fn has_bound_session(app: &App) -> bool {
    let (Ok(context), Some(tab_id)) = (
        crate::commands::workspace_dashboard::composer_execution_context(app),
        crate::commands::workspace_dashboard::composer_tab_id(app),
    ) else {
        return false;
    };
    if app.active_tab_id().as_ref() != Some(&tab_id) {
        return false;
    }
    let Some(tab) = app.project_tabs.get(&tab_id) else {
        return false;
    };
    let Some(session) = app
        .session_state
        .session
        .as_ref()
        .filter(|session| !session.id.trim().is_empty())
    else {
        return false;
    };
    let session_project_id =
        (!session.project_id.is_empty()).then_some(session.project_id.as_str());
    tab.project_id == context.project_id
        && tab.workspace_id == context.workspace_id
        && tab.session_id == context.session_id
        && context.session_id.as_deref() == Some(session.id.as_str())
        && tab.session_id.as_deref() == Some(session.id.as_str())
        && context.project_id.as_deref() == session_project_id
        && context.workspace_id.as_deref() == session.workspace_id.as_deref()
}

fn run_deferred_action(app: &mut App, action: DeferredAction) {
    match action {
        DeferredAction::OpenConnectionSelection => app.open_connection_selection_dialog(),
        DeferredAction::OpenGoalPanel => {
            if let Some(session_id) = app
                .session_state
                .session
                .as_ref()
                .map(|session| session.id.clone())
                .filter(|session_id| !session_id.is_empty())
            {
                crate::commands::goals::start_goal_show(app, session_id, true);
            } else {
                app.messages_state
                    .toasts
                    .error("Cannot open the goal panel because its project context changed");
            }
        }
        DeferredAction::OpenControlPanel => {
            if has_bound_session(app) {
                crate::commands::control::dispatch_control_command(app, "");
            } else {
                app.messages_state
                    .toasts
                    .error("Cannot open the control panel because its project context changed");
            }
        }
        DeferredAction::OpenQueue => crate::commands::queue::open_queue_box(app),
        DeferredAction::ConsolidateMemory => {
            crate::commands::memory::start_memory_consolidate(app);
        }
        DeferredAction::ListTasksLegacy => crate::commands::tasks::start_list_tasks(app),
        DeferredAction::ScheduleTask {
            interval_secs,
            message,
        } => {
            crate::commands::tasks::start_task_schedule(app, interval_secs, message);
        }
        DeferredAction::SpawnSubagent { agent_name, prompt } => {
            crate::commands::tasks::handle_spawn_subagent(app, agent_name, prompt);
        }
        DeferredAction::StopTurn => crate::commands::turn_control::stop(app),
        DeferredAction::CompactSession => crate::commands::compaction::handle_compact_session(app),
        DeferredAction::ApplyChangeReview { generation } => {
            if app.change_review_state.is_open() && app.change_review_state.generation == generation
            {
                crate::commands::change_review::accept(app);
            }
        }
        DeferredAction::ControlCommand(args) => {
            crate::commands::control::dispatch_control_command(app, &args);
        }
        DeferredAction::PromoteShellOutput { id, mode, question } => {
            crate::commands::shell::handle_deferred_shell_include(app, id, mode, question);
        }
        DeferredAction::AskShellQuestion {
            id,
            run_id,
            question,
        } => {
            crate::commands::shell::submit_shell_ask(app, id, run_id, question);
        }
    }
}

fn fail_current_create(app: &mut App, request_id: u64, error: String) {
    if app
        .session_seam_create_request
        .fail(request_id, error.clone())
    {
        app.messages_state.toasts.error(&error);
    }
    app.pending_session_actions.clear();
    clear_pending_state(app);
}

fn refuse_pending_actions(app: &mut App, refusal: SessionCreateRefusal) {
    app.pending_session_actions.clear();
    clear_pending_state(app);
    app.messages_state.toasts.error(&refusal.message());
}

fn clear_pending_state(app: &mut App) {
    app.session_seam_create_started = false;
    app.session_seam_create_route = None;
    app.session_seam_create_context = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::ProjectExecutionContext;
    use async_trait::async_trait;
    use codegg::core::CoreClient;
    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::sync::mpsc;

    fn app_with_project_scope() -> App {
        let mut app = App::new_for_testing("/tmp".to_string());
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active project tab");
        tab.project_id = Some("project-1".to_string());
        tab.workspace_id = Some("workspace-1".to_string());
        app
    }

    fn bound_session(id: &str) -> codegg::session::Session {
        codegg::session::Session {
            id: id.into(),
            origin: codegg::session::SessionOrigin::Explicit,
            project_id: String::new(),
            workspace_id: None,
            parent_id: None,
            slug: String::new(),
            directory: String::new(),
            title: String::new(),
            version: String::new(),
            share_url: None,
            summary_additions: None,
            summary_deletions: None,
            summary_files: None,
            summary_diffs: None,
            revert: None,
            permission: None,
            tags: Vec::new(),
            provider_connection_id: None,
            provider_connection_revision: None,
            model_catalog_revision: None,
            selected_model_id: None,
            agent: None,
            model: None,
            time_created: 0,
            time_updated: 0,
            time_compacting: None,
            time_archived: None,
            time_deleted: None,
        }
    }

    fn pending_create(app: &mut App) -> (u64, ProjectExecutionContext) {
        let context = crate::commands::workspace_dashboard::composer_execution_context(app)
            .expect("test app has a project execution context");
        let tab_id = crate::commands::workspace_dashboard::composer_tab_id(app)
            .expect("test app has an active project tab");
        let request_id = app.session_seam_create_request.begin();
        app.session_seam_create_route = Some(UiRouteToken::new(
            Some(tab_id),
            context
                .project_id
                .clone()
                .or_else(|| app.active_project_id().map(str::to_string)),
            context
                .workspace_id
                .clone()
                .or_else(|| app.active_workspace_id().map(str::to_string)),
            app.active_session_id().map(str::to_string),
            app.view_switch.active_view_epoch,
            app.routing_registry.reconnect_epoch,
            request_id,
        ));
        app.session_seam_create_context = Some(context.clone());
        app.session_seam_create_started = true;
        (request_id, context)
    }

    fn created_dto(context: &ProjectExecutionContext) -> codegg::protocol::dto::Session {
        codegg::protocol::dto::Session {
            id: "created-session".to_string(),
            directory: "/untrusted/session/path".to_string(),
            project_id: context.project_id.clone().unwrap_or_default(),
            workspace_id: context.workspace_id.clone(),
            ..Default::default()
        }
    }

    fn last_toast(app: &App) -> String {
        app.messages_state
            .toasts
            .iter()
            .last()
            .map(|toast| toast.message.clone())
            .unwrap_or_default()
    }

    struct CountingClient {
        requests: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl CoreClient for CountingClient {
        async fn request(
            &self,
            _request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            self.requests.fetch_add(1, Ordering::SeqCst);
            Ok(CoreResponse::Error {
                code: "test_refusal".to_string(),
                message: "test daemon failure".to_string(),
            })
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    struct RecordingClient {
        payloads: Arc<std::sync::Mutex<Vec<CoreRequest>>>,
    }

    #[async_trait]
    impl CoreClient for RecordingClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            self.payloads
                .lock()
                .expect("the recording client is not poisoned")
                .push(request.payload);
            Ok(CoreResponse::Error {
                code: "test_refusal".to_string(),
                message: "test daemon failure".to_string(),
            })
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    #[test]
    fn runs_immediately_when_a_session_matches_the_active_tab() {
        let mut app = app_with_project_scope();
        let tab = app.project_tabs.active_mut().unwrap();
        tab.session_id = Some("existing-session".to_string());
        let mut session = bound_session("existing-session");
        session.project_id = "project-1".to_string();
        session.workspace_id = Some("workspace-1".to_string());
        app.session_state.session = Some(session);

        assert!(with_session(
            &mut app,
            DeferredAction::OpenConnectionSelection
        ));

        assert_eq!(
            app.dialog_state
                .connection_selection_dialog
                .as_ref()
                .map(|dialog| dialog.session_id.as_str()),
            Some("existing-session")
        );
        assert_eq!(app.session_seam_create_request.request_id(), 0);
        assert!(app.pending_session_actions.is_empty());
    }

    #[test]
    fn selected_workspace_action_replaces_mismatched_bound_session_with_target_session() {
        let mut app = app_with_project_scope();
        let mut prior = bound_session("session-a");
        prior.project_id = "project-1".to_string();
        prior.workspace_id = Some("workspace-a".to_string());
        app.session_state.session = Some(prior);
        let target = app.project_tabs.active_mut().unwrap();
        target.workspace_id = Some("workspace-b".to_string());
        target.session_id = None;

        let (request_id, context) = pending_create(&mut app);
        assert_eq!(context.workspace_id.as_deref(), Some("workspace-b"));
        assert!(with_session(
            &mut app,
            DeferredAction::OpenConnectionSelection
        ));
        assert_eq!(app.pending_session_actions.len(), 1);

        apply_pending_session_create(&mut app, request_id, Some(created_dto(&context)), None);

        assert!(app.pending_session_actions.is_empty());
        assert!(!app.session_seam_create_started);
        assert_eq!(
            app.session_state
                .session
                .as_ref()
                .map(|session| (session.id.as_str(), session.workspace_id.as_deref())),
            Some(("created-session", Some("workspace-b")))
        );
        assert_eq!(
            app.dialog_state
                .connection_selection_dialog
                .as_ref()
                .map(|dialog| dialog.session_id.as_str()),
            Some("created-session")
        );
    }

    #[test]
    fn stale_route_completion_does_not_run_deferred_action() {
        let mut app = app_with_project_scope();
        let (request_id, context) = pending_create(&mut app);
        assert!(with_session(
            &mut app,
            DeferredAction::OpenConnectionSelection
        ));
        app.project_tabs.active_mut().unwrap().workspace_id = Some("workspace-changed".to_string());

        apply_pending_session_create(&mut app, request_id, Some(created_dto(&context)), None);

        assert!(app.session_state.session.is_none());
        assert!(app.dialog_state.connection_selection_dialog.is_none());
        assert!(app.pending_session_actions.is_empty());
        assert!(last_toast(&app).contains("Active project changed"));
    }

    #[tokio::test]
    async fn two_immediate_actions_share_one_session_create() {
        let mut app = app_with_project_scope();
        let requests = Arc::new(AtomicUsize::new(0));
        app.set_core_client(Arc::new(CountingClient {
            requests: requests.clone(),
        }));
        let (tx, mut rx) = mpsc::channel(2);
        app.tui_cmd_tx = Some(tx);

        assert!(with_session(&mut app, DeferredAction::OpenGoalPanel));
        assert!(with_session(&mut app, DeferredAction::OpenControlPanel));
        assert_eq!(app.pending_session_actions.len(), 2);
        assert_eq!(app.task_registry.active_count(), 1);
        assert!(app.session_seam_create_started);

        assert!(matches!(
            rx.recv().await,
            Some(TuiCommand::SessionSeamCreated { .. })
        ));
        assert_eq!(requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_seam_arms_an_action_origin_create() {
        let mut app = app_with_project_scope();
        let payloads = Arc::new(std::sync::Mutex::new(Vec::new()));
        app.set_core_client(Arc::new(RecordingClient {
            payloads: payloads.clone(),
        }));
        let (tx, mut rx) = mpsc::channel(2);
        app.tui_cmd_tx = Some(tx);

        assert!(with_session(&mut app, DeferredAction::OpenGoalPanel));
        assert!(matches!(
            rx.recv().await,
            Some(TuiCommand::SessionSeamCreated { .. })
        ));

        let payloads = payloads
            .lock()
            .expect("the recording client is not poisoned");
        assert_eq!(payloads.len(), 1, "one action mints one create");
        let CoreRequest::SessionCreate { origin, .. } = &payloads[0] else {
            panic!("the seam must create a session, saw {:?}", payloads[0]);
        };
        assert_eq!(
            *origin,
            codegg::protocol::core::SessionOrigin::Action,
            "an action-minted session stays unlisted until it holds content"
        );
    }

    #[test]
    fn daemon_failure_is_reported_and_clears_the_queue() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let (request_id, _) = pending_create(&mut app);
        app.pending_session_actions
            .push_back(DeferredAction::OpenGoalPanel);

        apply_pending_session_create(
            &mut app,
            request_id,
            None,
            Some("daemon-owned failure detail".to_string()),
        );

        assert_eq!(last_toast(&app), "daemon-owned failure detail");
        assert!(app.pending_session_actions.is_empty());
        assert!(!app.session_seam_create_started);
        assert_eq!(
            app.session_seam_create_request.last_error(),
            Some("daemon-owned failure detail")
        );
    }

    #[test]
    fn full_queue_reports_its_bound_without_exceeding_it() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.pending_session_actions.extend(std::iter::repeat_n(
            DeferredAction::OpenGoalPanel,
            MAX_DEFERRED_ACTIONS,
        ));

        assert!(!with_session(&mut app, DeferredAction::OpenControlPanel));

        let toast = last_toast(&app);
        assert!(toast.contains(&MAX_DEFERRED_ACTIONS.to_string()));
        assert!(!toast.to_ascii_lowercase().contains("session"));
        assert_eq!(app.pending_session_actions.len(), MAX_DEFERRED_ACTIONS);
    }

    #[test]
    fn missing_core_client_refusal_names_the_cause() {
        let mut app = App::new_for_testing("/tmp".to_string());

        assert!(!with_session(&mut app, DeferredAction::OpenGoalPanel));

        let toast = last_toast(&app);
        assert!(toast.contains("Core client unavailable"));
        assert!(!toast.to_ascii_lowercase().contains("session"));
        assert!(app.pending_session_actions.is_empty());
    }
}
