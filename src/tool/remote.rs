//! Remote-workspace tool classification, proxy tools, and the remote registry.
//!
//! ADR-0072 D8 gives every tool name exactly one remote class. A forwarded
//! tool runs on the node through the real tool registry; its coordinator-side
//! proxy carries the node-reported metadata so the model sees the same tool
//! definition and ToolBroker validates the same contract. Coordinator-local
//! tools remain local. Per-target and must-refuse tools are replaced with a
//! typed refusal stub so a remote session can never execute them locally by
//! accident.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use codegg_core::workspace::TargetRoot;
use codegg_node_protocol::{
    AttachResult, ErrorClass, FetchOutputParams, FetchOutputResult, InvocationRefParams,
    InvocationState, InvokeParams, InvokeResult, IsolationFacts, IsolationProfile, Method,
    NodeError, RemoteToolDescriptor, DEFAULT_INVOKE_TIMEOUT_MS, MAX_ARTIFACT_OUTPUT_BYTES,
    MAX_INVOKE_TIMEOUT_MS,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ToolError;
use crate::remote::{NodeClientError, RemoteFailureCode, RemoteNodeConnection};
use crate::tool::backend::{StructuredToolResult, ToolExecutionContext, ToolProvenance, ToolTrust};
use crate::tool::contract::ToolContract;
use crate::tool::{Tool, ToolCategory, ToolRegistry};

const REMOTE_INVOKE_RESPONSE_GRACE: Duration = Duration::from_secs(15);
const REMOTE_CANCEL_ACK_TIMEOUT: Duration = Duration::from_secs(5);
const REMOTE_CANCEL_OBSERVE_GRACE: Duration = Duration::from_secs(5);
const REMOTE_FETCH_TIMEOUT: Duration = Duration::from_secs(30);
const REMOTE_STATUS_TIMEOUT: Duration = Duration::from_secs(10);
/// Upper bound on waiting for the supervisor to reconnect and reattach
/// after an in-flight invocation's node connection closed.
const REMOTE_RECONNECT_WAIT: Duration = Duration::from_secs(20);

/// The five remote classes from ADR-0072 D8. Every tool has exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteToolClass {
    /// Executes on the remote host registry without spawning a process surface.
    Forwarded,
    /// Executes as a process on the remote host (shell/verification).
    ForwardedProcess,
    /// Runs on the coordinator for remote sessions (model/session/search state).
    CoordinatorOnly,
    /// Requires a target-specific service (remote Git/LSP, deferred to R006).
    PerTarget,
    /// Must be refused on a remote workspace.
    MustRefuse,
}

impl RemoteToolClass {
    pub const ALL: [RemoteToolClass; 5] = [
        RemoteToolClass::Forwarded,
        RemoteToolClass::ForwardedProcess,
        RemoteToolClass::CoordinatorOnly,
        RemoteToolClass::PerTarget,
        RemoteToolClass::MustRefuse,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Forwarded => "forwarded",
            Self::ForwardedProcess => "forwarded_process",
            Self::CoordinatorOnly => "coordinator_only",
            Self::PerTarget => "per_target",
            Self::MustRefuse => "must_refuse",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.as_str() == value)
    }

    pub fn is_forwarded(self) -> bool {
        matches!(self, Self::Forwarded | Self::ForwardedProcess)
    }
}

impl fmt::Display for RemoteToolClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn category_wire_name(category: ToolCategory) -> &'static str {
    match category {
        ToolCategory::ReadOnly => "read_only",
        ToolCategory::SafeMutating => "safe_mutating",
        ToolCategory::Mutating => "mutating",
        ToolCategory::ShellExec => "shell_exec",
    }
}

pub fn category_from_wire_name(value: &str) -> Option<ToolCategory> {
    match value {
        "read_only" => Some(ToolCategory::ReadOnly),
        "safe_mutating" => Some(ToolCategory::SafeMutating),
        "mutating" => Some(ToolCategory::Mutating),
        "shell_exec" => Some(ToolCategory::ShellExec),
        _ => None,
    }
}

/// Build the metadata the node reports for one registry tool.
pub fn descriptor_for_tool(tool: &dyn Tool) -> RemoteToolDescriptor {
    let name = tool.name().to_owned();
    let parameters = tool.parameters();
    let contract = serde_json::to_value(tool.contract(&name, parameters.clone())).ok();
    RemoteToolDescriptor {
        name,
        description: tool.description().to_owned(),
        parameters,
        category: category_wire_name(tool.category()).to_owned(),
        remote_class: tool.remote_class().as_str().to_owned(),
        contract,
        expose_in_definitions: tool.expose_in_definitions(),
        defer_loading: tool.defer_loading(),
        has_functional_backend: tool.has_functional_backend(),
    }
}

/// Sorted metadata snapshot of every tool in a registry.
pub fn registry_remote_tool_descriptors(registry: &ToolRegistry) -> Vec<RemoteToolDescriptor> {
    let mut descriptors: Vec<RemoteToolDescriptor> = registry
        .list()
        .into_iter()
        .map(descriptor_for_tool)
        .collect();
    descriptors.sort_by(|left, right| left.name.cmp(&right.name));
    descriptors
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteRegistryError {
    InvalidRoot {
        reason: String,
    },
    DuplicateNodeTool {
        tool: String,
    },
    MissingOnNode {
        tool: String,
    },
    InvalidNodeClass {
        tool: String,
        class: String,
    },
    ClassMismatch {
        tool: String,
        coordinator: RemoteToolClass,
        node: RemoteToolClass,
    },
    InvalidCategory {
        tool: String,
        category: String,
    },
    InvalidContract {
        tool: String,
    },
    MetadataMismatch {
        tool: String,
    },
}

impl fmt::Display for RemoteRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRoot { reason } => {
                write!(f, "remote attachment root is invalid: {reason}")
            }
            Self::DuplicateNodeTool { tool } => {
                write!(f, "node reported tool '{tool}' more than once")
            }
            Self::MissingOnNode { tool } => {
                write!(
                    f,
                    "forwarded tool '{tool}' is missing from the node attachment"
                )
            }
            Self::InvalidNodeClass { tool, class } => {
                write!(
                    f,
                    "node reported unknown remote class '{class}' for '{tool}'"
                )
            }
            Self::ClassMismatch {
                tool,
                coordinator,
                node,
            } => write!(
                f,
                "remote class mismatch for '{tool}': coordinator {coordinator}, node {node}"
            ),
            Self::InvalidCategory { tool, category } => {
                write!(
                    f,
                    "node reported unknown category '{category}' for '{tool}'"
                )
            }
            Self::InvalidContract { tool } => {
                write!(f, "node reported an invalid contract for '{tool}'")
            }
            Self::MetadataMismatch { tool } => {
                write!(f, "coordinator and node metadata differ for '{tool}'")
            }
        }
    }
}

impl std::error::Error for RemoteRegistryError {}

/// The attachment identity a remote-mode registry carries for diagnostics and
/// tool routing. It is opaque text plus the node tool names, never a local path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAttachmentIdentity {
    pub host_id: String,
    pub canonical_root: String,
    pub working_directory: String,
    pub tool_count: usize,
    pub tool_names: Vec<String>,
}

/// Typed failure from coordinator reconnection/reattachment after a node
/// connection closed. A lost node invocation is never re-executed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteReconnectError {
    HostNotFound,
    HostUnavailable,
    HostDisconnected,
    PathEscape,
    WorkspaceUnavailable,
    InvalidResponse,
    Failed(RemoteFailureCode),
}

impl RemoteReconnectError {
    fn into_tool_error(self, tool: &str) -> ToolError {
        let message = match self {
            Self::HostNotFound => {
                format!("remote tool '{tool}': the remote host is no longer available")
            }
            Self::HostUnavailable => {
                format!("remote tool '{tool}': remote host operations are unavailable")
            }
            Self::HostDisconnected => format!(
                "remote tool '{tool}': the remote host did not reconnect before the wait bound"
            ),
            Self::PathEscape => format!(
                "remote tool '{tool}': the remote host refused the workspace root as an escape"
            ),
            Self::WorkspaceUnavailable => format!(
                "remote tool '{tool}': the remote host could not reattach the workspace root"
            ),
            Self::InvalidResponse => format!(
                "remote tool '{tool}': the remote host returned an invalid reattach response"
            ),
            Self::Failed(code) => format!(
                "remote tool '{tool}': remote host reconnection failed: {}",
                code.as_str()
            ),
        };
        ToolError::Network(message)
    }
}

/// Coordinator capability to reconnect one host and reattach its workspace
/// after the connection holding an in-flight invocation closed. Implemented
/// by the host supervisor; proxies never reissue an invocation the node does
/// not still retain.
#[async_trait]
pub trait RemoteAttachmentReconnector: Send + Sync {
    async fn reconnect(
        &self,
        host_id: &str,
        root: &TargetRoot,
        stale_connection: &Arc<dyn RemoteNodeConnection>,
        wait: Duration,
    ) -> Result<RemoteAttachment, RemoteReconnectError>;
}

/// Coordinator-side view of one attached remote workspace and its node tools.
#[derive(Clone)]
pub struct RemoteAttachment {
    pub host_id: String,
    pub canonical_root: TargetRoot,
    pub working_directory: String,
    pub tool_count: usize,
    pub requested_isolation: IsolationProfile,
    pub obtained_isolation: IsolationFacts,
    pub tools: Vec<RemoteToolDescriptor>,
    pub connection: Arc<dyn RemoteNodeConnection>,
    pub reconnector: Option<Arc<dyn RemoteAttachmentReconnector>>,
}

impl RemoteAttachment {
    pub fn from_attach_result(
        host_id: impl Into<String>,
        connection: Arc<dyn RemoteNodeConnection>,
        result: AttachResult,
    ) -> Result<Self, RemoteRegistryError> {
        let canonical_root = TargetRoot::new(result.canonical_root).map_err(|error| {
            RemoteRegistryError::InvalidRoot {
                reason: error.to_string(),
            }
        })?;
        Ok(Self {
            host_id: host_id.into(),
            canonical_root,
            working_directory: result.working_directory,
            tool_count: result.tool_count,
            requested_isolation: result.requested_isolation,
            obtained_isolation: result.obtained_isolation,
            tools: result.tools,
            connection,
            reconnector: None,
        })
    }

    /// Attach the supervisor reconnection capability so a proxy whose
    /// connection closes can reattach and resume the same invocation id.
    pub fn with_reconnector(mut self, reconnector: Arc<dyn RemoteAttachmentReconnector>) -> Self {
        self.reconnector = Some(reconnector);
        self
    }
}

fn map_node_error(tool: &str, error: NodeClientError) -> ToolError {
    match error {
        NodeClientError::Node(node) => {
            let message = format!("remote tool '{tool}': {}", node.message);
            match node.class {
                ErrorClass::Timeout => ToolError::Timeout(message),
                ErrorClass::ToolNotFound
                | ErrorClass::InvocationNotFound
                | ErrorClass::OutputNotFound
                | ErrorClass::NotFound => ToolError::NotFound(message),
                ErrorClass::Cancelled => {
                    ToolError::Execution(format!("remote tool '{tool}' was cancelled"))
                }
                ErrorClass::ArtifactTooLarge => ToolError::Execution(format!(
                    "remote tool '{tool}' output exceeded the remote artifact bound"
                )),
                ErrorClass::PathEscape
                | ErrorClass::WorkspaceUnavailable
                | ErrorClass::PermissionDenied
                | ErrorClass::InvalidParams
                | ErrorClass::ToolFailed
                | ErrorClass::InvocationConflict
                | ErrorClass::AttachmentNotFound
                | ErrorClass::NotADirectory
                | ErrorClass::AlreadyExists
                | ErrorClass::Busy
                | ErrorClass::Internal
                | ErrorClass::PeerRejected => ToolError::Execution(message),
                ErrorClass::ProtocolMismatch
                | ErrorClass::BuildMismatch
                | ErrorClass::UnsupportedCapability
                | ErrorClass::UnknownMethod => ToolError::BackendUnavailable(message),
                ErrorClass::IsolationNotObtained | ErrorClass::UnsupportedPlatform => {
                    ToolError::BackendUnavailable(message)
                }
                ErrorClass::RemoteLost => {
                    ToolError::Network(format!("remote node lost: {}", node.message))
                }
            }
        }
        NodeClientError::Closed(code) => {
            ToolError::Network(format!("remote node connection closed: {code:?}"))
        }
        NodeClientError::Timeout => ToolError::Timeout(format!(
            "remote tool '{tool}' timed out awaiting the node response"
        )),
        NodeClientError::InvalidResponse => {
            ToolError::Network("remote node returned an invalid response".into())
        }
    }
}

/// A tool proxy that forwards calls to the node-attached real tool registry.
///
/// The proxy owns node-reported metadata and contract. It never touches the
/// local filesystem; arguments are passed through unchanged so relative paths
/// resolve on the node against its attached working directory.
pub struct RemoteProxyTool {
    descriptor: RemoteToolDescriptor,
    category: ToolCategory,
    remote_class: RemoteToolClass,
    contract: ToolContract,
    connection: parking_lot::RwLock<Arc<dyn RemoteNodeConnection>>,
    canonical_root: TargetRoot,
    host_id: Option<String>,
    reconnector: Option<Arc<dyn RemoteAttachmentReconnector>>,
}

impl RemoteProxyTool {
    pub fn from_descriptor(
        descriptor: RemoteToolDescriptor,
        connection: Arc<dyn RemoteNodeConnection>,
        canonical_root: String,
        fallback_contract: ToolContract,
    ) -> Result<Self, RemoteRegistryError> {
        let canonical_root =
            TargetRoot::new(canonical_root).map_err(|error| RemoteRegistryError::InvalidRoot {
                reason: error.to_string(),
            })?;
        let category = category_from_wire_name(&descriptor.category).ok_or_else(|| {
            RemoteRegistryError::InvalidCategory {
                tool: descriptor.name.clone(),
                category: descriptor.category.clone(),
            }
        })?;
        let remote_class = RemoteToolClass::parse(&descriptor.remote_class).ok_or_else(|| {
            RemoteRegistryError::InvalidNodeClass {
                tool: descriptor.name.clone(),
                class: descriptor.remote_class.clone(),
            }
        })?;
        if !remote_class.is_forwarded() {
            return Err(RemoteRegistryError::InvalidNodeClass {
                tool: descriptor.name.clone(),
                class: descriptor.remote_class.clone(),
            });
        }
        let contract = match descriptor.contract.as_ref() {
            Some(value) => serde_json::from_value::<ToolContract>(value.clone()).map_err(|_| {
                RemoteRegistryError::InvalidContract {
                    tool: descriptor.name.clone(),
                }
            })?,
            None => fallback_contract,
        };
        if contract.name != descriptor.name {
            return Err(RemoteRegistryError::InvalidContract {
                tool: descriptor.name.clone(),
            });
        }
        Ok(Self {
            descriptor,
            category,
            remote_class,
            contract,
            connection: parking_lot::RwLock::new(connection),
            canonical_root,
            host_id: None,
            reconnector: None,
        })
    }

    /// Bind this proxy to its host and optional supervisor reconnector.
    pub fn with_remote_target(
        mut self,
        host_id: String,
        reconnector: Option<Arc<dyn RemoteAttachmentReconnector>>,
    ) -> Self {
        self.host_id = Some(host_id);
        self.reconnector = reconnector;
        self
    }

    pub fn descriptor(&self) -> &RemoteToolDescriptor {
        &self.descriptor
    }

    fn current_connection(&self) -> Arc<dyn RemoteNodeConnection> {
        Arc::clone(&self.connection.read())
    }

    fn install_connection(&self, connection: Arc<dyn RemoteNodeConnection>) {
        *self.connection.write() = connection;
    }

    fn structured_result(&self, output: String, elapsed: Duration) -> StructuredToolResult {
        let trust = match self.category {
            ToolCategory::ReadOnly => ToolTrust::LocalUntrusted,
            _ => ToolTrust::MutatingSideEffect,
        };
        StructuredToolResult::with_provenance(
            output,
            true,
            ToolProvenance {
                backend: "native".into(),
                implementation: format!("codegg/remote:{}", self.descriptor.name),
                version: None,
                elapsed_ms: Some(elapsed.as_millis() as u64),
                truncated: false,
                trust,
            },
        )
    }

    async fn cancel_invocation_on(
        &self,
        connection: &Arc<dyn RemoteNodeConnection>,
        invocation_id: &str,
    ) -> bool {
        let params = InvocationRefParams {
            root: self.canonical_root.as_str().to_owned(),
            invocation_id: invocation_id.to_owned(),
        };
        let Ok(value) = serde_json::to_value(params) else {
            return false;
        };
        match connection
            .request(Method::Cancel.as_str(), value, REMOTE_CANCEL_ACK_TIMEOUT)
            .await
        {
            Ok(value) => serde_json::from_value::<codegg_node_protocol::CancelResult>(value)
                .map(|result| result.acknowledged)
                .unwrap_or(false),
            Err(_) => false,
        }
    }

    async fn fetch_artifact(
        &self,
        connection: &Arc<dyn RemoteNodeConnection>,
        invocation_id: &str,
        expected_total: usize,
    ) -> Result<String, ToolError> {
        if expected_total > MAX_ARTIFACT_OUTPUT_BYTES {
            return Err(ToolError::Execution(format!(
                "remote tool '{}' output artifact exceeds the {} byte bound",
                self.descriptor.name, MAX_ARTIFACT_OUTPUT_BYTES
            )));
        }
        let mut output = String::new();
        let mut offset = 0usize;
        loop {
            let params = FetchOutputParams {
                root: self.canonical_root.as_str().to_owned(),
                invocation_id: invocation_id.to_owned(),
                offset,
            };
            let value = serde_json::to_value(&params).map_err(|_| {
                ToolError::Network("encode remote fetch_output request failed".into())
            })?;
            let value = connection
                .request(Method::FetchOutput.as_str(), value, REMOTE_FETCH_TIMEOUT)
                .await
                .map_err(|error| map_node_error(&self.descriptor.name, error))?;
            let chunk: FetchOutputResult = serde_json::from_value(value)
                .map_err(|_| ToolError::Network("invalid remote fetch_output response".into()))?;
            if chunk.invocation_id != invocation_id || chunk.offset != offset {
                return Err(ToolError::Network(
                    "remote output chunk did not match the requested invocation/offset".into(),
                ));
            }
            if chunk.total_bytes != expected_total || chunk.total_bytes > MAX_ARTIFACT_OUTPUT_BYTES
            {
                return Err(ToolError::Network(
                    "remote output artifact size changed while fetching".into(),
                ));
            }
            if output.len().saturating_add(chunk.data.len()) > MAX_ARTIFACT_OUTPUT_BYTES {
                return Err(ToolError::Execution(format!(
                    "remote tool '{}' output artifact exceeds the {} byte bound",
                    self.descriptor.name, MAX_ARTIFACT_OUTPUT_BYTES
                )));
            }
            output.push_str(&chunk.data);
            if chunk.eof {
                break;
            }
            match chunk.next_offset {
                Some(next) if next > offset => offset = next,
                _ => {
                    return Err(ToolError::Network(
                        "remote output chunk did not advance".into(),
                    ))
                }
            }
        }
        if output.len() != expected_total {
            return Err(ToolError::Network(
                "remote output artifact length mismatch".into(),
            ));
        }
        Ok(output)
    }

    /// Invoke this proxy with an explicit invocation id. The default path uses
    /// the tool-call invocation key when valid, else a fresh id; reconnect and
    /// resume code can reissue a known id to drain the same node invocation.
    async fn request_invoke(
        &self,
        connection: &Arc<dyn RemoteNodeConnection>,
        params_value: &Value,
        timeout: Duration,
        cancellation: Option<&tokio_util::sync::CancellationToken>,
        invocation_id: &str,
    ) -> Result<Result<Value, NodeClientError>, ToolError> {
        let invoke_future =
            connection.request(Method::Invoke.as_str(), params_value.clone(), timeout);
        tokio::pin!(invoke_future);
        if let Some(token) = cancellation {
            tokio::select! {
                biased;
                result = &mut invoke_future => Ok(result),
                _ = token.cancelled() => {
                    let _ = self.cancel_invocation_on(connection, invocation_id).await;
                    match tokio::time::timeout(REMOTE_CANCEL_OBSERVE_GRACE, &mut invoke_future)
                        .await
                    {
                        Ok(result) => Ok(result),
                        Err(_) => Err(ToolError::Execution(format!(
                            "remote tool '{}' was cancelled",
                            self.descriptor.name
                        ))),
                    }
                }
            }
        } else {
            Ok(invoke_future.await)
        }
    }

    fn decode_invoke_result(
        &self,
        value: Value,
        invocation_id: &str,
        context: &str,
    ) -> Result<InvokeResult, ToolError> {
        let outcome: InvokeResult = serde_json::from_value(value)
            .map_err(|_| ToolError::Network(format!("invalid remote {context} response")))?;
        if outcome.invocation_id != invocation_id {
            return Err(ToolError::Network(format!(
                "remote {context} response carried a different invocation id"
            )));
        }
        Ok(outcome)
    }

    async fn reconnect_after_close(
        &self,
        stale: &Arc<dyn RemoteNodeConnection>,
        wait: Duration,
    ) -> Result<Arc<dyn RemoteNodeConnection>, ToolError> {
        let no_reconnect = || {
            ToolError::Network(format!(
                "remote tool '{}': no reconnect path for the closed node connection",
                self.descriptor.name
            ))
        };
        let host_id = self.host_id.as_deref().ok_or_else(no_reconnect)?;
        let reconnector = self.reconnector.as_ref().ok_or_else(no_reconnect)?;
        let attachment = reconnector
            .reconnect(host_id, &self.canonical_root, stale, wait)
            .await
            .map_err(|error| error.into_tool_error(&self.descriptor.name))?;
        let connection = Arc::clone(&attachment.connection);
        self.install_connection(Arc::clone(&connection));
        Ok(connection)
    }

    async fn resume_after_disconnect(
        &self,
        stale: &Arc<dyn RemoteNodeConnection>,
        invocation_id: &str,
        params_value: &Value,
        request_timeout: Duration,
        cancellation: Option<&tokio_util::sync::CancellationToken>,
    ) -> Result<InvokeResult, ToolError> {
        let reconnect_wait = request_timeout.min(REMOTE_RECONNECT_WAIT);
        let connection = self.reconnect_after_close(stale, reconnect_wait).await?;
        let status_params = InvocationRefParams {
            root: self.canonical_root.as_str().to_owned(),
            invocation_id: invocation_id.to_owned(),
        };
        let status_value = serde_json::to_value(&status_params)
            .map_err(|_| ToolError::Network("encode remote invoke_status request failed".into()))?;
        let status_future = connection.request(
            Method::InvokeStatus.as_str(),
            status_value,
            REMOTE_STATUS_TIMEOUT,
        );
        let status_response = if let Some(token) = cancellation {
            tokio::select! {
                biased;
                result = status_future => result,
                _ = token.cancelled() => {
                    let _ = self.cancel_invocation_on(&connection, invocation_id).await;
                    return Err(ToolError::Execution(format!(
                        "remote tool '{}' was cancelled",
                        self.descriptor.name
                    )));
                }
            }
        } else {
            status_future.await
        };
        let outcome = match status_response {
            Ok(value) => self.decode_invoke_result(value, invocation_id, "invoke_status")?,
            Err(NodeClientError::Node(error))
                if matches!(error.class, ErrorClass::InvocationNotFound) =>
            {
                return Err(ToolError::Network(format!(
                    "remote tool '{}' lost its node invocation after a disconnect; the tool was not re-executed",
                    self.descriptor.name
                )));
            }
            Err(error) => return Err(map_node_error(&self.descriptor.name, error)),
        };
        if outcome.state == InvocationState::Running {
            let response = self
                .request_invoke(
                    &connection,
                    params_value,
                    request_timeout,
                    cancellation,
                    invocation_id,
                )
                .await?;
            let value = response.map_err(|error| map_node_error(&self.descriptor.name, error))?;
            return self.decode_invoke_result(value, invocation_id, "invoke");
        }
        Ok(outcome)
    }

    async fn finish_outcome(
        &self,
        outcome: InvokeResult,
        invocation_id: &str,
        started: Instant,
    ) -> Result<StructuredToolResult, ToolError> {
        match outcome.state {
            InvocationState::Cancelled => Err(ToolError::Execution(format!(
                "remote tool '{}' was cancelled",
                self.descriptor.name
            ))),
            InvocationState::Running => Err(ToolError::Network(format!(
                "remote tool '{}' is still running",
                self.descriptor.name
            ))),
            InvocationState::Completed => {
                if outcome.is_error {
                    let error = outcome.error.unwrap_or_else(|| {
                        NodeError::new(ErrorClass::ToolFailed, "remote tool failed")
                    });
                    Err(map_node_error(
                        &self.descriptor.name,
                        NodeClientError::Node(error),
                    ))
                } else if let Some(artifact) = outcome.output_artifact {
                    let connection = self.current_connection();
                    let output = self
                        .fetch_artifact(&connection, invocation_id, artifact.total_bytes)
                        .await?;
                    Ok(self.structured_result(output, started.elapsed()))
                } else {
                    Ok(self
                        .structured_result(outcome.output.unwrap_or_default(), started.elapsed()))
                }
            }
        }
    }

    pub async fn invoke_with_invocation_id(
        &self,
        invocation_id: &str,
        input: Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        if codegg_node_protocol::validate_invocation_id(invocation_id).is_err() {
            return Err(ToolError::Execution(
                "remote invocation id is invalid".into(),
            ));
        }
        let started = Instant::now();
        let (timeout_ms_opt, cancellation) = match ctx.as_ref() {
            Some(context) => (context.timeout_ms, context.cancellation.clone()),
            None => (None, None),
        };
        if cancellation
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
        {
            return Err(ToolError::Execution(format!(
                "remote tool '{}' was cancelled before dispatch",
                self.descriptor.name
            )));
        }
        let timeout_ms = timeout_ms_opt
            .unwrap_or(DEFAULT_INVOKE_TIMEOUT_MS)
            .clamp(1, MAX_INVOKE_TIMEOUT_MS);
        let params = InvokeParams {
            root: self.canonical_root.as_str().to_owned(),
            invocation_id: invocation_id.to_owned(),
            tool: self.descriptor.name.clone(),
            arguments: input,
            timeout_ms: Some(timeout_ms),
            max_inline_bytes: None,
        };
        let params_value = serde_json::to_value(&params)
            .map_err(|_| ToolError::Network("encode remote invoke request failed".into()))?;
        let request_timeout =
            Duration::from_millis(timeout_ms).saturating_add(REMOTE_INVOKE_RESPONSE_GRACE);
        let connection = self.current_connection();
        let response = self
            .request_invoke(
                &connection,
                &params_value,
                request_timeout,
                cancellation.as_ref(),
                invocation_id,
            )
            .await?;
        let outcome = match response {
            Ok(value) => self.decode_invoke_result(value, invocation_id, "invoke")?,
            Err(NodeClientError::Closed(_))
                if self.reconnector.is_some() && self.host_id.is_some() =>
            {
                if cancellation
                    .as_ref()
                    .is_some_and(|token| token.is_cancelled())
                {
                    return Err(ToolError::Execution(format!(
                        "remote tool '{}' was cancelled",
                        self.descriptor.name
                    )));
                }
                self.resume_after_disconnect(
                    &connection,
                    invocation_id,
                    &params_value,
                    request_timeout,
                    cancellation.as_ref(),
                )
                .await?
            }
            Err(error) => return Err(map_node_error(&self.descriptor.name, error)),
        };
        self.finish_outcome(outcome, invocation_id, started).await
    }
}

#[async_trait]
impl Tool for RemoteProxyTool {
    fn name(&self) -> &str {
        &self.descriptor.name
    }

    fn description(&self) -> &str {
        &self.descriptor.description
    }

    fn parameters(&self) -> Value {
        self.descriptor.parameters.clone()
    }

    fn category(&self) -> ToolCategory {
        self.category
    }

    fn remote_class(&self) -> RemoteToolClass {
        self.remote_class
    }

    fn defer_loading(&self) -> bool {
        self.descriptor.defer_loading
    }

    fn expose_in_definitions(&self) -> bool {
        self.descriptor.expose_in_definitions
    }

    fn has_functional_backend(&self) -> bool {
        self.descriptor.has_functional_backend
    }

    fn contract(&self, _tool_name: &str, _input_schema: Value) -> ToolContract {
        self.contract.clone()
    }

    async fn execute(&self, input: Value) -> Result<String, ToolError> {
        Ok(self.execute_structured(input, None).await?.output)
    }

    async fn execute_structured(
        &self,
        input: Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let invocation_id = ctx
            .as_ref()
            .and_then(|context| context.invocation_key.clone())
            .filter(|key| codegg_node_protocol::validate_invocation_id(key).is_ok())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        self.invoke_with_invocation_id(&invocation_id, input, ctx)
            .await
    }
}

/// Typed refusal registered in place of a per-target or must-refuse tool in a
/// remote-workspace registry. The metadata and contract are preserved so the
/// broker validates as usual and reports a disabled/refused outcome.
pub struct RemoteRefusalTool {
    name: String,
    description: String,
    parameters: Value,
    category: ToolCategory,
    remote_class: RemoteToolClass,
    contract: ToolContract,
    reason: String,
}

impl RemoteRefusalTool {
    pub fn from_tool(tool: &dyn Tool, remote_class: RemoteToolClass) -> Self {
        let name = tool.name().to_owned();
        let parameters = tool.parameters();
        let reason = match remote_class {
            RemoteToolClass::PerTarget => format!(
                "tool '{}' is per-target and is refused on a remote workspace until its target service is available (remote class: per_target)",
                name
            ),
            RemoteToolClass::MustRefuse => format!(
                "tool '{}' is refused on a remote workspace (remote class: must_refuse)",
                name
            ),
            _ => format!(
                "tool '{}' is not forwarded to a remote workspace (remote class: {})",
                name, remote_class
            ),
        };
        Self {
            name,
            description: tool.description().to_owned(),
            parameters: parameters.clone(),
            category: tool.category(),
            remote_class,
            contract: tool.contract(tool.name(), parameters),
            reason,
        }
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }
}

#[async_trait]
impl Tool for RemoteRefusalTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Value {
        self.parameters.clone()
    }

    fn category(&self) -> ToolCategory {
        self.category
    }

    fn remote_class(&self) -> RemoteToolClass {
        self.remote_class
    }

    fn expose_in_definitions(&self) -> bool {
        false
    }

    fn has_functional_backend(&self) -> bool {
        false
    }

    fn contract(&self, _tool_name: &str, _input_schema: Value) -> ToolContract {
        self.contract.clone()
    }

    async fn execute(&self, _input: Value) -> Result<String, ToolError> {
        Err(ToolError::Disabled(self.reason.clone()))
    }

    async fn execute_structured(
        &self,
        _input: Value,
        _ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        Err(ToolError::Disabled(self.reason.clone()))
    }
}

impl ToolRegistry {
    /// True when this registry was converted for a remote workspace.
    pub fn is_remote(&self) -> bool {
        self.remote_attachment.is_some()
    }

    /// Identity of the remote attachment this registry is bound to.
    pub fn remote_attachment(&self) -> Option<&RemoteAttachmentIdentity> {
        self.remote_attachment.as_ref()
    }

    /// Convert a locally constructed coordinator registry into a remote
    /// workspace registry:
    /// - forwarded / forwarded-process tools are replaced with node-metadata
    ///   proxies (and must exist on the node with matching metadata and class);
    /// - coordinator-only tools stay local;
    /// - per-target and must-refuse tools become typed refusal stubs.
    ///
    /// The local default working directory is cleared so the broker never
    /// rewrites remote-relative paths against a coordinator path, and the
    /// registry carries its remote attachment identity for the broker's cwd
    /// check and diagnostics.
    pub fn into_remote_registry(
        mut self,
        attachment: &RemoteAttachment,
    ) -> Result<Self, RemoteRegistryError> {
        let mut node_tools: HashMap<&str, &RemoteToolDescriptor> = HashMap::new();
        for descriptor in &attachment.tools {
            if node_tools
                .insert(descriptor.name.as_str(), descriptor)
                .is_some()
            {
                return Err(RemoteRegistryError::DuplicateNodeTool {
                    tool: descriptor.name.clone(),
                });
            }
        }
        let old_tools = std::mem::take(&mut self.tools);
        for (name, tool) in old_tools {
            let class = tool.remote_class();
            match class {
                RemoteToolClass::Forwarded | RemoteToolClass::ForwardedProcess => {
                    let descriptor = *node_tools
                        .get(name.as_str())
                        .ok_or_else(|| RemoteRegistryError::MissingOnNode { tool: name.clone() })?;
                    let node_class =
                        RemoteToolClass::parse(&descriptor.remote_class).ok_or_else(|| {
                            RemoteRegistryError::InvalidNodeClass {
                                tool: name.clone(),
                                class: descriptor.remote_class.clone(),
                            }
                        })?;
                    if category_from_wire_name(&descriptor.category).is_none() {
                        return Err(RemoteRegistryError::InvalidCategory {
                            tool: name.clone(),
                            category: descriptor.category.clone(),
                        });
                    }
                    if node_class != class {
                        return Err(RemoteRegistryError::ClassMismatch {
                            tool: name.clone(),
                            coordinator: class,
                            node: node_class,
                        });
                    }
                    if descriptor.name != name
                        || descriptor.description != tool.description()
                        || descriptor.parameters != tool.parameters()
                        || descriptor.category != category_wire_name(tool.category())
                    {
                        return Err(RemoteRegistryError::MetadataMismatch { tool: name.clone() });
                    }
                    let fallback_contract = tool.contract(&name, tool.parameters());
                    let proxy = RemoteProxyTool::from_descriptor(
                        descriptor.clone(),
                        Arc::clone(&attachment.connection),
                        attachment.canonical_root.as_str().to_owned(),
                        fallback_contract,
                    )?
                    .with_remote_target(attachment.host_id.clone(), attachment.reconnector.clone());
                    self.catalog.remove(&name);
                    self.register(proxy);
                }
                RemoteToolClass::CoordinatorOnly => {
                    self.tools.insert(name, tool);
                }
                RemoteToolClass::PerTarget | RemoteToolClass::MustRefuse => {
                    let refusal = RemoteRefusalTool::from_tool(tool.as_ref(), class);
                    self.catalog.remove(&name);
                    self.register(refusal);
                }
            }
        }
        self.default_working_directory = None;
        self.remote_attachment = Some(RemoteAttachmentIdentity {
            host_id: attachment.host_id.clone(),
            canonical_root: attachment.canonical_root.as_str().to_owned(),
            working_directory: attachment.working_directory.clone(),
            tool_count: attachment.tool_count,
            tool_names: attachment
                .tools
                .iter()
                .map(|descriptor| descriptor.name.clone())
                .collect(),
        });
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use async_trait::async_trait;
    use codegg_node_protocol::{
        CancelResult, InvocationState, InvokeResult, IsolationFacts, IsolationProfile, NodeError,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_util::sync::CancellationToken;

    use crate::remote::{NodeClientError, RemoteFailureCode, RemoteNodeConnection};
    use crate::tool::backend::{StructuredToolResult, ToolBackendKind, ToolExecutionContext};
    use crate::tool::bash::BashTool;
    use crate::tool::broker::{BrokerAuthority, BrokerError, BrokerInvocationContext, ToolBroker};
    use crate::tool::contract::ToolCaller;
    use crate::tool::read::ReadTool;
    use crate::tool::write::WriteTool;
    use crate::tool::RemoteToolClass;

    struct CoordOnlyTool;

    #[async_trait]
    impl Tool for CoordOnlyTool {
        fn remote_class(&self) -> RemoteToolClass {
            RemoteToolClass::CoordinatorOnly
        }

        fn name(&self) -> &str {
            "coord_only"
        }

        fn description(&self) -> &str {
            "coordinator-only test tool"
        }

        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object"})
        }

        fn category(&self) -> ToolCategory {
            ToolCategory::ReadOnly
        }

        async fn execute(&self, _input: Value) -> Result<String, ToolError> {
            Ok("coordinator-result".to_string())
        }
    }

    struct PerTargetTool;

    #[async_trait]
    impl Tool for PerTargetTool {
        fn remote_class(&self) -> RemoteToolClass {
            RemoteToolClass::PerTarget
        }

        fn name(&self) -> &str {
            "git_like"
        }

        fn description(&self) -> &str {
            "per-target test tool"
        }

        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object"})
        }

        fn category(&self) -> ToolCategory {
            ToolCategory::ReadOnly
        }

        async fn execute(&self, _input: Value) -> Result<String, ToolError> {
            Ok("per-target-should-not-run".to_string())
        }
    }

    struct MustRefuseTool;

    #[async_trait]
    impl Tool for MustRefuseTool {
        fn remote_class(&self) -> RemoteToolClass {
            RemoteToolClass::MustRefuse
        }

        fn name(&self) -> &str {
            "terminal_like"
        }

        fn description(&self) -> &str {
            "must-refuse test tool"
        }

        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object"})
        }

        fn category(&self) -> ToolCategory {
            ToolCategory::ReadOnly
        }

        async fn execute(&self, _input: Value) -> Result<String, ToolError> {
            Ok("must-refuse-should-not-run".to_string())
        }
    }

    struct LargeTool;

    #[async_trait]
    impl Tool for LargeTool {
        fn remote_class(&self) -> RemoteToolClass {
            RemoteToolClass::Forwarded
        }

        fn name(&self) -> &str {
            "large"
        }

        fn description(&self) -> &str {
            "large output test tool"
        }

        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object"})
        }

        fn category(&self) -> ToolCategory {
            ToolCategory::ReadOnly
        }

        async fn execute(&self, _input: Value) -> Result<String, ToolError> {
            Ok("abcdefghij".to_string())
        }
    }

    struct SlowTool;

    #[async_trait]
    impl Tool for SlowTool {
        fn remote_class(&self) -> RemoteToolClass {
            RemoteToolClass::Forwarded
        }

        fn name(&self) -> &str {
            "slow"
        }

        fn description(&self) -> &str {
            "slow test tool"
        }

        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object"})
        }

        fn category(&self) -> ToolCategory {
            ToolCategory::ReadOnly
        }

        async fn execute(&self, _input: Value) -> Result<String, ToolError> {
            Ok("slow".to_string())
        }

        async fn execute_structured(
            &self,
            _input: Value,
            ctx: Option<ToolExecutionContext>,
        ) -> Result<StructuredToolResult, ToolError> {
            let token = ctx
                .as_ref()
                .and_then(|context| context.cancellation.clone());
            if let Some(token) = token {
                tokio::select! {
                    _ = token.cancelled() => {
                        return Err(ToolError::Execution("cancelled on node".to_string()));
                    }
                    _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                }
            }
            Ok(StructuredToolResult::legacy("slow", "slow".to_string()))
        }
    }

    struct EchoTool;

    #[async_trait]
    impl Tool for EchoTool {
        fn remote_class(&self) -> RemoteToolClass {
            RemoteToolClass::Forwarded
        }

        fn name(&self) -> &str {
            "echo"
        }

        fn description(&self) -> &str {
            "echo test tool"
        }

        fn parameters(&self) -> Value {
            serde_json::json!({
                "type": "object",
                "properties": {"value": {"type": "string"}},
                "required": ["value"]
            })
        }

        fn category(&self) -> ToolCategory {
            ToolCategory::ReadOnly
        }

        async fn execute(&self, input: Value) -> Result<String, ToolError> {
            Ok(input["value"].as_str().unwrap_or_default().to_string())
        }

        async fn execute_structured(
            &self,
            input: Value,
            _ctx: Option<ToolExecutionContext>,
        ) -> Result<StructuredToolResult, ToolError> {
            Ok(StructuredToolResult::legacy(
                "echo",
                input["value"].as_str().unwrap_or_default().to_string(),
            ))
        }
    }

    struct FakeNode {
        registry: Arc<ToolRegistry>,
        root: String,
        working_directory: PathBuf,
        inline_max_bytes: usize,
        artifact_chunk_bytes: usize,
        artifacts: Mutex<HashMap<String, String>>,
        invocations: Mutex<HashMap<String, CancellationToken>>,
        requests: Mutex<Vec<(String, Value)>>,
        scripted_failures: Mutex<HashMap<String, ErrorClass>>,
        scripted_artifact_bytes: Mutex<Option<usize>>,
        barrier: Mutex<Option<Arc<tokio::sync::Barrier>>>,
        invoke_started: tokio::sync::Notify,
    }

    fn fake_node(
        registry: ToolRegistry,
        root: &Path,
        inline_max_bytes: usize,
        artifact_chunk_bytes: usize,
    ) -> Arc<FakeNode> {
        Arc::new(FakeNode {
            registry: Arc::new(registry),
            root: root.to_string_lossy().into_owned(),
            working_directory: root.to_path_buf(),
            inline_max_bytes,
            artifact_chunk_bytes,
            artifacts: Mutex::new(HashMap::new()),
            invocations: Mutex::new(HashMap::new()),
            requests: Mutex::new(Vec::new()),
            scripted_failures: Mutex::new(HashMap::new()),
            scripted_artifact_bytes: Mutex::new(None),
            barrier: Mutex::new(None),
            invoke_started: tokio::sync::Notify::new(),
        })
    }

    fn fake_node_inline(registry: ToolRegistry, root: &Path) -> Arc<FakeNode> {
        fake_node(registry, root, 1024 * 1024, 3)
    }

    impl FakeNode {
        fn request_methods(&self) -> Vec<String> {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .map(|(method, _)| method.clone())
                .collect()
        }

        fn invoke_params(&self) -> Vec<InvokeParams> {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(method, _)| method == "invoke")
                .map(|(_, params)| serde_json::from_value(params.clone()).expect("invoke params"))
                .collect()
        }

        fn last_invoke_params(&self) -> InvokeParams {
            self.invoke_params()
                .into_iter()
                .last()
                .expect("at least one invoke request")
        }

        fn cancel_params(&self) -> Vec<InvocationRefParams> {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(method, _)| method == "cancel")
                .map(|(_, params)| serde_json::from_value(params.clone()).expect("cancel params"))
                .collect()
        }

        async fn invoke(&self, params: Value) -> Result<Value, NodeClientError> {
            let params: InvokeParams =
                serde_json::from_value(params).map_err(|_| NodeClientError::InvalidResponse)?;
            if params.root != self.root {
                return Err(NodeClientError::Node(NodeError::new(
                    ErrorClass::AttachmentNotFound,
                    "unknown attachment root",
                )));
            }
            let barrier = self.barrier.lock().unwrap().clone();
            if let Some(barrier) = barrier {
                barrier.wait().await;
            }
            if let Some(class) = self
                .scripted_failures
                .lock()
                .unwrap()
                .get(&params.tool)
                .copied()
            {
                let result = InvokeResult::failed(
                    &params.invocation_id,
                    NodeError::new(class, "scripted failure"),
                );
                return Ok(serde_json::to_value(result).expect("serialize"));
            }
            if let Some(total) = *self.scripted_artifact_bytes.lock().unwrap() {
                let result = InvokeResult::completed_artifact(&params.invocation_id, total);
                return Ok(serde_json::to_value(result).expect("serialize"));
            }
            let Some(tool) = self.registry.get(&params.tool) else {
                let result = InvokeResult::failed(
                    &params.invocation_id,
                    NodeError::new(
                        ErrorClass::ToolNotFound,
                        "tool is not available on the node",
                    ),
                );
                return Ok(serde_json::to_value(result).expect("serialize"));
            };
            let token = CancellationToken::new();
            self.invocations
                .lock()
                .unwrap()
                .insert(params.invocation_id.clone(), token.clone());
            let mut ctx = ToolExecutionContext::with_backend(ToolBackendKind::Native);
            ctx.cwd = self.working_directory.clone();
            ctx.cancellation = Some(token.clone());
            ctx.timeout_ms = params.timeout_ms;
            ctx.invocation_key = Some(params.invocation_id.clone());
            ctx.sandbox_profile = Some("workspace_write".to_string());
            self.invoke_started.notify_one();
            let result = tool.execute_structured(params.arguments, Some(ctx)).await;
            if token.is_cancelled() {
                let result = InvokeResult::cancelled(&params.invocation_id, "invocation cancelled");
                return Ok(serde_json::to_value(result).expect("serialize"));
            }
            let outcome = match result {
                Ok(result) => {
                    if result.output.len() > self.inline_max_bytes {
                        let total = result.output.len();
                        self.artifacts
                            .lock()
                            .unwrap()
                            .insert(params.invocation_id.clone(), result.output);
                        InvokeResult::completed_artifact(&params.invocation_id, total)
                    } else {
                        InvokeResult::completed(&params.invocation_id, result.output, false, None)
                    }
                }
                Err(error) => InvokeResult::failed(
                    &params.invocation_id,
                    NodeError::new(ErrorClass::ToolFailed, format!("tool failed: {error}")),
                ),
            };
            Ok(serde_json::to_value(outcome).expect("serialize"))
        }

        async fn cancel(&self, params: Value) -> Result<Value, NodeClientError> {
            let params: InvocationRefParams =
                serde_json::from_value(params).map_err(|_| NodeClientError::InvalidResponse)?;
            let acknowledged = match self
                .invocations
                .lock()
                .unwrap()
                .get(&params.invocation_id)
                .cloned()
            {
                Some(token) => {
                    token.cancel();
                    true
                }
                None => false,
            };
            let result = CancelResult {
                acknowledged,
                state: None,
            };
            Ok(serde_json::to_value(result).expect("serialize"))
        }

        async fn fetch_output(&self, params: Value) -> Result<Value, NodeClientError> {
            let params: FetchOutputParams =
                serde_json::from_value(params).map_err(|_| NodeClientError::InvalidResponse)?;
            let output = self
                .artifacts
                .lock()
                .unwrap()
                .get(&params.invocation_id)
                .cloned()
                .ok_or_else(|| {
                    NodeClientError::Node(NodeError::new(
                        ErrorClass::OutputNotFound,
                        "artifact not found",
                    ))
                })?;
            let bytes = output.as_bytes();
            if params.offset > bytes.len() {
                return Err(NodeClientError::Node(NodeError::new(
                    ErrorClass::InvalidParams,
                    "offset past end",
                )));
            }
            let end = (params.offset + self.artifact_chunk_bytes).min(bytes.len());
            let eof = end == bytes.len();
            let data = String::from_utf8(bytes[params.offset..end].to_vec()).map_err(|_| {
                NodeClientError::Node(NodeError::new(ErrorClass::Internal, "non-utf8 chunk"))
            })?;
            let result = FetchOutputResult {
                invocation_id: params.invocation_id,
                offset: params.offset,
                total_bytes: bytes.len(),
                data,
                next_offset: if eof { None } else { Some(end) },
                eof,
            };
            Ok(serde_json::to_value(result).expect("serialize"))
        }
    }

    #[async_trait]
    impl RemoteNodeConnection for FakeNode {
        async fn request(
            &self,
            method: &str,
            params: Value,
            _timeout: Duration,
        ) -> Result<Value, NodeClientError> {
            self.requests
                .lock()
                .unwrap()
                .push((method.to_string(), params.clone()));
            match method {
                "invoke" => self.invoke(params).await,
                "cancel" => self.cancel(params).await,
                "fetch_output" => self.fetch_output(params).await,
                other => Err(NodeClientError::Node(NodeError::new(
                    ErrorClass::UnknownMethod,
                    format!("unknown method {other}"),
                ))),
            }
        }

        async fn wait_closed(&self) -> RemoteFailureCode {
            std::future::pending::<RemoteFailureCode>().await
        }

        async fn shutdown(&self) {}
    }

    enum ScriptedOutcome {
        FailedResult(ErrorClass),
        RpcError(ErrorClass),
        Running,
        Timeout,
        Closed,
        InvalidResponse,
    }

    struct ScriptedConnection {
        outcome: ScriptedOutcome,
        methods: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl RemoteNodeConnection for ScriptedConnection {
        async fn request(
            &self,
            method: &str,
            params: Value,
            _timeout: Duration,
        ) -> Result<Value, NodeClientError> {
            self.methods.lock().unwrap().push(method.to_string());
            match &self.outcome {
                ScriptedOutcome::FailedResult(class) => {
                    let invocation_id = params["invocationId"]
                        .as_str()
                        .unwrap_or("scripted")
                        .to_string();
                    let result = InvokeResult::failed(
                        invocation_id,
                        NodeError::new(*class, "scripted failure"),
                    );
                    Ok(serde_json::to_value(result).expect("serialize"))
                }
                ScriptedOutcome::RpcError(class) => Err(NodeClientError::Node(NodeError::new(
                    *class,
                    "scripted rpc failure",
                ))),
                ScriptedOutcome::Running => {
                    let invocation_id = params["invocationId"]
                        .as_str()
                        .unwrap_or("scripted")
                        .to_string();
                    Ok(serde_json::to_value(InvokeResult::running(invocation_id))
                        .expect("serialize"))
                }
                ScriptedOutcome::Timeout => Err(NodeClientError::Timeout),
                ScriptedOutcome::Closed => {
                    Err(NodeClientError::Closed(RemoteFailureCode::Unreachable))
                }
                ScriptedOutcome::InvalidResponse => Err(NodeClientError::InvalidResponse),
            }
        }

        async fn wait_closed(&self) -> RemoteFailureCode {
            RemoteFailureCode::Unreachable
        }

        async fn shutdown(&self) {}
    }

    fn read_proxy(outcome: ScriptedOutcome) -> RemoteProxyTool {
        let read = ReadTool::new();
        let parameters = read.parameters();
        let contract = read.contract("read", parameters);
        RemoteProxyTool::from_descriptor(
            descriptor_for_tool(&read),
            Arc::new(ScriptedConnection {
                outcome,
                methods: Mutex::new(Vec::new()),
            }),
            "/srv/remote".to_string(),
            contract,
        )
        .expect("scripted proxy")
    }

    fn base_registry(root: &Path) -> ToolRegistry {
        let mut registry = ToolRegistry::new();
        registry.register(ReadTool::new().with_allowed_root(root.to_path_buf()));
        registry.register(WriteTool::new().with_allowed_root(root.to_path_buf()));
        registry.register(
            BashTool::new()
                .with_workspace_root(root.to_path_buf())
                .with_default_workdir(root.to_path_buf()),
        );
        registry
    }

    fn test_isolation() -> IsolationFacts {
        IsolationFacts {
            backend: "test".to_string(),
            abi: None,
            guarantees: Vec::new(),
            limits: Vec::new(),
        }
    }

    fn attachment_with_tools(
        host_id: &str,
        root: &str,
        tools: Vec<RemoteToolDescriptor>,
        connection: Arc<dyn RemoteNodeConnection>,
    ) -> RemoteAttachment {
        let result = AttachResult {
            canonical_root: root.to_string(),
            working_directory: root.to_string(),
            tool_count: tools.len(),
            requested_isolation: IsolationProfile::WorkspaceWrite,
            obtained_isolation: test_isolation(),
            tools,
        };
        RemoteAttachment::from_attach_result(host_id, connection, result).expect("attachment")
    }

    fn attachment_for(
        host_id: &str,
        root: &Path,
        node: &FakeNode,
        connection: Arc<dyn RemoteNodeConnection>,
    ) -> RemoteAttachment {
        attachment_with_tools(
            host_id,
            &root.to_string_lossy(),
            registry_remote_tool_descriptors(&node.registry),
            connection,
        )
    }

    fn broker_ctx(cwd: PathBuf) -> BrokerInvocationContext {
        let grant = {
            let g = codegg_core::jobs::ToolAuthorityGrant {
                schema_version: 1,
                grant_id: "test-grant".into(),
                principal_ref: "test".into(),
                workspace_id: "ws-test".into(),
                workspace_path_policy_id: "workspace:ws-test".into(),
                session_id: None,
                agent_id: None,
                turn_id: None,
                permission_mode: None,
                policy_revision: "test-v1".into(),
                allowed_caller_class: "agent".into(),
                allowed_effect_class: "non_idempotent".into(),
                manifest_digest: "sha256:test".into(),
                source_digest: String::new(),
                ir_digest: String::new(),
                contract_digest: String::new(),
                contract_snapshot_json: String::new(),
                issued_at: chrono::Utc::now().timestamp_millis(),
                expires_at: None,
                revoked_at: None,
                decision_digest: String::new(),
            };
            let decision_digest = g.compute_digest();
            codegg_core::jobs::ToolAuthorityGrant {
                decision_digest,
                ..g
            }
        };
        BrokerInvocationContext {
            plan_mode: false,
            writer_fence: None,
            process_admission: None,
            caller: ToolCaller::Agent,
            cwd,
            session_id: None,
            workspace_id: None,
            agent_id: None,
            turn_id: None,
            job_id: None,
            attempt_id: None,
            permission_mode: None,
            timeout_ms: None,
            submission_key: None,
            authority: BrokerAuthority::from_grant(grant),
            cancellation: None,
            deadline: None,
            principal_ref: None,
            workspace_path_policy_id: Some("workspace:ws-test".into()),
            workspace_path_policy_revision: Some("path-policy-r1".into()),
            allowed_tools: None,
            current_policy_revision: None,
            execution_audit: None,
            audit_emitter: None,
            execution_authorization: None,
        }
    }

    #[tokio::test]
    async fn remote_registry_exposes_node_metadata_and_refuses_non_forwarded_classes() {
        let node_dir = tempfile::tempdir().expect("node dir");
        let local_dir = tempfile::tempdir().expect("local dir");
        let node_registry = base_registry(node_dir.path());
        let node = fake_node_inline(node_registry, node_dir.path());
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let mut coordinator = base_registry(local_dir.path());
        coordinator.register(CoordOnlyTool);
        coordinator.register(PerTargetTool);
        coordinator.register(MustRefuseTool);
        coordinator.default_working_directory = Some(local_dir.path().to_path_buf());
        let attachment = attachment_for("rh_test", node_dir.path(), &node, Arc::clone(&connection));
        let remote = coordinator
            .into_remote_registry(&attachment)
            .expect("remote registry");
        assert!(remote.is_remote());
        let identity = remote.remote_attachment().expect("remote identity");
        assert_eq!(identity.host_id, "rh_test");
        assert_eq!(identity.canonical_root, node_dir.path().to_string_lossy());
        assert_eq!(identity.tool_count, node.registry.tool_names().count());
        assert!(remote.default_working_directory.is_none());
        for descriptor in registry_remote_tool_descriptors(&node.registry) {
            let tool = remote.get(&descriptor.name).expect("proxy tool");
            assert_eq!(tool.description(), descriptor.description);
            assert_eq!(tool.parameters(), descriptor.parameters);
            assert_eq!(category_wire_name(tool.category()), descriptor.category);
            assert_eq!(tool.remote_class().as_str(), descriptor.remote_class);
            let node_tool = node.registry.get(&descriptor.name).expect("node tool");
            let proxy_contract =
                serde_json::to_value(tool.contract(&descriptor.name, tool.parameters()))
                    .expect("proxy contract json");
            let node_contract =
                serde_json::to_value(node_tool.contract(&descriptor.name, node_tool.parameters()))
                    .expect("node contract json");
            assert_eq!(proxy_contract, node_contract);
        }
        let coord_only = remote.get("coord_only").expect("coordinator-only tool");
        assert_eq!(coord_only.remote_class(), RemoteToolClass::CoordinatorOnly);
        let coord_output = coord_only
            .execute_structured(serde_json::json!({}), None)
            .await
            .expect("coordinator tool runs locally");
        assert_eq!(coord_output.output, "coordinator-result");
        for (name, class_fragment) in [("git_like", "per_target"), ("terminal_like", "must_refuse")]
        {
            let tool = remote.get(name).expect("refusal tool");
            assert_eq!(tool.remote_class().as_str(), class_fragment);
            assert!(!tool.expose_in_definitions());
            assert!(!tool.has_functional_backend());
            let error = tool
                .execute_structured(serde_json::json!({}), None)
                .await
                .expect_err("refusal tool must fail");
            assert!(
                matches!(error, ToolError::Disabled(ref reason) if reason.contains(class_fragment)),
                "unexpected refusal: {error}"
            );
        }
    }

    #[test]
    fn remote_registry_rejects_bad_node_descriptors() {
        let node_dir = tempfile::tempdir().expect("node dir");
        let local_dir = tempfile::tempdir().expect("local dir");
        let node_registry = base_registry(node_dir.path());
        let node = fake_node_inline(node_registry, node_dir.path());
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let read_descriptor = registry_remote_tool_descriptors(&node.registry)
            .into_iter()
            .find(|descriptor| descriptor.name == "read")
            .expect("read descriptor")
            .clone();
        let convert = |tools: Vec<RemoteToolDescriptor>| {
            let mut coordinator = ToolRegistry::new();
            coordinator.register(ReadTool::new().with_allowed_root(local_dir.path().to_path_buf()));
            let attachment = attachment_with_tools(
                "rh_test",
                &node_dir.path().to_string_lossy(),
                tools,
                Arc::clone(&connection),
            );
            coordinator.into_remote_registry(&attachment)
        };
        assert_eq!(
            convert(Vec::new()).err(),
            Some(RemoteRegistryError::MissingOnNode {
                tool: "read".into()
            })
        );
        assert_eq!(
            convert(vec![read_descriptor.clone(), read_descriptor.clone()]).err(),
            Some(RemoteRegistryError::DuplicateNodeTool {
                tool: "read".into()
            })
        );
        let mut invalid_class = read_descriptor.clone();
        invalid_class.remote_class = "tunneled".into();
        assert_eq!(
            convert(vec![invalid_class]).err(),
            Some(RemoteRegistryError::InvalidNodeClass {
                tool: "read".into(),
                class: "tunneled".into()
            })
        );
        let mut class_mismatch = read_descriptor.clone();
        class_mismatch.remote_class = "coordinator_only".into();
        assert_eq!(
            convert(vec![class_mismatch]).err(),
            Some(RemoteRegistryError::ClassMismatch {
                tool: "read".into(),
                coordinator: RemoteToolClass::Forwarded,
                node: RemoteToolClass::CoordinatorOnly
            })
        );
        let mut invalid_category = read_descriptor.clone();
        invalid_category.category = "bogus".into();
        assert_eq!(
            convert(vec![invalid_category]).err(),
            Some(RemoteRegistryError::InvalidCategory {
                tool: "read".into(),
                category: "bogus".into()
            })
        );
        let mut metadata = read_descriptor.clone();
        metadata.description.push_str(" altered");
        assert_eq!(
            convert(vec![metadata]).err(),
            Some(RemoteRegistryError::MetadataMismatch {
                tool: "read".into()
            })
        );
        let mut contract = read_descriptor;
        contract.contract = Some(serde_json::json!({
            "name": "read",
            "caller_policy": "bogus"
        }));
        assert_eq!(
            convert(vec![contract]).err(),
            Some(RemoteRegistryError::InvalidContract {
                tool: "read".into()
            })
        );
        let invalid_root = RemoteAttachment::from_attach_result(
            "rh_test",
            Arc::clone(&connection),
            AttachResult {
                canonical_root: "relative/root".to_string(),
                working_directory: "relative/root".to_string(),
                tool_count: 0,
                requested_isolation: IsolationProfile::ReadOnly,
                obtained_isolation: test_isolation(),
                tools: Vec::new(),
            },
        )
        .err();
        assert!(matches!(
            invalid_root,
            Some(RemoteRegistryError::InvalidRoot { .. })
        ));
    }

    #[tokio::test]
    async fn forwarded_read_write_and_bash_run_on_node_and_leave_local_disk_untouched() {
        let local_dir = tempfile::tempdir().expect("local dir");
        let node_dir = tempfile::tempdir().expect("node dir");
        std::fs::write(local_dir.path().join("target.txt"), "local-content")
            .expect("local fixture");
        std::fs::write(node_dir.path().join("target.txt"), "remote-content").expect("node fixture");
        let node_registry = base_registry(node_dir.path());
        let node = fake_node_inline(node_registry, node_dir.path());
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let mut coordinator = base_registry(local_dir.path());
        coordinator.default_working_directory = Some(local_dir.path().to_path_buf());
        let attachment = attachment_for("rh_test", node_dir.path(), &node, Arc::clone(&connection));
        let remote = coordinator
            .into_remote_registry(&attachment)
            .expect("remote registry");
        let broker = ToolBroker::new(&remote);
        let missing_local_cwd = local_dir.path().join("not-a-local-dir");
        let read = broker
            .execute(
                &remote,
                "read",
                serde_json::json!({"path": "target.txt"}),
                broker_ctx(missing_local_cwd.clone()),
            )
            .await
            .expect("read through broker");
        assert_eq!(
            read.value.terminal_status,
            crate::tool::contract::ToolTerminalStatus::Success
        );
        assert!(
            read.value.display.contains("remote-content"),
            "unexpected read output: {}",
            read.value.display
        );
        assert!(!read.value.display.contains("local-content"));
        let provenance = read.value.provenance.expect("provenance");
        assert_eq!(provenance.implementation, "codegg/remote:read");
        assert_eq!(
            std::fs::read_to_string(local_dir.path().join("target.txt")).expect("local file"),
            "local-content"
        );
        assert_eq!(
            node.last_invoke_params().arguments,
            serde_json::json!({"path": "target.txt"})
        );
        let write = broker
            .execute(
                &remote,
                "write",
                serde_json::json!({
                    "path": "written-remote.txt",
                    "content": "written-remote-content"
                }),
                broker_ctx(missing_local_cwd.clone()),
            )
            .await
            .expect("write through broker");
        assert_eq!(
            write.value.terminal_status,
            crate::tool::contract::ToolTerminalStatus::Success
        );
        assert_eq!(
            std::fs::read_to_string(node_dir.path().join("written-remote.txt"))
                .expect("remote write"),
            "written-remote-content"
        );
        assert!(!local_dir.path().join("written-remote.txt").exists());
        let bash = broker
            .execute(
                &remote,
                "bash",
                serde_json::json!({"command": "printf '%s' bash-remote > bash-created.txt"}),
                broker_ctx(missing_local_cwd.clone()),
            )
            .await
            .expect("bash through broker");
        assert_eq!(
            bash.value.terminal_status,
            crate::tool::contract::ToolTerminalStatus::Success
        );
        assert_eq!(
            std::fs::read_to_string(node_dir.path().join("bash-created.txt"))
                .expect("remote bash write"),
            "bash-remote"
        );
        assert!(!local_dir.path().join("bash-created.txt").exists());
        assert!(!missing_local_cwd.exists());
    }

    #[tokio::test]
    async fn broker_denies_unverified_and_malformed_proxy_calls_before_node_dispatch() {
        let local_dir = tempfile::tempdir().expect("local dir");
        let node_dir = tempfile::tempdir().expect("node dir");
        let node_registry = base_registry(node_dir.path());
        let node = fake_node_inline(node_registry, node_dir.path());
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let coordinator = base_registry(local_dir.path());
        let attachment = attachment_for("rh_test", node_dir.path(), &node, Arc::clone(&connection));
        let remote = coordinator
            .into_remote_registry(&attachment)
            .expect("remote registry");
        let broker = ToolBroker::new(&remote);
        let mut denied_ctx = broker_ctx(local_dir.path().to_path_buf());
        denied_ctx.authority = BrokerAuthority::untrusted();
        let denied = broker
            .execute(
                &remote,
                "read",
                serde_json::json!({"path": "target.txt"}),
                denied_ctx,
            )
            .await
            .expect_err("unverified call denied");
        assert!(
            matches!(denied, BrokerError::CallerDenied { .. }),
            "unexpected broker error: {denied:?}"
        );
        let malformed = broker
            .execute(
                &remote,
                "read",
                serde_json::json!({}),
                broker_ctx(local_dir.path().to_path_buf()),
            )
            .await
            .expect_err("schema failure");
        assert!(
            matches!(malformed, BrokerError::Execution(ref reason) if reason.contains("schema")),
            "unexpected broker error: {malformed:?}"
        );
        assert!(
            node.request_methods().is_empty(),
            "denied calls must not reach the node"
        );
    }

    #[tokio::test]
    async fn proxy_maps_node_and_transport_failures_to_typed_tool_errors() {
        let timeout = read_proxy(ScriptedOutcome::FailedResult(ErrorClass::Timeout))
            .invoke_with_invocation_id("inv-timeout", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("timeout");
        assert!(
            matches!(timeout, ToolError::Timeout(_)),
            "unexpected: {timeout:?}"
        );
        let not_found = read_proxy(ScriptedOutcome::FailedResult(ErrorClass::ToolNotFound))
            .invoke_with_invocation_id("inv-not-found", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("not found");
        assert!(
            matches!(not_found, ToolError::NotFound(_)),
            "unexpected: {not_found:?}"
        );
        let cancelled = read_proxy(ScriptedOutcome::FailedResult(ErrorClass::Cancelled))
            .invoke_with_invocation_id("inv-cancelled", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("cancelled");
        assert!(
            matches!(cancelled, ToolError::Execution(_)),
            "unexpected: {cancelled:?}"
        );
        let remote_lost = read_proxy(ScriptedOutcome::RpcError(ErrorClass::RemoteLost))
            .invoke_with_invocation_id("inv-lost", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("remote lost");
        assert!(
            matches!(remote_lost, ToolError::Network(_)),
            "unexpected: {remote_lost:?}"
        );
        let capability = read_proxy(ScriptedOutcome::RpcError(ErrorClass::UnsupportedCapability))
            .invoke_with_invocation_id("inv-cap", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("capability");
        assert!(
            matches!(capability, ToolError::BackendUnavailable(_)),
            "unexpected: {capability:?}"
        );
        let permission = read_proxy(ScriptedOutcome::RpcError(ErrorClass::PermissionDenied))
            .invoke_with_invocation_id("inv-perm", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("permission");
        assert!(
            matches!(permission, ToolError::Execution(_)),
            "unexpected: {permission:?}"
        );
        let running = read_proxy(ScriptedOutcome::Running)
            .invoke_with_invocation_id("inv-running", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("running");
        assert!(
            matches!(running, ToolError::Network(_)),
            "unexpected: {running:?}"
        );
        let transport_timeout = read_proxy(ScriptedOutcome::Timeout)
            .invoke_with_invocation_id(
                "inv-transport-timeout",
                serde_json::json!({"path": "x"}),
                None,
            )
            .await
            .expect_err("transport timeout");
        assert!(
            matches!(transport_timeout, ToolError::Timeout(_)),
            "unexpected: {transport_timeout:?}"
        );
        let closed = read_proxy(ScriptedOutcome::Closed)
            .invoke_with_invocation_id("inv-closed", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("closed");
        assert!(
            matches!(closed, ToolError::Network(_)),
            "unexpected: {closed:?}"
        );
        let invalid = read_proxy(ScriptedOutcome::InvalidResponse)
            .invoke_with_invocation_id("inv-invalid", serde_json::json!({"path": "x"}), None)
            .await
            .expect_err("invalid");
        assert!(
            matches!(invalid, ToolError::Network(_)),
            "unexpected: {invalid:?}"
        );
    }

    #[tokio::test]
    async fn proxy_fetches_chunked_artifact_and_rejects_oversized_artifacts() {
        let local_dir = tempfile::tempdir().expect("local dir");
        let node_dir = tempfile::tempdir().expect("node dir");
        let mut node_registry = ToolRegistry::new();
        node_registry.register(LargeTool);
        let node = fake_node(node_registry, node_dir.path(), 4, 3);
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let mut coordinator = ToolRegistry::new();
        coordinator.register(LargeTool);
        let attachment = attachment_for("rh_test", node_dir.path(), &node, Arc::clone(&connection));
        let remote = coordinator
            .into_remote_registry(&attachment)
            .expect("remote registry");
        let proxy = remote.get("large").expect("large proxy");
        let result = proxy
            .execute_structured(serde_json::json!({}), None)
            .await
            .expect("chunked artifact output");
        assert_eq!(result.output, "abcdefghij");
        let provenance = result.provenance.expect("provenance");
        assert_eq!(provenance.implementation, "codegg/remote:large");
        let fetch_count = node
            .request_methods()
            .into_iter()
            .filter(|method| method == "fetch_output")
            .count();
        assert_eq!(fetch_count, 4);
        *node.scripted_artifact_bytes.lock().unwrap() =
            Some(MAX_ARTIFACT_OUTPUT_BYTES.saturating_add(1));
        let oversized = proxy
            .execute_structured(serde_json::json!({}), None)
            .await
            .expect_err("oversized artifact refused");
        assert!(
            matches!(oversized, ToolError::Execution(ref message) if message.contains("exceeds")),
            "unexpected: {oversized:?}"
        );
        let fetch_after = node
            .request_methods()
            .into_iter()
            .filter(|method| method == "fetch_output")
            .count();
        assert_eq!(fetch_after, 4);
        assert!(!local_dir.path().join("artifact").exists());
    }

    #[tokio::test]
    async fn proxy_cancellation_sends_cancel_and_pre_dispatch_cancel_skips_node() {
        let local_dir = tempfile::tempdir().expect("local dir");
        let node_dir = tempfile::tempdir().expect("node dir");
        let mut node_registry = ToolRegistry::new();
        node_registry.register(SlowTool);
        let node = fake_node_inline(node_registry, node_dir.path());
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let mut coordinator = ToolRegistry::new();
        coordinator.register(SlowTool);
        let attachment = attachment_for("rh_test", node_dir.path(), &node, Arc::clone(&connection));
        let remote = coordinator
            .into_remote_registry(&attachment)
            .expect("remote registry");
        let proxy = remote.get("slow").expect("slow proxy");
        let token = CancellationToken::new();
        let cancel = token.clone();
        let mut ctx = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        ctx.cwd = local_dir.path().to_path_buf();
        ctx.invocation_key = Some("cancel-inv-1".to_string());
        ctx.cancellation = Some(token);
        let node_waiter = Arc::clone(&node);
        let cancel_future = async move {
            node_waiter.invoke_started.notified().await;
            cancel.cancel();
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                proxy.execute_structured(serde_json::json!({}), Some(ctx)),
                cancel_future
            )
        })
        .await
        .expect("cancel completes");
        let error = result.expect_err("cancelled invocation");
        assert!(
            matches!(error, ToolError::Execution(ref message) if message.contains("cancelled")),
            "unexpected: {error:?}"
        );
        let cancel_requests = node.cancel_params();
        assert_eq!(cancel_requests.len(), 1);
        assert_eq!(cancel_requests[0].invocation_id, "cancel-inv-1");
        assert_eq!(cancel_requests[0].root, node_dir.path().to_string_lossy());
        assert_eq!(node.last_invoke_params().invocation_id, "cancel-inv-1");
        let before = node.request_methods().len();
        let mut pre = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        pre.cwd = local_dir.path().to_path_buf();
        pre.invocation_key = Some("cancel-inv-pre".to_string());
        let pre_token = CancellationToken::new();
        pre_token.cancel();
        pre.cancellation = Some(pre_token);
        let pre_error = proxy
            .execute_structured(serde_json::json!({}), Some(pre))
            .await
            .expect_err("pre-cancelled invocation");
        assert!(
            matches!(pre_error, ToolError::Execution(ref message) if message.contains("before dispatch")),
            "unexpected: {pre_error:?}"
        );
        assert_eq!(node.request_methods().len(), before);
    }

    #[tokio::test]
    async fn proxy_uses_stable_invocation_ids_and_multiplexes_concurrent_calls() {
        let local_dir = tempfile::tempdir().expect("local dir");
        let node_dir = tempfile::tempdir().expect("node dir");
        let mut node_registry = ToolRegistry::new();
        node_registry.register(EchoTool);
        let node = fake_node_inline(node_registry, node_dir.path());
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let mut coordinator = ToolRegistry::new();
        coordinator.register(EchoTool);
        let attachment = attachment_for("rh_test", node_dir.path(), &node, Arc::clone(&connection));
        let remote = coordinator
            .into_remote_registry(&attachment)
            .expect("remote registry");
        let proxy = remote.get("echo").expect("echo proxy");
        let mut stable_ctx = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        stable_ctx.cwd = local_dir.path().to_path_buf();
        stable_ctx.invocation_key = Some("inv-stable-1".to_string());
        let stable = proxy
            .execute_structured(serde_json::json!({"value": "stable"}), Some(stable_ctx))
            .await
            .expect("stable invocation");
        assert_eq!(stable.output, "stable");
        assert_eq!(node.last_invoke_params().invocation_id, "inv-stable-1");
        let mut invalid_ctx = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        invalid_ctx.cwd = local_dir.path().to_path_buf();
        invalid_ctx.invocation_key = Some("invalid key with spaces".to_string());
        let generated = proxy
            .execute_structured(serde_json::json!({"value": "generated"}), Some(invalid_ctx))
            .await
            .expect("generated invocation");
        assert_eq!(generated.output, "generated");
        let generated_id = node.last_invoke_params().invocation_id;
        assert_ne!(generated_id, "invalid key with spaces");
        assert!(codegg_node_protocol::validate_invocation_id(&generated_id).is_ok());
        let default_call = proxy
            .execute_structured(serde_json::json!({"value": "none"}), None)
            .await
            .expect("default invocation");
        assert_eq!(default_call.output, "none");
        assert!(codegg_node_protocol::validate_invocation_id(
            &node.last_invoke_params().invocation_id
        )
        .is_ok());
        *node.barrier.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
        let mut ctx_one = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        ctx_one.cwd = local_dir.path().to_path_buf();
        ctx_one.invocation_key = Some("conc-1".to_string());
        let mut ctx_two = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        ctx_two.cwd = local_dir.path().to_path_buf();
        ctx_two.invocation_key = Some("conc-2".to_string());
        let (one, two) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                proxy.execute_structured(serde_json::json!({"value": "one"}), Some(ctx_one)),
                proxy.execute_structured(serde_json::json!({"value": "two"}), Some(ctx_two))
            )
        })
        .await
        .expect("concurrent invokes complete");
        assert_eq!(one.expect("first concurrent call").output, "one");
        assert_eq!(two.expect("second concurrent call").output, "two");
        let ids: Vec<String> = node
            .invoke_params()
            .into_iter()
            .map(|params| params.invocation_id)
            .collect();
        assert!(ids.contains(&"conc-1".to_string()));
        assert!(ids.contains(&"conc-2".to_string()));
    }

    #[derive(Clone, Copy)]
    enum ReconnectRole {
        DropAfterDispatch,
        Resume,
        Restarted,
    }

    struct ReconnectNodeState {
        executions: AtomicUsize,
        status: Mutex<Option<InvokeResult>>,
    }

    impl ReconnectNodeState {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                executions: AtomicUsize::new(0),
                status: Mutex::new(None),
            })
        }
    }

    struct ReconnectConnection {
        role: ReconnectRole,
        state: Arc<ReconnectNodeState>,
        calls: Mutex<Vec<(String, Value)>>,
    }

    #[async_trait]
    impl RemoteNodeConnection for ReconnectConnection {
        async fn request(
            &self,
            method: &str,
            params: Value,
            _timeout: Duration,
        ) -> Result<Value, NodeClientError> {
            self.calls
                .lock()
                .expect("reconnect calls")
                .push((method.to_string(), params.clone()));
            match (self.role, method) {
                (ReconnectRole::DropAfterDispatch, "invoke") => {
                    let params: InvokeParams =
                        serde_json::from_value(params).expect("invoke params");
                    self.state.executions.fetch_add(1, Ordering::SeqCst);
                    *self.state.status.lock().expect("node status") =
                        Some(InvokeResult::running(&params.invocation_id));
                    Err(NodeClientError::Closed(RemoteFailureCode::RemoteNodeLost))
                }
                (ReconnectRole::Resume, "invoke_status") => {
                    let params: InvocationRefParams =
                        serde_json::from_value(params).expect("status params");
                    let status = self.state.status.lock().expect("node status").clone();
                    let outcome =
                        status.unwrap_or_else(|| InvokeResult::running(&params.invocation_id));
                    Ok(serde_json::to_value(outcome).expect("status result"))
                }
                (ReconnectRole::Resume, "invoke") => {
                    let params: InvokeParams =
                        serde_json::from_value(params).expect("reissued params");
                    let mut status = self.state.status.lock().expect("node status");
                    let completed = InvokeResult::completed(
                        &params.invocation_id,
                        "resumed result".to_string(),
                        false,
                        None,
                    );
                    *status = Some(completed.clone());
                    Ok(serde_json::to_value(completed).expect("completed result"))
                }
                (ReconnectRole::Restarted, "invoke_status") => {
                    Err(NodeClientError::Node(NodeError::new(
                        ErrorClass::InvocationNotFound,
                        "invocation was not found on the node",
                    )))
                }
                (ReconnectRole::Restarted, "invoke") => {
                    let params: InvokeParams =
                        serde_json::from_value(params).expect("restarted invoke params");
                    self.state.executions.fetch_add(1, Ordering::SeqCst);
                    Ok(serde_json::to_value(InvokeResult::completed(
                        &params.invocation_id,
                        "restarted execution".to_string(),
                        false,
                        None,
                    ))
                    .expect("restarted result"))
                }
                (_, other) => panic!("unexpected reconnect method {other}"),
            }
        }

        async fn wait_closed(&self) -> RemoteFailureCode {
            RemoteFailureCode::RemoteNodeLost
        }

        async fn shutdown(&self) {}
    }

    struct TestReconnector {
        next: Arc<dyn RemoteNodeConnection>,
        calls: Mutex<Vec<(String, TargetRoot, Duration)>>,
    }

    #[async_trait]
    impl RemoteAttachmentReconnector for TestReconnector {
        async fn reconnect(
            &self,
            host_id: &str,
            root: &TargetRoot,
            _stale_connection: &Arc<dyn RemoteNodeConnection>,
            wait: Duration,
        ) -> Result<RemoteAttachment, RemoteReconnectError> {
            self.calls.lock().expect("reconnect calls").push((
                host_id.to_string(),
                root.clone(),
                wait,
            ));
            let result = AttachResult {
                canonical_root: root.as_str().to_string(),
                working_directory: root.as_str().to_string(),
                tool_count: 0,
                requested_isolation: IsolationProfile::WorkspaceWrite,
                obtained_isolation: IsolationFacts {
                    backend: "test".to_string(),
                    abi: None,
                    guarantees: Vec::new(),
                    limits: Vec::new(),
                },
                tools: Vec::new(),
            };
            RemoteAttachment::from_attach_result(host_id, Arc::clone(&self.next), result)
                .map_err(|_| RemoteReconnectError::InvalidResponse)
        }
    }

    fn reconnect_proxy(
        first: Arc<dyn RemoteNodeConnection>,
        reconnector: Arc<TestReconnector>,
    ) -> RemoteProxyTool {
        let read = ReadTool::new();
        let parameters = read.parameters();
        let contract = read.contract("read", parameters);
        RemoteProxyTool::from_descriptor(
            descriptor_for_tool(&read),
            first,
            "/srv/remote".to_string(),
            contract,
        )
        .expect("reconnect proxy")
        .with_remote_target("host-1".to_string(), Some(reconnector))
    }

    #[tokio::test]
    async fn proxy_resumes_the_same_invocation_id_after_a_disconnect() {
        let state = ReconnectNodeState::new();
        let first = Arc::new(ReconnectConnection {
            role: ReconnectRole::DropAfterDispatch,
            state: Arc::clone(&state),
            calls: Mutex::new(Vec::new()),
        });
        let next = Arc::new(ReconnectConnection {
            role: ReconnectRole::Resume,
            state: Arc::clone(&state),
            calls: Mutex::new(Vec::new()),
        });
        let first_dyn: Arc<dyn RemoteNodeConnection> = first.clone();
        let next_dyn: Arc<dyn RemoteNodeConnection> = next.clone();
        let reconnector = Arc::new(TestReconnector {
            next: next_dyn,
            calls: Mutex::new(Vec::new()),
        });
        let reconnector_dyn: Arc<dyn RemoteAttachmentReconnector> = reconnector.clone();
        let read = ReadTool::new();
        let descriptor = descriptor_for_tool(&read);
        let attachment = RemoteAttachment::from_attach_result(
            "host-1",
            first_dyn,
            AttachResult {
                canonical_root: "/srv/remote".to_string(),
                working_directory: "/srv/remote".to_string(),
                tool_count: 1,
                requested_isolation: IsolationProfile::WorkspaceWrite,
                obtained_isolation: IsolationFacts {
                    backend: "test".to_string(),
                    abi: None,
                    guarantees: Vec::new(),
                    limits: Vec::new(),
                },
                tools: vec![descriptor],
            },
        )
        .expect("attachment")
        .with_reconnector(reconnector_dyn);
        let mut coordinator = ToolRegistry::new();
        coordinator.register(ReadTool::new());
        let remote = coordinator
            .into_remote_registry(&attachment)
            .expect("remote registry");
        let proxy = remote.get("read").expect("read proxy");
        let input = serde_json::json!({"path": "remote.txt"});
        let mut ctx = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        ctx.invocation_key = Some("resume-inv-1".to_string());
        let result = proxy
            .execute_structured(input.clone(), Some(ctx))
            .await
            .expect("resumed invocation");
        assert_eq!(result.output, "resumed result");
        assert_eq!(
            state.executions.load(Ordering::SeqCst),
            1,
            "the node must execute the invocation only once"
        );
        let reconnect_calls = reconnector.calls.lock().expect("reconnector calls").clone();
        assert_eq!(reconnect_calls.len(), 1);
        assert_eq!(reconnect_calls[0].0, "host-1");
        assert_eq!(reconnect_calls[0].1.as_str(), "/srv/remote");
        assert!(reconnect_calls[0].2 > Duration::ZERO);
        let calls = next.calls.lock().expect("resumed calls").clone();
        let methods: Vec<&str> = calls.iter().map(|(method, _)| method.as_str()).collect();
        assert_eq!(methods, vec!["invoke_status", "invoke"]);
        let reissued: InvokeParams =
            serde_json::from_value(calls[1].1.clone()).expect("reissued params");
        assert_eq!(reissued.invocation_id, "resume-inv-1");
        assert_eq!(reissued.tool, "read");
        assert_eq!(reissued.arguments, input);
        assert_eq!(reissued.root, "/srv/remote");
        let first_calls = first.calls.lock().expect("first calls").clone();
        assert_eq!(first_calls.len(), 1);
        assert_eq!(first_calls[0].0, "invoke");
    }

    #[tokio::test]
    async fn proxy_reports_a_lost_invocation_without_re_executing_on_a_restarted_node() {
        let state = ReconnectNodeState::new();
        let first = Arc::new(ReconnectConnection {
            role: ReconnectRole::DropAfterDispatch,
            state: Arc::clone(&state),
            calls: Mutex::new(Vec::new()),
        });
        let restarted = Arc::new(ReconnectConnection {
            role: ReconnectRole::Restarted,
            state: Arc::clone(&state),
            calls: Mutex::new(Vec::new()),
        });
        let first_dyn: Arc<dyn RemoteNodeConnection> = first.clone();
        let restarted_dyn: Arc<dyn RemoteNodeConnection> = restarted.clone();
        let reconnector = Arc::new(TestReconnector {
            next: restarted_dyn,
            calls: Mutex::new(Vec::new()),
        });
        let proxy = reconnect_proxy(first_dyn, reconnector);
        let error = proxy
            .invoke_with_invocation_id(
                "resume-inv-1",
                serde_json::json!({"path": "remote.txt"}),
                None,
            )
            .await
            .expect_err("lost invocation must fail");
        match error {
            ToolError::Network(message) => assert!(
                message.contains("not re-executed"),
                "message must state the no-reexecute rule: {message}"
            ),
            other => panic!("expected a network error, got {other:?}"),
        }
        assert_eq!(state.executions.load(Ordering::SeqCst), 1);
        let methods: Vec<String> = restarted
            .calls
            .lock()
            .expect("restarted calls")
            .iter()
            .map(|(method, _)| method.clone())
            .collect();
        assert_eq!(methods, vec!["invoke_status"]);
    }
}
