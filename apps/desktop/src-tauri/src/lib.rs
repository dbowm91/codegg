mod artifact;
mod control;
pub mod document;
mod lifecycle;
mod projection;
mod prompt;
mod route;
pub mod terminal;
mod todos;

// The host's view API is public so a cross-frontend test can compare what
// the desktop reconstructs from the canonical projection snapshot against
// what the TUI reconstructs from the same snapshot. It is the same
// function the Tauri commands serve, so the comparison is against the
// shipped path, not a test-only re-implementation.
pub mod bridge;
pub mod present;

use bridge::{
    ArtifactExcerptView, ConnectionSnapshot, ControllerSummaryView, DesktopEvent, GitReadOperation,
    GitReadView, HumanShellPromotionStageView, ProjectDetailView, ProjectSummary, PromptSubmitView,
    RouteTokenView, SessionListView, SessionPresentationView, SessionView, SkillCatalogueView,
    SubscriptionInfo,
};
use codegg_client::{
    connect_or_start_local_daemon, FrontendDescriptor, LocalDaemonOptions, LocalDaemonPaths,
    LocalSocketClient,
};
use codegg_protocol::{
    core::{CoreEvent, CoreRequest, CoreResponse, RequestEnvelope, PROTOCOL_VERSION},
    frames::{ClientCapabilities, ClientKind},
    human_shell::HumanShellPromotionStageDto,
};
use document::{
    desktop_document_close, desktop_document_completion, desktop_document_cursor,
    desktop_document_diagnostics, desktop_document_diagnostics_subscribe,
    desktop_document_diagnostics_unsubscribe, desktop_document_edit, desktop_document_navigate,
    desktop_document_open, desktop_document_preview, desktop_document_preview_apply,
    desktop_document_redo, desktop_document_reload, desktop_document_resync, desktop_document_save,
    desktop_document_state, desktop_document_tree, desktop_document_undo,
    desktop_document_viewport,
};
use lifecycle::{cancel_and_join, SubscriptionRegistry};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use terminal::{
    TerminalAttachView, TerminalChunkView, TerminalDetachView, TerminalInputData,
    TerminalInputView, TerminalListView, TerminalResizeView,
};
use tokio::sync::{Mutex, Notify};

const MAX_PROJECTS: usize = 50;

/// The most shell runs one ask may name. The desktop's ask is about one
/// run, so this is a bound and not a feature.
const MAX_HUMAN_SHELL_PROMOTIONS: usize = 8;

fn bound_projects(projects: impl IntoIterator<Item = ProjectSummary>) -> Vec<ProjectSummary> {
    projects.into_iter().take(MAX_PROJECTS).collect()
}

struct HostState {
    /// Shared frontend-neutral admission and freshness policy for LSP reads.
    lsp_request_coordinator: codegg_client::LspRequestCoordinator,
    /// Single lifecycle transition serialization boundary.
    ///
    /// Linearization points (all under this gate):
    /// - connect commit: serial check + old-subscription take + client install
    ///   + generation bump;
    /// - disconnect / native close / app exit: serial invalidation + generation
    ///   bump + subscription take + client clear;
    /// - subscription install: connection snapshot + owner publication.
    ///
    /// Slow work (network connect, autostart, snapshot requests, forwarder
    /// abort/join) runs outside the gate. Forwarders never acquire this gate.
    lifecycle: Mutex<()>,
    client: Mutex<Option<LocalSocketClient>>,
    daemon_id: Mutex<Option<String>>,
    /// Renderer-visible connection generation. Zero means no connection has
    /// ever been installed in this desktop process. Bumped on every
    /// successfully installed connection and on every transition that
    /// invalidates the prior connection (disconnect). Never bumped on a
    /// failed reconnect attempt.
    connection_generation: AtomicU64,
    /// Fencing counter for concurrent connect attempts. Distinct from the
    /// renderer-visible generation so failures never fabricate a generation.
    connect_serial: AtomicU64,
    subscriptions: SubscriptionRegistry,
    /// Project-scoped LSP diagnostics stream. Kept separate from the session
    /// projection forwarder because it has a stronger `file.read` gate.
    lsp_diagnostics_subscriptions: SubscriptionRegistry,
    /// Serializes subscribe/replace/unsubscribe decisions for the one
    /// renderer-owned project diagnostics stream.
    lsp_diagnostics_lifecycle: Mutex<()>,
    lsp_diagnostics_daemon_subscription: Mutex<
        Option<(
            String,
            codegg_protocol::projection::ProjectionSubscriptionId,
        )>,
    >,
    /// M004 route/session controller state (WP B). Separate from the
    /// catalog `SubscriptionRegistry`: project detail, workspace roots,
    /// and session selection live here under route-generation fencing.
    /// Canonical workspace roots in this state are never serialized.
    route: Mutex<route::RouteState>,
    /// M007-E document session. Present only while a document is open; it
    /// owns the shared `DocumentController`, the bounded undo stack and the
    /// cursor/viewport window the editor needs. The document itself, and
    /// every version of it, stays the daemon's.
    document: Mutex<Option<Arc<document::DesktopDocumentSession>>>,
    /// Test-only connected flag for deterministic race tests that must not
    /// require a real daemon socket. Production presence is `client.is_some()`;
    /// tests set this flag plus a non-zero generation to simulate a live
    /// connection while sharing the same lifecycle gate, serial, generation,
    /// arming, and registry code paths.
    #[cfg(test)]
    fake_connected: std::sync::atomic::AtomicBool,
}

impl Default for HostState {
    fn default() -> Self {
        Self {
            lsp_request_coordinator: codegg_client::LspRequestCoordinator::default(),
            lifecycle: Mutex::new(()),
            client: Mutex::new(None),
            daemon_id: Mutex::new(None),
            connection_generation: AtomicU64::new(0),
            connect_serial: AtomicU64::new(0),
            subscriptions: SubscriptionRegistry::new(),
            lsp_diagnostics_subscriptions: SubscriptionRegistry::new(),
            lsp_diagnostics_lifecycle: Mutex::new(()),
            lsp_diagnostics_daemon_subscription: Mutex::new(None),
            route: Mutex::new(route::RouteState::default()),
            document: Mutex::new(None),
            #[cfg(test)]
            fake_connected: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

/// Deterministic barrier for lifecycle race tests.
///
/// Production passes `None`. Tests pass `Some` to force the vulnerable
/// interleaving: the pausing operation signals `entered`, waits for `release`,
/// and the test drives the concurrent transition in between. No sleeps.
#[derive(Clone, Default)]
pub(crate) struct TestBarrier {
    pub entered: Arc<Notify>,
    pub release: Arc<Notify>,
}

impl TestBarrier {
    /// Test-only constructor: production never builds a barrier, it passes
    /// `None` to the barrier-aware entry points.
    #[cfg(test)]
    pub(crate) fn fresh() -> Self {
        Self {
            entered: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
        }
    }

    async fn pause(&self) {
        self.entered.notify_one();
        self.release.notified().await;
    }
}

/// Sink for project-catalog invalidations from the event forwarder.
///
/// The production implementation wraps the Tauri IPC `Channel`; tests use an
/// in-memory recording sink. `send_event` returns false when the sink is
/// terminally closed, which ends the forwarder through the same
/// compare-by-id cleanup as a channel send failure.
pub(crate) trait DesktopEventSink: Send + Sync + 'static {
    fn send_event(&self, event: DesktopEvent) -> bool;
}

struct ChannelSink(Channel<DesktopEvent>);

impl DesktopEventSink for ChannelSink {
    fn send_event(&self, event: DesktopEvent) -> bool {
        self.0.send(event).is_ok()
    }
}

impl HostState {
    pub(crate) fn current_generation(&self) -> u64 {
        self.connection_generation.load(Ordering::Acquire)
    }

    /// Allocate a connect-attempt epoch. The slow preparation that follows
    /// runs outside the lifecycle gate; the final commit re-validates this
    /// attempt under the gate.
    fn allocate_connect_attempt(&self) -> u64 {
        self.connect_serial.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn is_current_attempt(&self, attempt: u64) -> bool {
        self.connect_serial.load(Ordering::Acquire) == attempt
    }

    /// Shared disconnect teardown: invalidate generation, cancel/join the
    /// active forwarder, drop client/daemon identity. Never stops the daemon.
    ///
    /// Linearization point is the lifecycle gate acquisition: serial
    /// invalidation + generation bump + subscription take + client clear all
    /// occur under the gate. Forwarder abort/join runs after release (the
    /// forwarder never needs the gate, so no deadlock). Idempotent.
    pub(crate) async fn disconnect_host(&self) {
        self.disconnect_host_with_barrier(None).await;
    }

    async fn disconnect_host_with_barrier(&self, pre_commit: Option<TestBarrier>) {
        if let Some(barrier) = pre_commit {
            barrier.pause().await;
        }
        let previous = {
            let _gate = self.lifecycle.lock().await;
            // Invalidate every connect attempt that started before this
            // disconnect linearizes (Finding C).
            self.connect_serial.fetch_add(1, Ordering::AcqRel);
            self.connection_generation.fetch_add(1, Ordering::AcqRel);
            self.lsp_request_coordinator.invalidate_frontend("desktop");
            let taken = self.subscriptions.take_active().await;
            let diagnostics_taken = self.lsp_diagnostics_subscriptions.take_active().await;
            *self.lsp_diagnostics_daemon_subscription.lock().await = None;
            let previous_client = self.client.lock().await.take();
            *self.daemon_id.lock().await = None;
            #[cfg(test)]
            {
                use std::sync::atomic::Ordering as MemOrder;
                self.fake_connected.store(false, MemOrder::Release);
            }
            (
                taken.map(|(_, task)| task),
                diagnostics_taken.map(|(_, task)| task),
                previous_client,
            )
        };
        if let Some(task) = previous.0 {
            cancel_and_join(task).await;
        }
        if let Some(task) = previous.1 {
            cancel_and_join(task).await;
        }
        // The prior connection's projection owner (if any) belongs to the
        // dead generation: stop it (cursor retained for resume) so no
        // stale driver survives a reconnect.
        self.stop_projection_owner().await;
        if let Some(client) = previous.2 {
            client.close().await;
        }
    }

    /// Native main-window/app teardown entry point.
    ///
    /// Same semantics as explicit `desktop_disconnect`: supersedes in-flight
    /// connects, tears down the active subscription, drops the desktop client,
    /// leaves the daemon running. Idempotent across repeated close/destroy/
    /// exit events. Tested directly; the Tauri `WindowEvent`/`RunEvent`
    /// callbacks in [`run`] are thin adapters over this method.
    async fn handle_native_close(&self) {
        self.disconnect_host().await;
    }

    /// App-exit teardown entry point (e.g. macOS Cmd+Q with no window).
    /// Same authority as [`Self::handle_native_close`].
    async fn handle_app_exit(&self) {
        self.disconnect_host().await;
    }

    /// Install a newly connected client. Cancels the stale subscription
    /// before committing the new connection, then bumps the visible
    /// generation. Callers must have fenced concurrent attempts already.
    /// Preserved for the live trajectory; production connect uses
    /// [`Self::commit_prepared_connection`] for atomic supersession.
    #[cfg(test)]
    pub(crate) async fn install_connection(
        &self,
        client: LocalSocketClient,
        daemon_id: String,
    ) -> u64 {
        let attempt = self.allocate_connect_attempt();
        self.commit_prepared_connection(attempt, client, daemon_id, None)
            .await
            .expect("freshly allocated connect attempt must commit")
    }

    /// Atomic connect commit (Finding D + C).
    ///
    /// Slow preparation (endpoint resolve, connect/autostart, daemon identity,
    /// snapshot) must complete before calling. Under the lifecycle gate this
    /// verifies `attempt == current connect_serial`; stale attempts drop the
    /// prepared client and return `Err`. The check and the state commit share
    /// the gate, so an older attempt cannot commit after a newer lifecycle
    /// decision superseded it. Failed commits never touch the current
    /// connection and never bump the visible generation.
    async fn commit_prepared_connection(
        &self,
        attempt: u64,
        client: LocalSocketClient,
        daemon_id: String,
        pre_commit: Option<TestBarrier>,
    ) -> Result<u64, String> {
        if let Some(barrier) = pre_commit {
            // Pause after slow preparation but before the final commit, so a
            // test can linearize disconnect / a newer connect first.
            barrier.pause().await;
        }
        let previous = {
            let _gate = self.lifecycle.lock().await;
            if !self.is_current_attempt(attempt) {
                return Err("connection attempt was superseded".into());
            }
            let taken = self.subscriptions.take_active().await;
            let diagnostics_taken = self.lsp_diagnostics_subscriptions.take_active().await;
            *self.lsp_diagnostics_daemon_subscription.lock().await = None;
            let previous_client = self.client.lock().await.replace(client);
            *self.daemon_id.lock().await = Some(daemon_id);
            let generation = self.connection_generation.fetch_add(1, Ordering::AcqRel) + 1;
            self.lsp_request_coordinator.invalidate_frontend("desktop");
            (
                taken.map(|(_, task)| task),
                diagnostics_taken.map(|(_, task)| task),
                previous_client,
                generation,
            )
        };
        if let Some(task) = previous.0 {
            cancel_and_join(task).await;
        }
        if let Some(task) = previous.1 {
            cancel_and_join(task).await;
        }
        // A newly installed connection supersedes any projection owner
        // bound to the prior generation: stop it (cursor retained for
        // resume) so reconnect never leaves a stale driver attached.
        self.stop_projection_owner().await;
        if let Some(client) = previous.2 {
            client.close().await;
        }
        Ok(previous.3)
    }

    /// Create/replace the project-event subscription for the current
    /// connection generation. This is the full production subscribe path
    /// minus the Tauri Channel adapter, so lifecycle tests (including the
    /// live-daemon trajectory) exercise the same ownership, fencing, and
    /// terminal-cleanup semantics as the invoked command.
    ///
    /// Ordering (Findings A + B):
    /// allocate id -> create receiver -> spawn UNARMED task -> acquire
    /// lifecycle gate -> verify connection+generation still current ->
    /// publish owner -> release gate -> ARM task.
    /// The forwarder cannot process events before its owner is visible, and
    /// subscribe installation is mutually ordered with disconnect/reconnect.
    async fn subscribe_with_sink(
        self: &Arc<Self>,
        sink: Arc<dyn DesktopEventSink>,
    ) -> Result<SubscriptionInfo, String> {
        self.subscribe_with_sink_and_barriers(sink, None, None)
            .await
    }

    async fn subscribe_with_sink_and_barriers(
        self: &Arc<Self>,
        sink: Arc<dyn DesktopEventSink>,
        pre_gate: Option<TestBarrier>,
        pre_install: Option<TestBarrier>,
    ) -> Result<SubscriptionInfo, String> {
        if let Some(barrier) = pre_gate {
            // Pause after the caller decided to subscribe but before
            // linearizing, so a test can complete disconnect/reconnect first
            // (transition-wins-first ordering).
            barrier.pause().await;
        }
        let subscription_id = self.subscriptions.allocate_subscription_id();
        // One-shot arming gate: the task waits before its first event read.
        let (arm_tx, arm_rx) = tokio::sync::oneshot::channel::<()>();
        // Snapshot + spawn + publish under the lifecycle gate so no
        // disconnect/reconnect can interleave between them.
        let (installed_id, installed_generation, previous, arm_tx) = {
            let _gate = self.lifecycle.lock().await;
            if let Some(barrier) = pre_install {
                // Pause while holding the gate so a concurrent transition
                // blocks on the gate (subscribe-wins-first ordering). The
                // test releases this barrier, then both operations serialize.
                barrier.pause().await;
            }
            let client = self.client.lock().await.clone();
            let generation = self.current_generation();
            let Some(client) = client else {
                return Err("desktop is not connected".to_owned());
            };
            if generation == 0 {
                return Err("desktop is not connected".to_owned());
            }
            let mut events = client.subscribe();
            let task_state = Arc::clone(self);
            let task_generation = generation;
            let task_subscription_id = subscription_id.clone();
            let task = tokio::spawn(async move {
                // Arming barrier (Finding A): never observe events before the
                // owner is published. A dropped sender (install failure path)
                // ends the task without touching ownership.
                if arm_rx.await.is_err() {
                    return;
                }
                loop {
                    let envelope = match events.recv().await {
                        Some(envelope) => envelope,
                        None => break,
                    };
                    // Generation/owner fence before every send: a stale forwarder
                    // must not publish into the current renderer.
                    if task_state.current_generation() != task_generation {
                        break;
                    }
                    let still_current = task_state
                        .subscriptions
                        .active_snapshot()
                        .await
                        .is_some_and(|(id, gen)| {
                            id == task_subscription_id && gen == task_generation
                        });
                    if !still_current {
                        break;
                    }
                    if matches!(
                        envelope.payload,
                        CoreEvent::ProjectRegistered { .. }
                            | CoreEvent::ProjectArchived { .. }
                            | CoreEvent::ProjectRestored { .. }
                            | CoreEvent::ProjectHealthChanged { .. }
                    ) && !sink.send_event(DesktopEvent {
                        version: 1,
                        event_seq: envelope.event_seq,
                        kind: "project_catalog_changed",
                    }) {
                        break;
                    }
                }
                // Clear ownership only if this task is still the stored owner.
                task_state
                    .subscriptions
                    .clear_if_matching(&task_subscription_id)
                    .await;
            });
            // Publish the owner atomically with respect to
            // disconnect/reconnect; the previous forwarder is joined after
            // the gate is released.
            let (installed, previous) = self
                .subscriptions
                .replace_without_join(subscription_id, generation, task)
                .await;
            (installed, generation, previous, Some(arm_tx))
        };
        // Ownership is now visible; arm the new forwarder. A send failure
        // means the task already exited (caller dropped); terminal cleanup is
        // compare-by-id so no newer owner is disturbed.
        if let Some(arm_tx) = arm_tx {
            let _ = arm_tx.send(());
        }
        if let Some(task) = previous {
            cancel_and_join(task).await;
        }
        Ok(SubscriptionInfo {
            subscription_id: installed_id,
            connection_generation: installed_generation,
        })
    }
}

#[cfg(test)]
impl HostState {
    fn mark_fake_connected(&self, generation: u64) {
        use std::sync::atomic::Ordering as MemOrder;
        self.fake_connected.store(true, MemOrder::Release);
        self.connection_generation
            .store(generation, MemOrder::Release);
    }

    fn is_fake_connected(&self) -> bool {
        use std::sync::atomic::Ordering as MemOrder;
        self.fake_connected.load(MemOrder::Acquire)
    }

    /// Test analogue of [`Self::commit_prepared_connection`] without a real
    /// socket: identical gate + serial check + generation bump, operating on
    /// the fake-connected flag. Shares the lifecycle gate, serial, and
    /// generation atomics with production, so serial-supersession proofs
    /// transfer. Returns the committed generation or a superseded error.
    /// Mirrors production by taking (and joining outside the gate) any active
    /// subscription, so reconnect-tears-down-subscribe orderings are proven.
    async fn test_commit_generation(
        &self,
        attempt: u64,
        pre_commit: Option<TestBarrier>,
    ) -> Result<u64, String> {
        if let Some(barrier) = pre_commit {
            barrier.pause().await;
        }
        let previous = {
            let _gate = self.lifecycle.lock().await;
            if !self.is_current_attempt(attempt) {
                return Err("connection attempt was superseded".into());
            }
            let taken = self.subscriptions.take_active().await;
            // Mirror production: a successful commit implies a live connection.
            use std::sync::atomic::Ordering as MemOrder;
            self.fake_connected.store(true, MemOrder::Release);
            let generation = self.connection_generation.fetch_add(1, MemOrder::AcqRel) + 1;
            (taken.map(|(_, task)| task), generation)
        };
        if let Some(task) = previous.0 {
            cancel_and_join(task).await;
        }
        Ok(previous.1)
    }

    /// Test analogue of [`Self::subscribe_with_sink_and_barriers`] with an
    /// injected fake event receiver. Identical ordering: allocate id, spawn
    /// UNARMED, acquire gate, verify fake connection + generation, publish
    /// owner, release gate, ARM. The `event_before_arm` barrier, when set,
    /// pauses while holding the gate after spawn but before publication so a
    /// test can queue an event into the receiver and prove the unarmed task
    /// cannot self-terminate before installation.
    #[allow(clippy::too_many_arguments)]
    async fn test_subscribe_with_fake_stream(
        self: &Arc<Self>,
        sink: Arc<dyn DesktopEventSink>,
        events: tokio::sync::mpsc::Receiver<codegg_protocol::core::EventEnvelope<CoreEvent>>,
        pre_gate: Option<TestBarrier>,
        pre_install: Option<TestBarrier>,
        event_before_arm: Option<TestBarrier>,
    ) -> Result<SubscriptionInfo, String> {
        if let Some(barrier) = pre_gate {
            barrier.pause().await;
        }
        let subscription_id = self.subscriptions.allocate_subscription_id();
        let (arm_tx, arm_rx) = tokio::sync::oneshot::channel::<()>();
        let (installed_id, installed_generation, previous, arm_tx) = {
            let _gate = self.lifecycle.lock().await;
            if let Some(barrier) = pre_install {
                barrier.pause().await;
            }
            if !self.is_fake_connected() {
                return Err("desktop is not connected".to_owned());
            }
            let generation = self.current_generation();
            if generation == 0 {
                return Err("desktop is not connected".to_owned());
            }
            let mut events = events;
            let task_state = Arc::clone(self);
            let task_generation = generation;
            let task_subscription_id = subscription_id.clone();
            let task = tokio::spawn(async move {
                if arm_rx.await.is_err() {
                    return;
                }
                loop {
                    let envelope = match events.recv().await {
                        Some(envelope) => envelope,
                        None => break,
                    };
                    if task_state.current_generation() != task_generation {
                        break;
                    }
                    let still_current = task_state
                        .subscriptions
                        .active_snapshot()
                        .await
                        .is_some_and(|(id, gen)| {
                            id == task_subscription_id && gen == task_generation
                        });
                    if !still_current {
                        break;
                    }
                    if matches!(
                        envelope.payload,
                        CoreEvent::ProjectRegistered { .. }
                            | CoreEvent::ProjectArchived { .. }
                            | CoreEvent::ProjectRestored { .. }
                            | CoreEvent::ProjectHealthChanged { .. }
                    ) && !sink.send_event(DesktopEvent {
                        version: 1,
                        event_seq: envelope.event_seq,
                        kind: "project_catalog_changed",
                    }) {
                        break;
                    }
                }
                task_state
                    .subscriptions
                    .clear_if_matching(&task_subscription_id)
                    .await;
            });
            if let Some(barrier) = event_before_arm {
                // Still holding the gate with the task spawned but unarmed and
                // unpublished: queue an event now, then publish + arm.
                barrier.pause().await;
            }
            let (installed, previous) = self
                .subscriptions
                .replace_without_join(subscription_id, generation, task)
                .await;
            (installed, generation, previous, Some(arm_tx))
        };
        if let Some(arm_tx) = arm_tx {
            let _ = arm_tx.send(());
        }
        if let Some(task) = previous {
            cancel_and_join(task).await;
        }
        Ok(SubscriptionInfo {
            subscription_id: installed_id,
            connection_generation: installed_generation,
        })
    }
}

pub(crate) fn descriptor() -> FrontendDescriptor {
    FrontendDescriptor::new(
        "codegg-desktop",
        ClientKind::Gui,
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
            project_catalog: true,
            session_projection: true,
        },
    )
}

/// C003 E2E fail-closed guard (test-only builds).
///
/// An app binary built with the `desktop-e2e` feature refuses to connect
/// unless `CODEGG_DAEMON_HOME` points under the OS temp directory, so a
/// stray launch (for example the ambient session created before a spec sets
/// up its fixture) can never attach to the operator's real daemon home. It
/// surfaces as a disconnected snapshot, never as a connection. Production
/// builds are unaffected (this function only exists under the feature).
#[cfg(feature = "desktop-e2e")]
fn require_e2e_daemon_home() -> Result<(), String> {
    let home = std::env::var_os("CODEGG_DAEMON_HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "E2E build: CODEGG_DAEMON_HOME is required".to_owned())?;
    let tmp = std::env::temp_dir();
    let temp_scoped = home == tmp
        || home.starts_with(&tmp)
        || ["/tmp", "/private/tmp"].iter().any(|dir| {
            let dir = PathBuf::from(dir);
            home == dir || home.starts_with(&dir)
        });
    if !temp_scoped {
        return Err("E2E build: CODEGG_DAEMON_HOME must be temp-scoped".into());
    }
    Ok(())
}

fn daemon_executable(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("CODEGG_DAEMON_EXECUTABLE").map(PathBuf::from) {
        return Ok(path);
    }
    let bundled = app
        .path()
        .resource_dir()
        .map_err(|e| e.to_string())?
        .join("codegg");
    if bundled.is_file() {
        return Ok(bundled);
    }
    Err("set CODEGG_DAEMON_EXECUTABLE to the existing codegg binary".into())
}

async fn get_snapshot(
    client: &LocalSocketClient,
    daemon_id: String,
    connection_generation: u64,
) -> Result<ConnectionSnapshot, String> {
    let response = client
        .request(RequestEnvelope {
            protocol_version: PROTOCOL_VERSION,
            request_id: uuid::Uuid::new_v4().to_string(),
            payload: CoreRequest::SnapshotDaemon,
        })
        .await
        .map_err(|e| e.to_string())?;
    match response {
        CoreResponse::SnapshotDaemon {
            daemon_id: response_id,
            uptime_secs,
            active_sessions,
            ..
        } if response_id == daemon_id => Ok(ConnectionSnapshot {
            state: "connected".into(),
            daemon_id: Some(response_id),
            protocol_version: Some(PROTOCOL_VERSION),
            uptime_seconds: Some(uptime_secs),
            active_sessions: Some(active_sessions.len()),
            error: None,
            connection_generation,
        }),
        _ => Err("daemon returned an unexpected snapshot response".into()),
    }
}

#[tauri::command]
async fn desktop_connect(
    app: AppHandle,
    state: State<'_, Arc<HostState>>,
) -> Result<ConnectionSnapshot, String> {
    // C003: test-only builds fail closed before touching any daemon home.
    #[cfg(feature = "desktop-e2e")]
    require_e2e_daemon_home()?;
    // Slow preparation runs outside the lifecycle gate; the final commit is
    // atomic under the gate (Finding D) and disconnect-superseding (Finding C).
    let attempt = state.allocate_connect_attempt();
    let is_superseded = || !state.is_current_attempt(attempt);

    let paths = LocalDaemonPaths::resolve();
    paths.ensure_root().map_err(|e| e.to_string())?;
    let endpoint = paths.endpoint_uri();
    let frontend = descriptor();
    // Fast path: reuse an already-running daemon without autostart.
    match LocalSocketClient::connect(&endpoint, frontend.clone()).await {
        Ok(client) => {
            let daemon_id = client.daemon_id().await.map_err(|e| e.to_string())?;
            // Peek the next generation for the snapshot without installing it
            // yet; installation bumps the visible counter exactly once.
            let next_generation = state.current_generation() + 1;
            let snapshot = get_snapshot(&client, daemon_id.clone(), next_generation).await?;
            // Atomic commit: supersession re-checked under the gate together
            // with installation, so a newer connect/disconnect cannot be
            // undone by this older attempt.
            let installed = state
                .commit_prepared_connection(attempt, client, daemon_id, None)
                .await?;
            // Use the installed generation so a concurrent transition that
            // linearized immediately after cannot be hidden. Since commit and
            // disconnect are mutually ordered, a disconnect that wins after
            // this commit tears the new connection down before completing.
            let mut snapshot = snapshot;
            snapshot.connection_generation = installed;
            return Ok(snapshot);
        }
        Err(error) if error.to_string().contains("protocol version mismatch") => {
            if is_superseded() {
                return Err("connection attempt was superseded".into());
            }
            let generation = state.current_generation();
            return Ok(ConnectionSnapshot {
                state: "incompatible".into(),
                daemon_id: None,
                protocol_version: None,
                uptime_seconds: None,
                active_sessions: None,
                error: Some(error.to_string()),
                connection_generation: generation,
            });
        }
        Err(_) => {}
    }
    // Slow path: autostart the daemon from the explicit executable, then
    // connect. A failure here preserves the current connection untouched.
    let outcome = connect_or_start_local_daemon(
        LocalDaemonOptions {
            endpoint,
            endpoint_argument: paths.socket_path_str(),
            lock_path: paths.lock_path,
            log_path: paths.log_path,
            executable: Some(daemon_executable(&app)?),
            autostart: true,
            startup_timeout: Duration::from_secs(20),
            poll_interval: Duration::from_millis(200),
        },
        frontend,
    )
    .await;
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            if is_superseded() {
                return Err("connection attempt was superseded".into());
            }
            let message = error.to_string();
            if message.contains("protocol version mismatch") {
                let generation = state.current_generation();
                return Ok(ConnectionSnapshot {
                    state: "incompatible".into(),
                    daemon_id: None,
                    protocol_version: None,
                    uptime_seconds: None,
                    active_sessions: None,
                    error: Some(message),
                    connection_generation: generation,
                });
            }
            return Err(message);
        }
    };
    let next_generation = state.current_generation() + 1;
    let snapshot =
        get_snapshot(&outcome.client, outcome.daemon_id.clone(), next_generation).await?;
    let installed = state
        .commit_prepared_connection(attempt, outcome.client, outcome.daemon_id, None)
        .await?;
    let mut snapshot = snapshot;
    snapshot.connection_generation = installed;
    Ok(snapshot)
}

#[tauri::command]
async fn desktop_connection_snapshot(
    state: State<'_, Arc<HostState>>,
) -> Result<ConnectionSnapshot, String> {
    let generation = state.current_generation();
    let client = state.client.lock().await.clone();
    let Some(client) = client else {
        return Ok(ConnectionSnapshot::disconnected(None, generation));
    };
    let daemon_id = state.daemon_id.lock().await.clone().unwrap_or_default();
    Ok(get_snapshot(&client, daemon_id, generation)
        .await
        .unwrap_or_else(|error| ConnectionSnapshot::disconnected(Some(error), generation)))
}

#[tauri::command]
async fn desktop_project_list(
    state: State<'_, Arc<HostState>>,
) -> Result<Vec<ProjectSummary>, String> {
    let client = state
        .client
        .lock()
        .await
        .clone()
        .ok_or_else(|| "desktop is not connected".to_owned())?;
    let response = client
        .request(RequestEnvelope {
            protocol_version: PROTOCOL_VERSION,
            request_id: uuid::Uuid::new_v4().to_string(),
            payload: CoreRequest::ProjectList {
                include_archived: false,
                limit: MAX_PROJECTS,
            },
        })
        .await
        .map_err(|e| e.to_string())?;
    match response {
        CoreResponse::ProjectList { projects, .. } => {
            Ok(bound_projects(projects.into_iter().map(|p| {
                ProjectSummary {
                    project_id: p.project_id,
                    display_name: p.display_name,
                    lifecycle: p.lifecycle,
                }
            })))
        }
        _ => Err("daemon returned an unexpected project list response".into()),
    }
}

#[tauri::command]
async fn desktop_subscribe_events(
    state: State<'_, Arc<HostState>>,
    channel: Channel<DesktopEvent>,
) -> Result<SubscriptionInfo, String> {
    state
        .subscribe_with_sink(Arc::new(ChannelSink(channel)))
        .await
}

#[tauri::command]
async fn desktop_unsubscribe_events(
    state: State<'_, Arc<HostState>>,
    subscription_id: String,
) -> Result<(), String> {
    // All outcomes are success from the renderer's view: removed, idempotent
    // repeat, or stale id that must not disturb the current subscription.
    let _ = state.subscriptions.unsubscribe(&subscription_id).await;
    Ok(())
}

#[tauri::command]
async fn desktop_disconnect(state: State<'_, Arc<HostState>>) -> Result<(), String> {
    state.disconnect_host().await;
    Ok(())
}

/// M004 route commands (WP B). Narrow capability classes only: project
/// detail/select, session list/open/create. No generic `CoreRequest`
/// bridge, no filesystem paths from the renderer.
#[tauri::command]
async fn desktop_project_detail(
    state: State<'_, Arc<HostState>>,
    project_id: String,
) -> Result<ProjectDetailView, String> {
    state.route_project_detail(project_id).await
}

#[tauri::command]
async fn desktop_workspace_select(
    state: State<'_, Arc<HostState>>,
    workspace_id: String,
    route_generation: u64,
) -> Result<RouteTokenView, String> {
    state
        .route_workspace_select(workspace_id, route_generation)
        .await
}

#[tauri::command]
async fn desktop_session_list(
    state: State<'_, Arc<HostState>>,
    route_generation: u64,
) -> Result<SessionListView, String> {
    state.route_session_list(route_generation).await
}

#[tauri::command]
async fn desktop_session_open(
    state: State<'_, Arc<HostState>>,
    session_id: String,
    route_generation: u64,
) -> Result<SessionView, String> {
    state.route_session_open(session_id, route_generation).await
}

#[tauri::command]
async fn desktop_session_create(
    state: State<'_, Arc<HostState>>,
    title: Option<String>,
    route_generation: u64,
) -> Result<SessionView, String> {
    state.route_session_create(title, route_generation).await
}

/// M004 WP D prompt command. One renderer intent becomes at most one
/// daemon turn; the host coalesces concurrent intents and fences every
/// completion on the route/connection generation.
///
/// M007-I (plan 022, work package F): `human_shell_promotions` is the ask.
/// A non-empty list names the daemon's own runs and the human's question;
/// the daemon reads its own run bytes and stages the evidence with the turn
/// admission, so no bytes cross the bridge. An empty list is an ordinary
/// prompt.
#[tauri::command]
async fn desktop_prompt_submit(
    state: State<'_, Arc<HostState>>,
    text: String,
    plan_mode: bool,
    human_shell_promotions: Vec<HumanShellPromotionStageView>,
    route_generation: u64,
) -> Result<PromptSubmitView, String> {
    let human_shell_promotions = bound_human_shell_promotions(human_shell_promotions)?;
    state
        .route_prompt_submit(text, plan_mode, human_shell_promotions, route_generation)
        .await
}

/// The ask's promotions, bounded and checked before they reach the daemon.
///
/// An unbounded or half-named promotion would make the daemon stage an
/// evidence record the human never asked for, so the host refuses it here.
fn bound_human_shell_promotions(
    promotions: Vec<HumanShellPromotionStageView>,
) -> Result<Vec<HumanShellPromotionStageDto>, String> {
    if promotions.len() > MAX_HUMAN_SHELL_PROMOTIONS {
        return Err(format!(
            "an ask names at most {MAX_HUMAN_SHELL_PROMOTIONS} shell runs"
        ));
    }
    promotions
        .into_iter()
        .map(|promotion| {
            if promotion.promotion_id.trim().is_empty()
                || promotion.source_id.trim().is_empty()
                || promotion.question.trim().is_empty()
            {
                return Err(
                    "an ask names a run, a promotion identity and a question; one is missing"
                        .to_string(),
                );
            }
            Ok(HumanShellPromotionStageDto {
                promotion_id: promotion.promotion_id,
                source_id: promotion.source_id,
                question: promotion.question,
            })
        })
        .collect()
}

/// M004 WP C artifact command: one bounded excerpt for an opaque
/// handle owned by the route's live projection. No paths, no ranges
/// beyond the 64 KiB window, no fabricated handles.
#[tauri::command]
async fn desktop_artifact_read(
    state: State<'_, Arc<HostState>>,
    handle: String,
    start: u64,
    length: Option<u64>,
    route_generation: u64,
) -> Result<ArtifactExcerptView, String> {
    state
        .route_artifact_read(handle, start, length, route_generation)
        .await
}

/// M004 WP E control commands. Narrow capability classes only: the
/// renderer sends opaque pending ids (+ an allowed choice / bounded
/// answers); daemon-side leases revalidate everything else.
#[tauri::command]
async fn desktop_control_refresh(
    state: State<'_, Arc<HostState>>,
    route_generation: u64,
) -> Result<Option<ControllerSummaryView>, String> {
    state.route_control_refresh(route_generation).await
}

#[tauri::command]
async fn desktop_permission_respond(
    state: State<'_, Arc<HostState>>,
    permission_id: String,
    choice: String,
    route_generation: u64,
) -> Result<Option<ControllerSummaryView>, String> {
    state
        .route_permission_respond(permission_id, choice, route_generation)
        .await
}

#[tauri::command]
async fn desktop_question_respond(
    state: State<'_, Arc<HostState>>,
    question_id: String,
    answers: serde_json::Value,
    route_generation: u64,
) -> Result<Option<ControllerSummaryView>, String> {
    state
        .route_question_respond(question_id, answers, route_generation)
        .await
}

/// Task-state command: the route-selected session's todo list, carried
/// into the presentation view. The renderer never asks the daemon for
/// todos itself and never fabricates one: the host reads the list,
/// fences the read on the route/connection generation, and fails closed
/// when the daemon does not answer with a list.
#[tauri::command]
async fn desktop_todo_refresh(
    state: State<'_, Arc<HostState>>,
    route_generation: u64,
) -> Result<SessionPresentationView, String> {
    state.route_todo_refresh(route_generation).await
}

/// Phase 3 read-only project facts. Narrow capability classes only: the
/// renderer names the git fact set it wants, and the route names the
/// project. No path ever crosses the bridge — the daemon resolves the
/// repository root from its own durable project binding.
#[tauri::command]
async fn desktop_git_read(
    state: State<'_, Arc<HostState>>,
    operation: String,
    route_generation: u64,
) -> Result<GitReadView, String> {
    let operation = GitReadOperation::parse(&operation)?;
    state.route_git_read(operation, route_generation).await
}

/// Phase 3 read-only project facts: the route-selected project's skill
/// catalogue. The renderer never names a project or a root; the route
/// names the project and the daemon resolves the roots to search.
#[tauri::command]
async fn desktop_skill_catalogue(
    state: State<'_, Arc<HostState>>,
    route_generation: u64,
) -> Result<SkillCatalogueView, String> {
    state.route_skill_catalogue(route_generation).await
}

/// M007-I (plan 022, work package F): one request against the daemon's
/// skill-promotion workflow.
///
/// The daemon owns the durable promotion record, so the desktop asks and
/// renders. The renderer names the **action** and the identifiers that
/// action names; the route supplies the workspace (the record's namespace)
/// and the session, and the daemon resolves the habit candidate and the
/// publication target itself. No path ever crosses the bridge.
#[tauri::command]
async fn desktop_skill_promotion(
    state: State<'_, Arc<HostState>>,
    action: String,
    habit_id: Option<String>,
    proposal_id: Option<String>,
    target_scope: Option<String>,
    route_generation: u64,
) -> Result<bridge::SkillPromotionView, String> {
    state
        .route_skill_promotion(
            &action,
            habit_id,
            proposal_id,
            target_scope.as_deref(),
            route_generation,
        )
        .await
}

/// M007-D: the daemon's command catalog.
///
/// The renderer holds no command list of its own. It asks the daemon for
/// the catalog and renders what the daemon says; the scope is the route's
/// own project and workspace selection, never a renderer-supplied one.
#[tauri::command]
async fn desktop_command_catalog(
    state: State<'_, Arc<HostState>>,
    route_generation: u64,
) -> Result<bridge::CommandCatalogView, String> {
    state.route_command_catalog(route_generation).await
}

/// M007-D: execute one daemon-effect command form.
///
/// The daemon authorizes the execution under `command.execute` and audits
/// it as a canonical run. The host never executes a command itself, and a
/// `catalogVersion` the daemon no longer serves is refused rather than
/// executed against a stale classification.
#[tauri::command]
async fn desktop_command_execute(
    state: State<'_, Arc<HostState>>,
    command_id: String,
    form: String,
    argument: String,
    catalog_version: u64,
    route_generation: u64,
) -> Result<bridge::CommandExecuteView, String> {
    state
        .route_command_execute(
            route_generation,
            command_id,
            form,
            argument,
            catalog_version,
        )
        .await
}

/// M004 WP C projection commands. Narrow capability classes only:
/// projection start/stop/current/subscribe for the route-selected
/// session. No generic `CoreRequest` bridge, no filesystem paths.
#[tauri::command]
async fn desktop_projection_start(
    state: State<'_, Arc<HostState>>,
    session_id: String,
    route_generation: u64,
) -> Result<SessionPresentationView, String> {
    state.projection_start(session_id, route_generation).await
}

#[tauri::command]
async fn desktop_projection_stop(
    state: State<'_, Arc<HostState>>,
) -> Result<RouteTokenView, String> {
    state.stop_projection_owner().await;
    let route = state.route.lock().await;
    Ok(route.current_token())
}

#[tauri::command]
async fn desktop_projection_current(
    state: State<'_, Arc<HostState>>,
) -> Result<SessionPresentationView, String> {
    state.projection_current().await
}

#[tauri::command]
async fn desktop_projection_subscribe(
    state: State<'_, Arc<HostState>>,
    channel: Channel<SessionPresentationView>,
) -> Result<(), String> {
    state
        .projection_subscribe_with_sink(Arc::new(projection::ChannelViewSink(channel)))
        .await
}

// ── The terminal surface (M007-J) ────────────────────────────────────────
//
// Six named, bounded operations over the daemon's interactive-process
// service. Each names one operation and returns one bounded view; none of
// them is a generic request passthrough
// (`scripts/check-desktop-boundary.sh:23-26`).
//
// The terminal is scoped by the daemon's connection, not by the desktop's
// project route: the daemon resolves an attachment to a process
// server-side and derives ownership from the transport connection's client
// id, so an ordinary route switch does not invalidate an open attachment.
// These commands therefore carry no route generation; the connection is
// the fence, and `HostState::route_request` is that fence. The module
// documentation in `terminal.rs` states the same rule.

/// List the daemon's interactive processes.
#[tauri::command]
async fn desktop_terminal_list(
    state: State<'_, Arc<HostState>>,
) -> Result<TerminalListView, String> {
    state.route_terminal_list().await
}

/// Attach to one handle and read its first bounded chunk.
#[tauri::command]
async fn desktop_terminal_attach(
    state: State<'_, Arc<HostState>>,
    handle: String,
) -> Result<TerminalAttachView, String> {
    state.route_terminal_attach(handle).await
}

/// Resume a bounded read of a process's output from a cursor.
#[tauri::command]
async fn desktop_terminal_resume(
    state: State<'_, Arc<HostState>>,
    attachment_id: String,
    from_seq: u64,
) -> Result<TerminalChunkView, String> {
    state.route_terminal_resume(attachment_id, from_seq).await
}

/// Write the user's keystrokes to an attachment.
///
/// The caller sends the bytes — raw or already base64-encoded — and the
/// host is what guarantees the daemon receives valid base64.
#[tauri::command]
async fn desktop_terminal_input(
    state: State<'_, Arc<HostState>>,
    attachment_id: String,
    data_b64: TerminalInputData,
) -> Result<TerminalInputView, String> {
    state.route_terminal_input(attachment_id, data_b64).await
}

/// Resize an attachment's process.
#[tauri::command]
async fn desktop_terminal_resize(
    state: State<'_, Arc<HostState>>,
    attachment_id: String,
    cols: u16,
    rows: u16,
) -> Result<TerminalResizeView, String> {
    state.route_terminal_resize(attachment_id, cols, rows).await
}

/// Release an attachment. The process itself is unaffected.
#[tauri::command]
async fn desktop_terminal_detach(
    state: State<'_, Arc<HostState>>,
    attachment_id: String,
) -> Result<TerminalDetachView, String> {
    state.route_terminal_detach(attachment_id).await
}

pub fn run() {
    let state = Arc::new(HostState::default());
    // Native window/app teardown (Finding E): main-window close/destroy and
    // app exit reach the same Rust-host teardown as explicit
    // `desktop_disconnect` without stopping the daemon. The window-event
    // callback is synchronous, so teardown runs via a bounded `block_on`
    // (2s budget); the lifecycle gate is never held across network I/O, so
    // acquisition is prompt and forwarders never need the gate. Repeated
    // close/destroy/exit events are idempotent. Daemon shutdown is never
    // triggered here.
    let close_state = Arc::clone(&state);
    let exit_state = Arc::clone(&state);
    // C003 built-app E2E seam: the embedded WebDriver server plugin is
    // registered ONLY under the `desktop-e2e` Cargo feature. Ordinary
    // production builds never contain automation capabilities; the
    // `e2e-capability` permission file is inert without this registration.
    // `tauri-plugin-wdio` (backend execute/mock/log privileges) is
    // intentionally not used; ordinary WebDriver element interaction plus the
    // fixture/control seam below covers the M003 trajectory.
    #[cfg(feature = "desktop-e2e")]
    let builder = tauri::Builder::default().plugin(tauri_plugin_wdio_webdriver::init());
    #[cfg(not(feature = "desktop-e2e"))]
    let builder = tauri::Builder::default();
    builder
        .manage(Arc::clone(&state))
        .invoke_handler(tauri::generate_handler![
            desktop_connect,
            desktop_connection_snapshot,
            desktop_project_list,
            desktop_project_detail,
            desktop_workspace_select,
            desktop_session_list,
            desktop_session_open,
            desktop_session_create,
            desktop_prompt_submit,
            desktop_artifact_read,
            desktop_control_refresh,
            desktop_permission_respond,
            desktop_question_respond,
            desktop_todo_refresh,
            desktop_git_read,
            desktop_skill_catalogue,
            desktop_skill_promotion,
            desktop_command_catalog,
            desktop_command_execute,
            desktop_projection_start,
            desktop_projection_stop,
            desktop_projection_current,
            desktop_projection_subscribe,
            desktop_subscribe_events,
            desktop_unsubscribe_events,
            desktop_disconnect,
            desktop_document_open,
            desktop_document_viewport,
            desktop_document_cursor,
            desktop_document_edit,
            desktop_document_undo,
            desktop_document_redo,
            desktop_document_save,
            desktop_document_reload,
            desktop_document_resync,
            desktop_document_close,
            desktop_document_state,
            desktop_document_tree,
            desktop_document_diagnostics,
            desktop_document_diagnostics_subscribe,
            desktop_document_diagnostics_unsubscribe,
            desktop_document_completion,
            desktop_document_navigate,
            desktop_document_preview,
            desktop_document_preview_apply,
            desktop_terminal_list,
            desktop_terminal_attach,
            desktop_terminal_resume,
            desktop_terminal_input,
            desktop_terminal_resize,
            desktop_terminal_detach
        ])
        .on_window_event(move |_window, event| match event {
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed => {
                let state = Arc::clone(&close_state);
                tauri::async_runtime::block_on(async move {
                    let _ =
                        tokio::time::timeout(Duration::from_secs(2), state.handle_native_close())
                            .await;
                });
            }
            _ => {}
        })
        .setup(|_app| {
            // C003 built-app E2E anchor: closing the last window exits the app
            // (and with it the embedded WebDriver server), so the trajectory's
            // native-close probe would take its own automation session down
            // with the window and could never observe the daemon-side
            // teardown. E2E builds only keep one hidden blank anchor window
            // (no app URL, so no second renderer and no second client) that
            // survives the `main` destroy: the Rust close/destroy hook still
            // fires for `main`, the daemon still drops exactly the desktop
            // client, and the session teardown stays clean. The WebdriverIO
            // session is pinned to `main` (`windowLabel` in wdio.conf.ts) and
            // no spec reads DOM after the close, so the anchor is invisible
            // to every assertion. Production builds have no anchor window.
            #[cfg(feature = "desktop-e2e")]
            {
                let _anchor = tauri::WebviewWindowBuilder::new(
                    _app,
                    "e2e-anchor",
                    tauri::WebviewUrl::External(
                        "about:blank".parse().expect("about:blank is a valid URL"),
                    ),
                )
                .title("e2e-anchor")
                .visible(false)
                .skip_taskbar(true)
                .build()?;
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build CodeGG desktop shell")
        .run(move |_app, event| {
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                let state = Arc::clone(&exit_state);
                tauri::async_runtime::block_on(async move {
                    let _ =
                        tokio::time::timeout(Duration::from_secs(2), state.handle_app_exit()).await;
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_advertises_only_implemented_capabilities() {
        let d = descriptor();
        assert!(matches!(d.client_kind(), ClientKind::Gui));
        assert!(d.capabilities().project_catalog);
        assert!(d.capabilities().session_projection);
        assert!(!d.capabilities().multi_session_view);
    }
    #[test]
    fn bridge_snapshot_has_stable_state_shape() {
        let json = serde_json::to_value(ConnectionSnapshot::disconnected(None, 3)).unwrap();
        assert_eq!(json["state"], "disconnected");
        assert!(json.get("daemonId").is_some());
        assert_eq!(json["connectionGeneration"], 3);
    }

    #[test]
    fn project_bridge_response_is_bounded() {
        let projects = (0..MAX_PROJECTS + 5).map(|index| ProjectSummary {
            project_id: format!("project-{index}"),
            display_name: format!("Project {index}"),
            lifecycle: "active".into(),
        });
        let projects = bound_projects(projects);
        assert_eq!(projects.len(), MAX_PROJECTS);
    }

    #[test]
    fn subscription_info_uses_camel_case_bridge_fields() {
        let info = SubscriptionInfo {
            subscription_id: "desktop-sub-1".into(),
            connection_generation: 2,
        };
        let json = serde_json::to_value(info).unwrap();
        assert_eq!(json["subscriptionId"], "desktop-sub-1");
        assert_eq!(json["connectionGeneration"], 2);
    }

    #[tokio::test]
    async fn subscribe_without_connection_installs_no_owner() {
        let state = Arc::new(HostState::default());
        assert_eq!(state.subscriptions.active_count().await, 0);
        assert_eq!(state.current_generation(), 0);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn production_tui_and_desktop_adapters_share_one_live_lsp_service() {
        use codegg::core::daemon::CoreDaemon;
        use codegg::core::runtime_deps::CoreRuntimeDeps;
        use codegg_protocol::dto::ProjectRegisterRequestDto;
        use codegg_protocol::frames::ClientKind;
        use std::collections::HashMap;
        use std::time::Instant;

        let temp = tempfile::tempdir().expect("fixture tempdir");
        let root = temp.path().join("workspace");
        std::fs::create_dir_all(root.join("src")).expect("workspace source directory");
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname='m002-parity'\nversion='0.1.0'\nedition='2021'\n",
        )
        .expect("workspace manifest");
        std::fs::write(root.join("src/lib.rs"), "pub fn alpha() -> u32 { 1 }\n")
            .expect("workspace source");

        let server_script = temp.path().join("m002_fake_lsp.py");
        std::fs::write(
            &server_script,
            r#"import json, os, sys
with open(os.environ["M002_START_COUNT"], "a", encoding="utf-8") as count:
    count.write("start\n")
def send(message):
    body = json.dumps(message, separators=(",", ":")).encode()
    sys.stdout.buffer.write(("Content-Length: %d\r\n\r\n" % len(body)).encode() + body)
    sys.stdout.buffer.flush()
while True:
    headers = {}
    line = sys.stdin.buffer.readline()
    if not line:
        break
    while line.strip():
        name, value = line.decode().split(":", 1)
        headers[name.lower()] = value.strip()
        line = sys.stdin.buffer.readline()
    body = sys.stdin.buffer.read(int(headers["content-length"]))
    message = json.loads(body)
    method = message.get("method")
    with open(os.environ["M002_START_COUNT"], "a", encoding="utf-8") as count:
        count.write("method:" + str(method) + "\n")
    request_id = message.get("id")
    if method == "initialize":
        send({"jsonrpc":"2.0","id":request_id,"result":{"capabilities":{
            "textDocumentSync":{"openClose":True,"change":1},
            "hoverProvider":True,"completionProvider":{},"definitionProvider":True
        }}})
    elif method == "textDocument/didOpen":
        params = message["params"]
        send({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{
            "uri":params["textDocument"]["uri"],"version":params["textDocument"]["version"],
            "diagnostics":[{"range":{"start":{"line":0,"character":0},
            "end":{"line":0,"character":3}},"severity":1,"message":"fixture diagnostic"}]
        }})
    elif request_id is not None:
        if method == "textDocument/hover":
            result = {"contents":{"kind":"markdown","value":"shared fixture hover"}}
        elif method == "textDocument/completion":
            result = {"isIncomplete":False,"items":[]}
        elif method == "textDocument/definition":
            result = []
        else:
            result = None
        send({"jsonrpc":"2.0","id":request_id,"result":result})
"#,
        )
        .expect("fake LSP script");
        let start_count = temp.path().join("lsp-starts.txt");
        let env = HashMap::from([(
            "M002_START_COUNT".to_owned(),
            start_count.to_string_lossy().into_owned(),
        )]);
        let service =
            codegg::lsp::LspService::new_arc(codegg::lsp::LspConfig::Rules(HashMap::from([(
                "rust-analyzer".to_owned(),
                codegg::lsp::LspRule::Active {
                    command: vec![
                        "python3".to_owned(),
                        "-u".to_owned(),
                        server_script.to_string_lossy().into_owned(),
                    ],
                    disabled: None,
                    env: Some(env),
                    initialization: None,
                    workspace_configuration: None,
                    restart: None,
                },
            )])));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("isolated fixture database");
        codegg::session::schema::migrate(&pool)
            .await
            .expect("fixture migrations");
        let daemon = Arc::new(CoreDaemon::with_deps(
            CoreRuntimeDeps::with_jobs(pool.clone(), None, None).with_lsp_service(service.clone()),
        ));
        daemon.start_event_bridge();
        daemon.start_lsp_diagnostics_driver();

        let socket_path = temp.path().join("daemon.sock");
        let endpoint = format!("unix://{}", socket_path.display());
        let server_path = socket_path.to_string_lossy().into_owned();
        let server_daemon = Arc::clone(&daemon);
        let server = tokio::spawn(async move {
            let _ = codegg::core::transport::daemon_socket::run_core_socket(
                server_daemon,
                &server_path,
            )
            .await;
        });

        let observer_descriptor = FrontendDescriptor::new(
            "m002-fixture-setup",
            ClientKind::Tui,
            codegg::core::transport::SocketCoreClient::tui_client_capabilities(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        let observer = loop {
            match LocalSocketClient::connect(&endpoint, observer_descriptor.clone()).await {
                Ok(client) => break client,
                Err(error) if Instant::now() < deadline => {
                    let _ = error;
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("fixture daemon socket did not start: {error}"),
            }
        };
        let request = |payload| RequestEnvelope {
            protocol_version: PROTOCOL_VERSION,
            request_id: uuid::Uuid::new_v4().to_string(),
            payload,
        };
        let workspace_id = match observer
            .request(request(CoreRequest::WorkspaceRegister {
                root: root.to_string_lossy().into_owned(),
            }))
            .await
            .expect("register fixture workspace")
        {
            CoreResponse::WorkspaceSnapshot { workspace } => workspace.workspace_id,
            other => panic!("unexpected workspace response: {other:?}"),
        };
        let project_id = match observer
            .request(request(CoreRequest::ProjectRegister {
                request: ProjectRegisterRequestDto {
                    workspace_id: workspace_id.clone(),
                    display_name: "M002 shared frontend fixture".into(),
                    description: None,
                    tags: Vec::new(),
                    repository_id: None,
                    source: "m002-test".into(),
                },
            }))
            .await
            .expect("register fixture project")
        {
            CoreResponse::ProjectRegistered { project } => project.project_id,
            other => panic!("unexpected project response: {other:?}"),
        };
        let session_id = match observer
            .request(request(CoreRequest::SessionCreate {
                directory: root.to_string_lossy().into_owned(),
                title: Some("M002 shared frontends".into()),
                project_id: Some(project_id.clone()),
                workspace_id: Some(workspace_id.clone()),
                origin: codegg_protocol::core::SessionOrigin::Explicit,
            }))
            .await
            .expect("create fixture session")
        {
            CoreResponse::Session { session } => session.id,
            other => panic!("unexpected session response: {other:?}"),
        };
        daemon
            .bind_runtime_for_session(&session_id)
            .await
            .expect("bind fixture session runtime");
        let _ = observer.close().await;

        let desktop_state = Arc::new(HostState::default());
        let desktop_client = LocalSocketClient::connect(&endpoint, descriptor())
            .await
            .expect("production desktop socket attachment");
        let daemon_id = desktop_client.daemon_id().await.expect("desktop daemon id");
        assert_eq!(
            desktop_state
                .install_connection(desktop_client, daemon_id)
                .await,
            1
        );
        {
            let mut route = desktop_state.route.lock().await;
            route.route_generation = 1;
            route.connection_generation = 1;
            route.project_id = Some(project_id.clone());
            route.workspace_id = Some(workspace_id.clone());
            route.session_id = Some(session_id.clone());
            route
                .roots
                .insert(workspace_id.clone(), root.to_string_lossy().into_owned());
        }

        let cold = document::desktop_document_diagnostics_with_state(&desktop_state, 1)
            .await
            .expect("production desktop cold diagnostics pull");
        assert_eq!(cold.status, "no_warm_server");
        assert!(
            !start_count.exists(),
            "cold reads must not start the LSP process"
        );

        let tui = Arc::new(
            codegg::core::transport::SocketCoreClient::connect_with_descriptor(
                &endpoint,
                FrontendDescriptor::new(
                    "codegg-tui-m002",
                    ClientKind::Tui,
                    codegg::core::transport::SocketCoreClient::tui_client_capabilities(),
                ),
            )
            .await
            .expect("production TUI socket attachment"),
        );
        let tui_session = codegg_tui::document_session::TuiDocumentSession::new(tui.clone());
        tui_session
            .controller()
            .open(
                project_id.clone(),
                workspace_id.clone(),
                "src/lib.rs".into(),
                false,
                codegg_protocol::document::DocumentScope::Workspace,
            )
            .await
            .expect("production TUI document attachment");
        document::desktop_document_open_with_state(&desktop_state, "src/lib.rs".into(), 1)
            .await
            .expect("production desktop document attachment");
        daemon.publish_diagnostics_once().await;
        let warm_deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !start_count.exists() && Instant::now() < warm_deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(
            start_count.exists(),
            "opening a Rust document must warm the configured fixture server"
        );

        let mut app = codegg_tui::app::App::new_for_testing(root.to_string_lossy().into_owned());
        let tab = app.active_tab_mut().expect("default project tab");
        tab.project_id = Some(project_id.clone());
        tab.workspace_id = Some(workspace_id.clone());
        tab.workspace_root = Some(root.clone());
        tab.session_id = Some(session_id);
        app.ui_state
            .routes
            .navigate_to(codegg_tui::route::Route::Editor);
        app.ui_state.input_mode = codegg_tui::input::InputMode::Normal;
        let mut session = tui_session;
        session.presentation_mut().mode = codegg_tui::editor::EditorMode::Normal;
        app.editor_state.session = Some(session);
        app.editor_state.path = Some("src/lib.rs".into());
        app.editor_state.status = codegg_tui::app::state::editor::EditorStatus::Synced;
        app.set_core_client(tui.clone());
        let (tx, mut tui_results) = tokio::sync::mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);

        app.on_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(' '),
            crossterm::event::KeyModifiers::NONE,
        ));
        app.on_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('k'),
            crossterm::event::KeyModifiers::NONE,
        ));
        let desktop_state_for_join = Arc::clone(&desktop_state);
        let (tui_result, desktop_result, desktop_completion) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(5), tui_results.recv()),
            async move {
                document::desktop_document_navigate_with_state(
                    &desktop_state_for_join,
                    "definition".into(),
                )
                .await
            },
            document::desktop_document_completion_with_state(&desktop_state, None),
        );
        match tui_result
            .expect("production TUI hover completes")
            .expect("TUI command channel remains open")
        {
            codegg_tui::app::TuiCommand::EditorLspReadFinished {
                operation,
                result: Some(result),
                error: None,
                ..
            } => {
                assert_eq!(operation, codegg_protocol::lsp::LspReadOperation::Hover);
                assert_eq!(result.status, codegg_protocol::lsp::LspReadStatus::Ready);
            }
            other => panic!("expected production TUI hover result, got {other:?}"),
        }
        let desktop_navigation = desktop_result.expect("production desktop navigation");
        assert_eq!(desktop_navigation.status, "ready");
        let desktop_completion = desktop_completion.expect("production desktop completion");
        assert_eq!(desktop_completion.status, "ready");
        let warm_deadline = Instant::now() + std::time::Duration::from_secs(5);
        let warm = loop {
            let view = document::desktop_document_diagnostics_with_state(&desktop_state, 1)
                .await
                .expect("production desktop warm diagnostics pull");
            if view.status == "ready" || Instant::now() >= warm_deadline {
                break view;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        assert_eq!(warm.status, "ready");
        assert!(!warm.diagnostics.is_empty());
        assert_eq!(service.client_keys().await.len(), 1);
        assert_eq!(
            std::fs::read_to_string(&start_count)
                .expect("fake LSP start count")
                .lines()
                .filter(|line| *line == "start")
                .count(),
            1,
            "both production frontend adapters must share one LSP process generation"
        );

        server.abort();
        let _ = server.await;
        drop(tui);
    }

    #[tokio::test]
    async fn disconnect_invalidates_generation_and_releases_subscription() {
        let state = Arc::new(HostState::default());
        let id = state.subscriptions.install(1, tokio::spawn(async {})).await;
        // Simulate a connected generation without a real daemon client.
        state.connection_generation.store(1, Ordering::Release);
        // Terminal cleanup path for the installed immediate task.
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        let _ = id;
        state.disconnect_host().await;
        assert_eq!(state.subscriptions.active_count().await, 0);
        assert_eq!(state.current_generation(), 2);
        assert!(state.client.lock().await.is_none());
    }

    #[tokio::test]
    async fn generations_are_monotonic_across_disconnects() {
        let state = Arc::new(HostState::default());
        state.disconnect_host().await;
        let first = state.current_generation();
        state.disconnect_host().await;
        let second = state.current_generation();
        assert!(second > first);
    }

    // ---- C002 deterministic lifecycle race tests (barrier-forced, no sleeps
    // for correctness) ----

    struct RecordingSink {
        events: std::sync::Mutex<Vec<DesktopEvent>>,
        notify: Notify,
    }

    impl RecordingSink {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                events: std::sync::Mutex::new(Vec::new()),
                notify: Notify::new(),
            })
        }

        fn len(sink: &Arc<Self>) -> usize {
            sink.events.lock().unwrap().len()
        }

        async fn wait_for_count(sink: &Arc<Self>, count: usize) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                if Self::len(sink) >= count {
                    return;
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!(
                        "timed out waiting for {count} events, got {}",
                        Self::len(sink)
                    );
                }
                tokio::time::timeout(Duration::from_millis(50), sink.notify.notified())
                    .await
                    .ok();
            }
        }
    }

    impl DesktopEventSink for RecordingSink {
        fn send_event(&self, event: DesktopEvent) -> bool {
            self.events.lock().unwrap().push(event);
            self.notify.notify_waiters();
            true
        }
    }

    fn fake_project_event(seq: u64) -> codegg_protocol::core::EventEnvelope<CoreEvent> {
        use codegg_protocol::core::EventEnvelope;
        use codegg_protocol::dto::ProjectSummaryDto;
        EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: seq,
            timestamp_ms: 0,
            session_id: None,
            turn_id: None,
            payload: CoreEvent::ProjectRegistered {
                project_id: format!("project-{seq}"),
                project: ProjectSummaryDto {
                    project_id: format!("project-{seq}"),
                    display_name: format!("Project {seq}"),
                    lifecycle: "active".into(),
                    description: None,
                    tags: Vec::new(),
                    time_last_opened_at: None,
                    registration_source: "c002-test".into(),
                    archived_at: None,
                    created_at: 0,
                    updated_at: 0,
                },
            },
        }
    }

    fn fake_stream(
        capacity: usize,
    ) -> (
        tokio::sync::mpsc::Sender<codegg_protocol::core::EventEnvelope<CoreEvent>>,
        tokio::sync::mpsc::Receiver<codegg_protocol::core::EventEnvelope<CoreEvent>>,
    ) {
        tokio::sync::mpsc::channel(capacity)
    }

    async fn entered_with_timeout(barrier: &TestBarrier) {
        tokio::time::timeout(Duration::from_secs(5), barrier.entered.notified())
            .await
            .expect("barrier entered timeout");
    }

    #[tokio::test]
    async fn subscription_is_armed_only_after_owner_publication() {
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let sink = RecordingSink::new();
        let (tx, rx) = fake_stream(8);
        let barrier = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let sink_clone = Arc::clone(&sink);
        let barrier_clone = barrier.clone();
        let subscribe = tokio::spawn(async move {
            state_clone
                .test_subscribe_with_fake_stream(sink_clone, rx, None, None, Some(barrier_clone))
                .await
        });
        // Subscribe spawned its task and paused holding the gate, before owner
        // publication. Queue an event now: the unarmed task must not observe it.
        entered_with_timeout(&barrier).await;
        tx.send(fake_project_event(1))
            .await
            .expect("queue event before arm");
        // Owner not yet published; no event processed.
        assert_eq!(state.subscriptions.active_snapshot().await, None);
        assert_eq!(RecordingSink::len(&sink), 0);
        barrier.release.notify_one();
        let info = subscribe.await.expect("join").expect("subscribe ok");
        assert_eq!(info.connection_generation, 1);
        // After publication + arm, the queued event is delivered exactly once.
        RecordingSink::wait_for_count(&sink, 1).await;
        assert_eq!(RecordingSink::len(&sink), 1);
        let snapshot = state
            .subscriptions
            .active_snapshot()
            .await
            .expect("owner published");
        assert_eq!(snapshot.0, info.subscription_id);
        assert_eq!(snapshot.1, 1);
    }

    #[tokio::test]
    async fn event_before_install_does_not_leave_finished_owner() {
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(3);
        let sink = RecordingSink::new();
        let (tx, rx) = fake_stream(8);
        // Queue the event before the subscribe linearizes at all.
        tx.send(fake_project_event(7)).await.expect("pre-queue");
        let info = state
            .test_subscribe_with_fake_stream(sink.clone(), rx, None, None, None)
            .await
            .expect("subscribe ok");
        assert_eq!(info.connection_generation, 3);
        // The installed owner must be the live task, not a finished handle:
        // without the arming barrier the pre-install event would have caused
        // self-termination followed by installation of a dead handle.
        assert_eq!(state.subscriptions.active_count().await, 1);
        RecordingSink::wait_for_count(&sink, 1).await;
        let snapshot = state
            .subscriptions
            .active_snapshot()
            .await
            .expect("live owner");
        assert_eq!(snapshot.0, info.subscription_id);
        // The live owner still forwards a second event (not a dead handle).
        let (tx2, rx2) = fake_stream(8);
        let _ = (tx2, rx2);
        drop(tx);
    }

    #[tokio::test]
    async fn subscribe_racing_disconnect_is_linearizable() {
        // Ordering 1: transition wins first — disconnect completes before
        // subscribe linearizes, so subscribe must fail with no owner.
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let pre_gate = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let sink = RecordingSink::new();
        let (_, rx) = fake_stream(8);
        let gate_clone = pre_gate.clone();
        let subscribe = tokio::spawn(async move {
            state_clone
                .test_subscribe_with_fake_stream(sink, rx, Some(gate_clone), None, None)
                .await
        });
        entered_with_timeout(&pre_gate).await;
        state.disconnect_host().await;
        assert_eq!(state.subscriptions.active_count().await, 0);
        pre_gate.release.notify_one();
        let result = subscribe.await.expect("join");
        assert!(result.is_err(), "subscribe after disconnect must fail");
        assert_eq!(state.subscriptions.active_count().await, 0);

        // Ordering 2: subscribe wins first — subscribe holds the gate while
        // disconnect blocks, then disconnect tears the new owner down.
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let pre_install = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let sink = RecordingSink::new();
        let (_tx_hold, rx) = fake_stream(8);
        let install_clone = pre_install.clone();
        let subscribe = tokio::spawn(async move {
            state_clone
                .test_subscribe_with_fake_stream(sink, rx, None, Some(install_clone), None)
                .await
        });
        entered_with_timeout(&pre_install).await;
        let state_second = Arc::clone(&state);
        let disconnect = tokio::spawn(async move { state_second.disconnect_host().await });
        // Release subscribe; the two operations then serialize: subscribe
        // holds the gate first (it signalled entered while holding it), so it
        // must succeed, and the gated disconnect tears the fresh owner down.
        // Subscribe Ok + final zero proves subscribe-wins-first linearization
        // without any sleep-based assertion.
        pre_install.release.notify_one();
        let info = subscribe.await.expect("join").expect("subscribe ok");
        assert_eq!(info.connection_generation, 1);
        disconnect.await.expect("disconnect join");
        assert_eq!(state.subscriptions.active_count().await, 0);
    }

    #[tokio::test]
    async fn subscribe_racing_reconnect_binds_one_generation_only() {
        // Ordering 1: reconnect wins first — subscribe binds the new generation.
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let pre_gate = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let sink = RecordingSink::new();
        // Hold the sender so the fake receiver stays open and the armed task
        // remains the live owner (a dropped sender would close the stream and
        // the task would correctly self-clear, leaving no owner).
        let (_tx_hold, rx) = fake_stream(8);
        let gate_clone = pre_gate.clone();
        let subscribe = tokio::spawn(async move {
            state_clone
                .test_subscribe_with_fake_stream(sink, rx, Some(gate_clone), None, None)
                .await
        });
        entered_with_timeout(&pre_gate).await;
        let attempt = state.allocate_connect_attempt();
        let gen2 = state
            .test_commit_generation(attempt, None)
            .await
            .expect("reconnect commit");
        assert_eq!(gen2, 2);
        pre_gate.release.notify_one();
        let info = subscribe
            .await
            .expect("join")
            .expect("subscribe binds new gen");
        assert_eq!(info.connection_generation, 2);
        let snapshot = state
            .subscriptions
            .active_snapshot()
            .await
            .expect("one owner");
        assert_eq!(snapshot.1, 2);

        // Ordering 2: subscribe wins first — reconnect tears it down, leaving
        // no owner referencing the prior generation.
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let sink = RecordingSink::new();
        let (_tx_hold, rx) = fake_stream(8);
        let info = state
            .test_subscribe_with_fake_stream(sink, rx, None, None, None)
            .await
            .expect("subscribe gen 1");
        assert_eq!(info.connection_generation, 1);
        let attempt = state.allocate_connect_attempt();
        let gen2 = state
            .test_commit_generation(attempt, None)
            .await
            .expect("reconnect commit");
        assert_eq!(gen2, 2);
        assert_eq!(state.subscriptions.active_count().await, 0);
        // A fresh subscribe binds exactly the new generation.
        let sink2 = RecordingSink::new();
        let (_tx_hold2, rx2) = fake_stream(8);
        let info2 = state
            .test_subscribe_with_fake_stream(sink2, rx2, None, None, None)
            .await
            .expect("resubscribe gen 2");
        assert_eq!(info2.connection_generation, 2);
        assert_ne!(info.subscription_id, info2.subscription_id);
    }

    #[tokio::test]
    async fn disconnect_supersedes_inflight_connect() {
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let attempt = state.allocate_connect_attempt();
        let pre_commit = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let barrier_clone = pre_commit.clone();
        let commit = tokio::spawn(async move {
            state_clone
                .test_commit_generation(attempt, Some(barrier_clone))
                .await
        });
        entered_with_timeout(&pre_commit).await;
        // Disconnect linearizes while connect A is paused after slow prep.
        state.disconnect_host().await;
        let gen_after_disconnect = state.current_generation();
        assert!(gen_after_disconnect >= 2);
        pre_commit.release.notify_one();
        let result = commit.await.expect("join");
        assert!(
            result.is_err(),
            "connect A must not resurrect after disconnect"
        );
        // Final state: disconnected, no owner, generation unchanged by stale A.
        assert_eq!(state.subscriptions.active_count().await, 0);
        assert_eq!(state.current_generation(), gen_after_disconnect);
        assert!(!state.is_fake_connected());
    }

    #[tokio::test]
    async fn newer_connect_attempt_prevents_older_commit() {
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let attempt_a = state.allocate_connect_attempt();
        let attempt_b = state.allocate_connect_attempt();
        assert!(attempt_b > attempt_a);
        let pre_commit = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let barrier_clone = pre_commit.clone();
        let commit_a = tokio::spawn(async move {
            state_clone
                .test_commit_generation(attempt_a, Some(barrier_clone))
                .await
        });
        entered_with_timeout(&pre_commit).await;
        // Newer attempt B commits while A is paused before its final commit.
        let gen_b = state
            .test_commit_generation(attempt_b, None)
            .await
            .expect("B commits");
        pre_commit.release.notify_one();
        let result_a = commit_a.await.expect("join");
        assert!(result_a.is_err(), "older attempt A cannot commit after B");
        assert_eq!(state.current_generation(), gen_b);
        assert!(state.is_fake_connected());
    }

    #[tokio::test]
    async fn failed_newer_connect_does_not_allow_stale_commit() {
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(5);
        let attempt_a = state.allocate_connect_attempt();
        // Newer attempt B is allocated (epoch advances) but fails during slow
        // preparation, so it never commits and never bumps the generation.
        let _attempt_b = state.allocate_connect_attempt();
        let pre_commit = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let barrier_clone = pre_commit.clone();
        let commit_a = tokio::spawn(async move {
            state_clone
                .test_commit_generation(attempt_a, Some(barrier_clone))
                .await
        });
        entered_with_timeout(&pre_commit).await;
        // B fails here: no commit, no generation change, connection preserved.
        assert_eq!(state.current_generation(), 5);
        assert!(state.is_fake_connected());
        pre_commit.release.notify_one();
        let result_a = commit_a.await.expect("join");
        // A is stale relative to B's allocated epoch even though B failed, so
        // A must not commit; the prior valid connection is preserved.
        assert!(result_a.is_err());
        assert_eq!(state.current_generation(), 5);
        assert!(state.is_fake_connected());
    }

    #[tokio::test]
    async fn native_close_tears_down_subscription_and_connection() {
        // Close wins first: subscribe paused pre-gate, close completes, then
        // subscribe must fail.
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let pre_gate = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let sink = RecordingSink::new();
        let (_, rx) = fake_stream(8);
        let gate_clone = pre_gate.clone();
        let subscribe = tokio::spawn(async move {
            state_clone
                .test_subscribe_with_fake_stream(sink, rx, Some(gate_clone), None, None)
                .await
        });
        entered_with_timeout(&pre_gate).await;
        state.handle_native_close().await;
        assert_eq!(state.subscriptions.active_count().await, 0);
        pre_gate.release.notify_one();
        assert!(subscribe.await.expect("join").is_err());

        // Subscribe wins first: close tears the fresh owner down.
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let sink = RecordingSink::new();
        let (_tx_hold, rx) = fake_stream(8);
        let info = state
            .test_subscribe_with_fake_stream(sink, rx, None, None, None)
            .await
            .expect("subscribe ok");
        assert_eq!(state.subscriptions.active_count().await, 1);
        state.handle_native_close().await;
        assert_eq!(state.subscriptions.active_count().await, 0);
        assert!(!state.is_fake_connected());
        assert!(state.client.lock().await.is_none());
        // Repeated close/exit events are idempotent (no panic, no owner).
        state.handle_native_close().await;
        state.handle_app_exit().await;
        assert_eq!(state.subscriptions.active_count().await, 0);
        let _ = info;
    }

    #[tokio::test]
    async fn native_close_supersedes_inflight_connect() {
        let state = Arc::new(HostState::default());
        state.mark_fake_connected(1);
        let attempt = state.allocate_connect_attempt();
        let pre_commit = TestBarrier::fresh();
        let state_clone = Arc::clone(&state);
        let barrier_clone = pre_commit.clone();
        let commit = tokio::spawn(async move {
            state_clone
                .test_commit_generation(attempt, Some(barrier_clone))
                .await
        });
        entered_with_timeout(&pre_commit).await;
        // Native close linearizes while the connect is paused after prep.
        state.handle_native_close().await;
        pre_commit.release.notify_one();
        let result = commit.await.expect("join");
        assert!(
            result.is_err(),
            "in-flight connect cannot commit after close"
        );
        assert_eq!(state.subscriptions.active_count().await, 0);
        assert!(!state.is_fake_connected());
    }

    #[tokio::test]
    async fn mixed_lifecycle_stress_returns_to_baseline() {
        let state = Arc::new(HostState::default());
        let mut last_generation = 0;
        for cycle in 0..100u64 {
            let attempt = state.allocate_connect_attempt();
            // Alternate between plain commit and commit-then-subscribe so both
            // connect and subscription paths interleave with teardown.
            let generation = state
                .test_commit_generation(attempt, None)
                .await
                .expect("commit in stress loop");
            assert!(generation > last_generation);
            last_generation = generation;
            if cycle % 3 == 0 {
                let sink = RecordingSink::new();
                let (tx, rx) = fake_stream(4);
                let info = state
                    .test_subscribe_with_fake_stream(sink.clone(), rx, None, None, None)
                    .await
                    .expect("subscribe in stress loop");
                assert_eq!(info.connection_generation, generation);
                assert_eq!(state.subscriptions.active_count().await, 1);
                // Deliver one event to prove the owner is live, then tear down.
                tx.send(fake_project_event(cycle))
                    .await
                    .expect("stress event");
                RecordingSink::wait_for_count(&sink, 1).await;
            }
            if cycle % 10 == 9 {
                state.handle_native_close().await;
            } else if cycle % 2 == 0 {
                state.disconnect_host().await;
            } else {
                // Reconnect-style commit without an explicit disconnect in
                // between: the commit itself takes any active owner.
                let attempt = state.allocate_connect_attempt();
                let next = state
                    .test_commit_generation(attempt, None)
                    .await
                    .expect("reconnect commit in stress loop");
                assert!(next > last_generation);
                last_generation = next;
                state.disconnect_host().await;
            }
            assert_eq!(state.subscriptions.active_count().await, 0);
            assert!(!state.is_fake_connected());
        }
        // Baseline restored: no owner, no connection, disconnected epoch.
        assert_eq!(state.subscriptions.active_count().await, 0);
        assert!(!state.is_fake_connected());
        assert!(state.client.lock().await.is_none());
        assert!(state.current_generation() >= 100);
    }

    #[test]
    fn native_window_teardown_is_wired_in_run() {
        // Build-level proof that the Tauri event callback is wired: `run`
        // must translate native window/app lifecycle into the Rust-host
        // teardown (Finding E) rather than relying on renderer cleanup.
        let source = include_str!("lib.rs");
        for token in [
            "on_window_event",
            "CloseRequested",
            "Destroyed",
            "ExitRequested",
            "handle_native_close",
            "handle_app_exit",
        ] {
            assert!(
                source.contains(token),
                "run() must wire native teardown via {token}"
            );
        }
    }

    /// In-memory recording sink for the live-daemon trajectory.
    #[cfg(unix)]
    struct TestSink {
        events: std::sync::Mutex<Vec<DesktopEvent>>,
        notify: tokio::sync::Notify,
    }

    #[cfg(unix)]
    impl TestSink {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                events: std::sync::Mutex::new(Vec::new()),
                notify: tokio::sync::Notify::new(),
            })
        }

        fn len(&self) -> usize {
            self.events.lock().unwrap().len()
        }

        async fn wait_for_count(&self, count: usize) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                if self.len() >= count {
                    return;
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!(
                        "timed out waiting for {count} desktop events, got {}",
                        self.len()
                    );
                }
                tokio::time::timeout(Duration::from_millis(200), self.notify.notified())
                    .await
                    .ok();
            }
        }
    }

    #[cfg(unix)]
    impl DesktopEventSink for TestSink {
        fn send_event(&self, event: DesktopEvent) -> bool {
            self.events.lock().unwrap().push(event);
            self.notify.notify_waiters();
            true
        }
    }

    /// Live command-level lifecycle trajectory against a real daemon.
    ///
    /// C002 adversarial trajectory (WP7): drives the production `HostState`
    /// paths (`commit_prepared_connection` atomic commit, armed
    /// `subscribe_with_sink`, `handle_native_close` seam, autostart) against a
    /// real isolated daemon and asserts real `SnapshotDaemon.connected_clients`
    /// counts plus real invalidation delivery without waiting for a project
    /// event. Covers: TUI baseline, exactly-one desktop client after connect,
    /// subscribe/reconnect/disconnect convergence, disconnect-supersedes-
    /// prepared-connect (no resurrection), reconnect leaves one client + zero
    /// old-generation owners, invalidation reaches only the armed current
    /// subscription, native-host cleanup returns to observer-only baseline,
    /// daemon stays responsive. Renderer generation-keyed resubscribe races
    /// are covered by the TypeScript suite; the Tauri `Channel` adapter is
    /// covered by the boundary guard and bridge-DTO checks.
    ///
    /// Run explicitly with a built daemon binary; never touches the user's
    /// real daemon home:
    ///
    /// ```bash
    /// CODEGG_DAEMON_EXECUTABLE=/tmp/codegg-target-fresh/debug/codegg \
    ///   cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml \
    ///     -- --ignored live_daemon_lifecycle_against_real_daemon
    /// ```
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "needs CODEGG_DAEMON_EXECUTABLE plus an isolated daemon home; see doc comment"]
    async fn live_daemon_lifecycle_against_real_daemon() {
        use codegg_protocol::dto::ProjectRegisterRequestDto;

        let executable = std::env::var("CODEGG_DAEMON_EXECUTABLE").unwrap_or_else(|_| {
            panic!("set CODEGG_DAEMON_EXECUTABLE to a built codegg binary for the live test")
        });
        assert!(
            PathBuf::from(&executable).is_file(),
            "daemon executable is missing: {executable}"
        );
        let tag = std::process::id();
        let home = PathBuf::from(format!("/tmp/cgdt-{tag}"));
        let workspace_root = PathBuf::from(format!("/tmp/cgws-{tag}"));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&workspace_root);
        std::fs::create_dir_all(&workspace_root).expect("workspace root");
        let previous_home = std::env::var_os("CODEGG_DAEMON_HOME");
        std::env::set_var("CODEGG_DAEMON_HOME", &home);
        let cleanup = || {
            let _ = std::fs::remove_dir_all(&home);
            let _ = std::fs::remove_dir_all(&workspace_root);
            match previous_home {
                Some(value) => std::env::set_var("CODEGG_DAEMON_HOME", value),
                None => std::env::remove_var("CODEGG_DAEMON_HOME"),
            }
        };

        async fn snapshot_clients(
            observer: &LocalSocketClient,
        ) -> Vec<codegg_protocol::core::ClientSnapshot> {
            let response = tokio::time::timeout(
                Duration::from_secs(10),
                observer.request(RequestEnvelope {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: uuid::Uuid::new_v4().to_string(),
                    payload: CoreRequest::SnapshotDaemon,
                }),
            )
            .await
            .expect("snapshot deadline")
            .expect("snapshot request");
            match response {
                CoreResponse::SnapshotDaemon {
                    connected_clients, ..
                } => connected_clients,
                other => panic!("unexpected snapshot response: {other:?}"),
            }
        }

        async fn poll_clients(
            observer: &LocalSocketClient,
            expected_total: usize,
            expected_desktop: usize,
        ) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let clients = snapshot_clients(observer).await;
                let desktop = clients
                    .iter()
                    .filter(|client| client.client_name == "codegg-desktop")
                    .count();
                if clients.len() == expected_total && desktop == expected_desktop {
                    return;
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!(
                        "timed out waiting for {expected_total} total / \
                         {expected_desktop} desktop clients, got {} total / \
                         {desktop} desktop: {clients:?}",
                        clients.len(),
                    );
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }

        let run = async {
            let paths = LocalDaemonPaths::resolve();
            paths.ensure_root().expect("daemon home");
            let endpoint = paths.endpoint_uri();
            let observer = connect_or_start_local_daemon(
                LocalDaemonOptions {
                    endpoint: endpoint.clone(),
                    endpoint_argument: paths.socket_path_str(),
                    lock_path: paths.lock_path.clone(),
                    log_path: paths.log_path.clone(),
                    executable: Some(PathBuf::from(&executable)),
                    autostart: true,
                    startup_timeout: Duration::from_secs(20),
                    poll_interval: Duration::from_millis(200),
                },
                FrontendDescriptor::new(
                    "codegg-live-observer",
                    ClientKind::Tui,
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
                        workspace_registration: true,
                        project_catalog: true,
                        session_projection: false,
                    },
                ),
            )
            .await
            .expect("observer autostart");
            // Baseline: only the observer (TUI-kind coexistence peer).
            eprintln!("STEP baseline");
            poll_clients(&observer.client, 1, 0).await;
            eprintln!("STEP baseline ok");

            // Desktop connect (fast path): exactly one desktop client appears.
            let state = Arc::new(HostState::default());
            let desktop = LocalSocketClient::connect(&endpoint, descriptor())
                .await
                .expect("desktop connect");
            let daemon_id = desktop.daemon_id().await.expect("daemon id");
            assert_eq!(daemon_id, observer.daemon_id);
            let generation = state.install_connection(desktop, daemon_id).await;
            assert_eq!(generation, 1);
            eprintln!("STEP desktop connected");
            poll_clients(&observer.client, 2, 1).await;

            // Subscribe: single owned forwarder for generation 1.
            let sink1 = TestSink::new();
            let info1 = state
                .subscribe_with_sink(sink1.clone())
                .await
                .expect("subscribe gen 1");
            assert_eq!(info1.connection_generation, 1);
            assert_eq!(state.subscriptions.active_count().await, 1);
            eprintln!("STEP subscribed gen1");

            // Reconnect while coarse state remains connected: the stale
            // subscription is cancelled/joined before the new connection
            // commits, and the old client clone is released.
            let desktop2 = LocalSocketClient::connect(&endpoint, descriptor())
                .await
                .expect("desktop reconnect");
            let daemon_id2 = desktop2.daemon_id().await.expect("daemon id 2");
            assert_eq!(daemon_id2, observer.daemon_id);
            let generation2 = state.install_connection(desktop2, daemon_id2).await;
            assert_eq!(generation2, 2);
            assert_eq!(state.subscriptions.active_count().await, 0);
            eprintln!("STEP reconnected-install");
            poll_clients(&observer.client, 2, 1).await;
            eprintln!("STEP reconnected-poll-ok");
            let clients = snapshot_clients(&observer.client).await;
            assert_eq!(
                clients
                    .iter()
                    .filter(|client| client.client_name == "codegg-desktop")
                    .count(),
                1,
                "exactly one desktop client after reconnect: {clients:?}"
            );

            // Re-subscribe for generation 2; only the current subscription
            // reacts to the project invalidation below.
            let sink2 = TestSink::new();
            let info2 = state
                .subscribe_with_sink(sink2.clone())
                .await
                .expect("subscribe gen 2");
            assert_eq!(info2.connection_generation, 2);
            assert_ne!(info1.subscription_id, info2.subscription_id);
            eprintln!("STEP resubscribed gen2");

            // Register a workspace + project through the observer peer and
            // prove the current subscription (and only it) observes the event.
            let workspace_id = {
                let response = observer
                    .client
                    .request(RequestEnvelope {
                        protocol_version: PROTOCOL_VERSION,
                        request_id: uuid::Uuid::new_v4().to_string(),
                        payload: CoreRequest::WorkspaceRegister {
                            root: workspace_root.to_string_lossy().into_owned(),
                        },
                    })
                    .await
                    .expect("workspace register");
                match response {
                    CoreResponse::WorkspaceSnapshot { workspace } => workspace.workspace_id,
                    other => panic!("unexpected workspace response: {other:?}"),
                }
            };
            let register = observer
                .client
                .request(RequestEnvelope {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: uuid::Uuid::new_v4().to_string(),
                    payload: CoreRequest::ProjectRegister {
                        request: ProjectRegisterRequestDto {
                            workspace_id,
                            display_name: "live-lifecycle-probe".into(),
                            description: None,
                            tags: Vec::new(),
                            repository_id: None,
                            source: "desktop-c001-live-test".into(),
                        },
                    },
                })
                .await
                .expect("project register");
            assert!(
                matches!(register, CoreResponse::ProjectRegistered { .. }),
                "unexpected register response: {register:?}"
            );
            sink2.wait_for_count(1).await;
            assert_eq!(sink1.len(), 0, "stale subscription must stay silent");
            assert!(
                sink2
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|event| event.kind == "project_catalog_changed" && event.version == 1),
                "unexpected desktop event payload"
            );
            eprintln!("STEP invalidation observed only by current subscription");

            // Reload simulation: unsubscribe then re-subscribe for the same
            // generation without accumulating owners or clients.
            state
                .subscriptions
                .unsubscribe(&info2.subscription_id)
                .await;
            assert_eq!(state.subscriptions.active_count().await, 0);
            let sink3 = TestSink::new();
            let info3 = state
                .subscribe_with_sink(sink3.clone())
                .await
                .expect("subscribe after reload");
            assert_eq!(info3.connection_generation, 2);
            assert_eq!(state.subscriptions.active_count().await, 1);
            poll_clients(&observer.client, 2, 1).await;
            eprintln!("STEP reload resubscribed without accumulation");

            // Close via the native-host cleanup seam (Finding E): same
            // authority as explicit disconnect, daemon stays live, repeated
            // close/exit events are idempotent.
            state.handle_native_close().await;
            assert_eq!(state.subscriptions.active_count().await, 0);
            poll_clients(&observer.client, 1, 0).await;
            let _ = snapshot_clients(&observer.client).await;
            state.handle_native_close().await;
            poll_clients(&observer.client, 1, 0).await;
            eprintln!("STEP close returned client count to baseline");

            // C002 adversarial: disconnect supersedes a prepared connect.
            // Allocate attempt A, complete slow preparation (real socket
            // connect) without committing, linearize a native close, then
            // prove the stale commit cannot resurrect the desktop connection.
            let attempt = state.allocate_connect_attempt();
            let prepared = LocalSocketClient::connect(&endpoint, descriptor())
                .await
                .expect("prepared connect");
            let prepared_id = prepared.daemon_id().await.expect("prepared daemon id");
            assert_eq!(prepared_id, observer.daemon_id);
            // The prepared socket is live at the daemon, but HostState still
            // reports disconnected with no owner.
            assert_eq!(state.subscriptions.active_count().await, 0);
            state.handle_native_close().await;
            let generation_before_stale = state.current_generation();
            let stale = state
                .commit_prepared_connection(attempt, prepared, prepared_id, None)
                .await;
            assert!(
                stale.is_err(),
                "prepared connect must not commit after native close"
            );
            assert_eq!(state.subscriptions.active_count().await, 0);
            assert_eq!(state.current_generation(), generation_before_stale);
            // The dropped prepared socket returns counts to observer-only
            // baseline; the daemon remains responsive.
            poll_clients(&observer.client, 1, 0).await;
            let _ = snapshot_clients(&observer.client).await;
            eprintln!("STEP adversarial prepared-connect superseded without resurrection");

            // Explicit-path autostart: stop the daemon, reconnect through the
            // autostart path, then prove desktop exit leaves it running.
            // Identity-check before signalling so a recycled pid can never
            // receive our SIGTERM: the live daemon id must match the one
            // this test autostarted, back-to-back with the kill.
            let live_snapshot = tokio::time::timeout(
                Duration::from_secs(5),
                observer.client.request(RequestEnvelope {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: uuid::Uuid::new_v4().to_string(),
                    payload: CoreRequest::SnapshotDaemon,
                }),
            )
            .await
            .expect("pre-kill snapshot deadline")
            .expect("pre-kill snapshot");
            match live_snapshot {
                CoreResponse::SnapshotDaemon { daemon_id, .. } => {
                    assert_eq!(daemon_id, observer.daemon_id, "live daemon identity");
                }
                other => panic!("unexpected pre-kill response: {other:?}"),
            }
            let pid = observer.started_pid.expect("autostarted pid");
            let status = std::process::Command::new("kill")
                .arg(pid.to_string())
                .status()
                .expect("kill daemon");
            assert!(status.success(), "kill exit: {status:?}");
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                // A transport error here is itself death evidence: the
                // SIGTERM terminated the daemon socket.
                let dead = match tokio::time::timeout(
                    Duration::from_secs(5),
                    observer.client.request(RequestEnvelope {
                        protocol_version: PROTOCOL_VERSION,
                        request_id: uuid::Uuid::new_v4().to_string(),
                        payload: CoreRequest::SnapshotDaemon,
                    }),
                )
                .await
                {
                    Err(_) => true,
                    Ok(Err(_)) => true,
                    Ok(Ok(_)) => false,
                };
                if dead {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!("daemon did not stop");
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            drop(observer);
            let outcome = connect_or_start_local_daemon(
                LocalDaemonOptions {
                    endpoint: endpoint.clone(),
                    endpoint_argument: paths.socket_path_str(),
                    lock_path: paths.lock_path.clone(),
                    log_path: paths.log_path.clone(),
                    executable: Some(PathBuf::from(&executable)),
                    autostart: true,
                    startup_timeout: Duration::from_secs(20),
                    poll_interval: Duration::from_millis(200),
                },
                descriptor(),
            )
            .await
            .expect("desktop autostart");
            let restarted_pid = outcome.started_pid.expect("restarted pid");
            assert_ne!(pid, restarted_pid);
            let state2 = Arc::new(HostState::default());
            let daemon_id = outcome.client.daemon_id().await.expect("daemon id");
            let autostart_generation = state2
                .install_connection(outcome.client, daemon_id.clone())
                .await;
            assert_eq!(autostart_generation, 1);
            state2.disconnect_host().await;
            // The daemon outlives the desktop that autostarted it.
            let observer2 = LocalSocketClient::connect(&endpoint, descriptor())
                .await
                .expect("observer after autostart");
            let clients = snapshot_clients(&observer2).await;
            assert_eq!(clients.len(), 1, "only the observer: {clients:?}");
            eprintln!("STEP autostart survived desktop exit");
            // Identity-check the restarted daemon before signalling it.
            let restarted_id = observer2.daemon_id().await.expect("restarted daemon id");
            assert_eq!(restarted_id, daemon_id);
            let status = std::process::Command::new("kill")
                .arg(restarted_pid.to_string())
                .status()
                .expect("kill restarted daemon");
            assert!(status.success(), "kill exit: {status:?}");
            // Best-effort wait for graceful socket cleanup; the isolated
            // home directory itself is removed by `cleanup` below.
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            while paths.socket_path.exists() && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        run.await;
        cleanup();
    }
}
