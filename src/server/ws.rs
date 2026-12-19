use std::sync::Arc;
use tokio::sync::Mutex;

use axum::{
    extract::{ws::WebSocket, ConnectInfo, FromRequestParts, State, WebSocketUpgrade},
    http::StatusCode,
    response::IntoResponse,
};
use futures_util::{FutureExt, SinkExt, StreamExt};
use tokio::sync::{mpsc, oneshot, RwLock};
use tokio::task::{JoinError, JoinHandle};
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::core::transport::projection::{
    bounded_critical_delivery, CriticalDeliveryError, OwnedProjectionLifecycle,
    OwnedProjectionSubscription, ProjectionConnectionMode, ProjectionConnectionState,
    ProjectionLifecycleBoundary, ProjectionLifecycleSeam,
};
use crate::error::AxumServerRuntimeError;
use crate::protocol::core::{CoreEvent, CoreRequest, EventEnvelope};
use crate::protocol::frames::{CoreFrame, ServerCapabilities, ServerHello};
use crate::protocol::tui::TuiMessage;
use crate::server::rpc::{RpcError, RpcRequest, RpcResponse};
use crate::server::scope::{resolve_context, ScopeQuery};
pub use crate::server::state::{ConnectionProbeFactory, ConnectionProbeRegistry};

const WS_OUTBOUND_QUEUE_CAPACITY: usize = 256;
const TUI_REQUEST_QUEUE_CAPACITY: usize = 32;
/// Inbound WebSocket message/frame caps applied at every upgrade.
/// Axum's defaults are 64 MiB/16 MiB per connection; these are sized to
/// the largest legitimate RPC/TUI command so several near-limit
/// connections cannot create memory pressure. Keep in sync with the
/// queue-capacity bounds covered by `check_websocket_bounds.py`.
const WS_MAX_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const WS_MAX_FRAME_SIZE: usize = 4 * 1024 * 1024;

/// Apply the shared inbound size limits to an upgrade request.
fn limit_ws(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.max_message_size(WS_MAX_MESSAGE_SIZE)
        .max_frame_size(WS_MAX_FRAME_SIZE)
}

/// Connection-local task completion probe. Each counter tracks how many
/// tasks of the given kind have completed within this connection. Tests
/// read the counters after handler exit to verify lifecycle invariants.
/// The probe is connection-scoped and never shared across connections.
#[derive(Debug, Default)]
pub struct ConnectionTaskProbe {
    pub send_completed: std::sync::atomic::AtomicUsize,
    pub receive_completed: std::sync::atomic::AtomicUsize,
    pub request_handler_completed: std::sync::atomic::AtomicUsize,
    pub raw_event_completed: std::sync::atomic::AtomicUsize,
    pub projection_forwarders_joined: Arc<std::sync::atomic::AtomicUsize>,
    pub projection_forwarders_installed: Arc<std::sync::atomic::AtomicUsize>,
    pub cleanup_calls: std::sync::atomic::AtomicUsize,
    pub connection_cancel_fired: std::sync::atomic::AtomicUsize,
    first_task_kind: std::sync::atomic::AtomicI64,
    first_task_panicked: std::sync::atomic::AtomicBool,
    tui_task_set: std::sync::atomic::AtomicBool,
}

const FIRST_TASK_KIND_NONE: i64 = -1;
const FIRST_TASK_KIND_SEND: i64 = 0;
const FIRST_TASK_KIND_RECEIVE: i64 = 1;
const FIRST_TASK_KIND_RAW_EVENT: i64 = 2;
const FIRST_TASK_KIND_REQUEST_HANDLER: i64 = 3;

fn first_task_kind_to_i64(kind: ConnectionTaskKind) -> i64 {
    match kind {
        ConnectionTaskKind::Send => FIRST_TASK_KIND_SEND,
        ConnectionTaskKind::Receive => FIRST_TASK_KIND_RECEIVE,
        ConnectionTaskKind::RawEvent => FIRST_TASK_KIND_RAW_EVENT,
        ConnectionTaskKind::RequestHandler => FIRST_TASK_KIND_REQUEST_HANDLER,
    }
}

fn first_task_kind_from_i64(value: i64) -> Option<ConnectionTaskKind> {
    match value {
        FIRST_TASK_KIND_SEND => Some(ConnectionTaskKind::Send),
        FIRST_TASK_KIND_RECEIVE => Some(ConnectionTaskKind::Receive),
        FIRST_TASK_KIND_RAW_EVENT => Some(ConnectionTaskKind::RawEvent),
        FIRST_TASK_KIND_REQUEST_HANDLER => Some(ConnectionTaskKind::RequestHandler),
        _ => None,
    }
}

impl ConnectionTaskProbe {
    pub fn new() -> Self {
        Self {
            first_task_kind: std::sync::atomic::AtomicI64::new(FIRST_TASK_KIND_NONE),
            first_task_panicked: std::sync::atomic::AtomicBool::new(false),
            ..Self::default()
        }
    }

    pub fn send_count(&self) -> usize {
        self.send_completed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn receive_count(&self) -> usize {
        self.receive_completed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn raw_event_count(&self) -> usize {
        self.raw_event_completed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn request_handler_count(&self) -> usize {
        self.request_handler_completed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn forwarder_count(&self) -> usize {
        self.projection_forwarders_joined
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn installed_forwarder_count(&self) -> usize {
        self.projection_forwarders_installed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn cleanup_count(&self) -> usize {
        self.cleanup_calls
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn connection_cancel_count(&self) -> usize {
        self.connection_cancel_fired
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn mark_tui_task_set(&self) {
        self.tui_task_set
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn record_connection_cancel(&self) {
        self.connection_cancel_fired
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    pub fn first_task_kind(&self) -> Option<ConnectionTaskKind> {
        first_task_kind_from_i64(
            self.first_task_kind
                .load(std::sync::atomic::Ordering::Acquire),
        )
    }

    pub fn first_task_panicked(&self) -> bool {
        self.first_task_panicked
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn assert_all_tasks_completed(&self) {
        assert_eq!(
            self.send_count(),
            1,
            "expected exactly one send task completion"
        );
        assert_eq!(
            self.receive_count(),
            1,
            "expected exactly one receive task completion"
        );
        if self.tui_task_set.load(std::sync::atomic::Ordering::Acquire) {
            assert_eq!(
                self.request_handler_count(),
                1,
                "expected exactly one TUI request-handler completion"
            );
        }
        assert_eq!(
            self.raw_event_count(),
            1,
            "expected exactly one raw-event task completion"
        );
    }

    pub fn assert_all_at_baseline(&self) {
        self.assert_all_tasks_completed();
        assert_eq!(self.cleanup_count(), 1, "expected exactly one cleanup pass");
        assert_eq!(
            self.connection_cancel_count(),
            1,
            "expected exactly one connection cancellation firing"
        );
    }

    pub fn assert_first_task_kind(&self, kind: ConnectionTaskKind) {
        assert_eq!(
            self.first_task_kind(),
            Some(kind),
            "expected first task kind {kind:?}, observed {:?}",
            self.first_task_kind()
        );
    }
}

type WsMessage = axum::extract::ws::Message;
pub type WsSender = mpsc::Sender<OutboundMessage>;

type CriticalSendFailure = CriticalDeliveryError;

fn send_delivery_receipt(
    receipt: oneshot::Sender<Result<(), CriticalSendFailure>>,
    result: Result<(), CriticalSendFailure>,
) {
    if receipt.send(result).is_err() {
        tracing::debug!("WebSocket delivery receipt receiver closed");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboundRoute {
    Control,
    Raw { generation: u64 },
}

pub struct OutboundMessage {
    pub message: WsMessage,
    pub receipt: Option<oneshot::Sender<Result<(), CriticalSendFailure>>>,
    pub route: OutboundRoute,
}

/// Connection-local test configuration. Production callers leave every
/// field at `None`; the wiring below falls back to the production defaults
/// (`WS_OUTBOUND_QUEUE_CAPACITY`, no gate, no observer). Each field is
/// connection-scoped: it lives on the `ServerState` clone that the test
/// owns and is consulted once per `upgrade_*` call.
#[derive(Clone, Default)]
pub struct ProjectionTransportTestConfig {
    /// Override the per-connection outbound mpsc channel capacity. Tests
    /// typically set this to `1` or `2` so a real `mpsc::Sender::send`
    /// can deterministically wait on capacity.
    pub outbound_queue_capacity: Option<usize>,
    /// Pause the writer immediately before draining a queued item.
    /// The gate is consulted once per outbound item; tests use it to keep
    /// a response queued while they fill the channel from the same
    /// sender clone.
    pub writer_gate: Option<Arc<WriterGate>>,
    /// If `true`, the writer pauses before each `recv()` call as well as
    /// after. This lets tests fill the bounded mpsc queue while the writer
    /// is blocked, so a subsequent `try_send` observes `Full`
    /// deterministically. Defaults to `false` to preserve the existing
    /// post-recv gate behavior.
    pub gate_before_recv: bool,
    /// Cancel a single connection task by kind, simulating raw-source
    /// termination while peer and writer remain open. Tests acquire the
    /// raw-source cancellation token via this control.
    pub raw_source_cancel: Option<CancellationToken>,
    /// Observer that records queue-fill observations, the final
    /// `CriticalDeliveryError` returned by the production critical send,
    /// and the first terminal task kind. Required for queue-saturation
    /// and raw-first fixtures.
    pub observer: Option<Arc<TransportLifecycleObserver>>,
}

/// A one-shot gate applied at the writer's per-item boundary. Tests call
/// `release()` to allow the writer to proceed; dropping the gate without
/// releasing it lets the connection cancellation token win.
#[derive(Debug)]
pub struct WriterGate {
    entered: std::sync::atomic::AtomicBool,
    released: std::sync::atomic::AtomicBool,
    entered_notify: tokio::sync::Notify,
    released_notify: tokio::sync::Notify,
}

impl WriterGate {
    pub fn new() -> Self {
        Self {
            entered: std::sync::atomic::AtomicBool::new(false),
            released: std::sync::atomic::AtomicBool::new(false),
            entered_notify: tokio::sync::Notify::new(),
            released_notify: tokio::sync::Notify::new(),
        }
    }

    pub async fn wait_until_entered(&self) {
        loop {
            if self.entered.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            let notified = self.entered_notify.notified();
            if self.entered.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }

    pub fn release(&self) {
        self.released
            .store(true, std::sync::atomic::Ordering::Release);
        self.released_notify.notify_one();
    }

    pub(crate) async fn wait(
        &self,
        cancellation: &CancellationToken,
        observer: Option<&Arc<TransportLifecycleObserver>>,
    ) {
        // Reset `entered` so `wait_until_entered` re-waits on the next call.
        self.entered
            .store(false, std::sync::atomic::Ordering::Release);
        self.entered
            .store(true, std::sync::atomic::Ordering::Release);
        self.entered_notify.notify_one();
        if let Some(observer) = observer {
            observer
                .writer_gates_reached
                .fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        loop {
            if self.released.load(std::sync::atomic::Ordering::Acquire) {
                // Reset for the next item so the gate can pause again.
                self.released
                    .store(false, std::sync::atomic::Ordering::Release);
                return;
            }
            let notified = self.released_notify.notified();
            if self.released.load(std::sync::atomic::Ordering::Acquire) {
                self.released
                    .store(false, std::sync::atomic::Ordering::Release);
                return;
            }
            let cancellation_fired = tokio::select! {
                biased;
                _ = cancellation.cancelled() => true,
                _ = notified => false,
            };
            if cancellation_fired {
                return;
            }
            // notify fired: re-check `released` at the top of the loop.
        }
    }

    /// Pre-recv gate: pause the writer before it attempts to receive from
    /// any outbound channel. This lets a test fill the bounded mpsc queue
    /// while the writer is blocked, so a subsequent `try_send` observes
    /// `Full` deterministically. The gate uses the same `entered`/`released`
    /// flags as the post-recv gate; a single `WriterGate` can serve both
    /// purposes if the test calls `wait_until_entered` to synchronize.
    pub(crate) async fn wait_pre_recv(
        &self,
        cancellation: &CancellationToken,
        observer: Option<&Arc<TransportLifecycleObserver>>,
    ) {
        self.entered
            .store(false, std::sync::atomic::Ordering::Release);
        self.entered
            .store(true, std::sync::atomic::Ordering::Release);
        self.entered_notify.notify_one();
        if let Some(observer) = observer {
            observer
                .writer_gates_reached
                .fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        loop {
            if self.released.load(std::sync::atomic::Ordering::Acquire) {
                self.released
                    .store(false, std::sync::atomic::Ordering::Release);
                return;
            }
            let notified = self.released_notify.notified();
            if self.released.load(std::sync::atomic::Ordering::Acquire) {
                self.released
                    .store(false, std::sync::atomic::Ordering::Release);
                return;
            }
            let cancellation_fired = tokio::select! {
                biased;
                _ = cancellation.cancelled() => true,
                _ = notified => false,
            };
            if cancellation_fired {
                return;
            }
            // notify fired: re-check `released` at the top of the loop.
        }
    }
}

impl Default for WriterGate {
    fn default() -> Self {
        Self::new()
    }
}

/// Connection-local lifecycle observer. Tests clone this `Arc` so they
/// can read counters after the connection ends. Only the production code
/// populates these fields.
#[derive(Debug, Default)]
pub struct TransportLifecycleObserver {
    connection_id: std::sync::Mutex<Option<String>>,
    pub queue_capacity: std::sync::atomic::AtomicUsize,
    pub filler_enqueued: std::sync::atomic::AtomicUsize,
    pub fill_full_observed: std::sync::atomic::AtomicBool,
    pub final_send_result: std::sync::Mutex<Option<Result<(), CriticalSendFailure>>>,
    /// Every recorded `critical_send` / `staged_critical_send` final
    /// result. Saturation tests inspect this vector to assert that the
    /// saturated path returned `Err(Timeout)` somewhere in the
    /// connection's lifetime.
    pub send_result_history: std::sync::Mutex<Vec<Result<(), CriticalSendFailure>>>,
    pub writer_gates_reached: std::sync::atomic::AtomicUsize,
    /// A clone of the connection's outbound mpsc sender. The upgrade
    /// function stores this when an observer is configured so saturation
    /// tests can deterministically fill the queue from outside the recv
    /// task.
    pub outbound_sender: tokio::sync::Mutex<Option<WsSender>>,
    /// Operation-correlated critical-send observations. Each
    /// `staged_critical_send` / `critical_send` call records one entry
    /// describing the precise precondition, stage timing, and final typed
    /// result for the operation that triggered it. Entries are
    /// connection-local and remain payload-free.
    pub critical_send_observations: std::sync::Mutex<Vec<CriticalSendObservation>>,
    /// The daemon-issued subscription id observed at the staged boundary.
    /// This is test evidence only; production cleanup still derives
    /// ownership from the connection id and connection-local state.
    staged_subscription_id:
        std::sync::Mutex<Option<crate::protocol::projection::replay::ProjectionSubscriptionId>>,
}

/// One observation per `critical_send` / `staged_critical_send` call. Used
/// by evidence-correctness fixtures to attribute a timeout to the exact
/// production operation that produced it.
#[derive(Debug, Clone)]
pub struct CriticalSendObservation {
    pub operation_id: u64,
    pub request_kind: &'static str,
    pub boundary: Option<&'static str>,
    pub queue_capacity: usize,
    pub queue_remaining_capacity_before_send: usize,
    pub queue_full_before_send: bool,
    pub enqueue_started: bool,
    pub enqueue_completed: bool,
    pub receipt_wait_started: bool,
    pub final_result: Result<(), CriticalSendFailure>,
}

#[derive(Debug, Clone, Copy)]
struct CriticalSendContext {
    operation_id: u64,
    request_kind: &'static str,
    boundary: Option<&'static str>,
}

impl CriticalSendObservation {
    pub fn is_timeout_during_enqueue(&self) -> bool {
        matches!(self.final_result, Err(CriticalSendFailure::Timeout))
            && self.queue_full_before_send
            && self.enqueue_started
            && !self.enqueue_completed
    }
}

impl TransportLifecycleObserver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_queue_capacity(&self, capacity: usize) {
        self.queue_capacity
            .store(capacity, std::sync::atomic::Ordering::Release);
    }

    pub fn record_connection_id(&self, connection_id: impl Into<String>) {
        if let Ok(mut guard) = self.connection_id.lock() {
            *guard = Some(connection_id.into());
        }
    }

    pub fn connection_id(&self) -> Option<String> {
        self.connection_id
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn record_filler_enqueued(&self, count: usize) {
        self.filler_enqueued
            .store(count, std::sync::atomic::Ordering::Release);
    }

    pub fn mark_fill_full(&self) {
        self.fill_full_observed
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn record_final_send_result(&self, result: Result<(), CriticalSendFailure>) {
        if let Ok(mut guard) = self.final_send_result.lock() {
            *guard = Some(result);
        }
        if let Ok(mut history) = self.send_result_history.lock() {
            history.push(result);
        }
    }

    /// Snapshot of every recorded critical-send observation, oldest first.
    /// Tests use this to assert that the saturated path produced a
    /// `Timeout` observation with `queue_full_before_send = true` and
    /// `enqueue_completed = false`.
    pub fn critical_send_observations(&self) -> Vec<CriticalSendObservation> {
        self.critical_send_observations
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn record_critical_send_observation(&self, observation: CriticalSendObservation) {
        if let Ok(mut guard) = self.critical_send_observations.lock() {
            guard.push(observation);
        }
    }

    pub fn record_staged_subscription_id(
        &self,
        subscription_id: crate::protocol::projection::replay::ProjectionSubscriptionId,
    ) {
        if let Ok(mut guard) = self.staged_subscription_id.lock() {
            *guard = Some(subscription_id);
        }
    }

    pub fn staged_subscription_id(
        &self,
    ) -> Option<crate::protocol::projection::replay::ProjectionSubscriptionId> {
        self.staged_subscription_id
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn final_send_result(&self) -> Option<Result<(), CriticalSendFailure>> {
        self.final_send_result.lock().ok().and_then(|guard| *guard)
    }

    /// Snapshot of every recorded critical-send result. Tests use this to
    /// assert that a saturated path produced `Err(Timeout)` somewhere in
    /// the connection's lifetime.
    pub fn send_result_history(&self) -> Vec<Result<(), CriticalSendFailure>> {
        self.send_result_history
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn writer_gates_reached(&self) -> usize {
        self.writer_gates_reached
            .load(std::sync::atomic::Ordering::Acquire)
    }
}

/// Fill the given outbound channel to capacity using the real
/// `queue_message` helper and record the fill observation in `observer`.
/// Returns the number of filler items successfully enqueued before the
/// channel reports `Full`.
#[allow(dead_code)]
pub(crate) async fn fill_outbound_queue_to_capacity(
    tx: &WsSender,
    observer: &TransportLifecycleObserver,
) -> usize {
    let capacity = tx.capacity();
    observer.record_queue_capacity(capacity.max(tx.max_capacity()));
    let mut enqueued = 0usize;
    while enqueued < capacity.max(tx.max_capacity()) {
        let ok = queue_message(tx, WsMessage::Text(format!("filler-{enqueued}").into()));
        if !ok {
            observer.mark_fill_full();
            break;
        }
        enqueued += 1;
    }
    observer.record_filler_enqueued(enqueued);
    enqueued
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionTaskKind {
    Send,
    Receive,
    RawEvent,
    RequestHandler,
}

impl ConnectionTaskKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Receive => "receive",
            Self::RawEvent => "raw-event",
            Self::RequestHandler => "request-handler",
        }
    }
}

/// Own the connection-scoped WebSocket tasks. Core connections retain a
/// writer, receive, and raw-event task; TUI connections additionally retain a
/// socket reader and ordered request handler. The first task to finish selects
/// connection teardown; the completed handle is consumed by that select and
/// remaining handles are explicitly aborted and awaited before transport
/// state is cleaned up.
pub struct ConnectionTaskSet {
    send: Option<JoinHandle<()>>,
    receive: Option<JoinHandle<()>>,
    request_handler: Option<JoinHandle<()>>,
    raw_event: Option<JoinHandle<()>>,
    probe: Option<Arc<ConnectionTaskProbe>>,
}

/// Choose the probe that the connection-task set should use, using a
/// per-connection factory when present and falling back to the legacy
/// aggregate probe otherwise. Returns the probe (if any) and a fresh
/// per-connection probe to increment the cleanup counter on exit (also if
/// any). The helper exists so `upgrade_core_ws` and `upgrade_tui` agree on
/// the resolution policy.
fn resolve_connection_probe(
    factory: Option<&crate::server::state::ConnectionProbeFactory>,
    aggregate: Option<&Arc<ConnectionTaskProbe>>,
    connection_id: &str,
) -> (
    Option<Arc<ConnectionTaskProbe>>,
    Option<Arc<ConnectionTaskProbe>>,
) {
    let per_connection = factory.map(|factory| factory(connection_id));
    let for_tasks = per_connection.clone().or_else(|| aggregate.cloned());
    (for_tasks, per_connection)
}

impl ConnectionTaskSet {
    fn new(send: JoinHandle<()>, receive: JoinHandle<()>, raw_event: JoinHandle<()>) -> Self {
        Self {
            send: Some(send),
            receive: Some(receive),
            request_handler: None,
            raw_event: Some(raw_event),
            probe: None,
        }
    }

    pub fn with_probe(
        send: JoinHandle<()>,
        receive: JoinHandle<()>,
        raw_event: JoinHandle<()>,
        probe: Arc<ConnectionTaskProbe>,
    ) -> Self {
        Self {
            send: Some(send),
            receive: Some(receive),
            request_handler: None,
            raw_event: Some(raw_event),
            probe: Some(probe),
        }
    }

    pub fn with_tui_probe(
        send: JoinHandle<()>,
        socket_reader: JoinHandle<()>,
        request_handler: JoinHandle<()>,
        raw_event: JoinHandle<()>,
        probe: Arc<ConnectionTaskProbe>,
    ) -> Self {
        probe.mark_tui_task_set();
        Self {
            send: Some(send),
            receive: Some(socket_reader),
            request_handler: Some(request_handler),
            raw_event: Some(raw_event),
            probe: Some(probe),
        }
    }

    fn with_tui(
        send: JoinHandle<()>,
        socket_reader: JoinHandle<()>,
        request_handler: JoinHandle<()>,
        raw_event: JoinHandle<()>,
    ) -> Self {
        Self {
            send: Some(send),
            receive: Some(socket_reader),
            request_handler: Some(request_handler),
            raw_event: Some(raw_event),
            probe: None,
        }
    }

    /// Construct a task set where the selected task panics first. Used by
    /// unit tests and integration tests that exercise the
    /// panic-classification branch of `join_after_first_exit`. The
    /// `_for_test` suffix marks this as a test-only public API surface
    /// not used by production code paths.
    pub fn with_panic_first_for_test(panicking: ConnectionTaskKind) -> Self {
        let panic_task = tokio::spawn(async { panic!("intentional panic for first-exit test") });
        let pending = || tokio::spawn(async { std::future::pending::<()>().await });
        let (send, receive, raw_event) = match panicking {
            ConnectionTaskKind::Send => (panic_task, pending(), pending()),
            ConnectionTaskKind::Receive => (pending(), panic_task, pending()),
            ConnectionTaskKind::RawEvent => (pending(), pending(), panic_task),
            ConnectionTaskKind::RequestHandler => {
                let mut set = Self::new(pending(), pending(), pending());
                set.request_handler = Some(panic_task);
                return set;
            }
        };
        Self::new(send, receive, raw_event)
    }

    /// Test-only mirror of `join_after_first_exit` that returns the
    /// selected kind and whether the result was a panic instead of a
    /// clean exit or cancellation. Performs the same `tokio::select!` +
    /// panic classification as the production path without touching the
    /// cancel/abort side effects. The `_for_test` suffix marks this as a
    /// test-only public API surface.
    pub async fn first_exit_classification_for_test(&mut self) -> (ConnectionTaskKind, bool) {
        let (first_kind, first_result) = if let Some(request_handler) =
            self.request_handler.as_mut()
        {
            tokio::select! {
                result = self.send.as_mut().expect("connection send task is retained") => {
                    (ConnectionTaskKind::Send, result)
                }
                result = self.receive.as_mut().expect("connection receive task is retained") => {
                    (ConnectionTaskKind::Receive, result)
                }
                result = self.raw_event.as_mut().expect("connection raw task is retained") => {
                    (ConnectionTaskKind::RawEvent, result)
                }
                result = request_handler => {
                    (ConnectionTaskKind::RequestHandler, result)
                }
            }
        } else {
            tokio::select! {
                result = self.send.as_mut().expect("connection send task is retained") => {
                    (ConnectionTaskKind::Send, result)
                }
                result = self.receive.as_mut().expect("connection receive task is retained") => {
                    (ConnectionTaskKind::Receive, result)
                }
                result = self.raw_event.as_mut().expect("connection raw task is retained") => {
                    (ConnectionTaskKind::RawEvent, result)
                }
            }
        };
        let panicked = matches!(
            first_result,
            Err(ref error) if !error.is_cancelled()
        );
        for handle in [
            self.send.take(),
            self.receive.take(),
            self.request_handler.take(),
            self.raw_event.take(),
        ]
        .into_iter()
        .flatten()
        {
            handle.abort();
        }
        (first_kind, panicked)
    }

    async fn join_after_first_exit(
        &mut self,
        cancellation: &CancellationToken,
        connection_id: &str,
    ) {
        let (first_kind, first_result) = if let Some(request_handler) =
            self.request_handler.as_mut()
        {
            tokio::select! {
                result = self.send.as_mut().expect("connection send task is retained") => {
                    (ConnectionTaskKind::Send, result)
                }
                result = self.receive.as_mut().expect("connection receive task is retained") => {
                    (ConnectionTaskKind::Receive, result)
                }
                result = self.raw_event.as_mut().expect("connection raw task is retained") => {
                    (ConnectionTaskKind::RawEvent, result)
                }
                result = request_handler => {
                    (ConnectionTaskKind::RequestHandler, result)
                }
            }
        } else {
            tokio::select! {
                result = self.send.as_mut().expect("connection send task is retained") => {
                    (ConnectionTaskKind::Send, result)
                }
                result = self.receive.as_mut().expect("connection receive task is retained") => {
                    (ConnectionTaskKind::Receive, result)
                }
                result = self.raw_event.as_mut().expect("connection raw task is retained") => {
                    (ConnectionTaskKind::RawEvent, result)
                }
            }
        };

        let first_panicked = matches!(
            first_result,
            Err(ref error) if !error.is_cancelled()
        );

        // The selected JoinHandle has already been awaited by the select. Drop
        // the completed handle without polling it a second time.
        match first_kind {
            ConnectionTaskKind::Send => {
                drop(self.send.take());
                if let Some(p) = &self.probe {
                    p.send_completed
                        .fetch_add(1, std::sync::atomic::Ordering::Release);
                }
            }
            ConnectionTaskKind::Receive => {
                drop(self.receive.take());
                if let Some(p) = &self.probe {
                    p.receive_completed
                        .fetch_add(1, std::sync::atomic::Ordering::Release);
                }
            }
            ConnectionTaskKind::RawEvent => {
                drop(self.raw_event.take());
                if let Some(p) = &self.probe {
                    p.raw_event_completed
                        .fetch_add(1, std::sync::atomic::Ordering::Release);
                }
            }
            ConnectionTaskKind::RequestHandler => {
                drop(self.request_handler.take());
                if let Some(p) = &self.probe {
                    p.request_handler_completed
                        .fetch_add(1, std::sync::atomic::Ordering::Release);
                }
            }
        }
        if let Some(p) = &self.probe {
            // CAS-style first-write wins; later tasks do not overwrite the
            // recorded first-task kind.
            let _ = p.first_task_kind.compare_exchange(
                FIRST_TASK_KIND_NONE,
                first_task_kind_to_i64(first_kind),
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            );
            if first_panicked {
                p.first_task_panicked
                    .store(true, std::sync::atomic::Ordering::Release);
            }
        }
        log_connection_task_result(first_kind, first_result, connection_id);

        fire_connection_cancel(cancellation, self.probe.as_ref());
        for handle in [
            self.send.as_ref(),
            self.receive.as_ref(),
            self.request_handler.as_ref(),
            self.raw_event.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            handle.abort();
        }

        self.join_remaining(ConnectionTaskKind::Send, connection_id)
            .await;
        self.join_remaining(ConnectionTaskKind::Receive, connection_id)
            .await;
        self.join_remaining(ConnectionTaskKind::RawEvent, connection_id)
            .await;
        self.join_remaining(ConnectionTaskKind::RequestHandler, connection_id)
            .await;
    }

    /// Test-only public wrapper around the production teardown
    /// [`Self::join_after_first_exit`]. evidence-correctness tests
    /// require every task-owner case to exercise the production cancel +
    /// abort + await path. The wrapper has no behavior of its own: it
    /// forwards the `cancellation` token and connection id and returns
    /// the same final state as the production upgrade path.
    pub async fn production_teardown_for_test(
        &mut self,
        cancellation: &CancellationToken,
        connection_id: &str,
    ) {
        self.join_after_first_exit(cancellation, connection_id)
            .await;
    }

    pub fn all_handles_consumed_for_test(&self) -> bool {
        self.send.is_none()
            && self.receive.is_none()
            && self.request_handler.is_none()
            && self.raw_event.is_none()
    }

    async fn join_remaining(&mut self, kind: ConnectionTaskKind, connection_id: &str) {
        let handle = match kind {
            ConnectionTaskKind::Send => self.send.take(),
            ConnectionTaskKind::Receive => self.receive.take(),
            ConnectionTaskKind::RawEvent => self.raw_event.take(),
            ConnectionTaskKind::RequestHandler => self.request_handler.take(),
        };
        let Some(handle) = handle else {
            return;
        };
        let result = handle.await;
        if let Some(p) = &self.probe {
            match kind {
                ConnectionTaskKind::Send => p
                    .send_completed
                    .fetch_add(1, std::sync::atomic::Ordering::Release),
                ConnectionTaskKind::Receive => p
                    .receive_completed
                    .fetch_add(1, std::sync::atomic::Ordering::Release),
                ConnectionTaskKind::RawEvent => p
                    .raw_event_completed
                    .fetch_add(1, std::sync::atomic::Ordering::Release),
                ConnectionTaskKind::RequestHandler => p
                    .request_handler_completed
                    .fetch_add(1, std::sync::atomic::Ordering::Release),
            };
        }
        log_connection_task_result(kind, result, connection_id);
    }
}

fn log_connection_task_result(
    kind: ConnectionTaskKind,
    result: Result<(), JoinError>,
    connection_id: &str,
) {
    if let Err(error) = result {
        if !error.is_cancelled() {
            tracing::warn!(
                connection_id,
                task = kind.as_str(),
                "WebSocket connection task terminated abnormally: {error}"
            );
        }
    }
}

fn fire_connection_cancel(
    cancellation: &CancellationToken,
    probe: Option<&Arc<ConnectionTaskProbe>>,
) {
    if let Some(probe) = probe {
        // Mark the once-only diagnostic counter; cancellation itself is
        // idempotent and always applied.
        let _ = probe.connection_cancel_fired.fetch_update(
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
            |count| (count == 0).then_some(1),
        );
    }
    cancellation.cancel();
}

async fn critical_send<T: serde::Serialize>(
    tx: &WsSender,
    value: &T,
    cancellation: &CancellationToken,
) -> Result<(), CriticalSendFailure> {
    critical_send_canonical(
        tx,
        value,
        cancellation,
        None,
        CriticalSendContext {
            operation_id: next_operation_id(),
            request_kind: "critical_send",
            boundary: None,
        },
    )
    .await
}

/// Variant of `critical_send` that records its final result on an optional
/// connection-local observer. Used by saturation tests to assert that the
/// production sender returned `Err(Timeout)` while the queue was full.
async fn critical_send_observed<T: serde::Serialize>(
    tx: &WsSender,
    value: &T,
    cancellation: &CancellationToken,
    observer: Option<&Arc<TransportLifecycleObserver>>,
) -> Result<(), CriticalSendFailure> {
    critical_send_canonical(
        tx,
        value,
        cancellation,
        observer,
        CriticalSendContext {
            operation_id: next_operation_id(),
            request_kind: "critical_send",
            boundary: None,
        },
    )
    .await
}

async fn critical_send_canonical<T: serde::Serialize>(
    tx: &WsSender,
    value: &T,
    cancellation: &CancellationToken,
    observer: Option<&Arc<TransportLifecycleObserver>>,
    context: CriticalSendContext,
) -> Result<(), CriticalSendFailure> {
    let remaining = tx.capacity();
    let capacity = tx.max_capacity();
    let mut observation = CriticalSendObservation {
        operation_id: context.operation_id,
        request_kind: context.request_kind,
        boundary: context.boundary,
        queue_capacity: capacity,
        queue_remaining_capacity_before_send: remaining,
        queue_full_before_send: remaining == 0,
        enqueue_started: false,
        enqueue_completed: false,
        receipt_wait_started: false,
        final_result: Err(CriticalSendFailure::Cancelled),
    };
    let json = match serde_json::to_string(value) {
        Ok(json) => json,
        Err(_) => {
            let result = Err(CriticalSendFailure::Serialization);
            observation.final_result = result;
            if let Some(observer) = observer {
                observer.record_final_send_result(result);
                observer.record_critical_send_observation(observation);
            }
            return result;
        }
    };
    let (receipt_tx, receipt_rx) = oneshot::channel();
    let outbound = OutboundMessage {
        message: WsMessage::Text(json.into()),
        receipt: Some(receipt_tx),
        route: OutboundRoute::Control,
    };
    observation.enqueue_started = true;
    let enqueue_completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let receipt_wait_started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let enqueue_completed_for_send = Arc::clone(&enqueue_completed);
    let receipt_wait_started_for_send = Arc::clone(&receipt_wait_started);
    let result = bounded_critical_delivery(cancellation, async move {
        tx.send(outbound)
            .await
            .map_err(|_| CriticalSendFailure::QueueClosed)?;
        enqueue_completed_for_send.store(true, std::sync::atomic::Ordering::Release);
        receipt_wait_started_for_send.store(true, std::sync::atomic::Ordering::Release);
        receipt_rx
            .await
            .map_err(|_| CriticalSendFailure::WriterClosed)?
    })
    .await;
    observation.enqueue_completed = enqueue_completed.load(std::sync::atomic::Ordering::Acquire);
    observation.receipt_wait_started =
        receipt_wait_started.load(std::sync::atomic::Ordering::Acquire);
    observation.final_result = result;
    if let Some(observer) = observer {
        observer.record_final_send_result(result);
        observer.record_critical_send_observation(observation);
    }
    result
}

async fn staged_critical_send<T: serde::Serialize>(
    tx: &WsSender,
    value: &T,
    cancellation: &CancellationToken,
    seam: &ProjectionLifecycleSeam,
) -> Result<(), CriticalSendFailure> {
    staged_critical_send_canonical(
        tx,
        value,
        cancellation,
        seam,
        None,
        CriticalSendContext {
            operation_id: next_operation_id(),
            request_kind: "staged_critical_send",
            boundary: Some("projection_lifecycle"),
        },
    )
    .await
}

/// Variant of `staged_critical_send` that records an operation-correlated
/// observation on `observer`. The observation captures the queue-full
/// precondition, whether `tx.send` returned before the bounded timeout,
/// whether the receipt wait began, and the final
/// [`CriticalSendFailure`]. Tests assert against these fields rather than
/// against the operation-correlated observation fields.
async fn staged_critical_send_observed<T: serde::Serialize>(
    tx: &WsSender,
    value: &T,
    cancellation: &CancellationToken,
    seam: &ProjectionLifecycleSeam,
    observer: Option<&Arc<TransportLifecycleObserver>>,
) -> Result<(), CriticalSendFailure> {
    staged_critical_send_canonical(
        tx,
        value,
        cancellation,
        seam,
        observer,
        CriticalSendContext {
            operation_id: next_operation_id(),
            request_kind: "staged_critical_send",
            boundary: Some("projection_lifecycle"),
        },
    )
    .await
}

async fn staged_critical_send_canonical<T: serde::Serialize>(
    tx: &WsSender,
    value: &T,
    cancellation: &CancellationToken,
    seam: &ProjectionLifecycleSeam,
    observer: Option<&Arc<TransportLifecycleObserver>>,
    context: CriticalSendContext,
) -> Result<(), CriticalSendFailure> {
    let capacity = tx.max_capacity();
    let remaining = tx.capacity();
    let mut observation = CriticalSendObservation {
        operation_id: context.operation_id,
        request_kind: context.request_kind,
        boundary: context.boundary,
        queue_capacity: capacity,
        queue_remaining_capacity_before_send: remaining,
        queue_full_before_send: remaining == 0,
        enqueue_started: false,
        enqueue_completed: false,
        receipt_wait_started: false,
        final_result: Err(CriticalSendFailure::Cancelled),
    };
    let json = match serde_json::to_string(value) {
        Ok(json) => json,
        Err(_) => {
            let result = Err(CriticalSendFailure::Serialization);
            observation.final_result = result;
            if let Some(observer) = observer {
                observer.record_final_send_result(result);
                observer.record_critical_send_observation(observation);
            }
            return result;
        }
    };
    let (receipt_tx, receipt_rx) = oneshot::channel();
    let outbound = OutboundMessage {
        message: WsMessage::Text(json.into()),
        receipt: Some(receipt_tx),
        route: OutboundRoute::Control,
    };

    observation.enqueue_started = true;
    let enqueue_completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let receipt_wait_started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let enqueue_completed_for_send = Arc::clone(&enqueue_completed);
    let receipt_wait_started_for_send = Arc::clone(&receipt_wait_started);
    let result = bounded_critical_delivery(cancellation, async move {
        seam.checkpoint(
            ProjectionLifecycleBoundary::BeforeControlEnqueue,
            cancellation,
        )
        .await?;
        tx.send(outbound)
            .await
            .map_err(|_| CriticalSendFailure::QueueClosed)?;
        enqueue_completed_for_send.store(true, std::sync::atomic::Ordering::Release);
        seam.checkpoint(
            ProjectionLifecycleBoundary::AfterControlEnqueueBeforeWriterReceipt,
            cancellation,
        )
        .await?;
        receipt_wait_started_for_send.store(true, std::sync::atomic::Ordering::Release);
        receipt_rx
            .await
            .map_err(|_| CriticalSendFailure::WriterClosed)?
    })
    .await;
    observation.enqueue_completed = enqueue_completed.load(std::sync::atomic::Ordering::Acquire);
    observation.receipt_wait_started =
        receipt_wait_started.load(std::sync::atomic::Ordering::Acquire);
    observation.final_result = result;
    if let Some(observer) = observer {
        observer.record_final_send_result(result);
        observer.record_critical_send_observation(observation);
    }
    result
}

/// Allocate a connection-local operation id. Tests use this to attribute
/// observations back to the operation that produced them.
fn next_operation_id() -> u64 {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub fn queue_message(tx: &WsSender, message: WsMessage) -> bool {
    tx.try_send(OutboundMessage {
        message,
        receipt: None,
        route: OutboundRoute::Control,
    })
    .is_ok()
}

fn queue_raw_message(tx: &WsSender, message: WsMessage, generation: u64) -> bool {
    tx.try_send(OutboundMessage {
        message,
        receipt: None,
        route: OutboundRoute::Raw { generation },
    })
    .is_ok()
}

fn queue_json<T: serde::Serialize>(tx: &WsSender, value: &T) -> bool {
    serde_json::to_string(value)
        .ok()
        .map(|json| queue_message(tx, WsMessage::Text(json.into())))
        .unwrap_or(false)
}

fn queue_raw_json<T: serde::Serialize>(tx: &WsSender, value: &T, generation: u64) -> bool {
    serde_json::to_string(value)
        .ok()
        .map(|json| queue_raw_message(tx, WsMessage::Text(json.into()), generation))
        .unwrap_or(false)
}

async fn activate_after_critical_delivery(
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    subscription_id: &crate::protocol::projection::replay::ProjectionSubscriptionId,
) -> Result<(), CriticalSendFailure> {
    let mut projection = projection.lock().await;
    if projection
        .subscription(subscription_id)
        .map(|subscription| subscription.lifecycle)
        == Some(OwnedProjectionLifecycle::Live)
    {
        return Ok(());
    }
    projection
        .activate_after_delivery(subscription_id)
        .map_err(|_| CriticalSendFailure::QueueClosed)
}

async fn cleanup_projection_connection_state(
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
) {
    let (subscriptions, counter) = {
        let mut state = projection.lock().await;
        let counter = state.forwarder_join_counter();
        (state.drain_for_cleanup(), counter)
    };
    if let Some(counter) = counter {
        ProjectionConnectionState::join_cleanup_tasks_with_counter(subscriptions, counter).await;
    } else {
        ProjectionConnectionState::join_cleanup_tasks(subscriptions).await;
    }
}

async fn stop_owned_projection_subscription(
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    subscription_id: &crate::protocol::projection::replay::ProjectionSubscriptionId,
) -> bool {
    let (subscription, counter) = {
        let mut state = projection.lock().await;
        let counter = state.forwarder_join_counter();
        (
            state.remove_subscription_for_cleanup(subscription_id),
            counter,
        )
    };
    let removed = subscription.is_some();
    if let Some(subscription) = subscription {
        if let Some(counter) = counter {
            ProjectionConnectionState::join_cleanup_tasks_with_counter(vec![subscription], counter)
                .await;
        } else {
            ProjectionConnectionState::join_cleanup_tasks(vec![subscription]).await;
        }
    }
    removed
}

/// Release a daemon-side TUI subscription owned by this connection. Normal
/// requests still go through `handle_request_for_client`; teardown is a
/// trusted connection-owner path and uses the replay service directly so a
/// cancelled handler cannot strand the daemon record behind a failed response
/// or a missing client-registry entry.
async fn unsubscribe_tui_daemon_subscription(
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    subscription_id: &crate::protocol::projection::replay::ProjectionSubscriptionId,
    client_id: &str,
) {
    if let Some(seam) = daemon.projection_seam.as_ref() {
        if let Err(error) = seam.service().unsubscribe(subscription_id).await {
            tracing::debug!(error = %error, subscription_id = %subscription_id.0, "daemon-side TUI subscription cleanup failed");
        }
        return;
    }
    if let Err(error) = daemon
        .handle_request_for_client(
            crate::core::new_request(
                format!("tui-projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionUnsubscribe {
                    subscription_id: subscription_id.clone(),
                },
            ),
            client_id,
        )
        .await
    {
        tracing::debug!(error = %error, subscription_id = %subscription_id.0, "daemon-side TUI subscription cleanup request failed");
    }
}

fn event_matches_raw_filter(
    event: &EventEnvelope<CoreEvent>,
    filter: &crate::core::event_log::EventFilter,
) -> bool {
    crate::core::event_log::event_matches_raw_filter(filter, event)
}

fn rpc_error(req: &RpcRequest, code: i64, message: impl Into<String>) -> RpcResponse {
    RpcResponse {
        jsonrpc: "2.0".to_string(),
        id: req.id.clone(),
        result: None,
        error: Some(RpcError {
            code,
            message: message.into(),
        }),
    }
}

async fn rpc_context(
    state: &crate::server::state::ServerState,
    params: &serde_json::Value,
    session_id: Option<&str>,
) -> Result<codegg_core::context::ProjectContext, String> {
    let scope = ScopeQuery::from_json(params);
    resolve_context(&state.pool, &scope, session_id)
        .await
        .map_err(|error| format!("{:?}", error.0))
}

#[derive(Clone, Debug)]
pub struct WebSocketAuth {
    pub authorization: Option<String>,
}

impl<S> FromRequestParts<S> for WebSocketAuth
where
    S: Send + Sync,
{
    type Rejection = AxumServerRuntimeError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let authorization = parts
            .headers
            .get("Authorization")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_string());

        Ok(WebSocketAuth { authorization })
    }
}

pub(crate) async fn validate_ws_auth(
    auth: &WebSocketAuth,
    config: &crate::config::schema::Config,
    pool: &sqlx::SqlitePool,
    client_id: &str,
) -> Result<codegg_core::transport_auth::AuthenticatedPrincipal, StatusCode> {
    if crate::server::middleware::auth::auth_disabled_by_env() {
        return Ok(codegg_core::transport_auth::AuthenticatedPrincipal::local_owner(client_id));
    }

    let client_token = auth
        .authorization
        .as_ref()
        .and_then(|v| v.strip_prefix("Bearer ").map(|t| t.to_string()));

    let Some(presented) = client_token.as_deref() else {
        // Fail closed: with auth enabled and no token configured there
        // is no way to distinguish callers, so refuse the upgrade.
        let expected = crate::server::middleware::auth::resolve_expected_token(config);
        if expected.is_none() {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        return Err(StatusCode::UNAUTHORIZED);
    };

    crate::server::middleware::auth::resolve_bearer_principal(presented, config, pool, client_id)
        .await
}

pub async fn handle_ws(
    ws: WebSocketUpgrade,
    State(state): State<crate::server::state::ServerState>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    auth: WebSocketAuth,
) -> impl axum::response::IntoResponse {
    // Provisional connection identity for principal binding. The upgrade
    // task owns this id for its lifetime; the principal is immutable for
    // the connection and is registered in `ClientRegistry` on upgrade.
    let connection_id = format!("ws-{}", uuid::Uuid::new_v4());
    let principal = match validate_ws_auth(&auth, &state.config, &state.pool, &connection_id).await
    {
        Ok(principal) => principal,
        Err(res) => return res.into_response(),
    };

    limit_ws(ws).on_upgrade(move |socket| async move {
        upgrade_ws(socket, state, addr, connection_id, principal).await;
    })
}

async fn upgrade_ws(
    socket: WebSocket,
    state: crate::server::state::ServerState,
    addr: std::net::SocketAddr,
    connection_id: String,
    principal: codegg_core::transport_auth::AuthenticatedPrincipal,
) {
    if let Some(ref daemon) = state.daemon {
        daemon.clients.register_with_principal(
            connection_id.clone(),
            "websocket".to_string(),
            None,
            principal.clone(),
        );
    }
    let (ws_tx, ws_rx) = socket.split();

    let (out_tx, mut out_rx) = mpsc::channel::<OutboundMessage>(WS_OUTBOUND_QUEUE_CAPACITY);
    let writer_cancel = CancellationToken::new();
    let writer_cancel_for_task = writer_cancel.clone();

    let state_clone = state.clone();
    let mut send_task = tokio::spawn(async move {
        let mut ws_tx = ws_tx;
        while let Some(outbound) = out_rx.recv().await {
            let result = ws_tx.send(outbound.message).await;
            if let Some(receipt) = outbound.receipt {
                send_delivery_receipt(
                    receipt,
                    result
                        .as_ref()
                        .map(|_| ())
                        .map_err(|_| CriticalSendFailure::WriterClosed),
                );
            }
            if result.is_err() {
                break;
            }
        }
        writer_cancel_for_task.cancel();
        drop(state_clone);
    });

    let rate_limiter = state.ws_rate_limiter.clone();
    let recv_cancel = writer_cancel.clone();
    let state_for_recv = state.clone();
    let principal_for_recv = principal.clone();

    let mut recv_task = tokio::spawn(async move {
        let mut ws_rx = ws_rx;
        while let Some(Ok(msg)) = ws_rx.next().await {
            if let axum::extract::ws::Message::Text(text) = msg {
                let key = addr.to_string();
                if !rate_limiter.check_rate_limit(&key).await {
                    let resp = RpcResponse {
                        jsonrpc: "2.0".to_string(),
                        id: serde_json::Value::Null,
                        result: None,
                        error: Some(RpcError {
                            code: 429,
                            message: "Too Many Requests".to_string(),
                        }),
                    };
                    if critical_send(&out_tx, &resp, &recv_cancel).await.is_err() {
                        break;
                    }
                    break;
                }
                if let Ok(req) = serde_json::from_str::<RpcRequest>(&text) {
                    let resp = handle_rpc_request(&req, &state_for_recv, &principal_for_recv).await;
                    if critical_send(&out_tx, &resp, &recv_cancel).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    tokio::select! {
        _ = &mut send_task => {
            recv_task.abort();
        }
        _ = &mut recv_task => {
            send_task.abort();
        }
    }

    if let Some(ref daemon) = state.daemon {
        daemon.clients.unregister(&connection_id);
        // Disconnect expires the connection's contributions.
        daemon.note_client_disconnected(&connection_id);
    }

    info!("WebSocket connection closed");
}

/// Legacy JSON-RPC handler for /ws endpoint.
/// Delegates to CoreDaemon when available, falls back to direct DB access.
///
/// Convergence: `/ws` is LocalOwner-only compatibility. It carries no
/// projection authority and has no per-project scope, so team principals
/// fail closed here and must use `/core` (which enforces the canonical
/// daemon gate). LocalOwner broad policy still passes through the
/// canonical authorization service.
async fn handle_rpc_request(
    req: &RpcRequest,
    state: &crate::server::state::ServerState,
    principal: &codegg_core::transport_auth::AuthenticatedPrincipal,
) -> RpcResponse {
    tracing::warn!("Legacy /ws RPC endpoint used - consider migrating to /core CoreFrame protocol");
    if !codegg_core::authorization::is_local_owner_broad(principal) {
        return rpc_error(
            req,
            -32001,
            "forbidden: legacy /ws is LocalOwner-only compatibility; use /core",
        );
    }

    // Delegate to CoreDaemon when available
    if let Some(ref daemon) = state.daemon {
        let core_request = match req.method.as_str() {
            "sessions.list" => {
                let context = match rpc_context(state, &req.params, None).await {
                    Ok(context) => context,
                    Err(error) => return rpc_error(req, -32602, error),
                };
                let params = req.params.as_object();
                let show_archived = params
                    .and_then(|p| p.get("show_archived"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let limit = params
                    .and_then(|p| p.get("limit"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(50)
                    .min(50) as usize;
                CoreRequest::SessionList {
                    project_id: context.project_id.to_string(),
                    show_archived,
                    limit,
                }
            }
            "sessions.get" => {
                let id = req
                    .params
                    .as_object()
                    .and_then(|p| p.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if let Err(error) = rpc_context(state, &req.params, Some(id)).await {
                    return rpc_error(req, -32602, error);
                }
                CoreRequest::SessionLoad {
                    session_id: id.to_string(),
                }
            }
            "sessions.create" => {
                let context = match rpc_context(state, &req.params, None).await {
                    Ok(context) => context,
                    Err(error) => return rpc_error(req, -32602, error),
                };
                CoreRequest::SessionCreate {
                    directory: context.workspace_root.to_string_lossy().into_owned(),
                    title: None,
                    project_id: Some(context.project_id.to_string()),
                    workspace_id: Some(context.workspace_id.to_string()),
                    origin: crate::protocol::core::SessionOrigin::Explicit,
                }
            }
            "providers.list" | "tools.list" => {
                // These don't map to CoreRequest; handle directly via daemon's DB pool
                return handle_rpc_direct(req, state, principal).await;
            }
            _ => {
                return rpc_error(req, -32601, format!("Method not found: {}", req.method));
            }
        };

        let envelope =
            crate::core::new_request(req.id.as_str().unwrap_or("").to_string(), core_request);

        match daemon.handle_request(envelope).await {
            Ok(response) => {
                // Convert CoreResponse back to RpcResponse JSON
                let result = match response {
                    crate::protocol::core::CoreResponse::SessionList { sessions } => {
                        let data: Vec<_> = sessions
                            .into_iter()
                            .map(|s| {
                                serde_json::json!({
                                    "id": s.id,
                                    "title": s.title,
                                    "created": s.time_created,
                                    "updated": s.time_updated,
                                })
                            })
                            .collect();
                        Some(serde_json::json!({"sessions": data}))
                    }
                    crate::protocol::core::CoreResponse::Session { session } => {
                        Some(serde_json::json!({
                            "id": session.id,
                            "title": session.title,
                            "project_id": session.project_id,
                            "directory": session.directory,
                            "created": session.time_created,
                            "updated": session.time_updated,
                        }))
                    }
                    crate::protocol::core::CoreResponse::Ack => Some(serde_json::json!({})),
                    crate::protocol::core::CoreResponse::Error { code, message } => {
                        return RpcResponse {
                            jsonrpc: "2.0".to_string(),
                            id: req.id.clone(),
                            result: None,
                            error: Some(RpcError {
                                code: -32603,
                                message: format!("{}: {}", code, message),
                            }),
                        };
                    }
                    _ => Some(serde_json::to_value(&response).unwrap_or_default()),
                };
                RpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: req.id.clone(),
                    result,
                    error: None,
                }
            }
            Err(e) => {
                // Mirror the REST surface (`AxumAppError`): log full
                // details server-side and send only a canonical reason so
                // internal paths, DB errors, or provider URLs are not
                // disclosed to the client.
                tracing::error!(error = ?e, "ws rpc daemon request failed");
                rpc_error(req, -32000, "Internal server error")
            }
        }
    } else {
        // Legacy direct DB access (deprecated)
        handle_rpc_direct(req, state, principal).await
    }
}

/// Legacy direct DB access handler. Used as fallback when no CoreDaemon is available,
/// or for methods not yet routed through CoreDaemon (providers.list, tools.list).
///
/// Same LocalOwner-only disposition as `handle_rpc_request`.
async fn handle_rpc_direct(
    req: &RpcRequest,
    state: &crate::server::state::ServerState,
    principal: &codegg_core::transport_auth::AuthenticatedPrincipal,
) -> RpcResponse {
    if !codegg_core::authorization::is_local_owner_broad(principal) {
        return rpc_error(
            req,
            -32001,
            "forbidden: legacy /ws is LocalOwner-only compatibility; use /core",
        );
    }
    match req.method.as_str() {
        "sessions.list" => {
            let context = match rpc_context(state, &req.params, None).await {
                Ok(context) => context,
                Err(error) => return rpc_error(req, -32602, error),
            };
            let store = crate::session::SessionStore::new(state.pool.clone());
            match store
                .list_by_canonical_project(context.project_id.as_str(), Some(50))
                .await
            {
                Ok(sessions) => {
                    let data: Vec<_> = sessions
                        .into_iter()
                        .map(|s| {
                            serde_json::json!({
                                "id": s.id,
                                "title": s.title,
                                "created": s.time_created,
                                "updated": s.time_updated,
                            })
                        })
                        .collect();
                    RpcResponse {
                        jsonrpc: "2.0".to_string(),
                        id: req.id.clone(),
                        result: Some(serde_json::json!({"sessions": data})),
                        error: None,
                    }
                }
                Err(e) => {
                    tracing::error!(error = ?e, "ws rpc sessions.list failed");
                    rpc_error(req, -32603, "Internal server error")
                }
            }
        }
        "sessions.get" => {
            let id = if let serde_json::Value::Object(ref p) = req.params {
                p.get("id").and_then(|v| v.as_str()).unwrap_or("")
            } else {
                ""
            };
            if let Err(error) = rpc_context(state, &req.params, Some(id)).await {
                return rpc_error(req, -32602, error);
            }
            let store = crate::session::SessionStore::new(state.pool.clone());
            match store.get(id).await {
                Ok(Some(s)) => RpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: req.id.clone(),
                    result: Some(serde_json::json!({
                        "id": s.id,
                        "title": s.title,
                        "project_id": s.project_id,
                        "directory": s.directory,
                        "created": s.time_created,
                        "updated": s.time_updated,
                    })),
                    error: None,
                },
                Ok(None) => RpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: req.id.clone(),
                    result: None,
                    error: Some(RpcError {
                        code: -32602,
                        message: "Session not found".into(),
                    }),
                },
                Err(e) => {
                    tracing::error!(error = ?e, "ws rpc sessions.get failed");
                    rpc_error(req, -32603, "Internal server error")
                }
            }
        }
        "sessions.create" => {
            let context = match rpc_context(state, &req.params, None).await {
                Ok(context) => context,
                Err(error) => return rpc_error(req, -32602, error),
            };
            let store = crate::session::SessionStore::new(state.pool.clone());
            let input = crate::session::CreateSession {
                project_id: context.project_id.as_str().to_string(),
                directory: context.workspace_root.to_string_lossy().into_owned(),
                title: None,
                parent_id: None,
                workspace_id: Some(context.workspace_id.to_string()),
                agent: None,
                model: None,
                tags: None,
                provider_connection_id: None,
                provider_connection_revision: None,
                model_catalog_revision: None,
                selected_model_id: None,
            };
            match store
                .create_with_binding(
                    input,
                    &context.project_id,
                    &context.workspace_id,
                    "server_ws_session_create",
                    crate::protocol::core::SessionOrigin::Explicit,
                )
                .await
            {
                Ok(s) => RpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: req.id.clone(),
                    result: Some(serde_json::json!({
                        "id": s.id,
                        "title": s.title,
                    })),
                    error: None,
                },
                Err(e) => {
                    tracing::error!(error = ?e, "ws rpc sessions.create failed");
                    rpc_error(req, -32603, "Internal server error")
                }
            }
        }
        "providers.list" => {
            let mut registry = crate::provider::ProviderRegistry::new();
            crate::provider::register_builtin(&mut registry);
            let providers: Vec<_> = registry
                .list()
                .into_iter()
                .map(|p| serde_json::json!({"id": p.id(), "name": p.name()}))
                .collect();
            RpcResponse {
                jsonrpc: "2.0".to_string(),
                id: req.id.clone(),
                result: Some(serde_json::json!({"providers": providers})),
                error: None,
            }
        }
        "tools.list" => {
            let registry = crate::tool::ToolRegistry::default();
            let tools: Vec<_> = registry
                .list()
                .into_iter()
                .map(|t| serde_json::json!({"name": t.name(), "description": t.description()}))
                .collect();
            RpcResponse {
                jsonrpc: "2.0".to_string(),
                id: req.id.clone(),
                result: Some(serde_json::json!({"tools": tools})),
                error: None,
            }
        }
        _ => RpcResponse {
            jsonrpc: "2.0".to_string(),
            id: req.id.clone(),
            result: None,
            error: Some(RpcError {
                code: -32601,
                message: format!("Method not found: {}", req.method),
            }),
        },
    }
}

pub async fn handle_tui(
    ws: WebSocketUpgrade,
    State(state): State<crate::server::state::ServerState>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    auth: WebSocketAuth,
) -> impl axum::response::IntoResponse {
    let provisional_id = format!("tui-pending-{}", uuid::Uuid::new_v4());
    let principal = match validate_ws_auth(&auth, &state.config, &state.pool, &provisional_id).await
    {
        Ok(principal) => principal,
        Err(res) => return res.into_response(),
    };

    limit_ws(ws).on_upgrade(move |socket| async move {
        upgrade_tui(socket, state, addr, principal).await;
    })
}

async fn upgrade_tui(
    socket: WebSocket,
    state: crate::server::state::ServerState,
    addr: std::net::SocketAddr,
    principal_template: codegg_core::transport_auth::AuthenticatedPrincipal,
) {
    let (ws_tx, ws_rx) = socket.split();

    let test_config = state.transport_test_config.clone().unwrap_or_default();
    let queue_capacity = test_config
        .outbound_queue_capacity
        .unwrap_or(WS_OUTBOUND_QUEUE_CAPACITY);
    let (out_tx, mut out_rx) = mpsc::channel::<OutboundMessage>(queue_capacity);
    let (projection_tx, mut projection_rx) = mpsc::channel::<OutboundMessage>(queue_capacity);
    let (raw_tx, mut raw_rx) = mpsc::channel::<OutboundMessage>(queue_capacity);
    let writer_gate = test_config.writer_gate.clone();
    let raw_source_cancel = test_config.raw_source_cancel.clone();
    let transport_observer = test_config.observer.clone();
    let gate_before_recv = test_config.gate_before_recv;
    if let Some(observer) = &transport_observer {
        *observer.outbound_sender.lock().await = Some(out_tx.clone());
        observer.record_queue_capacity(queue_capacity);
    }
    let connection_id = format!("tui-{}", uuid::Uuid::new_v4());
    if let Some(observer) = &transport_observer {
        observer.record_connection_id(connection_id.clone());
    }
    // Bind the transport-derived principal to this connection. The binding
    // is immutable for the connection lifetime and is never derived from a
    // request payload.
    let bound_principal = principal_template.for_connection(connection_id.clone());
    if let Some(ref daemon) = state.daemon {
        daemon.clients.register_with_principal(
            connection_id.clone(),
            "tui-websocket".to_string(),
            None,
            bound_principal,
        );
    }
    let projection = Arc::new(tokio::sync::Mutex::new(
        ProjectionConnectionState::new_with_lifecycle_seam(
            connection_id.clone(),
            state.projection_lifecycle_seam.clone(),
        ),
    ));
    let session_state = Arc::new(Mutex::new(TuiSessionState::new(
        addr.to_string(),
        projection,
    )));
    let session_state_for_writer = Arc::clone(&session_state);
    let connection_cancel = CancellationToken::new();
    let (probe_for_tasks, per_connection_probe) = resolve_connection_probe(
        state.probe_factory.as_ref(),
        state.connection_task_probe.as_ref(),
        &connection_id,
    );
    let task_probe = probe_for_tasks.clone();
    if let Some(probe) = task_probe.as_ref() {
        session_state
            .lock()
            .await
            .projection
            .lock()
            .await
            .set_forwarder_join_counter(Arc::clone(&probe.projection_forwarders_joined));
        session_state
            .lock()
            .await
            .projection
            .lock()
            .await
            .set_forwarder_install_counter(Arc::clone(&probe.projection_forwarders_installed));
    }
    let connection_cancel_for_writer = connection_cancel.clone();
    let daemon_clone = state.daemon.clone();
    let transport_observer_for_writer = transport_observer.clone();
    let task_probe_for_writer = task_probe.clone();

    let send_task = tokio::spawn(async move {
        let mut ws_tx = ws_tx;
        loop {
            if gate_before_recv {
                if let Some(gate) = writer_gate.as_ref() {
                    gate.wait_pre_recv(
                        &connection_cancel_for_writer,
                        transport_observer_for_writer.as_ref(),
                    )
                    .await;
                }
            }
            tokio::select! {
                biased;
                _ = connection_cancel_for_writer.cancelled() => break,
                outbound = out_rx.recv() => {
                    let Some(outbound) = outbound else { break };
                    if let Some(gate) = writer_gate.as_ref() {
                        gate.wait(&connection_cancel_for_writer, transport_observer_for_writer.as_ref()).await;
                    }
                    let result = deliver_tui_outbound(
                        &mut ws_tx,
                        outbound,
                        &session_state_for_writer,
                        &connection_cancel_for_writer,
                    )
                    .await;
                    if result.is_err() { break; }
                }
                outbound = projection_rx.recv() => {
                    let Some(outbound) = outbound else { break };
                    if let Some(gate) = writer_gate.as_ref() {
                        gate.wait(&connection_cancel_for_writer, transport_observer_for_writer.as_ref()).await;
                    }
                    let result = deliver_tui_outbound(
                        &mut ws_tx,
                        outbound,
                        &session_state_for_writer,
                        &connection_cancel_for_writer,
                    )
                    .await;
                    if result.is_err() { break; }
                }
                outbound = raw_rx.recv() => {
                    let Some(outbound) = outbound else { break };
                    if let Some(gate) = writer_gate.as_ref() {
                        gate.wait(&connection_cancel_for_writer, transport_observer_for_writer.as_ref()).await;
                    }
                    let result = deliver_tui_outbound(
                        &mut ws_tx,
                        outbound,
                        &session_state_for_writer,
                        &connection_cancel_for_writer,
                    )
                    .await;
                    if result.is_err() { break; }
                }
            }
        }
        fire_connection_cancel(
            &connection_cancel_for_writer,
            task_probe_for_writer.as_ref(),
        );
    });

    let rate_limiter = state.ws_rate_limiter.clone();
    let out_tx_for_recv = out_tx.clone();
    let projection_tx_for_recv = projection_tx.clone();
    let session_state_for_recv = Arc::clone(&session_state);
    let state_for_recv = state.clone();
    let connection_cancel_for_recv = connection_cancel.clone();
    let transport_observer_for_recv = test_config.observer.clone();
    let task_probe_for_reader = task_probe.clone();
    let task_probe_for_handler = task_probe.clone();
    let connection_cancel_for_reader = connection_cancel_for_recv.clone();
    let out_tx_for_reader = out_tx_for_recv.clone();
    let (tui_request_tx, mut tui_request_rx) = mpsc::channel(TUI_REQUEST_QUEUE_CAPACITY);

    let session_state_for_recv_key = Arc::clone(&session_state);
    let socket_reader_task = tokio::spawn(async move {
        let mut ws_rx = ws_rx;
        loop {
            let message = tokio::select! {
                biased;
                _ = connection_cancel_for_reader.cancelled() => break,
                message = ws_rx.next() => message,
            };
            let Some(message) = message else {
                fire_connection_cancel(
                    &connection_cancel_for_reader,
                    task_probe_for_reader.as_ref(),
                );
                break;
            };
            let message = match message {
                Ok(message) => message,
                Err(error) => {
                    tracing::debug!("TUI WebSocket read failed: {error}");
                    fire_connection_cancel(
                        &connection_cancel_for_reader,
                        task_probe_for_reader.as_ref(),
                    );
                    break;
                }
            };
            let WsMessage::Text(text) = message else {
                if matches!(message, WsMessage::Close(_)) {
                    fire_connection_cancel(
                        &connection_cancel_for_reader,
                        task_probe_for_reader.as_ref(),
                    );
                    break;
                }
                continue;
            };
            let key = {
                let session = session_state_for_recv_key.lock().await;
                session.rate_limit_key.clone()
            };
            if !rate_limiter.check_rate_limit(&key).await {
                let err = TuiMessage::Error {
                    message: "Too Many Requests".to_string(),
                };
                if let Ok(msg) = serde_json::to_string(&err) {
                    if !queue_message(&out_tx_for_reader, WsMessage::Text(msg.into())) {
                        tracing::debug!("rate-limit WS delivery failed (receiver gone)");
                    }
                }
                fire_connection_cancel(
                    &connection_cancel_for_reader,
                    task_probe_for_reader.as_ref(),
                );
                break;
            }
            let Ok(tui_msg) = serde_json::from_str::<TuiMessage>(&text) else {
                continue;
            };
            match tui_request_tx.try_send(tui_msg) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!("TUI request queue saturated; closing connection");
                    fire_connection_cancel(
                        &connection_cancel_for_reader,
                        task_probe_for_reader.as_ref(),
                    );
                    break;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    fire_connection_cancel(
                        &connection_cancel_for_reader,
                        task_probe_for_reader.as_ref(),
                    );
                    break;
                }
            }
        }
    });

    let request_handler_task = tokio::spawn(async move {
        while let Some(tui_msg) = tokio::select! {
            biased;
            _ = connection_cancel_for_recv.cancelled() => None,
            message = tui_request_rx.recv() => message,
        } {
            let outcome = tokio::select! {
                biased;
                _ = connection_cancel_for_recv.cancelled() => None,
                result = handle_tui_message_with_observer(
                    tui_msg,
                    &session_state_for_recv,
                    &out_tx_for_recv,
                    &projection_tx_for_recv,
                    &state_for_recv,
                    &connection_cancel_for_recv,
                    transport_observer_for_recv.as_ref(),
                ) => Some(result),
            };
            let Some(outcome) = outcome else { break };
            if outcome.is_err() {
                fire_connection_cancel(
                    &connection_cancel_for_recv,
                    task_probe_for_handler.as_ref(),
                );
                break;
            }
        }
    });

    let raw_tx_events = raw_tx.clone();
    let session_state_for_events = Arc::clone(&session_state);
    let raw_source_cancel_for_task = raw_source_cancel.clone();
    let raw_event_task = tokio::spawn(async move {
        let Some(daemon) = daemon_clone else {
            tracing::warn!("No CoreDaemon available for /tui event task; live events disabled");
            return;
        };
        let mut event_rx = daemon.subscribe();
        loop {
            let envelope = tokio::select! {
                biased;
                _ = async {
                    if let Some(cancel) = raw_source_cancel_for_task.as_ref() {
                        cancel.cancelled().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => break,
                event = event_rx.recv() => match event {
                    Ok(envelope) => envelope,
                    Err(_) => break,
                },
            };
            let queue_result = {
                let session = session_state_for_events.lock().await;
                let projection = session.projection.clone();
                if projection.lock().await.mode() == ProjectionConnectionMode::ProjectionPrimary
                    || !tui_raw_event_matches(&envelope, session.session_id.as_deref())
                {
                    None
                } else if let Some(tui_msg) = convert_core_event_to_tui(envelope.payload) {
                    let wire = TuiMessage::EventEnvelope {
                        event_seq: envelope.event_seq,
                        payload: Box::new(tui_msg),
                    };
                    Some(queue_raw_json(
                        &raw_tx_events,
                        &wire,
                        session.raw_route_generation,
                    ))
                } else {
                    None
                }
            };
            if queue_result == Some(false) {
                break;
            }
        }
    });

    let mut connection_tasks = if let Some(probe) = probe_for_tasks {
        ConnectionTaskSet::with_tui_probe(
            send_task,
            socket_reader_task,
            request_handler_task,
            raw_event_task,
            probe,
        )
    } else {
        ConnectionTaskSet::with_tui(
            send_task,
            socket_reader_task,
            request_handler_task,
            raw_event_task,
        )
    };
    connection_tasks
        .join_after_first_exit(&connection_cancel, &connection_id)
        .await;

    if let Some(probe) = &state.connection_task_probe {
        probe
            .cleanup_calls
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    if let Some(probe) = &per_connection_probe {
        probe
            .cleanup_calls
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    let subscription_ids: Vec<_> = session_state
        .lock()
        .await
        .projection
        .lock()
        .await
        .subscriptions()
        .map(|subscription| subscription.subscription_id.clone())
        .collect();
    let mut subscription_ids = subscription_ids;
    if let Some(daemon) = state.daemon.as_ref() {
        if let Some(seam) = daemon.projection_seam.as_ref() {
            for entry in seam.service().subscriptions().by_id().iter() {
                if entry.value().client_id == connection_id
                    && !subscription_ids.contains(entry.key())
                {
                    subscription_ids.push(entry.key().clone());
                }
            }
        }
    }
    let projection_state = session_state.lock().await.projection.clone();
    cleanup_projection_connection_state(&projection_state).await;
    if let Some(daemon) = state.daemon {
        for subscription_id in subscription_ids {
            unsubscribe_tui_daemon_subscription(&daemon, &subscription_id, &connection_id).await;
        }
        daemon.clients.unregister(&connection_id);
        // Disconnect expires the connection's contributions.
        daemon.note_client_disconnected(&connection_id);
    }

    info!("TUI WebSocket connection closed");
}

#[derive(Clone)]
struct TuiSessionState {
    session_id: Option<String>,
    model: Option<String>,
    rate_limit_key: String,
    /// Generation of the normalized `SessionInfo` route. Identical routes do
    /// not advance it; model-only changes do not invalidate queued raw data.
    raw_route_generation: u64,
    /// Serializes route/mode commits with the writer's final raw-delivery
    /// check. The session-state lock itself is never held over socket I/O.
    raw_delivery_gate: Arc<tokio::sync::Mutex<()>>,
    projection: Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
}

fn tui_raw_event_matches(event: &EventEnvelope<CoreEvent>, session_id: Option<&str>) -> bool {
    match event.session_id.as_deref() {
        Some(event_session_id) => session_id == Some(event_session_id),
        None => matches!(
            &event.payload,
            CoreEvent::SnapshotModels { .. }
                | CoreEvent::ProjectRegistered { .. }
                | CoreEvent::ProjectArchived { .. }
                | CoreEvent::ProjectRestored { .. }
                | CoreEvent::ProjectDeleted { .. }
                | CoreEvent::ProjectUpdated { .. }
                | CoreEvent::ProjectHealthChanged { .. }
                | CoreEvent::RemoteHostStatusChanged { .. }
                | CoreEvent::RemoteHostRemoved { .. }
        ),
    }
}

impl TuiSessionState {
    fn new(
        rate_limit_key: String,
        projection: Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    ) -> Self {
        Self {
            session_id: None,
            model: None,
            rate_limit_key,
            raw_route_generation: 0,
            raw_delivery_gate: Arc::new(tokio::sync::Mutex::new(())),
            projection,
        }
    }
}

fn normalize_tui_session_id(id: String) -> Option<String> {
    (!id.is_empty()).then_some(id)
}

async fn update_tui_session_info(
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    id: String,
    model: String,
) {
    // Global lock order: `raw_delivery_gate` before `TuiSessionState`.
    // Never hold `state` while acquiring the gate: clone the gate Arc,
    // drop the state guard, then lock gate, then re-lock state.
    let raw_delivery_gate = {
        let session = state.lock().await;
        session.raw_delivery_gate.clone()
    };
    let _raw_delivery_guard = raw_delivery_gate.lock().await;
    let mut state_guard = state.lock().await;
    let normalized_session_id = normalize_tui_session_id(id);
    if state_guard.session_id != normalized_session_id {
        // Saturate rather than panic: the generation only needs to be
        // monotonically increasing per connection, not wrap-free.
        state_guard.raw_route_generation = state_guard.raw_route_generation.saturating_add(1);
    }
    state_guard.rate_limit_key = normalized_session_id
        .as_deref()
        .map(|id| format!("session:{id}"))
        .unwrap_or_else(|| "session:unknown".to_string());
    state_guard.session_id = normalized_session_id;
    state_guard.model = Some(model);
}

async fn update_tui_projection_mode(
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    mode: ProjectionConnectionMode,
    negotiated_version: Option<u32>,
) {
    let (raw_delivery_gate, projection) = {
        let session = state.lock().await;
        (
            session.raw_delivery_gate.clone(),
            session.projection.clone(),
        )
    };
    let _raw_delivery_guard = raw_delivery_gate.lock().await;
    projection.lock().await.set_mode(mode, negotiated_version);
}

async fn deliver_tui_outbound<S>(
    ws_tx: &mut S,
    outbound: OutboundMessage,
    session_state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    connection_cancellation: &CancellationToken,
) -> Result<(), S::Error>
where
    S: futures_util::Sink<WsMessage> + Unpin,
{
    let OutboundMessage {
        message,
        mut receipt,
        route,
    } = outbound;

    let result = match route {
        OutboundRoute::Control => {
            if receipt.is_some() {
                let projection = session_state.lock().await.projection.clone();
                let (lifecycle_seam, cancellation) = {
                    let projection_state = projection.lock().await;
                    (
                        projection_state.lifecycle_seam(),
                        connection_cancellation.clone(),
                    )
                };
                if let Err(error) = lifecycle_seam
                    .checkpoint(
                        ProjectionLifecycleBoundary::DuringWriterWrite,
                        &cancellation,
                    )
                    .await
                {
                    if let Some(receipt) = receipt.take() {
                        send_delivery_receipt(receipt, Err(error));
                    }
                    return Ok(());
                }
            }
            ws_tx.send(message).await
        }
        OutboundRoute::Raw { generation } => {
            // Global lock order: gate before state (see update_tui_session_info).
            let raw_delivery_gate = {
                let session = session_state.lock().await;
                session.raw_delivery_gate.clone()
            };
            // This gate is deliberately separate from the session-state lock:
            // it linearizes a route/mode commit against the final check while
            // allowing the WebSocket send itself to proceed without holding
            // state.
            let _raw_delivery_guard = raw_delivery_gate.lock().await;
            let projection = {
                let session = session_state.lock().await;
                if session.raw_route_generation != generation {
                    None
                } else {
                    Some(session.projection.clone())
                }
            };
            let Some(projection) = projection else {
                if let Some(receipt) = receipt {
                    send_delivery_receipt(receipt, Err(CriticalSendFailure::Cancelled));
                }
                return Ok(());
            };
            if projection.lock().await.mode() == ProjectionConnectionMode::ProjectionPrimary {
                if let Some(receipt) = receipt {
                    send_delivery_receipt(receipt, Err(CriticalSendFailure::Cancelled));
                }
                return Ok(());
            }
            ws_tx.send(message).await
        }
    };
    if let Some(receipt) = receipt {
        send_delivery_receipt(
            receipt,
            result
                .as_ref()
                .map(|_| ())
                .map_err(|_| CriticalSendFailure::WriterClosed),
        );
    }
    result
}

async fn deliver_core_outbound<S>(
    ws_tx: &mut S,
    outbound: OutboundMessage,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    connection_cancellation: &CancellationToken,
) -> Result<(), S::Error>
where
    S: futures_util::Sink<WsMessage> + Unpin,
{
    let OutboundMessage {
        message,
        mut receipt,
        route: _,
    } = outbound;
    if receipt.is_some() {
        let (lifecycle_seam, cancellation) = {
            let projection_state = projection.lock().await;
            (
                projection_state.lifecycle_seam(),
                connection_cancellation.clone(),
            )
        };
        if let Err(error) = lifecycle_seam
            .checkpoint(
                ProjectionLifecycleBoundary::DuringWriterWrite,
                &cancellation,
            )
            .await
        {
            if let Some(receipt) = receipt.take() {
                send_delivery_receipt(receipt, Err(error));
            }
            return Ok(());
        }
    }
    let result = ws_tx.send(message).await;
    if let Some(receipt) = receipt {
        send_delivery_receipt(
            receipt,
            result
                .as_ref()
                .map(|_| ())
                .map_err(|_| CriticalSendFailure::WriterClosed),
        );
    }
    result
}

async fn handle_tui_message_with_observer(
    msg: TuiMessage,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    projection_tx: &WsSender,
    _server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
    observer: Option<&Arc<TransportLifecycleObserver>>,
) -> Result<(), CriticalSendFailure> {
    match msg {
        TuiMessage::Input { text } => {
            let sid = state.lock().await.clone();
            if let Some(session_id) = sid.session_id {
                tracing::debug!("Input for session {}: {}", session_id, text);
            }
        }
        TuiMessage::KeyDown { key, modifiers } => {
            let sid = state.lock().await.clone();
            if let Some(session_id) = sid.session_id {
                tracing::debug!(
                    "KeyDown for session {}: {} {:?}",
                    session_id,
                    key,
                    modifiers
                );
            }
        }
        TuiMessage::MouseClick { x, y } => {
            let sid = state.lock().await.clone();
            if let Some(session_id) = sid.session_id {
                tracing::debug!("MouseClick for session {}: {},{}", session_id, x, y);
            }
        }
        TuiMessage::Resize { w, h } => {
            let sid = state.lock().await.clone();
            if let Some(session_id) = sid.session_id {
                tracing::debug!("Resize for session {}: {}x{}", session_id, w, h);
            }
        }
        TuiMessage::Resume { from_event_seq } => {
            // Clone the projection Arc under the state lock and release
            // before locking projection; never nest the two locks.
            let projection = state.lock().await.projection.clone();
            if projection.lock().await.mode() == ProjectionConnectionMode::ProjectionPrimary {
                let diagnostic = TuiMessage::ProjectionCompatibilityDiagnostic {
                    code: "raw_resume_ignored_in_projection_primary".into(),
                    message: "projection-primary connections resume with ProjectionCursor".into(),
                };
                if let Ok(json) = serde_json::to_string(&diagnostic) {
                    if !queue_message(bus_tx, WsMessage::Text(json.into())) {
                        tracing::debug!("projection diagnostic WS delivery failed");
                    }
                }
                return Ok(());
            }
            tracing::debug!("TUI resume requested from event seq {}", from_event_seq);
            if let Some(ref daemon) = _server_state.daemon {
                let (session_id, raw_route_generation) = {
                    let session = state.lock().await;
                    (session.session_id.clone(), session.raw_route_generation)
                };
                let filter = crate::core::event_log::EventFilter {
                    session_id,
                    client_id: None,
                    include_global: false,
                };
                let events = daemon.replay_from(from_event_seq, &filter).await;
                for event in events.into_iter().filter(|event| {
                    crate::core::event_log::event_matches_raw_filter(&filter, event)
                }) {
                    if let Some(tui_msg) = convert_core_event_to_tui(event.payload) {
                        let envelope = TuiMessage::EventEnvelope {
                            event_seq: event.event_seq,
                            payload: Box::new(tui_msg),
                        };
                        let _ = queue_raw_json(bus_tx, &envelope, raw_route_generation);
                    }
                }
            } else {
                let resync_msg = TuiMessage::ResyncRequired {
                    reason: Some("no_daemon".to_string()),
                    pending_permissions: crate::bus::PermissionRegistry::pending_permission_ids(),
                    pending_questions: crate::bus::QuestionRegistry::pending_question_ids(),
                };
                if let Ok(json) = serde_json::to_string(&resync_msg) {
                    let _ = queue_message(bus_tx, WsMessage::Text(json.into()));
                }
                return Ok(());
            }
            let resync_msg = TuiMessage::ResyncRequired {
                reason: Some("resume_requested".to_string()),
                pending_permissions: crate::bus::PermissionRegistry::pending_permission_ids(),
                pending_questions: crate::bus::QuestionRegistry::pending_question_ids(),
            };
            if let Ok(json) = serde_json::to_string(&resync_msg) {
                let _ = queue_message(bus_tx, WsMessage::Text(json.into()));
            }
        }
        TuiMessage::PermissionResponse { id, choice } => {
            let perm_choice = match choice.as_str() {
                "allow" => crate::bus::PermissionDecision::AllowOnce,
                "deny" => crate::bus::PermissionDecision::DenyOnce,
                "always_allow" => crate::bus::PermissionDecision::AlwaysAllow,
                "always_deny" => crate::bus::PermissionDecision::AlwaysDeny,
                _ => crate::bus::PermissionDecision::DenyOnce,
            };
            let id = id.clone();
            tokio::spawn(async move {
                let result = std::panic::AssertUnwindSafe(async move {
                    // Registry entries are session-scoped; the TUI echoes
                    // back the prefixed protocol ID
                    // (`perm:<session_id>:<turn_id>:<perm_id>`), so split
                    // it and respond scoped. An unscoped `respond` would
                    // silently fail against every real registration.
                    match super::perm_ids::parse_scoped_pending_id(&id) {
                        Some((session_id, perm_id)) => {
                            crate::bus::PermissionRegistry::respond_scoped(
                                &session_id,
                                &perm_id,
                                perm_choice,
                            )
                        }
                        None => false,
                    }
                })
                .catch_unwind()
                .await;
                if let Err(e) = result {
                    tracing::error!(panic = ?e, "permission response task panicked");
                }
            });
        }
        TuiMessage::QuestionResponse { id, answers } => {
            let id = id.clone();
            let answers_value = answers.clone();
            tokio::spawn(async move {
                let result = std::panic::AssertUnwindSafe(async move {
                    // Normalize answers to consistent JSON string format
                    let answers_json = match serde_json::to_string(&answers_value) {
                        Ok(json) => json,
                        Err(_) => return,
                    };
                    // Session-scoped lookup, mirroring the
                    // permission path above.
                    if let Some((session_id, question_id)) =
                        super::perm_ids::parse_scoped_pending_id(&id)
                    {
                        crate::bus::QuestionRegistry::answer_question_scoped(
                            &session_id,
                            &question_id,
                            answers_json,
                        );
                    }
                })
                .catch_unwind()
                .await;
                if let Err(e) = result {
                    tracing::error!(panic = ?e, "question response task panicked");
                }
            });
        }
        TuiMessage::SessionInfo { id, model } => {
            update_tui_session_info(state, id, model).await;
        }
        TuiMessage::RequestSnapshot { reason } => {
            tracing::info!("RequestSnapshot from client: reason={:?}", reason);
            // Clone the projection Arc under the state lock and release
            // before locking projection; never nest the two locks.
            let projection = state.lock().await.projection.clone();
            if projection.lock().await.mode() == ProjectionConnectionMode::ProjectionPrimary {
                return Ok(());
            }
            if let Some(ref daemon) = _server_state.daemon {
                let (session_id, raw_route_generation) = {
                    let session = state.lock().await;
                    (session.session_id.clone(), session.raw_route_generation)
                };
                let filter = crate::core::event_log::EventFilter {
                    session_id,
                    client_id: None,
                    include_global: false,
                };
                let events = daemon.replay_from(0, &filter).await;
                for event in events.into_iter().filter(|event| {
                    crate::core::event_log::event_matches_raw_filter(&filter, event)
                }) {
                    if let Some(tui_msg) = convert_core_event_to_tui(event.payload) {
                        let envelope = TuiMessage::EventEnvelope {
                            event_seq: event.event_seq,
                            payload: Box::new(tui_msg),
                        };
                        let _ = queue_raw_json(bus_tx, &envelope, raw_route_generation);
                    }
                }
            }
            let resync_msg = TuiMessage::ResyncRequired {
                reason: Some("snapshot_requested".to_string()),
                pending_permissions: crate::bus::PermissionRegistry::pending_permission_ids(),
                pending_questions: crate::bus::QuestionRegistry::pending_question_ids(),
            };
            if let Ok(json) = serde_json::to_string(&resync_msg) {
                let _ = queue_message(bus_tx, WsMessage::Text(json.into()));
            }
        }
        TuiMessage::ProjectionCapabilities { capabilities } => {
            handle_projection_capabilities(
                capabilities,
                state,
                bus_tx,
                _server_state,
                cancellation,
            )
            .await?;
        }
        TuiMessage::ProjectionSubscribe { request } => {
            handle_projection_subscribe(
                request,
                state,
                bus_tx,
                projection_tx,
                _server_state,
                cancellation,
                observer,
            )
            .await?;
        }
        TuiMessage::ProjectionAck { ack } => {
            handle_projection_ack(ack, state, bus_tx, _server_state, cancellation, observer)
                .await?;
        }
        TuiMessage::ProjectionResume {
            cursor,
            include_snapshot_if_resync,
        } => {
            handle_projection_resume(
                cursor,
                include_snapshot_if_resync,
                state,
                bus_tx,
                projection_tx,
                _server_state,
                cancellation,
                observer,
            )
            .await?;
        }
        TuiMessage::ProjectionUnsubscribe { subscription_id } => {
            handle_projection_unsubscribe(
                subscription_id,
                state,
                bus_tx,
                _server_state,
                cancellation,
            )
            .await?;
        }
        TuiMessage::ProjectionSubscriptionStatus { subscription_id } => {
            handle_projection_status(subscription_id, state, bus_tx, cancellation).await?;
        }
        TuiMessage::ProjectionArtifactListRequest {
            request_id,
            project_id,
        } => {
            handle_projection_artifact_list(
                request_id,
                project_id,
                state,
                bus_tx,
                _server_state,
                cancellation,
            )
            .await?;
        }
        TuiMessage::ProjectionArtifactReadRequest {
            request_id,
            request,
            project_id,
        } => {
            handle_projection_artifact_read(
                request_id,
                request,
                project_id,
                state,
                bus_tx,
                _server_state,
                cancellation,
            )
            .await?;
        }
        _ => {}
    }
    let result = Ok(());
    if let Some(observer) = observer {
        observer.record_final_send_result(result);
    }
    result
}

/// Handle `ProjectionCapabilities` from a remote TUI client. The
/// server negotiates against its own capabilities and replies with a
/// `ProjectionCapabilitiesAck` carrying the negotiated version (or a
/// rejection reason).
async fn handle_projection_capabilities(
    client_caps: crate::protocol::projection::caps::ProjectionCapabilities,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
) -> Result<(), CriticalSendFailure> {
    use crate::protocol::projection::caps::{
        ProjectionCapabilities, PROJECTION_PROTOCOL_VERSION, PROJECTION_PROTOCOL_VERSION_MIN,
    };
    let daemon_caps = if server_state.daemon.is_some() {
        ProjectionCapabilities {
            min_version: PROJECTION_PROTOCOL_VERSION_MIN,
            max_version: PROJECTION_PROTOCOL_VERSION,
            supports_incremental_events: true,
            supports_unknown_fields: true,
        }
    } else {
        ProjectionCapabilities {
            min_version: PROJECTION_PROTOCOL_VERSION,
            max_version: PROJECTION_PROTOCOL_VERSION,
            supports_incremental_events: false,
            supports_unknown_fields: false,
        }
    };
    let negotiated = ProjectionCapabilities::negotiate(&client_caps, &daemon_caps);
    let accepted = negotiated.is_some();
    let reason = if !accepted {
        Some("no_overlapping_projection_version".to_string())
    } else {
        None
    };
    let ack = TuiMessage::ProjectionCapabilitiesAck {
        accepted,
        negotiated_version: negotiated,
        reason,
    };
    critical_send(bus_tx, &ack, cancellation).await?;
    let projection = state.lock().await.projection.clone();
    let mode = if accepted {
        ProjectionConnectionMode::ProjectionPrimary
    } else {
        ProjectionConnectionMode::RawCompatibility
    };
    update_tui_projection_mode(state, mode, negotiated).await;
    if !accepted {
        let (client_id, subscription_ids) = {
            let projection_state = projection.lock().await;
            (
                projection_state.connection_id().to_string(),
                projection_state
                    .subscriptions()
                    .map(|subscription| subscription.subscription_id.clone())
                    .collect::<Vec<_>>(),
            )
        };
        cleanup_projection_connection_state(&projection).await;
        if let Some(daemon) = &server_state.daemon {
            for subscription_id in subscription_ids {
                let _ = daemon
                    .handle_request_for_client(
                        crate::core::new_request(
                            format!("tui-projection-downgrade-{}", uuid::Uuid::new_v4()),
                            CoreRequest::ProjectionUnsubscribe { subscription_id },
                        ),
                        &client_id,
                    )
                    .await;
            }
        }
    }
    if accepted {
        let diagnostic = TuiMessage::ProjectionCompatibilityDiagnostic {
            code: "raw_compatibility_deprecated".into(),
            message: "legacy raw session channels remain bounded for v4 compatibility and are not projection authority".into(),
        };
        let _ = queue_json(bus_tx, &diagnostic);
    }
    Ok(())
}

/// Fold a snapshot bundle into the single session snapshot a session-scoped
/// WebSocket subscriber may observe.
///
/// A project-scoped diagnostics bundle is not a session snapshot. This surface
/// is a session subscription, so the correct answer is the empty session
/// snapshot — the same answer the `BoundedSessionList` arm gives when it holds
/// no sessions, and the same rule the headless consumer states when it refuses
/// to fold this bundle in (`ProjectionConsumer::single_snapshot`). Diagnostics
/// carry source content and are gated at `file.read`, so adopting them here
/// would be a disclosure, not a convenience.
///
/// The `LspDiagnostics` arm should be unreachable in practice: the daemon builds
/// that bundle only in the `LspDiagnosticsSubscribe` response and routes the
/// event to `ProjectionStreamKind::Project` only. It is handled explicitly
/// rather than with a catch-all so the rule is enforced rather than assumed.
fn fold_session_snapshot_bundle(
    bundle: crate::protocol::projection::replay::ProjectionSnapshotBundle,
    descriptor: &crate::protocol::projection::replay::ProjectionStreamDescriptor,
) -> crate::protocol::projection::snapshot::SessionProjectionSnapshot {
    use crate::protocol::projection::replay::ProjectionSnapshotBundle;
    use crate::protocol::projection::snapshot::SessionProjectionSnapshot;

    let empty = || {
        SessionProjectionSnapshot::empty(
            descriptor.session_id.as_deref().unwrap_or(""),
            &descriptor.project_id,
            descriptor.workspace_id.as_deref().unwrap_or(""),
        )
    };
    match bundle {
        ProjectionSnapshotBundle::One { snapshot } => *snapshot,
        ProjectionSnapshotBundle::BoundedSessionList { sessions, .. } => {
            sessions.into_iter().next().unwrap_or_else(empty)
        }
        ProjectionSnapshotBundle::LspDiagnostics { .. } => empty(),
    }
}

/// Handle a projection subscribe request over the WebSocket: register the
/// subscription, send the opening snapshot, and stream any live projection
/// envelopes back over the WebSocket.
async fn handle_projection_subscribe(
    request: crate::protocol::projection::replay::ProjectionSubscriptionRequest,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    projection_tx: &WsSender,
    server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
    observer: Option<&Arc<TransportLifecycleObserver>>,
) -> Result<(), CriticalSendFailure> {
    if !require_projection_primary(state, bus_tx).await {
        return Ok(());
    }

    let Some(daemon) = &server_state.daemon else {
        queue_tui_error(bus_tx, "projection_unavailable_no_daemon");
        return Ok(());
    };
    let projection = state.lock().await.projection.clone();
    let (client_id, lifecycle_seam) = {
        let projection_state = projection.lock().await;
        (
            projection_state.connection_id().to_string(),
            projection_state.lifecycle_seam(),
        )
    };
    let requested_cursor = request.cursor.clone();

    let response = daemon
        .handle_request_for_client(
            crate::core::new_request(
                format!("ws-projection-subscribe-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionSubscribe { request },
            ),
            &client_id,
        )
        .await;
    match response {
        Ok(crate::protocol::core::CoreResponse::ProjectionSubscribed {
            subscription_id,
            descriptor,
            snapshot,
            cursor,
            retention_floor_seq,
        }) => {
            if let Some(observer) = observer {
                observer.record_staged_subscription_id(subscription_id.clone());
            }
            if let Err(error) = lifecycle_seam
                .checkpoint(
                    ProjectionLifecycleBoundary::AfterDaemonSubscriptionCreation,
                    cancellation,
                )
                .await
            {
                rollback_tui_projection_subscription(
                    daemon,
                    &projection,
                    &subscription_id,
                    &client_id,
                )
                .await;
                return Err(error);
            }
            if !install_tui_projection_receiver(
                daemon,
                &projection,
                &subscription_id,
                &descriptor,
                &cursor,
                retention_floor_seq,
                projection_tx,
                bus_tx,
                cancellation,
            )
            .await
            {
                let _ = daemon
                    .handle_request_for_client(
                        crate::core::new_request(
                            format!("ws-projection-cleanup-{}", uuid::Uuid::new_v4()),
                            CoreRequest::ProjectionUnsubscribe {
                                subscription_id: subscription_id.clone(),
                            },
                        ),
                        &client_id,
                    )
                    .await;
                queue_tui_error(bus_tx, "projection_receiver_install_failed");
                return Ok(());
            }
            if let Err(error) = lifecycle_seam
                .checkpoint(
                    ProjectionLifecycleBoundary::AfterReceiverInstallation,
                    cancellation,
                )
                .await
            {
                rollback_tui_projection_subscription(
                    daemon,
                    &projection,
                    &subscription_id,
                    &client_id,
                )
                .await;
                return Err(error);
            }
            let snapshot = fold_session_snapshot_bundle(snapshot, &descriptor);
            let msg = TuiMessage::ProjectionSnapshot {
                subscription_id: subscription_id.clone(),
                descriptor,
                snapshot: Box::new(snapshot),
                cursor: Some(cursor),
                retention_floor_seq: Some(retention_floor_seq),
            };
            if let Err(error) = if let Some(observer) = observer {
                staged_critical_send_observed(
                    bus_tx,
                    &msg,
                    cancellation,
                    &lifecycle_seam,
                    Some(observer),
                )
                .await
            } else {
                staged_critical_send(bus_tx, &msg, cancellation, &lifecycle_seam).await
            } {
                rollback_tui_projection_subscription(
                    daemon,
                    &projection,
                    &subscription_id,
                    &client_id,
                )
                .await;
                return Err(error);
            }
            if let Some(cursor) = requested_cursor {
                let resume = daemon
                    .handle_request_for_client(
                        crate::core::new_request(
                            format!("ws-projection-resume-{}", uuid::Uuid::new_v4()),
                            CoreRequest::ProjectionResume {
                                cursor,
                                include_snapshot_if_resync: true,
                            },
                        ),
                        &client_id,
                    )
                    .await;
                if let Err(error) = emit_tui_projection_response(
                    daemon,
                    &projection,
                    resume,
                    bus_tx,
                    projection_tx,
                    &client_id,
                    cancellation,
                    &lifecycle_seam,
                    observer,
                )
                .await
                {
                    rollback_tui_projection_subscription(
                        daemon,
                        &projection,
                        &subscription_id,
                        &client_id,
                    )
                    .await;
                    return Err(error);
                }
            }
            if let Err(error) = lifecycle_seam
                .checkpoint(ProjectionLifecycleBoundary::BeforeActivation, cancellation)
                .await
            {
                rollback_tui_projection_subscription(
                    daemon,
                    &projection,
                    &subscription_id,
                    &client_id,
                )
                .await;
                return Err(error);
            }
            if let Err(error) =
                activate_after_critical_delivery(&projection, &subscription_id).await
            {
                rollback_tui_projection_subscription(
                    daemon,
                    &projection,
                    &subscription_id,
                    &client_id,
                )
                .await;
                return Err(error);
            }
        }
        Ok(crate::protocol::core::CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            batch,
        }) => {
            let delivered = emit_tui_projection_response(
                daemon,
                &projection,
                Ok(crate::protocol::core::CoreResponse::ProjectionReplay {
                    subscription_id: Some(subscription_id.clone()),
                    batch,
                }),
                bus_tx,
                projection_tx,
                &client_id,
                cancellation,
                &lifecycle_seam,
                observer,
            )
            .await;
            if let Ok(()) = delivered {
                if let Err(error) = lifecycle_seam
                    .checkpoint(ProjectionLifecycleBoundary::BeforeActivation, cancellation)
                    .await
                {
                    rollback_tui_projection_subscription(
                        daemon,
                        &projection,
                        &subscription_id,
                        &client_id,
                    )
                    .await;
                    return Err(error);
                }
                if let Err(error) =
                    activate_after_critical_delivery(&projection, &subscription_id).await
                {
                    rollback_tui_projection_subscription(
                        daemon,
                        &projection,
                        &subscription_id,
                        &client_id,
                    )
                    .await;
                    return Err(error);
                }
            } else {
                rollback_tui_projection_subscription(
                    daemon,
                    &projection,
                    &subscription_id,
                    &client_id,
                )
                .await;
                return Err(delivered.unwrap_err());
            }
        }
        Ok(crate::protocol::core::CoreResponse::ProjectionResyncRequired {
            subscription_id,
            reason,
            descriptor,
            requested_cursor,
            snapshot,
        }) => {
            let msg = TuiMessage::ProjectionResync {
                subscription_id,
                reason,
                descriptor,
                requested_cursor,
                snapshot,
            };
            critical_send(bus_tx, &msg, cancellation).await?;
        }
        Ok(other) => {
            queue_tui_error(bus_tx, &format!("projection_subscribe_failed:{other:?}"));
        }
        Err(err) => {
            queue_tui_error(bus_tx, &format!("projection_subscribe_error:{err}"));
        }
    }
    Ok(())
}

fn queue_tui(tx: &WsSender, message: &TuiMessage) -> bool {
    queue_json(tx, message)
}

fn queue_tui_error(tx: &WsSender, message: &str) {
    let _ = queue_tui(
        tx,
        &TuiMessage::Error {
            message: message.to_string(),
        },
    );
}

async fn require_projection_primary(
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
) -> bool {
    let projection = state.lock().await.projection.clone();
    if projection.lock().await.mode() == ProjectionConnectionMode::ProjectionPrimary {
        true
    } else {
        queue_tui_error(bus_tx, "projection_capabilities_required");
        false
    }
}

// This adapter mirrors the protocol's projection/control channels, so keeping
// the arguments explicit makes ownership and cancellation boundaries visible.
#[allow(clippy::too_many_arguments)]
async fn install_tui_projection_receiver(
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    subscription_id: &crate::protocol::projection::replay::ProjectionSubscriptionId,
    descriptor: &crate::protocol::projection::replay::ProjectionStreamDescriptor,
    cursor: &crate::protocol::projection::replay::ProjectionCursor,
    retention_floor_seq: u64,
    projection_tx: &WsSender,
    bus_tx: &WsSender,
    connection_cancellation: &CancellationToken,
) -> bool {
    if projection.lock().await.owns(subscription_id) {
        return true;
    }
    let Some(seam) = daemon.projection_seam.as_ref() else {
        let client_id = projection.lock().await.connection_id().to_string();
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("tui-projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: subscription_id.clone(),
                    },
                ),
                &client_id,
            )
            .await;
        return false;
    };
    let Some(mut rx) = seam
        .service()
        .take_subscription_receiver(subscription_id)
        .await
    else {
        let client_id = projection.lock().await.connection_id().to_string();
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("tui-projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: subscription_id.clone(),
                    },
                ),
                &client_id,
            )
            .await;
        return false;
    };
    let mut state = projection.lock().await;
    let owned = OwnedProjectionSubscription::new(
        subscription_id.clone(),
        descriptor.clone(),
        cursor.clone(),
        retention_floor_seq,
        state.reconnect_generation(),
    );
    let ready = owned.ready.clone();
    let cancellation = owned.cancellation.clone();
    if state.insert_subscription(owned).is_err() {
        drop(state);
        let client_id = projection.lock().await.connection_id().to_string();
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("tui-projection-duplicate-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: subscription_id.clone(),
                    },
                ),
                &client_id,
            )
            .await;
        return false;
    }
    let output = projection_tx.clone();
    let control_output = bus_tx.clone();
    let projection_for_task = Arc::clone(projection);
    let sub_id = subscription_id.clone();
    let stream_id = descriptor.stream_id.clone();
    let descriptor_for_lag = descriptor.clone();
    let connection_cancellation = connection_cancellation.clone();
    let handle = tokio::spawn(async move {
        tokio::select! {
            _ = cancellation.cancelled() => return,
            _ = ready.notified() => {}
        }
        loop {
            let envelope = tokio::select! {
                _ = cancellation.cancelled() => break,
                envelope = rx.recv() => envelope,
            };
            let Some(envelope) = envelope else { break };
            let message = TuiMessage::ProjectionEvent {
                subscription_id: sub_id.clone(),
                stream_id: Some(stream_id.clone()),
                envelope: envelope.clone(),
            };
            if !queue_tui(&output, &message) {
                if let Some(subscription) =
                    projection_for_task.lock().await.subscription_mut(&sub_id)
                {
                    subscription.mark_resync_required();
                }
                let _ = critical_send(
                    &control_output,
                    &TuiMessage::ProjectionResync {
                        subscription_id: Some(sub_id.clone()),
                        reason: crate::protocol::projection::replay::ProjectionResyncReason::SubscriberLagged,
                        descriptor: Some(descriptor_for_lag.clone()),
                        requested_cursor: None,
                        snapshot: None,
                    },
                    &connection_cancellation,
                )
                .await;
                break;
            }
            if let Some(subscription) = projection_for_task.lock().await.subscription_mut(&sub_id) {
                subscription.latest_cursor =
                    crate::protocol::projection::replay::ProjectionCursor {
                        stream_id: stream_id.clone(),
                        event_seq: envelope.event_seq,
                        projection_version: envelope.protocol_version,
                    };
            }
        }
    });
    if let Some(subscription) = state.subscription_mut(subscription_id) {
        subscription.forwarder = Some(handle);
    }
    if let Some(counter) = state.forwarder_install_counter() {
        counter.fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    true
}

async fn rollback_tui_projection_subscription(
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    subscription_id: &crate::protocol::projection::replay::ProjectionSubscriptionId,
    client_id: &str,
) {
    stop_owned_projection_subscription(projection, subscription_id).await;
    unsubscribe_tui_daemon_subscription(daemon, subscription_id, client_id).await;
}

// This adapter mirrors the protocol's projection/control channels, so keeping
// the arguments explicit makes ownership and cancellation boundaries visible.
#[allow(clippy::too_many_arguments)]
async fn emit_tui_projection_response(
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    response: Result<crate::protocol::core::CoreResponse, crate::error::AppError>,
    bus_tx: &WsSender,
    projection_tx: &WsSender,
    client_id: &str,
    cancellation: &CancellationToken,
    lifecycle_seam: &ProjectionLifecycleSeam,
    observer: Option<&Arc<TransportLifecycleObserver>>,
) -> Result<(), CriticalSendFailure> {
    match response {
        Ok(crate::protocol::core::CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            batch,
        }) => {
            if let Some(observer) = observer {
                observer.record_staged_subscription_id(subscription_id.clone());
            }
            let cursor = batch.next_cursor.clone().unwrap_or(
                crate::protocol::projection::replay::ProjectionCursor {
                    stream_id: batch.descriptor.stream_id.clone(),
                    event_seq: batch.current_high_water,
                    projection_version: batch.descriptor.projection_version,
                },
            );
            if !install_tui_projection_receiver(
                daemon,
                projection,
                &subscription_id,
                &batch.descriptor,
                &cursor,
                batch.descriptor.retention_floor_seq,
                projection_tx,
                bus_tx,
                cancellation,
            )
            .await
            {
                queue_tui_error(bus_tx, "projection_receiver_install_failed");
                return Err(CriticalSendFailure::QueueClosed);
            }
            lifecycle_seam
                .checkpoint(
                    ProjectionLifecycleBoundary::AfterReceiverInstallation,
                    cancellation,
                )
                .await?;
            if let Some(observer) = observer {
                staged_critical_send_observed(
                    bus_tx,
                    &TuiMessage::ProjectionReplay {
                        subscription_id,
                        batch,
                    },
                    cancellation,
                    lifecycle_seam,
                    Some(observer),
                )
                .await
            } else {
                staged_critical_send(
                    bus_tx,
                    &TuiMessage::ProjectionReplay {
                        subscription_id,
                        batch,
                    },
                    cancellation,
                    lifecycle_seam,
                )
                .await
            }
        }
        Ok(crate::protocol::core::CoreResponse::ProjectionResyncRequired {
            subscription_id,
            reason,
            descriptor,
            requested_cursor,
            snapshot,
        }) => {
            if let Some(subscription_id) = subscription_id.as_ref() {
                if stop_owned_projection_subscription(projection, subscription_id).await {
                    let _ = daemon
                        .handle_request_for_client(
                            crate::core::new_request(
                                format!("tui-projection-resync-{}", uuid::Uuid::new_v4()),
                                CoreRequest::ProjectionUnsubscribe {
                                    subscription_id: subscription_id.clone(),
                                },
                            ),
                            client_id,
                        )
                        .await;
                }
            }
            critical_send(
                bus_tx,
                &TuiMessage::ProjectionResync {
                    subscription_id,
                    reason,
                    descriptor,
                    requested_cursor,
                    snapshot,
                },
                cancellation,
            )
            .await
        }
        Ok(other) => {
            queue_tui_error(bus_tx, &format!("projection_operation_failed:{other:?}"));
            Ok(())
        }
        Err(error) => {
            queue_tui_error(bus_tx, &format!("projection_operation_error:{error}"));
            Ok(())
        }
    }
}

/// Handle `ProjectionAck` from a remote TUI client. The server
/// forwards the acknowledgement to the daemon so the durable replay
/// store can advance the subscription's last-acked cursor.
async fn handle_projection_ack(
    ack: crate::protocol::projection::replay::ProjectionAck,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
    observer: Option<&Arc<TransportLifecycleObserver>>,
) -> Result<(), CriticalSendFailure> {
    if !require_projection_primary(state, bus_tx).await {
        return Ok(());
    }
    let Some(daemon) = &server_state.daemon else {
        queue_tui_error(bus_tx, "projection_unavailable_no_daemon");
        return Ok(());
    };
    let projection = state.lock().await.projection.clone();
    let (client_id, lifecycle_seam, owns_subscription) = {
        let projection_state = projection.lock().await;
        (
            projection_state.connection_id().to_string(),
            projection_state.lifecycle_seam(),
            projection_state.owns(&ack.subscription_id),
        )
    };
    if !owns_subscription {
        critical_send(
            bus_tx,
            &TuiMessage::ProjectionAckResult {
                ack,
                accepted: false,
                last_acked_seq: None,
                lag_count: None,
                error: Some("projection_subscription_not_owned".into()),
            },
            cancellation,
        )
        .await?;
        return Ok(());
    }
    let ack_for_response = ack.clone();
    let response = daemon
        .handle_request_for_client(
            crate::core::new_request(
                format!("ws-projection-ack-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionAck { ack },
            ),
            &client_id,
        )
        .await;
    if let Ok(crate::protocol::core::CoreResponse::ProjectionAckAccepted {
        last_acked_seq, ..
    }) = &response
    {
        if let Some(subscription) = projection
            .lock()
            .await
            .subscription_mut(&ack_for_response.subscription_id)
        {
            subscription.last_acked_seq = *last_acked_seq;
        }
    }
    let message = match response {
        Ok(crate::protocol::core::CoreResponse::ProjectionAckAccepted {
            last_acked_seq,
            lag_count,
            ..
        }) => TuiMessage::ProjectionAckResult {
            ack: ack_for_response,
            accepted: true,
            last_acked_seq: Some(last_acked_seq),
            lag_count: Some(lag_count),
            error: None,
        },
        Ok(other) => TuiMessage::ProjectionAckResult {
            ack: ack_for_response,
            accepted: false,
            last_acked_seq: None,
            lag_count: None,
            error: Some(format!("projection_ack_failed:{other:?}")),
        },
        Err(error) => TuiMessage::ProjectionAckResult {
            ack: ack_for_response,
            accepted: false,
            last_acked_seq: None,
            lag_count: None,
            error: Some(error.to_string()),
        },
    };
    if let Some(observer) = observer {
        staged_critical_send_observed(
            bus_tx,
            &message,
            cancellation,
            &lifecycle_seam,
            Some(observer),
        )
        .await?;
    } else {
        staged_critical_send(bus_tx, &message, cancellation, &lifecycle_seam).await?;
    }
    Ok(())
}

async fn handle_projection_resume(
    cursor: crate::protocol::projection::replay::ProjectionCursor,
    include_snapshot_if_resync: bool,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    projection_tx: &WsSender,
    server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
    observer: Option<&Arc<TransportLifecycleObserver>>,
) -> Result<(), CriticalSendFailure> {
    if !require_projection_primary(state, bus_tx).await {
        return Ok(());
    }
    let Some(daemon) = &server_state.daemon else {
        queue_tui_error(bus_tx, "projection_unavailable_no_daemon");
        return Ok(());
    };
    let projection = state.lock().await.projection.clone();
    let client_id = projection.lock().await.connection_id().to_string();
    let lifecycle_seam = projection.lock().await.lifecycle_seam();
    let response = daemon
        .handle_request_for_client(
            crate::core::new_request(
                format!("ws-projection-resume-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionResume {
                    cursor,
                    include_snapshot_if_resync,
                },
            ),
            &client_id,
        )
        .await;
    let live_id = match &response {
        Ok(crate::protocol::core::CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            ..
        }) => Some(subscription_id.clone()),
        _ => None,
    };
    let delivered = emit_tui_projection_response(
        daemon,
        &projection,
        response,
        bus_tx,
        projection_tx,
        &client_id,
        cancellation,
        &lifecycle_seam,
        observer,
    )
    .await;
    if let Err(error) = delivered {
        if let Some(subscription_id) = live_id {
            rollback_tui_projection_subscription(daemon, &projection, &subscription_id, &client_id)
                .await;
        }
        return Err(error);
    }
    if let Some(subscription_id) = live_id {
        if let Err(error) = activate_after_critical_delivery(&projection, &subscription_id).await {
            rollback_tui_projection_subscription(daemon, &projection, &subscription_id, &client_id)
                .await;
            return Err(error);
        }
    }
    Ok(())
}

async fn handle_projection_unsubscribe(
    subscription_id: crate::protocol::projection::replay::ProjectionSubscriptionId,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
) -> Result<(), CriticalSendFailure> {
    if !require_projection_primary(state, bus_tx).await {
        return Ok(());
    }
    let projection = state.lock().await.projection.clone();
    let client_id = projection.lock().await.connection_id().to_string();
    if !projection.lock().await.owns(&subscription_id) {
        critical_send(
            bus_tx,
            &TuiMessage::ProjectionUnsubscribeResult {
                subscription_id,
                accepted: false,
                reason: Some("projection_subscription_not_owned".into()),
            },
            cancellation,
        )
        .await?;
        return Ok(());
    }
    let accepted = if let Some(daemon) = &server_state.daemon {
        daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("ws-projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: subscription_id.clone(),
                    },
                ),
                &client_id,
            )
            .await
            .map(|response| {
                matches!(
                    response,
                    crate::protocol::core::CoreResponse::ProjectionUnsubscribed { .. }
                )
            })
            .unwrap_or(false)
    } else {
        false
    };
    stop_owned_projection_subscription(&projection, &subscription_id).await;
    critical_send(
        bus_tx,
        &TuiMessage::ProjectionUnsubscribeResult {
            subscription_id,
            accepted,
            reason: if accepted {
                None
            } else {
                Some("projection_unsubscribe_failed".into())
            },
        },
        cancellation,
    )
    .await?;
    Ok(())
}

async fn handle_projection_status(
    subscription_id: crate::protocol::projection::replay::ProjectionSubscriptionId,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    cancellation: &CancellationToken,
) -> Result<(), CriticalSendFailure> {
    if !require_projection_primary(state, bus_tx).await {
        return Ok(());
    }
    let projection = state.lock().await.projection.clone();
    let state = projection.lock().await;
    let Some(subscription) = state.subscription(&subscription_id) else {
        queue_tui_error(bus_tx, "projection_subscription_not_owned");
        return Ok(());
    };
    critical_send(
        bus_tx,
        &TuiMessage::ProjectionSubscriptionStatusResult {
            status: crate::protocol::projection::replay::ProjectionSubscriptionStatus {
                id: subscription.subscription_id.clone(),
                scope: subscription.descriptor.kind,
                last_delivered_seq: subscription.latest_cursor.event_seq,
                last_acked_seq: subscription.last_acked_seq,
                state: subscription.lifecycle.into(),
                lag_count: subscription
                    .descriptor
                    .high_water_seq
                    .saturating_sub(subscription.latest_cursor.event_seq),
            },
        },
        cancellation,
    )
    .await?;
    Ok(())
}

async fn handle_projection_artifact_list(
    request_id: String,
    project_id: String,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
) -> Result<(), CriticalSendFailure> {
    if !require_projection_primary(state, bus_tx).await {
        return Ok(());
    }
    let projection = state.lock().await.projection.clone();
    if !projection.lock().await.owns_project(&project_id) {
        critical_send(
            bus_tx,
            &TuiMessage::ProjectionArtifactListResult {
                request_id,
                handles: vec![],
                error: Some("projection_scope_not_owned".into()),
            },
            cancellation,
        )
        .await?;
        return Ok(());
    }
    if !projection.lock().await.try_begin_artifact_read() {
        critical_send(
            bus_tx,
            &TuiMessage::ProjectionArtifactListResult {
                request_id,
                handles: vec![],
                error: Some("projection_artifact_read_limit".into()),
            },
            cancellation,
        )
        .await?;
        return Ok(());
    }
    let client_id = projection.lock().await.connection_id().to_string();
    let response = if let Some(daemon) = &server_state.daemon {
        daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("ws-projection-artifact-list-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionArtifactList { project_id },
                ),
                &client_id,
            )
            .await
    } else {
        Err(crate::error::AppError::Other(anyhow::anyhow!(
            "projection daemon unavailable"
        )))
    };
    projection.lock().await.end_artifact_read();
    match response {
        Ok(crate::protocol::core::CoreResponse::ProjectionArtifactList { handles }) => {
            critical_send(
                bus_tx,
                &TuiMessage::ProjectionArtifactListResult {
                    request_id,
                    handles,
                    error: None,
                },
                cancellation,
            )
            .await?;
        }
        Ok(_) | Err(_) => {
            critical_send(
                bus_tx,
                &TuiMessage::ProjectionArtifactListResult {
                    request_id,
                    handles: vec![],
                    error: Some("projection_artifact_list_failed".into()),
                },
                cancellation,
            )
            .await?;
        }
    }
    Ok(())
}

async fn handle_projection_artifact_read(
    request_id: String,
    request: crate::protocol::projection::replay::ProjectionArtifactReadRequest,
    project_id: String,
    state: &Arc<tokio::sync::Mutex<TuiSessionState>>,
    bus_tx: &WsSender,
    server_state: &crate::server::state::ServerState,
    cancellation: &CancellationToken,
) -> Result<(), CriticalSendFailure> {
    if !require_projection_primary(state, bus_tx).await {
        return Ok(());
    }
    let projection = state.lock().await.projection.clone();
    // Single lock acquisition for the check-then-claim pair so the
    // ownership check and artifact-read claim are evaluated atomically.
    let admitted = {
        let mut projection_state = projection.lock().await;
        projection_state.owns_project(&project_id) && projection_state.try_begin_artifact_read()
    };
    if !admitted {
        critical_send(
            bus_tx,
            &TuiMessage::ProjectionArtifactReadResult {
                request_id,
                outcome:
                    crate::protocol::projection::replay::ProjectionArtifactReadOutcome::Denied {
                        reason: "projection_scope_not_owned".into(),
                    },
            },
            cancellation,
        )
        .await?;
        return Ok(());
    }
    let client_id = projection.lock().await.connection_id().to_string();
    let response = if let Some(daemon) = &server_state.daemon {
        daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("ws-projection-artifact-read-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionArtifactRead {
                        request,
                        project_id,
                        context_correlation_id: Some(client_id.clone()),
                    },
                ),
                &client_id,
            )
            .await
    } else {
        Err(crate::error::AppError::Other(anyhow::anyhow!(
            "projection daemon unavailable"
        )))
    };
    projection.lock().await.end_artifact_read();
    let outcome = match response {
        Ok(crate::protocol::core::CoreResponse::ProjectionArtifactRead { outcome }) => outcome,
        Ok(_) | Err(_) => {
            crate::protocol::projection::replay::ProjectionArtifactReadOutcome::InvalidRequest {
                reason: "projection_artifact_read_failed".into(),
            }
        }
    };
    critical_send(
        bus_tx,
        &TuiMessage::ProjectionArtifactReadResult {
            request_id,
            outcome,
        },
        cancellation,
    )
    .await?;
    Ok(())
}

async fn event_matches_filters(
    event: &EventEnvelope<CoreEvent>,
    filters: &Arc<RwLock<Vec<crate::core::event_log::EventFilter>>>,
) -> bool {
    let filters = filters.read().await;
    filters
        .iter()
        .any(|filter| event_matches_raw_filter(event, filter))
}

fn convert_core_event_to_tui(event: crate::protocol::core::CoreEvent) -> Option<TuiMessage> {
    use crate::protocol::core::CoreEvent;
    match event {
        // Projection-private events are delivered only by the owned
        // per-subscription receiver forwarder. They never enter the raw
        // daemon-wide compatibility broadcast.
        CoreEvent::ProjectionStreamEvent { .. } => None,
        CoreEvent::TurnTextDelta { delta, .. } => Some(TuiMessage::TextDelta { delta }),
        CoreEvent::ToolStarted {
            tool_name,
            tool_id,
            arguments,
            ..
        } => Some(TuiMessage::ToolCallStarted {
            tool_name,
            tool_id,
            arguments,
        }),
        CoreEvent::ToolCompleted {
            tool_id,
            output,
            success,
            ..
        } => Some(TuiMessage::ToolResult {
            tool_id,
            output,
            success,
        }),
        CoreEvent::PermissionPending { id, tool, path, .. } => {
            Some(TuiMessage::PermissionPending { id, tool, path })
        }
        CoreEvent::QuestionPending { id, questions, .. } => Some(TuiMessage::QuestionPending {
            id,
            questions: serde_json::from_value(questions).ok()?,
        }),
        CoreEvent::TurnCompleted { stop_reason, .. } => {
            Some(TuiMessage::SessionEnded { stop_reason })
        }
        CoreEvent::TurnFailed { message, .. } => Some(TuiMessage::Error { message }),
        _ => None,
    }
}

pub async fn handle_core_ws(
    ws: WebSocketUpgrade,
    State(state): State<crate::server::state::ServerState>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    auth: WebSocketAuth,
) -> impl axum::response::IntoResponse {
    let provisional_id = format!("core-ws-pending-{}", uuid::Uuid::new_v4());
    let principal = match validate_ws_auth(&auth, &state.config, &state.pool, &provisional_id).await
    {
        Ok(principal) => principal,
        Err(res) => return res.into_response(),
    };

    limit_ws(ws).on_upgrade(move |socket| async move {
        upgrade_core_ws(socket, state, addr, principal).await;
    })
}

async fn upgrade_core_ws(
    mut socket: WebSocket,
    state: crate::server::state::ServerState,
    addr: std::net::SocketAddr,
    principal_template: codegg_core::transport_auth::AuthenticatedPrincipal,
) {
    let Some(daemon) = state.daemon else {
        tracing::warn!("[{}] No CoreDaemon available for /core WebSocket", addr);
        let _ = socket.close().await;
        return;
    };

    let (ws_tx, mut ws_rx) = socket.split();

    let test_config = state.transport_test_config.clone().unwrap_or_default();
    let queue_capacity = test_config
        .outbound_queue_capacity
        .unwrap_or(WS_OUTBOUND_QUEUE_CAPACITY);
    let (out_tx, mut out_rx) = mpsc::channel::<OutboundMessage>(queue_capacity);
    let (projection_tx, mut projection_rx) = mpsc::channel::<OutboundMessage>(queue_capacity);
    let (raw_tx, mut raw_rx) = mpsc::channel::<OutboundMessage>(queue_capacity);
    let writer_gate = test_config.writer_gate.clone();
    let raw_source_cancel = test_config.raw_source_cancel.clone();
    let transport_observer = test_config.observer.clone();
    let gate_before_recv = test_config.gate_before_recv;
    if let Some(observer) = &transport_observer {
        *observer.outbound_sender.lock().await = Some(out_tx.clone());
        observer.record_queue_capacity(queue_capacity);
    }
    let connection_id = format!("core-ws-{}", uuid::Uuid::new_v4());
    let bound_principal = principal_template.for_connection(connection_id.clone());
    daemon.clients.register_with_principal(
        connection_id.clone(),
        "core-websocket".to_string(),
        None,
        bound_principal,
    );
    let projection = Arc::new(tokio::sync::Mutex::new(
        ProjectionConnectionState::new_with_lifecycle_seam(
            connection_id.clone(),
            state.projection_lifecycle_seam.clone(),
        ),
    ));
    let connection_cancel = CancellationToken::new();
    let connection_cancel_for_writer = connection_cancel.clone();
    let projection_for_writer = Arc::clone(&projection);
    let filters: Arc<RwLock<Vec<crate::core::event_log::EventFilter>>> =
        Arc::new(RwLock::new(Vec::new()));
    let transport_observer_for_writer = transport_observer.clone();

    let send_task = tokio::spawn(async move {
        let mut ws_tx = ws_tx;
        loop {
            if gate_before_recv {
                if let Some(gate) = writer_gate.as_ref() {
                    gate.wait_pre_recv(
                        &connection_cancel_for_writer,
                        transport_observer_for_writer.as_ref(),
                    )
                    .await;
                }
            }
            tokio::select! {
                biased;
                _ = connection_cancel_for_writer.cancelled() => break,
                outbound = out_rx.recv() => {
                    let Some(outbound) = outbound else { break };
                    if let Some(gate) = writer_gate.as_ref() {
                        gate.wait(&connection_cancel_for_writer, transport_observer_for_writer.as_ref()).await;
                    }
                    let result =
                        deliver_core_outbound(
                            &mut ws_tx,
                            outbound,
                            &projection_for_writer,
                            &connection_cancel_for_writer,
                        )
                        .await;
                    if result.is_err() { break; }
                }
                outbound = projection_rx.recv() => {
                    let Some(outbound) = outbound else { break };
                    if let Some(gate) = writer_gate.as_ref() {
                        gate.wait(&connection_cancel_for_writer, transport_observer_for_writer.as_ref()).await;
                    }
                    let result =
                        deliver_core_outbound(
                            &mut ws_tx,
                            outbound,
                            &projection_for_writer,
                            &connection_cancel_for_writer,
                        )
                        .await;
                    if result.is_err() { break; }
                }
                outbound = raw_rx.recv() => {
                    let Some(outbound) = outbound else { break };
                    if let Some(gate) = writer_gate.as_ref() {
                        gate.wait(&connection_cancel_for_writer, transport_observer_for_writer.as_ref()).await;
                    }
                    let result =
                        deliver_core_outbound(
                            &mut ws_tx,
                            outbound,
                            &projection_for_writer,
                            &connection_cancel_for_writer,
                        )
                        .await;
                    if result.is_err() { break; }
                }
            }
        }
        connection_cancel_for_writer.cancel();
    });

    let mut event_rx = daemon.subscribe();
    let raw_tx_events = raw_tx.clone();
    let filters_for_events = Arc::clone(&filters);
    let projection_for_events = Arc::clone(&projection);
    let raw_source_cancel_for_task = raw_source_cancel.clone();
    let raw_event_task = tokio::spawn(async move {
        loop {
            let event = tokio::select! {
                biased;
                _ = async {
                    if let Some(cancel) = raw_source_cancel_for_task.as_ref() {
                        cancel.cancelled().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => break,
                event = event_rx.recv() => match event {
                    Ok(event) => event,
                    Err(_) => break,
                },
            };
            if matches!(
                event.payload,
                crate::protocol::core::CoreEvent::ProjectionStreamEvent { .. }
            ) {
                continue;
            }
            if projection_for_events.lock().await.mode()
                == ProjectionConnectionMode::ProjectionPrimary
                || !event_matches_filters(&event, &filters_for_events).await
            {
                continue;
            }
            let frame = CoreFrame::Event(event);
            if let Ok(json) = serde_json::to_string(&frame) {
                if !queue_message(&raw_tx_events, WsMessage::Text(json.into())) {
                    break;
                }
            }
        }
    });

    let projection_for_recv = Arc::clone(&projection);
    let lifecycle_seam_for_recv = projection.lock().await.lifecycle_seam();
    let out_tx_for_recv = out_tx.clone();
    let projection_tx_for_recv = projection_tx.clone();
    let daemon_for_recv = Arc::clone(&daemon);
    let connection_id_for_recv = connection_id.clone();
    let filters_for_recv = Arc::clone(&filters);
    let connection_cancel_for_recv = connection_cancel.clone();
    let transport_observer_for_recv = transport_observer.clone();
    let recv_task = tokio::spawn(async move {
        while let Some(msg) = ws_rx.next().await {
            let msg = match msg {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!("[{}] CoreFrame WebSocket error: {}", addr, e);
                    break;
                }
            };

            match msg {
                axum::extract::ws::Message::Text(text) => {
                    match serde_json::from_str::<CoreFrame>(&text) {
                        Ok(frame) => {
                            let frames = handle_core_frame(
                                frame,
                                &daemon_for_recv,
                                &projection_for_recv,
                                &connection_id_for_recv,
                                &out_tx_for_recv,
                                &projection_tx_for_recv,
                                &connection_cancel_for_recv,
                                &filters_for_recv,
                            )
                            .await;
                            let mut delivery_failed = false;
                            for frame in frames {
                                let projection_id = match &frame {
                                    CoreFrame::Response { response, .. } => {
                                        projection_response_id(response)
                                    }
                                    _ => None,
                                };
                                let delivery = if projection_id.is_some() {
                                    staged_critical_send_observed(
                                        &out_tx_for_recv,
                                        &frame,
                                        &connection_cancel_for_recv,
                                        &lifecycle_seam_for_recv,
                                        transport_observer_for_recv.as_ref(),
                                    )
                                    .await
                                } else {
                                    critical_send_observed(
                                        &out_tx_for_recv,
                                        &frame,
                                        &connection_cancel_for_recv,
                                        transport_observer_for_recv.as_ref(),
                                    )
                                    .await
                                };
                                if delivery.is_err() {
                                    if let Some(subscription_id) = projection_id {
                                        rollback_core_projection_subscription(
                                            &daemon_for_recv,
                                            &projection_for_recv,
                                            &subscription_id,
                                            &connection_id_for_recv,
                                        )
                                        .await;
                                    }
                                    delivery_failed = true;
                                    break;
                                }
                                if let Some(subscription_id) = projection_id {
                                    if lifecycle_seam_for_recv
                                        .checkpoint(
                                            ProjectionLifecycleBoundary::BeforeActivation,
                                            &connection_cancel_for_recv,
                                        )
                                        .await
                                        .is_err()
                                    {
                                        rollback_core_projection_subscription(
                                            &daemon_for_recv,
                                            &projection_for_recv,
                                            &subscription_id,
                                            &connection_id_for_recv,
                                        )
                                        .await;
                                        delivery_failed = true;
                                        break;
                                    }
                                    if activate_after_critical_delivery(
                                        &projection_for_recv,
                                        &subscription_id,
                                    )
                                    .await
                                    .is_err()
                                    {
                                        rollback_core_projection_subscription(
                                            &daemon_for_recv,
                                            &projection_for_recv,
                                            &subscription_id,
                                            &connection_id_for_recv,
                                        )
                                        .await;
                                        delivery_failed = true;
                                        break;
                                    }
                                }
                            }
                            if delivery_failed {
                                break;
                            }
                        }
                        Err(e) => {
                            tracing::warn!("[{}] Failed to parse CoreFrame: {}", addr, e);
                        }
                    }
                }
                axum::extract::ws::Message::Close(_) => break,
                _ => {}
            }
        }
    });

    let (probe_for_tasks, per_connection_probe) = resolve_connection_probe(
        state.probe_factory.as_ref(),
        state.connection_task_probe.as_ref(),
        &connection_id,
    );
    if let Some(probe) = probe_for_tasks.as_ref() {
        projection
            .lock()
            .await
            .set_forwarder_join_counter(Arc::clone(&probe.projection_forwarders_joined));
    }
    let mut connection_tasks = if let Some(probe) = probe_for_tasks {
        ConnectionTaskSet::with_probe(send_task, recv_task, raw_event_task, probe)
    } else {
        ConnectionTaskSet::new(send_task, recv_task, raw_event_task)
    };
    connection_tasks
        .join_after_first_exit(&connection_cancel, &connection_id)
        .await;

    if let Some(probe) = &state.connection_task_probe {
        probe
            .cleanup_calls
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    if let Some(probe) = &per_connection_probe {
        probe
            .cleanup_calls
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    let subscription_ids: Vec<_> = projection
        .lock()
        .await
        .subscriptions()
        .map(|subscription| subscription.subscription_id.clone())
        .collect();
    cleanup_projection_connection_state(&projection).await;
    for subscription_id in subscription_ids {
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("core-ws-projection-disconnect-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe { subscription_id },
                ),
                &connection_id,
            )
            .await;
    }
    daemon.clients.unregister(&connection_id);
    // Disconnect expires the connection's contributions.
    daemon.note_client_disconnected(&connection_id);

    info!("[{}] CoreFrame WebSocket connection closed", addr);
}

fn core_request_requires_projection_capabilities(request: &CoreRequest) -> bool {
    matches!(
        request,
        CoreRequest::CommandExecute { request }
            if matches!(request.command_id.as_str(), "observe" | "stop_observing")
    ) || matches!(
        request,
        CoreRequest::ProjectionSubscribe { .. }
            | CoreRequest::ProjectionResume { .. }
            | CoreRequest::ProjectionAck { .. }
            | CoreRequest::ProjectionUnsubscribe { .. }
            | CoreRequest::ProjectionSnapshotGet { .. }
            | CoreRequest::ProjectionArtifactRead { .. }
            | CoreRequest::ProjectionArtifactList { .. }
    )
}

fn core_projection_unsubscribe_request_id(
    request: &CoreRequest,
) -> Option<crate::protocol::projection::replay::ProjectionSubscriptionId> {
    match request {
        CoreRequest::ProjectionUnsubscribe { subscription_id } => Some(subscription_id.clone()),
        CoreRequest::CommandExecute { request } if request.command_id == "stop_observing" => {
            let id = request.argument.trim_start().split_whitespace().next()?;
            Some(crate::protocol::projection::replay::ProjectionSubscriptionId::new(id))
        }
        _ => None,
    }
}

fn core_projection_unsubscribed_response_id(
    response: &crate::protocol::core::CoreResponse,
) -> Option<crate::protocol::projection::replay::ProjectionSubscriptionId> {
    use crate::protocol::core::CoreResponse;
    match response {
        CoreResponse::ProjectionUnsubscribed { subscription_id } => Some(subscription_id.clone()),
        CoreResponse::CommandExecute { result }
            if result.command_id == "stop_observing"
                && result.status == crate::protocol::core::CommandOutcomeStatusDto::Completed =>
        {
            let nested = serde_json::from_value::<CoreResponse>(result.response.clone()?).ok()?;
            match nested {
                CoreResponse::ProjectionUnsubscribed { subscription_id } => Some(subscription_id),
                _ => None,
            }
        }
        _ => None,
    }
}

async fn cleanup_core_projection_unsubscribe_response(
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    requested_id: Option<&crate::protocol::projection::replay::ProjectionSubscriptionId>,
    response: &crate::protocol::core::CoreResponse,
) -> bool {
    let (Some(requested_id), Some(acknowledged_id)) = (
        requested_id,
        core_projection_unsubscribed_response_id(response),
    ) else {
        return false;
    };
    if requested_id != &acknowledged_id {
        return false;
    }
    stop_owned_projection_subscription(projection, requested_id).await
}

fn core_request_allowed_in_projection_mode(
    request: &CoreRequest,
    mode: ProjectionConnectionMode,
) -> bool {
    !core_request_requires_projection_capabilities(request)
        || mode == ProjectionConnectionMode::ProjectionPrimary
}

fn is_core_projection_subscription_response(
    response: &crate::protocol::core::CoreResponse,
) -> bool {
    matches!(
        response,
        crate::protocol::core::CoreResponse::ProjectionSubscribed { .. }
            | crate::protocol::core::CoreResponse::ProjectionReplay {
                subscription_id: Some(_),
                ..
            }
    )
}

fn core_projection_handoff_response(
    response: &crate::protocol::core::CoreResponse,
) -> Option<crate::protocol::core::CoreResponse> {
    let handoff = match response {
        crate::protocol::core::CoreResponse::CommandExecute { result }
            if result.command_id == "observe"
                && result.status == crate::protocol::core::CommandOutcomeStatusDto::Completed =>
        {
            serde_json::from_value::<crate::protocol::core::CoreResponse>(result.response.clone()?)
                .ok()?
        }
        _ => response.clone(),
    };
    is_core_projection_subscription_response(&handoff).then_some(handoff)
}

async fn handle_core_frame(
    frame: CoreFrame,
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    client_id: &str,
    out_tx: &WsSender,
    projection_tx: &WsSender,
    connection_cancellation: &CancellationToken,
    filters: &Arc<RwLock<Vec<crate::core::event_log::EventFilter>>>,
) -> Vec<CoreFrame> {
    let mut responses = Vec::new();
    match frame {
        CoreFrame::Request(envelope) => {
            let request_id = envelope.request_id.clone();
            if envelope.payload.is_secret_bearing() {
                responses.push(CoreFrame::Response {
                    request_id,
                    response: Box::new(crate::protocol::core::CoreResponse::Error {
                        code: "secret_operation_remote_denied".to_string(),
                        message: "Secret-bearing provider connection creation is available only through local authenticated IPC".to_string(),
                    }),
                });
                return responses;
            }
            // The daemon-owned scratch tree is local-owner state. A
            // remote client is authenticated to the server, not to this
            // machine's owner, so it never reaches these operations.
            if envelope.payload.is_local_only() {
                responses.push(CoreFrame::Response {
                    request_id,
                    response: Box::new(crate::protocol::core::CoreResponse::Error {
                        code: "local_operation_remote_denied".to_string(),
                        message: "This operation is available only through the local daemon socket"
                            .to_string(),
                    }),
                });
                return responses;
            }
            // One lock acquisition covers the scope check, artifact-read
            // claim, and mode read so they are evaluated atomically.
            let (projection_scope_owned, artifact_read_started, projection_mode) = {
                let mut projection_state = projection.lock().await;
                let scope_owned = match &envelope.payload {
                    crate::protocol::core::CoreRequest::ProjectionArtifactRead {
                        project_id,
                        ..
                    }
                    | crate::protocol::core::CoreRequest::ProjectionArtifactList { project_id } => {
                        Some(projection_state.owns_project(project_id))
                    }
                    _ => None,
                };
                let artifact_started = if scope_owned == Some(true) {
                    projection_state.try_begin_artifact_read()
                } else {
                    false
                };
                (scope_owned, artifact_started, projection_state.mode())
            };
            if !core_request_allowed_in_projection_mode(&envelope.payload, projection_mode) {
                if artifact_read_started {
                    projection.lock().await.end_artifact_read();
                }
                responses.push(CoreFrame::Response {
                    request_id,
                    response: Box::new(crate::protocol::core::CoreResponse::Error {
                        code: "projection_capabilities_required".into(),
                        message:
                            "send a projection-capable ClientHello before projection operations"
                                .into(),
                    }),
                });
                return responses;
            }
            if projection_scope_owned == Some(true) && !artifact_read_started {
                responses.push(CoreFrame::Response {
                    request_id,
                    response: Box::new(crate::protocol::core::CoreResponse::Error {
                        code: "projection_artifact_read_limit".into(),
                        message: "projection artifact read limit exceeded".into(),
                    }),
                });
                return responses;
            }
            if projection_scope_owned == Some(false) {
                responses.push(CoreFrame::Response {
                    request_id,
                    response: Box::new(crate::protocol::core::CoreResponse::Error {
                        code: "projection_scope_not_owned".into(),
                        message: "projection artifact scope is not owned by this connection".into(),
                    }),
                });
                return responses;
            }
            let unsubscribe_request_id = core_projection_unsubscribe_request_id(&envelope.payload);
            match daemon.handle_request_for_client(envelope, client_id).await {
                Ok(response) => {
                    let _ = cleanup_core_projection_unsubscribe_response(
                        projection,
                        unsubscribe_request_id.as_ref(),
                        &response,
                    )
                    .await;
                    if let crate::protocol::core::CoreResponse::ProjectionResyncRequired {
                        subscription_id: Some(subscription_id),
                        ..
                    } = &response
                    {
                        cleanup_core_projection_subscription(
                            daemon,
                            projection,
                            subscription_id,
                            client_id,
                        )
                        .await;
                    }
                    let projection_handoff = core_projection_handoff_response(&response);
                    if projection_handoff.is_some() {
                        let lifecycle_seam = projection.lock().await.lifecycle_seam();
                        if lifecycle_seam
                            .checkpoint(
                                ProjectionLifecycleBoundary::AfterDaemonSubscriptionCreation,
                                connection_cancellation,
                            )
                            .await
                            .is_err()
                        {
                            if let Some(subscription_id) = projection_response_id(&response) {
                                cleanup_core_projection_subscription(
                                    daemon,
                                    projection,
                                    &subscription_id,
                                    client_id,
                                )
                                .await;
                            }
                            responses.push(CoreFrame::Response {
                                request_id,
                                response: Box::new(crate::protocol::core::CoreResponse::Error {
                                    code: "projection_lifecycle_checkpoint_failed".into(),
                                    message: "projection subscription setup was cancelled".into(),
                                }),
                            });
                            return responses;
                        }
                    }
                    if let Some(projection_response) = projection_handoff.as_ref() {
                        if !install_core_projection_response(
                            daemon,
                            projection,
                            projection_response,
                            out_tx,
                            projection_tx,
                            connection_cancellation,
                            client_id,
                        )
                        .await
                        {
                            responses.push(CoreFrame::Response {
                                request_id,
                                response: Box::new(crate::protocol::core::CoreResponse::Error {
                                    code: "projection_receiver_install_failed".into(),
                                    message: "projection live receiver could not be installed"
                                        .into(),
                                }),
                            });
                            return responses;
                        }
                    }
                    responses.push(CoreFrame::Response {
                        request_id,
                        response: Box::new(response),
                    });
                }
                Err(e) => {
                    responses.push(CoreFrame::Error {
                        request_id: Some(request_id),
                        code: "handler_error".to_string(),
                        message: e.to_string(),
                    });
                }
            }
            if artifact_read_started {
                projection.lock().await.end_artifact_read();
            }
        }
        CoreFrame::ClientHello(hello) => {
            let projection_supported = hello.capabilities.session_projection;
            projection.lock().await.set_mode(
                if projection_supported {
                    ProjectionConnectionMode::ProjectionPrimary
                } else {
                    ProjectionConnectionMode::RawCompatibility
                },
                projection_supported.then_some(1),
            );
            if !projection_supported {
                let subscription_ids: Vec<_> = projection
                    .lock()
                    .await
                    .subscriptions()
                    .map(|subscription| subscription.subscription_id.clone())
                    .collect();
                cleanup_projection_connection_state(projection).await;
                for subscription_id in subscription_ids {
                    let _ = daemon
                        .handle_request_for_client(
                            crate::core::new_request(
                                format!("core-ws-projection-downgrade-{}", uuid::Uuid::new_v4()),
                                CoreRequest::ProjectionUnsubscribe { subscription_id },
                            ),
                            client_id,
                        )
                        .await;
                }
            }
            responses.push(CoreFrame::ServerHello(ServerHello {
                daemon_id: daemon.daemon_id.clone(),
                protocol_version: crate::protocol::core::PROTOCOL_VERSION,
                server_capabilities: ServerCapabilities {
                    event_replay: true,
                    session_management: true,
                    permission_routing: true,
                    workspace_registration: true,
                    workspace_snapshots: true,
                    durable_jobs: true,
                    durable_schedules: true,
                    identity_aware_context: true,
                    project_catalog: true,
                    session_projection: true,
                },
                client_id: client_id.to_string(),
            }));
        }
        CoreFrame::Subscribe {
            session_id,
            from_event_seq,
            ..
        } => {
            let filter = crate::core::event_log::EventFilter {
                session_id: session_id.clone(),
                client_id: None,
                include_global: true,
            };
            filters.write().await.push(filter.clone());
            let from = from_event_seq.unwrap_or(1);
            let events = daemon.replay_from(from, &filter).await;
            for event in events
                .into_iter()
                .filter(|event| crate::core::event_log::event_matches_raw_filter(&filter, event))
            {
                if !matches!(
                    event.payload,
                    crate::protocol::core::CoreEvent::ProjectionStreamEvent { .. }
                ) {
                    responses.push(CoreFrame::Event(event));
                }
            }
        }
        CoreFrame::Ping => {
            responses.push(CoreFrame::Pong);
        }
        _ => {}
    }
    responses
}

fn projection_response_id(
    response: &crate::protocol::core::CoreResponse,
) -> Option<crate::protocol::projection::replay::ProjectionSubscriptionId> {
    match core_projection_handoff_response(response)? {
        crate::protocol::core::CoreResponse::ProjectionSubscribed {
            subscription_id, ..
        }
        | crate::protocol::core::CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            ..
        } => Some(subscription_id),
        _ => None,
    }
}

async fn cleanup_core_projection_subscription(
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    subscription_id: &crate::protocol::projection::replay::ProjectionSubscriptionId,
    client_id: &str,
) {
    stop_owned_projection_subscription(projection, subscription_id).await;
    let _ = daemon
        .handle_request_for_client(
            crate::core::new_request(
                format!("core-ws-projection-resync-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionUnsubscribe {
                    subscription_id: subscription_id.clone(),
                },
            ),
            client_id,
        )
        .await;
}

async fn rollback_core_projection_subscription(
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    subscription_id: &crate::protocol::projection::replay::ProjectionSubscriptionId,
    client_id: &str,
) {
    cleanup_core_projection_subscription(daemon, projection, subscription_id, client_id).await;
}

async fn install_core_projection_response(
    daemon: &Arc<crate::core::daemon::CoreDaemon>,
    projection: &Arc<tokio::sync::Mutex<ProjectionConnectionState>>,
    response: &crate::protocol::core::CoreResponse,
    control_tx: &WsSender,
    projection_tx: &WsSender,
    connection_cancellation: &CancellationToken,
    client_id: &str,
) -> bool {
    let (subscription_id, descriptor, cursor, retention_floor_seq) = match response {
        crate::protocol::core::CoreResponse::ProjectionSubscribed {
            subscription_id,
            descriptor,
            cursor,
            retention_floor_seq,
            ..
        } => (
            subscription_id.clone(),
            descriptor.clone(),
            cursor.clone(),
            *retention_floor_seq,
        ),
        crate::protocol::core::CoreResponse::ProjectionReplay {
            subscription_id: Some(subscription_id),
            batch,
        } => (
            subscription_id.clone(),
            batch.descriptor.clone(),
            batch.next_cursor.clone().unwrap_or(
                crate::protocol::projection::replay::ProjectionCursor {
                    stream_id: batch.descriptor.stream_id.clone(),
                    event_seq: batch.current_high_water,
                    projection_version: batch.descriptor.projection_version,
                },
            ),
            batch.descriptor.retention_floor_seq,
        ),
        _ => return false,
    };
    if projection.lock().await.owns(&subscription_id) {
        return true;
    }
    let Some(seam) = daemon.projection_seam.as_ref() else {
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("core-ws-projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: subscription_id.clone(),
                    },
                ),
                client_id,
            )
            .await;
        return false;
    };
    let Some(mut rx) = seam
        .service()
        .take_subscription_receiver(&subscription_id)
        .await
    else {
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("core-ws-projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: subscription_id.clone(),
                    },
                ),
                client_id,
            )
            .await;
        return false;
    };
    let mut state = projection.lock().await;
    let owned = OwnedProjectionSubscription::new(
        subscription_id.clone(),
        descriptor.clone(),
        cursor,
        retention_floor_seq,
        state.reconnect_generation(),
    );
    let ready = owned.ready.clone();
    let cancellation = owned.cancellation.clone();
    if state.insert_subscription(owned).is_err() {
        drop(state);
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!("core-ws-projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: subscription_id.clone(),
                    },
                ),
                client_id,
            )
            .await;
        return false;
    }
    let output = projection_tx.clone();
    let control_output = control_tx.clone();
    let projection_for_task = Arc::clone(projection);
    let sub_id = subscription_id.clone();
    let stream_id = descriptor.stream_id.clone();
    let lag_descriptor = descriptor.clone();
    let task_connection_cancellation = connection_cancellation.clone();
    let handle = tokio::spawn(async move {
        tokio::select! {
            _ = cancellation.cancelled() => return,
            _ = ready.notified() => {}
        }
        loop {
            let envelope = tokio::select! {
                _ = cancellation.cancelled() => break,
                envelope = rx.recv() => envelope,
            };
            let Some(envelope) = envelope else { break };
            let event_seq = envelope.event_seq;
            let projection_version = envelope.protocol_version;
            let event = CoreEvent::ProjectionStreamEvent {
                subscription_id: sub_id.clone(),
                stream_id: stream_id.clone(),
                envelope,
            };
            let frame = CoreFrame::Event(EventEnvelope {
                protocol_version: crate::protocol::core::PROTOCOL_VERSION,
                event_seq: 0,
                timestamp_ms: chrono::Utc::now().timestamp_millis(),
                session_id: None,
                turn_id: None,
                payload: event,
            });
            let Ok(json) = serde_json::to_string(&frame) else {
                break;
            };
            if !queue_message(&output, WsMessage::Text(json.into())) {
                if let Some(subscription) =
                    projection_for_task.lock().await.subscription_mut(&sub_id)
                {
                    subscription.mark_resync_required();
                }
                let resync = CoreFrame::Response {
                    request_id: format!("projection-lag-{}", uuid::Uuid::new_v4()),
                    response: Box::new(crate::protocol::core::CoreResponse::ProjectionResyncRequired {
                        subscription_id: Some(sub_id.clone()),
                        reason: crate::protocol::projection::replay::ProjectionResyncReason::SubscriberLagged,
                        descriptor: Some(lag_descriptor.clone()),
                        requested_cursor: None,
                        snapshot: None,
                    }),
                };
                let _ =
                    critical_send(&control_output, &resync, &task_connection_cancellation).await;
                break;
            }
            if let Some(subscription) = projection_for_task.lock().await.subscription_mut(&sub_id) {
                subscription.latest_cursor =
                    crate::protocol::projection::replay::ProjectionCursor {
                        stream_id: stream_id.clone(),
                        event_seq,
                        projection_version,
                    };
            }
        }
    });
    if let Some(subscription) = state.subscription_mut(&subscription_id) {
        subscription.forwarder = Some(handle);
    }
    let lifecycle_seam = state.lifecycle_seam();
    drop(state);
    if lifecycle_seam
        .checkpoint(
            ProjectionLifecycleBoundary::AfterReceiverInstallation,
            connection_cancellation,
        )
        .await
        .is_err()
    {
        stop_owned_projection_subscription(projection, &subscription_id).await;
        let _ = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    format!(
                        "core-ws-projection-install-rollback-{}",
                        uuid::Uuid::new_v4()
                    ),
                    CoreRequest::ProjectionUnsubscribe { subscription_id },
                ),
                client_id,
            )
            .await;
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::ser::Error as _;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    #[derive(Default)]
    struct RecordingSink {
        messages: Vec<WsMessage>,
    }

    impl futures_util::Sink<WsMessage> for RecordingSink {
        type Error = std::convert::Infallible;

        fn poll_ready(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, item: WsMessage) -> Result<(), Self::Error> {
            self.get_mut().messages.push(item);
            Ok(())
        }

        fn poll_flush(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    fn test_session_state() -> Arc<tokio::sync::Mutex<TuiSessionState>> {
        Arc::new(tokio::sync::Mutex::new(TuiSessionState::new(
            "test-client".to_string(),
            Arc::new(tokio::sync::Mutex::new(ProjectionConnectionState::new(
                "test-client".to_string(),
            ))),
        )))
    }

    fn projection_command_request(command_id: &str, argument: &str) -> CoreRequest {
        CoreRequest::CommandExecute {
            request: crate::protocol::core::CommandExecuteRequestDto {
                scope: crate::protocol::core::CommandCatalogScopeDto {
                    project_id: "project-1".into(),
                    workspace_id: "workspace-1".into(),
                    session_id: Some("session-1".into()),
                },
                command_id: command_id.into(),
                form: String::new(),
                argument: argument.into(),
                catalog_version: 1,
            },
        }
    }

    fn observe_core_request() -> CoreRequest {
        projection_command_request("observe", "session-1")
    }

    fn stop_observing_core_request(subscription_id: &str) -> CoreRequest {
        projection_command_request("stop_observing", subscription_id)
    }

    fn owned_subscription_for_test(id: &str) -> OwnedProjectionSubscription {
        use crate::protocol::projection::replay::ProjectionSubscriptionId;
        let descriptor = session_descriptor();
        let owned_id = ProjectionSubscriptionId::new(id);
        let cursor = crate::protocol::projection::replay::ProjectionCursor {
            stream_id: descriptor.stream_id.clone(),
            event_seq: 0,
            projection_version: descriptor.projection_version,
        };
        OwnedProjectionSubscription::new(owned_id, descriptor, cursor, 0, 0)
    }

    fn projection_subscribed_response() -> crate::protocol::core::CoreResponse {
        use crate::protocol::projection::replay::{
            ProjectionCursor, ProjectionSnapshotBundle, ProjectionStreamDescriptor,
            ProjectionStreamId, ProjectionStreamKind, ProjectionSubscriptionId,
        };
        let stream_id = ProjectionStreamId::new("observe-stream").expect("valid stream id");
        let descriptor = ProjectionStreamDescriptor {
            stream_id: stream_id.clone(),
            kind: ProjectionStreamKind::Session,
            project_id: "project-1".into(),
            workspace_id: Some("workspace-1".into()),
            session_id: Some("session-1".into()),
            projection_version: 1,
            retention_floor_seq: 0,
            high_water_seq: 0,
            latest_checkpoint_seq: None,
        };
        crate::protocol::core::CoreResponse::ProjectionSubscribed {
            subscription_id: ProjectionSubscriptionId::new("observe-subscription"),
            descriptor,
            snapshot: ProjectionSnapshotBundle::BoundedSessionList {
                sessions: Vec::new(),
                truncated: false,
            },
            cursor: ProjectionCursor {
                stream_id,
                event_seq: 0,
                projection_version: 1,
            },
            retention_floor_seq: 0,
        }
    }

    fn command_execute_response(
        command_id: &str,
        status: crate::protocol::core::CommandOutcomeStatusDto,
        response: Option<crate::protocol::core::CoreResponse>,
    ) -> crate::protocol::core::CoreResponse {
        crate::protocol::core::CoreResponse::CommandExecute {
            result: crate::protocol::core::CommandExecuteResultDto {
                run_id: "run-1".into(),
                command_id: command_id.into(),
                status,
                summary: "test result".into(),
                lines: Vec::new(),
                report: None,
                started_at_ms: 0,
                completed_at_ms: 1,
                response: response.map(|response| {
                    serde_json::to_value(response).expect("serialize nested response")
                }),
            },
        }
    }

    #[test]
    fn completed_observe_subscription_response_enters_projection_handoff() {
        use crate::protocol::core::CommandOutcomeStatusDto;
        use crate::protocol::projection::replay::ProjectionSubscriptionId;

        let inner = projection_subscribed_response();
        let response =
            command_execute_response("observe", CommandOutcomeStatusDto::Completed, Some(inner));
        assert_eq!(
            projection_response_id(&response),
            Some(ProjectionSubscriptionId::new("observe-subscription")),
        );
        assert!(core_projection_handoff_response(&response).is_some());

        let refused = command_execute_response(
            "observe",
            CommandOutcomeStatusDto::Refused,
            Some(projection_subscribed_response()),
        );
        assert!(core_projection_handoff_response(&refused).is_none());
        let unrelated = command_execute_response(
            "status",
            CommandOutcomeStatusDto::Completed,
            Some(projection_subscribed_response()),
        );
        assert!(core_projection_handoff_response(&unrelated).is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn successful_core_unsubscribe_joins_only_the_matching_forwarder() {
        use crate::protocol::core::CommandOutcomeStatusDto;
        use crate::protocol::projection::replay::ProjectionSubscriptionId;

        let projection = Arc::new(Mutex::new(ProjectionConnectionState::new("ws-test")));
        let keep_id = ProjectionSubscriptionId::new("ws-keep");
        let direct_id = ProjectionSubscriptionId::new("ws-direct");
        let mut direct = owned_subscription_for_test(direct_id.as_str());
        let cancellation = direct.cancellation.clone();
        let (forward_tx, mut forward_rx) = mpsc::channel::<()>(64);
        let forwarder_cancellation = cancellation.clone();
        direct.forwarder = Some(tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = forwarder_cancellation.cancelled() => break,
                    _ = tokio::time::sleep(std::time::Duration::from_millis(1)) => {
                        if forward_tx.try_send(()).is_err() {
                            break;
                        }
                    }
                }
            }
        }));
        {
            let mut state = projection.lock().await;
            state.insert_subscription(direct).unwrap();
            state
                .insert_subscription(owned_subscription_for_test(keep_id.as_str()))
                .unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        while forward_rx.try_recv().is_ok() {}

        let request = CoreRequest::ProjectionUnsubscribe {
            subscription_id: direct_id.clone(),
        };
        let requested_id = core_projection_unsubscribe_request_id(&request);
        let foreign_ack = crate::protocol::core::CoreResponse::ProjectionUnsubscribed {
            subscription_id: keep_id.clone(),
        };
        assert!(
            !cleanup_core_projection_unsubscribe_response(
                &projection,
                requested_id.as_ref(),
                &foreign_ack,
            )
            .await
        );
        assert!(!cancellation.is_cancelled());

        let direct_ack = crate::protocol::core::CoreResponse::ProjectionUnsubscribed {
            subscription_id: direct_id.clone(),
        };
        assert!(
            cleanup_core_projection_unsubscribe_response(
                &projection,
                requested_id.as_ref(),
                &direct_ack,
            )
            .await
        );
        assert!(cancellation.is_cancelled());
        assert!(
            matches!(
                tokio::time::timeout(std::time::Duration::from_millis(50), forward_rx.recv()).await,
                Ok(None)
            ),
            "the removed forwarder must not emit after unsubscribe"
        );
        assert!(!projection.lock().await.owns(&direct_id));
        assert!(projection.lock().await.owns(&keep_id));

        for cycle in 0..40 {
            let id = ProjectionSubscriptionId::new(format!("ws-cycle-{cycle}"));
            projection
                .lock()
                .await
                .insert_subscription(owned_subscription_for_test(id.as_str()))
                .expect("freed connection slot should accept another subscription");
            let (request, response) = if cycle % 2 == 0 {
                (
                    CoreRequest::ProjectionUnsubscribe {
                        subscription_id: id.clone(),
                    },
                    crate::protocol::core::CoreResponse::ProjectionUnsubscribed {
                        subscription_id: id.clone(),
                    },
                )
            } else {
                (
                    stop_observing_core_request(id.as_str()),
                    command_execute_response(
                        "stop_observing",
                        CommandOutcomeStatusDto::Completed,
                        Some(
                            crate::protocol::core::CoreResponse::ProjectionUnsubscribed {
                                subscription_id: id.clone(),
                            },
                        ),
                    ),
                )
            };
            let requested_id = core_projection_unsubscribe_request_id(&request);
            assert_eq!(requested_id.as_ref(), Some(&id));
            assert!(
                cleanup_core_projection_unsubscribe_response(
                    &projection,
                    requested_id.as_ref(),
                    &response,
                )
                .await
            );
            let state = projection.lock().await;
            assert!(!state.owns(&id));
            assert_eq!(state.subscriptions().count(), 1, "unrelated owner remains");
        }

        let refused_id = ProjectionSubscriptionId::new("ws-refused");
        projection
            .lock()
            .await
            .insert_subscription(owned_subscription_for_test(refused_id.as_str()))
            .unwrap();
        let refused = command_execute_response(
            "stop_observing",
            CommandOutcomeStatusDto::Refused,
            Some(
                crate::protocol::core::CoreResponse::ProjectionUnsubscribed {
                    subscription_id: refused_id.clone(),
                },
            ),
        );
        let refused_request = stop_observing_core_request(refused_id.as_str());
        let refused_requested_id = core_projection_unsubscribe_request_id(&refused_request);
        assert!(
            !cleanup_core_projection_unsubscribe_response(
                &projection,
                refused_requested_id.as_ref(),
                &refused,
            )
            .await
        );
        assert!(projection.lock().await.owns(&refused_id));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn observe_is_refused_before_dispatch_without_projection_negotiation() {
        let daemon = Arc::new(crate::core::daemon::CoreDaemon::new(None, None, None));
        for (request_id, request) in [
            ("observe-before-hello", observe_core_request()),
            (
                "stop-observing-before-hello",
                stop_observing_core_request("subscription-1"),
            ),
        ] {
            for mode in [
                ProjectionConnectionMode::Negotiating,
                ProjectionConnectionMode::RawCompatibility,
            ] {
                let projection = Arc::new(Mutex::new(ProjectionConnectionState::new("ws-test")));
                projection.lock().await.set_mode(mode, None);
                let (out_tx, _out_rx) = mpsc::channel(1);
                let filters = Arc::new(RwLock::new(Vec::new()));
                let responses = handle_core_frame(
                    CoreFrame::Request(crate::core::new_request(
                        request_id.to_string(),
                        request.clone(),
                    )),
                    &daemon,
                    &projection,
                    "ws-test",
                    &out_tx,
                    &out_tx,
                    &CancellationToken::new(),
                    &filters,
                )
                .await;
                assert!(matches!(
                    responses.as_slice(),
                    [CoreFrame::Response { response, .. }]
                        if matches!(response.as_ref(), crate::protocol::core::CoreResponse::Error {
                            code,
                            ..
                        } if code == "projection_capabilities_required")
                ));
                assert_eq!(
                    projection.lock().await.subscriptions().count(),
                    0,
                    "projection commands must not dispatch before negotiation"
                );
            }
        }
        for request in [
            observe_core_request(),
            stop_observing_core_request("subscription-1"),
        ] {
            assert!(core_request_allowed_in_projection_mode(
                &request,
                ProjectionConnectionMode::ProjectionPrimary,
            ));
        }
    }

    async fn current_route_generation(state: &Arc<tokio::sync::Mutex<TuiSessionState>>) -> u64 {
        state.lock().await.raw_route_generation
    }

    fn global_event(payload: CoreEvent) -> EventEnvelope<CoreEvent> {
        EventEnvelope {
            protocol_version: crate::protocol::core::PROTOCOL_VERSION,
            event_seq: 1,
            timestamp_ms: 0,
            session_id: None,
            turn_id: None,
            payload,
        }
    }

    #[derive(Debug)]
    struct FailingSerialize;

    impl serde::Serialize for FailingSerialize {
        fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
        where
            S: serde::Serializer,
        {
            Err(S::Error::custom("intentional serialization failure"))
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn critical_send_reports_typed_failure_outcomes() {
        let cancellation = CancellationToken::new();
        let (tx, mut rx) = mpsc::channel::<OutboundMessage>(1);
        cancellation.cancel();
        assert_eq!(
            critical_send(&tx, &serde_json::json!({"ok": true}), &cancellation).await,
            Err(CriticalSendFailure::Cancelled)
        );

        let (closed_tx, closed_rx) = mpsc::channel::<OutboundMessage>(1);
        drop(closed_rx);
        let open_cancellation = CancellationToken::new();
        assert_eq!(
            critical_send(
                &closed_tx,
                &serde_json::json!({"ok": true}),
                &open_cancellation
            )
            .await,
            Err(CriticalSendFailure::QueueClosed)
        );

        let (writer_tx, writer_rx) = mpsc::channel::<OutboundMessage>(1);
        let writer = tokio::spawn(async move {
            let mut writer_rx = writer_rx;
            let item = writer_rx.recv().await.expect("critical item");
            let _ = item
                .receipt
                .expect("critical send has a receipt")
                .send(Err(CriticalSendFailure::WriterClosed));
        });
        assert_eq!(
            critical_send(
                &writer_tx,
                &serde_json::json!({"ok": true}),
                &CancellationToken::new()
            )
            .await,
            Err(CriticalSendFailure::WriterClosed)
        );
        let _ = writer.await;

        assert_eq!(
            critical_send(&tx, &FailingSerialize, &CancellationToken::new()).await,
            Err(CriticalSendFailure::Serialization)
        );
        rx.close();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn critical_send_reports_queue_timeout_when_bounded_queue_is_full() {
        let (tx, _rx) = mpsc::channel::<OutboundMessage>(1);
        assert!(queue_message(&tx, WsMessage::Text("already queued".into())));
        assert_eq!(
            critical_send(
                &tx,
                &serde_json::json!({"ok": true}),
                &CancellationToken::new()
            )
            .await,
            Err(CriticalSendFailure::Timeout)
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn observed_and_unobserved_critical_send_have_identical_terminal_results() {
        let cancellation = CancellationToken::new();
        let (plain_tx, _plain_rx) = mpsc::channel::<OutboundMessage>(1);
        assert!(queue_message(&plain_tx, WsMessage::Text("full".into())));
        let plain_timeout = critical_send(
            &plain_tx,
            &serde_json::json!({"kind": "timeout"}),
            &cancellation,
        )
        .await;

        let (observed_tx, _observed_rx) = mpsc::channel::<OutboundMessage>(1);
        assert!(queue_message(&observed_tx, WsMessage::Text("full".into())));
        let observer = Arc::new(TransportLifecycleObserver::new());
        let observed_timeout = critical_send_observed(
            &observed_tx,
            &serde_json::json!({"kind": "timeout"}),
            &cancellation,
            Some(&observer),
        )
        .await;
        assert_eq!(plain_timeout, observed_timeout);
        let timeout_observation = observer
            .critical_send_observations()
            .into_iter()
            .find(|observation| observation.is_timeout_during_enqueue())
            .expect("full queue timeout must be correlated to its operation");
        assert_eq!(timeout_observation.queue_capacity, 1);
        assert_eq!(timeout_observation.queue_remaining_capacity_before_send, 0);
        assert!(!timeout_observation.enqueue_completed);
        assert!(!timeout_observation.receipt_wait_started);

        let (plain_tx, plain_rx) = mpsc::channel::<OutboundMessage>(1);
        let plain_writer = tokio::spawn(async move {
            let mut rx = plain_rx;
            let item = rx.recv().await.expect("plain critical item");
            item.receipt
                .expect("plain critical receipt")
                .send(Err(CriticalSendFailure::WriterClosed))
                .expect("plain receiver still waiting");
        });
        let plain_writer_error = critical_send(
            &plain_tx,
            &serde_json::json!({"kind": "writer"}),
            &CancellationToken::new(),
        )
        .await;
        let (observed_tx, observed_rx) = mpsc::channel::<OutboundMessage>(1);
        let observed_writer = tokio::spawn(async move {
            let mut rx = observed_rx;
            let item = rx.recv().await.expect("observed critical item");
            item.receipt
                .expect("observed critical receipt")
                .send(Err(CriticalSendFailure::WriterClosed))
                .expect("observed receiver still waiting");
        });
        let observed_writer_error = critical_send_observed(
            &observed_tx,
            &serde_json::json!({"kind": "writer"}),
            &CancellationToken::new(),
            Some(&observer),
        )
        .await;
        assert_eq!(plain_writer_error, observed_writer_error);
        let _ = plain_writer.await;
        let _ = observed_writer.await;
        let writer_observation = observer
            .critical_send_observations()
            .into_iter()
            .find(|observation| {
                observation.request_kind == "critical_send"
                    && matches!(
                        observation.final_result,
                        Err(CriticalSendFailure::WriterClosed)
                    )
            })
            .expect("writer failure must be correlated to its operation");
        assert!(writer_observation.enqueue_completed);
        assert!(writer_observation.receipt_wait_started);

        let plain_cancel = CancellationToken::new();
        plain_cancel.cancel();
        let (plain_tx, _plain_rx) = mpsc::channel::<OutboundMessage>(1);
        let plain_cancelled = critical_send(
            &plain_tx,
            &serde_json::json!({"kind": "cancel"}),
            &plain_cancel,
        )
        .await;
        let observed_cancel = CancellationToken::new();
        observed_cancel.cancel();
        let (observed_tx, _observed_rx) = mpsc::channel::<OutboundMessage>(1);
        let observed_cancelled = critical_send_observed(
            &observed_tx,
            &serde_json::json!({"kind": "cancel"}),
            &observed_cancel,
            Some(&observer),
        )
        .await;
        assert_eq!(plain_cancelled, observed_cancelled);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn connection_task_set_cancels_aborts_and_joins_all_tasks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        struct TaskProbe(Arc<AtomicUsize>);

        impl Drop for TaskProbe {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }

        let active = Arc::new(AtomicUsize::new(0));
        let make_task = |finishes: bool| {
            let active = Arc::clone(&active);
            active.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _probe = TaskProbe(active);
                if finishes {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                } else {
                    std::future::pending::<()>().await;
                }
            })
        };

        let cancellation = CancellationToken::new();
        let mut tasks = ConnectionTaskSet::new(make_task(true), make_task(false), make_task(false));
        tasks
            .join_after_first_exit(&cancellation, "test-connection")
            .await;

        assert!(cancellation.is_cancelled());
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(tasks.send.is_none());
        assert!(tasks.receive.is_none());
        assert!(tasks.raw_event.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tui_raw_route_drops_a_after_switch_and_delivers_b() {
        let state = test_session_state();
        update_tui_session_info(&state, "session-a".into(), "model".into()).await;
        let generation_a = current_route_generation(&state).await;
        let (tx, mut rx) = mpsc::channel::<OutboundMessage>(4);

        assert!(queue_raw_message(
            &tx,
            WsMessage::Text("session-a".into()),
            generation_a,
        ));
        update_tui_session_info(&state, "session-b".into(), "model".into()).await;
        let stale_a = rx.recv().await.expect("queued session-a event");
        let mut sink = RecordingSink::default();
        deliver_tui_outbound(&mut sink, stale_a, &state, &CancellationToken::new())
            .await
            .expect("stale delivery check should not fail");
        assert!(sink.messages.is_empty());

        let generation_b = current_route_generation(&state).await;
        assert!(queue_raw_message(
            &tx,
            WsMessage::Text("session-b".into()),
            generation_b,
        ));
        let current_b = rx.recv().await.expect("queued session-b event");
        deliver_tui_outbound(&mut sink, current_b, &state, &CancellationToken::new())
            .await
            .expect("current delivery should succeed");
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].clone().into_text().unwrap(), "session-b");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tui_raw_route_a_to_b_to_a_drops_both_prior_generations() {
        let state = test_session_state();
        update_tui_session_info(&state, "session-a".into(), "model".into()).await;
        let generation_a = current_route_generation(&state).await;
        let (tx, mut rx) = mpsc::channel::<OutboundMessage>(4);
        assert!(queue_raw_message(
            &tx,
            WsMessage::Text("old-a".into()),
            generation_a,
        ));

        update_tui_session_info(&state, "session-b".into(), "model".into()).await;
        let generation_b = current_route_generation(&state).await;
        assert!(queue_raw_message(
            &tx,
            WsMessage::Text("old-b".into()),
            generation_b,
        ));

        update_tui_session_info(&state, "session-a".into(), "model".into()).await;
        let generation_a_again = current_route_generation(&state).await;
        assert!(generation_a_again > generation_b);
        assert!(queue_raw_message(
            &tx,
            WsMessage::Text("current-a".into()),
            generation_a_again,
        ));

        let mut sink = RecordingSink::default();
        for _ in 0..3 {
            let outbound = rx.recv().await.expect("queued raw event");
            deliver_tui_outbound(&mut sink, outbound, &state, &CancellationToken::new())
                .await
                .expect("stale delivery check should not fail");
        }
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].clone().into_text().unwrap(), "current-a");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unchanged_tui_session_info_keeps_raw_route_generation() {
        let state = test_session_state();
        update_tui_session_info(&state, "session-a".into(), "model-a".into()).await;
        let generation = current_route_generation(&state).await;
        update_tui_session_info(&state, "session-a".into(), "model-b".into()).await;
        assert_eq!(current_route_generation(&state).await, generation);
        assert_eq!(state.lock().await.model.as_deref(), Some("model-b"));

        let (tx, mut rx) = mpsc::channel::<OutboundMessage>(1);
        assert!(queue_raw_message(
            &tx,
            WsMessage::Text("still-session-a".into()),
            generation,
        ));
        let mut sink = RecordingSink::default();
        deliver_tui_outbound(
            &mut sink,
            rx.recv().await.unwrap(),
            &state,
            &CancellationToken::new(),
        )
        .await
        .expect("unchanged route should remain deliverable");
        assert_eq!(sink.messages.len(), 1);

        update_tui_session_info(&state, String::new(), "model-b".into()).await;
        let empty_generation = current_route_generation(&state).await;
        assert_eq!(empty_generation, generation + 1);
        update_tui_session_info(&state, String::new(), "model-c".into()).await;
        assert_eq!(current_route_generation(&state).await, empty_generation);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tui_raw_global_allowlist_is_preserved_and_generation_tagged() {
        let allowed = global_event(CoreEvent::SnapshotModels {
            current_model: None,
            models: Vec::new(),
        });
        let disallowed = global_event(CoreEvent::FileChanged {
            path: "secret.txt".into(),
            action: "changed".into(),
            workspace_id: Some("workspace-a".into()),
        });
        assert!(tui_raw_event_matches(&allowed, Some("session-a")));
        assert!(!tui_raw_event_matches(&disallowed, Some("session-a")));

        let state = test_session_state();
        update_tui_session_info(&state, "session-a".into(), "model".into()).await;
        let generation_a = current_route_generation(&state).await;
        let (tx, mut rx) = mpsc::channel::<OutboundMessage>(1);
        assert!(queue_raw_json(&tx, &allowed.payload, generation_a));
        let allowed_outbound = rx.recv().await.expect("allowed global event");
        assert_eq!(
            allowed_outbound.route,
            OutboundRoute::Raw {
                generation: generation_a
            }
        );

        update_tui_session_info(&state, "session-b".into(), "model".into()).await;
        let mut sink = RecordingSink::default();
        deliver_tui_outbound(
            &mut sink,
            allowed_outbound,
            &state,
            &CancellationToken::new(),
        )
        .await
        .expect("stale global delivery check should not fail");
        assert!(sink.messages.is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn projection_primary_suppresses_queued_raw_event_after_route_race() {
        let state = test_session_state();
        update_tui_session_info(&state, "session-a".into(), "model".into()).await;
        let generation_a = current_route_generation(&state).await;
        let (tx, mut rx) = mpsc::channel::<OutboundMessage>(1);
        assert!(queue_raw_message(
            &tx,
            WsMessage::Text("session-a-mutation".into()),
            generation_a,
        ));

        update_tui_projection_mode(&state, ProjectionConnectionMode::ProjectionPrimary, Some(1))
            .await;
        update_tui_session_info(&state, "session-b".into(), "model".into()).await;

        let mut sink = RecordingSink::default();
        deliver_tui_outbound(
            &mut sink,
            rx.recv().await.unwrap(),
            &state,
            &CancellationToken::new(),
        )
        .await
        .expect("projection suppression should not fail the writer");
        assert!(sink.messages.is_empty());
    }

    // ─── Session-scoped folds must never adopt project-scoped diagnostics ───

    fn session_descriptor() -> crate::protocol::projection::replay::ProjectionStreamDescriptor {
        use crate::protocol::projection::replay::{
            ProjectionStreamDescriptor, ProjectionStreamId, ProjectionStreamKind,
        };
        ProjectionStreamDescriptor {
            stream_id: ProjectionStreamId::new("stream-1").expect("valid stream id"),
            kind: ProjectionStreamKind::Session,
            project_id: "project-1".to_string(),
            workspace_id: Some("workspace-1".to_string()),
            session_id: Some("session-1".to_string()),
            projection_version: 1,
            retention_floor_seq: 0,
            high_water_seq: 0,
            latest_checkpoint_seq: None,
        }
    }

    #[test]
    fn a_session_subscription_never_adopts_project_scoped_diagnostics() {
        use crate::protocol::projection::replay::ProjectionSnapshotBundle;

        let bundle = ProjectionSnapshotBundle::LspDiagnostics {
            project_id: "project-1".to_string(),
            files: vec![crate::protocol::lsp::LspFileDiagnosticsDto {
                path: "src/secret.rs".to_string(),
                sequence: 7,
                digest: "deadbeef".to_string(),
                diagnostics: vec![crate::protocol::lsp::LspDiagnosticDto {
                    range: crate::protocol::lsp::LspRangeDto {
                        path: "src/secret.rs".to_string(),
                        workspace_relative_path: None,
                        start_line: 0,
                        start_column: 0,
                        end_line: 0,
                        end_column: 4,
                    },
                    severity: 1,
                    tag: 0,
                    code: None,
                    message: "top secret constant".to_string(),
                    source: Some("clippy".to_string()),
                }],
                post_restart: false,
                truncated: false,
            }],
            truncated: false,
        };

        let folded = super::fold_session_snapshot_bundle(bundle, &session_descriptor());

        // The strong, falsifiable claim: a project-scoped bundle folds to
        // exactly what an empty session-scoped bundle folds to for the same
        // descriptor. If this arm ever synthesized or adopted anything, the two
        // values would diverge.
        let empty_session_fold = super::fold_session_snapshot_bundle(
            ProjectionSnapshotBundle::BoundedSessionList {
                sessions: Vec::new(),
                truncated: false,
            },
            &session_descriptor(),
        );
        assert_eq!(
            folded, empty_session_fold,
            "a project-scoped diagnostics bundle must fold to the same empty session \
             snapshot as an empty session list"
        );

        // And the concrete shape, so a regression is legible rather than just
        // a mismatch against another fold.
        assert_eq!(folded.event_seq, 0, "not the empty session snapshot");
        assert_eq!(folded.primary_session_id, "session-1");
        assert_eq!(folded.project_id, "project-1");
        let rendered = format!("{folded:?}");
        assert!(
            !rendered.contains("top secret constant"),
            "diagnostic content leaked into a session snapshot: {rendered}"
        );
    }
}
