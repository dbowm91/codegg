use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};

pub(crate) fn refresh_for_session(app: &mut App, session_id: Option<String>, force: bool) {
    if !force && app.sidebar.mcp_read_is_for_session(session_id.as_deref()) {
        return;
    }
    let request_id = uuid::Uuid::new_v4().to_string();
    app.sidebar
        .begin_mcp_server_read(session_id.clone(), request_id.clone());
    let Some(session_id) = session_id else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        return;
    };

    let request_id_for_task = request_id.clone();
    let _ = spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "mcp_servers_get",
        async move {
            let request =
                codegg::core::new_request(request_id_for_task.clone(), CoreRequest::McpServersGet);
            let snapshot = snapshot_from_response(core_client.request(request).await);
            Some(TuiCommand::McpServersLoaded {
                request_id: request_id_for_task,
                session_id,
                snapshot,
            })
        },
    );
}

fn snapshot_from_response(
    response: Result<CoreResponse, codegg::error::AppError>,
) -> Option<codegg_protocol::core::McpServerListDto> {
    let Ok(CoreResponse::McpServers { snapshot }) = response else {
        return None;
    };
    Some(snapshot)
}

pub(crate) fn apply_mcp_servers_loaded(
    app: &mut App,
    request_id: String,
    session_id: String,
    snapshot: Option<codegg_protocol::core::McpServerListDto>,
) {
    app.sidebar
        .apply_mcp_server_read(&session_id, &request_id, snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use codegg::core::CoreClient;
    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    struct CountingMcpClient {
        requests: AtomicUsize,
        snapshot: Mutex<codegg_protocol::core::McpServerListDto>,
    }

    #[async_trait]
    impl CoreClient for CountingMcpClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            assert!(matches!(request.payload, CoreRequest::McpServersGet));
            self.requests.fetch_add(1, Ordering::SeqCst);
            let snapshot = self.snapshot.lock().expect("MCP snapshot mutex").clone();
            Ok(CoreResponse::McpServers { snapshot })
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    #[test]
    fn unknown_tag_refusal_renders_mcp_unavailable_not_empty() {
        let refusal = Ok(CoreResponse::Error {
            code: "unknown_request".into(),
            message: "unsupported McpServersGet request".into(),
        });
        let mut sidebar = crate::components::sidebar::SidebarWidget::default();
        sidebar.set_mcp_servers(snapshot_from_response(refusal));
        let mut terminal = Terminal::new(TestBackend::new(100, 45)).expect("test terminal");
        terminal
            .draw(|frame| frame.render_widget(&sidebar, frame.area()))
            .expect("draw sidebar");
        let buffer = terminal.backend().buffer();
        let text = (0..45)
            .map(|y| {
                (0..100)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("MCP servers unavailable"), "{text}");
        assert!(!text.contains("No MCP servers"), "{text}");
        assert!(!text.contains("MCP Servers (0)"), "{text}");
    }

    #[tokio::test]
    async fn unchanged_binding_deduplicates_fetch_and_forced_refresh_reloads() {
        let daemon = Arc::new(CountingMcpClient {
            requests: AtomicUsize::new(0),
            snapshot: Mutex::new(Default::default()),
        });
        let mut app = App::new_for_testing("/tmp".into());
        app.set_core_client(daemon.clone());
        let (tx, mut rx) = mpsc::channel(4);
        app.tui_cmd_tx = Some(tx);

        refresh_for_session(&mut app, Some("session-a".into()), false);
        let first = rx.recv().await.expect("first MCP read completion");
        assert!(matches!(
            first,
            TuiCommand::McpServersLoaded { session_id, .. } if session_id == "session-a"
        ));
        assert_eq!(daemon.requests.load(Ordering::SeqCst), 1);

        refresh_for_session(&mut app, Some("session-a".into()), false);
        assert_eq!(daemon.requests.load(Ordering::SeqCst), 1);

        refresh_for_session(&mut app, Some("session-a".into()), true);
        let second = rx.recv().await.expect("forced MCP refresh completion");
        assert!(matches!(
            second,
            TuiCommand::McpServersLoaded { session_id, .. } if session_id == "session-a"
        ));
        assert_eq!(daemon.requests.load(Ordering::SeqCst), 2);
    }

    fn mcp_snapshot(name: &str) -> codegg_protocol::core::McpServerListDto {
        codegg_protocol::core::McpServerListDto {
            servers: vec![codegg_protocol::core::McpServerDto {
                name: name.into(),
                origin: codegg_protocol::core::McpServerOriginDto::Configured,
                status: codegg_protocol::core::McpServerStatusDto::Disabled,
                tool_count: 1,
            }],
            total_count: 1,
        }
    }

    #[tokio::test]
    async fn daemon_restart_followed_by_attach_rereads_and_rejects_stale_completion() {
        let daemon = Arc::new(CountingMcpClient {
            requests: AtomicUsize::new(0),
            snapshot: Mutex::new(mcp_snapshot("before-restart")),
        });
        let mut app = App::new_for_testing("/tmp".into());
        app.set_core_client(daemon.clone());
        let (tx, mut rx) = mpsc::channel(4);
        app.tui_cmd_tx = Some(tx);

        refresh_for_session(&mut app, Some("session-a".into()), false);
        let first = rx.recv().await.expect("pre-restart MCP read completion");
        let TuiCommand::McpServersLoaded {
            request_id: first_request_id,
            session_id: first_session_id,
            snapshot: first_snapshot,
        } = first
        else {
            panic!("expected pre-restart MCP completion");
        };
        assert_eq!(first_session_id, "session-a");
        assert_eq!(daemon.requests.load(Ordering::SeqCst), 1);
        apply_mcp_servers_loaded(
            &mut app,
            first_request_id.clone(),
            first_session_id.clone(),
            first_snapshot.clone(),
        );
        assert_eq!(
            app.sidebar
                .mcp_servers
                .iter()
                .map(|server| server.name.as_str())
                .collect::<Vec<_>>(),
            vec!["before-restart"]
        );

        // The fake daemon has restarted with a different MCP server set.
        *daemon.snapshot.lock().expect("MCP snapshot mutex") = mcp_snapshot("after-restart");
        // project_session::on_reconnect uses this forced attach refresh.
        refresh_for_session(&mut app, Some("session-a".into()), true);
        let second = rx.recv().await.expect("post-restart MCP read completion");
        let TuiCommand::McpServersLoaded {
            request_id: second_request_id,
            session_id: second_session_id,
            snapshot: second_snapshot,
        } = second
        else {
            panic!("expected post-restart MCP completion");
        };
        assert_eq!(second_session_id, "session-a");
        assert_ne!(first_request_id, second_request_id);
        assert_eq!(daemon.requests.load(Ordering::SeqCst), 2);
        apply_mcp_servers_loaded(
            &mut app,
            second_request_id,
            second_session_id,
            second_snapshot,
        );
        let displayed_names = app
            .sidebar
            .mcp_servers
            .iter()
            .map(|server| server.name.as_str())
            .collect::<Vec<_>>();
        assert!(displayed_names.contains(&"after-restart"));
        assert!(!displayed_names.contains(&"before-restart"));

        apply_mcp_servers_loaded(&mut app, first_request_id, first_session_id, first_snapshot);
        let displayed_names = app
            .sidebar
            .mcp_servers
            .iter()
            .map(|server| server.name.as_str())
            .collect::<Vec<_>>();
        assert!(displayed_names.contains(&"after-restart"));
        assert!(!displayed_names.contains(&"before-restart"));
    }
}
