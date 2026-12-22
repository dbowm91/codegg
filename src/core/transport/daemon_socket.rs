use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::{io::ErrorKind, sync::atomic::AtomicU64};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadHalf, WriteHalf,
};
#[cfg(unix)]
use tokio::net::UnixListener;
use tokio::sync::{broadcast, Mutex, RwLock};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::core::daemon::CoreDaemon;
#[cfg(test)]
use crate::core::event_log::event_matches_filter;
use crate::core::event_log::{event_matches_raw_filter, EventFilter};
use crate::error::AppError;
use crate::protocol::core::{CoreEvent, CoreResponse, EventEnvelope, RequestEnvelope};
use crate::protocol::frames::{CoreFrame, ServerCapabilities, ServerHello};
use codegg_protocol::projection::replay::ProjectionSubscriptionId;

use super::projection::{
    bounded_critical_delivery, CriticalDeliveryError, OwnedProjectionLifecycle,
    OwnedProjectionSubscription, ProjectionConnectionState, ProjectionLifecycleBoundary,
    ProjectionLifecycleSeam,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketWriteTerminalResult {
    Completed,
    IoError(ErrorKind),
    Serialization,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketWriteObservation {
    pub connection_id: String,
    pub operation_id: u64,
    pub boundary: &'static str,
    pub write_started: bool,
    pub write_completed: bool,
    pub flush_started: bool,
    pub flush_completed: bool,
    pub io_error_kind: Option<ErrorKind>,
    pub terminal_result: SocketWriteTerminalResult,
}

#[derive(Debug, Clone, Default)]
pub struct SocketWriteObserver {
    records: Arc<StdMutex<Vec<SocketWriteObservation>>>,
}

impl SocketWriteObserver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn records(&self) -> Vec<SocketWriteObservation> {
        match self.records.lock() {
            Ok(records) => records.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn record(&self, observation: SocketWriteObservation) {
        match self.records.lock() {
            Ok(mut records) => records.push(observation),
            Err(poisoned) => poisoned.into_inner().push(observation),
        }
    }
}

static NEXT_SOCKET_WRITE_OPERATION: AtomicU64 = AtomicU64::new(1);

trait CoreSocketIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> CoreSocketIo for T {}
type BoxCoreSocketIo = Box<dyn CoreSocketIo>;
type CoreSocketWriter = Arc<tokio::sync::Mutex<WriteHalf<BoxCoreSocketIo>>>;
const MAX_LOCAL_CLIENTS: usize = 64;

pub enum LocalSocketListener {
    #[cfg(unix)]
    Unix(UnixListener),
    #[cfg(windows)]
    Windows(WindowsPipeListener),
}

#[cfg(windows)]
pub struct WindowsPipeListener {
    name: String,
    pending: Option<tokio::net::windows::named_pipe::NamedPipeServer>,
}

#[cfg(windows)]
impl WindowsPipeListener {
    const MAX_INSTANCES: usize = MAX_LOCAL_CLIENTS + 1;

    fn bind(endpoint: &Path) -> std::io::Result<Self> {
        let endpoint = endpoint.to_string_lossy();
        let endpoint = codegg_client::LocalEndpoint::parse(&endpoint)
            .map_err(|error| std::io::Error::new(ErrorKind::InvalidInput, error))?;
        let name = endpoint.native_argument();
        let mut security = codegg_client::PipeSecurity::current_user()?;
        let pending = Self::create_server(&name, true, &mut security)?;
        Ok(Self {
            name,
            pending: Some(pending),
        })
    }

    #[allow(unsafe_code)]
    fn create_server(
        name: &str,
        first: bool,
        security: &mut codegg_client::PipeSecurity,
    ) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        use tokio::net::windows::named_pipe::{PipeMode, ServerOptions};
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .pipe_mode(PipeMode::Byte)
            .max_instances(Self::MAX_INSTANCES);
        // `PipeSecurity` owns a valid SECURITY_ATTRIBUTES and descriptor for
        // this call; Tokio passes it synchronously to CreateNamedPipeW.
        unsafe { options.create_with_security_attributes_raw(name, security.as_mut_ptr()) }
    }

    async fn accept(&mut self) -> std::io::Result<BoxCoreSocketIo> {
        // Keep the pending instance stored while `connect()` is in flight:
        // the outer accept loop races this future with shutdown and task
        // joins, so cancellation must not drop the only listener instance.
        self.pending
            .as_ref()
            .expect("listener always holds an available pipe instance")
            .connect()
            .await?;
        let server = self
            .pending
            .take()
            .expect("connected instance remains owned by listener");
        let mut security = codegg_client::PipeSecurity::current_user()?;
        // Create the next instance before transferring this connected one to
        // a client task so connects cannot observe a NotFound gap.
        self.pending = Some(Self::create_server(&self.name, false, &mut security)?);
        Ok(Box::new(server))
    }
}

impl LocalSocketListener {
    async fn accept(&mut self) -> std::io::Result<BoxCoreSocketIo> {
        #[cfg(unix)]
        return match self {
            Self::Unix(listener) => {
                let (stream, _) = listener.accept().await?;
                Ok(Box::new(stream))
            }
        };
        #[cfg(windows)]
        return match self {
            Self::Windows(listener) => listener.accept().await,
        };
        #[cfg(not(any(unix, windows)))]
        match *self {}
    }
}

/// Bind the platform-local listener to `endpoint`. Used by the singleton lifecycle
/// path so the caller can decide when to bind (after lock acquisition)
/// and can pass a pre-bound listener to [`run_core_socket_with_listener`].
pub fn bind_listener(endpoint: &Path) -> Result<LocalSocketListener, AppError> {
    let endpoint_text = endpoint.to_string_lossy();
    codegg_client::LocalEndpoint::parse(&endpoint_text).map_err(|error| {
        AppError::Other(anyhow::anyhow!("invalid local daemon endpoint: {}", error))
    })?;
    #[cfg(unix)]
    {
        if let Some(parent) = endpoint.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        UnixListener::bind(endpoint)
            .map_err(|e| {
                AppError::Other(anyhow::anyhow!(
                    "failed to bind socket '{}': {}",
                    endpoint.display(),
                    e
                ))
            })
            .map(LocalSocketListener::Unix)
    }
    #[cfg(windows)]
    {
        WindowsPipeListener::bind(endpoint)
            .map(LocalSocketListener::Windows)
            .map_err(|e| {
                AppError::Other(anyhow::anyhow!(
                    "failed to bind local named pipe '{}': {}",
                    endpoint.display(),
                    e
                ))
            })
    }
}

/// Serve a pre-bound listener until `shutdown` is cancelled. This is the
/// lifecycle-aware variant of [`run_core_socket`]; it never deletes paths
/// it does not own and stops accepting new connections cleanly when the
/// token fires.
pub async fn run_core_socket_with_listener(
    daemon: Arc<CoreDaemon>,
    listener: LocalSocketListener,
    endpoint: &Path,
    shutdown: CancellationToken,
) -> Result<(), AppError> {
    run_core_socket_with_listener_and_seam(
        daemon,
        listener,
        endpoint,
        shutdown,
        ProjectionLifecycleSeam::default(),
    )
    .await
}

/// Serve a listener with an explicit maximum connection-drain interval after
/// shutdown begins. The bound applies only to socket connection tasks; core
/// jobs and scheduler semantics are owned elsewhere.
pub async fn run_core_socket_with_listener_with_timeout(
    daemon: Arc<CoreDaemon>,
    listener: LocalSocketListener,
    endpoint: &Path,
    shutdown: CancellationToken,
    shutdown_timeout: std::time::Duration,
) -> Result<(), AppError> {
    run_core_socket_with_listener_and_seam_and_observer_with_timeout(
        daemon,
        listener,
        endpoint,
        shutdown,
        ProjectionLifecycleSeam::default(),
        None,
        shutdown_timeout,
    )
    .await
}

/// Serve a pre-bound listener with an adapter-local lifecycle seam. The seam
/// is normally a no-op; integration tests use it to pause or fail at the
/// response/receiver/activation boundaries without global mutable hooks.
pub async fn run_core_socket_with_listener_and_seam(
    daemon: Arc<CoreDaemon>,
    listener: LocalSocketListener,
    endpoint: &Path,
    shutdown: CancellationToken,
    lifecycle_seam: ProjectionLifecycleSeam,
) -> Result<(), AppError> {
    run_core_socket_with_listener_and_seam_and_observer(
        daemon,
        listener,
        endpoint,
        shutdown,
        lifecycle_seam,
        None,
    )
    .await
}

pub async fn run_core_socket_with_listener_and_seam_and_observer(
    daemon: Arc<CoreDaemon>,
    listener: LocalSocketListener,
    endpoint: &Path,
    shutdown: CancellationToken,
    lifecycle_seam: ProjectionLifecycleSeam,
    socket_write_observer: Option<SocketWriteObserver>,
) -> Result<(), AppError> {
    run_core_socket_with_listener_and_seam_and_observer_with_timeout(
        daemon,
        listener,
        endpoint,
        shutdown,
        lifecycle_seam,
        socket_write_observer,
        std::time::Duration::from_secs(30),
    )
    .await
}

async fn run_core_socket_with_listener_and_seam_and_observer_with_timeout(
    daemon: Arc<CoreDaemon>,
    mut listener: LocalSocketListener,
    endpoint: &Path,
    shutdown: CancellationToken,
    lifecycle_seam: ProjectionLifecycleSeam,
    socket_write_observer: Option<SocketWriteObserver>,
    shutdown_timeout: std::time::Duration,
) -> Result<(), AppError> {
    tracing::info!("Core daemon listening on {}", endpoint.display());
    let mut clients = JoinSet::new();

    loop {
        let can_accept = clients.len() < MAX_LOCAL_CLIENTS;
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => {
                tracing::info!("Core daemon accept loop cancelled");
                break;
            }
            Some(result) = clients.join_next() => {
                if let Err(error) = result {
                    tracing::warn!("Core daemon client task terminated abnormally: {}", error);
                }
            }
            accept = listener.accept(), if can_accept => {
                let stream = accept
                    .map_err(|e| AppError::Other(anyhow::anyhow!("accept failed: {}", e)))?;
                let daemon = Arc::clone(&daemon);
                let client_shutdown = shutdown.child_token();
                let client_lifecycle_seam = lifecycle_seam.clone();
                let client_socket_write_observer = socket_write_observer.clone();
                clients.spawn(async move {
                    if let Err(e) = handle_client(
                        daemon,
                        stream,
                        client_shutdown,
                        client_lifecycle_seam,
                        client_socket_write_observer,
                    )
                    .await
                    {
                        tracing::error!("Client handler error: {}", e);
                    }
                });
            }
        }
    }
    // Let connection handlers observe shutdown and perform their own cleanup.
    shutdown.cancel();
    let drain = async {
        while let Some(result) = clients.join_next().await {
            if let Err(error) = result {
                tracing::warn!(
                    "Core daemon client cleanup terminated abnormally: {}",
                    error
                );
            }
        }
    };
    if tokio::time::timeout(shutdown_timeout, drain).await.is_err() {
        tracing::warn!(
            "daemon connection drain exceeded {:?}; aborting remaining clients",
            shutdown_timeout
        );
        clients.abort_all();
        while let Some(result) = clients.join_next().await {
            if let Err(error) = result {
                tracing::debug!("aborted daemon client task: {}", error);
            }
        }
    }
    Ok(())
}

/// Backwards-compatible serve entry point. Binds and serves without
/// lifecycle cancellation. The singleton-lifecycle path uses
/// [`run_core_socket_with_listener`] instead.
pub async fn run_core_socket(daemon: Arc<CoreDaemon>, endpoint: &str) -> Result<(), AppError> {
    let listener = bind_listener(std::path::Path::new(endpoint))?;
    run_core_socket_with_listener(
        daemon,
        listener,
        std::path::Path::new(endpoint),
        CancellationToken::new(),
    )
    .await
}

/// Keep the daemon's large request-dispatch future off the connection task's
/// bounded runtime stack. The dispatch function covers the complete core
/// protocol, while the socket adapter only needs its result; boxing at this
/// ownership boundary preserves the request authority and wire behavior.
async fn handle_request_for_client_bounded(
    daemon: &Arc<CoreDaemon>,
    request: RequestEnvelope<crate::protocol::core::CoreRequest>,
    client_id: &str,
) -> Result<CoreResponse, AppError> {
    Box::pin(daemon.handle_request_for_client(request, client_id)).await
}

fn core_request_is_observe(request: &crate::protocol::core::CoreRequest) -> bool {
    matches!(
        request,
        crate::protocol::core::CoreRequest::CommandExecute { request }
            if request.command_id == "observe"
    )
}

fn core_request_is_projection_command(request: &crate::protocol::core::CoreRequest) -> bool {
    matches!(
        request,
        crate::protocol::core::CoreRequest::CommandExecute { request }
            if matches!(request.command_id.as_str(), "observe" | "stop_observing")
    )
}

fn core_request_requires_projection_capabilities(
    request: &crate::protocol::core::CoreRequest,
) -> bool {
    core_request_is_projection_command(request)
        || matches!(
            request,
            crate::protocol::core::CoreRequest::ProjectionSubscribe { .. }
                | crate::protocol::core::CoreRequest::ProjectionResume { .. }
                | crate::protocol::core::CoreRequest::ProjectionAck { .. }
                | crate::protocol::core::CoreRequest::ProjectionUnsubscribe { .. }
                | crate::protocol::core::CoreRequest::ProjectionSnapshotGet { .. }
                | crate::protocol::core::CoreRequest::ProjectionArtifactRead { .. }
                | crate::protocol::core::CoreRequest::ProjectionArtifactList { .. }
        )
}

fn core_projection_unsubscribe_request_id(
    request: &crate::protocol::core::CoreRequest,
) -> Option<ProjectionSubscriptionId> {
    match request {
        crate::protocol::core::CoreRequest::ProjectionUnsubscribe { subscription_id } => {
            Some(subscription_id.clone())
        }
        crate::protocol::core::CoreRequest::CommandExecute { request }
            if request.command_id == "stop_observing" =>
        {
            let id = request.argument.trim_start().split_whitespace().next()?;
            Some(ProjectionSubscriptionId::new(id))
        }
        _ => None,
    }
}

fn core_projection_unsubscribed_response_id(
    response: &CoreResponse,
) -> Option<ProjectionSubscriptionId> {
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

async fn cleanup_projection_unsubscribe_response(
    projection_state: &Arc<Mutex<ProjectionConnectionState>>,
    requested_id: Option<&ProjectionSubscriptionId>,
    response: &CoreResponse,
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
    stop_projection_subscription(projection_state, requested_id).await
}

fn core_request_allowed_in_projection_mode(
    request: &crate::protocol::core::CoreRequest,
    mode: super::projection::ProjectionConnectionMode,
) -> bool {
    !core_request_requires_projection_capabilities(request)
        || mode == super::projection::ProjectionConnectionMode::ProjectionPrimary
}

async fn handle_client(
    daemon: Arc<CoreDaemon>,
    stream: BoxCoreSocketIo,
    shutdown: CancellationToken,
    lifecycle_seam: ProjectionLifecycleSeam,
    socket_write_observer: Option<SocketWriteObserver>,
) -> Result<(), AppError> {
    let (read_half, write_half): (ReadHalf<BoxCoreSocketIo>, WriteHalf<BoxCoreSocketIo>) =
        tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);
    let writer = Arc::new(tokio::sync::Mutex::new(write_half));

    // Negotiated per-connection client identity and per-connection filter set.
    // `client_id` is stable for the lifetime of the connection; `filters` is
    // mutated by the read loop on `Subscribe` frames and read by the live
    // event forwarder.
    let client_id = format!("client-{}", uuid::Uuid::new_v4());
    let filters: Arc<RwLock<Vec<EventFilter>>> = Arc::new(RwLock::new(Vec::new()));
    let projection_state = Arc::new(Mutex::new(
        ProjectionConnectionState::new_with_lifecycle_seam(client_id.clone(), lifecycle_seam),
    ));
    let connection_cancel = shutdown.child_token();

    let event_rx = daemon.event_log.subscribe();
    let event_log_for_replay = Arc::clone(&daemon.event_log);
    let writer_for_forwarder = Arc::clone(&writer);
    let filters_for_forwarder = Arc::clone(&filters);
    let raw_cancellation = connection_cancel.clone();
    let raw_socket_write_observer = socket_write_observer.clone();
    let raw_client_id = client_id.clone();
    let raw_forwarder = tokio::spawn(async move {
        forward_events_with_observer(
            event_rx,
            writer_for_forwarder,
            filters_for_forwarder,
            raw_cancellation.clone(),
            raw_socket_write_observer,
            &raw_client_id,
            Some(event_log_for_replay),
        )
        .await;
        // A writer failure (or a closed event log) must wake the reader loop
        // so it follows the same cleanup path as EOF and listener shutdown.
        raw_cancellation.cancel();
    });

    let mut line = String::new();
    loop {
        line.clear();
        let read_result = tokio::select! {
            _ = connection_cancel.cancelled() => break,
            result = reader.read_line(&mut line) => result,
        };
        match read_result {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(frame) = serde_json::from_str::<CoreFrame>(trimmed) {
                    match frame {
                        CoreFrame::Request(envelope) => {
                            let request_id = envelope.request_id.clone();
                            let is_observe_command = core_request_is_observe(&envelope.payload);
                            let unsubscribe_request_id =
                                core_projection_unsubscribe_request_id(&envelope.payload);
                            let projection_request_allowed =
                                core_request_allowed_in_projection_mode(
                                    &envelope.payload,
                                    projection_state.lock().await.mode(),
                                );
                            let artifact_scope_owned = match &envelope.payload {
                                crate::protocol::core::CoreRequest::ProjectionArtifactRead {
                                    project_id,
                                    ..
                                }
                                | crate::protocol::core::CoreRequest::ProjectionArtifactList {
                                    project_id,
                                } => Some(projection_state.lock().await.owns_project(project_id)),
                                _ => None,
                            };
                            let mut artifact_read_started = if artifact_scope_owned == Some(true) {
                                projection_state.lock().await.try_begin_artifact_read()
                            } else {
                                false
                            };
                            let mut response = if !projection_request_allowed {
                                if artifact_read_started {
                                    projection_state.lock().await.end_artifact_read();
                                    artifact_read_started = false;
                                }
                                crate::protocol::core::CoreResponse::Error {
                                    code: "projection_capabilities_required".into(),
                                    message: "send a projection-capable ClientHello before projection operations".into(),
                                }
                            } else if artifact_scope_owned == Some(false) {
                                crate::protocol::core::CoreResponse::Error {
                                    code: "projection_scope_not_owned".into(),
                                    message:
                                        "projection artifact scope is not owned by this connection"
                                            .into(),
                                }
                            } else if artifact_scope_owned == Some(true) && !artifact_read_started {
                                crate::protocol::core::CoreResponse::Error {
                                    code: "projection_artifact_read_limit".into(),
                                    message: "projection artifact read limit exceeded".into(),
                                }
                            } else {
                                match handle_request_for_client_bounded(
                                    &daemon, envelope, &client_id,
                                )
                                .await
                                {
                                    Ok(resp) => resp,
                                    Err(e) => crate::protocol::core::CoreResponse::Error {
                                        code: "handler_error".to_string(),
                                        message: e.to_string(),
                                    },
                                }
                            };
                            if artifact_read_started {
                                projection_state.lock().await.end_artifact_read();
                            }
                            let _ = cleanup_projection_unsubscribe_response(
                                &projection_state,
                                unsubscribe_request_id.as_ref(),
                                &response,
                            )
                            .await;
                            // Install the daemon-issued receiver before the
                            // response is released. This closes the replay /
                            // live handoff window and makes the receiver the
                            // only source of projection-private events.
                            let lifecycle_seam = projection_state.lock().await.lifecycle_seam();
                            let nested_projection_response = match &response {
                                CoreResponse::CommandExecute { result }
                                    if is_observe_command
                                        && result.command_id == "observe"
                                        && result.status
                                            == crate::protocol::core::CommandOutcomeStatusDto::Completed =>
                                {
                                    result
                                        .response
                                        .as_ref()
                                        .and_then(|value| {
                                            serde_json::from_value::<CoreResponse>(value.clone())
                                                .ok()
                                        })
                                        .filter(|inner| {
                                            matches!(
                                                inner,
                                                CoreResponse::ProjectionSubscribed { .. }
                                                    | CoreResponse::ProjectionReplay {
                                                        subscription_id: Some(_),
                                                        ..
                                                    }
                                            )
                                        })
                                }
                                _ => None,
                            };
                            let projection_handoff =
                                nested_projection_response.as_ref().unwrap_or(&response);
                            let response_subscription_id = match projection_handoff {
                                CoreResponse::ProjectionSubscribed {
                                    subscription_id, ..
                                }
                                | CoreResponse::ProjectionReplay {
                                    subscription_id: Some(subscription_id),
                                    ..
                                } => Some(subscription_id.clone()),
                                _ => None,
                            };
                            let mut setup_failed = false;
                            if let Some(subscription_id) = &response_subscription_id {
                                let cancellation = projection_state.lock().await.cancellation();
                                if lifecycle_seam
                                    .checkpoint(
                                        ProjectionLifecycleBoundary::AfterDaemonSubscriptionCreation,
                                        &cancellation,
                                    )
                                    .await
                                    .is_err()
                                {
                                    cleanup_projection_subscription(
                                        &daemon,
                                        &projection_state,
                                        subscription_id,
                                        &client_id,
                                    )
                                    .await;
                                    setup_failed = true;
                                }
                            }
                            let install_result = if setup_failed {
                                None
                            } else {
                                match projection_handoff {
                                    CoreResponse::ProjectionSubscribed {
                                        subscription_id,
                                        descriptor,
                                        cursor,
                                        retention_floor_seq,
                                        ..
                                    } => Some(
                                        install_projection_receiver(
                                            &daemon,
                                            &writer,
                                            &projection_state,
                                            subscription_id,
                                            descriptor,
                                            cursor,
                                            *retention_floor_seq,
                                            &client_id,
                                        )
                                        .await,
                                    ),
                                    CoreResponse::ProjectionReplay {
                                        subscription_id: Some(subscription_id),
                                        batch,
                                    } => {
                                        let cursor = batch.next_cursor.clone().unwrap_or_else(|| {
                                            crate::protocol::projection::replay::ProjectionCursor {
                                                stream_id: batch.descriptor.stream_id.clone(),
                                                event_seq: batch.current_high_water,
                                                projection_version: batch.descriptor.projection_version,
                                            }
                                        });
                                        Some(
                                            install_projection_receiver(
                                                &daemon,
                                                &writer,
                                                &projection_state,
                                                subscription_id,
                                                &batch.descriptor,
                                                &cursor,
                                                batch.descriptor.retention_floor_seq,
                                                &client_id,
                                            )
                                            .await,
                                        )
                                    }
                                    _ => None,
                                }
                            };
                            if install_result == Some(false) {
                                response = CoreResponse::Error {
                                    code: "projection_receiver_install_failed".into(),
                                    message: "projection live receiver could not be installed"
                                        .into(),
                                };
                            } else if setup_failed {
                                response = CoreResponse::Error {
                                    code: "projection_subscription_setup_failed".into(),
                                    message: "projection subscription setup was cancelled".into(),
                                };
                            } else if install_result == Some(true) && {
                                let cancellation = projection_state.lock().await.cancellation();
                                lifecycle_seam
                                    .checkpoint(
                                        ProjectionLifecycleBoundary::AfterReceiverInstallation,
                                        &cancellation,
                                    )
                                    .await
                                    .is_err()
                            } {
                                if let Some(subscription_id) = &response_subscription_id {
                                    cleanup_projection_subscription(
                                        &daemon,
                                        &projection_state,
                                        subscription_id,
                                        &client_id,
                                    )
                                    .await;
                                }
                                response = CoreResponse::Error {
                                    code: "projection_receiver_setup_failed".into(),
                                    message: "projection receiver setup was cancelled".into(),
                                };
                            }
                            let frame = CoreFrame::Response {
                                request_id,
                                response: Box::new(response),
                            };
                            let cancellation = projection_state.lock().await.cancellation();
                            let delivery = if response_subscription_id.is_some() {
                                staged_socket_critical_delivery(
                                    &writer,
                                    &frame,
                                    &cancellation,
                                    &lifecycle_seam,
                                    socket_write_observer.as_ref(),
                                    &client_id,
                                )
                                .await
                            } else {
                                bounded_critical_delivery(
                                    &cancellation,
                                    send_frame_observed(
                                        &writer,
                                        &frame,
                                        socket_write_observer.as_ref(),
                                        &client_id,
                                        "response",
                                    ),
                                )
                                .await
                            };
                            if let Err(error) = delivery {
                                if let Some(subscription_id) = &response_subscription_id {
                                    cleanup_projection_subscription(
                                        &daemon,
                                        &projection_state,
                                        subscription_id,
                                        &client_id,
                                    )
                                    .await;
                                }
                                tracing::warn!(
                                    "critical Unix-socket response delivery failed: {}",
                                    error
                                );
                                break;
                            }
                            if let Some(subscription_id) = response_subscription_id {
                                // A replay/continuation on an already-live
                                // owned subscription is not a birth: the
                                // receiver and forwarder are already
                                // installed, so deliver the batch and leave
                                // the live lifecycle untouched. Re-running
                                // activation here would trip
                                // InvalidLifecycle(Live) and destroy the
                                // healthy subscription ( live-turn:
                                // cursor resume ~1s after subscribe cleaned
                                // up the desktop session subscription, going
                                // deaf to permission/turn events).
                                let already_live = projection_state
                                    .lock()
                                    .await
                                    .subscription(&subscription_id)
                                    .is_some_and(|subscription| {
                                        subscription.lifecycle == OwnedProjectionLifecycle::Live
                                    });
                                if !already_live {
                                    if lifecycle_seam
                                        .checkpoint(
                                            ProjectionLifecycleBoundary::BeforeActivation,
                                            &cancellation,
                                        )
                                        .await
                                        .is_err()
                                    {
                                        cleanup_projection_subscription(
                                            &daemon,
                                            &projection_state,
                                            &subscription_id,
                                            &client_id,
                                        )
                                        .await;
                                        tracing::warn!(
                                        "projection activation cancelled before Unix-socket response commit"
                                    );
                                        break;
                                    }
                                    let activation = projection_state
                                        .lock()
                                        .await
                                        .activate_after_delivery(&subscription_id);
                                    if let Err(error) = activation {
                                        cleanup_projection_subscription(
                                            &daemon,
                                            &projection_state,
                                            &subscription_id,
                                            &client_id,
                                        )
                                        .await;
                                        tracing::warn!(
                                        "projection activation failed after critical response delivery: {:?}",
                                        error
                                    );
                                        break;
                                    }
                                }
                            }
                        }
                        CoreFrame::Subscribe {
                            client_id: _sub_client_id,
                            session_id,
                            from_event_seq,
                            ..
                        } => {
                            // Build the new filter from this Subscribe frame.
                            //
                            // A session_id produces a session-scoped filter
                            // (events for that session, plus allowlisted
                            // sessionless events when `include_global: true`). The absence
                            // of session_id yields a global-only filter
                            // (`include_global: false`); it does NOT match
                            // every session. An all-sessions subscription
                            // would require a distinct protocol field.
                            let new_filter = if let Some(sid) = session_id.clone() {
                                EventFilter {
                                    session_id: Some(sid),
                                    client_id: None,
                                    include_global: true,
                                }
                            } else {
                                EventFilter {
                                    session_id: None,
                                    client_id: None,
                                    include_global: false,
                                }
                            };
                            // Keep one filter per session on this connection.
                            // Repeat subscriptions replace it; global-only
                            // filters are deduplicated exactly.
                            {
                                let mut guard = filters.write().await;
                                replace_subscription_filter(&mut guard, new_filter.clone());
                            }
                            if let Some(ref sid) = new_filter.session_id {
                                daemon.clients.attach_session(&client_id, sid);
                            }
                            let from = from_event_seq.unwrap_or(0);
                            let events = daemon.event_log.replay_from(from, &new_filter).await;
                            let mut w = writer.lock().await;
                            for event in events
                                .into_iter()
                                .filter(|event| event_matches_raw_filter(&new_filter, event))
                            {
                                let frame = CoreFrame::Event(event);
                                if let Ok(json) = serde_json::to_string(&frame) {
                                    if let Err(error) = w.write_all(json.as_bytes()).await {
                                        tracing::warn!(error = %error, "failed to write replay event to daemon socket");
                                    }
                                    if let Err(error) = w.write_all(b"\n").await {
                                        tracing::warn!(error = %error, "failed to write replay event delimiter to daemon socket");
                                    }
                                }
                            }
                            if let Err(error) = w.flush().await {
                                tracing::warn!(error = %error, "failed to flush daemon socket replay");
                            }
                            // `_sub_client_id` is a wire field kept for
                            // compatibility; the daemon-issued id in
                            // `client_id` (the closure variable) is the one
                            // it actually trusts.
                        }
                        CoreFrame::ClientHello(hello) => {
                            let projection_supported = hello.capabilities.session_projection;
                            projection_state.lock().await.set_mode(
                                if projection_supported {
                                    super::projection::ProjectionConnectionMode::ProjectionPrimary
                                } else {
                                    super::projection::ProjectionConnectionMode::RawCompatibility
                                },
                                projection_supported.then_some(1),
                            );
                            if !projection_supported {
                                let subscription_ids =
                                    cleanup_projection_state(&projection_state, false).await;
                                for subscription_id in subscription_ids {
                                    let _ = handle_request_for_client_bounded(
                                        &daemon,
                                        crate::core::new_request(
                                            format!(
                                                "projection-downgrade-{}",
                                                uuid::Uuid::new_v4()
                                            ),
                                            crate::protocol::core::CoreRequest::ProjectionUnsubscribe {
                                                subscription_id,
                                            },
                                        ),
                                        &client_id,
                                    )
                                    .await;
                                }
                            }
                            tracing::info!(
                                "Client connected: {} (kind: {:?}, id={})",
                                hello.client_name,
                                hello.client_kind,
                                client_id
                            );
                            // Trusted local transport binds LocalOwner
                            // with no login ceremony. The Unix socket lives in
                            // the user-scoped runtime directory; per-connection
                            // SO_PEERCRED UID validation is future hardening
                            // and is explicitly not claimed. The binding is
                            // immutable for the connection and never derived
                            // from the ClientHello payload (the hello supplies
                            // only the display name and capabilities).
                            let local_principal = match daemon.pool.as_ref() {
                                Some(pool) => {
                                    let team = codegg_core::team::TeamStore::new(pool.clone());
                                    match codegg_core::transport_auth::bind_local_owner(
                                        &team, &client_id,
                                    )
                                    .await
                                    {
                                        Ok(principal) => principal,
                                        Err(error) => {
                                            tracing::warn!(
                                                client_id = %client_id,
                                                error = %error,
                                                "local-owner bootstrap failed; binding anonymous local principal"
                                            );
                                            codegg_core::transport_auth::AuthenticatedPrincipal::local_owner(
                                                &client_id,
                                            )
                                        }
                                    }
                                }
                                None => {
                                    codegg_core::transport_auth::AuthenticatedPrincipal::local_owner(
                                        &client_id,
                                    )
                                }
                            };
                            // Register the negotiated id with the actual
                            // client name from the hello. Registration is
                            // deferred until after ClientHello so the name
                            // is correct (previously this was a hardcoded
                            // "websocket" placeholder).
                            daemon.clients.register_with_principal(
                                client_id.clone(),
                                hello.client_name.clone(),
                                Some(hello.capabilities.clone()),
                                local_principal,
                            );
                            let server_hello = CoreFrame::ServerHello(ServerHello {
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
                                client_id: client_id.clone(),
                            });
                            if let Err(error) = send_frame_observed(
                                &writer,
                                &server_hello,
                                socket_write_observer.as_ref(),
                                &client_id,
                                "server_hello",
                            )
                            .await
                            {
                                tracing::warn!(
                                    "critical Unix-socket ServerHello delivery failed: {}",
                                    error
                                );
                                break;
                            }
                        }
                        CoreFrame::Ping => {
                            let cancellation = projection_state.lock().await.cancellation();
                            if let Err(error) = bounded_critical_delivery(
                                &cancellation,
                                send_frame_observed(
                                    &writer,
                                    &CoreFrame::Pong,
                                    socket_write_observer.as_ref(),
                                    &client_id,
                                    "pong",
                                ),
                            )
                            .await
                            {
                                tracing::warn!("Unix-socket Pong delivery failed: {}", error);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Err(_) => break,
        }
    }

    connection_cancel.cancel();
    // Join the raw task before doing any connection-owned daemon I/O. The
    // cancellation is idempotent, so this is the same safe path for EOF,
    // listener shutdown, and a writer failure reported by the forwarder.
    if let Err(error) = raw_forwarder.await {
        tracing::warn!(
            client_id = %client_id,
            "Unix raw event forwarder terminated abnormally: {}",
            error
        );
    }

    daemon.clients.unregister(&client_id);
    // Disconnect shortens/expires the connection's
    // contributions without touching session history.
    daemon.note_client_disconnected(&client_id);

    let subscription_ids = cleanup_projection_state(&projection_state, true).await;
    for subscription_id in subscription_ids {
        let _ = handle_request_for_client_bounded(
            &daemon,
            crate::core::new_request(
                format!("projection-disconnect-{}", uuid::Uuid::new_v4()),
                crate::protocol::core::CoreRequest::ProjectionUnsubscribe { subscription_id },
            ),
            &client_id,
        )
        .await;
    }

    Ok(())
}

async fn install_projection_receiver(
    daemon: &Arc<CoreDaemon>,
    writer: &CoreSocketWriter,
    projection_state: &Arc<Mutex<ProjectionConnectionState>>,
    subscription_id: &ProjectionSubscriptionId,
    descriptor: &codegg_protocol::projection::replay::ProjectionStreamDescriptor,
    cursor: &crate::protocol::projection::replay::ProjectionCursor,
    retention_floor_seq: u64,
    client_id: &str,
) -> bool {
    if projection_state.lock().await.owns(subscription_id) {
        return true;
    }
    let Some(seam) = daemon.projection_seam.as_ref() else {
        let _ = handle_request_for_client_bounded(
            daemon,
            crate::core::new_request(
                format!("projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                crate::protocol::core::CoreRequest::ProjectionUnsubscribe {
                    subscription_id: subscription_id.clone(),
                },
            ),
            client_id,
        )
        .await;
        return false;
    };
    let Some(rx) = seam
        .service()
        .take_subscription_receiver(subscription_id)
        .await
    else {
        let _ = handle_request_for_client_bounded(
            daemon,
            crate::core::new_request(
                format!("projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                crate::protocol::core::CoreRequest::ProjectionUnsubscribe {
                    subscription_id: subscription_id.clone(),
                },
            ),
            client_id,
        )
        .await;
        return false;
    };
    let mut projection = projection_state.lock().await;
    let owned = OwnedProjectionSubscription::new(
        subscription_id.clone(),
        descriptor.clone(),
        cursor.clone(),
        retention_floor_seq,
        projection.reconnect_generation(),
    );
    let ready = owned.ready.clone();
    let cancellation = owned.cancellation.clone();
    if projection.insert_subscription(owned).is_err() {
        drop(projection);
        let _ = handle_request_for_client_bounded(
            daemon,
            crate::core::new_request(
                format!("projection-unsubscribe-{}", uuid::Uuid::new_v4()),
                crate::protocol::core::CoreRequest::ProjectionUnsubscribe {
                    subscription_id: subscription_id.clone(),
                },
            ),
            client_id,
        )
        .await;
        return false;
    }
    let sub_id = subscription_id.clone();
    let stream_id = descriptor.stream_id.clone();
    let writer = Arc::clone(writer);
    let handle = tokio::spawn(async move {
        projection_forwarder(sub_id, stream_id, rx, writer, ready, cancellation).await;
    });
    if let Some(subscription) = projection.subscription_mut(subscription_id) {
        subscription.forwarder = Some(handle);
    }
    true
}

async fn cleanup_projection_subscription(
    daemon: &Arc<CoreDaemon>,
    projection_state: &Arc<Mutex<ProjectionConnectionState>>,
    subscription_id: &ProjectionSubscriptionId,
    client_id: &str,
) {
    stop_projection_subscription(projection_state, subscription_id).await;
    let _ = handle_request_for_client_bounded(
        daemon,
        crate::core::new_request(
            format!("projection-critical-delivery-{}", uuid::Uuid::new_v4()),
            crate::protocol::core::CoreRequest::ProjectionUnsubscribe {
                subscription_id: subscription_id.clone(),
            },
        ),
        client_id,
    )
    .await;
}

/// Cancel and join one projection forwarder without holding the connection
/// state lock across the join. Removing it first also makes repeated cleanup
/// calls harmless.
async fn stop_projection_subscription(
    projection_state: &Arc<Mutex<ProjectionConnectionState>>,
    subscription_id: &ProjectionSubscriptionId,
) -> bool {
    let Some(mut subscription) = ({
        let mut state = projection_state.lock().await;
        state.remove_subscription(subscription_id)
    }) else {
        return false;
    };

    subscription.cancel();
    if let Some(forwarder) = subscription.forwarder.take() {
        forwarder.abort();
        let _ = forwarder.await;
    }
    true
}

/// Drain all projection subscriptions owned by a connection. State is
/// removed while locked, then cancellation and joins happen after the lock is
/// released. This is safe to call more than once.
async fn cleanup_projection_state(
    projection_state: &Arc<Mutex<ProjectionConnectionState>>,
    cancel_connection: bool,
) -> Vec<ProjectionSubscriptionId> {
    let (cancellation, mut subscriptions) = {
        let mut state = projection_state.lock().await;
        let cancellation = state.cancellation();
        let ids: Vec<_> = state
            .subscriptions()
            .map(|subscription| subscription.subscription_id.clone())
            .collect();
        let subscriptions: Vec<_> = ids
            .iter()
            .filter_map(|subscription_id| {
                state
                    .remove_subscription(subscription_id)
                    .map(|subscription| (subscription_id.clone(), subscription))
            })
            .collect();
        (cancellation, subscriptions)
    };

    // Fire the connection-level cancellation only when subscriptions were
    // actually removed. A hello-time capability downgrade on a fresh
    // connection removes nothing; cancelling here would permanently break
    // `bounded_critical_delivery` for that connection, so clients that
    // truthfully declare no session-projection support (e.g. the desktop
    // GUI) could handshake but never complete a request.
    // Connection teardown already cancels through its own token before
    // calling this helper, so skipping the redundant fire when empty
    // changes nothing there. Each removed subscription is still
    // individually cancelled, aborted, and joined below.
    if cancel_connection && !subscriptions.is_empty() {
        cancellation.cancel();
    }
    let ids = subscriptions
        .iter()
        .map(|(subscription_id, _)| subscription_id.clone())
        .collect();
    for (_, subscription) in &mut subscriptions {
        subscription.cancel();
        if let Some(forwarder) = subscription.forwarder.take() {
            forwarder.abort();
            let _ = forwarder.await;
        }
    }
    ids
}

/// Forward projection events from a subscription receiver to the client writer.
/// Wraps each `ProjectionEnvelope` in a `CoreEvent::ProjectionStreamEvent` and
/// sends it as a regular `CoreFrame::Event` to the client.
async fn projection_forwarder(
    sub_id: ProjectionSubscriptionId,
    stream_id: codegg_protocol::projection::replay::ProjectionStreamId,
    mut rx: tokio::sync::mpsc::Receiver<codegg_protocol::projection::event::ProjectionEnvelope>,
    writer: CoreSocketWriter,
    ready: Arc<tokio::sync::Notify>,
    cancellation: tokio_util::sync::CancellationToken,
) {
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
        let core_event = CoreEvent::ProjectionStreamEvent {
            subscription_id: sub_id.clone(),
            stream_id: stream_id.clone(),
            envelope,
        };
        let frame = CoreFrame::Event(EventEnvelope {
            protocol_version: crate::protocol::core::PROTOCOL_VERSION,
            event_seq: 0, // projection events don't use core event_seq
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
            session_id: None,
            turn_id: None,
            payload: core_event,
        });
        if bounded_critical_delivery(&cancellation, send_frame(&writer, &frame))
            .await
            .is_err()
        {
            break;
        }
    }
}

/// The code carried by the frame that tells a client its event stream has a
/// hole in it.
///
/// The frame is an ordinary [`CoreFrame::Error`] with no request id, so no
/// consumer's wire shape changes: a consumer that ignores error frames keeps
/// working, and one that reads this code knows the events it is missing
/// rather than assuming its stream was complete. The code is namespaced so
/// it cannot collide with another error the daemon may raise.
pub use crate::protocol::frames::EVENT_STREAM_GAP_CODE;

/// Report a dropped-event span to the client.
///
/// The forwarder cannot repair the hole: the event log's ring buffer and the
/// bounded broadcast retain the same window, so the events a lagged
/// subscriber missed are the ones the ring has already evicted. What the
/// forwarder *can* do is stop pretending the stream is complete — the
/// consumer is told how many events it is missing, and can mark the affected
/// span unmeasured instead of pairing a tool call with a completion it never
/// saw.
async fn report_event_stream_gap(
    writer: &CoreSocketWriter,
    cancellation: &CancellationToken,
    dropped: u64,
    last_delivered_seq: u64,
    oldest_retained_seq: u64,
    observer: Option<&SocketWriteObserver>,
    connection_id: &str,
) {
    let frame = CoreFrame::Error {
        request_id: None,
        code: EVENT_STREAM_GAP_CODE.to_string(),
        message: crate::protocol::frames::event_stream_gap_message(
            dropped,
            last_delivered_seq,
            oldest_retained_seq,
        ),
    };
    let _ = tokio::select! {
        _ = cancellation.cancelled() => return,
        result = send_frame_observed(
            writer,
            &frame,
            observer,
            connection_id,
            "event_stream_gap",
        ) => result,
    };
}

fn replace_subscription_filter(filters: &mut Vec<EventFilter>, new_filter: EventFilter) {
    if let Some(session_id) = new_filter.session_id.as_deref() {
        filters.retain(|filter| filter.session_id.as_deref() != Some(session_id));
        filters.push(new_filter);
        return;
    }

    if !filters.iter().any(|filter| {
        filter.session_id.is_none()
            && filter.client_id == new_filter.client_id
            && filter.include_global == new_filter.include_global
    }) {
        filters.push(new_filter);
    }
}

#[allow(dead_code)]
async fn forward_events(
    event_rx: broadcast::Receiver<EventEnvelope<CoreEvent>>,
    writer: CoreSocketWriter,
    filters: Arc<RwLock<Vec<EventFilter>>>,
    cancellation: CancellationToken,
) {
    forward_events_with_observer(
        event_rx,
        writer,
        filters,
        cancellation,
        None,
        "unobserved",
        None,
    )
    .await;
}

async fn forward_events_with_observer(
    mut event_rx: broadcast::Receiver<EventEnvelope<CoreEvent>>,
    writer: CoreSocketWriter,
    filters: Arc<RwLock<Vec<EventFilter>>>,
    cancellation: CancellationToken,
    observer: Option<SocketWriteObserver>,
    connection_id: &str,
    replay: Option<Arc<crate::core::event_log::EventLog>>,
) {
    // The last sequence this connection actually delivered. It is recorded so
    // the report can name the span the consumer is missing.
    let mut last_delivered_seq: u64 = 0;
    loop {
        let receive = tokio::select! {
            _ = cancellation.cancelled() => break,
            receive = event_rx.recv() => receive,
        };
        match receive {
            Ok(event) => {
                if matches!(event.payload, CoreEvent::ProjectionStreamEvent { .. }) {
                    continue;
                }
                // Snapshot the filter list under the read lock, then drop the
                // lock before serializing/writing the frame. This keeps the
                // write path from blocking on Subscribe frame processing.
                let matches = {
                    let guard = filters.read().await;
                    if guard.is_empty() {
                        // No subscription yet: live events do not flow.
                        // Clients must send a Subscribe frame after the
                        // ClientHello/ServerHello handshake to opt in.
                        false
                    } else {
                        guard.iter().any(|f| event_matches_raw_filter(f, &event))
                    }
                };
                if !matches {
                    continue;
                }
                let frame = CoreFrame::Event(event.clone());
                let send_result = tokio::select! {
                    _ = cancellation.cancelled() => break,
                    result = send_frame_observed(
                        &writer,
                        &frame,
                        observer.as_ref(),
                        connection_id,
                        "raw_event",
                    ) => result,
                };
                if send_result.is_err() {
                    break;
                }
                last_delivered_seq = event.event_seq;
            }
            Err(broadcast::error::RecvError::Lagged(n)) => {
                // The bounded broadcast dropped events for this subscriber.
                // Dropping them silently is what made the hole invisible, so
                // the consumer is told how many events it is missing.
                tracing::warn!(
                    dropped = n,
                    last_delivered_seq,
                    "event forwarder lagged; reporting the gap to the client"
                );
                let oldest_retained_seq = match replay.as_ref() {
                    Some(log) => log.ring_floor_seq().await,
                    None => 0,
                };
                report_event_stream_gap(
                    &writer,
                    &cancellation,
                    n,
                    last_delivered_seq,
                    oldest_retained_seq,
                    observer.as_ref(),
                    connection_id,
                )
                .await;
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

async fn send_frame(
    writer: &CoreSocketWriter,
    frame: &CoreFrame,
) -> Result<(), CriticalDeliveryError> {
    send_frame_observed(writer, frame, None, "unobserved", "default").await
}

async fn send_frame_observed(
    writer: &CoreSocketWriter,
    frame: &CoreFrame,
    observer: Option<&SocketWriteObserver>,
    connection_id: &str,
    boundary: &'static str,
) -> Result<(), CriticalDeliveryError> {
    let operation_id =
        NEXT_SOCKET_WRITE_OPERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut observation = SocketWriteObservation {
        connection_id: connection_id.to_string(),
        operation_id,
        boundary,
        write_started: false,
        write_completed: false,
        flush_started: false,
        flush_completed: false,
        io_error_kind: None,
        terminal_result: SocketWriteTerminalResult::Serialization,
    };
    let json = match serde_json::to_string(frame) {
        Ok(json) => json,
        Err(_) => {
            if let Some(observer) = observer {
                observer.record(observation);
            }
            return Err(CriticalDeliveryError::Serialization);
        }
    };
    let mut w = writer.lock().await;
    observation.write_started = true;
    if let Err(error) = w.write_all(json.as_bytes()).await {
        observation.io_error_kind = Some(error.kind());
        observation.terminal_result = SocketWriteTerminalResult::IoError(error.kind());
        if let Some(observer) = observer {
            observer.record(observation);
        }
        return Err(CriticalDeliveryError::WriterClosed);
    }
    if let Err(error) = w.write_all(b"\n").await {
        observation.io_error_kind = Some(error.kind());
        observation.terminal_result = SocketWriteTerminalResult::IoError(error.kind());
        if let Some(observer) = observer {
            observer.record(observation);
        }
        return Err(CriticalDeliveryError::WriterClosed);
    }
    observation.write_completed = true;
    observation.flush_started = true;
    if let Err(error) = w.flush().await {
        observation.io_error_kind = Some(error.kind());
        observation.terminal_result = SocketWriteTerminalResult::IoError(error.kind());
        if let Some(observer) = observer {
            observer.record(observation);
        }
        return Err(CriticalDeliveryError::WriterClosed);
    }
    observation.flush_completed = true;
    observation.terminal_result = SocketWriteTerminalResult::Completed;
    if let Some(observer) = observer {
        observer.record(observation);
    }
    Ok(())
}

async fn staged_socket_critical_delivery(
    writer: &CoreSocketWriter,
    frame: &CoreFrame,
    cancellation: &CancellationToken,
    lifecycle_seam: &ProjectionLifecycleSeam,
    observer: Option<&SocketWriteObserver>,
    connection_id: &str,
) -> Result<(), CriticalDeliveryError> {
    lifecycle_seam
        .checkpoint(
            ProjectionLifecycleBoundary::BeforeControlEnqueue,
            cancellation,
        )
        .await?;
    // The Unix transport has no intermediate bounded queue, so this marks
    // the point at which the response is committed to the direct writer path.
    lifecycle_seam
        .checkpoint(
            ProjectionLifecycleBoundary::AfterControlEnqueueBeforeWriterReceipt,
            cancellation,
        )
        .await?;
    lifecycle_seam
        .checkpoint(ProjectionLifecycleBoundary::DuringWriterWrite, cancellation)
        .await?;
    bounded_critical_delivery(
        cancellation,
        send_frame_observed(writer, frame, observer, connection_id, "canonical_response"),
    )
    .await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn command_request(command_id: &str) -> crate::protocol::core::CoreRequest {
        crate::protocol::core::CoreRequest::CommandExecute {
            request: crate::protocol::core::CommandExecuteRequestDto {
                scope: crate::protocol::core::CommandCatalogScopeDto {
                    project_id: "project-1".into(),
                    workspace_id: "workspace-1".into(),
                    session_id: Some("session-1".into()),
                },
                command_id: command_id.into(),
                form: String::new(),
                argument: String::new(),
                catalog_version: 1,
            },
        }
    }

    fn stop_observing_request(subscription_id: &str) -> crate::protocol::core::CoreRequest {
        let mut request = command_request("stop_observing");
        if let crate::protocol::core::CoreRequest::CommandExecute { request } = &mut request {
            request.argument = subscription_id.to_string();
        }
        request
    }

    fn owned_subscription_for_test(id: &str) -> OwnedProjectionSubscription {
        use crate::protocol::projection::replay::{
            ProjectionCursor, ProjectionStreamDescriptor, ProjectionStreamId, ProjectionStreamKind,
        };
        let stream_id =
            ProjectionStreamId::new("socket-unsubscribe-stream").expect("valid test stream id");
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
        OwnedProjectionSubscription::new(
            ProjectionSubscriptionId::new(id),
            descriptor,
            ProjectionCursor {
                stream_id,
                event_seq: 0,
                projection_version: 1,
            },
            0,
            0,
        )
    }

    fn nested_unsubscribe_response(subscription_id: &ProjectionSubscriptionId) -> CoreResponse {
        let inner = CoreResponse::ProjectionUnsubscribed {
            subscription_id: subscription_id.clone(),
        };
        CoreResponse::CommandExecute {
            result: crate::protocol::core::CommandExecuteResultDto {
                run_id: "run-1".into(),
                command_id: "stop_observing".into(),
                status: crate::protocol::core::CommandOutcomeStatusDto::Completed,
                summary: "stopped".into(),
                lines: Vec::new(),
                report: None,
                started_at_ms: 0,
                completed_at_ms: 1,
                response: Some(serde_json::to_value(inner).expect("serialize unsubscribe ack")),
            },
        }
    }

    #[test]
    fn observe_and_stop_observing_require_projection_capability_negotiation() {
        use super::super::projection::ProjectionConnectionMode;

        let observe = command_request("observe");
        let stop = stop_observing_request("subscription-1");
        for request in [&observe, &stop] {
            assert!(!core_request_allowed_in_projection_mode(
                request,
                ProjectionConnectionMode::Negotiating,
            ));
            assert!(!core_request_allowed_in_projection_mode(
                request,
                ProjectionConnectionMode::RawCompatibility,
            ));
            assert!(core_request_allowed_in_projection_mode(
                request,
                ProjectionConnectionMode::ProjectionPrimary,
            ));
        }
        assert!(core_request_allowed_in_projection_mode(
            &command_request("status"),
            ProjectionConnectionMode::Negotiating,
        ));
    }

    #[tokio::test]
    async fn unsubscribe_responses_release_only_the_matching_owned_subscription() {
        let projection = Arc::new(Mutex::new(ProjectionConnectionState::new("socket-test")));
        let keep = ProjectionSubscriptionId::new("keep");
        let direct = ProjectionSubscriptionId::new("direct");
        {
            let mut state = projection.lock().await;
            state
                .insert_subscription(owned_subscription_for_test("keep"))
                .unwrap();
            state
                .insert_subscription(owned_subscription_for_test("direct"))
                .unwrap();
        }

        let direct_request = crate::protocol::core::CoreRequest::ProjectionUnsubscribe {
            subscription_id: direct.clone(),
        };
        let requested_id = core_projection_unsubscribe_request_id(&direct_request);
        assert_eq!(requested_id, Some(direct.clone()));
        let failed = CoreResponse::Error {
            code: "projection_subscription_not_owned".into(),
            message: "not owned".into(),
        };
        assert!(
            !cleanup_projection_unsubscribe_response(&projection, requested_id.as_ref(), &failed,)
                .await
        );
        let wrong_ack = CoreResponse::ProjectionUnsubscribed {
            subscription_id: keep.clone(),
        };
        assert!(
            !cleanup_projection_unsubscribe_response(
                &projection,
                requested_id.as_ref(),
                &wrong_ack,
            )
            .await
        );
        assert!(projection.lock().await.owns(&direct));
        assert!(projection.lock().await.owns(&keep));

        let direct_ack = CoreResponse::ProjectionUnsubscribed {
            subscription_id: direct.clone(),
        };
        assert!(
            cleanup_projection_unsubscribe_response(
                &projection,
                requested_id.as_ref(),
                &direct_ack,
            )
            .await
        );
        assert!(!projection.lock().await.owns(&direct));
        assert!(projection.lock().await.owns(&keep));

        for cycle in 0..40 {
            let id = ProjectionSubscriptionId::new(format!("cycle-{cycle}"));
            projection
                .lock()
                .await
                .insert_subscription(owned_subscription_for_test(id.as_str()))
                .expect("freed connection slot should accept another subscription");
            let request = if cycle % 2 == 0 {
                crate::protocol::core::CoreRequest::ProjectionUnsubscribe {
                    subscription_id: id.clone(),
                }
            } else {
                stop_observing_request(id.as_str())
            };
            let requested_id = core_projection_unsubscribe_request_id(&request);
            assert_eq!(requested_id.as_ref(), Some(&id));
            let response = if cycle % 2 == 0 {
                CoreResponse::ProjectionUnsubscribed {
                    subscription_id: id.clone(),
                }
            } else {
                nested_unsubscribe_response(&id)
            };
            assert!(
                cleanup_projection_unsubscribe_response(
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
    }

    #[test]
    fn listener_rejects_nonlocal_endpoint_schemes() {
        assert!(bind_listener(Path::new("tcp://127.0.0.1:9000")).is_err());
    }

    #[tokio::test]
    async fn hello_downgrade_cleanup_preserves_live_connection() {
        // Regression for the desktop live-qualification finding: a
        // hello-time capability downgrade on a fresh connection removed no
        // subscriptions, but `cleanup_projection_state` still fired the
        // connection-level cancellation. Every later critical response
        // delivery then failed with `Cancelled`, so GUI clients that
        // truthfully declare no session-projection support could handshake
        // but never complete a request.
        use super::super::projection::ProjectionConnectionState;
        let state = Arc::new(Mutex::new(ProjectionConnectionState::new(
            "connection-test",
        )));
        let token = state.lock().await.cancellation();
        assert!(!token.is_cancelled());
        let removed = cleanup_projection_state(&state, true).await;
        assert!(removed.is_empty());
        assert!(
            !token.is_cancelled(),
            "empty cleanup must not cancel the live connection"
        );
    }

    #[tokio::test]
    async fn active_observer_downgrade_keeps_connection_response_token_live() {
        use super::super::projection::{ProjectionConnectionMode, ProjectionConnectionState};

        let state = Arc::new(Mutex::new(ProjectionConnectionState::new(
            "active-downgrade-test",
        )));
        let subscription_id = ProjectionSubscriptionId::new("active-downgrade-subscription");
        state
            .lock()
            .await
            .insert_subscription(owned_subscription_for_test(subscription_id.as_str()))
            .expect("install active projection subscription");
        state
            .lock()
            .await
            .set_mode(ProjectionConnectionMode::RawCompatibility, None);
        let token = state.lock().await.cancellation();

        let removed = cleanup_projection_state(&state, false).await;
        assert_eq!(removed, vec![subscription_id.clone()]);
        assert!(
            !token.is_cancelled(),
            "downgrade must preserve response delivery"
        );
        assert!(
            state.lock().await.subscriptions().next().is_none(),
            "downgrade removes the local observer subscription"
        );
    }
    use crate::protocol::core::{CoreEvent, EventEnvelope, PROTOCOL_VERSION};
    use std::time::Duration;

    fn envelope(seq: u64, session_id: Option<&str>) -> EventEnvelope<CoreEvent> {
        EventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_seq: seq,
            timestamp_ms: 0,
            session_id: session_id.map(str::to_string),
            turn_id: None,
            payload: CoreEvent::Error {
                code: format!("e{}", seq),
                message: "m".into(),
            },
        }
    }

    /// A bounded-broadcast lag must reach the consumer as a fact.
    ///
    /// Before the change the forwarder's lag arm was a bare `tracing::warn!`:
    /// the events were dropped and the consumer's stream simply continued as
    /// if it were complete. A consumer that pairs a tool call with its
    /// completion is then left with an unpaired start and no way to tell the
    /// difference from "the tool is still running".
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lagged_forwarder_reports_the_gap_to_the_client() {
        use tokio::io::{AsyncBufReadExt, BufReader};

        let (event_tx, event_rx) = broadcast::channel(2);
        let (writer_stream, peer_stream) = tokio::net::UnixStream::pair().unwrap();
        let (_, writer_half) = tokio::io::split(Box::new(writer_stream) as BoxCoreSocketIo);
        let writer = Arc::new(Mutex::new(writer_half));
        let filters = Arc::new(RwLock::new(vec![EventFilter {
            session_id: None,
            client_id: None,
            include_global: true,
        }]));
        let cancellation = CancellationToken::new();

        // Publish past the channel's capacity before the forwarder reads, so
        // the subscriber's first receive reports the lag.
        for seq in 1..=4u64 {
            event_tx.send(envelope(seq, None)).expect("send");
        }

        let handle = tokio::spawn(forward_events(
            event_rx,
            Arc::clone(&writer),
            Arc::clone(&filters),
            cancellation.clone(),
        ));

        let mut reader = BufReader::new(peer_stream);
        let mut line = String::new();
        let mut gap: Option<(u64, String)> = None;
        for _ in 0..8 {
            line.clear();
            let read =
                tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line)).await;
            let Ok(Ok(_)) = read else { break };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(CoreFrame::Error {
                request_id,
                code,
                message,
            }) = serde_json::from_str::<CoreFrame>(trimmed)
            {
                if code == EVENT_STREAM_GAP_CODE {
                    gap = Some((
                        request_id.map_or(0, |id| id.parse::<u64>().unwrap_or(0)),
                        message,
                    ));
                }
            }
        }
        cancellation.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;

        let (request_id, message) = gap.expect(
            "a lagged forwarder must report the gap to the client; before the \
             change the events were dropped silently",
        );
        assert!(
            request_id == 0,
            "the gap frame carries no request id: it is a stream fact, not a \
             response to a request"
        );
        let dropped = crate::protocol::frames::event_stream_gap_dropped(&message)
            .expect("the gap message carries the dropped count");
        assert!(
            dropped > 0,
            "the gap message must name a positive number of dropped events"
        );
    }

    /// The gap report and the events around it keep the stream's ordering
    /// guarantee: the delivered events are still in sequence order, and the
    /// gap is reported rather than papered over.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_delivered_events_stay_ordered_across_a_gap() {
        use tokio::io::{AsyncBufReadExt, BufReader};

        let (event_tx, event_rx) = broadcast::channel(2);
        let (writer_stream, peer_stream) = tokio::net::UnixStream::pair().unwrap();
        let (_, writer_half) = tokio::io::split(Box::new(writer_stream) as BoxCoreSocketIo);
        let writer = Arc::new(Mutex::new(writer_half));
        let filters = Arc::new(RwLock::new(vec![EventFilter {
            session_id: None,
            client_id: None,
            include_global: true,
        }]));
        let cancellation = CancellationToken::new();

        for seq in 1..=4u64 {
            event_tx.send(envelope(seq, None)).expect("send");
        }

        let handle = tokio::spawn(forward_events(
            event_rx,
            Arc::clone(&writer),
            Arc::clone(&filters),
            cancellation.clone(),
        ));

        let mut reader = BufReader::new(peer_stream);
        let mut line = String::new();
        let mut delivered: Vec<u64> = Vec::new();
        let mut saw_gap = false;
        for _ in 0..8 {
            line.clear();
            let read =
                tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line)).await;
            let Ok(Ok(_)) = read else { break };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<CoreFrame>(trimmed) {
                Ok(CoreFrame::Event(event)) => delivered.push(event.event_seq),
                Ok(CoreFrame::Error { code, .. }) if code == EVENT_STREAM_GAP_CODE => {
                    saw_gap = true;
                }
                _ => {}
            }
        }
        cancellation.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;

        assert!(saw_gap, "the forwarder must report the lag it observed");
        assert!(
            delivered.windows(2).all(|pair| pair[0] < pair[1]),
            "the delivered events must stay in order: {delivered:?}"
        );
    }

    #[test]
    fn filter_session_matches_event_for_session() {
        let ev = envelope(1, Some("s1"));
        let filter = EventFilter {
            session_id: Some("s1".into()),
            client_id: None,
            include_global: true,
        };
        assert!(event_matches_filter(&filter, &ev));
    }

    #[test]
    fn filter_session_rejects_other_session() {
        let ev = envelope(1, Some("s2"));
        let filter = EventFilter {
            session_id: Some("s1".into()),
            client_id: None,
            include_global: true,
        };
        assert!(!event_matches_filter(&filter, &ev));
    }

    #[test]
    fn global_filter_rejects_session_event() {
        // session_id=None must NOT match session-scoped events, regardless
        // of include_global. This is the core Pass 1 invariant: a global
        // subscription is global-only, not all-sessions.
        let ev = envelope(1, Some("s1"));
        let filter = EventFilter {
            session_id: None,
            client_id: None,
            include_global: true,
        };
        assert!(
            !event_matches_filter(&filter, &ev),
            "global filter must not match session events"
        );

        let filter_no_global = EventFilter {
            session_id: None,
            client_id: None,
            include_global: false,
        };
        assert!(!event_matches_filter(&filter_no_global, &ev));
    }

    #[test]
    fn global_filter_matches_global_event() {
        let ev = envelope(1, None);
        let filter_with = EventFilter {
            session_id: None,
            client_id: None,
            include_global: true,
        };
        assert!(event_matches_filter(&filter_with, &ev));

        let filter_without = EventFilter {
            session_id: None,
            client_id: None,
            include_global: false,
        };
        assert!(event_matches_filter(&filter_without, &ev));
    }

    #[test]
    fn session_filter_can_include_global_event_if_configured() {
        // A session-specific filter with include_global=true must also
        // match sessionless/global events so session subscribers still
        // see updates that affect them (e.g. session list changes).
        let ev_global = envelope(1, None);
        let filter = EventFilter {
            session_id: Some("s1".into()),
            client_id: None,
            include_global: true,
        };
        assert!(event_matches_filter(&filter, &ev_global));
    }

    #[test]
    fn session_filter_without_include_global_rejects_global_event() {
        let ev_global = envelope(1, None);
        let filter = EventFilter {
            session_id: Some("s1".into()),
            client_id: None,
            include_global: false,
        };
        assert!(!event_matches_filter(&filter, &ev_global));
    }

    async fn spawn_forwarder_for_filter(
        rx: broadcast::Receiver<EventEnvelope<CoreEvent>>,
        filter: Option<EventFilter>,
    ) -> (
        tokio::net::UnixStream,
        CancellationToken,
        tokio::task::JoinHandle<()>,
    ) {
        let (writer_stream, peer_stream) = tokio::net::UnixStream::pair().expect("socket pair");
        let (_, writer_half) = tokio::io::split(Box::new(writer_stream) as BoxCoreSocketIo);
        let writer = Arc::new(Mutex::new(writer_half));
        let filters = Arc::new(RwLock::new(filter.into_iter().collect::<Vec<_>>()));
        let cancellation = CancellationToken::new();
        let handle = tokio::spawn(forward_events(rx, writer, filters, cancellation.clone()));
        (peer_stream, cancellation, handle)
    }

    async fn collect_forwarded_frames(
        reader: &mut tokio::io::BufReader<tokio::net::UnixStream>,
        idle: Duration,
    ) -> Vec<CoreEvent> {
        use tokio::io::AsyncBufReadExt;

        let mut events = Vec::new();
        loop {
            let mut line = String::new();
            match tokio::time::timeout(idle, reader.read_line(&mut line)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(_)) => {
                    if let Ok(CoreFrame::Event(envelope)) =
                        serde_json::from_str::<CoreFrame>(line.trim())
                    {
                        events.push(envelope.payload);
                    }
                }
                Ok(Err(_)) => break,
                Err(_) => break,
            }
        }
        events
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn attention_notification_reaches_foreign_live_subscriber_without_replay() {
        use crate::core::daemon::CoreDaemon;
        use crate::core::event_log::EventFilter;
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;

        let url = format!(
            "file:attention_socket_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let opts = SqliteConnectOptions::from_str(&url)
            .expect("valid sqlite options")
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .expect("connect in-memory sqlite");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate");
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT INTO project (id, worktree, sandboxes, time_created, time_updated) \
             VALUES ('project-beta', '/tmp/beta', '[]', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .expect("project row");
        sqlx::query(
            "INSERT INTO logical_project (id, display_name, lifecycle, time_created, time_updated) \
             VALUES ('project-beta', 'Beta Project', 'active', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .expect("logical project row");
        sqlx::query(
            "INSERT INTO session (id, project_id, slug, directory, title, version, time_created, time_updated) \
             VALUES ('session-beta', 'project-beta', 'beta', '/tmp/beta', 'Beta Session', '1', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .expect("session row");

        let daemon = Arc::new(CoreDaemon::new(Some(pool), None, None));
        daemon.start_attention_forwarder();
        let filter_alpha = EventFilter {
            session_id: Some("session-alpha".into()),
            client_id: None,
            include_global: true,
        };
        let filter_beta = EventFilter {
            session_id: Some("session-beta".into()),
            client_id: None,
            include_global: true,
        };
        let (peer1, cancel1, handle1) =
            spawn_forwarder_for_filter(daemon.event_log.subscribe(), Some(filter_alpha.clone()))
                .await;
        let (peer2, cancel2, handle2) =
            spawn_forwarder_for_filter(daemon.event_log.subscribe(), Some(filter_beta.clone()))
                .await;

        daemon
            .event_log
            .publish(
                Some("session-beta".into()),
                None,
                CoreEvent::QuestionPending {
                    id: "q-1".into(),
                    session_id: "session-beta".into(),
                    turn_id: None,
                    questions: serde_json::json!([]),
                },
            )
            .await;

        let mut reader1 = tokio::io::BufReader::new(peer1);
        let mut reader2 = tokio::io::BufReader::new(peer2);
        let (events1, events2) = tokio::join!(
            collect_forwarded_frames(&mut reader1, Duration::from_millis(250)),
            collect_forwarded_frames(&mut reader2, Duration::from_millis(250))
        );

        assert_eq!(
            events1.len(),
            1,
            "foreign subscriber must receive exactly one attention event: {events1:?}"
        );
        assert!(
            matches!(
                &events1[0],
                CoreEvent::AttentionNotification {
                    session_id,
                    project_id,
                    class,
                    label,
                } if session_id == "session-beta"
                    && project_id == "project-beta"
                    && *class == crate::protocol::core::AttentionClass::AgentQuestion
                    && label == "Beta Project / Beta Session"
            ),
            "unexpected attention event: {:?}",
            events1[0]
        );
        assert_eq!(
            events2.len(),
            2,
            "origin session must receive its source event and the attention event: {events2:?}"
        );
        assert!(events2.iter().any(
            |event| matches!(event, CoreEvent::QuestionPending { session_id, .. } if session_id == "session-beta")
        ));
        assert!(events2.iter().any(
            |event| matches!(event, CoreEvent::AttentionNotification { label, .. } if label == "Beta Project / Beta Session")
        ));

        let replayed_alpha = daemon.replay_from(0, &filter_alpha).await;
        assert!(
            replayed_alpha
                .iter()
                .all(|event| !matches!(&event.payload, CoreEvent::AttentionNotification { .. })),
            "reconnecting foreign subscriber must not get attention replay"
        );
        let replayed_beta = daemon.replay_from(0, &filter_beta).await;
        assert!(
            replayed_beta.iter().any(
                |event| matches!(&event.payload, CoreEvent::QuestionPending { session_id, .. } if session_id == "session-beta")
            ),
            "origin replay must still carry its persisted source event"
        );
        assert!(
            replayed_beta
                .iter()
                .all(|event| !matches!(&event.payload, CoreEvent::AttentionNotification { .. })),
            "attention events are live-only and never replayed"
        );

        cancel1.cancel();
        cancel2.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), handle1).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), handle2).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unsubscribed_connection_receives_no_attention_event() {
        use tokio::io::{AsyncBufReadExt, BufReader};

        let (event_tx, event_rx) = broadcast::channel(4);
        let (writer_stream, peer_stream) = tokio::net::UnixStream::pair().expect("socket pair");
        let (_, writer_half) = tokio::io::split(Box::new(writer_stream) as BoxCoreSocketIo);
        let writer = Arc::new(Mutex::new(writer_half));
        let filters = Arc::new(RwLock::new(Vec::<EventFilter>::new()));
        let cancellation = CancellationToken::new();
        let handle = tokio::spawn(forward_events(
            event_rx,
            Arc::clone(&writer),
            Arc::clone(&filters),
            cancellation.clone(),
        ));

        event_tx
            .send(EventEnvelope {
                protocol_version: PROTOCOL_VERSION,
                event_seq: 9,
                timestamp_ms: 0,
                session_id: Some("session-beta".into()),
                turn_id: None,
                payload: CoreEvent::AttentionNotification {
                    session_id: "session-beta".into(),
                    project_id: "project-beta".into(),
                    class: crate::protocol::core::AttentionClass::AgentQuestion,
                    label: "Beta Project / Beta Session".into(),
                },
            })
            .expect("send attention envelope");

        let mut reader = BufReader::new(peer_stream);
        let mut line = String::new();
        let read =
            tokio::time::timeout(Duration::from_millis(200), reader.read_line(&mut line)).await;
        cancellation.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
        assert!(
            read.is_err(),
            "an unsubscribed connection must not receive attention: {line:?}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn send_frame_reports_closed_unix_writer() {
        let (server, client) = tokio::net::UnixStream::pair().expect("UnixStream pair");
        let (_, write_half) = tokio::io::split(Box::new(server) as BoxCoreSocketIo);
        let writer = Arc::new(Mutex::new(write_half));
        drop(client);

        let result = send_frame(&writer, &CoreFrame::Ping).await;
        assert_eq!(result, Err(CriticalDeliveryError::WriterClosed));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn raw_forwarder_cancellation_releases_receiver_and_shared_state() {
        let (event_tx, event_rx) = broadcast::channel(4);
        let (writer_stream, _peer_stream) = tokio::net::UnixStream::pair().unwrap();
        let (_, writer_half) = tokio::io::split(Box::new(writer_stream) as BoxCoreSocketIo);
        let writer = Arc::new(Mutex::new(writer_half));
        let filters = Arc::new(RwLock::new(Vec::new()));
        let cancellation = CancellationToken::new();

        let handle = tokio::spawn(forward_events(
            event_rx,
            Arc::clone(&writer),
            Arc::clone(&filters),
            cancellation.clone(),
        ));
        assert_eq!(event_tx.receiver_count(), 1);

        cancellation.cancel();
        tokio::time::timeout(Duration::from_millis(100), handle)
            .await
            .expect("raw forwarder should join after cancellation")
            .expect("raw forwarder should not panic");

        assert_eq!(event_tx.receiver_count(), 0);
        assert_eq!(Arc::strong_count(&writer), 1);
        assert_eq!(Arc::strong_count(&filters), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn raw_forwarder_writer_failure_terminates_without_a_retained_receiver() {
        let (event_tx, event_rx) = broadcast::channel(4);
        let (writer_stream, peer_stream) = tokio::net::UnixStream::pair().unwrap();
        let (_, writer_half) = tokio::io::split(Box::new(writer_stream) as BoxCoreSocketIo);
        let writer = Arc::new(Mutex::new(writer_half));
        let filters = Arc::new(RwLock::new(vec![EventFilter {
            session_id: Some("session".into()),
            client_id: None,
            include_global: false,
        }]));
        let cancellation = CancellationToken::new();

        let handle = tokio::spawn(forward_events(
            event_rx,
            Arc::clone(&writer),
            Arc::clone(&filters),
            cancellation,
        ));
        drop(peer_stream);
        event_tx
            .send(envelope(1, Some("session")))
            .expect("forwarder should still own the receiver");

        tokio::time::timeout(Duration::from_millis(100), handle)
            .await
            .expect("writer failure should terminate the raw forwarder")
            .expect("raw forwarder should not panic");
        assert_eq!(event_tx.receiver_count(), 0);
        assert_eq!(Arc::strong_count(&writer), 1);
        assert_eq!(Arc::strong_count(&filters), 1);
    }

    #[tokio::test]
    async fn event_log_replay_respects_filter() {
        // Construct an EventLog directly and verify replay uses the same
        // filter semantics the forwarder relies on. This protects against
        // divergent logic between live forwarding and replay.
        let log = crate::core::event_log::EventLog::new(64);
        log.publish(
            Some("s1".into()),
            None,
            CoreEvent::Error {
                code: "a".into(),
                message: "m".into(),
            },
        )
        .await;
        log.publish(
            Some("s2".into()),
            None,
            CoreEvent::Error {
                code: "b".into(),
                message: "m".into(),
            },
        )
        .await;
        log.publish(
            None,
            None,
            CoreEvent::Error {
                code: "c".into(),
                message: "m".into(),
            },
        )
        .await;

        // Session-scoped filter (include_global: true to also pull global events).
        let s1_filter = EventFilter {
            session_id: Some("s1".into()),
            client_id: None,
            include_global: true,
        };
        let s1_events = log.replay_from(0, &s1_filter).await;
        // s1 events + the global event.
        assert_eq!(s1_events.len(), 2);
        for env in &s1_events {
            let sid = env.session_id.as_deref();
            assert!(sid == Some("s1") || sid.is_none());
        }

        // Session-scoped filter without include_global -> s1 only.
        let s1_strict = EventFilter {
            session_id: Some("s1".into()),
            client_id: None,
            include_global: false,
        };
        let s1_strict_events = log.replay_from(0, &s1_strict).await;
        assert_eq!(s1_strict_events.len(), 1);
        assert_eq!(s1_strict_events[0].session_id.as_deref(), Some("s1"));

        // Global filter: session_id: None, regardless of include_global, must
        // NOT return session events. Only the sessionless one.
        let global_filter = EventFilter {
            session_id: None,
            client_id: None,
            include_global: true,
        };
        let global_events = log.replay_from(0, &global_filter).await;
        assert_eq!(global_events.len(), 1);
        assert!(global_events[0].session_id.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn repeated_session_subscribe_replaces_filter_and_replays_after_cursor() {
        let log = crate::core::event_log::EventLog::new(8);
        for title in ["first", "second"] {
            log.publish(
                Some("session-a".into()),
                None,
                CoreEvent::SessionUpdated {
                    session_id: "session-a".into(),
                    title: Some(title.into()),
                    summary: None,
                },
            )
            .await;
        }

        let session_filter = EventFilter {
            session_id: Some("session-a".into()),
            client_id: None,
            include_global: true,
        };
        let mut filters = vec![EventFilter::default()];
        replace_subscription_filter(&mut filters, session_filter.clone());
        replace_subscription_filter(&mut filters, session_filter.clone());
        replace_subscription_filter(&mut filters, EventFilter::default());

        assert_eq!(
            filters
                .iter()
                .filter(|filter| filter.session_id.as_deref() == Some("session-a"))
                .count(),
            1,
            "a repeated session Subscribe must leave one matching filter"
        );
        assert_eq!(
            filters
                .iter()
                .filter(|filter| filter.session_id.is_none())
                .count(),
            1,
            "repeated global Subscribe keeps the existing global-only filter"
        );

        let first_replay = log.replay_from(0, &session_filter).await;
        assert_eq!(
            first_replay.len(),
            2,
            "None retains replay-from-zero behavior"
        );
        let cursor = first_replay[0].event_seq;
        let resumed = log.replay_from(cursor, &session_filter).await;
        assert_eq!(resumed.len(), 1);
        assert!(
            resumed.iter().all(|event| event.event_seq > cursor),
            "repeat Subscribe must replay strictly after the applied cursor"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn repeated_session_subscribe_frames_resume_after_cursor() {
        use crate::core::daemon::CoreDaemon;
        use crate::protocol::frames::{ClientCapabilities, ClientHello, ClientKind};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        async fn write_client_frame(
            reader: &mut BufReader<tokio::net::UnixStream>,
            frame: &CoreFrame,
        ) {
            let json = serde_json::to_string(frame).expect("serialize client frame");
            let stream = reader.get_mut();
            stream
                .write_all(json.as_bytes())
                .await
                .expect("write client frame");
            stream
                .write_all(b"\n")
                .await
                .expect("write frame delimiter");
            stream.flush().await.expect("flush client frame");
        }

        async fn read_client_frame(reader: &mut BufReader<tokio::net::UnixStream>) -> CoreFrame {
            let mut line = String::new();
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                reader.read_line(&mut line),
            )
            .await
            .expect("daemon frame should arrive")
            .expect("read daemon frame");
            serde_json::from_str(line.trim()).expect("decode daemon frame")
        }

        let daemon = Arc::new(CoreDaemon::new(None, None, None));
        let first_seq = daemon
            .event_log
            .publish(
                Some("session-a".into()),
                None,
                CoreEvent::SessionUpdated {
                    session_id: "session-a".into(),
                    title: Some("first".into()),
                    summary: None,
                },
            )
            .await;
        let second_seq = daemon
            .event_log
            .publish(
                Some("session-a".into()),
                None,
                CoreEvent::SessionUpdated {
                    session_id: "session-a".into(),
                    title: Some("second".into()),
                    summary: None,
                },
            )
            .await;

        let (server_stream, client_stream) = tokio::net::UnixStream::pair().expect("socket pair");
        let shutdown = CancellationToken::new();
        let connection = tokio::spawn(handle_client(
            daemon.clone(),
            Box::new(server_stream) as BoxCoreSocketIo,
            shutdown.clone(),
            ProjectionLifecycleSeam::default(),
            None,
        ));
        let mut reader = BufReader::new(client_stream);
        write_client_frame(
            &mut reader,
            &CoreFrame::ClientHello(ClientHello {
                client_name: "r001-test".into(),
                client_kind: ClientKind::Tui,
                protocol_version: crate::protocol::core::PROTOCOL_VERSION,
                capabilities: ClientCapabilities {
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
                    session_projection: false,
                },
            }),
        )
        .await;
        let client_id = match read_client_frame(&mut reader).await {
            CoreFrame::ServerHello(hello) => hello.client_id,
            other => panic!("expected ServerHello, got {other:?}"),
        };

        write_client_frame(
            &mut reader,
            &CoreFrame::Subscribe {
                client_id: client_id.clone(),
                session_id: Some("session-a".into()),
                from_event_seq: None,
            },
        )
        .await;
        for expected_seq in [first_seq, second_seq] {
            match read_client_frame(&mut reader).await {
                CoreFrame::Event(event) => assert_eq!(event.event_seq, expected_seq),
                other => panic!("expected replay event {expected_seq}, got {other:?}"),
            }
        }

        write_client_frame(
            &mut reader,
            &CoreFrame::Subscribe {
                client_id,
                session_id: Some("session-a".into()),
                from_event_seq: Some(second_seq),
            },
        )
        .await;
        // Frames run in order, so Pong proves the second Subscribe finished.
        write_client_frame(&mut reader, &CoreFrame::Ping).await;
        assert!(
            matches!(read_client_frame(&mut reader).await, CoreFrame::Pong),
            "a resumed subscription must not replay events at or before its cursor"
        );

        let third_seq = daemon
            .event_log
            .publish(
                Some("session-a".into()),
                None,
                CoreEvent::SessionUpdated {
                    session_id: "session-a".into(),
                    title: Some("third".into()),
                    summary: None,
                },
            )
            .await;
        match read_client_frame(&mut reader).await {
            CoreFrame::Event(event) => assert_eq!(event.event_seq, third_seq),
            other => panic!("expected the next live event, got {other:?}"),
        }

        drop(reader);
        shutdown.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(2), connection)
            .await
            .expect("socket connection should stop")
            .expect("socket task should join")
            .expect("socket handler should succeed");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn critical_socket_frame_is_readable_after_successful_write() {
        let (writer_stream, reader_stream) = tokio::net::UnixStream::pair().unwrap();
        let (_, writer_half) = tokio::io::split(Box::new(writer_stream) as BoxCoreSocketIo);
        let writer = Arc::new(tokio::sync::Mutex::new(writer_half));
        let frame = CoreFrame::Pong;
        send_frame(&writer, &frame).await.unwrap();

        let (reader_half, _) = tokio::io::split(Box::new(reader_stream) as BoxCoreSocketIo);
        let mut reader = BufReader::new(reader_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert!(matches!(
            serde_json::from_str::<CoreFrame>(line.trim()).unwrap(),
            CoreFrame::Pong
        ));
    }
}
