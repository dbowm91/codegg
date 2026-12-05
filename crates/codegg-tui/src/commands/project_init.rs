//! Daemon-backed `/init` preview, explicit publish, and scoped refresh.
use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_registered_tui_task;
use crate::commands::close_command_mode;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};

pub(crate) fn start_project_init_draft(app: &mut App) {
    let context = match app.project_execution_context() {
        Ok(context) => context,
        Err(error) => {
            app.messages_state.toasts.error(&error);
            return;
        }
    };
    let (Some(project_id), Some(workspace_id)) = (context.project_id, context.workspace_id) else {
        app.messages_state
            .toasts
            .error("/init requires a registered project and workspace");
        return;
    };
    let client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect. The draft preview is the
    // catalog's `project_init` command, and the scope names the project
    // and the workspace the preview is taken in — the ones the caller
    // resolved, not the ones the attached session happens to carry.
    let scope = codegg::protocol::core::CommandCatalogScopeDto {
        project_id: project_id.clone(),
        workspace_id: workspace_id.clone(),
        session_id: crate::command_route::scope_for(app).session_id,
    };
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "project-init-draft",
        async move {
            let result = async {
                let client = client.ok_or_else(|| "Core unavailable".to_string())?;
                match crate::command_route::send_command(&client, scope, "project_init", "", "")
                    .await
                    .map_err(|e| e.to_string())?
                {
                    CoreResponse::ProjectInitDraft { draft } => Ok(draft),
                    CoreResponse::Error { code, message } => {
                        Err(format!("/init failed ({code}): {message}"))
                    }
                    CoreResponse::CommandExecute { result } => {
                        let (code, message) = crate::command_route::refusal_parts(&result);
                        Err(format!("/init failed ({code}): {message}"))
                    }
                    _ => Err("Unexpected daemon response for /init preview".into()),
                }
            }
            .await;
            Some(match result {
                Ok(draft) => TuiCommand::ProjectInitDraftFinished {
                    draft: Some(draft),
                    error: None,
                },
                Err(error) => TuiCommand::ProjectInitDraftFinished {
                    draft: None,
                    error: Some(error),
                },
            })
        },
    );
}

pub(crate) fn start_project_init_publish(
    app: &mut App,
    project_id: String,
    workspace_id: String,
    draft_token: String,
) {
    let client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "project-init-publish",
        async move {
            let result = async {
                let client = client.ok_or_else(|| "Core unavailable".to_string())?;
                let req = codegg::core::new_request(
                    format!("project-init-publish-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectInitPublish {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        draft_token,
                    },
                );
                match client.request(req).await.map_err(|e| e.to_string())? {
                    CoreResponse::ProjectInitPublished { .. } => Ok(()),
                    CoreResponse::Error { code, message } => {
                        Err(format!("Publication failed ({code}): {message}"))
                    }
                    _ => Err("Unexpected daemon response for /init publication".into()),
                }
            }
            .await;
            Some(TuiCommand::ProjectInitPublishFinished {
                project_id,
                workspace_id,
                error: result.err(),
            })
        },
    );
}

pub(crate) fn start_project_init_refresh(app: &mut App, project_id: String, workspace_id: String) {
    let client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "project-init-refresh",
        async move {
            let result = async {
                let client = client.ok_or_else(|| "Core unavailable".to_string())?;
                let req = codegg::core::new_request(
                    format!("project-init-refresh-{}", uuid::Uuid::new_v4()),
                    CoreRequest::AssetRefresh {
                        request: codegg::protocol::core::AssetRefreshRequestDto {
                            scope: codegg::protocol::core::AssetRefreshScopeDto {
                                project_id,
                                workspace_id,
                            },
                            reason: codegg::protocol::core::AssetRefreshReasonDto::Reload,
                            session_id: None,
                        },
                    },
                );
                match client.request(req).await.map_err(|e| e.to_string())? {
                    CoreResponse::AssetRefresh { report } => Ok(report),
                    CoreResponse::Error { code, message } => {
                        Err(format!("Instruction refresh failed ({code}): {message}"))
                    }
                    _ => Err("Unexpected daemon response for instruction refresh".into()),
                }
            }
            .await;
            Some(match result {
                Ok(report) => TuiCommand::AssetRefreshFinished {
                    report: Some(report),
                    error: None,
                },
                Err(error) => TuiCommand::AssetRefreshFinished {
                    report: None,
                    error: Some(error),
                },
            })
        },
    );
}

pub(crate) fn dispatch_project_init(app: &mut App) {
    app.dialog_state.project_init_draft = None;
    app.enqueue_tui_command(TuiCommand::ProjectInitDraft);
    close_command_mode(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::core::{CoreClient, InprocCoreClient};
    use codegg::protocol::dto::ProjectRegisterRequestDto;
    use std::sync::Arc;
    use std::time::Duration;

    async fn test_pool() -> sqlx::SqlitePool {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let url = format!(
            "file:tui_project_init_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let options = SqliteConnectOptions::from_str(&url)
            .unwrap()
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        codegg::session::schema::migrate(&pool).await.unwrap();
        pool
    }

    async fn recv_matching(app: &mut App, wanted: fn(&TuiCommand) -> bool) -> TuiCommand {
        loop {
            let command = tokio::time::timeout(
                Duration::from_secs(5),
                app.tui_cmd_rx.as_mut().unwrap().recv(),
            )
            .await
            .expect("the shared command channel answers within the timeout")
            .expect("the shared command channel stays open");
            if wanted(&command) {
                return command;
            }
        }
    }

    fn assert_no_publish_request(app: &mut App, context: &str) {
        while let Ok(command) = app.tui_cmd_rx.as_mut().unwrap().try_recv() {
            assert!(
                !matches!(command, TuiCommand::ProjectInitPublish { .. }),
                "{context} queues no publish request on the shared command channel"
            );
        }
    }

    #[tokio::test]
    async fn tui_approval_publishes_through_core_client_and_daemon() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("README.md"), "# TUI integration fixture\n").unwrap();
        let pool = test_pool().await;
        let client = Arc::new(InprocCoreClient::new(
            None,
            None,
            Some(pool),
            codegg::config::schema::Config::default(),
            None,
        ));
        let workspace = match client
            .request(codegg::core::new_request(
                "tui-init-register-workspace".into(),
                CoreRequest::WorkspaceRegister {
                    root: root.path().display().to_string(),
                },
            ))
            .await
            .unwrap()
        {
            CoreResponse::WorkspaceSnapshot { workspace } => workspace,
            other => panic!("expected registered workspace, got {other:?}"),
        };
        let project = match client
            .request(codegg::core::new_request(
                "tui-init-register-project".into(),
                CoreRequest::ProjectRegister {
                    request: ProjectRegisterRequestDto {
                        workspace_id: workspace.workspace_id.clone(),
                        display_name: "TUI init fixture".into(),
                        description: None,
                        tags: Vec::new(),
                        repository_id: None,
                        source: "test".into(),
                    },
                },
            ))
            .await
            .unwrap()
        {
            CoreResponse::ProjectRegistered { project } => project,
            other => panic!("expected registered project, got {other:?}"),
        };

        let mut app = App::new_for_testing(root.path().display().to_string());
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active tab");
        tab.project_id = Some(project.project_id.clone());
        tab.workspace_id = Some(workspace.workspace_id.clone());
        tab.workspace_root = Some(root.path().to_path_buf());
        app.set_core_client(client);
        app.ensure_tui_cmd_channel();
        start_project_init_draft(&mut app);

        let preview = recv_matching(&mut app, |command| {
            matches!(command, TuiCommand::ProjectInitDraftFinished { .. })
        })
        .await;
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, preview).await;
        assert!(
            !root.path().join("AGENTS.md").exists(),
            "preview has no write side effect"
        );
        app.project_tabs.active_mut().unwrap().project_id = Some("different-project".into());
        app.process_msg(crate::app::TuiMsg::ProjectInitApprove);
        assert!(
            !root.path().join("AGENTS.md").exists(),
            "a switched project cannot receive the draft"
        );
        assert_no_publish_request(&mut app, "stale approval");
        app.project_tabs.active_mut().unwrap().project_id = Some(project.project_id.clone());
        start_project_init_draft(&mut app);
        let preview = recv_matching(&mut app, |command| {
            matches!(command, TuiCommand::ProjectInitDraftFinished { .. })
        })
        .await;
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, preview).await;
        app.process_msg(crate::app::TuiMsg::CloseDialog);
        assert!(
            !root.path().join("AGENTS.md").exists(),
            "cancel leaves the workspace unchanged"
        );
        assert_no_publish_request(&mut app, "cancel");
        start_project_init_draft(&mut app);
        let preview = recv_matching(&mut app, |command| {
            matches!(command, TuiCommand::ProjectInitDraftFinished { .. })
        })
        .await;
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, preview).await;
        app.process_msg(crate::app::TuiMsg::ProjectInitApprove);

        let publish = recv_matching(&mut app, |command| {
            matches!(command, TuiCommand::ProjectInitPublish { .. })
        })
        .await;
        assert!(matches!(publish, TuiCommand::ProjectInitPublish { .. }));
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, publish).await;
        let completion = recv_matching(&mut app, |command| {
            matches!(command, TuiCommand::ProjectInitPublishFinished { .. })
        })
        .await;
        assert!(matches!(
            &completion,
            TuiCommand::ProjectInitPublishFinished { error: None, .. }
        ));
        assert!(root.path().join("AGENTS.md").is_file());
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, completion).await;
        let refresh = recv_matching(&mut app, |command| {
            matches!(command, TuiCommand::AssetRefreshFinished { .. })
        })
        .await;
        assert!(matches!(
            refresh,
            TuiCommand::AssetRefreshFinished {
                report: Some(_),
                error: None
            }
        ));
    }

    #[tokio::test]
    async fn launch_open_a_b_a_restores_each_directory_identity() {
        let parent = tempfile::tempdir().unwrap();
        let root_a = parent.path().join("project-a");
        let root_b = parent.path().join("project-b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();
        let pool = test_pool().await;
        let client = Arc::new(InprocCoreClient::new(
            None,
            None,
            Some(pool),
            codegg::config::schema::Config::default(),
            None,
        ));
        let mut app = App::new_for_testing(root_a.display().to_string());
        app.set_core_client(client);

        let first_a = app.bootstrap_launch_project_context(&root_a).await.unwrap();
        let only_b = app.bootstrap_launch_project_context(&root_b).await.unwrap();
        let second_a = app.bootstrap_launch_project_context(&root_a).await.unwrap();

        assert_eq!(first_a.project_id, second_a.project_id);
        assert_eq!(first_a.workspace_id, second_a.workspace_id);
        assert_ne!(first_a.project_id, only_b.project_id);
        assert_eq!(
            app.project_execution_context().unwrap().workspace_root,
            root_a.canonicalize().unwrap()
        );
    }
}
