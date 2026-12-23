//! Persistent newline-delimited JSON client for one SSH node proxy child.
//!
//! The client owns the child's stdio and process-group lifetime: one writer,
//! one reader, one bounded stderr sampler and one monitor task. Requests are
//! correlated by numeric id; a closed or failed transport drains every waiter
//! with a typed code. Raw remote messages never escape this module.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use codegg_node_protocol::{
    validate_capabilities, ErrorClass, HealthResult, InitializeParams, InitializeResult, Method,
    NodeError, Request, Response, API_VERSION, CAPABILITIES, MAX_FRAME_BYTES,
};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use super::launcher::RemoteProcess;
use super::{classify_stderr, RemoteFailure, RemoteFailureCode};

const OUTBOUND_CAPACITY: usize = 64;
const STDERR_SAMPLE_LIMIT: usize = 8192;
const STDERR_DRAIN_GRACE: Duration = Duration::from_millis(200);
const PROCESS_EXIT_GRACE: Duration = Duration::from_millis(750);
const SHUTDOWN_REQUEST_TIMEOUT: Duration = Duration::from_millis(500);
const SHUTDOWN_WAIT_LIMIT: Duration = Duration::from_secs(5);

/// One typed client failure. Raw remote text is never displayed or logged
/// through this type; callers map it through [`NodeClientError::failure_code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeClientError {
    /// The node answered with a structured JSON-RPC error.
    Node(NodeError),
    /// The connection closed for the given typed reason.
    Closed(RemoteFailureCode),
    /// The caller's per-request deadline elapsed.
    Timeout,
    /// The frame or payload did not match the node protocol shape.
    InvalidResponse,
}

impl NodeClientError {
    pub fn failure_code(&self) -> RemoteFailureCode {
        match self {
            Self::Node(error) => match error.class {
                ErrorClass::ProtocolMismatch
                | ErrorClass::BuildMismatch
                | ErrorClass::UnsupportedCapability
                | ErrorClass::UnknownMethod
                | ErrorClass::InvalidParams => RemoteFailureCode::NodeProtocolMismatch,
                ErrorClass::IsolationNotObtained | ErrorClass::UnsupportedPlatform => {
                    RemoteFailureCode::SandboxUnavailable
                }
                ErrorClass::RemoteLost => RemoteFailureCode::RemoteNodeLost,
                ErrorClass::Timeout => RemoteFailureCode::Timeout,
                ErrorClass::WorkspaceUnavailable
                | ErrorClass::PathEscape
                | ErrorClass::Cancelled
                | ErrorClass::Busy
                | ErrorClass::PeerRejected
                | ErrorClass::Internal
                | ErrorClass::AttachmentNotFound
                | ErrorClass::ToolNotFound
                | ErrorClass::ToolFailed
                | ErrorClass::InvocationConflict
                | ErrorClass::InvocationNotFound
                | ErrorClass::ArtifactTooLarge
                | ErrorClass::OutputNotFound
                | ErrorClass::NotFound
                | ErrorClass::NotADirectory
                | ErrorClass::PermissionDenied
                | ErrorClass::AlreadyExists => RemoteFailureCode::TransportFailure,
            },
            Self::Closed(code) => *code,
            Self::Timeout => RemoteFailureCode::Timeout,
            Self::InvalidResponse => RemoteFailureCode::NodeProtocolMismatch,
        }
    }
}

impl From<NodeError> for NodeClientError {
    fn from(error: NodeError) -> Self {
        Self::Node(error)
    }
}

enum Fatal {
    LinkLost,
    Protocol(RemoteFailureCode),
}

enum ExitReason {
    Deliberate,
    Exited(bool),
    Protocol(RemoteFailureCode),
    LinkLost,
}

struct Shared {
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, NodeClientError>>>>,
    outbound: mpsc::Sender<Request>,
    next_id: AtomicU64,
    closed: watch::Sender<Option<RemoteFailureCode>>,
    shutdown: watch::Sender<bool>,
    deliberate: AtomicBool,
    handles: AtomicUsize,
    initialize_result: Mutex<Option<InitializeResult>>,
}

#[async_trait]
pub(crate) trait NodeProcess: Send {
    /// Resolve when the child exits: true only for a clean zero exit.
    async fn wait(&mut self) -> bool;
    /// Terminate the whole child process group (or the test transport).
    async fn terminate(&mut self);
}

struct RemoteProcessControl(RemoteProcess);

#[async_trait]
impl NodeProcess for RemoteProcessControl {
    async fn wait(&mut self) -> bool {
        matches!(self.0.wait().await, Ok(status) if status.success())
    }

    async fn terminate(&mut self) {
        self.0.terminate().await;
    }
}

/// Cloneable handle to one live remote node connection. Dropping the last
/// handle requests shutdown, which terminates the process group and removes
/// any askpass handoff file.
#[derive(Debug)]
pub struct NodeClient {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeClientShared")
            .field("closed", &*self.closed.borrow())
            .finish()
    }
}

impl Clone for NodeClient {
    fn clone(&self) -> Self {
        self.shared.handles.fetch_add(1, Ordering::Relaxed);
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl Drop for NodeClient {
    fn drop(&mut self) {
        if self.shared.handles.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.shared.deliberate.store(true, Ordering::SeqCst);
            self.shared.shutdown.send_replace(true);
        }
    }
}

impl NodeClient {
    /// Spawn the transport actors over a freshly launched node proxy and
    /// complete the bounded `initialize` + `health` handshake. Any failure
    /// shuts the client down (terminating the child process group and
    /// clearing askpass/config guards) before returning its typed code.
    pub(crate) async fn handshake(
        mut process: RemoteProcess,
        handshake_timeout: Duration,
    ) -> Result<Self, RemoteFailure> {
        let (Some(stdin), Some(stdout), Some(stderr)) = (
            process.stdin.take(),
            process.stdout.take(),
            process.stderr.take(),
        ) else {
            process.terminate().await;
            return Err(RemoteFailure::new(RemoteFailureCode::TransportFailure));
        };
        let client = Self::spawn(
            Box::new(stdin),
            Box::new(stdout),
            Box::new(stderr),
            Box::new(RemoteProcessControl(process)),
        );
        if let Err(error) = client.initialize(handshake_timeout).await {
            let code = error.failure_code();
            client.shutdown().await;
            return Err(RemoteFailure::new(code));
        }
        if let Err(error) = client.health(handshake_timeout).await {
            let code = error.failure_code();
            client.shutdown().await;
            return Err(RemoteFailure::new(code));
        }
        Ok(client)
    }

    #[cfg(test)]
    pub(crate) fn from_test_transport(
        stdin: Box<dyn AsyncWrite + Unpin + Send>,
        stdout: Box<dyn AsyncRead + Unpin + Send>,
        stderr: Box<dyn AsyncRead + Unpin + Send>,
        control: Box<dyn NodeProcess>,
    ) -> Self {
        Self::spawn(stdin, stdout, stderr, control)
    }

    fn spawn(
        stdin: Box<dyn AsyncWrite + Unpin + Send>,
        stdout: Box<dyn AsyncRead + Unpin + Send>,
        stderr: Box<dyn AsyncRead + Unpin + Send>,
        control: Box<dyn NodeProcess>,
    ) -> Self {
        let (outbound_tx, outbound_rx) = mpsc::channel(OUTBOUND_CAPACITY);
        let (closed_tx, _) = watch::channel::<Option<RemoteFailureCode>>(None);
        let (shutdown_tx, _) = watch::channel(false);
        let (fatal_tx, fatal_rx) = mpsc::channel::<Fatal>(4);
        let shared = Arc::new(Shared {
            pending: Mutex::new(HashMap::new()),
            outbound: outbound_tx,
            next_id: AtomicU64::new(1),
            closed: closed_tx,
            shutdown: shutdown_tx,
            deliberate: AtomicBool::new(false),
            handles: AtomicUsize::new(1),
            initialize_result: Mutex::new(None),
        });
        let stderr_sample = Arc::new(Mutex::new(Vec::new()));
        let stderr_handle = tokio::spawn(stderr_task(stderr, Arc::clone(&stderr_sample)));
        let reader_handle =
            tokio::spawn(reader_task(stdout, Arc::clone(&shared), fatal_tx.clone()));
        let writer_handle = tokio::spawn(writer_task(
            stdin,
            outbound_rx,
            shared.shutdown.subscribe(),
            fatal_tx,
        ));
        let monitor_shared = Arc::clone(&shared);
        tokio::spawn(async move {
            monitor_task(
                control,
                monitor_shared,
                reader_handle,
                writer_handle,
                stderr_sample,
                stderr_handle,
                fatal_rx,
            )
            .await;
        });
        Self { shared }
    }

    pub fn initialize_result(&self) -> Option<InitializeResult> {
        self.shared.initialize_result.lock().clone()
    }

    async fn initialize(&self, timeout: Duration) -> Result<(), NodeClientError> {
        let params = InitializeParams {
            api_version: API_VERSION,
            build_id: option_env!("CODEGG_BUILD_ID")
                .unwrap_or("development")
                .to_string(),
            capabilities: CAPABILITIES
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
        };
        let value = self
            .request(
                Method::Initialize.as_str(),
                serde_json::to_value(params).map_err(|_| NodeClientError::InvalidResponse)?,
                timeout,
            )
            .await?;
        let parsed: InitializeResult =
            serde_json::from_value(value).map_err(|_| NodeClientError::InvalidResponse)?;
        if parsed.api_version != API_VERSION {
            return Err(NodeClientError::Node(NodeError::new(
                ErrorClass::ProtocolMismatch,
                "node api version mismatch",
            )));
        }
        validate_capabilities(&parsed.capabilities)?;
        if parsed.declared_isolation.is_empty() {
            return Err(NodeClientError::Node(NodeError::new(
                ErrorClass::IsolationNotObtained,
                "node declared no isolation profile",
            )));
        }
        *self.shared.initialize_result.lock() = Some(parsed);
        Ok(())
    }

    async fn health(&self, timeout: Duration) -> Result<(), NodeClientError> {
        let value = self
            .request(Method::Health.as_str(), Value::Null, timeout)
            .await?;
        let health: HealthResult =
            serde_json::from_value(value).map_err(|_| NodeClientError::InvalidResponse)?;
        if !health.healthy {
            // A node that reports itself unhealthy cannot provide the
            // declared sandbox profile; surface the typed sandbox code.
            return Err(NodeClientError::Node(NodeError::new(
                ErrorClass::IsolationNotObtained,
                "node reported unhealthy",
            )));
        }
        Ok(())
    }

    /// Send one JSON-RPC request and await its correlated response.
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, NodeClientError> {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        {
            let mut pending = self.shared.pending.lock();
            if let Some(code) = *self.shared.closed.borrow() {
                return Err(NodeClientError::Closed(code));
            }
            pending.insert(id, sender);
        }
        let frame = Request {
            jsonrpc: "2.0".to_string(),
            id: Value::from(id),
            method: method.to_string(),
            params,
        };
        if self.shared.outbound.send(frame).await.is_err() {
            self.shared.pending.lock().remove(&id);
            let code =
                (*self.shared.closed.borrow()).unwrap_or(RemoteFailureCode::TransportFailure);
            return Err(NodeClientError::Closed(code));
        }
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => {
                let code =
                    (*self.shared.closed.borrow()).unwrap_or(RemoteFailureCode::TransportFailure);
                Err(NodeClientError::Closed(code))
            }
            Err(_) => {
                self.shared.pending.lock().remove(&id);
                Err(NodeClientError::Timeout)
            }
        }
    }

    /// Resolve once the connection has closed, yielding its typed reason.
    pub async fn wait_closed(&self) -> RemoteFailureCode {
        let mut receiver = self.shared.closed.subscribe();
        if let Some(code) = *receiver.borrow() {
            return code;
        }
        while receiver.changed().await.is_ok() {
            if let Some(code) = *receiver.borrow() {
                return code;
            }
        }
        RemoteFailureCode::TransportFailure
    }

    /// Close the connection: best-effort protocol shutdown, then terminate
    /// the child process group and wait for the monitor to finish cleanup.
    pub async fn shutdown(&self) {
        if self.shared.closed.borrow().is_some() {
            return;
        }
        self.shared.deliberate.store(true, Ordering::SeqCst);
        let _ = self
            .request(
                Method::Shutdown.as_str(),
                Value::Null,
                SHUTDOWN_REQUEST_TIMEOUT,
            )
            .await;
        self.shared.shutdown.send_replace(true);
        let mut receiver = self.shared.closed.subscribe();
        if receiver.borrow().is_some() {
            return;
        }
        let _ = tokio::time::timeout(SHUTDOWN_WAIT_LIMIT, async {
            while receiver.changed().await.is_ok() {
                if receiver.borrow().is_some() {
                    return;
                }
            }
        })
        .await;
    }
}

#[async_trait]
pub trait RemoteNodeConnection: Send + Sync {
    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, NodeClientError>;
    async fn wait_closed(&self) -> RemoteFailureCode;
    async fn shutdown(&self);
}

#[async_trait]
impl RemoteNodeConnection for NodeClient {
    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, NodeClientError> {
        NodeClient::request(self, method, params, timeout).await
    }

    async fn wait_closed(&self) -> RemoteFailureCode {
        NodeClient::wait_closed(self).await
    }

    async fn shutdown(&self) {
        NodeClient::shutdown(self).await;
    }
}

async fn wait_shutdown(mut receiver: watch::Receiver<bool>) {
    if *receiver.borrow() {
        return;
    }
    while receiver.changed().await.is_ok() {
        if *receiver.borrow() {
            return;
        }
    }
}

async fn writer_task(
    mut stdin: Box<dyn AsyncWrite + Unpin + Send>,
    mut outbound: mpsc::Receiver<Request>,
    shutdown: watch::Receiver<bool>,
    fatal: mpsc::Sender<Fatal>,
) {
    loop {
        tokio::select! {
            _ = wait_shutdown(shutdown.clone()) => break,
            maybe = outbound.recv() => {
                let Some(request) = maybe else { break; };
                let bytes = match serde_json::to_vec(&request) {
                    Ok(bytes) if bytes.len() <= MAX_FRAME_BYTES => bytes,
                    _ => {
                        let _ = fatal.send(Fatal::Protocol(RemoteFailureCode::NodeProtocolMismatch)).await;
                        break;
                    }
                };
                if stdin.write_all(&bytes).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    let _ = fatal.send(Fatal::LinkLost).await;
                    break;
                }
            }
        }
    }
}

async fn reader_task(
    stdout: Box<dyn AsyncRead + Unpin + Send>,
    shared: Arc<Shared>,
    fatal: mpsc::Sender<Fatal>,
) {
    let mut reader = BufReader::new(stdout);
    loop {
        match read_bounded_line(&mut reader).await {
            Ok(None) | Err(FrameReadError::Io) => {
                let _ = fatal.send(Fatal::LinkLost).await;
                break;
            }
            Err(FrameReadError::Oversized) => {
                let _ = fatal
                    .send(Fatal::Protocol(RemoteFailureCode::NodeProtocolMismatch))
                    .await;
                break;
            }
            Ok(Some(frame)) => {
                let response: Response = match serde_json::from_slice(&frame) {
                    Ok(response) => response,
                    Err(_) => {
                        let _ = fatal
                            .send(Fatal::Protocol(RemoteFailureCode::NodeProtocolMismatch))
                            .await;
                        break;
                    }
                };
                let Some(id) = response.id.as_u64() else {
                    continue;
                };
                let sender = shared.pending.lock().remove(&id);
                let Some(sender) = sender else {
                    // A late reply for a timed-out request is ignored.
                    continue;
                };
                let outcome = match (response.result, response.error) {
                    (Some(result), None) => Ok(result),
                    (None, Some(error)) => Err(NodeClientError::Node(error)),
                    _ => Err(NodeClientError::InvalidResponse),
                };
                let _ = sender.send(outcome);
            }
        }
    }
}

/// A bounded frame read fails either because the link ended or IO erred,
/// which is a lost link, or because the frame exceeded [`MAX_FRAME_BYTES`],
/// which is a protocol mismatch rather than a lost node.
enum FrameReadError {
    Io,
    Oversized,
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Option<Vec<u8>>, FrameReadError> {
    let mut frame = Vec::new();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf().await.map_err(|_| FrameReadError::Io)?;
        if available.is_empty() {
            return if frame.is_empty() && !oversized {
                Ok(None)
            } else if oversized {
                Err(FrameReadError::Oversized)
            } else {
                Err(FrameReadError::Io)
            };
        }
        let until_newline = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|index| index + 1)
            .unwrap_or(available.len());
        let has_newline = until_newline > 0 && available[until_newline - 1] == b'\n';
        let content_len = if has_newline {
            until_newline - 1
        } else {
            until_newline
        };
        if !oversized {
            if frame.len().saturating_add(content_len) > MAX_FRAME_BYTES {
                oversized = true;
            } else {
                frame.extend_from_slice(&available[..content_len]);
            }
        }
        reader.consume(until_newline);
        if has_newline {
            if oversized {
                return Err(FrameReadError::Oversized);
            }
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            return Ok(Some(frame));
        }
    }
}

async fn stderr_task(mut stderr: Box<dyn AsyncRead + Unpin + Send>, sample: Arc<Mutex<Vec<u8>>>) {
    let mut buffer = [0u8; 4096];
    loop {
        match stderr.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                let mut kept = sample.lock();
                let remaining = STDERR_SAMPLE_LIMIT.saturating_sub(kept.len());
                if remaining > 0 {
                    kept.extend_from_slice(&buffer[..count.min(remaining)]);
                }
            }
        }
    }
}

async fn monitor_task(
    mut control: Box<dyn NodeProcess>,
    shared: Arc<Shared>,
    reader_handle: JoinHandle<()>,
    writer_handle: JoinHandle<()>,
    stderr_sample: Arc<Mutex<Vec<u8>>>,
    mut stderr_handle: JoinHandle<()>,
    mut fatal_rx: mpsc::Receiver<Fatal>,
) {
    let reason = tokio::select! {
        _ = wait_shutdown(shared.shutdown.subscribe()) => ExitReason::Deliberate,
        success = control.wait() => ExitReason::Exited(success),
        fatal = fatal_rx.recv() => match fatal {
            Some(Fatal::Protocol(code)) => ExitReason::Protocol(code),
            Some(Fatal::LinkLost) | None => {
                match tokio::time::timeout(PROCESS_EXIT_GRACE, control.wait()).await {
                    Ok(success) => ExitReason::Exited(success),
                    Err(_) => ExitReason::LinkLost,
                }
            }
        },
    };
    // The stderr sampler ends when the child's stderr pipe closes. Give it a
    // short window after exit, and remember a handle that finished here so it
    // is never polled a second time after completion.
    let mut stderr_finished = false;
    let code = match reason {
        ExitReason::Deliberate => {
            control.terminate().await;
            RemoteFailureCode::TransportFailure
        }
        ExitReason::Protocol(code) => {
            control.terminate().await;
            code
        }
        ExitReason::LinkLost => {
            control.terminate().await;
            RemoteFailureCode::RemoteNodeLost
        }
        ExitReason::Exited(success) => {
            stderr_finished = tokio::time::timeout(STDERR_DRAIN_GRACE, &mut stderr_handle)
                .await
                .is_ok();
            if shared.deliberate.load(Ordering::SeqCst) {
                RemoteFailureCode::TransportFailure
            } else {
                let sample = stderr_sample.lock().clone();
                let classified = classify_stderr(&sample);
                if success {
                    if classified == RemoteFailureCode::TransportFailure {
                        RemoteFailureCode::RemoteNodeLost
                    } else {
                        classified
                    }
                } else {
                    classified
                }
            }
        }
    };
    if !stderr_finished {
        stderr_handle.abort();
    }
    reader_handle.abort();
    writer_handle.abort();
    let _ = tokio::time::timeout(Duration::from_millis(100), reader_handle).await;
    let _ = tokio::time::timeout(Duration::from_millis(100), writer_handle).await;
    if !stderr_finished {
        let _ = tokio::time::timeout(Duration::from_millis(100), stderr_handle).await;
    }
    drop(control);
    {
        let mut pending = shared.pending.lock();
        shared.closed.send_replace(Some(code));
        for (_, sender) in pending.drain() {
            let _ = sender.send(Err(NodeClientError::Closed(code)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::duplex;

    struct TestProcessState {
        exit: watch::Sender<Option<bool>>,
        terminated: AtomicBool,
    }

    struct TestProcess {
        state: Arc<TestProcessState>,
    }

    #[async_trait]
    impl NodeProcess for TestProcess {
        async fn wait(&mut self) -> bool {
            let mut receiver = self.state.exit.subscribe();
            if let Some(success) = *receiver.borrow() {
                return success;
            }
            while receiver.changed().await.is_ok() {
                if let Some(success) = *receiver.borrow() {
                    return success;
                }
            }
            false
        }

        async fn terminate(&mut self) {
            self.state.terminated.store(true, Ordering::SeqCst);
            self.state.exit.send_replace(Some(false));
        }
    }

    struct FakeNode {
        client: NodeClient,
        to_node: Box<dyn AsyncRead + Unpin + Send>,
        from_node: Box<dyn AsyncWrite + Unpin + Send>,
        stderr_writer: Box<dyn AsyncWrite + Unpin + Send>,
        state: Arc<TestProcessState>,
        error_sample: Arc<Mutex<Vec<u8>>>,
    }

    async fn fake_node() -> FakeNode {
        let (client_stdin, server_stdin) = duplex(64 * 1024);
        let (server_stdout, client_stdout) = duplex(64 * 1024);
        let (stderr_writer, client_stderr) = duplex(8 * 1024);
        let (exit_tx, _) = watch::channel(None);
        let state = Arc::new(TestProcessState {
            exit: exit_tx,
            terminated: AtomicBool::new(false),
        });
        let client = NodeClient::from_test_transport(
            Box::new(client_stdin),
            Box::new(client_stdout),
            Box::new(client_stderr),
            Box::new(TestProcess {
                state: Arc::clone(&state),
            }),
        );
        FakeNode {
            client,
            to_node: Box::new(server_stdin),
            from_node: Box::new(server_stdout),
            stderr_writer: Box::new(stderr_writer),
            state,
            error_sample: Arc::new(Mutex::new(Vec::new())),
        }
    }

    async fn read_request(
        reader: &mut BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    ) -> Option<Request> {
        let line = read_bounded_line(reader).await.ok()??;
        serde_json::from_slice(&line).ok()
    }

    async fn respond(writer: &mut Box<dyn AsyncWrite + Unpin + Send>, response: Response) {
        let mut bytes = serde_json::to_vec(&response).unwrap();
        bytes.push(b'\n');
        writer.write_all(&bytes).await.unwrap();
        writer.flush().await.unwrap();
    }

    fn healthy_initialize() -> serde_json::Value {
        json!({
            "apiVersion": API_VERSION,
            "codeggVersion": "test",
            "buildId": "development",
            "target": "x86_64-unknown-linux-gnu",
            "uid": 1000,
            "socketPath": "/run/user/1000/codegg/node.sock",
            "capabilities": CAPABILITIES,
            "declaredIsolation": ["workspace-write"],
        })
    }

    fn initialize_result(id: Value) -> Response {
        Response::result(id, healthy_initialize()).unwrap()
    }

    async fn test_handshake(client: &NodeClient, timeout: Duration) -> Result<(), RemoteFailure> {
        if let Err(error) = client.initialize(timeout).await {
            let code = error.failure_code();
            client.shutdown().await;
            return Err(RemoteFailure::new(code));
        }
        if let Err(error) = client.health(timeout).await {
            let code = error.failure_code();
            client.shutdown().await;
            return Err(RemoteFailure::new(code));
        }
        Ok(())
    }

    #[tokio::test]
    async fn request_correlates_by_id_and_handles_multiple_callers() {
        let mut fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let (seen_tx, seen_rx) = oneshot::channel();
        let responder = tokio::spawn(async move {
            let first = read_request(&mut reader).await.expect("first request");
            assert_eq!(first.method, "initialize");
            respond(&mut fake.from_node, initialize_result(first.id)).await;
            let health = read_request(&mut reader).await.expect("health request");
            assert_eq!(health.method, "health");
            respond(
                &mut fake.from_node,
                Response::result(health.id, json!({"healthy": true, "attachedWorkspaces": 0}))
                    .unwrap(),
            )
            .await;
            let one = read_request(&mut reader).await.expect("request one");
            assert_eq!(one.method, "alpha");
            let _ = seen_tx.send(());
            let two = read_request(&mut reader).await.expect("request two");
            assert_eq!(two.method, "beta");
            respond(
                &mut fake.from_node,
                Response::result(two.id, json!({"n": 2})).unwrap(),
            )
            .await;
            respond(
                &mut fake.from_node,
                Response::result(one.id, json!({"n": 1})).unwrap(),
            )
            .await;
        });
        let client = fake.client.clone();
        test_handshake(&client, Duration::from_secs(2))
            .await
            .unwrap();
        let a = {
            let client = client.clone();
            tokio::spawn(async move {
                client
                    .request("alpha", json!({}), Duration::from_secs(2))
                    .await
                    .unwrap()
            })
        };
        seen_rx.await.unwrap();
        let b = {
            let client = client.clone();
            tokio::spawn(async move {
                client
                    .request("beta", json!({}), Duration::from_secs(2))
                    .await
                    .unwrap()
            })
        };
        let (a, b) = (a.await.unwrap(), b.await.unwrap());
        assert_eq!(a["n"], 1);
        assert_eq!(b["n"], 2);
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn request_timeout_removes_waiter_and_keeps_connection_usable() {
        let mut fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let client = fake.client.clone();
        let responder = tokio::spawn(async move {
            let timed = read_request(&mut reader).await.expect("timed request");
            // Never answer the first request; the late reply must be ignored.
            let second = read_request(&mut reader).await.expect("second request");
            respond(
                &mut fake.from_node,
                Response::result(second.id, json!({"ok": true})).unwrap(),
            )
            .await;
            respond(
                &mut fake.from_node,
                Response::result(timed.id, json!({"late": true})).unwrap(),
            )
            .await;
            let third = read_request(&mut reader).await.expect("third request");
            respond(
                &mut fake.from_node,
                Response::result(third.id, json!({"ok": 3})).unwrap(),
            )
            .await;
            (fake.from_node, fake.state, fake.error_sample)
        });
        let error = client
            .request("slow", json!({}), Duration::from_millis(50))
            .await
            .unwrap_err();
        assert_eq!(error, NodeClientError::Timeout);
        assert_eq!(error.failure_code(), RemoteFailureCode::Timeout);
        let ok = client
            .request("fast", json!({}), Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(ok["ok"], true);
        let third = client
            .request("after-late", json!({}), Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(third["ok"], 3);
        drop(client);
        let _ = responder.await.unwrap();
    }

    #[tokio::test]
    async fn handshake_rejects_protocol_version_and_health_false_with_typed_codes() {
        let mut fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let client = fake.client.clone();
        let responder = tokio::spawn(async move {
            let init = read_request(&mut reader).await.unwrap();
            let mut bad = healthy_initialize();
            bad["apiVersion"] = json!(API_VERSION + 1);
            respond(&mut fake.from_node, Response::result(init.id, bad).unwrap()).await;
            let _ = read_request(&mut reader).await;
            (fake.from_node, fake.state, fake.error_sample)
        });
        let result = test_handshake(&client, Duration::from_secs(2)).await;
        assert_eq!(
            result.err().unwrap().code,
            RemoteFailureCode::NodeProtocolMismatch
        );
        drop(client);
        let _ = responder.await.unwrap();

        let mut fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let client = fake.client.clone();
        let responder = tokio::spawn(async move {
            let init = read_request(&mut reader).await.unwrap();
            respond(&mut fake.from_node, initialize_result(init.id)).await;
            let health = read_request(&mut reader).await.unwrap();
            respond(
                &mut fake.from_node,
                Response::result(
                    health.id,
                    json!({"healthy": false, "attachedWorkspaces": 0}),
                )
                .unwrap(),
            )
            .await;
            let _ = read_request(&mut reader).await;
            (fake.from_node, fake.state, fake.error_sample)
        });
        let result = test_handshake(&client, Duration::from_secs(2)).await;
        assert_eq!(
            result.err().unwrap().code,
            RemoteFailureCode::SandboxUnavailable
        );
        drop(client);
        let _ = responder.await.unwrap();
    }

    #[tokio::test]
    async fn malformed_frame_and_stderr_exit_are_classified_and_waiters_drained() {
        let mut fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let client = fake.client.clone();
        let pending = tokio::spawn(async move {
            client
                .request("initialize", json!({}), Duration::from_secs(2))
                .await
        });
        let _ = read_request(&mut reader).await.unwrap();
        fake.from_node.write_all(b"not-json\n").await.unwrap();
        fake.from_node.flush().await.unwrap();
        let error = pending.await.unwrap().unwrap_err();
        assert_eq!(
            error,
            NodeClientError::Closed(RemoteFailureCode::NodeProtocolMismatch)
        );
        assert!(fake.state.terminated.load(Ordering::SeqCst));

        let mut fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let pending = {
            let client = fake.client.clone();
            tokio::spawn(async move {
                client
                    .request("initialize", json!({}), Duration::from_secs(2))
                    .await
            })
        };
        let _ = read_request(&mut reader).await.unwrap();
        fake.stderr_writer
            .write_all(b"codegg: command not found\n")
            .await
            .unwrap();
        fake.stderr_writer.flush().await.unwrap();
        fake.state.exit.send_replace(Some(false));
        let error = pending.await.unwrap().unwrap_err();
        assert_eq!(
            error,
            NodeClientError::Closed(RemoteFailureCode::NodeMissing)
        );
        assert_eq!(error.failure_code(), RemoteFailureCode::NodeMissing);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn oversized_frame_is_a_protocol_failure_without_allocating_unbounded() {
        let mut fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let client = fake.client.clone();
        let pending = tokio::spawn(async move {
            client
                .request("initialize", json!({}), Duration::from_secs(2))
                .await
        });
        let _ = read_request(&mut reader).await.unwrap();
        let huge = vec![b'x'; MAX_FRAME_BYTES + 1];
        fake.from_node.write_all(&huge).await.unwrap();
        fake.from_node.write_all(b"\n").await.unwrap();
        fake.from_node.flush().await.unwrap();
        let error = pending.await.unwrap().unwrap_err();
        assert_eq!(
            error,
            NodeClientError::Closed(RemoteFailureCode::NodeProtocolMismatch)
        );
    }

    #[tokio::test]
    async fn deliberate_shutdown_terminates_process_and_marks_closed() {
        let fake = fake_node().await;
        let mut reader = BufReader::new(fake.to_node);
        let client = fake.client.clone();
        let peer = tokio::spawn(async move {
            let _ = read_request(&mut reader).await;
            // Simulate an unresponsive node so best-effort shutdown times out.
            tokio::time::sleep(Duration::from_millis(50)).await;
            (fake.from_node, fake.state, fake.error_sample)
        });
        client.shutdown().await;
        assert!(client.wait_closed().await != RemoteFailureCode::Timeout);
        let (_, state, _) = peer.await.unwrap();
        assert!(state.terminated.load(Ordering::SeqCst));
        let error = client
            .request("after-close", json!({}), Duration::from_secs(1))
            .await
            .unwrap_err();
        assert!(matches!(error, NodeClientError::Closed(_)));
    }

    #[tokio::test]
    async fn failure_code_mapping_covers_node_error_classes() {
        let cases = [
            (
                ErrorClass::ProtocolMismatch,
                RemoteFailureCode::NodeProtocolMismatch,
            ),
            (
                ErrorClass::BuildMismatch,
                RemoteFailureCode::NodeProtocolMismatch,
            ),
            (
                ErrorClass::UnsupportedCapability,
                RemoteFailureCode::NodeProtocolMismatch,
            ),
            (
                ErrorClass::UnknownMethod,
                RemoteFailureCode::NodeProtocolMismatch,
            ),
            (
                ErrorClass::InvalidParams,
                RemoteFailureCode::NodeProtocolMismatch,
            ),
            (
                ErrorClass::IsolationNotObtained,
                RemoteFailureCode::SandboxUnavailable,
            ),
            (
                ErrorClass::UnsupportedPlatform,
                RemoteFailureCode::SandboxUnavailable,
            ),
            (ErrorClass::RemoteLost, RemoteFailureCode::RemoteNodeLost),
            (ErrorClass::Busy, RemoteFailureCode::TransportFailure),
        ];
        for (class, expected) in cases {
            let error = NodeClientError::Node(NodeError::new(class, "raw detail"));
            assert_eq!(error.failure_code(), expected, "{class:?}");
        }
        assert_eq!(
            NodeClientError::Timeout.failure_code(),
            RemoteFailureCode::Timeout
        );
        assert_eq!(
            NodeClientError::InvalidResponse.failure_code(),
            RemoteFailureCode::NodeProtocolMismatch
        );
    }
}
