//! Prompt/session continuation commands.
//!
//! A prompt submitted without an attached session is already visible in the
//! local message projection.  This module only creates the missing session in
//! a registered task, then applies one route-validated completion and submits
//! the captured prompt exactly once.

use crate::app::state::UiRouteToken;
use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_scoped_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};

/// Start the one pending SessionCreate continuation, if any.
pub(crate) fn start_session_create_for_prompt(app: &mut App) {
    let Some(pending) = app.prompt_state.start_session_submit_task() else {
        return;
    };

    let request_id = pending.request_id;
    let route = pending.route.clone();
    let prompt = pending.prompt.clone();
    let context = pending.context.clone();
    let project_id = context.project_id.clone();
    let preferences = app.preferences.clone();
    let fallback_default = {
        let model = app.active_model().trim().to_string();
        (!model.is_empty()).then(|| crate::commands::session_selection::ProjectModelDefault {
            model,
            reasoning: crate::commands::reasoning::override_for(&app.ui_state.reasoning_mode),
        })
    };
    let cached_default = app
        .project_model_default_override
        .as_ref()
        .filter(|(cached_project, _)| Some(cached_project.as_str()) == project_id.as_deref())
        .map(|(_, default)| default.clone());
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    let scope_tab_id = route
        .tab_id
        .as_ref()
        .map(|tab_id| tab_id.as_str().to_string());
    let scope_epoch = Some(route.active_view_epoch);

    let task_id = spawn_scoped_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "prompt_session_create",
        scope_tab_id,
        None,
        scope_epoch,
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::PromptSessionCreated {
                    request_id,
                    route,
                    prompt,
                    session: None,
                    error: Some("Core client not configured; cannot create a session".to_string()),
                });
            };

            let request = codegg::core::new_request(
                format!(
                    "session-create-prompt-{request_id}-{}",
                    uuid::Uuid::new_v4()
                ),
                CoreRequest::SessionCreate {
                    directory: context.workspace_root.to_string_lossy().into_owned(),
                    title: None,
                    project_id: context.project_id.clone(),
                    workspace_id: context.workspace_id.clone(),
                    origin: codegg::protocol::core::SessionOrigin::Explicit,
                },
            );

            let completion = match core_client.request(request).await {
                Ok(CoreResponse::Session { mut session }) => {
                    let project_default = if let Some(default) = cached_default {
                        Some(default)
                    } else if let Some(project_id) = project_id.as_deref() {
                        crate::commands::session_selection::load_project_model_default(
                            preferences.as_ref(),
                            project_id,
                        )
                        .await
                        .or(fallback_default)
                    } else {
                        fallback_default
                    };
                    let has_session_selection = session
                        .selected_model_id
                        .as_deref()
                        .is_some_and(|model| !model.trim().is_empty());
                    if !has_session_selection {
                        if let Some(default) = project_default {
                            if crate::commands::session_selection::apply_project_model_default_to_session(
                                core_client.as_ref(),
                                &session.id,
                                &default,
                            )
                            .await
                            {
                                // Set so the workspace bind keeps the saved reasoning level.
                                session.selected_model_id = Some(default.model);
                            }
                        }
                    }
                    TuiCommand::PromptSessionCreated {
                        request_id,
                        route,
                        prompt,
                        session: Some(session),
                        error: None,
                    }
                }
                Ok(CoreResponse::Error { code, message }) => TuiCommand::PromptSessionCreated {
                    request_id,
                    route,
                    prompt,
                    session: None,
                    error: Some(format!("{code}: {message}")),
                },
                Ok(_) => TuiCommand::PromptSessionCreated {
                    request_id,
                    route,
                    prompt,
                    session: None,
                    error: Some("Unexpected response while creating a session".to_string()),
                },
                Err(error) => TuiCommand::PromptSessionCreated {
                    request_id,
                    route,
                    prompt,
                    session: None,
                    error: Some(error.to_string()),
                },
            };
            Some(completion)
        },
    );

    if task_id.is_none() {
        let _ = app.prompt_state.session_submit_request.fail(
            request_id,
            "TUI command channel unavailable; prompt was not submitted".to_string(),
        );
        apply_prompt_session_failure(
            app,
            request_id,
            &pending.route,
            pending.prompt,
            "TUI command channel unavailable; prompt was not submitted",
        );
    }
}

/// Apply a SessionCreate completion on the event loop.
pub(crate) fn apply_session_create_for_prompt(
    app: &mut App,
    request_id: u64,
    route: UiRouteToken,
    prompt: String,
    session: Option<codegg::protocol::dto::Session>,
    error: Option<String>,
) {
    // A completion is only meaningful while the active view still represents
    // the original no-session slot.  Session selection, tab switching, close,
    // reconnect, and shutdown invalidate the request before this point.
    if !app
        .prompt_state
        .session_submit_request
        .is_current(request_id)
        || app.prompt_state.session_submit_request.is_cancelled()
    {
        return;
    }

    let Some(check) = current_route_check(app) else {
        return;
    };
    // A different session may still be bound to the compatibility surface
    // while the selected target tab has no session. It is not evidence that
    // this no-session slot became stale.
    let session_mismatched = app
        .session_state
        .session
        .as_ref()
        .is_some_and(|session| !session_matches_route(app, session, &route, &check));
    if !route.matches(&check)
        || route.tab_id != check.tab_id
        || route.project_id != check.project_id
        || route.workspace_id != check.workspace_id
        || route.session_id != check.session_id
        || (!session_mismatched
            && (app.session_state.session.is_some() || app.active_session_id().is_some()))
    {
        app.prompt_state.cancel_session_submit();
        app.prompt_state.pending_send = false;
        return;
    }

    app.prompt_state.clear_session_submit();

    if let Some(error) = error {
        if app
            .prompt_state
            .session_submit_request
            .fail(request_id, error.clone())
        {
            apply_prompt_session_failure(app, request_id, &route, prompt, &error);
        }
        return;
    }

    let Some(session) = session else {
        if app
            .prompt_state
            .session_submit_request
            .fail(request_id, "SessionCreate returned no session".to_string())
        {
            apply_prompt_session_failure(
                app,
                request_id,
                &route,
                prompt,
                "SessionCreate returned no session",
            );
        }
        return;
    };

    let execution_context =
        match crate::commands::workspace_dashboard::composer_execution_context(app) {
            Ok(context) => context,
            Err(error) => {
                if app
                    .prompt_state
                    .session_submit_request
                    .fail(request_id, error.to_string())
                {
                    apply_prompt_session_failure(
                        app,
                        request_id,
                        &route,
                        prompt,
                        &error.to_string(),
                    );
                }
                return;
            }
        };
    let session_project_id =
        (!session.project_id.is_empty()).then_some(session.project_id.as_str());
    if session.id.trim().is_empty()
        || execution_context.session_id.is_some()
        || execution_context.project_id.as_deref() != session_project_id
        || execution_context.workspace_id.as_deref() != session.workspace_id.as_deref()
    {
        let error = "SessionCreate returned a session outside the captured workspace";
        if app
            .prompt_state
            .session_submit_request
            .fail(request_id, error.to_string())
        {
            apply_prompt_session_failure(app, request_id, &route, prompt, error);
        }
        return;
    }

    let session = match codegg::protocol_conversions::dto_to_session(session) {
        Ok(session) => session,
        Err(error) => {
            if app
                .prompt_state
                .session_submit_request
                .fail(request_id, error.to_string())
            {
                apply_prompt_session_failure(app, request_id, &route, prompt, &error.to_string());
            }
            return;
        }
    };

    if !app.prompt_state.session_submit_request.finish(request_id) {
        return;
    }

    // The create request was scoped to this captured workspace. Keep that
    // daemon-resolved root; the session DTO's compatibility directory is not
    // authority to rebind either the tab or its displayed session locator.
    let workspace_root = execution_context.workspace_root;
    let mut session = session;
    session.directory = workspace_root.to_string_lossy().into_owned();
    app.set_session_with_workspace_root(session, Some(workspace_root));
    // The user message was inserted by send_prompt before SessionCreate.
    // Submit the immutable captured text exactly once; never re-read the
    // latest message because another local edit may have happened meanwhile.
    app.dispatch_turn_submit_request(prompt);
    app.prompt_state.pending_send = false;
    app.prompt_state.prompt.set_waiting(false);
}

fn session_matches_route(
    app: &App,
    session: &codegg::session::Session,
    route: &UiRouteToken,
    check: &crate::app::state::RouteCheck,
) -> bool {
    let Some(tab_id) = route.tab_id.as_ref() else {
        return false;
    };
    let Some(tab) = app.project_tabs.get(tab_id) else {
        return false;
    };
    let session_project_id =
        (!session.project_id.is_empty()).then_some(session.project_id.as_str());
    !session.id.trim().is_empty()
        && check.tab_id.as_ref() == Some(tab_id)
        && tab.project_id.as_deref() == route.project_id.as_deref()
        && tab.workspace_id.as_deref() == route.workspace_id.as_deref()
        && tab.session_id.as_deref() == Some(session.id.as_str())
        && route.session_id.as_deref() == Some(session.id.as_str())
        && route.project_id.as_deref() == session_project_id
        && route.workspace_id.as_deref() == session.workspace_id.as_deref()
}

fn current_route_check(app: &App) -> Option<crate::app::state::RouteCheck> {
    // Workspace selection owns routing while the view is active.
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

fn apply_prompt_session_failure(
    app: &mut App,
    _request_id: u64,
    _route: &UiRouteToken,
    prompt: String,
    error: &str,
) {
    app.prompt_state.clear_session_submit();
    // One restore shape, shared with the refused-submit path: the composer was
    // cleared optimistically, so the user's text has to come back whole and
    // must not duplicate its transcript entry on retry.
    app.prompt_state.restore_prompt_with_stash(&prompt);
    app.prompt_state.pending_send = false;
    app.session_state.session_status = crate::app::SessionStatus::Error;
    app.messages_state
        .toasts
        .error(&format!("Session creation failed: {error}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::{
        project_tabs::{ProjectTabId, ProjectTabState},
        PendingSessionSubmit, ProjectExecutionContext,
    };
    use async_trait::async_trait;
    use codegg::core::CoreClient;
    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use tokio::sync::{mpsc, Notify};

    struct SlowClient {
        release: Arc<Notify>,
    }

    #[async_trait]
    impl CoreClient for SlowClient {
        async fn request(
            &self,
            _request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            self.release.notified().await;
            Ok(CoreResponse::Error {
                code: "test".to_string(),
                message: "released".to_string(),
            })
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    struct RecordingClient {
        turn_requests: Arc<Mutex<Vec<(String, String)>>>,
    }

    #[async_trait]
    impl CoreClient for RecordingClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            if let CoreRequest::TurnSubmit {
                session_id, text, ..
            } = request.payload
            {
                self.turn_requests
                    .lock()
                    .expect("the recording client is not poisoned")
                    .push((session_id, text));
            }
            Ok(CoreResponse::Ack)
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn pending(app: &App, request_id: u64) -> PendingSessionSubmit {
        let context = ProjectExecutionContext {
            project_id: app.active_project_id().map(str::to_string),
            workspace_id: app.active_workspace_id().map(str::to_string),
            session_id: None,
            workspace_root: PathBuf::from("/tmp"),
        };
        PendingSessionSubmit {
            request_id,
            prompt: "hello".to_string(),
            route: UiRouteToken::new(
                app.active_tab_id(),
                context.project_id.clone(),
                context.workspace_id.clone(),
                None,
                app.view_switch.active_view_epoch,
                app.routing_registry.reconnect_epoch,
                request_id,
            ),
            context,
        }
    }

    #[tokio::test]
    async fn prompt_for_workspace_b_does_not_reuse_workspace_a_session() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let tab_a = app.project_tabs.active_mut().unwrap();
        tab_a.project_id = Some("project-1".to_string());
        tab_a.workspace_id = Some("workspace-a".to_string());
        tab_a.workspace_root = Some(PathBuf::from("/tmp/workspace-a"));
        app.set_session(
            codegg::protocol_conversions::dto_to_session(codegg::protocol::dto::Session {
                id: "session-a".to_string(),
                project_id: "project-1".to_string(),
                workspace_id: Some("workspace-a".to_string()),
                ..Default::default()
            })
            .expect("test session DTO converts"),
        );

        let turn_requests = Arc::new(Mutex::new(Vec::new()));
        app.set_core_client(Arc::new(RecordingClient {
            turn_requests: turn_requests.clone(),
        }));
        let (tx, mut rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);

        let mut tab_b = ProjectTabState::empty(ProjectTabId::new(), "workspace B".to_string());
        tab_b.project_id = Some("project-1".to_string());
        tab_b.workspace_id = Some("workspace-b".to_string());
        tab_b.workspace_root = Some(PathBuf::from("/tmp/workspace-b"));
        let tab_b_id = app.project_tabs.add_tab(tab_b);
        assert!(app.switch_active_tab(&tab_b_id));
        app.prompt_state
            .prompt
            .set_text("run only in workspace B".to_string());

        app.send_prompt();

        let pending = app
            .prompt_state
            .pending_session_submit
            .as_ref()
            .expect("a fresh session continuation should be captured for B");
        assert_eq!(pending.context.project_id.as_deref(), Some("project-1"));
        assert_eq!(pending.context.workspace_id.as_deref(), Some("workspace-b"));
        assert_eq!(pending.context.session_id, None);
        assert_eq!(pending.route.tab_id.as_ref(), Some(&tab_b_id));
        assert_eq!(pending.route.workspace_id.as_deref(), Some("workspace-b"));
        assert_eq!(
            app.session_state
                .session
                .as_ref()
                .map(|session| session.id.as_str()),
            Some("session-a"),
            "the mismatched session remains unsubmitted while B is created"
        );
        let request_id = pending.request_id;
        let route = pending.route.clone();

        apply_session_create_for_prompt(
            &mut app,
            request_id,
            route,
            "run only in workspace B".to_string(),
            Some(codegg::protocol::dto::Session {
                id: "session-b".to_string(),
                directory: "/tmp/workspace-b".to_string(),
                project_id: "project-1".to_string(),
                workspace_id: Some("workspace-b".to_string()),
                ..Default::default()
            }),
            None,
        );

        let finished = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if matches!(
                    rx.recv().await,
                    Some(TuiCommand::TurnSubmissionFinished { .. })
                ) {
                    break;
                }
            }
        })
        .await;
        assert!(
            finished.is_ok(),
            "the B-targeted turn submission should finish"
        );
        assert_eq!(
            app.session_state
                .session
                .as_ref()
                .map(|session| session.id.as_str()),
            Some("session-b")
        );
        assert_eq!(
            app.project_tabs
                .get(&tab_b_id)
                .and_then(|tab| tab.session_id.as_deref()),
            Some("session-b")
        );
        let requests = turn_requests
            .lock()
            .expect("the recording client is not poisoned");
        assert_eq!(
            requests.as_slice(),
            &[(
                "session-b".to_string(),
                "run only in workspace B".to_string()
            )]
        );
    }

    #[test]
    fn project_vocabulary_prompt_target_must_match_the_live_active_tab() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let tab_id = app.active_tab_id().expect("test app has an active tab");
        let mut untrusted = app
            .project_execution_context()
            .expect("test app has an active project context");
        untrusted.workspace_id = Some("caller-supplied-workspace".to_string());
        app.prompt_state
            .prompt
            .set_text("do not retarget".to_string());

        app.send_prompt_with_target(Some((untrusted, tab_id)));

        assert!(app.prompt_state.pending_session_submit.is_none());
        assert!(app.session_state.session.is_none());
        assert_eq!(app.prompt_state.prompt.get_text(), "do not retarget");
        assert!(app.messages_state.messages.messages.is_empty());
        assert!(
            app.messages_state.toasts.history().any(|toast| {
                toast.message
                    == "The prompt target changed before submission; select the project again"
            }),
            "a stale prompt target asks the user to select the project again"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn delayed_session_create_is_registered_without_blocking_caller() {
        let release = Arc::new(Notify::new());
        let client = Arc::new(SlowClient {
            release: release.clone(),
        });
        let mut app = App::new_for_testing("/tmp".to_string());
        app.set_core_client(client);
        let (tx, mut rx) = mpsc::channel(2);
        app.tui_cmd_tx = Some(tx);
        let request_id = app.prompt_state.session_submit_request.begin();
        let pending = pending(&app, request_id);
        app.prompt_state.pending_session_submit = Some(pending);
        app.prompt_state.pending_send = true;

        start_session_create_for_prompt(&mut app);
        assert_eq!(app.task_registry.active_count(), 1);
        assert!(rx.try_recv().is_err());

        release.notify_one();
        let completion = rx.recv().await.expect("completion should arrive");
        assert!(matches!(
            completion,
            TuiCommand::PromptSessionCreated { .. }
        ));
    }

    #[test]
    fn create_failure_restores_prompt_without_duplicate_message_on_retry() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let request_id = app.prompt_state.session_submit_request.begin();
        let pending = pending(&app, request_id);
        let route = pending.route.clone();
        app.prompt_state.pending_session_submit = Some(pending);
        app.prompt_state.pending_send = true;
        app.messages_state
            .messages
            .add_user_message("hello".to_string(), Some(false));

        apply_session_create_for_prompt(
            &mut app,
            request_id,
            route,
            "hello".to_string(),
            None,
            Some("daemon unavailable".to_string()),
        );

        assert_eq!(app.prompt_state.prompt.get_text(), "hello");
        assert!(!app.prompt_state.pending_send);
        let before = app.messages_state.messages.messages.len();
        app.process_msg(crate::app::TuiMsg::SubmitPrompt);
        assert_eq!(app.messages_state.messages.messages.len(), before);
    }

    #[test]
    fn double_submit_is_coalesced_before_session_create_starts() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.prompt_state.prompt.set_text("hello".to_string());

        app.process_msg(crate::app::TuiMsg::SubmitPrompt);
        let request_id = app
            .prompt_state
            .pending_session_submit
            .as_ref()
            .expect("first submit should capture a session continuation")
            .request_id;
        let message_count = app.messages_state.messages.messages.len();

        app.process_msg(crate::app::TuiMsg::SubmitPrompt);

        assert_eq!(
            app.prompt_state
                .pending_session_submit
                .as_ref()
                .map(|pending| pending.request_id),
            Some(request_id)
        );
        assert_eq!(app.messages_state.messages.messages.len(), message_count);
    }

    #[test]
    fn stale_route_completion_cannot_bind_or_submit() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.view_switch.bump_epoch();
        let initial_prompt = app.prompt_state.prompt.get_text();
        let request_id = app.prompt_state.session_submit_request.begin();
        let pending = pending(&app, request_id);
        let route = pending.route.clone();
        app.prompt_state.pending_session_submit = Some(pending);
        app.prompt_state.pending_send = true;
        app.view_switch.bump_epoch();

        apply_session_create_for_prompt(
            &mut app,
            request_id,
            route,
            "hello".to_string(),
            None,
            Some("should be dropped".to_string()),
        );

        assert!(app.session_state.session.is_none());
        assert!(!app.prompt_state.pending_send);
        assert_eq!(app.prompt_state.prompt.get_text(), initial_prompt);
    }

    #[test]
    fn session_create_uses_captured_workspace_instead_of_compatibility_directory() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let request_id = app.prompt_state.session_submit_request.begin();
        let pending = pending(&app, request_id);
        let route = pending.route.clone();
        app.prompt_state.pending_session_submit = Some(pending);
        app.prompt_state.pending_send = true;

        apply_session_create_for_prompt(
            &mut app,
            request_id,
            route,
            "hello".to_string(),
            Some(codegg::protocol::dto::Session {
                id: "created-session".to_string(),
                directory: "/untrusted/compatibility/path".to_string(),
                ..codegg::protocol::dto::Session::default()
            }),
            None,
        );

        assert_eq!(
            app.session_state.session.as_ref().unwrap().directory,
            std::fs::canonicalize("/tmp")
                .unwrap()
                .to_string_lossy()
                .as_ref()
        );
        assert_eq!(
            app.project_tabs.active().unwrap().workspace_root,
            Some(std::fs::canonicalize("/tmp").unwrap())
        );
    }
}
