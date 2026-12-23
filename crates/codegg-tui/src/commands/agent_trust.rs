use crate::app::{App, Dialog, TuiCommand};
use crate::components::component::DialogType;
use crate::components::dialogs::project_agent_trust::ProjectAgentTrustDialog;
use crate::task_lifecycle::TuiTaskKind;
use codegg::core::new_request;
use codegg::protocol::core::{CoreRequest, CoreResponse, ProjectAgentTrustState};

pub(crate) fn request_project_agent_trust_read(app: &mut App) {
    let Some(workspace_id) = app.active_workspace_id().map(str::to_owned) else {
        return;
    };
    let changed =
        app.dialog_state.project_agent_trust_workspace_id.as_deref() != Some(workspace_id.as_str());
    if changed {
        app.dialog_state.project_agent_trust_read_request.cancel();
        app.dialog_state.project_agent_trust_record_request.cancel();
        app.dialog_state.project_agent_trust_workspace_id = Some(workspace_id);
        app.dialog_state.project_agent_trust_state = None;
        app.dialog_state.project_agent_trust_read_deferred = false;
        remove_trust_dialog(app);
    }
    if app.dialog_state.project_agent_trust_state.is_some()
        || app
            .dialog_state
            .project_agent_trust_read_request
            .is_loading()
    {
        return;
    }
    app.dialog_state.project_agent_trust_read_deferred = true;
    retry_deferred_project_agent_trust_read(app);
}

pub(crate) fn retry_deferred_project_agent_trust_read(app: &mut App) {
    if !app.dialog_state.project_agent_trust_read_deferred {
        return;
    }
    let Some(workspace_id) = app.dialog_state.project_agent_trust_workspace_id.clone() else {
        return;
    };
    if app.active_workspace_id() != Some(workspace_id.as_str())
        || app.core_client.is_none()
        || app.tui_cmd_tx.is_none()
    {
        return;
    }

    let request_id = app.dialog_state.project_agent_trust_read_request.begin();
    let queued = app.tui_cmd_tx.as_ref().is_some_and(|tx| {
        crate::app::send_tui(
            tx,
            TuiCommand::ProjectAgentTrustRead {
                request_id,
                workspace_id,
            },
        )
    });
    if queued {
        app.dialog_state.project_agent_trust_read_deferred = false;
    } else {
        app.dialog_state.project_agent_trust_read_request.cancel();
    }
}

pub(crate) fn start_project_agent_trust_read(app: &mut App, request_id: u64, workspace_id: String) {
    let client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "project-agent-trust-read",
        async move {
            let result = async {
                let client = client.ok_or_else(|| "Core unavailable".to_string())?;
                let request = new_request(
                    format!("project-agent-trust-read-{request_id}"),
                    CoreRequest::ProjectAgentTrustRead {
                        workspace_id: workspace_id.clone(),
                    },
                );
                match client
                    .request(request)
                    .await
                    .map_err(|error| error.to_string())?
                {
                    CoreResponse::ProjectAgentTrust { state } => Ok(state),
                    CoreResponse::Error { code, message } => {
                        Err(format!("Agent trust read failed ({code}): {message}"))
                    }
                    _ => Err("Unexpected daemon response for agent trust read".into()),
                }
            }
            .await;
            Some(match result {
                Ok(state) => TuiCommand::ProjectAgentTrustLoaded {
                    request_id,
                    workspace_id,
                    state: Some(state),
                    error: None,
                },
                Err(error) => TuiCommand::ProjectAgentTrustLoaded {
                    request_id,
                    workspace_id,
                    state: None,
                    error: Some(error),
                },
            })
        },
    );
}

pub(crate) fn start_project_agent_trust_record(app: &mut App, allowed: bool) {
    let Some(workspace_id) = app.dialog_state.project_agent_trust_workspace_id.clone() else {
        set_prompt_error(
            app,
            "Project agent trust is not bound to a launch directory".into(),
        );
        return;
    };
    if app.active_workspace_id() != Some(workspace_id.as_str()) {
        set_prompt_error(
            app,
            "The active project changed; reopen its trust prompt".into(),
        );
        return;
    }
    if app
        .dialog_state
        .project_agent_trust_record_request
        .is_loading()
    {
        return;
    }

    let request_id = app.dialog_state.project_agent_trust_record_request.begin();
    if let Some(dialog) = app
        .focus_manager
        .dialog_mut_any::<ProjectAgentTrustDialog>()
    {
        dialog.set_saving(true);
    }
    let queued = app.tui_cmd_tx.as_ref().is_some_and(|tx| {
        crate::app::send_tui(
            tx,
            TuiCommand::ProjectAgentTrustRecord {
                request_id,
                workspace_id,
                allowed,
            },
        )
    });
    if !queued {
        let error = "Unable to queue the trust choice; please retry".to_string();
        let _ = app
            .dialog_state
            .project_agent_trust_record_request
            .fail(request_id, error.clone());
        set_prompt_error(app, error);
    }
}

pub(crate) fn start_project_agent_trust_record_request(
    app: &mut App,
    request_id: u64,
    workspace_id: String,
    allowed: bool,
) {
    let client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "project-agent-trust-record",
        async move {
            let result = async {
                let client = client.ok_or_else(|| "Core unavailable".to_string())?;
                let request = new_request(
                    format!("project-agent-trust-record-{request_id}"),
                    CoreRequest::ProjectAgentTrustRecord {
                        workspace_id: workspace_id.clone(),
                        allowed,
                    },
                );
                match client
                    .request(request)
                    .await
                    .map_err(|error| error.to_string())?
                {
                    CoreResponse::ProjectAgentTrust { state } => Ok(state),
                    CoreResponse::Error { code, message } => {
                        Err(format!("Agent trust choice failed ({code}): {message}"))
                    }
                    _ => Err("Unexpected daemon response for agent trust choice".into()),
                }
            }
            .await;
            Some(match result {
                Ok(state) => TuiCommand::ProjectAgentTrustRecorded {
                    request_id,
                    workspace_id,
                    state: Some(state),
                    error: None,
                },
                Err(error) => TuiCommand::ProjectAgentTrustRecorded {
                    request_id,
                    workspace_id,
                    state: None,
                    error: Some(error),
                },
            })
        },
    );
}

pub(crate) fn apply_project_agent_trust_loaded(
    app: &mut App,
    request_id: u64,
    workspace_id: String,
    state: Option<ProjectAgentTrustState>,
    error: Option<String>,
) {
    if app.dialog_state.project_agent_trust_workspace_id.as_deref() != Some(&workspace_id)
        || app.active_workspace_id() != Some(workspace_id.as_str())
    {
        return;
    }
    let request = &mut app.dialog_state.project_agent_trust_read_request;
    let effective_state = match (state, error.as_ref()) {
        (Some(state), None) if request.finish(request_id) => state,
        (_, error) => {
            let reason = error
                .cloned()
                .unwrap_or_else(|| "Agent trust read returned no state".into());
            if !request.fail(request_id, reason.clone()) {
                return;
            }
            ProjectAgentTrustState::Unanswered
        }
    };
    app.dialog_state.project_agent_trust_state = Some(effective_state);
    if effective_state == ProjectAgentTrustState::Allowed {
        remove_trust_dialog(app);
        return;
    }
    show_trust_dialog(app, effective_state, error);
}

pub(crate) fn apply_project_agent_trust_recorded(
    app: &mut App,
    request_id: u64,
    workspace_id: String,
    state: Option<ProjectAgentTrustState>,
    error: Option<String>,
) {
    if app.dialog_state.project_agent_trust_workspace_id.as_deref() != Some(&workspace_id)
        || app.active_workspace_id() != Some(workspace_id.as_str())
    {
        return;
    }
    let request = &mut app.dialog_state.project_agent_trust_record_request;
    match (state, error) {
        (Some(state), None)
            if state != ProjectAgentTrustState::Unanswered && request.finish(request_id) =>
        {
            app.dialog_state.project_agent_trust_state = Some(state);
            remove_trust_dialog(app);
        }
        (_, error) => {
            let reason = error.unwrap_or_else(|| "Agent trust choice was not recorded".into());
            if !request.fail(request_id, reason.clone()) {
                return;
            }
            set_prompt_error(app, reason);
        }
    }
}

fn show_trust_dialog(app: &mut App, state: ProjectAgentTrustState, error: Option<String>) {
    if let Some(dialog) = app
        .focus_manager
        .dialog_mut_any::<ProjectAgentTrustDialog>()
    {
        dialog.set_state(state);
        dialog.set_error(error);
    } else {
        let mut dialog = ProjectAgentTrustDialog::new(state);
        dialog.set_error(error);
        app.push_dialog(Dialog::ProjectAgentTrust, Box::new(dialog));
    }
}

fn set_prompt_error(app: &mut App, error: String) {
    if let Some(dialog) = app
        .focus_manager
        .dialog_mut_any::<ProjectAgentTrustDialog>()
    {
        dialog.set_error(Some(error));
    }
}

fn remove_trust_dialog(app: &mut App) {
    let dialog_type = DialogType::ProjectAgentTrust;
    if app.focus_manager.active_dialog_type() == dialog_type {
        let _ = app.close_dialog();
    } else if app.focus_manager.pop_dialog(dialog_type).is_some() {
        app.ui_state.dialog = Dialog::from(app.focus_manager.active_dialog_type());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    struct TestCoreClient;

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for TestCoreClient {
        async fn request(
            &self,
            _request: codegg::protocol::core::RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            Ok(CoreResponse::Ack)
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

    fn bind_workspace(app: &mut App, workspace_id: &str) {
        app.project_tabs.set_active_identities(
            Some("project-test".into()),
            Some(workspace_id.into()),
            None,
        );
    }

    #[test]
    fn the_trust_read_waits_for_the_core_client_and_retries_on_attach() {
        let mut app = App::new_for_testing("/tmp/project-trust-retry".into());
        bind_workspace(&mut app, "workspace-trust-retry");
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        app.tui_cmd_tx = Some(tx);

        request_project_agent_trust_read(&mut app);
        assert!(app.dialog_state.project_agent_trust_read_deferred);
        assert!(
            rx.try_recv().is_err(),
            "no request is queued before attachment"
        );

        app.set_core_client(std::sync::Arc::new(TestCoreClient));

        let command = rx
            .try_recv()
            .expect("attaching the client retries the read");
        let request_id = match command {
            TuiCommand::ProjectAgentTrustRead {
                request_id,
                workspace_id,
            } => {
                assert_eq!(workspace_id, "workspace-trust-retry");
                request_id
            }
            other => panic!("unexpected queued command: {other:?}"),
        };
        assert!(request_id > 0);
        assert!(!app.dialog_state.project_agent_trust_read_deferred);
        assert!(rx.try_recv().is_err(), "one attach queues exactly one read");
    }

    #[test]
    fn answering_no_records_the_denial_and_leaves_every_panel_selectable() {
        let workspace_id = "workspace-trust-denied";
        let mut app = App::new_for_testing("/tmp/project-trust-denied".into());
        bind_workspace(&mut app, workspace_id);
        app.dialog_state.project_agent_trust_workspace_id = Some(workspace_id.into());
        app.dialog_state.project_agent_trust_state = Some(ProjectAgentTrustState::Unanswered);
        app.focus_manager
            .push(Box::new(ProjectAgentTrustDialog::new(
                ProjectAgentTrustState::Unanswered,
            )));
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        app.tui_cmd_tx = Some(tx);

        let answer = app
            .focus_manager
            .handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE))
            .expect("No produces an explicit trust answer");
        assert_eq!(
            answer,
            crate::app::TuiMsg::ProjectAgentTrustAnswer { allowed: false }
        );
        app.process_msg(answer);
        let request_id = match rx.try_recv().expect("No is sent to the daemon") {
            TuiCommand::ProjectAgentTrustRecord {
                request_id,
                workspace_id: requested_workspace,
                allowed,
            } => {
                assert!(!allowed);
                assert_eq!(requested_workspace, workspace_id);
                request_id
            }
            other => panic!("unexpected queued command: {other:?}"),
        };

        apply_project_agent_trust_recorded(
            &mut app,
            request_id,
            workspace_id.into(),
            Some(ProjectAgentTrustState::Denied),
            None,
        );
        assert_eq!(
            app.dialog_state.project_agent_trust_state,
            Some(ProjectAgentTrustState::Denied)
        );
        assert!(
            !app.focus_manager.has_dialog(DialogType::ProjectAgentTrust),
            "a saved denial dismisses the trust box"
        );

        app.ui_state.sidebar_visible = true;
        assert_eq!(
            crate::commands::panels::select_panel(&mut app, crate::panels::SidePanelId::Terminal,),
            crate::commands::panels::SelectOutcome::Selected,
            "the terminal panel remains selectable after denial"
        );
        assert_eq!(
            app.panel_host.active(),
            crate::panels::SidePanelId::Terminal
        );
        assert_eq!(
            crate::commands::panels::select_panel(&mut app, crate::panels::SidePanelId::Session,),
            crate::commands::panels::SelectOutcome::Selected,
            "other panels remain selectable after denial"
        );
        assert_eq!(app.panel_host.active(), crate::panels::SidePanelId::Session);
    }
}
