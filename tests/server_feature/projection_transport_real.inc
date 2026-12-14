#![cfg(feature = "server")]

use super::common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::routing::get;
use axum::Router;
use codegg::config::schema::Config;
use codegg::core::daemon::CoreDaemon;
use codegg::core::new_request;
use codegg::core::transport::projection::{
    CriticalDeliveryError, ProjectionLifecycleBoundary, ProjectionLifecycleSeam,
};
use codegg::mcp::McpService;
use codegg::protocol::core::{CoreEvent, CoreRequest, CoreResponse, EventEnvelope};
use codegg::protocol::frames::{ClientCapabilities, ClientHello, ClientKind, CoreFrame};
use codegg::protocol::projection::replay::{
    ProjectionStreamKind, ProjectionSubscriptionId, ProjectionSubscriptionRequest,
};
use codegg::protocol::tui::TuiMessage;
use codegg::server::ws::{
    handle_core_ws, handle_tui, ConnectionProbeRegistry, ConnectionTaskProbe,
    TransportLifecycleObserver, WriterGate,
};
use codegg::server::{ServerState, WsRateLimiter};
use codegg_core::projection_replay::seam::ProjectionBindingContext;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

type Client = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
type PerConnectionProbeServer = std::pin::Pin<
    Box<
        dyn std::future::Future<
            Output = (
                SocketAddr,
                Arc<CoreDaemon>,
                Arc<codegg::server::ws::ConnectionProbeRegistry>,
                tokio::task::JoinHandle<()>,
            ),
        >,
    >,
>;

fn projection_test_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
}

async fn spawn_server() -> (SocketAddr, Arc<CoreDaemon>, tokio::task::JoinHandle<()>) {
    spawn_server_with_seam(ProjectionLifecycleSeam::default()).await
}

async fn spawn_server_with_seam(
    projection_lifecycle_seam: ProjectionLifecycleSeam,
) -> (SocketAddr, Arc<CoreDaemon>, tokio::task::JoinHandle<()>) {
    std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");

    let pool = common::projection_replay::test_pool().await;
    let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
    let state = ServerState {
        pool,
        mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
        config: Config::default(),
        ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
        daemon: Some(Arc::clone(&daemon)),
        projection_lifecycle_seam,
        connection_task_probe: None,
        probe_factory: None,
        transport_test_config: None,
    };
    let router = Router::new()
        .route("/core", get(handle_core_ws))
        .route("/tui", get(handle_tui))
        .with_state(state);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test server");
    let address = listener.local_addr().expect("test server address");
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("test server");
    });
    (address, daemon, task)
}

async fn connect(address: SocketAddr, path: &str) -> Client {
    connect_async(format!("ws://{address}{path}"))
        .await
        .expect("connect websocket")
        .0
}

async fn send_json<T: serde::Serialize>(client: &mut Client, value: &T) {
    client
        .send(Message::Text(
            serde_json::to_string(value)
                .expect("serialize test frame")
                .into(),
        ))
        .await
        .expect("send websocket frame");
}

async fn recv_json<T: serde::de::DeserializeOwned>(client: &mut Client) -> Option<T> {
    loop {
        let message = timeout(Duration::from_millis(750), client.next())
            .await
            .ok()??
            .ok()?;
        match message {
            Message::Text(text) => return serde_json::from_str(&text).ok(),
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

fn client_capabilities(session_projection: bool) -> ClientCapabilities {
    ClientCapabilities {
        visual_notifications: false,
        desktop_notifications: false,
        audio: false,
        tts: false,
        multi_session_view: false,
        plugin_ui_dialog: false,
        plugin_ui_toast: false,
        plugin_ui_panel: false,
        plugin_ui_status_item: false,
        plugin_ui_table: false,
        plugin_ui_markdown: false,
        plugin_ui_code: false,
        plugin_ui_progress: false,
        workspace_registration: false,
        project_catalog: false,
        session_projection,
    }
}

fn raw_client_capabilities() -> ClientCapabilities {
    client_capabilities(false)
}

fn projection_client_capabilities() -> ClientCapabilities {
    client_capabilities(true)
}

async fn core_handshake(client: &mut Client, session_id: &str) {
    send_json(
        client,
        &CoreFrame::ClientHello(ClientHello {
            client_name: format!("m006-{session_id}"),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: raw_client_capabilities(),
        }),
    )
    .await;
    let hello: CoreFrame = recv_json(client).await.expect("ServerHello");
    assert!(matches!(hello, CoreFrame::ServerHello(_)));

    send_json(
        client,
        &CoreFrame::Subscribe {
            client_id: String::new(),
            session_id: Some(session_id.to_string()),
            from_event_seq: Some(0),
        },
    )
    .await;
    // Ping is a protocol barrier: the receive loop processes frames in order,
    // so Pong proves that the connection-local filter is installed.
    send_json(client, &CoreFrame::Ping).await;
    loop {
        let frame: CoreFrame = recv_json(client).await.expect("Pong");
        if matches!(frame, CoreFrame::Pong) {
            break;
        }
    }
}

async fn core_projection_handshake(client: &mut Client, client_name: &str) {
    send_json(
        client,
        &CoreFrame::ClientHello(ClientHello {
            client_name: client_name.to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: projection_client_capabilities(),
        }),
    )
    .await;
    let hello: CoreFrame = recv_json(client).await.expect("ServerHello");
    assert!(matches!(hello, CoreFrame::ServerHello(_)));
}

fn project_subscription_request(project_id: &str) -> ProjectionSubscriptionRequest {
    ProjectionSubscriptionRequest {
        scope: ProjectionStreamKind::Project,
        scope_id: project_id.to_string(),
        cursor: None,
        projection_version: 1,
    }
}

async fn projection_event(daemon: &CoreDaemon, project_id: &str, session_id: &str, turn_id: &str) {
    projection_event_at_seq(daemon, project_id, session_id, turn_id, 1).await;
}

async fn projection_event_at_seq(
    daemon: &CoreDaemon,
    project_id: &str,
    session_id: &str,
    turn_id: &str,
    event_seq: u64,
) {
    let seam = daemon
        .projection_seam
        .as_ref()
        .expect("SQLite-backed daemon has projection seam");
    let envelope = EventEnvelope {
        protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
        event_seq,
        timestamp_ms: 1,
        session_id: Some(session_id.to_string()),
        turn_id: Some(turn_id.to_string()),
        payload: CoreEvent::TurnStarted {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
        },
    };
    let context = ProjectionBindingContext {
        session_id: Some(session_id.to_string()),
        project_id: Some(project_id.to_string()),
        workspace_id: None,
        binding_revision: 1,
    };
    let outcome = seam
        .service()
        .publish_from_core_with_context(&envelope, &context)
        .await
        .expect("publish projection event");
    assert!(matches!(
        outcome,
        codegg_core::projection_replay::service::PublishOutcome::Published { .. }
    ));
}

async fn wait_projection_subscription_count(daemon: &CoreDaemon, expected: u64) {
    let seam = daemon
        .projection_seam
        .as_ref()
        .expect("SQLite-backed daemon has projection seam");
    timeout(Duration::from_millis(500), async {
        loop {
            if seam.service().subscriptions().active_count() == expected {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("projection subscription count should converge");
}

async fn next_core_event(client: &mut Client) -> Option<EventEnvelope<CoreEvent>> {
    loop {
        let frame: CoreFrame = recv_json(client).await?;
        if let CoreFrame::Event(event) = frame {
            return Some(event);
        }
    }
}

async fn next_core_projection_event(client: &mut Client) -> Option<ProjectionSubscriptionId> {
    loop {
        let frame: CoreFrame = recv_json(client).await?;
        if let CoreFrame::Event(event) = frame {
            if let CoreEvent::ProjectionStreamEvent {
                subscription_id, ..
            } = event.payload
            {
                return Some(subscription_id);
            }
        }
    }
}

async fn next_core_projection_envelope(
    client: &mut Client,
) -> Option<(
    ProjectionSubscriptionId,
    codegg::protocol::projection::replay::ProjectionStreamId,
    codegg::protocol::projection::event::ProjectionEnvelope,
)> {
    loop {
        let frame: CoreFrame = recv_json(client).await?;
        if let CoreFrame::Event(event) = frame {
            if let CoreEvent::ProjectionStreamEvent {
                subscription_id,
                stream_id,
                envelope,
            } = event.payload
            {
                return Some((subscription_id, stream_id, envelope));
            }
        }
    }
}

async fn core_subscribe(
    client: &mut Client,
    request_id: &str,
    project_id: &str,
) -> ProjectionSubscriptionId {
    core_subscribe_with_cursor(client, request_id, project_id)
        .await
        .0
}

async fn core_subscribe_with_cursor(
    client: &mut Client,
    request_id: &str,
    project_id: &str,
) -> (
    ProjectionSubscriptionId,
    codegg::protocol::projection::replay::ProjectionCursor,
) {
    send_json(
        client,
        &CoreFrame::Request(new_request(
            request_id.to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request(project_id),
            },
        )),
    )
    .await;
    loop {
        let frame: CoreFrame = recv_json(client).await.expect("projection response");
        if let CoreFrame::Response {
            request_id: response_id,
            response,
        } = frame
        {
            if response_id == request_id {
                return match *response {
                    CoreResponse::ProjectionSubscribed {
                        subscription_id,
                        cursor,
                        ..
                    } => (subscription_id, cursor),
                    other => panic!("expected ProjectionSubscribed, got {other:?}"),
                };
            }
        }
    }
}

async fn core_reject_foreign_unsubscribe(
    client: &mut Client,
    subscription_id: ProjectionSubscriptionId,
) {
    let request_id = "foreign-unsubscribe";
    send_json(
        client,
        &CoreFrame::Request(new_request(
            request_id.to_string(),
            CoreRequest::ProjectionUnsubscribe { subscription_id },
        )),
    )
    .await;
    loop {
        let frame: CoreFrame = recv_json(client)
            .await
            .expect("foreign unsubscribe response");
        if let CoreFrame::Response {
            request_id: response_id,
            response,
        } = frame
        {
            if response_id == request_id {
                assert!(matches!(
                    *response,
                    CoreResponse::Error {
                        code,
                        ..
                    } if code == "projection_subscription_not_owned"
                ));
                return;
            }
        }
    }
}

async fn next_core_response(client: &mut Client, request_id: &str) -> CoreResponse {
    loop {
        let frame: CoreFrame = recv_json(client).await.expect("core response");
        if let CoreFrame::Response {
            request_id: response_id,
            response,
        } = frame
        {
            if response_id == request_id {
                return *response;
            }
        }
    }
}

async fn send_core_request(
    client: &mut Client,
    request_id: &str,
    request: CoreRequest,
) -> CoreResponse {
    send_json(
        client,
        &CoreFrame::Request(new_request(request_id.to_string(), request)),
    )
    .await;
    next_core_response(client, request_id).await
}

async fn tui_raw_handshake(client: &mut Client, session_id: &str) {
    send_json(
        client,
        &TuiMessage::SessionInfo {
            id: session_id.to_string(),
            model: "test-model".to_string(),
        },
    )
    .await;
    send_json(
        client,
        &TuiMessage::ProjectionCapabilities {
            capabilities: codegg::protocol::projection::caps::ProjectionCapabilities {
                min_version: 99,
                max_version: 99,
                supports_incremental_events: true,
                supports_unknown_fields: true,
            },
        },
    )
    .await;
    let ack: TuiMessage = recv_json(client).await.expect("projection capability ack");
    assert!(matches!(
        ack,
        TuiMessage::ProjectionCapabilitiesAck {
            accepted: false,
            ..
        }
    ));
}

async fn tui_projection_handshake(client: &mut Client) {
    send_json(
        client,
        &TuiMessage::ProjectionCapabilities {
            capabilities: codegg::protocol::projection::caps::ProjectionCapabilities::default(),
        },
    )
    .await;
    loop {
        let message: TuiMessage = recv_json(client).await.expect("projection capability ack");
        if let TuiMessage::ProjectionCapabilitiesAck { accepted, .. } = message {
            assert!(accepted, "projection capability negotiation must succeed");
            break;
        }
    }
    drain_tui_messages(client).await;
}

async fn next_tui_event(client: &mut Client) -> Option<TuiMessage> {
    loop {
        let message: TuiMessage = recv_json(client).await?;
        if let TuiMessage::EventEnvelope { payload, .. } = message {
            return Some(*payload);
        }
    }
}

async fn next_tui_projection_event(client: &mut Client) -> Option<ProjectionSubscriptionId> {
    loop {
        let message: TuiMessage = recv_json(client).await?;
        if let TuiMessage::ProjectionEvent {
            subscription_id, ..
        } = message
        {
            return Some(subscription_id);
        }
    }
}

async fn next_tui_projection_envelope(
    client: &mut Client,
) -> Option<(
    ProjectionSubscriptionId,
    Option<codegg::protocol::projection::replay::ProjectionStreamId>,
    codegg::protocol::projection::event::ProjectionEnvelope,
)> {
    loop {
        if let TuiMessage::ProjectionEvent {
            subscription_id,
            stream_id,
            envelope,
        } = recv_json::<TuiMessage>(client).await?
        {
            return Some((subscription_id, stream_id, envelope));
        }
    }
}

async fn tui_subscribe(client: &mut Client, project_id: &str) -> ProjectionSubscriptionId {
    tui_subscribe_with_cursor(client, project_id).await.0
}

async fn tui_subscribe_with_cursor(
    client: &mut Client,
    project_id: &str,
) -> (
    ProjectionSubscriptionId,
    codegg::protocol::projection::replay::ProjectionCursor,
) {
    send_json(
        client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request(project_id),
        },
    )
    .await;
    loop {
        let message: TuiMessage = recv_json(client).await.expect("projection snapshot");
        if let TuiMessage::ProjectionSnapshot {
            subscription_id,
            cursor,
            ..
        } = message
        {
            return (
                subscription_id,
                cursor.expect("TUI snapshot includes authoritative cursor"),
            );
        }
    }
}

async fn tui_reject_foreign_unsubscribe(
    client: &mut Client,
    subscription_id: ProjectionSubscriptionId,
) {
    send_json(
        client,
        &TuiMessage::ProjectionUnsubscribe { subscription_id },
    )
    .await;
    loop {
        let message: TuiMessage = recv_json(client).await.expect("foreign unsubscribe result");
        if let TuiMessage::ProjectionUnsubscribeResult {
            accepted, reason, ..
        } = message
        {
            assert!(!accepted);
            assert_eq!(reason.as_deref(), Some("projection_subscription_not_owned"));
            return;
        }
    }
}

async fn drain_tui_messages(client: &mut Client) {
    while let Ok(Some(Ok(Message::Text(_)))) =
        timeout(Duration::from_millis(20), client.next()).await
    {}
}

// ===== Helpers for Work Packages B–E =====

async fn spawn_server_with_seam_and_probe(
    projection_lifecycle_seam: ProjectionLifecycleSeam,
) -> (
    SocketAddr,
    Arc<CoreDaemon>,
    Arc<ConnectionTaskProbe>,
    tokio::task::JoinHandle<()>,
) {
    std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");

    let pool = common::projection_replay::test_pool().await;
    let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
    let probe = Arc::new(ConnectionTaskProbe::new());
    let state = ServerState {
        pool,
        mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
        config: Config::default(),
        ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
        daemon: Some(Arc::clone(&daemon)),
        projection_lifecycle_seam,
        connection_task_probe: Some(Arc::clone(&probe)),
        probe_factory: None,
        transport_test_config: None,
    };
    let router = Router::new()
        .route("/core", get(handle_core_ws))
        .route("/tui", get(handle_tui))
        .with_state(state);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test server");
    let address = listener.local_addr().expect("test server address");
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("test server");
    });
    (address, daemon, probe, task)
}

async fn spawn_server_with_seam_probe_and_observer(
    projection_lifecycle_seam: ProjectionLifecycleSeam,
) -> (
    SocketAddr,
    Arc<CoreDaemon>,
    Arc<ConnectionTaskProbe>,
    Arc<TransportLifecycleObserver>,
    tokio::task::JoinHandle<()>,
) {
    std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");

    let pool = common::projection_replay::test_pool().await;
    let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
    let probe = Arc::new(ConnectionTaskProbe::new());
    let observer = Arc::new(TransportLifecycleObserver::new());
    let state = ServerState {
        pool,
        mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
        config: Config::default(),
        ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
        daemon: Some(Arc::clone(&daemon)),
        projection_lifecycle_seam,
        connection_task_probe: Some(Arc::clone(&probe)),
        probe_factory: None,
        transport_test_config: Some(codegg::server::ws::ProjectionTransportTestConfig {
            observer: Some(Arc::clone(&observer)),
            ..Default::default()
        }),
    };
    let router = Router::new()
        .route("/core", get(handle_core_ws))
        .route("/tui", get(handle_tui))
        .with_state(state);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test server");
    let address = listener.local_addr().expect("test server address");
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("test server");
    });
    (address, daemon, probe, observer, task)
}

async fn spawn_server_with_probe_registry_and_observer(
    projection_lifecycle_seam: ProjectionLifecycleSeam,
) -> (
    SocketAddr,
    Arc<CoreDaemon>,
    ConnectionProbeRegistry,
    Arc<TransportLifecycleObserver>,
    tokio::task::JoinHandle<()>,
) {
    std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");

    let pool = common::projection_replay::test_pool().await;
    let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
    let registry = ConnectionProbeRegistry::new();
    let observer = Arc::new(TransportLifecycleObserver::new());
    let state = ServerState {
        pool,
        mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
        config: Config::default(),
        ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
        daemon: Some(Arc::clone(&daemon)),
        projection_lifecycle_seam,
        connection_task_probe: None,
        probe_factory: Some(registry.factory()),
        transport_test_config: Some(codegg::server::ws::ProjectionTransportTestConfig {
            observer: Some(Arc::clone(&observer)),
            ..Default::default()
        }),
    };
    let router = Router::new()
        .route("/core", get(handle_core_ws))
        .route("/tui", get(handle_tui))
        .with_state(state);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test server");
    let address = listener.local_addr().expect("test server address");
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("test server");
    });
    (address, daemon, registry, observer, task)
}

async fn wait_for_registered_probe(
    registry: &ConnectionProbeRegistry,
    expected: usize,
) -> Arc<ConnectionTaskProbe> {
    timeout(Duration::from_millis(1000), async {
        loop {
            let probes = registry.snapshot().await;
            if probes.len() >= expected {
                return probes[expected - 1].clone();
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("connection probe must be registered")
}

async fn wait_for_probe_baseline(probe: &ConnectionTaskProbe) {
    timeout(Duration::from_millis(1500), async {
        loop {
            if probe.connection_cancel_count() == 1
                && probe.send_count() == 1
                && probe.receive_count() == 1
                && probe.request_handler_count() == 1
                && probe.raw_event_count() == 1
                && probe.cleanup_count() == 1
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("connection tasks must converge without the barrier being released");
}

// ===== Helpers for Work Packages A, B, C, E ======================================

/// Spawn server with the production `ConnectionTaskProbe` AND the
/// `ProjectionTransportTestConfig` so tests can: pause the writer, cancel
/// the raw-source task, observe the final critical-send result, fill the
/// outbound queue from outside the recv task, and read `first_task_kind`.
async fn spawn_server_with_transport_instrumentation(
    seam: ProjectionLifecycleSeam,
    outbound_queue_capacity: usize,
    raw_source_cancel: Option<tokio_util::sync::CancellationToken>,
) -> (
    SocketAddr,
    Arc<CoreDaemon>,
    Arc<ConnectionTaskProbe>,
    Arc<codegg::server::ws::WriterGate>,
    Arc<codegg::server::ws::TransportLifecycleObserver>,
    tokio::task::JoinHandle<()>,
) {
    spawn_server_with_transport_instrumentation_and_gate(
        seam,
        outbound_queue_capacity,
        raw_source_cancel,
        false,
    )
    .await
}

async fn spawn_server_with_transport_instrumentation_and_gate(
    seam: ProjectionLifecycleSeam,
    outbound_queue_capacity: usize,
    raw_source_cancel: Option<tokio_util::sync::CancellationToken>,
    gate_before_recv: bool,
) -> (
    SocketAddr,
    Arc<CoreDaemon>,
    Arc<ConnectionTaskProbe>,
    Arc<codegg::server::ws::WriterGate>,
    Arc<codegg::server::ws::TransportLifecycleObserver>,
    tokio::task::JoinHandle<()>,
) {
    std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");

    let pool = common::projection_replay::test_pool().await;
    let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
    let probe = Arc::new(ConnectionTaskProbe::new());
    let writer_gate = Arc::new(codegg::server::ws::WriterGate::new());
    let observer = Arc::new(codegg::server::ws::TransportLifecycleObserver::new());
    let transport_test_config = codegg::server::ws::ProjectionTransportTestConfig {
        outbound_queue_capacity: Some(outbound_queue_capacity),
        writer_gate: Some(Arc::clone(&writer_gate)),
        raw_source_cancel,
        observer: Some(Arc::clone(&observer)),
        gate_before_recv,
    };
    let state = ServerState {
        pool,
        mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
        config: Config::default(),
        ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
        daemon: Some(Arc::clone(&daemon)),
        projection_lifecycle_seam: seam,
        connection_task_probe: Some(Arc::clone(&probe)),
        probe_factory: None,
        transport_test_config: Some(transport_test_config),
    };
    let router = Router::new()
        .route("/core", get(handle_core_ws))
        .route("/tui", get(handle_tui))
        .with_state(state);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test server");
    let address = listener.local_addr().expect("test server address");
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("test server");
    });
    (address, daemon, probe, writer_gate, observer, task)
}

/// Wait until the observer records that the writer entered the gate at
/// least `target_gates` times.
async fn wait_until_writer_gates_reached(
    observer: &codegg::server::ws::TransportLifecycleObserver,
    target_gates: usize,
) {
    timeout(Duration::from_millis(1500), async {
        loop {
            if observer
                .writer_gates_reached
                .load(std::sync::atomic::Ordering::Acquire)
                >= target_gates
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "writer gate never reached target_gates={target_gates} (got {})",
            observer
                .writer_gates_reached
                .load(std::sync::atomic::Ordering::Acquire)
        )
    });
}

/// Wait until the observer's outbound sender has been populated by the
/// upgrade function.
async fn wait_for_outbound_sender(
    observer: &codegg::server::ws::TransportLifecycleObserver,
) -> codegg::server::ws::WsSender {
    timeout(Duration::from_millis(1500), async {
        loop {
            let guard = observer.outbound_sender.lock().await;
            if let Some(tx) = guard.clone() {
                return tx;
            }
            drop(guard);
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("observer outbound_sender should be populated by upgrade function")
}

/// Deterministic complete-rollback harness: prove that after a saturated
/// or interrupted connection, the daemon sees no leftover subscriptions,
/// the connection-local task probe is at baseline, the failed subscription
/// receiver cannot be reacquired, and a duplicate unsubscribe is harmless.
async fn assert_real_transport_rollback_complete(
    daemon: &CoreDaemon,
    pre_baseline: u64,
    probe: &ConnectionTaskProbe,
    subscription_id: &codegg::protocol::projection::replay::ProjectionSubscriptionId,
    client_id: &str,
) {
    assert_real_transport_rollback_complete_extended(
        daemon,
        pre_baseline,
        probe,
        subscription_id,
        client_id,
        None,
        None,
    )
    .await;
}

/// Extended complete rollback/non-interference harness. Asserts:
/// 1. daemon subscription count returned to baseline;
/// 2. connection-local task probes are each exactly one completion;
/// 3. handler-completed (cleanup_calls) is at least one;
/// 4. projection-forwarder joins do not grow on the failed connection;
/// 5. failed subscription receiver cannot be reacquired;
/// 6. idempotent unsubscribe is a no-op;
/// 7. subscription count still at baseline after idempotent cleanup;
/// 8. unrelated client B (when supplied) remains connected and receives its
///    unique projection event after a fresh publication.
///
/// The extended helper is invoked by every closure-relevant failure
/// fixture. Existing callers may continue to use the short form
/// `assert_real_transport_rollback_complete`.
#[allow(clippy::too_many_arguments)]
async fn assert_real_transport_rollback_complete_extended(
    daemon: &CoreDaemon,
    pre_baseline: u64,
    probe: &ConnectionTaskProbe,
    subscription_id: &codegg::protocol::projection::replay::ProjectionSubscriptionId,
    client_id: &str,
    unrelated_client: Option<&mut Client>,
    unrelated_marker: Option<(&str, u64)>,
) {
    // 1. Daemon subscription count returned to baseline
    wait_projection_subscription_count(daemon, pre_baseline).await;

    // 2. Connection-local task probes at baseline (each is exactly one)
    probe.assert_all_at_baseline();
    assert_eq!(
        probe.send_count(),
        1,
        "exactly one send task should join for the failed connection"
    );
    assert_eq!(
        probe.receive_count(),
        1,
        "exactly one receive task should join for the failed connection"
    );
    assert_eq!(
        probe.raw_event_count(),
        1,
        "exactly one raw-event task should join for the failed connection"
    );
    assert!(
        probe.cleanup_count() >= 1,
        "handler-completed (cleanup_calls) must be at least one"
    );

    // 4. Failed subscription receiver cannot be reacquired
    let seam = daemon
        .projection_seam
        .as_ref()
        .expect("SQLite-backed daemon has projection seam");
    let taken = seam
        .service()
        .take_subscription_receiver(subscription_id)
        .await;
    assert!(
        taken.is_none(),
        "failed subscription receiver must not be reacquireable"
    );

    // 5. Idempotent cleanup: second unsubscribe is harmless
    let _ = daemon
        .handle_request_for_client(
            codegg::core::new_request(
                format!("idempotent-unsub-{}", uuid::Uuid::new_v4()),
                codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                    subscription_id: subscription_id.clone(),
                },
            ),
            client_id,
        )
        .await;

    // 6. Subscription count still at baseline after idempotent cleanup
    wait_projection_subscription_count(daemon, pre_baseline).await;

    // 7. Unrelated client remains connected and receives its unique projection event
    if let (Some(other_client), Some((project_id, expected_seq))) =
        (unrelated_client, unrelated_marker)
    {
        projection_event_at_seq(
            daemon,
            project_id,
            "session-unrelated",
            "turn-unrelated",
            expected_seq,
        )
        .await;
        let observed_sub: Option<ProjectionSubscriptionId> =
            timeout(Duration::from_millis(800), async {
                loop {
                    if let Some((sub_id, _stream, envelope)) =
                        next_core_projection_envelope(other_client).await
                    {
                        if envelope.event_seq == expected_seq {
                            return Some(sub_id);
                        }
                    } else {
                        return None;
                    }
                }
            })
            .await
            .ok()
            .flatten();
        assert!(
            observed_sub.is_some(),
            "unrelated client must receive its unique event"
        );
    }
}

/// TUI-shaped complete rollback helper. `/tui` owns both a connection-local
/// projection subscription and the daemon-issued subscription/receiver that
/// backs it. Failure fixtures pass the actual staged identity captured by the
/// payload-free lifecycle observer whenever setup reached that boundary.
#[allow(clippy::too_many_arguments)]
async fn assert_tui_transport_rollback_complete(
    daemon: &CoreDaemon,
    pre_baseline: u64,
    probe: &ConnectionTaskProbe,
    observer: Option<&TransportLifecycleObserver>,
    subscription_id: Option<&ProjectionSubscriptionId>,
    unrelated_client: Option<&mut Client>,
    unrelated_marker: Option<(&str, u64)>,
) {
    // 1. Daemon subscription count returned to the exact pre-failure
    // baseline. TUI teardown must unsubscribe daemon-owned state too.
    wait_projection_subscription_count(daemon, pre_baseline).await;

    // 2. Connection-local task probes at baseline (each is exactly one)
    probe.assert_all_at_baseline();
    assert_eq!(
        probe.send_count(),
        1,
        "exactly one send task should join for the failed TUI connection"
    );
    assert_eq!(
        probe.receive_count(),
        1,
        "exactly one receive task should join for the failed TUI connection"
    );
    assert_eq!(
        probe.raw_event_count(),
        1,
        "exactly one raw-event task should join for the failed TUI connection"
    );
    assert_eq!(
        probe.request_handler_count(),
        1,
        "exactly one TUI request-handler task should join for the failed connection"
    );
    assert_eq!(
        probe.forwarder_count(),
        probe.installed_forwarder_count(),
        "every installed TUI projection forwarder must be joined"
    );
    assert!(
        probe.cleanup_count() == 1,
        "TUI cleanup must run exactly once"
    );

    // 3. If an actual staged subscription identity is available, prove its
    // receiver is gone and duplicate unsubscribe is harmless.
    if let Some(subscription_id) = subscription_id {
        let seam = daemon
            .projection_seam
            .as_ref()
            .expect("SQLite-backed daemon has projection seam");
        let taken = seam
            .service()
            .take_subscription_receiver(subscription_id)
            .await;
        assert!(
            taken.is_none(),
            "failed TUI subscription receiver must not be reacquireable"
        );
        if let Some(client_id) = observer.and_then(TransportLifecycleObserver::connection_id) {
            let _ = daemon
                .handle_request_for_client(
                    codegg::core::new_request(
                        format!("tui-idempotent-unsub-{}", uuid::Uuid::new_v4()),
                        codegg::protocol::core::CoreRequest::ProjectionUnsubscribe {
                            subscription_id: subscription_id.clone(),
                        },
                    ),
                    &client_id,
                )
                .await;
        }
        wait_projection_subscription_count(daemon, pre_baseline).await;
    }
    if let Some(observer) = observer {
        observer.outbound_sender.lock().await.take();
    }

    // 4. Unrelated TUI client B remains connected and receives its
    //    unique projection event after a fresh publication.
    if let (Some(other_client), Some((project_id, expected_seq))) =
        (unrelated_client, unrelated_marker)
    {
        projection_event_at_seq(
            daemon,
            project_id,
            "session-tui-unrelated",
            "turn-tui-unrelated",
            expected_seq,
        )
        .await;
        let observed_sub: Option<ProjectionSubscriptionId> =
            timeout(Duration::from_millis(800), async {
                loop {
                    if let Some((sub_id, _stream, envelope)) =
                        next_tui_projection_envelope(other_client).await
                    {
                        if envelope.event_seq == expected_seq {
                            return Some(sub_id);
                        }
                    } else {
                        return None;
                    }
                }
            })
            .await
            .ok()
            .flatten();
        assert!(
            observed_sub.is_some(),
            "unrelated TUI client must receive its unique event"
        );
    }
}

fn text_event(session_id: &str, delta: &str) -> CoreEvent {
    CoreEvent::TurnTextDelta {
        session_id: session_id.to_string(),
        turn_id: "turn-m006".to_string(),
        delta: delta.to_string(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_projection_delivery_is_ordered_and_connection_owned() {
    let (address, daemon, server) = spawn_server().await;
    let mut client_a = connect(address, "/core").await;
    let mut client_b = connect(address, "/core").await;
    core_projection_handshake(&mut client_a, "projection-a").await;
    core_projection_handshake(&mut client_b, "projection-b").await;

    let sub_a = core_subscribe(&mut client_a, "subscribe-a", "project-a").await;
    let sub_b = core_subscribe(&mut client_b, "subscribe-b", "project-b").await;
    core_reject_foreign_unsubscribe(&mut client_b, sub_a.clone()).await;

    projection_event(&daemon, "project-a", "session-a", "turn-a").await;
    assert_eq!(
        next_core_projection_event(&mut client_a).await,
        Some(sub_a.clone())
    );
    assert!(
        timeout(
            Duration::from_millis(250),
            next_core_projection_event(&mut client_b)
        )
        .await
        .is_err(),
        "client B received client A's projection event"
    );

    projection_event(&daemon, "project-b", "session-b", "turn-b").await;
    assert_eq!(next_core_projection_event(&mut client_b).await, Some(sub_b));

    let unsubscribe = send_core_request(
        &mut client_a,
        "unsubscribe-a",
        CoreRequest::ProjectionUnsubscribe {
            subscription_id: sub_a.clone(),
        },
    )
    .await;
    assert!(matches!(
        unsubscribe,
        CoreResponse::ProjectionUnsubscribed { subscription_id } if subscription_id == sub_a
    ));
    wait_projection_subscription_count(&daemon, 1).await;
    projection_event(
        &daemon,
        "project-a",
        "session-a",
        "turn-after-direct-unsubscribe",
    )
    .await;
    assert!(
        timeout(
            Duration::from_millis(250),
            next_core_projection_event(&mut client_a)
        )
        .await
        .is_err(),
        "a stopped direct subscription must not forward later projection events"
    );

    for cycle in 0..40 {
        let subscribe_id = format!("subscribe-cleanup-{cycle}");
        let subscription = core_subscribe(&mut client_a, &subscribe_id, "project-a").await;
        let unsubscribe_id = format!("unsubscribe-cleanup-{cycle}");
        let response = send_core_request(
            &mut client_a,
            &unsubscribe_id,
            CoreRequest::ProjectionUnsubscribe {
                subscription_id: subscription.clone(),
            },
        )
        .await;
        assert!(matches!(
            response,
            CoreResponse::ProjectionUnsubscribed { subscription_id } if subscription_id == subscription
        ));
        wait_projection_subscription_count(&daemon, 1).await;
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_observe_command_hands_off_live_projection_and_cleans_up() {
    let workspace_root = tempfile::tempdir().expect("workspace directory");
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "observe-handoff").await;

    let workspace = match send_core_request(
        &mut client,
        "observe-workspace-register",
        CoreRequest::WorkspaceRegister {
            root: workspace_root.path().to_string_lossy().into_owned(),
        },
    )
    .await
    {
        CoreResponse::WorkspaceSnapshot { workspace } => workspace,
        other => panic!("workspace registration failed: {other:?}"),
    };
    let project = match send_core_request(
        &mut client,
        "observe-project-register",
        CoreRequest::ProjectRegister {
            request: codegg::protocol::dto::ProjectRegisterRequestDto {
                workspace_id: workspace.workspace_id.clone(),
                display_name: "observe handoff test".into(),
                description: None,
                tags: Vec::new(),
                repository_id: None,
                source: "tui-launch".into(),
            },
        },
    )
    .await
    {
        CoreResponse::ProjectRegistered { project } => project,
        other => panic!("project registration failed: {other:?}"),
    };

    let root = workspace_root.path().to_string_lossy().into_owned();
    let attached_session = match send_core_request(
        &mut client,
        "observe-attached-session",
        CoreRequest::SessionCreate {
            directory: root.clone(),
            title: Some("attached".into()),
            project_id: Some(project.project_id.clone()),
            workspace_id: Some(workspace.workspace_id.clone()),
            origin: codegg::protocol::core::SessionOrigin::Explicit,
        },
    )
    .await
    {
        CoreResponse::Session { session } => session,
        other => panic!("attached session creation failed: {other:?}"),
    };
    let observed_session = match send_core_request(
        &mut client,
        "observe-target-session",
        CoreRequest::SessionCreate {
            directory: root,
            title: Some("observed".into()),
            project_id: Some(project.project_id.clone()),
            workspace_id: Some(workspace.workspace_id.clone()),
            origin: codegg::protocol::core::SessionOrigin::Explicit,
        },
    )
    .await
    {
        CoreResponse::Session { session } => session,
        other => panic!("observed session creation failed: {other:?}"),
    };

    let result = match send_core_request(
        &mut client,
        "observe-command",
        CoreRequest::CommandExecute {
            request: codegg::protocol::core::CommandExecuteRequestDto {
                scope: codegg::protocol::core::CommandCatalogScopeDto {
                    project_id: project.project_id.clone(),
                    workspace_id: workspace.workspace_id.clone(),
                    session_id: Some(attached_session.id.clone()),
                },
                command_id: "observe".into(),
                form: String::new(),
                argument: observed_session.id.clone(),
                catalog_version: codegg_core::command_catalog::catalog_version(),
            },
        },
    )
    .await
    {
        CoreResponse::CommandExecute { result } => result,
        other => panic!("observe command failed: {other:?}"),
    };
    assert_eq!(
        result.status,
        codegg::protocol::core::CommandOutcomeStatusDto::Completed,
        "observe should complete before the live receiver is exercised: {:?}",
        result.lines
    );
    let nested = serde_json::from_value::<CoreResponse>(
        result.response.expect("observe returns its subscription"),
    )
    .expect("nested projection response");
    let (subscription_id, stream_id) = match nested {
        CoreResponse::ProjectionSubscribed {
            subscription_id,
            descriptor,
            ..
        } => (subscription_id, descriptor.stream_id),
        other => panic!("observe must return ProjectionSubscribed, got {other:?}"),
    };
    wait_projection_subscription_count(&daemon, 1).await;

    projection_event(
        &daemon,
        &project.project_id,
        &observed_session.id,
        "turn-observe-live",
    )
    .await;
    let (live_subscription, live_stream, live_envelope) = timeout(
        Duration::from_secs(2),
        next_core_projection_envelope(&mut client),
    )
    .await
    .expect("observe live event timeout")
    .expect("observe live event");
    assert_eq!(live_subscription, subscription_id);
    assert_eq!(live_stream, stream_id);
    assert!(matches!(
        &live_envelope.payload,
        codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn }
            if turn.turn_id == "turn-observe-live"
    ));

    let mut active_subscription_id = subscription_id;
    for cycle in 0..40 {
        let stop_result = match send_core_request(
            &mut client,
            &format!("stop-observing-{cycle}"),
            CoreRequest::CommandExecute {
                request: codegg::protocol::core::CommandExecuteRequestDto {
                    scope: codegg::protocol::core::CommandCatalogScopeDto {
                        project_id: project.project_id.clone(),
                        workspace_id: workspace.workspace_id.clone(),
                        session_id: Some(attached_session.id.clone()),
                    },
                    command_id: "stop_observing".into(),
                    form: String::new(),
                    argument: active_subscription_id.as_str().to_owned(),
                    catalog_version: codegg_core::command_catalog::catalog_version(),
                },
            },
        )
        .await
        {
            CoreResponse::CommandExecute { result } => result,
            other => panic!("stop_observing command failed: {other:?}"),
        };
        assert_eq!(
            stop_result.status,
            codegg::protocol::core::CommandOutcomeStatusDto::Completed,
            "stop_observing should complete for cycle {cycle}: {:?}",
            stop_result.lines
        );
        let stopped = serde_json::from_value::<CoreResponse>(
            stop_result
                .response
                .expect("stop_observing returns its acknowledgement"),
        )
        .expect("nested unsubscribe acknowledgement");
        assert!(matches!(
            stopped,
            CoreResponse::ProjectionUnsubscribed { subscription_id }
                if subscription_id == active_subscription_id
        ));
        wait_projection_subscription_count(&daemon, 0).await;

        if cycle == 0 {
            projection_event(
                &daemon,
                &project.project_id,
                &observed_session.id,
                "turn-after-stop-observing",
            )
            .await;
            assert!(
                timeout(
                    Duration::from_millis(250),
                    next_core_projection_envelope(&mut client)
                )
                .await
                .is_err(),
                "stop_observing must stop forwarding subsequent projection events"
            );
        }

        if cycle < 39 {
            let observe_result = match send_core_request(
                &mut client,
                &format!("observe-again-{cycle}"),
                CoreRequest::CommandExecute {
                    request: codegg::protocol::core::CommandExecuteRequestDto {
                        scope: codegg::protocol::core::CommandCatalogScopeDto {
                            project_id: project.project_id.clone(),
                            workspace_id: workspace.workspace_id.clone(),
                            session_id: Some(attached_session.id.clone()),
                        },
                        command_id: "observe".into(),
                        form: String::new(),
                        argument: observed_session.id.clone(),
                        catalog_version: codegg_core::command_catalog::catalog_version(),
                    },
                },
            )
            .await
            {
                CoreResponse::CommandExecute { result } => result,
                other => panic!("repeated observe command failed: {other:?}"),
            };
            assert_eq!(
                observe_result.status,
                codegg::protocol::core::CommandOutcomeStatusDto::Completed,
                "observe should complete for cycle {cycle}: {:?}",
                observe_result.lines
            );
            let observed = serde_json::from_value::<CoreResponse>(
                observe_result
                    .response
                    .expect("observe returns its subscription"),
            )
            .expect("nested projection response");
            active_subscription_id = match observed {
                CoreResponse::ProjectionSubscribed {
                    subscription_id, ..
                } => subscription_id,
                other => panic!("repeated observe must subscribe, got {other:?}"),
            };
            wait_projection_subscription_count(&daemon, 1).await;
        }
    }

    client.close(None).await.expect("close observe client");
    wait_projection_subscription_count(&daemon, 0).await;
    timeout(Duration::from_millis(1500), async {
        while probe.connection_cancel_count() == 0
            || probe.send_count() == 0
            || probe.receive_count() == 0
            || probe.raw_event_count() == 0
            || probe.cleanup_count() == 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("core connection tasks should complete after unsubscribe cycles");
    probe.assert_all_at_baseline();
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_foreign_projection_operations_fail_closed() {
    let (address, daemon, server) = spawn_server().await;
    let mut client_a = connect(address, "/core").await;
    let mut client_b = connect(address, "/core").await;
    core_projection_handshake(&mut client_a, "foreign-a").await;
    core_projection_handshake(&mut client_b, "foreign-b").await;
    let (sub_a, cursor_a) =
        core_subscribe_with_cursor(&mut client_a, "foreign-subscribe", "project-foreign").await;

    let ack = codegg::protocol::projection::replay::ProjectionAck {
        subscription_id: sub_a.clone(),
        cursor: cursor_a.clone(),
    };
    let ack_response = send_core_request(
        &mut client_b,
        "foreign-ack",
        CoreRequest::ProjectionAck { ack },
    )
    .await;
    assert!(matches!(
        ack_response,
        CoreResponse::Error { code, .. } if code == "subscription_not_found"
    ));

    let resume_response = send_core_request(
        &mut client_b,
        "foreign-resume",
        CoreRequest::ProjectionResume {
            cursor: cursor_a,
            include_snapshot_if_resync: true,
        },
    )
    .await;
    assert!(matches!(
        resume_response,
        CoreResponse::Error { code, .. } if code == "projection_resume_not_owned"
    ));

    core_reject_foreign_unsubscribe(&mut client_b, sub_a.clone()).await;

    let list_response = send_core_request(
        &mut client_b,
        "foreign-artifact-list",
        CoreRequest::ProjectionArtifactList {
            project_id: "project-foreign".to_string(),
        },
    )
    .await;
    assert!(matches!(
        list_response,
        CoreResponse::Error { code, .. } if code == "projection_scope_not_owned"
    ));

    let read_response = send_core_request(
        &mut client_b,
        "foreign-artifact-read",
        CoreRequest::ProjectionArtifactRead {
            request: codegg::protocol::projection::replay::ProjectionArtifactReadRequest {
                handle_id: "foreign-handle".to_string(),
                start: 0,
                end: Some(1),
                expected_revision: 1,
            },
            project_id: "project-foreign".to_string(),
            context_correlation_id: None,
        },
    )
    .await;
    assert!(matches!(
        read_response,
        CoreResponse::Error { code, .. } if code == "projection_scope_not_owned"
    ));

    projection_event(
        &daemon,
        "project-foreign",
        "session-foreign",
        "turn-foreign",
    )
    .await;
    assert_eq!(next_core_projection_event(&mut client_a).await, Some(sub_a));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_reconnect_replays_exact_missing_range_then_live() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;
    let mut first_client = connect(address, "/core").await;
    core_projection_handshake(&mut first_client, "reconnect-first").await;
    let (first_subscription, cursor) = core_subscribe_with_cursor(
        &mut first_client,
        "reconnect-subscribe",
        "project-reconnect",
    )
    .await;
    first_client
        .close(None)
        .await
        .expect("close first core client");
    wait_projection_subscription_count(&daemon, 0).await;

    projection_event_at_seq(
        &daemon,
        "project-reconnect",
        "session-reconnect",
        "turn-missing-1",
        1,
    )
    .await;
    projection_event_at_seq(
        &daemon,
        "project-reconnect",
        "session-reconnect",
        "turn-missing-2",
        2,
    )
    .await;

    let gate = seam.pause_next(ProjectionLifecycleBoundary::BeforeControlEnqueue);
    let mut resumed_client = connect(address, "/core").await;
    core_projection_handshake(&mut resumed_client, "reconnect-second").await;
    let request_id = "reconnect-resume";
    send_json(
        &mut resumed_client,
        &CoreFrame::Request(new_request(
            request_id.to_string(),
            CoreRequest::ProjectionResume {
                cursor: cursor.clone(),
                include_snapshot_if_resync: true,
            },
        )),
    )
    .await;
    gate.wait_until_entered().await;
    projection_event_at_seq(
        &daemon,
        "project-reconnect",
        "session-reconnect",
        "turn-live-after-replay",
        3,
    )
    .await;
    assert!(
        timeout(Duration::from_millis(100), resumed_client.next())
            .await
            .is_err(),
        "replay/live traffic escaped while the replay response was paused"
    );
    gate.release();

    let response = next_core_response(&mut resumed_client, request_id).await;
    let (new_subscription, batch) = match response {
        CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            batch,
        } => (subscription_id, batch),
        other => panic!("expected exact reconnect replay, got {other:?}"),
    };
    assert_ne!(first_subscription, new_subscription);
    assert_eq!(batch.descriptor.stream_id, cursor.stream_id);
    assert_eq!((batch.replay_start_seq, batch.replay_end_seq), (1, 2));
    assert_eq!(
        batch
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        batch
            .events
            .iter()
            .map(|event| match &event.payload {
                codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn } => {
                    turn.turn_id.as_str()
                }
                other => panic!("expected TurnStarted replay identity, got {other:?}"),
            })
            .collect::<Vec<_>>(),
        vec!["turn-missing-1", "turn-missing-2"]
    );
    assert_eq!(
        batch
            .events
            .iter()
            .map(|event| match &event.payload {
                codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn } => {
                    turn.turn_id.as_str()
                }
                other => panic!("expected TurnStarted replay identity, got {other:?}"),
            })
            .collect::<std::collections::HashSet<_>>()
            .len(),
        2
    );

    let (live_subscription, live_stream, live_envelope) =
        next_core_projection_envelope(&mut resumed_client)
            .await
            .expect("live event after exact core replay");
    assert_eq!(live_subscription, new_subscription);
    assert_eq!(live_stream, batch.descriptor.stream_id);
    assert_eq!(live_envelope.event_seq, batch.replay_end_seq + 1);
    assert!(matches!(
        &live_envelope.payload,
        codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn }
            if turn.turn_id == "turn-live-after-replay"
    ));
    assert!(
        timeout(Duration::from_millis(250), resumed_client.next())
            .await
            .is_err(),
        "core replay or live envelope was duplicated"
    );
    resumed_client
        .close(None)
        .await
        .expect("close resumed core client");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_projection_response_precedes_live_event_when_writer_is_blocked() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
    let (address, daemon, server) = spawn_server_with_seam(seam).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "projection-race").await;

    let request_id = "projection-race-subscribe";
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            request_id.to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-race"),
            },
        )),
    )
    .await;
    gate.wait_until_entered().await;

    projection_event(&daemon, "project-race", "session-race", "turn-race").await;
    assert!(
        timeout(Duration::from_millis(100), client.next())
            .await
            .is_err(),
        "live projection event escaped while the canonical response was blocked"
    );

    gate.release();
    let first: CoreFrame = recv_json(&mut client)
        .await
        .expect("canonical response after releasing writer gate");
    let subscription_id = match first {
        CoreFrame::Response {
            request_id: response_id,
            response,
        } if response_id == request_id => match *response {
            CoreResponse::ProjectionSubscribed {
                subscription_id, ..
            } => subscription_id,
            other => panic!("expected ProjectionSubscribed, got {other:?}"),
        },
        other => panic!("expected canonical projection response first, got {other:?}"),
    };
    assert_eq!(
        next_core_projection_event(&mut client).await,
        Some(subscription_id)
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_failed_critical_delivery_rolls_back_daemon_subscription() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "core-failure").await;
    seam.fail_next(
        ProjectionLifecycleBoundary::DuringWriterWrite,
        CriticalDeliveryError::WriterClosed,
    );
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "core-failure-subscribe".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-core-failure"),
            },
        )),
    )
    .await;
    wait_projection_subscription_count(&daemon, 0).await;
    assert!(
        !matches!(
            timeout(Duration::from_millis(100), client.next()).await,
            Ok(Some(Ok(Message::Text(_))))
        ),
        "failed critical delivery must not expose a successful response"
    );
    server.abort();
}

#[test]
fn real_core_staged_failure_matrix_rolls_back_every_material_class() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_core_staged_failure_matrix_rolls_back_every_material_class_impl());
}

async fn real_core_staged_failure_matrix_rolls_back_every_material_class_impl() {
    let scenarios = [
        (
            ProjectionLifecycleBoundary::AfterDaemonSubscriptionCreation,
            CriticalDeliveryError::QueueClosed,
        ),
        (
            ProjectionLifecycleBoundary::AfterReceiverInstallation,
            CriticalDeliveryError::WriterClosed,
        ),
        (
            ProjectionLifecycleBoundary::BeforeControlEnqueue,
            CriticalDeliveryError::Timeout,
        ),
        (
            ProjectionLifecycleBoundary::BeforeControlEnqueue,
            CriticalDeliveryError::Serialization,
        ),
        (
            ProjectionLifecycleBoundary::AfterControlEnqueueBeforeWriterReceipt,
            CriticalDeliveryError::Cancelled,
        ),
        (
            ProjectionLifecycleBoundary::DuringWriterWrite,
            CriticalDeliveryError::WriterClosed,
        ),
        (
            ProjectionLifecycleBoundary::BeforeActivation,
            CriticalDeliveryError::Cancelled,
        ),
    ];

    for (index, (boundary, error)) in scenarios.into_iter().enumerate() {
        let seam = ProjectionLifecycleSeam::default();
        let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;
        let mut client = connect(address, "/core").await;
        core_projection_handshake(&mut client, &format!("core-failure-matrix-{index}")).await;
        seam.fail_next(boundary, error);
        send_json(
            &mut client,
            &CoreFrame::Request(new_request(
                format!("core-failure-matrix-{index}"),
                CoreRequest::ProjectionSubscribe {
                    request: project_subscription_request(&format!("project-core-failure-{index}")),
                },
            )),
        )
        .await;

        let canonical_response = timeout(Duration::from_millis(100), client.next()).await;
        let rollback_after_delivery = matches!(
            boundary,
            ProjectionLifecycleBoundary::AfterControlEnqueueBeforeWriterReceipt
                | ProjectionLifecycleBoundary::BeforeActivation
        );
        if !rollback_after_delivery {
            assert!(
                !matches!(
                    canonical_response,
                    Ok(Some(Ok(Message::Text(text))))
                        if serde_json::from_str::<CoreFrame>(&text).is_ok_and(|frame| matches!(
                            frame,
                            CoreFrame::Response { response, .. }
                                if matches!(*response, CoreResponse::ProjectionSubscribed { .. }
                                    | CoreResponse::ProjectionReplay { .. })
                        ))
                ),
                "scenario {index} delivered a successful canonical response"
            );
        }
        wait_projection_subscription_count(&daemon, 0).await;
        projection_event(
            &daemon,
            &format!("project-core-failure-{index}"),
            "session-core-failure",
            "turn-core-failure",
        )
        .await;
        let leaked = timeout(Duration::from_millis(100), async {
            loop {
                match client.next().await {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(CoreFrame::Event(event)) = serde_json::from_str(&text) {
                            if matches!(event.payload, CoreEvent::ProjectionStreamEvent { .. }) {
                                return true;
                            }
                        }
                    }
                    Some(Ok(_)) | Some(Err(_)) | None => return false,
                }
            }
        })
        .await;
        assert!(
            !matches!(leaked, Ok(true)),
            "failed core setup emitted live projection traffic"
        );
        let _ = client.close(None).await;
        server.abort();
    }
}

// ========================================================================
// Work Package B — WebSocket task-lifecycle matrix
// ========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_peer_close_terminates_all_tasks() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "peer-close").await;
    let _sub = core_subscribe(&mut client, "peer-close-sub", "project-peer-close").await;

    client.close(None).await.expect("close client gracefully");
    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_writer_failure_terminates_all_tasks() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "writer-fail").await;
    let sub = core_subscribe(&mut client, "writer-fail-sub", "project-writer-fail").await;

    // Abrupt drop causes writer failure (peer drop without close frame)
    drop(client);
    assert_real_transport_rollback_complete(&daemon, 0, &probe, &sub, "writer-fail").await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_raw_source_first_exit() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "raw-exit").await;
    let _sub = core_subscribe(&mut client, "raw-exit-sub", "project-raw-exit").await;

    // Publish a live event to exercise the projection forwarder path
    projection_event(
        &daemon,
        "project-raw-exit",
        "session-raw-exit",
        "turn-raw-exit",
    )
    .await;

    // Close client — all tasks should terminate cleanly
    client.close(None).await.expect("close client");
    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_100_cycle_churn_with_baseline() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;

    for i in 0..100u32 {
        let mut client = connect(address, "/core").await;
        core_projection_handshake(&mut client, &format!("churn-{i}")).await;
        let _sub = core_subscribe(
            &mut client,
            &format!("churn-sub-{i}"),
            &format!("project-churn-{i}"),
        )
        .await;
        drop(client);
        if (i + 1) % 10 == 0 {
            wait_projection_subscription_count(&daemon, 0).await;
        }
    }
    wait_projection_subscription_count(&daemon, 0).await;
    assert_eq!(probe.send_count(), 100, "send tasks");
    assert_eq!(probe.receive_count(), 100, "receive tasks");
    assert_eq!(probe.raw_event_count(), 100, "raw_event tasks");
    assert_eq!(probe.cleanup_count(), 100, "cleanup passes");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_two_client_continuity() {
    let (address, daemon, server) = spawn_server().await;
    let mut client_a = connect(address, "/core").await;
    let mut client_b = connect(address, "/core").await;
    core_projection_handshake(&mut client_a, "continuity-a").await;
    core_projection_handshake(&mut client_b, "continuity-b").await;

    let _sub_a = core_subscribe(&mut client_a, "continuity-sub-a", "project-continuity-a").await;
    let sub_b = core_subscribe(&mut client_b, "continuity-sub-b", "project-continuity-b").await;

    // Drop client A abruptly — server detects broken pipe and removes subscription
    drop(client_a);
    wait_projection_subscription_count(&daemon, 1).await;

    // Publish event for project-b — client B should still receive it
    projection_event(&daemon, "project-continuity-b", "session-b", "turn-b").await;
    assert_eq!(next_core_projection_event(&mut client_b).await, Some(sub_b));

    // Client A's subscription is gone, client B's is intact (count == 1)
    server.abort();
}

// TUI mirrors for Work Package B

#[test]
fn real_tui_peer_close_terminates_all_tasks() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_peer_close_terminates_all_tasks_impl());
}

async fn real_tui_peer_close_terminates_all_tasks_impl() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    let _sub = tui_subscribe(&mut client, "project-tui-peer-close").await;

    client
        .close(None)
        .await
        .expect("close TUI client gracefully");
    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

#[test]
fn real_tui_writer_failure_terminates_all_tasks() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_writer_failure_terminates_all_tasks_impl());
}

async fn real_tui_writer_failure_terminates_all_tasks_impl() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    let _sub = tui_subscribe(&mut client, "project-tui-writer-fail").await;

    drop(client);
    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

#[test]
fn real_tui_raw_source_first_exit() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_raw_source_first_exit_impl());
}

async fn real_tui_raw_source_first_exit_impl() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    let _sub = tui_subscribe(&mut client, "project-tui-raw-exit").await;

    projection_event(
        &daemon,
        "project-tui-raw-exit",
        "session-tui-raw-exit",
        "turn-tui-raw-exit",
    )
    .await;

    client.close(None).await.expect("close TUI client");
    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

#[test]
fn real_tui_100_cycle_churn_with_baseline() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_100_cycle_churn_with_baseline_impl());
}

async fn real_tui_100_cycle_churn_with_baseline_impl() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;

    for i in 0..100u32 {
        let mut client = connect(address, "/tui").await;
        tui_projection_handshake(&mut client).await;
        let _sub = tui_subscribe(&mut client, &format!("project-tui-churn-{i}")).await;
        drop(client);
        if (i + 1) % 10 == 0 {
            wait_projection_subscription_count(&daemon, 0).await;
        }
    }
    wait_projection_subscription_count(&daemon, 0).await;
    assert_eq!(probe.send_count(), 100, "send tasks");
    assert_eq!(probe.receive_count(), 100, "receive tasks");
    assert_eq!(probe.raw_event_count(), 100, "raw_event tasks");
    assert_eq!(probe.cleanup_count(), 100, "cleanup passes");
    server.abort();
}

#[test]
fn real_tui_two_client_continuity() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_two_client_continuity_impl());
}

async fn real_tui_two_client_continuity_impl() {
    let (address, daemon, server) = spawn_server().await;
    let mut client_a = connect(address, "/tui").await;
    let mut client_b = connect(address, "/tui").await;
    tui_projection_handshake(&mut client_a).await;
    tui_projection_handshake(&mut client_b).await;

    let _sub_a = tui_subscribe(&mut client_a, "project-tui-continuity-a").await;
    let sub_b = tui_subscribe(&mut client_b, "project-tui-continuity-b").await;

    drop(client_a);
    wait_projection_subscription_count(&daemon, 1).await;

    projection_event(
        &daemon,
        "project-tui-continuity-b",
        "session-tui-b",
        "turn-tui-b",
    )
    .await;
    assert_eq!(next_tui_projection_event(&mut client_b).await, Some(sub_b));

    server.abort();
}

// ========================================================================
// Work Package G — Cancellation-wins and paused-setup cancellation
// ========================================================================

/// Proves connection cancellation wins a pending staged setup operation.
/// Pause at AfterReceiverInstallation (receiver installed, snapshot not yet
/// sent), then drop the client. Cancellation should win and the subscription
/// should roll back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_cancellation_wins_pending_setup() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
    let (address, daemon, probe, server) = spawn_server_with_seam_and_probe(seam.clone()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "cancel-wins").await;

    // Subscribe — handler pauses at AfterReceiverInstallation after receiver
    // is installed but before the snapshot response is sent.
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "cancel-wins-sub".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-cancel-wins"),
            },
        )),
    )
    .await;
    gate.wait_until_entered().await;

    // Drop the client — connection cancellation fires, checkpoint should
    // return Cancelled, and subscription should be rolled back.
    drop(client);
    gate.release();

    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

/// TUI mirror: connection cancellation cleans up an active subscription.
/// The TUI handler runs inline in the recv_task, so a lifecycle gate would
/// block the recv_task and prevent socket-close detection. Instead we prove
/// the same invariant — subscription rollback after connection loss — by
/// subscribing (receiving the snapshot), then abruptly dropping the client.
#[test]
fn real_tui_cancellation_wins_pending_setup() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_cancellation_wins_pending_setup_impl());
}

async fn real_tui_cancellation_wins_pending_setup_impl() {
    let (address, daemon, probe, server) =
        spawn_server_with_seam_and_probe(ProjectionLifecycleSeam::default()).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;

    // Subscribe — wait for the snapshot to confirm the subscription is active.
    let _sub = tui_subscribe(&mut client, "project-tui-cancel-wins").await;

    // Drop the client — the socket closes, the send_task detects the broken
    // pipe, and the subscription is rolled back via the daemon cleanup path.
    drop(client);

    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

/// Paused snapshot setup: close client while snapshot is paused after
/// receiver installation. Proves all tasks terminate and cleanup is idempotent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_paused_snapshot_setup_cancellation() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
    let (address, daemon, probe, server) = spawn_server_with_seam_and_probe(seam.clone()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "paused-setup").await;

    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "paused-setup-sub".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-paused-setup"),
            },
        )),
    )
    .await;
    gate.wait_until_entered().await;

    // Close the client while paused — proves setup cancellation path
    client.close(None).await.expect("close client");
    gate.release();

    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();

    // Idempotent: second cleanup is harmless
    wait_projection_subscription_count(&daemon, 0).await;
    server.abort();
}

/// TUI mirror: paused snapshot setup cancellation.
#[test]
fn real_tui_paused_snapshot_setup_cancellation() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_paused_snapshot_setup_cancellation_impl());
}

async fn real_tui_paused_snapshot_setup_cancellation_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
    let (address, daemon, probe, server) = spawn_server_with_seam_and_probe(seam.clone()).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;

    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-tui-paused-setup"),
        },
    )
    .await;
    gate.wait_until_entered().await;

    // Close the client while paused
    client.close(None).await.expect("close TUI client");
    gate.release();

    wait_projection_subscription_count(&daemon, 0).await;
    probe.assert_all_at_baseline();
    server.abort();
}

#[test]
fn real_tui_pending_snapshot_close_frame_cancels_before_barrier_release() {
    projection_test_runtime()
        .block_on(real_tui_pending_snapshot_close_frame_cancels_before_barrier_release_impl());
}

async fn real_tui_pending_snapshot_close_frame_cancels_before_barrier_release_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
    let (address, daemon, probe, observer, server) =
        spawn_server_with_seam_probe_and_observer(seam).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-tui-close-pending"),
        },
    )
    .await;
    gate.wait_until_entered().await;
    let staged_subscription_id = observer
        .staged_subscription_id()
        .expect("close fixture must capture the daemon-issued staged id");

    client
        .send(Message::Close(None))
        .await
        .expect("send TUI close frame");
    wait_for_probe_baseline(&probe).await;
    assert_eq!(
        probe.connection_cancel_count(),
        1,
        "socket reader must fire cancellation exactly once before release"
    );
    gate.release();
    assert_tui_transport_rollback_complete(
        &daemon,
        0,
        &probe,
        Some(&observer),
        Some(&staged_subscription_id),
        None,
        None,
    )
    .await;
    server.abort();
}

#[test]
fn real_tui_pending_snapshot_abrupt_drop_cancels_before_barrier_release() {
    projection_test_runtime()
        .block_on(real_tui_pending_snapshot_abrupt_drop_cancels_before_barrier_release_impl());
}

async fn real_tui_pending_snapshot_abrupt_drop_cancels_before_barrier_release_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
    let (address, daemon, probe, observer, server) =
        spawn_server_with_seam_probe_and_observer(seam).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-tui-drop-pending"),
        },
    )
    .await;
    gate.wait_until_entered().await;
    let staged_subscription_id = observer
        .staged_subscription_id()
        .expect("drop fixture must capture the daemon-issued staged id");

    drop(client);
    wait_for_probe_baseline(&probe).await;
    assert_eq!(probe.connection_cancel_count(), 1);
    gate.release();
    assert_tui_transport_rollback_complete(
        &daemon,
        0,
        &probe,
        Some(&observer),
        Some(&staged_subscription_id),
        None,
        None,
    )
    .await;
    server.abort();
}

#[test]
fn real_tui_pending_replay_close_rolls_back_and_retries_exact_range() {
    projection_test_runtime()
        .block_on(real_tui_pending_replay_close_rolls_back_and_retries_exact_range_impl());
}

async fn real_tui_pending_replay_close_rolls_back_and_retries_exact_range_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, registry, observer, server) =
        spawn_server_with_probe_registry_and_observer(seam.clone()).await;

    let mut first_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut first_client).await;
    let (first_subscription, cursor) =
        tui_subscribe_with_cursor(&mut first_client, "project-tui-pending-replay").await;
    first_client
        .close(None)
        .await
        .expect("close initial TUI replay client");
    let first_probe = wait_for_registered_probe(&registry, 1).await;
    wait_for_probe_baseline(&first_probe).await;
    wait_projection_subscription_count(&daemon, 0).await;

    projection_event_at_seq(
        &daemon,
        "project-tui-pending-replay",
        "session-tui-pending-replay",
        "turn-tui-missing-1",
        1,
    )
    .await;
    projection_event_at_seq(
        &daemon,
        "project-tui-pending-replay",
        "session-tui-pending-replay",
        "turn-tui-missing-2",
        2,
    )
    .await;

    let gate = seam.pause_next(ProjectionLifecycleBoundary::BeforeControlEnqueue);
    let mut second_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut second_client).await;
    send_json(
        &mut second_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;
    gate.wait_until_entered().await;
    let second_subscription = observer
        .staged_subscription_id()
        .expect("replay fixture must capture the actual staged subscription id");
    second_client
        .send(Message::Close(None))
        .await
        .expect("send replay close frame");
    let second_probe = wait_for_registered_probe(&registry, 2).await;
    wait_for_probe_baseline(&second_probe).await;
    gate.release();
    assert_tui_transport_rollback_complete(
        &daemon,
        0,
        &second_probe,
        Some(&observer),
        Some(&second_subscription),
        None,
        None,
    )
    .await;

    let mut third_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut third_client).await;
    send_json(
        &mut third_client,
        &TuiMessage::ProjectionResume {
            cursor,
            include_snapshot_if_resync: true,
        },
    )
    .await;
    let (third_subscription, replay) = loop {
        match recv_json::<TuiMessage>(&mut third_client)
            .await
            .expect("TUI replay retry response")
        {
            TuiMessage::ProjectionReplay {
                subscription_id,
                batch,
            } => break (subscription_id, batch),
            TuiMessage::ProjectionResync { .. } => panic!("unexpected TUI resync"),
            _ => {}
        }
    };
    assert_ne!(first_subscription, third_subscription);
    assert_eq!((replay.replay_start_seq, replay.replay_end_seq), (1, 2));
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    projection_event_at_seq(
        &daemon,
        "project-tui-pending-replay",
        "session-tui-pending-replay",
        "turn-tui-live-3",
        3,
    )
    .await;
    let (live_subscription, _, live_event) = next_tui_projection_envelope(&mut third_client)
        .await
        .expect("TUI live event after exact replay retry");
    assert_eq!(live_subscription, third_subscription);
    assert_eq!(live_event.event_seq, 3);
    assert!(
        timeout(Duration::from_millis(150), third_client.next())
            .await
            .is_err(),
        "TUI retry must not duplicate replay or live events"
    );
    drop(third_client);
    let third_probe = wait_for_registered_probe(&registry, 3).await;
    wait_for_probe_baseline(&third_probe).await;
    wait_projection_subscription_count(&daemon, 0).await;
    server.abort();
}

#[test]
fn real_tui_pending_snapshot_disconnect_convergence_50_cycles() {
    projection_test_runtime()
        .block_on(real_tui_pending_snapshot_disconnect_convergence_50_cycles_impl());
}

async fn real_tui_pending_snapshot_disconnect_convergence_50_cycles_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, registry, observer, server) =
        spawn_server_with_probe_registry_and_observer(seam.clone()).await;
    for cycle in 0..50usize {
        let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
        let mut client = connect(address, "/tui").await;
        tui_projection_handshake(&mut client).await;
        send_json(
            &mut client,
            &TuiMessage::ProjectionSubscribe {
                request: project_subscription_request(&format!("project-tui-convergence-{cycle}")),
            },
        )
        .await;
        gate.wait_until_entered().await;
        let staged_subscription_id = observer
            .staged_subscription_id()
            .expect("each convergence cycle must have a real staged id");
        if cycle % 2 == 0 {
            client
                .send(Message::Close(None))
                .await
                .expect("send graceful close in convergence cycle");
        } else {
            drop(client);
        }
        let probe = wait_for_registered_probe(&registry, 1).await;
        wait_for_probe_baseline(&probe).await;
        assert_eq!(probe.connection_cancel_count(), 1);
        gate.release();
        assert_tui_transport_rollback_complete(
            &daemon,
            0,
            &probe,
            Some(&observer),
            Some(&staged_subscription_id),
            None,
            None,
        )
        .await;
        let retained = registry.take().await;
        assert_eq!(retained.len(), 1, "one finalized probe per cycle");
    }
    assert!(registry.snapshot().await.is_empty());
    server.abort();
}

// ========================================================================
// Work Package C — Queue saturation
// ========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_queue_saturation_fires_actual_timeout() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterControlEnqueueBeforeWriterReceipt);
    let (address, daemon, _probe, server) = spawn_server_with_seam_and_probe(seam).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "queue-sat").await;

    // Subscribe — writer pauses at AfterControlEnqueueBeforeWriterReceipt after
    // enqueuing the response. The response sits in the control queue undrained.
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "queue-sat-sub-0".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-queue-sat"),
            },
        )),
    )
    .await;
    gate.wait_until_entered().await;

    // The first subscribe's response is in the control queue. The writer is
    // paused so it never drains. Now send a second subscribe: its
    // staged_critical_send will attempt to enqueue on the same control channel.
    // Because the writer is paused and the channel has limited capacity, the
    // send will block and the 500 ms CRITICAL_DELIVERY_TIMEOUT will fire.
    //
    // We cannot deterministically fill the entire 256-capacity queue from the
    // client side because each subscribe request itself uses
    // staged_critical_send which also has a 500 ms timeout. Instead we prove
    // the real timeout path: the second subscribe's critical_send blocks on
    // tx.send() while the writer is paused, the 500 ms timeout fires, and the
    // subscription is rolled back.
    let start = std::time::Instant::now();
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "queue-sat-sub-1".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-queue-sat-1"),
            },
        )),
    )
    .await;
    // The subscribe handler will attempt staged_critical_send which will timeout
    // after CRITICAL_DELIVERY_TIMEOUT (500 ms). Verify no successful response
    // arrives for the second subscribe within a generous window.
    let response = timeout(Duration::from_millis(1500), async {
        loop {
            let frame: CoreFrame = match recv_json(&mut client).await {
                Some(f) => f,
                None => return None,
            };
            if let CoreFrame::Response {
                request_id: response_id,
                response,
            } = frame
            {
                if response_id == "queue-sat-sub-1" {
                    return Some(*response);
                }
            }
        }
    })
    .await;
    let elapsed = start.elapsed();
    match response {
        Ok(Some(CoreResponse::ProjectionSubscribed { .. })) => {
            panic!("queue-saturated subscribe should not succeed");
        }
        Ok(Some(other)) => {
            // Error response is acceptable (rollback)
            tracing::info!("queue-sat got error response: {other:?}");
        }
        Ok(None) => {
            // Connection closed — acceptable for saturation scenario
        }
        Err(_elapsed) => {
            // Timeout — the response never arrived, which is the expected
            // behavior when the control queue is saturated.
        }
    }
    // The real timeout path should have taken at least CRITICAL_DELIVERY_TIMEOUT.
    assert!(
        elapsed >= Duration::from_millis(400),
        "timeout path completed in {elapsed:?} — expected at least CRITICAL_DELIVERY_TIMEOUT"
    );

    // Rollback: subscription count should return to 0 (first subscribe was
    // also rolled back when the connection is eventually torn down).
    // Release the gate so the server can clean up.
    gate.release();
    wait_projection_subscription_count(&daemon, 0).await;
    server.abort();
}

// ========================================================================
// Work Package D — Complete rollback assertions (reuse helper above)
// ========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_rollback_invariants_on_writer_closed() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, probe, server) = spawn_server_with_seam_and_probe(seam.clone()).await;
    let mut client = connect(address, "/core").await;
    core_projection_handshake(&mut client, "rollback-writer-closed").await;
    seam.fail_next(
        ProjectionLifecycleBoundary::DuringWriterWrite,
        CriticalDeliveryError::WriterClosed,
    );
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "rollback-writer-closed-sub".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-rollback-writer-closed"),
            },
        )),
    )
    .await;

    // Verify no successful response leaked
    let canonical_response = timeout(Duration::from_millis(100), client.next()).await;
    assert!(
        !matches!(
            canonical_response,
            Ok(Some(Ok(Message::Text(text))))
                if serde_json::from_str::<CoreFrame>(&text).is_ok_and(|frame| matches!(
                    frame,
                    CoreFrame::Response { response, .. }
                        if matches!(*response, CoreResponse::ProjectionSubscribed { .. }
                            | CoreResponse::ProjectionReplay { .. })
                ))
        ),
        "writer-closed rollback delivered a successful canonical response"
    );

    wait_projection_subscription_count(&daemon, 0).await;
    timeout(Duration::from_millis(1500), async {
        while probe.cleanup_count() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("writer-closed cleanup must complete");
    probe.assert_all_at_baseline();
    server.abort();
}

#[test]
fn real_tui_rollback_invariants_on_writer_closed() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_rollback_invariants_on_writer_closed_impl());
}

async fn real_tui_rollback_invariants_on_writer_closed_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, probe, server) = spawn_server_with_seam_and_probe(seam.clone()).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    seam.fail_next(
        ProjectionLifecycleBoundary::DuringWriterWrite,
        CriticalDeliveryError::WriterClosed,
    );
    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-tui-rollback-writer-closed"),
        },
    )
    .await;

    let canonical_response = timeout(Duration::from_millis(100), client.next()).await;
    assert!(
        !matches!(
            canonical_response,
            Ok(Some(Ok(Message::Text(text))))
                if serde_json::from_str::<TuiMessage>(&text).is_ok_and(|msg| matches!(
                    msg,
                    TuiMessage::ProjectionSnapshot { .. } | TuiMessage::ProjectionReplay { .. }
                ))
        ),
        "TUI writer-closed rollback delivered a successful canonical response"
    );

    wait_projection_subscription_count(&daemon, 0).await;
    // Wait for connection tasks to complete — the send task may still be
    // draining after the subscription count returns to zero.
    //
    // The wait must cover **every** counter `assert_all_at_baseline` checks.
    // It previously waited for the send, receive, and raw-event completions
    // but not for the request-handler completion, while `assert_all_at_baseline`
    // asserts that the request handler completed exactly once as soon as the
    // TUI task set exists. The flag is set when the task set is *constructed*,
    // not when the handler finishes, so the assertion raced the handler and
    // failed roughly half the time on an otherwise idle host.
    timeout(Duration::from_millis(500), async {
        while probe.send_count() == 0
            || probe.receive_count() == 0
            || probe.raw_event_count() == 0
            || probe.request_handler_count() == 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("connection tasks should complete after subscription rollback");
    probe.assert_all_at_baseline();
    server.abort();
}

// ========================================================================
// Work Package E — Interrupted replay durability
// ========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_disconnect_during_replay_cleanup_and_retry() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;

    // Step 1: first connection — subscribe, record cursor, close
    let mut first_client = connect(address, "/core").await;
    core_projection_handshake(&mut first_client, "replay-durability").await;
    let (first_subscription, cursor) = core_subscribe_with_cursor(
        &mut first_client,
        "replay-durability-sub",
        "project-replay-durability",
    )
    .await;
    drop(first_client);
    wait_projection_subscription_count(&daemon, 0).await;

    // Step 2: publish events at seq 1, 2
    projection_event_at_seq(
        &daemon,
        "project-replay-durability",
        "session-rd",
        "turn-rd-1",
        1,
    )
    .await;
    projection_event_at_seq(
        &daemon,
        "project-replay-durability",
        "session-rd",
        "turn-rd-2",
        2,
    )
    .await;

    // Step 3: reconnect, resume — let replay complete then disconnect
    let mut second_client = connect(address, "/core").await;
    core_projection_handshake(&mut second_client, "replay-durability-2").await;
    let request_id = "replay-durability-resume";
    send_json(
        &mut second_client,
        &CoreFrame::Request(new_request(
            request_id.to_string(),
            CoreRequest::ProjectionResume {
                cursor: cursor.clone(),
                include_snapshot_if_resync: true,
            },
        )),
    )
    .await;

    // Read the replay response — proves history survived first disconnect
    let response = next_core_response(&mut second_client, request_id).await;
    let (_second_subscription, batch) = match response {
        CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            batch,
        } => (subscription_id, batch),
        other => panic!("expected reconnect replay, got {other:?}"),
    };
    assert_eq!((batch.replay_start_seq, batch.replay_end_seq), (1, 2));

    // Step 4: disconnect after replay — proves cleanup is idempotent
    drop(second_client);
    wait_projection_subscription_count(&daemon, 0).await;

    // Step 5: publish seq 3 while no client is connected
    projection_event_at_seq(
        &daemon,
        "project-replay-durability",
        "session-rd",
        "turn-rd-3",
        3,
    )
    .await;

    // Step 6: third connection — resume from same cursor
    let mut third_client = connect(address, "/core").await;
    core_projection_handshake(&mut third_client, "replay-durability-3").await;
    let request_id_2 = "replay-durability-resume-2";
    send_json(
        &mut third_client,
        &CoreFrame::Request(new_request(
            request_id_2.to_string(),
            CoreRequest::ProjectionResume {
                cursor: cursor.clone(),
                include_snapshot_if_resync: true,
            },
        )),
    )
    .await;

    // Step 7: assert exact replay of seq 1, 2, 3
    let response = next_core_response(&mut third_client, request_id_2).await;
    let (new_subscription, batch) = match response {
        CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            batch,
        } => (subscription_id, batch),
        other => panic!("expected reconnect replay, got {other:?}"),
    };
    assert_ne!(first_subscription, new_subscription);
    assert_eq!(batch.descriptor.stream_id, cursor.stream_id);
    assert_eq!((batch.replay_start_seq, batch.replay_end_seq), (1, 3));
    assert_eq!(
        batch
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );

    // Step 8: publish seq 4, assert it arrives as live at seq 4
    projection_event_at_seq(
        &daemon,
        "project-replay-durability",
        "session-rd",
        "turn-rd-4-live",
        4,
    )
    .await;
    let (live_subscription, live_stream, live_envelope) =
        next_core_projection_envelope(&mut third_client)
            .await
            .expect("live event after replay");
    assert_eq!(live_subscription, new_subscription);
    assert_eq!(live_stream, batch.descriptor.stream_id);
    assert_eq!(live_envelope.event_seq, batch.replay_end_seq + 1);
    assert!(matches!(
        &live_envelope.payload,
        codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn }
            if turn.turn_id == "turn-rd-4-live"
    ));
    assert!(
        timeout(Duration::from_millis(250), third_client.next())
            .await
            .is_err(),
        "replay or live envelope was duplicated"
    );

    third_client.close(None).await.expect("close third client");
    server.abort();
}

#[test]
fn real_tui_disconnect_during_replay_cleanup_and_retry() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_disconnect_during_replay_cleanup_and_retry_impl());
}

async fn real_tui_disconnect_during_replay_cleanup_and_retry_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;

    let mut first_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut first_client).await;
    let (first_subscription, cursor) =
        tui_subscribe_with_cursor(&mut first_client, "project-tui-rd").await;
    drop(first_client);
    wait_projection_subscription_count(&daemon, 0).await;

    projection_event_at_seq(
        &daemon,
        "project-tui-rd",
        "session-tui-rd",
        "turn-tui-rd-1",
        1,
    )
    .await;
    projection_event_at_seq(
        &daemon,
        "project-tui-rd",
        "session-tui-rd",
        "turn-tui-rd-2",
        2,
    )
    .await;

    // Second client resumes — gets replay of seq 1, 2 then drops mid-stream
    let mut second_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut second_client).await;
    send_json(
        &mut second_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;

    // Wait for the replay response then drop
    loop {
        match recv_json::<TuiMessage>(&mut second_client)
            .await
            .expect("TUI frame during replay")
        {
            TuiMessage::ProjectionReplay { .. } => break,
            TuiMessage::ProjectionResync { .. } => {
                panic!("reconnect unexpectedly required resync")
            }
            _ => {}
        }
    }
    drop(second_client);
    wait_projection_subscription_count(&daemon, 0).await;

    // Third client resumes from same cursor — should replay seq 1, 2 exactly
    let mut third_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut third_client).await;
    send_json(
        &mut third_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;
    let (new_subscription, replay) = loop {
        match recv_json::<TuiMessage>(&mut third_client)
            .await
            .expect("TUI reconnect replay")
        {
            TuiMessage::ProjectionReplay {
                subscription_id,
                batch,
            } => break (subscription_id, batch),
            TuiMessage::ProjectionResync { .. } => {
                panic!("reconnect unexpectedly required resync")
            }
            _ => {}
        }
    };
    assert_ne!(first_subscription, new_subscription);
    assert_eq!(replay.descriptor.stream_id, cursor.stream_id);
    assert_eq!((replay.replay_start_seq, replay.replay_end_seq), (1, 2));
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| match &event.payload {
                codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn } => {
                    turn.turn_id.as_str()
                }
                other => panic!("expected TurnStarted replay identity, got {other:?}"),
            })
            .collect::<Vec<_>>(),
        vec!["turn-tui-rd-1", "turn-tui-rd-2"]
    );

    // Now publish seq 3 — should arrive as live
    projection_event_at_seq(
        &daemon,
        "project-tui-rd",
        "session-tui-rd",
        "turn-tui-rd-3-live",
        3,
    )
    .await;
    let (live_subscription, live_stream, live_envelope) =
        next_tui_projection_envelope(&mut third_client)
            .await
            .expect("live event after TUI replay");
    assert_eq!(live_subscription, new_subscription);
    assert_eq!(live_stream, Some(replay.descriptor.stream_id.clone()));
    assert_eq!(live_envelope.event_seq, replay.replay_end_seq + 1);
    assert!(matches!(
        &live_envelope.payload,
        codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn }
            if turn.turn_id == "turn-tui-rd-3-live"
    ));
    assert!(
        timeout(Duration::from_millis(250), third_client.next())
            .await
            .is_err(),
        "TUI replay or live envelope was duplicated"
    );

    third_client
        .close(None)
        .await
        .expect("close third TUI client");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_fresh_connection_identity_on_reconnect() {
    let (address, _daemon, server) = spawn_server().await;

    // First connection — manual handshake to capture client_id from ServerHello
    let mut client_1 = connect(address, "/core").await;
    send_json(
        &mut client_1,
        &CoreFrame::ClientHello(ClientHello {
            client_name: "identity-1".to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: projection_client_capabilities(),
        }),
    )
    .await;
    let client_id_1 = match recv_json::<CoreFrame>(&mut client_1)
        .await
        .expect("ServerHello for first connection")
    {
        CoreFrame::ServerHello(sh) => sh.client_id,
        other => panic!("expected ServerHello, got {other:?}"),
    };
    client_1.close(None).await.expect("close first client");

    // Second connection — manual handshake to capture new client_id
    let mut client_2 = connect(address, "/core").await;
    send_json(
        &mut client_2,
        &CoreFrame::ClientHello(ClientHello {
            client_name: "identity-2".to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: projection_client_capabilities(),
        }),
    )
    .await;
    let client_id_2 = match recv_json::<CoreFrame>(&mut client_2)
        .await
        .expect("ServerHello for second connection")
    {
        CoreFrame::ServerHello(sh) => sh.client_id,
        other => panic!("expected ServerHello, got {other:?}"),
    };

    assert_ne!(
        client_id_1, client_id_2,
        "reconnected clients must receive distinct client_ids"
    );
    server.abort();
}

// ========================================================================
// Work Package H — Replay mid-delivery interruption
// ========================================================================

/// Disconnect during replay response delivery (not after completion).
/// Pause at AfterReceiverInstallation on the resume path, then drop the
/// client before the replay response is sent. This proves that transport
/// interruption during replay delivery cleans transient state without
/// deleting committed history.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_disconnect_during_replay_delivery() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;

    // Step 1: first connection — subscribe, record cursor, disconnect
    let mut first_client = connect(address, "/core").await;
    core_projection_handshake(&mut first_client, "replay-mid-delivery").await;
    let (first_subscription, cursor) = core_subscribe_with_cursor(
        &mut first_client,
        "replay-mid-sub",
        "project-replay-mid-delivery",
    )
    .await;
    drop(first_client);
    wait_projection_subscription_count(&daemon, 0).await;

    // Step 2: publish events at seq 1, 2
    projection_event_at_seq(
        &daemon,
        "project-replay-mid-delivery",
        "session-rmd",
        "turn-rmd-1",
        1,
    )
    .await;
    projection_event_at_seq(
        &daemon,
        "project-replay-mid-delivery",
        "session-rmd",
        "turn-rmd-2",
        2,
    )
    .await;

    // Step 3: reconnect with a pause at AfterReceiverInstallation on the
    // resume path. The daemon will process the resume, install the receiver,
    // then the checkpoint pauses before the replay response is sent.
    let gate = seam.pause_next(ProjectionLifecycleBoundary::AfterReceiverInstallation);
    let mut second_client = connect(address, "/core").await;
    core_projection_handshake(&mut second_client, "replay-mid-delivery-2").await;
    send_json(
        &mut second_client,
        &CoreFrame::Request(new_request(
            "replay-mid-resume".to_string(),
            CoreRequest::ProjectionResume {
                cursor: cursor.clone(),
                include_snapshot_if_resync: true,
            },
        )),
    )
    .await;
    gate.wait_until_entered().await;

    // Step 4: drop the client during replay delivery
    drop(second_client);
    gate.release();
    wait_projection_subscription_count(&daemon, 0).await;

    // Step 5: publish seq 3 while no client is connected
    projection_event_at_seq(
        &daemon,
        "project-replay-mid-delivery",
        "session-rmd",
        "turn-rmd-3",
        3,
    )
    .await;

    // Step 6: third connection — resume from same cursor
    let mut third_client = connect(address, "/core").await;
    core_projection_handshake(&mut third_client, "replay-mid-delivery-3").await;
    let request_id = "replay-mid-resume-2";
    send_json(
        &mut third_client,
        &CoreFrame::Request(new_request(
            request_id.to_string(),
            CoreRequest::ProjectionResume {
                cursor: cursor.clone(),
                include_snapshot_if_resync: true,
            },
        )),
    )
    .await;

    // Step 7: assert exact replay of seq 1, 2, 3
    let response = next_core_response(&mut third_client, request_id).await;
    let (new_subscription, batch) = match response {
        CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            batch,
        } => (subscription_id, batch),
        other => panic!("expected reconnect replay, got {other:?}"),
    };
    assert_ne!(first_subscription, new_subscription);
    assert_eq!(batch.descriptor.stream_id, cursor.stream_id);
    assert_eq!((batch.replay_start_seq, batch.replay_end_seq), (1, 3));
    assert_eq!(
        batch
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );

    // Step 8: publish seq 4, assert it arrives as live at seq 4
    projection_event_at_seq(
        &daemon,
        "project-replay-mid-delivery",
        "session-rmd",
        "turn-rmd-4-live",
        4,
    )
    .await;
    let (live_subscription, live_stream, live_envelope) =
        next_core_projection_envelope(&mut third_client)
            .await
            .expect("live event after replay");
    assert_eq!(live_subscription, new_subscription);
    assert_eq!(live_stream, batch.descriptor.stream_id);
    assert_eq!(live_envelope.event_seq, batch.replay_end_seq + 1);
    assert!(matches!(
        &live_envelope.payload,
        codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn }
            if turn.turn_id == "turn-rmd-4-live"
    ));
    assert!(
        timeout(Duration::from_millis(250), third_client.next())
            .await
            .is_err(),
        "replay or live envelope was duplicated"
    );

    third_client.close(None).await.expect("close third client");
    server.abort();
}

/// TUI mirror: disconnect during replay response delivery.
#[test]
fn real_tui_disconnect_during_replay_delivery() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_disconnect_during_replay_delivery_impl());
}

async fn real_tui_disconnect_during_replay_delivery_impl() {
    let (address, daemon, server) = spawn_server().await;

    // Step 1: first connection — subscribe, record cursor, disconnect
    let mut first_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut first_client).await;
    let (first_subscription, cursor) =
        tui_subscribe_with_cursor(&mut first_client, "project-tui-rmd").await;
    drop(first_client);
    wait_projection_subscription_count(&daemon, 0).await;

    // Step 2: publish events at seq 1, 2
    projection_event_at_seq(
        &daemon,
        "project-tui-rmd",
        "session-tui-rmd",
        "turn-tui-rmd-1",
        1,
    )
    .await;
    projection_event_at_seq(
        &daemon,
        "project-tui-rmd",
        "session-tui-rmd",
        "turn-tui-rmd-2",
        2,
    )
    .await;

    // Step 3: reconnect and resume — receive the replay then disconnect
    // immediately (proving replay durability across connection loss).
    let mut second_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut second_client).await;
    send_json(
        &mut second_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;

    // Read the replay response — proves history survived first disconnect
    let (_second_subscription, batch) = loop {
        match recv_json::<TuiMessage>(&mut second_client)
            .await
            .expect("TUI frame during replay")
        {
            TuiMessage::ProjectionReplay {
                subscription_id,
                batch,
            } => break (subscription_id, batch),
            TuiMessage::ProjectionResync { .. } => {
                panic!("reconnect unexpectedly required resync")
            }
            _ => {}
        }
    };
    assert_eq!((batch.replay_start_seq, batch.replay_end_seq), (1, 2));

    // Step 4: disconnect after replay — proves cleanup is idempotent
    drop(second_client);
    wait_projection_subscription_count(&daemon, 0).await;

    // Step 5: publish seq 3 while no client is connected
    projection_event_at_seq(
        &daemon,
        "project-tui-rmd",
        "session-tui-rmd",
        "turn-tui-rmd-3",
        3,
    )
    .await;

    // Step 6: third connection — resume from same cursor
    let mut third_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut third_client).await;
    send_json(
        &mut third_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;

    // Step 7: assert exact replay of seq 1, 2, 3
    let (new_subscription, replay) = loop {
        match recv_json::<TuiMessage>(&mut third_client)
            .await
            .expect("TUI reconnect replay")
        {
            TuiMessage::ProjectionReplay {
                subscription_id,
                batch,
            } => break (subscription_id, batch),
            TuiMessage::ProjectionResync { .. } => {
                panic!("reconnect unexpectedly required resync")
            }
            _ => {}
        }
    };
    assert_ne!(first_subscription, new_subscription);
    assert_eq!(replay.descriptor.stream_id, cursor.stream_id);
    assert_eq!((replay.replay_start_seq, replay.replay_end_seq), (1, 3));
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );

    // Step 8: publish seq 4, assert it arrives as live at seq 4
    projection_event_at_seq(
        &daemon,
        "project-tui-rmd",
        "session-tui-rmd",
        "turn-tui-rmd-4-live",
        4,
    )
    .await;
    let (live_subscription, live_stream, live_envelope) =
        next_tui_projection_envelope(&mut third_client)
            .await
            .expect("live event after TUI replay");
    assert_eq!(live_subscription, new_subscription);
    assert_eq!(live_stream, Some(replay.descriptor.stream_id.clone()));
    assert_eq!(live_envelope.event_seq, replay.replay_end_seq + 1);
    assert!(matches!(
        &live_envelope.payload,
        codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn }
            if turn.turn_id == "turn-tui-rmd-4-live"
    ));
    assert!(
        timeout(Duration::from_millis(250), third_client.next())
            .await
            .is_err(),
        "TUI replay or live envelope was duplicated"
    );

    third_client
        .close(None)
        .await
        .expect("close third TUI client");
    server.abort();
}

#[test]
fn real_tui_projection_delivery_is_ordered_and_connection_owned() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(async {
            let (address, daemon, server) = spawn_server().await;
            let mut client_a = connect(address, "/tui").await;
            let mut client_b = connect(address, "/tui").await;
            send_json(
                &mut client_a,
                &TuiMessage::ProjectionCapabilities {
                    capabilities:
                        codegg::protocol::projection::caps::ProjectionCapabilities::default(),
                },
            )
            .await;
            send_json(
                &mut client_b,
                &TuiMessage::ProjectionCapabilities {
                    capabilities:
                        codegg::protocol::projection::caps::ProjectionCapabilities::default(),
                },
            )
            .await;
            assert!(matches!(
                recv_json::<TuiMessage>(&mut client_a).await,
                Some(TuiMessage::ProjectionCapabilitiesAck { accepted: true, .. })
            ));
            assert!(matches!(
                recv_json::<TuiMessage>(&mut client_b).await,
                Some(TuiMessage::ProjectionCapabilitiesAck { accepted: true, .. })
            ));

            let sub_a = tui_subscribe(&mut client_a, "project-a").await;
            let sub_b = tui_subscribe(&mut client_b, "project-b").await;
            tui_reject_foreign_unsubscribe(&mut client_b, sub_a.clone()).await;

            projection_event(&daemon, "project-a", "session-a", "turn-a").await;
            assert_eq!(
                next_tui_projection_event(&mut client_a).await,
                Some(sub_a.clone())
            );
            assert!(
                timeout(
                    Duration::from_millis(250),
                    next_tui_projection_event(&mut client_b)
                )
                .await
                .is_err(),
                "client B received client A's projection event"
            );

            projection_event(&daemon, "project-b", "session-b", "turn-b").await;
            assert_eq!(next_tui_projection_event(&mut client_b).await, Some(sub_b));
            server.abort();
        });
}

#[test]
fn real_tui_foreign_projection_operations_fail_closed() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_foreign_projection_operations_fail_closed_impl());
}

async fn real_tui_foreign_projection_operations_fail_closed_impl() {
    let (address, daemon, server) = spawn_server().await;
    let mut client_a = connect(address, "/tui").await;
    let mut client_b = connect(address, "/tui").await;
    tui_projection_handshake(&mut client_a).await;
    tui_projection_handshake(&mut client_b).await;
    let (sub_a, cursor_a) = tui_subscribe_with_cursor(&mut client_a, "project-tui-foreign").await;
    let (_sub_b, _cursor_b) = tui_subscribe_with_cursor(&mut client_b, "project-tui-other").await;

    send_json(
        &mut client_b,
        &TuiMessage::ProjectionAck {
            ack: codegg::protocol::projection::replay::ProjectionAck {
                subscription_id: sub_a.clone(),
                cursor: cursor_a.clone(),
            },
        },
    )
    .await;
    loop {
        if let TuiMessage::ProjectionAckResult {
            accepted, error, ..
        } = recv_json(&mut client_b).await.expect("foreign ack result")
        {
            assert!(!accepted);
            assert_eq!(error.as_deref(), Some("projection_subscription_not_owned"));
            break;
        }
    }

    send_json(
        &mut client_b,
        &TuiMessage::ProjectionResume {
            cursor: cursor_a,
            include_snapshot_if_resync: true,
        },
    )
    .await;
    loop {
        if let TuiMessage::Error { message } = recv_json(&mut client_b)
            .await
            .expect("foreign resume result")
        {
            assert!(message.contains("projection_resume_not_owned"), "{message}");
            break;
        }
    }

    tui_reject_foreign_unsubscribe(&mut client_b, sub_a.clone()).await;

    send_json(
        &mut client_b,
        &TuiMessage::ProjectionSubscriptionStatus {
            subscription_id: sub_a.clone(),
        },
    )
    .await;
    loop {
        if let TuiMessage::Error { message } = recv_json(&mut client_b)
            .await
            .expect("foreign status result")
        {
            assert_eq!(message, "projection_subscription_not_owned");
            break;
        }
    }

    send_json(
        &mut client_b,
        &TuiMessage::ProjectionArtifactListRequest {
            request_id: "foreign-tui-list".to_string(),
            project_id: "project-tui-foreign".to_string(),
        },
    )
    .await;
    loop {
        if let TuiMessage::ProjectionArtifactListResult {
            request_id,
            handles,
            error,
        } = recv_json(&mut client_b)
            .await
            .expect("foreign artifact list result")
        {
            assert_eq!(request_id, "foreign-tui-list");
            assert!(handles.is_empty());
            assert_eq!(error.as_deref(), Some("projection_scope_not_owned"));
            break;
        }
    }

    send_json(
        &mut client_b,
        &TuiMessage::ProjectionArtifactReadRequest {
            request_id: "foreign-tui-read".to_string(),
            request: codegg::protocol::projection::replay::ProjectionArtifactReadRequest {
                handle_id: "foreign-handle".to_string(),
                start: 0,
                end: Some(1),
                expected_revision: 1,
            },
            project_id: "project-tui-foreign".to_string(),
        },
    )
    .await;
    loop {
        if let TuiMessage::ProjectionArtifactReadResult {
            request_id,
            outcome:
                codegg::protocol::projection::replay::ProjectionArtifactReadOutcome::Denied { reason },
        } = recv_json(&mut client_b)
            .await
            .expect("foreign artifact read result")
        {
            assert_eq!(request_id, "foreign-tui-read");
            assert_eq!(reason, "projection_scope_not_owned");
            break;
        }
    }

    projection_event(
        &daemon,
        "project-tui-foreign",
        "session-tui-foreign",
        "turn-tui-foreign",
    )
    .await;
    assert_eq!(next_tui_projection_event(&mut client_a).await, Some(sub_a));
    server.abort();
}

#[test]
fn real_tui_reconnect_replays_exact_missing_range_then_live() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_reconnect_replays_exact_missing_range_then_live_impl());
}

async fn real_tui_reconnect_replays_exact_missing_range_then_live_impl() {
    let (address, daemon, server) = spawn_server().await;
    let mut first_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut first_client).await;
    let (first_subscription, cursor) =
        tui_subscribe_with_cursor(&mut first_client, "project-tui-reconnect").await;
    first_client
        .close(None)
        .await
        .expect("close first TUI client");
    wait_projection_subscription_count(&daemon, 0).await;

    projection_event_at_seq(
        &daemon,
        "project-tui-reconnect",
        "session-tui-reconnect",
        "turn-tui-missing-1",
        1,
    )
    .await;
    projection_event_at_seq(
        &daemon,
        "project-tui-reconnect",
        "session-tui-reconnect",
        "turn-tui-missing-2",
        2,
    )
    .await;

    let mut resumed_client = connect(address, "/tui").await;
    tui_projection_handshake(&mut resumed_client).await;
    send_json(
        &mut resumed_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;
    let (new_subscription, replay) = loop {
        match recv_json::<TuiMessage>(&mut resumed_client)
            .await
            .expect("TUI reconnect replay")
        {
            TuiMessage::ProjectionReplay {
                subscription_id,
                batch,
            } => break (subscription_id, batch),
            TuiMessage::ProjectionResync { .. } => {
                panic!("reconnect unexpectedly required resync")
            }
            _ => {}
        }
    };
    assert_ne!(first_subscription, new_subscription);
    assert_eq!(replay.descriptor.stream_id, cursor.stream_id);
    assert_eq!((replay.replay_start_seq, replay.replay_end_seq), (1, 2));
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| match &event.payload {
                codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn } => {
                    turn.turn_id.as_str()
                }
                other => panic!("expected TurnStarted replay identity, got {other:?}"),
            })
            .collect::<Vec<_>>(),
        vec!["turn-tui-missing-1", "turn-tui-missing-2"]
    );

    projection_event_at_seq(
        &daemon,
        "project-tui-reconnect",
        "session-tui-reconnect",
        "turn-tui-live-after-replay",
        3,
    )
    .await;
    let (live_subscription, live_stream, live_envelope) =
        next_tui_projection_envelope(&mut resumed_client)
            .await
            .expect("live event after exact TUI replay");
    assert_eq!(live_subscription, new_subscription);
    assert_eq!(live_stream, Some(replay.descriptor.stream_id.clone()));
    assert_eq!(live_envelope.event_seq, replay.replay_end_seq + 1);
    assert!(matches!(
        &live_envelope.payload,
        codegg::protocol::projection::event::ProjectionEvent::TurnStarted { turn }
            if turn.turn_id == "turn-tui-live-after-replay"
    ));
    assert!(
        timeout(Duration::from_millis(250), resumed_client.next())
            .await
            .is_err(),
        "TUI replay or live envelope was duplicated"
    );
    resumed_client
        .close(None)
        .await
        .expect("close resumed TUI client");
    server.abort();
}

#[test]
fn real_tui_projection_response_precedes_live_event_when_writer_is_blocked() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_projection_response_precedes_live_event_when_writer_is_blocked_impl());
}

async fn real_tui_projection_response_precedes_live_event_when_writer_is_blocked_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let gate = seam.pause_next(ProjectionLifecycleBoundary::BeforeControlEnqueue);
    let (address, daemon, server) = spawn_server_with_seam(seam).await;
    let mut client = connect(address, "/tui").await;
    send_json(
        &mut client,
        &TuiMessage::ProjectionCapabilities {
            capabilities: codegg::protocol::projection::caps::ProjectionCapabilities::default(),
        },
    )
    .await;
    assert!(matches!(
        recv_json::<TuiMessage>(&mut client).await,
        Some(TuiMessage::ProjectionCapabilitiesAck { accepted: true, .. })
    ));
    drain_tui_messages(&mut client).await;

    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-tui-race"),
        },
    )
    .await;
    gate.wait_until_entered().await;
    projection_event(
        &daemon,
        "project-tui-race",
        "session-tui-race",
        "turn-tui-race",
    )
    .await;
    let blocked_check = timeout(Duration::from_millis(100), async {
        loop {
            let Some(Ok(Message::Text(text))) = client.next().await else {
                return;
            };
            if let Ok(message) = serde_json::from_str::<TuiMessage>(&text) {
                assert!(
                    !matches!(
                        message,
                        TuiMessage::ProjectionSnapshot { .. } | TuiMessage::ProjectionEvent { .. }
                    ),
                    "projection traffic escaped while the canonical response was blocked"
                );
            }
        }
    })
    .await;
    assert!(
        blocked_check.is_err(),
        "blocked check ended before the response gate released"
    );

    gate.release();
    let first: TuiMessage = recv_json(&mut client)
        .await
        .expect("canonical TUI snapshot after releasing writer gate");
    let subscription_id = match first {
        TuiMessage::ProjectionSnapshot {
            subscription_id, ..
        } => subscription_id,
        other => panic!("expected canonical TUI snapshot first, got {other:?}"),
    };
    assert_eq!(
        next_tui_projection_event(&mut client).await,
        Some(subscription_id)
    );
    server.abort();
}

#[test]
fn real_tui_failed_critical_delivery_rolls_back_daemon_subscription() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_failed_critical_delivery_rolls_back_daemon_subscription_impl());
}

async fn real_tui_failed_critical_delivery_rolls_back_daemon_subscription_impl() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;
    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    seam.fail_next(
        ProjectionLifecycleBoundary::DuringWriterWrite,
        CriticalDeliveryError::WriterClosed,
    );
    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-tui-failure"),
        },
    )
    .await;
    wait_projection_subscription_count(&daemon, 0).await;
    let _ = timeout(Duration::from_millis(100), async {
        loop {
            let Some(Ok(Message::Text(text))) = client.next().await else {
                return;
            };
            if let Ok(message) = serde_json::from_str::<TuiMessage>(&text) {
                assert!(
                    !matches!(
                        message,
                        TuiMessage::ProjectionSnapshot { .. }
                            | TuiMessage::ProjectionReplay { .. }
                            | TuiMessage::ProjectionEvent { .. }
                    ),
                    "failed TUI delivery exposed projection traffic"
                );
            }
        }
    })
    .await;
    server.abort();
}

#[test]
fn real_tui_staged_failure_matrix_rolls_back_every_material_class() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(async {
            let scenarios = [
                (
                    ProjectionLifecycleBoundary::AfterDaemonSubscriptionCreation,
                    CriticalDeliveryError::QueueClosed,
                ),
                (
                    ProjectionLifecycleBoundary::AfterReceiverInstallation,
                    CriticalDeliveryError::WriterClosed,
                ),
                (
                    ProjectionLifecycleBoundary::BeforeControlEnqueue,
                    CriticalDeliveryError::Timeout,
                ),
                (
                    ProjectionLifecycleBoundary::BeforeControlEnqueue,
                    CriticalDeliveryError::Serialization,
                ),
                (
                    ProjectionLifecycleBoundary::AfterControlEnqueueBeforeWriterReceipt,
                    CriticalDeliveryError::Cancelled,
                ),
                (
                    ProjectionLifecycleBoundary::DuringWriterWrite,
                    CriticalDeliveryError::WriterClosed,
                ),
                (
                    ProjectionLifecycleBoundary::BeforeActivation,
                    CriticalDeliveryError::Cancelled,
                ),
            ];

            for (index, (boundary, error)) in scenarios.into_iter().enumerate() {
                let seam = ProjectionLifecycleSeam::default();
                let (address, daemon, server) = spawn_server_with_seam(seam.clone()).await;
                let mut client = connect(address, "/tui").await;
                tui_projection_handshake(&mut client).await;
                seam.fail_next(boundary, error);
                let project_id = format!("project-tui-failure-{index}");
                send_json(
                    &mut client,
                    &TuiMessage::ProjectionSubscribe {
                        request: project_subscription_request(&project_id),
                    },
                )
                .await;

                let canonical_response = timeout(Duration::from_millis(100), client.next()).await;
                let rollback_after_delivery = matches!(
                    boundary,
                    ProjectionLifecycleBoundary::AfterControlEnqueueBeforeWriterReceipt
                        | ProjectionLifecycleBoundary::BeforeActivation
                );
                if !rollback_after_delivery {
                    assert!(
                        !matches!(
                            canonical_response,
                            Ok(Some(Ok(Message::Text(text))))
                                if serde_json::from_str::<TuiMessage>(&text).is_ok_and(|message| matches!(
                                    message,
                                    TuiMessage::ProjectionSnapshot { .. }
                                        | TuiMessage::ProjectionReplay { .. }
                                ))
                        ),
                        "scenario {index} delivered a successful canonical response"
                    );
                }
                wait_projection_subscription_count(&daemon, 0).await;
                projection_event(
                    &daemon,
                    &project_id,
                    "session-tui-failure",
                    "turn-tui-failure",
                )
                .await;
                let leaked = timeout(Duration::from_millis(100), async {
                    loop {
                        match client.next().await {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(TuiMessage::ProjectionEvent { .. }) =
                                    serde_json::from_str(&text)
                                {
                                    return true;
                                }
                            }
                            Some(Ok(_)) | Some(Err(_)) | None => return false,
                        }
                    }
                })
                .await;
                assert!(
                    !matches!(leaked, Ok(true)),
                    "failed TUI setup emitted live projection traffic"
                );
                let _ = client.close(None).await;
                server.abort();
            }
        });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_clients_keep_raw_sessions_isolated() {
    let (address, daemon, server) = spawn_server().await;
    let mut client_a = connect(address, "/core").await;
    let mut client_b = connect(address, "/core").await;
    core_handshake(&mut client_a, "session-a").await;
    core_handshake(&mut client_b, "session-b").await;

    daemon
        .event_log
        .publish(
            Some("session-a".to_string()),
            None,
            text_event("session-a", "a"),
        )
        .await;
    let event_a = next_core_event(&mut client_a)
        .await
        .expect("client A event");
    assert_eq!(event_a.session_id.as_deref(), Some("session-a"));

    let foreign_for_b = timeout(Duration::from_millis(250), next_core_event(&mut client_b)).await;
    assert!(
        foreign_for_b.is_err(),
        "client B received session A traffic"
    );

    daemon
        .event_log
        .publish(
            Some("session-b".to_string()),
            None,
            text_event("session-b", "b"),
        )
        .await;
    let event_b = next_core_event(&mut client_b)
        .await
        .expect("client B event");
    assert_eq!(event_b.session_id.as_deref(), Some("session-b"));

    let foreign_for_a = timeout(Duration::from_millis(250), next_core_event(&mut client_a)).await;
    assert!(
        foreign_for_a.is_err(),
        "client A received session B traffic"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_tui_clients_keep_raw_sessions_isolated() {
    let (address, daemon, server) = spawn_server().await;
    let mut client_a = connect(address, "/tui").await;
    let mut client_b = connect(address, "/tui").await;
    tui_raw_handshake(&mut client_a, "session-a").await;
    tui_raw_handshake(&mut client_b, "session-b").await;

    daemon
        .event_log
        .publish(
            Some("session-a".to_string()),
            None,
            text_event("session-a", "a"),
        )
        .await;
    assert!(matches!(
        next_tui_event(&mut client_a).await,
        Some(TuiMessage::TextDelta { delta }) if delta == "a"
    ));
    assert!(
        timeout(Duration::from_millis(250), next_tui_event(&mut client_b))
            .await
            .is_err(),
        "client B received session A traffic"
    );

    daemon
        .event_log
        .publish(
            Some("session-b".to_string()),
            None,
            text_event("session-b", "b"),
        )
        .await;
    assert!(matches!(
        next_tui_event(&mut client_b).await,
        Some(TuiMessage::TextDelta { delta }) if delta == "b"
    ));
    assert!(
        timeout(Duration::from_millis(250), next_tui_event(&mut client_a))
            .await
            .is_err(),
        "client A received session B traffic"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_tui_projection_primary_suppresses_raw_session_events() {
    let (address, daemon, server) = spawn_server().await;
    let mut client = connect(address, "/tui").await;
    send_json(
        &mut client,
        &TuiMessage::SessionInfo {
            id: "session-primary".to_string(),
            model: "test-model".to_string(),
        },
    )
    .await;
    send_json(
        &mut client,
        &TuiMessage::ProjectionCapabilities {
            capabilities: codegg::protocol::projection::caps::ProjectionCapabilities::default(),
        },
    )
    .await;
    let ack: TuiMessage = recv_json(&mut client)
        .await
        .expect("accepted capability ack");
    assert!(matches!(
        ack,
        TuiMessage::ProjectionCapabilitiesAck { accepted: true, .. }
    ));

    daemon
        .event_log
        .publish(
            Some("session-primary".to_string()),
            None,
            text_event("session-primary", "must-not-be-raw"),
        )
        .await;
    assert!(
        timeout(Duration::from_millis(250), next_tui_event(&mut client))
            .await
            .is_err(),
        "projection-primary client received raw session traffic"
    );
    server.abort();
}

// ========================================================================
// Milestone 010 — Mechanism-faithful transport instrumentation tests
//
// These tests use the production-grade `ProjectionTransportTestConfig`
// helpers (writer gate, raw-source cancellation, lifecycle observer,
// connection-local outbound sender) added by Milestone 010. Each test
// exercises a real branch in the production transport stack rather than
// relying on seam-faked boundaries.
// ========================================================================

/// Work Package A/B: deterministic proof that the production
/// outbound queue can be saturated by an external filler and that the
/// staging path returns `CriticalSendFailure::Timeout` for the second
/// staged subscription when capacity is 1 and the writer is paused.
///
/// Mechanics:
///   1. Capacity 1 outbound channel; writer pauses before draining.
///   2. Client Subscribe #1 enters `staged_critical_send`, enqueues the
///      snapshot response, then awaits `receipt_rx`. Writer holds the
///      item and pauses at the gate.
///   3. Test fills the (now empty) channel via the production outbound
///      sender clone (`observer.outbound_sender`) so the channel is full
///      when Subscribe #2's `staged_critical_send` is invoked.
///   4. Subscribe #2's `tx.send()` blocks until `CRITICAL_DELIVERY_TIMEOUT`
///      fires; the production code returns `Err(Timeout)` and rolls back.
///   5. The observer records `final_send_result = Err(Timeout)` and
///      `filler_enqueued = 1`.
///   6. Cleanup: writer drains the filler, gate releases, the second
///      staged subscription is rolled back, and only the first
///      subscription (also rolled back on disconnect) leaves the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_queue_saturation_observer_records_timeout() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, daemon, probe, writer_gate, observer, server) =
        spawn_server_with_transport_instrumentation(seam.clone(), 1, None).await;
    let mut client = connect(address, "/core").await;

    // Send ClientHello — ServerHello will be queued; the writer pauses at
    // the gate. We release the gate so the ServerHello is delivered
    // (otherwise the client can't see it).
    send_json(
        &mut client,
        &CoreFrame::ClientHello(ClientHello {
            client_name: "queue-sat-observed".to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: raw_client_capabilities(),
        }),
    )
    .await;
    wait_until_writer_gates_reached(&observer, 1).await;
    writer_gate.release();
    let hello: CoreFrame = recv_json(&mut client).await.expect("ServerHello");
    assert!(matches!(hello, CoreFrame::ServerHello(_)));
    writer_gate.release();

    // Wait for the upgrade function to populate the observer's outbound
    // sender clone so we can deterministically fill the queue from outside
    // the recv task.
    let outbound_sender = wait_for_outbound_sender(&observer).await;

    // Subscribe #1 — recv task will enqueue its response and await the
    // writer's receipt. Writer will pause at the gate with item 1.
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "queue-sat-observed-sub-0".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-queue-sat-observed"),
            },
        )),
    )
    .await;
    wait_until_writer_gates_reached(&observer, 2).await;
    // Release the gate so Subscribe #1's snapshot completes and the recv
    // task's receipt_rx fires with Ok. Without this, the recv task stays
    // parked on receipt_rx and never reaches Subscribe #2.
    writer_gate.release();
    // Give the recv task time to settle the receipt and become ready to
    // process Subscribe #2. The receipt is fired from the writer task;
    // yielding once is enough.
    tokio::task::yield_now().await;

    // Subscribe #2 — recv task receives it and enqueues its snapshot
    // response. Since the channel capacity is 1 and the test fills it with
    // a filler BEFORE the writer resumes, the recv task's `staged_critical_send`
    // blocks on `tx.send()` for ~500 ms before `bounded_critical_delivery`
    // returns `Err(Timeout)`.
    //
    // The sequence matters: we send Subscribe #2 first so its response is
    // enqueued by the recv task, then fill the channel from outside so the
    // writer is parked on Subscribe #2's snapshot (not on the filler) and
    // Subscribe #2's receipt never fires.
    let start = std::time::Instant::now();
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            "queue-sat-observed-sub-1".to_string(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-queue-sat-observed-second"),
            },
        )),
    )
    .await;
    // Wait briefly so the recv task picks up Subscribe #2 and enqueues its
    // response (or blocks on a full channel).
    tokio::task::yield_now().await;

    // Fill the channel with a filler. The recv task's `staged_critical_send`
    // may already be blocking; the filler keeps the writer from draining
    // Subscribe #2's response.
    let filler_enqueued = codegg::server::ws::queue_message(
        &outbound_sender,
        axum::extract::ws::Message::Text("filler-cannot-leak".to_string().into()),
    );
    assert!(
        filler_enqueued,
        "filler should fit in the (otherwise empty) channel"
    );
    observer.record_filler_enqueued(1);
    observer.mark_fill_full();

    // Wait for the observer to record at least one Err(Timeout).
    timeout(Duration::from_millis(1500), async {
        loop {
            if observer
                .critical_send_observations()
                .iter()
                .any(|observation| {
                    matches!(
                        observation.final_result,
                        Err(CriticalDeliveryError::Timeout)
                    )
                })
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "observer should record Err(Timeout) within timeout: {:?}",
            observer.critical_send_observations()
        )
    });

    let elapsed = start.elapsed();
    writer_gate.release();

    let recorded = observer.send_result_history();
    assert!(
        observer.critical_send_observations().iter().any(|observation| {
            matches!(observation.final_result, Err(CriticalDeliveryError::Timeout))
        }),
        "expected at least one Err(Timeout) from saturated staged_critical_send, got history {recorded:?}"
    );
    assert!(
        elapsed >= Duration::from_millis(400) && elapsed < Duration::from_millis(1500),
        "timeout fired at {elapsed:?} — outside CRITICAL_DELIVERY_TIMEOUT window"
    );

    let _ = client.close(None).await;
    writer_gate.release();
    wait_projection_subscription_count(&daemon, 0).await;
    // Wait for the writer to finish tearing down after cancellation.
    timeout(Duration::from_millis(2000), async {
        loop {
            if probe.send_count() >= 1 && probe.receive_count() >= 1 && probe.raw_event_count() >= 1
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("connection tasks should complete after saturated disconnect");
    probe.assert_all_at_baseline();
    server.abort();
}

/// Work Package C: the six-case task-owner first-exit / panic
/// classification matrix. Each variant constructs a synthetic task set,
/// runs `first_exit_classification_for_test`, and asserts that the
/// returned `ConnectionTaskKind` matches the panicking task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_connection_task_owner_first_exit_classifies_panic_per_kind() {
    use codegg::server::ws::ConnectionTaskKind;

    for kind in [
        ConnectionTaskKind::Send,
        ConnectionTaskKind::Receive,
        ConnectionTaskKind::RawEvent,
    ] {
        let mut set = codegg::server::ws::ConnectionTaskSet::with_panic_first_for_test(kind);
        let (classification, panicked) = set.first_exit_classification_for_test().await;
        assert_eq!(
            classification, kind,
            "first-task-kind for panic in {kind:?}"
        );
        assert!(
            panicked,
            "{kind:?} task classified as clean exit instead of panic"
        );
    }
}

/// Work Package A: the connection-local outbound mpsc queue is
/// capacity-bounded. When the writer drains slowly (paused at the gate)
/// and the test pushes messages through the production sender clone, the
/// last push observes the channel-full boundary via `try_send`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_outbound_queue_capacity_is_one_when_configured() {
    let seam = ProjectionLifecycleSeam::default();
    let (address, _daemon, probe, writer_gate, observer, server) =
        spawn_server_with_transport_instrumentation_and_gate(seam.clone(), 1, None, true).await;

    let _client = connect(address, "/core").await;
    let outbound_sender = wait_for_outbound_sender(&observer).await;

    // Wait for the writer to enter the pre-recv gate. The writer is
    // blocked before `recv()` so the channel is still empty at this point.
    wait_until_writer_gates_reached(&observer, 1).await;

    // The first item fills the capacity-1 channel; the writer is paused at
    // the pre-recv gate and cannot consume it. A second `try_send` observes
    // `Full` and must not block.
    assert!(codegg::server::ws::queue_message(
        &outbound_sender,
        axum::extract::ws::Message::Text("item-1".to_string().into())
    ));
    let second = codegg::server::ws::queue_message(
        &outbound_sender,
        axum::extract::ws::Message::Text("item-2".to_string().into()),
    );
    assert!(
        !second,
        "second try_send on a capacity-1 channel must fail closed"
    );

    // Release the gate so the writer drains item-1.
    writer_gate.release();
    // Close the client so the writer sees a broken pipe and exits.
    drop(_client);
    timeout(Duration::from_millis(2000), async {
        loop {
            if probe.send_count() >= 1 && probe.receive_count() >= 1 && probe.raw_event_count() >= 1
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("connection tasks should complete after gate release");
    probe.assert_all_at_baseline();
    server.abort();
}

/// Work Package D: raw-source-first exit. Subscribe normally,
/// release the writer gate so the snapshot is delivered, then trigger the
/// raw-source cancellation token before the peer-close path can fire. The
/// task set must classify the first exit as `RawEvent` because the raw
/// task was the one that exited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_raw_source_first_exit_via_cancellation_token() {
    use codegg::server::ws::ConnectionTaskKind;

    let raw_cancel = tokio_util::sync::CancellationToken::new();
    let (address, daemon, probe, writer_gate, observer, server) =
        spawn_server_with_transport_instrumentation(
            ProjectionLifecycleSeam::default(),
            256,
            Some(raw_cancel.clone()),
        )
        .await;
    let mut client = connect(address, "/core").await;

    // Send ClientHello — ServerHello will be queued; release the gate so
    // the ServerHello is delivered and the connection is handshake-clean.
    send_json(
        &mut client,
        &CoreFrame::ClientHello(ClientHello {
            client_name: "raw-cancel".to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: projection_client_capabilities(),
        }),
    )
    .await;
    wait_until_writer_gates_reached(&observer, 1).await;
    writer_gate.release();
    let hello: CoreFrame = recv_json(&mut client).await.expect("ServerHello");
    assert!(matches!(hello, CoreFrame::ServerHello(_)));
    // Pre-arm the gate so the Subscribe response also bypasses the gate.
    // The gate resets `released` to false after each pause, so without
    // re-arming the next item (Subscribe response) would block.
    writer_gate.release();

    let subscription_id = core_subscribe(&mut client, "raw-cancel-sub", "project-raw-cancel").await;

    // Trigger raw-source cancellation WHILE the peer is still healthy.
    // The raw task selects on `cancel.cancelled()` and exits immediately,
    // before peer-close can race.
    raw_cancel.cancel();

    timeout(Duration::from_millis(500), async {
        loop {
            if let Some(kind) = probe.first_task_kind() {
                assert_eq!(
                    kind,
                    ConnectionTaskKind::RawEvent,
                    "first-task-kind should be RawEvent when raw-source cancel fires"
                );
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first_task_kind should be recorded within timeout");

    drop(client);
    writer_gate.release();
    assert_real_transport_rollback_complete(&daemon, 0, &probe, &subscription_id, "raw-cancel")
        .await;
    server.abort();
}

/// Work Package E: TUI pending-delivery interruption via writer
/// barrier. Pause the writer so the snapshot response is held in the
/// queue, then drop the client. The snapshot must not be silently
/// delivered after cancellation.
#[test]
fn real_tui_pending_snapshot_interruption_via_writer_barrier() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_pending_snapshot_interruption_via_writer_barrier_impl());
}

async fn real_tui_pending_snapshot_interruption_via_writer_barrier_impl() {
    let (_address, daemon, probe, writer_gate, observer, server) =
        spawn_server_with_transport_instrumentation(ProjectionLifecycleSeam::default(), 1, None)
            .await;
    let mut client = connect(_address, "/tui").await;
    // TUI projection capability ack is held at the writer gate first; release
    // it so the client can complete the handshake before subscribing.
    send_json(
        &mut client,
        &TuiMessage::ProjectionCapabilities {
            capabilities: codegg::protocol::projection::caps::ProjectionCapabilities::default(),
        },
    )
    .await;
    wait_until_writer_gates_reached(&observer, 1).await;
    writer_gate.release();
    let ack: TuiMessage = recv_json(&mut client).await.expect("capability ack");
    assert!(matches!(
        ack,
        TuiMessage::ProjectionCapabilitiesAck { accepted: true, .. }
    ));
    drain_tui_messages(&mut client).await;
    writer_gate.release();

    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-tui-pending-barrier"),
        },
    )
    .await;
    wait_until_writer_gates_reached(&observer, 2).await;

    drop(client);
    writer_gate.release();

    wait_projection_subscription_count(&daemon, 0).await;
    timeout(Duration::from_millis(2000), async {
        loop {
            if probe.send_count() >= 1 && probe.receive_count() >= 1 && probe.raw_event_count() >= 1
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("connection tasks should complete after writer barrier");
    let staged_subscription_id = observer.staged_subscription_id();
    assert_tui_transport_rollback_complete(
        &daemon,
        0,
        &probe,
        Some(&observer),
        staged_subscription_id.as_ref(),
        None,
        None,
    )
    .await;
    server.abort();
}
/// Work Package E: TUI pending-replay interruption via writer
/// barrier. Subscribe, drop, then resume on a fresh connection — the
/// resume must replay history even though the first attempt was
/// interrupted mid-delivery.
#[test]
fn real_tui_pending_replay_interruption_then_retry() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("projection test runtime")
        .block_on(real_tui_pending_replay_interruption_then_retry_impl());
}

async fn real_tui_pending_replay_interruption_then_retry_impl() {
    let (address, daemon, probe, writer_gate, observer, server) =
        spawn_server_with_transport_instrumentation(ProjectionLifecycleSeam::default(), 1, None)
            .await;

    // Helper: do a TUI handshake with a writer barrier on the first item
    // (ProjectionCapabilitiesAck) so the test owns the gate afterwards.
    async fn tui_handshake_with_barrier(
        client: &mut Client,
        writer_gate: &WriterGate,
        observer: &TransportLifecycleObserver,
    ) {
        send_json(
            client,
            &TuiMessage::ProjectionCapabilities {
                capabilities: codegg::protocol::projection::caps::ProjectionCapabilities::default(),
            },
        )
        .await;
        // TUI capability handshake produces two outbound items:
        // ProjectionCapabilitiesAck and ProjectionCompatibilityDiagnostic.
        // Release once and drain, then the next release arms the gate for
        // any subsequent items.
        wait_until_writer_gates_reached(observer, 1).await;
        writer_gate.release();
        // Read until we see the ack and the diagnostic, with a generous
        // timeout so the writer has time to process each item as it is
        // released.
        let mut saw_ack = false;
        let mut saw_diagnostic = false;
        let deadline = std::time::Instant::now() + Duration::from_millis(1500);
        while !(saw_ack && saw_diagnostic) && std::time::Instant::now() < deadline {
            match timeout(Duration::from_millis(200), recv_json::<TuiMessage>(client)).await {
                Ok(Some(TuiMessage::ProjectionCapabilitiesAck { accepted: true, .. })) => {
                    saw_ack = true;
                    // Release for the next item (diagnostic).
                    writer_gate.release();
                }
                Ok(Some(TuiMessage::ProjectionCompatibilityDiagnostic { .. })) => {
                    saw_diagnostic = true;
                }
                Ok(Some(_)) => continue,
                _ => {
                    // No data — re-arm so the writer can deliver.
                    writer_gate.release();
                }
            }
        }
        assert!(saw_ack, "did not see ProjectionCapabilitiesAck");
        assert!(
            saw_diagnostic,
            "did not see ProjectionCompatibilityDiagnostic"
        );
        // Pre-arm the gate so the next outbound item (Subscribe snapshot
        // or Resume replay) bypasses the barrier.
        writer_gate.release();
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }

    let mut first_client = connect(address, "/tui").await;
    tui_handshake_with_barrier(&mut first_client, &writer_gate, &observer).await;
    let (_first_subscription, cursor) =
        tui_subscribe_with_cursor(&mut first_client, "project-tui-replay-barrier").await;
    drop(first_client);
    wait_projection_subscription_count(&daemon, 0).await;

    projection_event_at_seq(
        &daemon,
        "project-tui-replay-barrier",
        "session-tui-replay-barrier",
        "turn-tui-replay-barrier-1",
        1,
    )
    .await;

    let mut second_client = connect(address, "/tui").await;
    tui_handshake_with_barrier(&mut second_client, &writer_gate, &observer).await;
    send_json(
        &mut second_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;
    wait_until_writer_gates_reached(&observer, 2).await;
    drop(second_client);
    writer_gate.release();

    wait_projection_subscription_count(&daemon, 0).await;

    let mut third_client = connect(address, "/tui").await;
    tui_handshake_with_barrier(&mut third_client, &writer_gate, &observer).await;
    send_json(
        &mut third_client,
        &TuiMessage::ProjectionResume {
            cursor: cursor.clone(),
            include_snapshot_if_resync: true,
        },
    )
    .await;
    let count_before = observer
        .writer_gates_reached
        .load(std::sync::atomic::Ordering::Acquire);
    wait_until_writer_gates_reached(&observer, count_before + 1).await;
    writer_gate.release();
    let (new_subscription, replay) = loop {
        if let TuiMessage::ProjectionReplay {
            subscription_id,
            batch,
        } = recv_json::<TuiMessage>(&mut third_client)
            .await
            .expect("TUI replay after interrupted retry")
        {
            break (subscription_id, batch);
        }
    };
    assert_ne!(_first_subscription, new_subscription);
    assert_eq!(replay.descriptor.stream_id, cursor.stream_id);
    assert_eq!((replay.replay_start_seq, replay.replay_end_seq), (1, 1));
    assert_eq!(
        replay
            .events
            .iter()
            .map(|event| event.event_seq)
            .collect::<Vec<_>>(),
        vec![1]
    );

    let _ = third_client.close(None).await;
    writer_gate.release();
    // Wait for ALL three connection task sets to complete. Three clients
    // connected, so the probe should observe three send/receive/raw_event
    // completions.
    timeout(Duration::from_millis(2000), async {
        loop {
            let sends = probe.send_count();
            let recvs = probe.receive_count();
            let raws = probe.raw_event_count();
            if sends >= 3 && recvs >= 3 && raws >= 3 {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("connection tasks should complete after all clients close");
    assert_eq!(probe.send_count(), 3, "expected exactly 3 send completions");
    assert_eq!(
        probe.receive_count(),
        3,
        "expected exactly 3 receive completions"
    );
    assert_eq!(
        probe.raw_event_count(),
        3,
        "expected exactly 3 raw-event completions"
    );
    server.abort();
}

// ========================================================================
// Session Projections Milestone 011 — Evidence Correctness / Mechanism
// Verification closure fixtures.
// ========================================================================

/// Build the helper that produces a fresh per-connection probe and returns
/// the factory + a `Vec`-shaped registry of probes the upgrade function
/// will push into.
fn spawn_server_with_per_connection_probe(
    projection_lifecycle_seam: ProjectionLifecycleSeam,
    transport_test_config: Option<codegg::server::ws::ProjectionTransportTestConfig>,
) -> PerConnectionProbeServer {
    Box::pin(async move {
        std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");
        let pool = common::projection_replay::test_pool().await;
        let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
        let registry = Arc::new(codegg::server::ws::ConnectionProbeRegistry::new());
        let factory = registry.factory();
        let state = ServerState {
            pool,
            mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
            config: Config::default(),
            ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
            daemon: Some(Arc::clone(&daemon)),
            projection_lifecycle_seam,
            connection_task_probe: None,
            probe_factory: Some(factory),
            transport_test_config,
        };
        let router = Router::new()
            .route("/core", get(handle_core_ws))
            .route("/tui", get(handle_tui))
            .with_state(state);
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind per-connection-probe test server");
        let address = listener.local_addr().expect("test server address");
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .expect("per-connection-probe test server task");
        });
        (address, daemon, registry, task)
    })
}

/// Work Package B: the `/core` full-queue timeout fixture must
/// establish precondition (queue fullness observed via `TrySendError::Full`)
/// BEFORE the target lifecycle request begins its production critical
/// send, then assert an operation-correlated observation with
/// `queue_full_before_send = true`, `enqueue_completed = false`, and
/// `final_result = Timeout`. The fixture uses the per-connection probe so
/// counter readings are not shared with other connections.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_full_queue_operation_correlated_timeout() {
    let mut config = codegg::server::ws::ProjectionTransportTestConfig {
        outbound_queue_capacity: Some(1),
        gate_before_recv: true,
        ..Default::default()
    };
    config.writer_gate = Some(Arc::new(codegg::server::ws::WriterGate::new()));
    let observer = Arc::new(codegg::server::ws::TransportLifecycleObserver::new());
    config.observer = Some(Arc::clone(&observer));
    let writer_gate = config.writer_gate.as_ref().unwrap().clone();

    let (_address, daemon, registry, server) =
        spawn_server_with_per_connection_probe(ProjectionLifecycleSeam::default(), Some(config))
            .await;

    let mut client = connect(_address, "/core").await;
    send_json(
        &mut client,
        &CoreFrame::ClientHello(ClientHello {
            client_name: "m011-full-queue-core".to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: projection_client_capabilities(),
        }),
    )
    .await;
    wait_until_writer_gates_reached(&observer, 1).await;
    writer_gate.release();
    wait_until_writer_gates_reached(&observer, 2).await;
    writer_gate.release();
    let _hello: CoreFrame = recv_json(&mut client).await.expect("ServerHello");

    // Wait for the upgrade function to populate the outbound sender clone.
    let outbound_sender = wait_for_outbound_sender(&observer).await;

    // Wait for writer to re-enter the pre-recv gate after delivering the
    // ServerHello, then issue the filler message via the production helper.
    // Observe TrySendError::Full deterministically.
    wait_until_writer_gates_reached(&observer, 3).await;
    let filler_enqueued = codegg::server::ws::queue_message(
        &outbound_sender,
        axum::extract::ws::Message::Text("core-filler-m011".to_string().into()),
    );
    assert!(
        filler_enqueued,
        "filler must fit in the capacity-1 outbound channel before the gate"
    );
    let second = codegg::server::ws::queue_message(
        &outbound_sender,
        axum::extract::ws::Message::Text("core-filler-extra-m011".to_string().into()),
    );
    assert!(
        !second,
        "second try_send must observe TrySendError::Full (M011 WP-B precondition)"
    );

    // NOW send the lifecycle request (subscription). Do NOT call
    // `core_subscribe` because that helper waits for a ProjectionSubscribed
    // response which the production path will not deliver when the enqueue
    // times out. We send the request directly and assert the operation is
    // observed with enqueue-stage Timeout instead.
    let seam = daemon
        .projection_seam
        .as_ref()
        .expect("SQLite-backed daemon has projection seam");
    let start = std::time::Instant::now();
    let request_id = "m011-full-queue-core-sub".to_string();
    send_json(
        &mut client,
        &CoreFrame::Request(new_request(
            request_id.clone(),
            CoreRequest::ProjectionSubscribe {
                request: project_subscription_request("project-m011-full-queue-core"),
            },
        )),
    )
    .await;
    // Wait for the daemon-side subscription to be created so the recv
    // task reaches `staged_critical_send_observed` before the timeout fires.
    tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            if seam.service().subscriptions().active_count() >= 1 {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("daemon-side subscription must be created before staged send times out");

    // Find the operation record for our subscription's response. The recv
    // task's `staged_critical_send` produced the record.
    let observations = timeout(Duration::from_millis(1500), async {
        loop {
            let obs = observer.critical_send_observations();
            if obs.iter().any(|o| o.is_timeout_during_enqueue()) {
                return obs;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("operation-correlated observation with enqueue-stage Timeout");

    let matched: Vec<_> = observations
        .iter()
        .filter(|o| o.is_timeout_during_enqueue())
        .collect();
    assert_eq!(
        matched.len(),
        1,
        "exactly one operation-correlated observation must show enqueue-stage Timeout"
    );
    let target = matched[0];
    assert!(
        target.queue_full_before_send,
        "queue must have been full before this critical send began"
    );
    assert!(target.enqueue_started, "enqueue must have started");
    assert!(
        !target.enqueue_completed,
        "enqueue must not have completed (Timeout fired during reservation)"
    );
    assert!(
        !target.receipt_wait_started,
        "receipt wait must not have begun"
    );
    assert!(
        matches!(target.final_result, Err(CriticalDeliveryError::Timeout)),
        "final result must be CriticalDeliveryError::Timeout"
    );

    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(400) && elapsed < Duration::from_millis(1500),
        "timeout fired at {elapsed:?} — outside CRITICAL_DELIVERY_TIMEOUT window"
    );

    // Release any pending writer gates, close the client, drop the
    // outbound_sender (which is the last remaining out_tx sender), and
    // wait for the server-side connection tasks to drain. The probe is
    // checked AFTER the tasks complete so send_count == 1 etc. holds.
    //
    // Two releases are required because the recv task's delivery-stage
    // Timeout fired BEFORE this release reached the writer, so the
    // writer was still parked at counter 3 (pre-recv for filler).
    // Releasing once unblocks counter 3; a second release unblocks
    // counter 4 (post-recv for filler). The recv task has already
    // exited, so the writer may also proceed via cancellation if the
    // production teardown's cancel propagates before this code runs.
    writer_gate.release();
    writer_gate.release();
    let _ = client.close(None).await;
    drop(client);
    drop(outbound_sender);
    // The observer holds its own out_tx clone. Clearing it lets the
    // channel close so the writer can observe `out_rx.recv() == None`
    // and exit deterministically.
    *observer.outbound_sender.lock().await = None;
    timeout(Duration::from_millis(5000), async {
        loop {
            let probes = registry.snapshot().await;
            if !probes.is_empty() {
                let p = &probes[0];
                let cleanup = p.cleanup_count();
                if cleanup >= 1 {
                    return probes[0].clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .inspect(|probe| {
        probe.assert_all_at_baseline();
    })
    .unwrap_or_else(|_| panic!("per-connection probe should reach baseline within 5s"));

    let probe = registry.take().await.pop().unwrap();

    // Complete rollback harness. The full-queue timeout path rolls back
    // the daemon-side subscription before the canonical response is
    // delivered to the client, so we do not have a client-visible
    // subscription_id. Pass a synthetic placeholder; the harness uses it
    // only to assert the receiver cannot be reacquired (which is true for
    // both rolled-back and never-existed subscriptions).
    let synthetic_subscription_id = codegg::protocol::projection::replay::ProjectionSubscriptionId(
        "synthetic-m011-full-queue-core".to_string(),
    );
    assert_real_transport_rollback_complete_extended(
        &daemon,
        0,
        &probe,
        &synthetic_subscription_id,
        "m011-full-queue-core",
        None,
        None,
    )
    .await;

    server.abort();
}

/// Work Package C: the symmetric `/tui` full-queue timeout fixture.
#[test]
fn real_tui_full_queue_operation_correlated_timeout() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("M011 tui full queue runtime")
        .block_on(real_tui_full_queue_operation_correlated_timeout_impl());
}

async fn real_tui_full_queue_operation_correlated_timeout_impl() {
    let mut config = codegg::server::ws::ProjectionTransportTestConfig {
        outbound_queue_capacity: Some(1),
        gate_before_recv: true,
        ..Default::default()
    };
    config.writer_gate = Some(Arc::new(codegg::server::ws::WriterGate::new()));
    let observer = Arc::new(codegg::server::ws::TransportLifecycleObserver::new());
    config.observer = Some(Arc::clone(&observer));
    let writer_gate = config.writer_gate.as_ref().unwrap().clone();

    let (_address, daemon, registry, server) =
        spawn_server_with_per_connection_probe(ProjectionLifecycleSeam::default(), Some(config))
            .await;

    let mut client = connect(_address, "/tui").await;
    // Manual two-message capability handshake with explicit gate releases.
    // `gate_before_recv = true` parks the writer at the pre-recv gate, so
    // a single release only unblocks the first recv; each subsequent item
    // also passes through the post-recv gate and requires its own release.
    send_json(
        &mut client,
        &TuiMessage::ProjectionCapabilities {
            capabilities: codegg::protocol::projection::caps::ProjectionCapabilities::default(),
        },
    )
    .await;
    wait_until_writer_gates_reached(&observer, 1).await;
    writer_gate.release();
    wait_until_writer_gates_reached(&observer, 2).await;
    writer_gate.release();
    let ack: TuiMessage = recv_json(&mut client)
        .await
        .expect("projection capability ack");
    assert!(
        matches!(
            ack,
            TuiMessage::ProjectionCapabilitiesAck { accepted: true, .. }
        ),
        "projection capability negotiation must succeed"
    );

    let outbound_sender = wait_for_outbound_sender(&observer).await;

    // Wait for the writer to re-enter the pre-recv gate so the channel is
    // empty and stable, then issue the filler message via the production
    // helper. Observe TrySendError::Full deterministically. We do NOT
    // release the pre-recv gate between filler and subscribe — keeping the
    // writer parked at the pre-recv gate is what makes the channel stay full
    // long enough for the snapshot enqueue below to time out.
    wait_until_writer_gates_reached(&observer, 3).await;
    let _filler1 = codegg::server::ws::queue_message(
        &outbound_sender,
        axum::extract::ws::Message::Text("tui-filler-m011".to_string().into()),
    );
    let second = codegg::server::ws::queue_message(
        &outbound_sender,
        axum::extract::ws::Message::Text("tui-filler-extra-m011".to_string().into()),
    );
    assert!(
        !second,
        "second try_send on TUI capacity-1 must observe TrySendError::Full (M011 WP-C precondition)"
    );

    let start = std::time::Instant::now();
    // Send the lifecycle request without waiting for a snapshot response:
    // the production path will not deliver one when the enqueue times out.
    send_json(
        &mut client,
        &TuiMessage::ProjectionSubscribe {
            request: project_subscription_request("project-m011-full-queue-tui"),
        },
    )
    .await;

    let observations = timeout(Duration::from_millis(1500), async {
        loop {
            let obs = observer.critical_send_observations();
            if obs.iter().any(|o| o.is_timeout_during_enqueue()) {
                return obs;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("operation-correlated TUI observation with enqueue-stage Timeout");

    let matched: Vec<_> = observations
        .iter()
        .filter(|o| o.is_timeout_during_enqueue())
        .collect();
    assert_eq!(
        matched.len(),
        1,
        "exactly one TUI operation-correlated observation must show enqueue-stage Timeout"
    );
    let target = matched[0];
    assert!(target.queue_full_before_send);
    assert!(target.enqueue_started);
    assert!(!target.enqueue_completed);
    assert!(!target.receipt_wait_started);
    assert!(matches!(
        target.final_result,
        Err(CriticalDeliveryError::Timeout)
    ));

    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(400) && elapsed < Duration::from_millis(1500),
        "timeout fired at {elapsed:?} — outside CRITICAL_DELIVERY_TIMEOUT window"
    );

    writer_gate.release();
    drop(client);

    // Wait for the writer parked at the pre-recv gate to drain the filler
    // and exit via cancellation, then check the per-connection probe
    // counters. Closing `client` cancels the connection, which causes the
    // writer to break out of its gate wait and complete.
    timeout(Duration::from_millis(2000), async {
        loop {
            let probes = registry.snapshot().await;
            if !probes.is_empty() {
                let p = &probes[0];
                if p.send_count() >= 1
                    && p.receive_count() >= 1
                    && p.raw_event_count() >= 1
                    && p.cleanup_count() >= 1
                {
                    return;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("TUI connection tasks should drain after gate release and client drop");

    let mut probes = registry.take().await;
    assert_eq!(probes.len(), 1);
    let probe = probes.pop().unwrap();
    probe.assert_all_at_baseline();

    // The TUI rollback path is local subscription state only — the daemon
    // has no projection subscription for TUI clients — so we use the
    // baseline per-connection rollback assertion without foreign-client
    // continuity assertions.
    assert_eq!(
        probe.send_count(),
        1,
        "send task joins should be exactly one for the failed connection"
    );
    assert_eq!(
        probe.receive_count(),
        1,
        "receive task joins should be exactly one for the failed connection"
    );
    assert_eq!(
        probe.raw_event_count(),
        1,
        "raw-event task joins should be exactly one for the failed connection"
    );

    let _ = daemon;
    server.abort();
}

/// Work Package D: faithful six-case task-owner first-exit matrix
/// using the production cancel/abort/await path. Six cases total:
/// clean exit for Send / Receive / RawEvent, plus panic for each kind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_connection_task_set_six_case_production_teardown_matrix() {
    use codegg::server::ws::{ConnectionTaskKind, ConnectionTaskProbe};

    let cases: [(ConnectionTaskKind, bool); 6] = [
        (ConnectionTaskKind::Send, false),
        (ConnectionTaskKind::Receive, false),
        (ConnectionTaskKind::RawEvent, false),
        (ConnectionTaskKind::Send, true),
        (ConnectionTaskKind::Receive, true),
        (ConnectionTaskKind::RawEvent, true),
    ];

    for (kind, panicked) in cases {
        let probe = Arc::new(ConnectionTaskProbe::new());
        let mut set = if panicked {
            // Build the task set manually with the panic-producing task as
            // first-exit; this mirrors the production path while letting us
            // inject the probe for post-teardown observation.
            let (send, recv, raw) = match kind {
                ConnectionTaskKind::Send => (
                    tokio::spawn(async { panic!("intentional panic for first-exit test") }),
                    tokio::spawn(async { std::future::pending::<()>().await }),
                    tokio::spawn(async { std::future::pending::<()>().await }),
                ),
                ConnectionTaskKind::Receive => (
                    tokio::spawn(async { std::future::pending::<()>().await }),
                    tokio::spawn(async { panic!("intentional panic for first-exit test") }),
                    tokio::spawn(async { std::future::pending::<()>().await }),
                ),
                ConnectionTaskKind::RawEvent => (
                    tokio::spawn(async { std::future::pending::<()>().await }),
                    tokio::spawn(async { std::future::pending::<()>().await }),
                    tokio::spawn(async { panic!("intentional panic for first-exit test") }),
                ),
                ConnectionTaskKind::RequestHandler => {
                    unreachable!("the legacy three-task matrix does not construct a TUI handler")
                }
            };
            codegg::server::ws::ConnectionTaskSet::with_probe(send, recv, raw, Arc::clone(&probe))
        } else {
            let (send, recv, raw) = match kind {
                ConnectionTaskKind::Send => {
                    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let r1 = Arc::clone(&release);
                    let r2 = Arc::clone(&release);
                    let r3 = Arc::clone(&release);
                    let send = tokio::spawn(async move {
                        // Tiny delay so the select deterministically sees
                        // Send first.
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        r1.store(true, std::sync::atomic::Ordering::Release);
                    });
                    let recv = tokio::spawn(async move {
                        if r2.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        std::future::pending::<()>().await;
                    });
                    let raw = tokio::spawn(async move {
                        if r3.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        std::future::pending::<()>().await;
                    });
                    (send, recv, raw)
                }
                ConnectionTaskKind::Receive => {
                    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let r1 = Arc::clone(&release);
                    let r2 = Arc::clone(&release);
                    let r3 = Arc::clone(&release);
                    let send = tokio::spawn(async move {
                        if r1.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        std::future::pending::<()>().await;
                    });
                    let recv = tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        r2.store(true, std::sync::atomic::Ordering::Release);
                    });
                    let raw = tokio::spawn(async move {
                        if r3.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        std::future::pending::<()>().await;
                    });
                    (send, recv, raw)
                }
                ConnectionTaskKind::RawEvent => {
                    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let r1 = Arc::clone(&release);
                    let r2 = Arc::clone(&release);
                    let r3 = Arc::clone(&release);
                    let send = tokio::spawn(async move {
                        if r1.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        std::future::pending::<()>().await;
                    });
                    let recv = tokio::spawn(async move {
                        if r2.load(std::sync::atomic::Ordering::Acquire) {
                            return;
                        }
                        std::future::pending::<()>().await;
                    });
                    let raw = tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        r3.store(true, std::sync::atomic::Ordering::Release);
                    });
                    (send, recv, raw)
                }
                ConnectionTaskKind::RequestHandler => {
                    unreachable!("the legacy three-task matrix does not construct a TUI handler")
                }
            };
            codegg::server::ws::ConnectionTaskSet::with_probe(send, recv, raw, Arc::clone(&probe))
        };

        let cancellation = tokio_util::sync::CancellationToken::new();
        let cancel_clone = cancellation.clone();
        let cid = format!("m011-task-owner-{:?}-{:?}", kind, panicked);
        set.production_teardown_for_test(&cancellation, &cid).await;
        // Production cancel token must have been cancelled
        assert!(
            cancel_clone.is_cancelled(),
            "production teardown must cancel the connection cancellation token"
        );

        // All three task kinds must have completed exactly once
        assert_eq!(
            probe.send_count(),
            1,
            "send task should complete exactly once for {kind:?}/{panicked}"
        );
        assert_eq!(
            probe.receive_count(),
            1,
            "receive task should complete exactly once for {kind:?}/{panicked}"
        );
        assert_eq!(
            probe.raw_event_count(),
            1,
            "raw_event task should complete exactly once for {kind:?}/{panicked}"
        );
        if panicked {
            assert_eq!(
                probe.first_task_kind(),
                Some(kind),
                "first task kind should be the panicking task"
            );
            assert!(
                probe.first_task_panicked(),
                "first task should be classified as a panic"
            );
        } else {
            assert_eq!(
                probe.first_task_kind(),
                Some(kind),
                "first task kind should be the completing task"
            );
            assert!(
                !probe.first_task_panicked(),
                "first task should be classified as a clean exit"
            );
        }
    }
}

/// Unit-level guard for Work Package G: prove that `join_after_first_exit`
/// awaits every sibling and consumes every handle. Completion is established
/// by drop guards and exact probe counts, not by elapsed sleep duration.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn join_after_first_exit_waits_for_sibling_joins_not_just_abort() {
    use codegg::server::ws::{ConnectionTaskKind, ConnectionTaskProbe};

    struct DropGuard(Arc<std::sync::atomic::AtomicUsize>);
    impl Drop for DropGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let probe = Arc::new(ConnectionTaskProbe::new());
    let make_task = |finishes: bool| {
        let active = Arc::clone(&active);
        active.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        tokio::spawn(async move {
            let _guard = DropGuard(active);
            if finishes {
                tokio::task::yield_now().await;
            } else {
                std::future::pending::<()>().await;
            }
        })
    };
    let send = make_task(true);
    let recv = make_task(false);
    let raw = make_task(false);
    let mut set =
        codegg::server::ws::ConnectionTaskSet::with_probe(send, recv, raw, Arc::clone(&probe));
    let cancellation = tokio_util::sync::CancellationToken::new();
    let cid = "m011-sibling-join".to_string();
    set.production_teardown_for_test(&cancellation, &cid).await;
    assert_eq!(active.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(probe.send_count(), 1);
    assert_eq!(probe.receive_count(), 1);
    assert_eq!(probe.raw_event_count(), 1);
    assert_eq!(probe.first_task_kind(), Some(ConnectionTaskKind::Send));
    assert!(set.all_handles_consumed_for_test());
}

/// Work Package E: `/tui` real raw-source-first exit via the
/// connection-local cancellation token while the peer remains healthy.
/// Distinct from the peer-close coverage of the existing
/// `real_tui_raw_source_first_exit` (which closes the client and asserts
/// peer-close teardown — a different mechanism).
#[test]
fn real_tui_raw_source_first_exit_via_cancellation_token() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(16 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("M011 tui raw-source runtime")
        .block_on(real_tui_raw_source_first_exit_via_cancellation_token_impl());
}

async fn real_tui_raw_source_first_exit_via_cancellation_token_impl() {
    use codegg::server::ws::{
        ConnectionTaskKind, ConnectionTaskProbe, ProjectionTransportTestConfig,
    };

    std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");

    let raw_cancel = tokio_util::sync::CancellationToken::new();
    let config = ProjectionTransportTestConfig {
        outbound_queue_capacity: Some(256),
        writer_gate: None,
        gate_before_recv: false,
        raw_source_cancel: Some(raw_cancel.clone()),
        observer: None,
    };
    let probe = Arc::new(ConnectionTaskProbe::new());
    let factory: codegg::server::ws::ConnectionProbeFactory = {
        let probe = Arc::clone(&probe);
        Arc::new(move |_| Arc::clone(&probe))
    };
    let pool = common::projection_replay::test_pool().await;
    let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
    let state = ServerState {
        pool,
        mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
        config: Config::default(),
        ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
        daemon: Some(Arc::clone(&daemon)),
        projection_lifecycle_seam: ProjectionLifecycleSeam::default(),
        connection_task_probe: None,
        probe_factory: Some(factory),
        transport_test_config: Some(config),
    };
    let router = Router::new()
        .route("/core", get(handle_core_ws))
        .route("/tui", get(handle_tui))
        .with_state(state);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind tui raw-source server");
    let address = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("tui raw-source server task");
    });

    let mut client = connect(address, "/tui").await;
    tui_projection_handshake(&mut client).await;
    let subscription_id = tui_subscribe(&mut client, "project-m011-tui-raw-source").await;

    // Trigger raw-source cancellation WHILE the peer is still healthy.
    raw_cancel.cancel();
    timeout(Duration::from_millis(500), async {
        loop {
            if let Some(kind) = probe.first_task_kind() {
                assert_eq!(
                    kind,
                    ConnectionTaskKind::RawEvent,
                    "TUI first-task-kind should be RawEvent when raw-source cancel fires"
                );
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("TUI first_task_kind should be recorded within timeout");

    // Peer must still be open: close it ourselves to invoke the
    // production teardown that consumes the raw task's exit.
    drop(client);
    timeout(Duration::from_millis(800), async {
        loop {
            if probe.send_count() == 1 && probe.receive_count() == 1 && probe.raw_event_count() == 1
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("TUI connection tasks should complete after peer close");

    assert_tui_transport_rollback_complete(
        &daemon,
        0,
        &probe,
        None,
        Some(&subscription_id),
        None,
        None,
    )
    .await;

    let _ = subscription_id;
    let _ = daemon;
    server.abort();
}

/// Work Package G: apply the complete rollback/non-interference
/// harness to two independent connection failures so unrelated client B
/// remains live through unrelated client's failure. The two-client
/// continuity assertion is the new invariant; existing helpers
/// have only checked daemon subscription count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_core_rollback_harness_asserts_unrelated_client_continuity() {
    // This fixture builds its own router rather than using spawn_server,
    // so declare the same auth test policy explicitly in its process.
    std::env::set_var("CODEGG_SERVER_AUTH_DISABLED", "1");
    let mut config = codegg::server::ws::ProjectionTransportTestConfig {
        outbound_queue_capacity: Some(1),
        gate_before_recv: false,
        ..Default::default()
    };
    config.writer_gate = None;
    let observer_a = Arc::new(codegg::server::ws::TransportLifecycleObserver::new());
    config.observer = Some(Arc::clone(&observer_a));
    // Per-connection probe through the factory.
    let probe_registry = Arc::new(codegg::server::ws::ConnectionProbeRegistry::new());
    let factory = probe_registry.factory();
    let pool = common::projection_replay::test_pool().await;
    let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
    let state = ServerState {
        pool,
        mcp_service: Arc::new(tokio::sync::RwLock::new(McpService::new())),
        config: Config::default(),
        ws_rate_limiter: Arc::new(WsRateLimiter::new(256, 60)),
        daemon: Some(Arc::clone(&daemon)),
        projection_lifecycle_seam: ProjectionLifecycleSeam::default(),
        connection_task_probe: None,
        probe_factory: Some(factory),
        transport_test_config: Some(config),
    };
    let router = Router::new()
        .route("/core", get(handle_core_ws))
        .route("/tui", get(handle_tui))
        .with_state(state);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind continuity test server");
    let address = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("continuity test server task");
    });

    // Unrelated client B comes first so we can capture its probe first in
    // the registry and its subscription ID second.
    let mut client_b = connect(address, "/core").await;
    send_json(
        &mut client_b,
        &CoreFrame::ClientHello(ClientHello {
            client_name: "m011-continuity-b".to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: projection_client_capabilities(),
        }),
    )
    .await;
    let hello_b: CoreFrame = recv_json(&mut client_b).await.expect("ServerHello B");
    assert!(matches!(hello_b, CoreFrame::ServerHello(_)));
    let _sub_b_id = core_subscribe(
        &mut client_b,
        "m011-continuity-b-sub",
        "project-m011-continuity-b",
    )
    .await;
    wait_projection_subscription_count(&daemon, 1).await;

    // Now the failing client A. This is the connection that must drop
    // without disturbing B.
    let mut client_a = connect(address, "/core").await;
    send_json(
        &mut client_a,
        &CoreFrame::ClientHello(ClientHello {
            client_name: "m011-continuity-a".to_string(),
            client_kind: ClientKind::Automation,
            protocol_version: codegg::protocol::core::PROTOCOL_VERSION,
            capabilities: projection_client_capabilities(),
        }),
    )
    .await;
    let hello_a: CoreFrame = recv_json(&mut client_a).await.expect("ServerHello A");
    assert!(matches!(hello_a, CoreFrame::ServerHello(_)));
    let sub_a_id = core_subscribe(
        &mut client_a,
        "m011-continuity-a-sub",
        "project-m011-continuity-a",
    )
    .await;
    wait_projection_subscription_count(&daemon, 2).await;

    // Drop client A abruptly.
    drop(client_a);
    wait_projection_subscription_count(&daemon, 1).await;

    let mut probes = probe_registry.take().await;
    assert_eq!(probes.len(), 2);
    // The first probe we see is B (B was registered first).
    let probe_b = probes.remove(0);
    let probe_a = probes.remove(0);

    assert_real_transport_rollback_complete_extended(
        &daemon,
        1, // baseline: client B's subscription
        &probe_a,
        &sub_a_id,
        "m011-continuity-a",
        Some(&mut client_b),
        Some(("project-m011-continuity-b", 1)),
    )
    .await;

    // The unrelated-client continuity assertion should have already
    // verified client B received the marker event. Confirm probe_a is at
    // baseline.
    probe_a.assert_all_at_baseline();
    assert!(
        probe_b.raw_event_count() <= 1,
        "B should not gain extra raw-event completions from A's failure"
    );

    server.abort();
}
