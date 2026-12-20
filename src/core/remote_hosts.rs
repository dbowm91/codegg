//! Durable remote SSH host supervisor and protocol handlers (ADR-0105, R003).
//!
//! The supervisor owns one background worker per active host. Each worker
//! connects through the launcher's two-stage SSH/node client, keeps the live
//! connection for later tool forwarding, retries with deterministic
//! exponential backoff after failures, and is fenced by a generation token so
//! a stale completion can never overwrite a newer runtime or revive a deleted
//! host. Passwords are loaded from the dedicated encrypted credential store and
//! never enter rows, responses, events, audit metadata or logs.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use codegg_core::audit::AuditEventBuilder;
use codegg_core::authorization::AuthorizationDecision;
use codegg_core::remote_host::{
    RemoteConfigSource, RemoteHostError, RemoteHostInput, RemoteHostRecord, RemoteHostStore,
    RemoteIdentityReference,
};
use codegg_core::transport_auth::RequestAuthorityContext;
use codegg_core::workspace::{
    RemoteHostRef, RemoteWorkspaceHostGate, RemoteWorkspaceHostState, TargetRoot, WorkspaceError,
};
use codegg_node_protocol::{AttachParams, AttachResult, ErrorClass, Method};
use codegg_protocol::core::{CoreEvent, CoreRequest, CoreResponse};
use codegg_protocol::dto::{
    RemoteHostAddRequestDto, RemoteHostGroupDto, RemoteHostSummaryDto,
    WorkspaceRegisterRemoteRequestDto,
};
use codegg_protocol::provider::SecretInput;
use sqlx::SqlitePool;
use thiserror::Error;
use tokio::sync::watch;

use super::event_log::EventLog;
use crate::error::AppError;
use crate::remote::{
    ConfigSource, HostDescriptor, IdentityReference, NodeClientError, RemoteConnectionManager,
    RemoteCredentialStore, RemoteFailure, RemoteFailureCode, RemoteNodeConnection,
};
use crate::tool::remote::{RemoteAttachment, RemoteAttachmentReconnector, RemoteReconnectError};

/// Maximum active hosts materialized in one list/snapshot/startup pass.
pub const MAX_REMOTE_HOST_LIST: usize = 512;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const WORKSPACE_ATTACH_TIMEOUT: Duration = Duration::from_secs(10);
const TASK_STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Typed refusal from a node workspace attach. Path escape and unavailable
/// root stay distinct from transport/protocol failures and from host state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteWorkspaceAttachError {
    HostNotFound,
    HostDisconnected,
    HostUnavailable,
    PathEscape,
    WorkspaceUnavailable,
    InvalidResponse,
    Failed(RemoteFailureCode),
}

#[derive(Debug, Error)]
pub enum RemoteHostSupervisorError {
    #[error("remote host storage is unavailable")]
    Unavailable,
    #[error("{0}")]
    Invalid(String),
    #[error("remote host not found")]
    NotFound,
    #[error("remote host password could not be stored")]
    PasswordStore,
    #[error("remote host storage failed")]
    Storage,
}

impl From<RemoteHostError> for RemoteHostSupervisorError {
    fn from(error: RemoteHostError) -> Self {
        match error {
            RemoteHostError::Invalid(message) => Self::Invalid(message),
            RemoteHostError::NotFound => Self::NotFound,
            RemoteHostError::Storage(_) => Self::Storage,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RemoteHostStatus {
    #[default]
    Disconnected,
    Connected,
    Error(RemoteFailureCode),
}

impl RemoteHostStatus {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Disconnected => "disconnected",
            Self::Connected => "connected",
            Self::Error(_) => "error",
        }
    }

    pub fn detail(self) -> Option<String> {
        match self {
            Self::Error(code) => Some(code.as_str().to_string()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteHostDeleteOutcome {
    pub record: RemoteHostRecord,
    pub credential_removed: bool,
}

#[async_trait]
pub trait RemoteHostConnector: Send + Sync {
    async fn connect(
        &self,
        host: &RemoteHostRecord,
        password: Option<&str>,
        handshake_timeout: Duration,
    ) -> Result<Arc<dyn RemoteNodeConnection>, RemoteFailure>;
}

struct SshRemoteHostConnector {
    manager: Arc<RemoteConnectionManager>,
}

#[async_trait]
impl RemoteHostConnector for SshRemoteHostConnector {
    async fn connect(
        &self,
        host: &RemoteHostRecord,
        password: Option<&str>,
        handshake_timeout: Duration,
    ) -> Result<Arc<dyn RemoteNodeConnection>, RemoteFailure> {
        let descriptor = descriptor_from_record(host);
        let client = self
            .manager
            .connect_node(
                &descriptor,
                host.node_binary.as_deref(),
                password,
                handshake_timeout,
            )
            .await?;
        let connection: Arc<dyn RemoteNodeConnection> = Arc::new(client);
        Ok(connection)
    }
}

fn descriptor_from_record(record: &RemoteHostRecord) -> HostDescriptor {
    HostDescriptor {
        host: record.host.clone(),
        port: record.port,
        user: record.user.clone(),
        identity: record.identity.as_ref().map(|identity| match identity {
            RemoteIdentityReference::File { path } => IdentityReference::File(PathBuf::from(path)),
            RemoteIdentityReference::AgentSocket { path } => {
                IdentityReference::AgentSocket(PathBuf::from(path))
            }
        }),
        config_source: match record.config_source {
            RemoteConfigSource::Codegg => ConfigSource::Codegg,
            RemoteConfigSource::System => ConfigSource::System,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteRetryPolicy {
    pub base: Duration,
    pub max: Duration,
}

impl Default for RemoteRetryPolicy {
    fn default() -> Self {
        Self {
            base: Duration::from_secs(1),
            max: Duration::from_secs(60),
        }
    }
}

impl RemoteRetryPolicy {
    /// Deterministic exponential delay: base doubling per attempt, capped at max.
    pub fn delay(&self, attempt: u32) -> Duration {
        let factor = 1u32.checked_shl(attempt.min(30)).unwrap_or(u32::MAX);
        self.base.saturating_mul(factor).min(self.max)
    }
}

pub trait RetrySleeper: Send + Sync {
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

pub struct TokioRetrySleeper;

impl RetrySleeper for TokioRetrySleeper {
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(tokio::time::sleep(duration))
    }
}

struct HostRuntime {
    generation: u64,
    status: RemoteHostStatus,
    /// Unauthenticated host-key fingerprints paired with an
    /// `unknown_host_key` error status; cleared whenever status changes.
    error_fingerprints: Vec<String>,
    cancel_tx: watch::Sender<bool>,
    wake_tx: watch::Sender<u64>,
    connection: Option<Arc<dyn RemoteNodeConnection>>,
    attachments: HashMap<String, crate::tool::remote::RemoteAttachment>,
    task: Option<tokio::task::JoinHandle<()>>,
}

struct RemoteHostInner {
    pool: Option<SqlitePool>,
    event_log: Arc<EventLog>,
    connector: Arc<dyn RemoteHostConnector>,
    credentials: RemoteCredentialStore,
    retry: RemoteRetryPolicy,
    sleeper: Arc<dyn RetrySleeper>,
    handshake_timeout: Duration,
    ops: tokio::sync::Mutex<()>,
    state: parking_lot::Mutex<HashMap<String, HostRuntime>>,
    next_generation: AtomicU64,
    started: AtomicBool,
    shut_down: AtomicBool,
}

/// Daemon-owned remote host supervisor. Dropping the outer handle cancels all
/// worker tasks and drops their connections, which triggers process-group
/// cleanup through the node client's drop guard.
pub struct RemoteHostSupervisor {
    inner: Arc<RemoteHostInner>,
}

impl Drop for RemoteHostSupervisor {
    fn drop(&mut self) {
        self.inner.abort_all();
    }
}

impl RemoteHostSupervisor {
    pub fn new(pool: Option<SqlitePool>, data_dir: PathBuf, event_log: Arc<EventLog>) -> Self {
        let manager = Arc::new(RemoteConnectionManager::new(data_dir.clone()));
        let connector: Arc<dyn RemoteHostConnector> = Arc::new(SshRemoteHostConnector { manager });
        Self {
            inner: Arc::new(RemoteHostInner {
                pool,
                credentials: RemoteCredentialStore::new(data_dir.clone()),
                event_log,
                connector,
                retry: RemoteRetryPolicy::default(),
                sleeper: Arc::new(TokioRetrySleeper),
                handshake_timeout: HANDSHAKE_TIMEOUT,
                ops: tokio::sync::Mutex::new(()),
                state: parking_lot::Mutex::new(HashMap::new()),
                next_generation: AtomicU64::new(1),
                started: AtomicBool::new(false),
                shut_down: AtomicBool::new(false),
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_tests(
        pool: Option<SqlitePool>,
        data_dir: PathBuf,
        event_log: Arc<EventLog>,
        connector: Arc<dyn RemoteHostConnector>,
        retry: RemoteRetryPolicy,
        sleeper: Arc<dyn RetrySleeper>,
        handshake_timeout: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(RemoteHostInner {
                pool,
                credentials: RemoteCredentialStore::new(data_dir.clone()),
                event_log,
                connector,
                retry,
                sleeper,
                handshake_timeout,
                ops: tokio::sync::Mutex::new(()),
                state: parking_lot::Mutex::new(HashMap::new()),
                next_generation: AtomicU64::new(1),
                started: AtomicBool::new(false),
                shut_down: AtomicBool::new(false),
            }),
        }
    }

    /// Start the supervisor once; active durable hosts are loaded and each
    /// gets one worker. Repeated calls are idempotent.
    pub fn start(&self) {
        self.inner.start();
    }

    pub async fn add_host(
        &self,
        input: &RemoteHostInput,
        password: Option<&str>,
    ) -> Result<RemoteHostRecord, RemoteHostSupervisorError> {
        self.inner.add_host(input, password).await
    }

    pub async fn delete_host(
        &self,
        id: &RemoteHostRef,
    ) -> Result<RemoteHostDeleteOutcome, RemoteHostSupervisorError> {
        self.inner.delete_host(id).await
    }

    pub async fn force_connect(
        &self,
        id: &RemoteHostRef,
    ) -> Result<(RemoteHostRecord, RemoteHostStatus), RemoteHostSupervisorError> {
        self.inner.force_connect(id).await
    }

    pub async fn list_summaries(
        &self,
    ) -> Result<Vec<RemoteHostSummaryDto>, RemoteHostSupervisorError> {
        self.inner.list_summaries().await
    }

    pub async fn panel_groups(&self) -> Result<Vec<RemoteHostGroupDto>, RemoteHostSupervisorError> {
        self.inner.panel_groups().await
    }

    pub fn status(&self, host_id: &str) -> RemoteHostStatus {
        self.inner.status(host_id)
    }

    /// Unauthenticated fingerprints attached to the host's error status.
    pub fn error_fingerprints(&self, host_id: &str) -> Vec<String> {
        self.inner.error_fingerprints(host_id)
    }

    pub fn connection(&self, host_id: &str) -> Option<Arc<dyn RemoteNodeConnection>> {
        self.inner.connection(host_id)
    }

    pub async fn shutdown(&self) {
        self.inner.shutdown().await;
    }

    pub fn abort_all(&self) {
        self.inner.abort_all();
    }

    /// Active/tombstoned/connected state used by the workspace registry's
    /// remote registration gate. Unknown and tombstoned hosts are NotFound;
    /// an active host without a live connection is Disconnected.
    pub async fn registration_state(
        &self,
        host: &RemoteHostRef,
    ) -> Result<RemoteWorkspaceHostState, RemoteHostSupervisorError> {
        let Some(store) = self.inner.active_store() else {
            return Err(RemoteHostSupervisorError::Unavailable);
        };
        if store.get_active(host).await?.is_none() {
            return Ok(RemoteWorkspaceHostState::NotFound);
        }
        if self.inner.shut_down.load(Ordering::SeqCst) {
            return Ok(RemoteWorkspaceHostState::Disconnected);
        }
        let connected = {
            let state = self.inner.state.lock();
            state.get(host.as_str()).is_some_and(|runtime| {
                runtime.status == RemoteHostStatus::Connected && runtime.connection.is_some()
            })
        };
        Ok(if connected {
            RemoteWorkspaceHostState::Active
        } else {
            RemoteWorkspaceHostState::Disconnected
        })
    }

    /// Return the active host row for audit metadata; None when the host is
    /// unknown or tombstoned.
    pub async fn active_record_for(
        &self,
        host: &RemoteHostRef,
    ) -> Result<Option<RemoteHostRecord>, RemoteHostSupervisorError> {
        let Some(store) = self.inner.active_store() else {
            return Err(RemoteHostSupervisorError::Unavailable);
        };
        Ok(store.get_active(host).await?)
    }

    /// Ask the connected node to canonicalize and attach one remote root.
    /// The returned root is the host-canonicalized text value; it never
    /// passes through a local filesystem canonicalizer.
    pub async fn attach_workspace_root(
        &self,
        host: &RemoteHostRef,
        root: &TargetRoot,
    ) -> Result<TargetRoot, RemoteWorkspaceAttachError> {
        Ok(self.attach_workspace(host, root).await?.canonical_root)
    }

    /// Ask the connected node to canonicalize and attach one remote root,
    /// returning the full attachment (canonical root, working directory,
    /// reported tool metadata and isolation facts) bound to the live
    /// connection. The attachment is cached for session launch lookup until
    /// the host connection is replaced or lost.
    pub async fn attach_workspace(
        &self,
        host: &RemoteHostRef,
        root: &TargetRoot,
    ) -> Result<RemoteAttachment, RemoteWorkspaceAttachError> {
        let Some(store) = self.inner.active_store() else {
            return Err(RemoteWorkspaceAttachError::HostUnavailable);
        };
        if store
            .get_active(host)
            .await
            .map_err(|_| RemoteWorkspaceAttachError::HostUnavailable)?
            .is_none()
        {
            return Err(RemoteWorkspaceAttachError::HostNotFound);
        }
        if self.inner.shut_down.load(Ordering::SeqCst) {
            return Err(RemoteWorkspaceAttachError::HostUnavailable);
        }
        if self.inner.status(host.as_str()) != RemoteHostStatus::Connected {
            return Err(RemoteWorkspaceAttachError::HostDisconnected);
        }
        let connection = self
            .inner
            .connection(host.as_str())
            .ok_or(RemoteWorkspaceAttachError::HostDisconnected)?;
        let params = AttachParams {
            root: root.as_str().to_string(),
            working_directory: None,
            requested_isolation: None,
        };
        let params = serde_json::to_value(params)
            .map_err(|_| RemoteWorkspaceAttachError::InvalidResponse)?;
        let value = connection
            .request(Method::Attach.as_str(), params, WORKSPACE_ATTACH_TIMEOUT)
            .await
            .map_err(attach_error_from_client)?;
        let result: AttachResult = serde_json::from_value(value)
            .map_err(|_| RemoteWorkspaceAttachError::InvalidResponse)?;
        let reconnector: Arc<dyn RemoteAttachmentReconnector> =
            Arc::new(SupervisorAttachmentReconnector {
                inner: Arc::clone(&self.inner),
            });
        let attachment =
            RemoteAttachment::from_attach_result(host.as_str(), Arc::clone(&connection), result)
                .map_err(|_| RemoteWorkspaceAttachError::InvalidResponse)?
                .with_reconnector(reconnector);
        self.inner.cache_attachment(&attachment);
        Ok(attachment)
    }

    /// Attachment metadata cached by the last successful node attach for this
    /// host and canonical root, bound to the current connection.
    pub fn cached_attachment(
        &self,
        host_id: &str,
        canonical_root: &str,
    ) -> Option<crate::tool::remote::RemoteAttachment> {
        self.inner.cached_attachment(host_id, canonical_root)
    }
}

fn attach_error_from_client(error: NodeClientError) -> RemoteWorkspaceAttachError {
    let code = error.failure_code();
    match error {
        NodeClientError::Node(node) => match node.class {
            ErrorClass::PathEscape => RemoteWorkspaceAttachError::PathEscape,
            ErrorClass::WorkspaceUnavailable => RemoteWorkspaceAttachError::WorkspaceUnavailable,
            _ => RemoteWorkspaceAttachError::Failed(code),
        },
        NodeClientError::Closed(_) | NodeClientError::Timeout => {
            RemoteWorkspaceAttachError::Failed(code)
        }
        NodeClientError::InvalidResponse => RemoteWorkspaceAttachError::InvalidResponse,
    }
}

struct SupervisorAttachmentReconnector {
    inner: Arc<RemoteHostInner>,
}

#[async_trait]
impl RemoteAttachmentReconnector for SupervisorAttachmentReconnector {
    async fn reconnect(
        &self,
        host_id: &str,
        root: &TargetRoot,
        stale_connection: &Arc<dyn RemoteNodeConnection>,
        wait: Duration,
    ) -> Result<RemoteAttachment, RemoteReconnectError> {
        self.inner
            .reconnect_attachment(host_id, root, stale_connection, wait)
            .await
    }
}

fn reconnect_error_from_client(error: NodeClientError) -> RemoteReconnectError {
    let code = error.failure_code();
    match error {
        NodeClientError::Node(node) => match node.class {
            ErrorClass::PathEscape => RemoteReconnectError::PathEscape,
            ErrorClass::WorkspaceUnavailable | ErrorClass::AttachmentNotFound => {
                RemoteReconnectError::WorkspaceUnavailable
            }
            _ => RemoteReconnectError::Failed(code),
        },
        NodeClientError::Closed(code) => RemoteReconnectError::Failed(code),
        NodeClientError::Timeout => RemoteReconnectError::Failed(RemoteFailureCode::Timeout),
        NodeClientError::InvalidResponse => RemoteReconnectError::InvalidResponse,
    }
}

/// Adapter installed on `WorkspaceRegistry` so remote registration can
/// distinguish unknown/tombstoned, disconnected and connected hosts.
pub struct SupervisorRemoteHostGate {
    supervisor: Arc<RemoteHostSupervisor>,
}

impl SupervisorRemoteHostGate {
    pub fn new(supervisor: Arc<RemoteHostSupervisor>) -> Self {
        Self { supervisor }
    }
}

#[async_trait]
impl RemoteWorkspaceHostGate for SupervisorRemoteHostGate {
    async fn host_state(&self, host: &RemoteHostRef) -> RemoteWorkspaceHostState {
        self.supervisor
            .registration_state(host)
            .await
            .unwrap_or(RemoteWorkspaceHostState::Disconnected)
    }
}

impl RemoteHostInner {
    fn active_store(&self) -> Option<RemoteHostStore> {
        self.pool.clone().map(RemoteHostStore::new)
    }

    fn start(self: &Arc<Self>) {
        if self.shut_down.load(Ordering::SeqCst) || self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            inner.spawn_active_hosts().await;
        });
    }

    async fn spawn_active_hosts(self: &Arc<Self>) {
        let Some(store) = self.active_store() else {
            return;
        };
        let Ok(records) = store.list_active().await else {
            return;
        };
        for record in records.into_iter().take(MAX_REMOTE_HOST_LIST) {
            if self.shut_down.load(Ordering::SeqCst) {
                break;
            }
            let _guard = self.ops.lock().await;
            let exists = { self.state.lock().contains_key(record.id.as_str()) };
            if !exists && !self.shut_down.load(Ordering::SeqCst) {
                self.replace_host_task(&record).await;
            }
        }
    }

    async fn add_host(
        self: &Arc<Self>,
        input: &RemoteHostInput,
        password: Option<&str>,
    ) -> Result<RemoteHostRecord, RemoteHostSupervisorError> {
        let _guard = self.ops.lock().await;
        if self.shut_down.load(Ordering::SeqCst) {
            return Err(RemoteHostSupervisorError::Unavailable);
        }
        let Some(store) = self.active_store() else {
            return Err(RemoteHostSupervisorError::Unavailable);
        };
        let normalized = input.normalize().map_err(RemoteHostSupervisorError::from)?;
        let before = store.get_by_endpoint_key(&normalized.endpoint_key).await?;
        let new_password = password.filter(|value| !value.is_empty());
        let has_password = if new_password.is_some() {
            true
        } else if let Some(existing) = before.as_ref().filter(|record| !record.is_deleted()) {
            existing.has_password
        } else {
            false
        };
        let record = store.upsert(input, has_password).await?;
        if let Some(password) = new_password {
            if self
                .credentials
                .store_password(record.id.as_str(), password)
                .is_err()
            {
                let _ = store
                    .restore_after_failed_credential(before.as_ref(), &record.id)
                    .await;
                return Err(RemoteHostSupervisorError::PasswordStore);
            }
        }
        self.replace_host_task(&record).await;
        Ok(record)
    }

    async fn delete_host(
        &self,
        id: &RemoteHostRef,
    ) -> Result<RemoteHostDeleteOutcome, RemoteHostSupervisorError> {
        let _guard = self.ops.lock().await;
        let Some(store) = self.active_store() else {
            return Err(RemoteHostSupervisorError::Unavailable);
        };
        if store.get_active(id).await?.is_none() {
            return Err(RemoteHostSupervisorError::NotFound);
        }
        let runtime = { self.state.lock().remove(id.as_str()) };
        if let Some(runtime) = runtime {
            Self::stop_runtime(runtime).await;
        }
        let record = store
            .delete(id)
            .await?
            .ok_or(RemoteHostSupervisorError::NotFound)?;
        let credential_removed = self
            .credentials
            .remove_password(id.as_str())
            .unwrap_or(false);
        self.event_log
            .publish(
                None,
                None,
                CoreEvent::RemoteHostRemoved {
                    host_id: id.as_str().to_string(),
                },
            )
            .await;
        Ok(RemoteHostDeleteOutcome {
            record,
            credential_removed,
        })
    }

    async fn force_connect(
        self: &Arc<Self>,
        id: &RemoteHostRef,
    ) -> Result<(RemoteHostRecord, RemoteHostStatus), RemoteHostSupervisorError> {
        let Some(store) = self.active_store() else {
            return Err(RemoteHostSupervisorError::Unavailable);
        };
        let Some(record) = store.get_active(id).await? else {
            return Err(RemoteHostSupervisorError::NotFound);
        };
        if self.shut_down.load(Ordering::SeqCst) {
            return Err(RemoteHostSupervisorError::Unavailable);
        }
        let existing = {
            self.state
                .lock()
                .get(id.as_str())
                .map(|runtime| (runtime.status, runtime.wake_tx.clone()))
        };
        if let Some((status, wake_tx)) = existing {
            if !matches!(status, RemoteHostStatus::Connected) {
                wake_tx.send_modify(|value| *value = value.wrapping_add(1));
            }
            return Ok((record, status));
        }
        let _guard = self.ops.lock().await;
        if self.shut_down.load(Ordering::SeqCst) {
            return Err(RemoteHostSupervisorError::Unavailable);
        }
        if store.get_active(id).await?.is_none() {
            return Err(RemoteHostSupervisorError::NotFound);
        }
        let exists = { self.state.lock().contains_key(id.as_str()) };
        if !exists {
            self.replace_host_task(&record).await;
        }
        Ok((record, RemoteHostStatus::Disconnected))
    }

    async fn list_summaries(&self) -> Result<Vec<RemoteHostSummaryDto>, RemoteHostSupervisorError> {
        let Some(store) = self.active_store() else {
            return Err(RemoteHostSupervisorError::Unavailable);
        };
        let records = store.list_active().await?;
        let statuses: HashMap<String, (RemoteHostStatus, Vec<String>)> = {
            let state = self.state.lock();
            state
                .iter()
                .map(|(id, runtime)| {
                    (
                        id.clone(),
                        (runtime.status, runtime.error_fingerprints.clone()),
                    )
                })
                .collect()
        };
        Ok(records
            .into_iter()
            .take(MAX_REMOTE_HOST_LIST)
            .map(|record| {
                let (status, fingerprints) = statuses
                    .get(record.id.as_str())
                    .cloned()
                    .unwrap_or((RemoteHostStatus::Disconnected, Vec::new()));
                summary_from_record(&record, status, fingerprints)
            })
            .collect())
    }

    async fn panel_groups(&self) -> Result<Vec<RemoteHostGroupDto>, RemoteHostSupervisorError> {
        Ok(self
            .list_summaries()
            .await?
            .into_iter()
            .map(|summary| RemoteHostGroupDto {
                host_id: summary.host_id,
                label: summary.display_name,
                status: summary.status,
                status_detail: summary.status_detail,
                repos: Vec::new(),
            })
            .collect())
    }

    fn status(&self, host_id: &str) -> RemoteHostStatus {
        self.state
            .lock()
            .get(host_id)
            .map(|runtime| runtime.status)
            .unwrap_or(RemoteHostStatus::Disconnected)
    }

    fn error_fingerprints(&self, host_id: &str) -> Vec<String> {
        self.state
            .lock()
            .get(host_id)
            .map(|runtime| runtime.error_fingerprints.clone())
            .unwrap_or_default()
    }

    fn connection(&self, host_id: &str) -> Option<Arc<dyn RemoteNodeConnection>> {
        self.state
            .lock()
            .get(host_id)
            .and_then(|runtime| runtime.connection.clone())
    }

    fn cache_attachment(&self, attachment: &crate::tool::remote::RemoteAttachment) {
        let mut state = self.state.lock();
        if let Some(runtime) = state.get_mut(&attachment.host_id) {
            let current = runtime
                .connection
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &attachment.connection));
            if current && runtime.status == RemoteHostStatus::Connected {
                runtime.attachments.insert(
                    attachment.canonical_root.as_str().to_string(),
                    attachment.clone(),
                );
            }
        }
    }

    fn cached_attachment(&self, host_id: &str, canonical_root: &str) -> Option<RemoteAttachment> {
        let state = self.state.lock();
        let runtime = state.get(host_id)?;
        if runtime.status != RemoteHostStatus::Connected {
            return None;
        }
        runtime.attachments.get(canonical_root).cloned()
    }

    /// Wait for a fresh connection (bounded by `wait`), reattach the
    /// workspace root on it, and return the new attachment carrying the
    /// reconnector. Used after a proxy request observed a closed connection.
    async fn reconnect_attachment(
        self: &Arc<Self>,
        host_id: &str,
        root: &TargetRoot,
        stale_connection: &Arc<dyn RemoteNodeConnection>,
        wait: Duration,
    ) -> Result<RemoteAttachment, RemoteReconnectError> {
        if self.shut_down.load(Ordering::SeqCst) {
            return Err(RemoteReconnectError::HostUnavailable);
        }
        let Some(store) = self.active_store() else {
            return Err(RemoteReconnectError::HostUnavailable);
        };
        let host_ref =
            RemoteHostRef::parse(host_id).map_err(|_| RemoteReconnectError::HostNotFound)?;
        match store.get_active(&host_ref).await {
            Ok(Some(_)) => {}
            Ok(None) => return Err(RemoteReconnectError::HostNotFound),
            Err(_) => return Err(RemoteReconnectError::HostUnavailable),
        }
        {
            let state = self.state.lock();
            match state.get(host_id) {
                Some(runtime) => {
                    runtime
                        .wake_tx
                        .send_modify(|value| *value = value.wrapping_add(1));
                }
                None => return Err(RemoteReconnectError::HostDisconnected),
            }
        }
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if self.shut_down.load(Ordering::SeqCst) {
                return Err(RemoteReconnectError::HostUnavailable);
            }
            let candidate = {
                let state = self.state.lock();
                let Some(runtime) = state.get(host_id) else {
                    return Err(RemoteReconnectError::HostNotFound);
                };
                if runtime.status == RemoteHostStatus::Connected {
                    runtime
                        .connection
                        .as_ref()
                        .filter(|connection| !Arc::ptr_eq(connection, stale_connection))
                        .cloned()
                } else {
                    None
                }
            };
            if let Some(connection) = candidate {
                let params = AttachParams {
                    root: root.as_str().to_owned(),
                    working_directory: None,
                    requested_isolation: None,
                };
                let params = serde_json::to_value(params)
                    .map_err(|_| RemoteReconnectError::InvalidResponse)?;
                let outcome = connection
                    .request(Method::Attach.as_str(), params, WORKSPACE_ATTACH_TIMEOUT)
                    .await;
                match outcome {
                    Ok(value) => {
                        let result: AttachResult = serde_json::from_value(value)
                            .map_err(|_| RemoteReconnectError::InvalidResponse)?;
                        let reconnector: Arc<dyn RemoteAttachmentReconnector> =
                            Arc::new(SupervisorAttachmentReconnector {
                                inner: Arc::clone(self),
                            });
                        let attachment = RemoteAttachment::from_attach_result(
                            host_id,
                            Arc::clone(&connection),
                            result,
                        )
                        .map_err(|_| RemoteReconnectError::InvalidResponse)?
                        .with_reconnector(reconnector);
                        self.cache_attachment(&attachment);
                        return Ok(attachment);
                    }
                    Err(NodeClientError::Closed(_)) | Err(NodeClientError::Timeout) => {}
                    Err(error) => return Err(reconnect_error_from_client(error)),
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(RemoteReconnectError::HostDisconnected);
            }
            tokio::time::sleep((deadline - now).min(Duration::from_millis(10))).await;
        }
    }

    async fn shutdown(&self) {
        if self.shut_down.swap(true, Ordering::SeqCst) {
            return;
        }
        let runtimes: Vec<HostRuntime> = {
            let mut state = self.state.lock();
            state.drain().map(|(_, runtime)| runtime).collect()
        };
        for runtime in runtimes {
            Self::stop_runtime(runtime).await;
        }
    }

    fn abort_all(&self) {
        self.shut_down.store(true, Ordering::SeqCst);
        let runtimes: Vec<HostRuntime> = {
            let mut state = self.state.lock();
            state.drain().map(|(_, runtime)| runtime).collect()
        };
        for mut runtime in runtimes {
            let _ = runtime.cancel_tx.send(true);
            if let Some(handle) = runtime.task.take() {
                handle.abort();
            }
            runtime.connection.take();
        }
    }

    async fn stop_runtime(mut runtime: HostRuntime) {
        let _ = runtime.cancel_tx.send(true);
        if let Some(mut handle) = runtime.task.take() {
            if tokio::time::timeout(TASK_STOP_TIMEOUT, &mut handle)
                .await
                .is_err()
            {
                handle.abort();
                let _ = handle.await;
            }
        }
        if let Some(connection) = runtime.connection.take() {
            connection.shutdown().await;
        }
    }

    async fn replace_host_task(self: &Arc<Self>, record: &RemoteHostRecord) {
        let generation = self.next_generation.fetch_add(1, Ordering::SeqCst).max(1);
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (wake_tx, wake_rx) = watch::channel(0u64);
        let old = {
            let mut state = self.state.lock();
            state.insert(
                record.id.as_str().to_string(),
                HostRuntime {
                    generation,
                    status: RemoteHostStatus::Disconnected,
                    error_fingerprints: Vec::new(),
                    cancel_tx,
                    wake_tx,
                    connection: None,
                    attachments: HashMap::new(),
                    task: None,
                },
            )
        };
        if let Some(old) = old {
            Self::stop_runtime(old).await;
        }
        let inner = Arc::clone(self);
        let host_id = record.id.as_str().to_string();
        let handle = tokio::spawn(async move {
            inner
                .run_host_worker(host_id, generation, cancel_rx, wake_rx)
                .await;
        });
        let mut handle = Some(handle);
        {
            let mut state = self.state.lock();
            if let Some(runtime) = state.get_mut(record.id.as_str()) {
                if runtime.generation == generation {
                    runtime.task = handle.take();
                }
            }
        }
        if let Some(handle) = handle {
            handle.abort();
        }
    }

    async fn active_record(&self, host_id: &str) -> Option<RemoteHostRecord> {
        let store = self.active_store()?;
        let id = RemoteHostRef::parse(host_id).ok()?;
        store.get_active(&id).await.ok().flatten()
    }

    async fn run_host_worker(
        self: Arc<Self>,
        host_id: String,
        generation: u64,
        mut cancel_rx: watch::Receiver<bool>,
        mut wake_rx: watch::Receiver<u64>,
    ) {
        let mut last_wake = *wake_rx.borrow();
        let mut attempt: u32 = 0;
        loop {
            if *cancel_rx.borrow() || self.shut_down.load(Ordering::SeqCst) {
                return;
            }
            let Some(record) = self.active_record(&host_id).await else {
                return;
            };
            let password = if record.has_password {
                self.credentials
                    .load_password(&host_id)
                    .ok()
                    .flatten()
                    .filter(|value| !value.is_empty())
            } else {
                None
            };
            let connect =
                self.connector
                    .connect(&record, password.as_deref(), self.handshake_timeout);
            tokio::pin!(connect);
            let outcome = tokio::select! {
                result = &mut connect => result,
                _ = wait_cancel(&mut cancel_rx) => return,
            };
            match outcome {
                Ok(connection) => {
                    last_wake = *wake_rx.borrow();
                    if !self.install_connection_if_current(&host_id, generation, &connection) {
                        connection.shutdown().await;
                        return;
                    }
                    if self.set_status_if_current(
                        &host_id,
                        generation,
                        RemoteHostStatus::Connected,
                        Vec::new(),
                    ) {
                        self.publish_status(&host_id, RemoteHostStatus::Connected, Vec::new())
                            .await;
                    }
                    let closed = tokio::select! {
                        code = connection.wait_closed() => code,
                        _ = wait_cancel(&mut cancel_rx) => return,
                    };
                    self.clear_connection_if_current(&host_id, generation);
                    let status = RemoteHostStatus::Error(closed);
                    if self.set_status_if_current(&host_id, generation, status, Vec::new()) {
                        self.publish_status(&host_id, status, Vec::new()).await;
                    }
                    attempt = 0;
                    if !self
                        .wait_backoff(&mut cancel_rx, &mut wake_rx, &mut last_wake, &mut attempt)
                        .await
                    {
                        return;
                    }
                }
                Err(failure) => {
                    let status = RemoteHostStatus::Error(failure.code);
                    let fingerprints = failure.unauthenticated_fingerprints().to_vec();
                    if self.set_status_if_current(
                        &host_id,
                        generation,
                        status,
                        fingerprints.clone(),
                    ) {
                        self.publish_status(&host_id, status, fingerprints).await;
                    }
                    if !self
                        .wait_backoff(&mut cancel_rx, &mut wake_rx, &mut last_wake, &mut attempt)
                        .await
                    {
                        return;
                    }
                }
            }
        }
    }

    fn install_connection_if_current(
        &self,
        host_id: &str,
        generation: u64,
        connection: &Arc<dyn RemoteNodeConnection>,
    ) -> bool {
        let mut state = self.state.lock();
        match state.get_mut(host_id) {
            Some(runtime) if runtime.generation == generation => {
                runtime.connection = Some(Arc::clone(connection));
                runtime.attachments.clear();
                true
            }
            _ => false,
        }
    }

    fn clear_connection_if_current(&self, host_id: &str, generation: u64) {
        let mut state = self.state.lock();
        if let Some(runtime) = state.get_mut(host_id) {
            if runtime.generation == generation {
                runtime.connection = None;
                runtime.attachments.clear();
            }
        }
    }

    fn set_status_if_current(
        &self,
        host_id: &str,
        generation: u64,
        status: RemoteHostStatus,
        unauthenticated_fingerprints: Vec<String>,
    ) -> bool {
        let mut state = self.state.lock();
        let Some(runtime) = state.get_mut(host_id) else {
            return false;
        };
        if runtime.generation != generation
            || (runtime.status == status
                && runtime.error_fingerprints == unauthenticated_fingerprints)
        {
            return false;
        }
        runtime.status = status;
        runtime.error_fingerprints = unauthenticated_fingerprints;
        true
    }

    async fn publish_status(
        &self,
        host_id: &str,
        status: RemoteHostStatus,
        unauthenticated_fingerprints: Vec<String>,
    ) {
        self.event_log
            .publish(
                None,
                None,
                CoreEvent::RemoteHostStatusChanged {
                    host_id: host_id.to_string(),
                    status: status.wire().to_string(),
                    status_detail: status.detail(),
                    unauthenticated_fingerprints,
                },
            )
            .await;
    }

    async fn wait_backoff(
        &self,
        cancel_rx: &mut watch::Receiver<bool>,
        wake_rx: &mut watch::Receiver<u64>,
        last_wake: &mut u64,
        attempt: &mut u32,
    ) -> bool {
        if *cancel_rx.borrow() || self.shut_down.load(Ordering::SeqCst) {
            return false;
        }
        let current_wake = *wake_rx.borrow();
        if current_wake != *last_wake {
            *last_wake = current_wake;
            *attempt = 0;
            return true;
        }
        let delay = self.retry.delay(*attempt);
        *attempt = (*attempt).saturating_add(1);
        let sleep = self.sleeper.sleep(delay);
        tokio::pin!(sleep);
        tokio::select! {
            _ = &mut sleep => true,
            _ = wait_cancel(cancel_rx) => false,
            changed = wake_rx.changed() => {
                if changed.is_err() {
                    return false;
                }
                *last_wake = *wake_rx.borrow();
                *attempt = 0;
                true
            }
        }
    }
}

async fn wait_cancel(receiver: &mut watch::Receiver<bool>) {
    loop {
        if *receiver.borrow() {
            return;
        }
        if receiver.changed().await.is_err() {
            return;
        }
    }
}

fn summary_from_record(
    record: &RemoteHostRecord,
    status: RemoteHostStatus,
    unauthenticated_fingerprints: Vec<String>,
) -> RemoteHostSummaryDto {
    let (identity_kind, identity_path) = match &record.identity {
        None => (None, None),
        Some(RemoteIdentityReference::File { path }) => {
            (Some("file".to_string()), Some(path.clone()))
        }
        Some(RemoteIdentityReference::AgentSocket { path }) => {
            (Some("agent_socket".to_string()), Some(path.clone()))
        }
    };
    RemoteHostSummaryDto {
        host_id: record.id.as_str().to_string(),
        display_name: record.display_name.clone(),
        host: record.host.clone(),
        port: record.port,
        user: record.user.clone(),
        config_source: record.config_source.as_str().to_string(),
        identity_kind,
        identity_path,
        node_binary: record.node_binary.clone(),
        has_password: record.has_password,
        status: status.wire().to_string(),
        status_detail: status.detail(),
        unauthenticated_fingerprints,
    }
}

fn remote_host_error(code: &str, message: &str) -> CoreResponse {
    CoreResponse::Error {
        code: code.to_string(),
        message: message.to_string(),
    }
}

fn supervisor_error(error: &RemoteHostSupervisorError) -> (&'static str, String) {
    match error {
        RemoteHostSupervisorError::Unavailable => (
            "remote_hosts_unavailable",
            "remote host storage is unavailable".to_string(),
        ),
        RemoteHostSupervisorError::Invalid(message) => ("remote_host_invalid", message.clone()),
        RemoteHostSupervisorError::NotFound => {
            ("remote_host_not_found", "remote host not found".to_string())
        }
        RemoteHostSupervisorError::PasswordStore => (
            "remote_host_credential_store_failed",
            "remote host password could not be stored".to_string(),
        ),
        RemoteHostSupervisorError::Storage => (
            "remote_host_storage_failed",
            "remote host storage is unavailable".to_string(),
        ),
    }
}

fn workspace_attach_error(error: &RemoteWorkspaceAttachError) -> (&'static str, String) {
    match error {
        RemoteWorkspaceAttachError::HostNotFound => {
            ("remote_host_not_found", "remote host not found".to_string())
        }
        RemoteWorkspaceAttachError::HostDisconnected => (
            "remote_host_disconnected",
            "remote host is not connected".to_string(),
        ),
        RemoteWorkspaceAttachError::HostUnavailable => (
            "remote_hosts_unavailable",
            "remote host operations are unavailable".to_string(),
        ),
        RemoteWorkspaceAttachError::PathEscape => (
            "remote_path_escape",
            "the remote host refused the target path as an escape".to_string(),
        ),
        RemoteWorkspaceAttachError::WorkspaceUnavailable => (
            "remote_workspace_root_unavailable",
            "the remote host could not attach the requested workspace root".to_string(),
        ),
        RemoteWorkspaceAttachError::InvalidResponse => (
            "remote_workspace_attach_invalid_response",
            "the remote host returned an invalid workspace attach response".to_string(),
        ),
        RemoteWorkspaceAttachError::Failed(code) => (
            "remote_workspace_attach_failed",
            format!("remote workspace attach failed: {}", code.as_str()),
        ),
    }
}

fn remote_workspace_error(error: &WorkspaceError) -> (&'static str, String) {
    match error {
        WorkspaceError::RemoteHostNotFound(_) => {
            ("remote_host_not_found", "remote host not found".to_string())
        }
        WorkspaceError::RemoteHostDisconnected(_) => (
            "remote_host_disconnected",
            "remote host is not connected".to_string(),
        ),
        WorkspaceError::RemoteHostUnavailable(_) => (
            "remote_hosts_unavailable",
            "remote host operations are unavailable".to_string(),
        ),
        WorkspaceError::RemoteWorkspaceRootUnavailable => (
            "remote_workspace_root_unavailable",
            "the remote workspace root is unavailable".to_string(),
        ),
        WorkspaceError::RemoteTargetPathEscape => (
            "remote_path_escape",
            "the remote target path was refused as an escape".to_string(),
        ),
        WorkspaceError::RemotePathUnavailable => (
            "remote_path_unavailable",
            "remote workspaces do not have a local filesystem path".to_string(),
        ),
        WorkspaceError::InvalidRootPath(_) => (
            "remote_workspace_root_invalid",
            "remote workspace root is invalid".to_string(),
        ),
        WorkspaceError::NotADirectory(_) => (
            "remote_workspace_root_unavailable",
            "the remote workspace root is not a directory".to_string(),
        ),
        WorkspaceError::CanonicalizationFailed(_, _) => (
            "remote_workspace_root_unavailable",
            "the remote workspace root could not be canonicalized".to_string(),
        ),
        WorkspaceError::NotFound(_) => ("workspace_not_found", "workspace not found".to_string()),
        WorkspaceError::Storage(_) => (
            "workspace_storage_failed",
            "workspace storage is unavailable".to_string(),
        ),
    }
}

fn project_catalog_remote_error(
    error: &codegg_core::project_catalog::CatalogError,
) -> (&'static str, String) {
    use codegg_core::project_catalog::CatalogError;
    match error {
        CatalogError::InvalidValue(_) => (
            "remote_project_invalid",
            "remote project registration is invalid".to_string(),
        ),
        CatalogError::NotFound(_) => (
            "remote_project_workspace_not_found",
            "remote workspace is not registered".to_string(),
        ),
        CatalogError::Conflict(_) | CatalogError::AlreadyExists(_) => (
            "remote_project_conflict",
            "remote project registration conflicted with an existing binding".to_string(),
        ),
        CatalogError::Database(_) => (
            "project_catalog_unavailable",
            "the project catalog is unavailable".to_string(),
        ),
    }
}

fn error_outcome(code: &str) -> &'static str {
    match code {
        "remote_host_invalid"
        | "remote_host_invalid_credential"
        | "remote_workspace_root_invalid"
        | "remote_workspace_attach_invalid_response"
        | "remote_project_invalid" => "invalid",
        "remote_host_not_found" | "remote_project_workspace_not_found" => "not_found",
        "remote_host_disconnected" | "remote_path_escape" | "remote_path_unavailable" => {
            "unavailable"
        }
        "remote_host_credential_store_failed" => "credential_store_failed",
        "remote_project_conflict" => "conflict",
        "remote_hosts_unavailable" | "project_catalog_unavailable" => "unavailable",
        "remote_host_storage_failed" | "workspace_storage_failed" => "storage_failed",
        "workspace_not_found" => "not_found",
        _ => "failed",
    }
}

fn identity_kind_label(kind: Option<&str>) -> &'static str {
    match kind.map(str::trim) {
        None => "none",
        Some("file") => "file",
        Some("agent_socket") => "agent_socket",
        Some(_) => "invalid",
    }
}

#[derive(Debug, Clone)]
struct HostAuditMeta {
    host_id: String,
    port: u16,
    config_source: String,
    auth_fallback: bool,
    node_override: bool,
    identity_kind: String,
    status: Option<String>,
    auth_record_removed: Option<bool>,
    error_code: Option<String>,
    workspace_id: Option<String>,
    project_id: Option<String>,
}

impl Default for HostAuditMeta {
    fn default() -> Self {
        Self {
            host_id: "none".to_string(),
            port: 0,
            config_source: "codegg".to_string(),
            auth_fallback: false,
            node_override: false,
            identity_kind: "none".to_string(),
            status: None,
            auth_record_removed: None,
            error_code: None,
            workspace_id: None,
            project_id: None,
        }
    }
}

impl HostAuditMeta {
    fn from_record(record: &RemoteHostRecord) -> Self {
        let identity_kind = record
            .identity
            .as_ref()
            .map(|identity| identity.kind().to_string())
            .unwrap_or_else(|| "none".to_string());
        Self {
            host_id: record.id.as_str().to_string(),
            port: record.port,
            config_source: record.config_source.as_str().to_string(),
            auth_fallback: record.has_password,
            node_override: record.node_binary.is_some(),
            identity_kind,
            ..Self::default()
        }
    }
}

impl crate::core::daemon::CoreDaemon {
    pub(crate) async fn handle_remote_host_request(
        &self,
        request: CoreRequest,
        request_id: &str,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        match request {
            CoreRequest::RemoteHostList => match self.remote_hosts.list_summaries().await {
                Ok(hosts) => Ok(CoreResponse::RemoteHostList { hosts }),
                Err(error) => {
                    let (code, message) = supervisor_error(&error);
                    Ok(remote_host_error(code, &message))
                }
            },
            CoreRequest::RemoteHostAdd { request: dto } => {
                self.handle_remote_host_add(request_id, authority, authz_decision, dto)
                    .await
            }
            CoreRequest::RemoteHostDelete { host_id } => {
                self.handle_remote_host_delete(request_id, authority, authz_decision, &host_id)
                    .await
            }
            CoreRequest::RemoteHostConnect { host_id } => {
                self.handle_remote_host_connect(request_id, authority, authz_decision, &host_id)
                    .await
            }
            CoreRequest::WorkspaceRegisterRemote { request } => {
                self.handle_workspace_register_remote(
                    request_id,
                    authority,
                    authz_decision,
                    request,
                )
                .await
            }
            _ => Ok(remote_host_error(
                "remote_host_unsupported",
                "unsupported remote host request",
            )),
        }
    }

    async fn handle_remote_host_add(
        &self,
        request_id: &str,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        dto: RemoteHostAddRequestDto,
    ) -> Result<CoreResponse, AppError> {
        let password_requested = dto
            .password
            .as_ref()
            .is_some_and(|secret| !secret.expose().is_empty());
        let mut meta = HostAuditMeta {
            port: dto.port,
            config_source: match dto.config_source.trim() {
                "" | "codegg" => "codegg".to_string(),
                "system" => "system".to_string(),
                _ => "invalid".to_string(),
            },
            auth_fallback: password_requested,
            node_override: dto
                .node_binary
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty()),
            identity_kind: identity_kind_label(dto.identity_kind.as_deref()).to_string(),
            ..HostAuditMeta::default()
        };
        let config_source = match dto.config_source.trim() {
            "" | "codegg" => RemoteConfigSource::Codegg,
            "system" => RemoteConfigSource::System,
            _ => {
                return self
                    .reject_remote_host_add(
                        request_id,
                        authority,
                        authz_decision,
                        &meta,
                        "remote_host_invalid",
                        "config source must be codegg or system",
                    )
                    .await;
            }
        };
        let identity = match (&dto.identity_kind, &dto.identity_path) {
            (None, None) => None,
            (Some(kind), Some(path)) => {
                let kind = kind.trim();
                let path = path.trim();
                if path.is_empty() {
                    return self
                        .reject_remote_host_add(
                            request_id,
                            authority,
                            authz_decision,
                            &meta,
                            "remote_host_invalid",
                            "identity path must not be empty",
                        )
                        .await;
                }
                match kind {
                    "file" => Some(RemoteIdentityReference::File {
                        path: path.to_string(),
                    }),
                    "agent_socket" => Some(RemoteIdentityReference::AgentSocket {
                        path: path.to_string(),
                    }),
                    _ => {
                        return self
                            .reject_remote_host_add(
                                request_id,
                                authority,
                                authz_decision,
                                &meta,
                                "remote_host_invalid",
                                "identity kind must be file or agent_socket",
                            )
                            .await;
                    }
                }
            }
            _ => {
                return self
                    .reject_remote_host_add(
                        request_id,
                        authority,
                        authz_decision,
                        &meta,
                        "remote_host_invalid",
                        "identity kind and path must be supplied together",
                    )
                    .await;
            }
        };
        let password = match dto.password.as_ref() {
            None => None,
            Some(secret) if secret.expose().is_empty() => None,
            Some(secret) => match SecretInput::new(secret.expose().to_owned()) {
                Ok(validated) => Some(validated.into_inner()),
                Err(_) => {
                    return self
                        .reject_remote_host_add(
                            request_id,
                            authority,
                            authz_decision,
                            &meta,
                            "remote_host_invalid_credential",
                            "password must be bounded and free of control characters",
                        )
                        .await;
                }
            },
        };
        let input = RemoteHostInput {
            display_name: dto.display_name,
            host: dto.host,
            port: dto.port,
            user: dto.user,
            config_source,
            identity,
            node_binary: dto.node_binary,
        };
        meta.config_source = config_source.as_str().to_string();
        match self
            .remote_hosts
            .add_host(&input, password.as_deref())
            .await
        {
            Ok(record) => {
                let status = self.remote_hosts.status(record.id.as_str());
                let fingerprints = self.remote_hosts.error_fingerprints(record.id.as_str());
                let summary = summary_from_record(&record, status, fingerprints);
                let mut success = HostAuditMeta::from_record(&record);
                success.status = Some(status.wire().to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "host.add",
                    "added",
                    &success,
                )
                .await;
                Ok(CoreResponse::RemoteHostAdded { host: summary })
            }
            Err(error) => {
                let (code, message) = supervisor_error(&error);
                self.reject_remote_host_add(
                    request_id,
                    authority,
                    authz_decision,
                    &meta,
                    code,
                    &message,
                )
                .await
            }
        }
    }

    async fn reject_remote_host_add(
        &self,
        request_id: &str,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        meta: &HostAuditMeta,
        code: &str,
        message: &str,
    ) -> Result<CoreResponse, AppError> {
        let mut failed = meta.clone();
        failed.error_code = Some(code.to_string());
        self.emit_remote_host_audit(
            authority,
            authz_decision,
            request_id,
            "host.add",
            error_outcome(code),
            &failed,
        )
        .await;
        Ok(remote_host_error(code, message))
    }

    async fn handle_remote_host_delete(
        &self,
        request_id: &str,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        host_id: &str,
    ) -> Result<CoreResponse, AppError> {
        let parsed = match RemoteHostRef::parse(host_id) {
            Ok(id) => id,
            Err(_) => {
                let meta = HostAuditMeta {
                    error_code: Some("remote_host_invalid".to_string()),
                    ..HostAuditMeta::default()
                };
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "host.delete",
                    "invalid",
                    &meta,
                )
                .await;
                return Ok(remote_host_error(
                    "remote_host_invalid",
                    "invalid remote host id",
                ));
            }
        };
        match self.remote_hosts.delete_host(&parsed).await {
            Ok(outcome) => {
                let mut meta = HostAuditMeta::from_record(&outcome.record);
                meta.auth_record_removed = Some(outcome.credential_removed);
                meta.status = Some("disconnected".to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "host.delete",
                    "deleted",
                    &meta,
                )
                .await;
                Ok(CoreResponse::RemoteHostDeleted {
                    host_id: parsed.as_str().to_string(),
                })
            }
            Err(error) => {
                let (code, message) = supervisor_error(&error);
                let meta = HostAuditMeta {
                    host_id: parsed.as_str().to_string(),
                    error_code: Some(code.to_string()),
                    ..HostAuditMeta::default()
                };
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "host.delete",
                    error_outcome(code),
                    &meta,
                )
                .await;
                Ok(remote_host_error(code, &message))
            }
        }
    }

    async fn handle_remote_host_connect(
        &self,
        request_id: &str,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        host_id: &str,
    ) -> Result<CoreResponse, AppError> {
        let parsed = match RemoteHostRef::parse(host_id) {
            Ok(id) => id,
            Err(_) => {
                let meta = HostAuditMeta {
                    error_code: Some("remote_host_invalid".to_string()),
                    ..HostAuditMeta::default()
                };
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "host.connect",
                    "invalid",
                    &meta,
                )
                .await;
                return Ok(remote_host_error(
                    "remote_host_invalid",
                    "invalid remote host id",
                ));
            }
        };
        match self.remote_hosts.force_connect(&parsed).await {
            Ok((record, status)) => {
                let mut meta = HostAuditMeta::from_record(&record);
                meta.status = Some(status.wire().to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "host.connect",
                    "requested",
                    &meta,
                )
                .await;
                Ok(CoreResponse::RemoteHostConnectRequested {
                    host_id: parsed.as_str().to_string(),
                })
            }
            Err(error) => {
                let (code, message) = supervisor_error(&error);
                let meta = HostAuditMeta {
                    host_id: parsed.as_str().to_string(),
                    error_code: Some(code.to_string()),
                    ..HostAuditMeta::default()
                };
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "host.connect",
                    error_outcome(code),
                    &meta,
                )
                .await;
                Ok(remote_host_error(code, &message))
            }
        }
    }

    async fn handle_workspace_register_remote(
        &self,
        request_id: &str,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        dto: WorkspaceRegisterRemoteRequestDto,
    ) -> Result<CoreResponse, AppError> {
        let operation = "workspace.register_remote";
        let host = match RemoteHostRef::parse(&dto.host_id) {
            Ok(host) => host,
            Err(_) => {
                let meta = HostAuditMeta {
                    error_code: Some("remote_host_invalid".to_string()),
                    ..HostAuditMeta::default()
                };
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    operation,
                    error_outcome("remote_host_invalid"),
                    &meta,
                )
                .await;
                return Ok(remote_host_error(
                    "remote_host_invalid",
                    "invalid remote host id",
                ));
            }
        };
        let requested_root = match TargetRoot::new(dto.root) {
            Ok(root) => root,
            Err(error) => {
                let mut meta = HostAuditMeta {
                    host_id: host.as_str().to_string(),
                    ..HostAuditMeta::default()
                };
                meta.error_code = Some("remote_workspace_root_invalid".to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    operation,
                    error_outcome("remote_workspace_root_invalid"),
                    &meta,
                )
                .await;
                return Ok(remote_host_error(
                    "remote_workspace_root_invalid",
                    &error.to_string(),
                ));
            }
        };
        let mut meta = match self.remote_hosts.active_record_for(&host).await {
            Ok(Some(record)) => HostAuditMeta::from_record(&record),
            Ok(None) => {
                let mut meta = HostAuditMeta {
                    host_id: host.as_str().to_string(),
                    ..HostAuditMeta::default()
                };
                meta.error_code = Some("remote_host_not_found".to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    operation,
                    error_outcome("remote_host_not_found"),
                    &meta,
                )
                .await;
                return Ok(remote_host_error(
                    "remote_host_not_found",
                    "remote host not found",
                ));
            }
            Err(error) => {
                let (code, message) = supervisor_error(&error);
                let mut meta = HostAuditMeta {
                    host_id: host.as_str().to_string(),
                    ..HostAuditMeta::default()
                };
                meta.error_code = Some(code.to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    operation,
                    error_outcome(code),
                    &meta,
                )
                .await;
                return Ok(remote_host_error(code, &message));
            }
        };
        let canonical_root = match self
            .remote_hosts
            .attach_workspace_root(&host, &requested_root)
            .await
        {
            Ok(root) => root,
            Err(error) => {
                let (code, message) = workspace_attach_error(&error);
                meta.error_code = Some(code.to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    operation,
                    error_outcome(code),
                    &meta,
                )
                .await;
                return Ok(remote_host_error(code, &message));
            }
        };
        let workspace = match self
            .workspaces
            .get_or_register_remote(host.clone(), canonical_root.clone())
            .await
        {
            Ok(workspace) => workspace,
            Err(error) => {
                let (code, message) = remote_workspace_error(&error);
                meta.error_code = Some(code.to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    operation,
                    error_outcome(code),
                    &meta,
                )
                .await;
                return Ok(remote_host_error(code, &message));
            }
        };
        meta.workspace_id = Some(workspace.id.as_str().to_string());
        let Some(pool) = self.pool.clone() else {
            let mut meta = meta;
            meta.error_code = Some("project_catalog_unavailable".to_string());
            self.emit_remote_host_audit(
                authority,
                authz_decision,
                request_id,
                operation,
                error_outcome("project_catalog_unavailable"),
                &meta,
            )
            .await;
            return Ok(remote_host_error(
                "project_catalog_unavailable",
                "remote workspace registration requires a project catalog",
            ));
        };
        let catalog = codegg_core::project_catalog::ProjectCatalog::new(pool);
        let input = codegg_core::project_catalog::RegisterLocalProject {
            display_name: workspace.display_name.clone(),
            description: None,
            tags: Vec::new(),
            primary_repository_id: None,
        };
        let record = match catalog
            .register_remote_project(
                input,
                &workspace.id,
                &host,
                &canonical_root,
                "remote-registration",
            )
            .await
        {
            Ok(record) => record,
            Err(error) => {
                let (code, message) = project_catalog_remote_error(&error);
                meta.error_code = Some(code.to_string());
                self.emit_remote_host_audit(
                    authority,
                    authz_decision,
                    request_id,
                    operation,
                    error_outcome(code),
                    &meta,
                )
                .await;
                return Ok(remote_host_error(code, &message));
            }
        };
        let record = if record.is_archived() {
            match catalog
                .restore_project_for_panel(&record.project_id, "remote-registration")
                .await
            {
                Ok(restored) => restored.project,
                Err(error) => {
                    let (code, message) = project_catalog_remote_error(&error);
                    meta.error_code = Some(code.to_string());
                    self.emit_remote_host_audit(
                        authority,
                        authz_decision,
                        request_id,
                        operation,
                        error_outcome(code),
                        &meta,
                    )
                    .await;
                    return Ok(remote_host_error(code, &message));
                }
            }
        } else {
            record
        };
        let project = codegg_core::protocol_conversions::project_catalog_record_to_dto(&record);
        meta.project_id = Some(project.project_id.clone());
        self.emit_remote_host_audit(
            authority,
            authz_decision,
            request_id,
            operation,
            "registered",
            &meta,
        )
        .await;
        self.event_log
            .publish(
                None,
                None,
                CoreEvent::ProjectRegistered {
                    project_id: project.project_id.clone(),
                    project: project.clone(),
                },
            )
            .await;
        let workspace_dto =
            codegg_core::protocol_conversions::workspace_record_to_dto(&workspace, 0);
        Ok(CoreResponse::WorkspaceRegisteredRemote {
            workspace: workspace_dto,
            project,
        })
    }

    async fn emit_remote_host_audit(
        &self,
        authority: &RequestAuthorityContext,
        authz_decision: &AuthorizationDecision,
        request_id: &str,
        operation: &str,
        outcome: &str,
        meta: &HostAuditMeta,
    ) {
        let provenance = codegg_core::authorization::audit_provenance(authz_decision);
        let mut audit = AuditEventBuilder::new(
            codegg_core::audit::AuditAction::ConfigChange,
            authority.principal(),
            &provenance,
        )
        .with_correlation(request_id)
        .with_metadata("host.operation", operation)
        .with_metadata("host.outcome", outcome)
        .with_metadata("decision.id", provenance.decision_id())
        .with_metadata("decision.outcome", "allow")
        .with_metadata("host.id", meta.host_id.clone())
        .with_metadata("host.port", meta.port.to_string())
        .with_metadata("host.config_source", meta.config_source.clone())
        .with_metadata("host.auth_fallback", meta.auth_fallback.to_string())
        .with_metadata("host.node_override", meta.node_override.to_string())
        .with_metadata("host.identity_kind", meta.identity_kind.clone());
        if let Some(status) = &meta.status {
            audit = audit.with_metadata("host.status", status.clone());
        }
        if let Some(removed) = meta.auth_record_removed {
            audit = audit.with_metadata("host.auth_record_removed", removed.to_string());
        }
        if let Some(code) = &meta.error_code {
            audit = audit.with_metadata("error.code", code.clone());
        }
        if let Some(workspace_id) = &meta.workspace_id {
            audit = audit.with_metadata("workspace.id", workspace_id.clone());
        }
        if let Some(project_id) = &meta.project_id {
            audit = audit.with_metadata("project.id", project_id.clone());
        }
        self.audit_emitter().emit(audit).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::str::FromStr;
    use std::sync::MutexGuard;

    use codegg_core::audit::{AuditQueryFilter, AuditStore};
    use codegg_node_protocol::{DirectoryCreateResult, DirectoryEntry, DirectoryListResult};
    use serde_json::Value;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sqlx::Row;

    use crate::core::daemon::CoreDaemon;
    use crate::core::runtime_deps::CoreRuntimeDeps;
    use crate::remote::NodeClientError;

    const MASTER_KEY_ENV: [&str; 4] = [
        "CODEGG_MASTER_KEY",
        "CODEGG_ENCRYPTION_KEY",
        "OPENCODE_ENCRYPTION_KEY",
        "CODEGG_MASTER_KEY_FILE",
    ];

    struct EnvGuard {
        _lock: MutexGuard<'static, ()>,
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    impl EnvGuard {
        fn clean() -> Self {
            let lock = crate::auth::test_support::lock_env();
            let saved = MASTER_KEY_ENV
                .iter()
                .map(|name| (*name, std::env::var_os(name)))
                .collect();
            for name in MASTER_KEY_ENV {
                std::env::remove_var(name);
            }
            Self { _lock: lock, saved }
        }

        fn with_master_key(key: &str) -> Self {
            let guard = Self::clean();
            std::env::set_var("CODEGG_MASTER_KEY", key);
            guard
        }

        fn set(&self, name: &str, value: &std::path::Path) {
            std::env::set_var(name, value);
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (name, value) in &self.saved {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    async fn in_memory_pool() -> SqlitePool {
        let url = format!(
            "file:remote_hosts_test_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let options = SqliteConnectOptions::from_str(&url)
            .expect("valid sqlite options")
            .create_if_missing(true)
            .busy_timeout(Duration::from_secs(5))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect in-memory sqlite");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate schema");
        pool
    }

    async fn wait_until(label: &str, mut condition: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            if condition() {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {label}"
            );
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    struct FakeConnection {
        closed: watch::Sender<Option<RemoteFailureCode>>,
        shutdowns: AtomicU64,
        attach_results: parking_lot::Mutex<VecDeque<Result<Value, NodeClientError>>>,
        scripted: parking_lot::Mutex<HashMap<String, VecDeque<Result<Value, NodeClientError>>>>,
        requests: parking_lot::Mutex<Vec<(String, Value)>>,
    }

    impl FakeConnection {
        fn new() -> Arc<Self> {
            let (closed, _) = watch::channel(None);
            Arc::new(Self {
                closed,
                shutdowns: AtomicU64::new(0),
                attach_results: parking_lot::Mutex::new(VecDeque::new()),
                scripted: parking_lot::Mutex::new(HashMap::new()),
                requests: parking_lot::Mutex::new(Vec::new()),
            })
        }

        fn close(&self, code: RemoteFailureCode) {
            self.closed.send_replace(Some(code));
        }

        fn shutdowns(&self) -> u64 {
            self.shutdowns.load(Ordering::SeqCst)
        }

        fn queue_attach(&self, result: Result<Value, NodeClientError>) {
            self.attach_results.lock().push_back(result);
        }

        fn queue_response(&self, method: &str, result: Result<Value, NodeClientError>) {
            self.scripted
                .lock()
                .entry(method.to_string())
                .or_default()
                .push_back(result);
        }

        fn requests(&self) -> Vec<(String, Value)> {
            self.requests.lock().clone()
        }
    }

    #[async_trait]
    impl RemoteNodeConnection for FakeConnection {
        async fn request(
            &self,
            method: &str,
            params: Value,
            _timeout: Duration,
        ) -> Result<Value, NodeClientError> {
            self.requests.lock().push((method.to_string(), params));
            if method == "attach" {
                if let Some(result) = self.attach_results.lock().pop_front() {
                    return result;
                }
            }
            if let Some(result) = self
                .scripted
                .lock()
                .get_mut(method)
                .and_then(|queue| queue.pop_front())
            {
                return result;
            }
            Err(NodeClientError::Closed(RemoteFailureCode::TransportFailure))
        }

        async fn wait_closed(&self) -> RemoteFailureCode {
            let mut closed = self.closed.subscribe();
            loop {
                if let Some(code) = *closed.borrow() {
                    return code;
                }
                if closed.changed().await.is_err() {
                    return RemoteFailureCode::TransportFailure;
                }
            }
        }

        async fn shutdown(&self) {
            self.shutdowns.fetch_add(1, Ordering::SeqCst);
        }
    }

    enum Outcome {
        Open(Arc<FakeConnection>),
        Fail(RemoteFailureCode),
        Pending,
    }

    struct Step {
        gate: Option<Arc<tokio::sync::Semaphore>>,
        outcome: Outcome,
    }

    struct FakeConnector {
        script: parking_lot::Mutex<VecDeque<Step>>,
        calls: AtomicU64,
        in_flight: AtomicU64,
        max_in_flight: AtomicU64,
        dropped: AtomicU64,
        passwords: parking_lot::Mutex<Vec<Option<String>>>,
    }

    impl FakeConnector {
        fn new(steps: impl IntoIterator<Item = Step>) -> Arc<Self> {
            Arc::new(Self {
                script: parking_lot::Mutex::new(steps.into_iter().collect()),
                calls: AtomicU64::new(0),
                in_flight: AtomicU64::new(0),
                max_in_flight: AtomicU64::new(0),
                dropped: AtomicU64::new(0),
                passwords: parking_lot::Mutex::new(Vec::new()),
            })
        }

        fn calls(&self) -> u64 {
            self.calls.load(Ordering::SeqCst)
        }

        fn dropped(&self) -> u64 {
            self.dropped.load(Ordering::SeqCst)
        }

        fn max_in_flight(&self) -> u64 {
            self.max_in_flight.load(Ordering::SeqCst)
        }

        fn password_at(&self, index: usize) -> Option<String> {
            self.passwords.lock().get(index).cloned().flatten()
        }
    }

    struct InFlightGuard<'a> {
        connector: &'a FakeConnector,
        completed: bool,
    }

    impl<'a> InFlightGuard<'a> {
        fn new(connector: &'a FakeConnector) -> Self {
            let current = connector.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            connector.max_in_flight.fetch_max(current, Ordering::SeqCst);
            Self {
                connector,
                completed: false,
            }
        }

        fn complete(mut self) {
            self.completed = true;
        }
    }

    impl Drop for InFlightGuard<'_> {
        fn drop(&mut self) {
            self.connector.in_flight.fetch_sub(1, Ordering::SeqCst);
            if !self.completed {
                self.connector.dropped.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    #[async_trait]
    impl RemoteHostConnector for FakeConnector {
        async fn connect(
            &self,
            _host: &RemoteHostRecord,
            password: Option<&str>,
            _handshake_timeout: Duration,
        ) -> Result<Arc<dyn RemoteNodeConnection>, RemoteFailure> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.passwords.lock().push(password.map(str::to_string));
            let guard = InFlightGuard::new(self);
            let step = self.script.lock().pop_front().unwrap_or(Step {
                gate: None,
                outcome: Outcome::Pending,
            });
            if let Some(gate) = step.gate {
                if gate.acquire().await.is_err() {
                    guard.complete();
                    return Err(RemoteFailure::new(RemoteFailureCode::TransportFailure));
                }
            }
            match step.outcome {
                Outcome::Fail(code) => {
                    guard.complete();
                    Err(RemoteFailure::new(code))
                }
                Outcome::Open(connection) => {
                    guard.complete();
                    let connection: Arc<dyn RemoteNodeConnection> = connection;
                    Ok(connection)
                }
                Outcome::Pending => {
                    std::future::pending::<()>().await;
                    unreachable!("pending connect never resolves")
                }
            }
        }
    }

    fn open(connection: &Arc<FakeConnection>) -> Step {
        Step {
            gate: None,
            outcome: Outcome::Open(Arc::clone(connection)),
        }
    }

    fn fail(code: RemoteFailureCode) -> Step {
        Step {
            gate: None,
            outcome: Outcome::Fail(code),
        }
    }

    fn gated(gate: &Arc<tokio::sync::Semaphore>, mut step: Step) -> Step {
        step.gate = Some(Arc::clone(gate));
        step
    }

    struct RecordingSleeper {
        delays: Arc<parking_lot::Mutex<Vec<Duration>>>,
    }

    impl RecordingSleeper {
        fn new() -> (Arc<Self>, Arc<parking_lot::Mutex<Vec<Duration>>>) {
            let delays = Arc::new(parking_lot::Mutex::new(Vec::new()));
            (
                Arc::new(Self {
                    delays: Arc::clone(&delays),
                }),
                delays,
            )
        }
    }

    impl RetrySleeper for RecordingSleeper {
        fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
            self.delays.lock().push(duration);
            Box::pin(std::future::ready(()))
        }
    }

    struct GatedSleeper {
        delays: Arc<parking_lot::Mutex<Vec<Duration>>>,
        permits: Arc<tokio::sync::Semaphore>,
    }

    impl GatedSleeper {
        fn new() -> (Arc<Self>, Arc<parking_lot::Mutex<Vec<Duration>>>) {
            let delays = Arc::new(parking_lot::Mutex::new(Vec::new()));
            (
                Arc::new(Self {
                    delays: Arc::clone(&delays),
                    permits: Arc::new(tokio::sync::Semaphore::new(0)),
                }),
                delays,
            )
        }

        fn release(&self, permits: usize) {
            self.permits.add_permits(permits);
        }
    }

    impl RetrySleeper for GatedSleeper {
        fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
            self.delays.lock().push(duration);
            let permits = Arc::clone(&self.permits);
            Box::pin(async move {
                let _permit = permits.acquire().await;
            })
        }
    }

    fn host_input(
        display_name: &str,
        host: &str,
        port: u16,
        user: Option<&str>,
    ) -> RemoteHostInput {
        RemoteHostInput {
            display_name: display_name.to_string(),
            host: host.to_string(),
            port,
            user: user.map(str::to_string),
            config_source: RemoteConfigSource::Codegg,
            identity: None,
            node_binary: None,
        }
    }

    fn add_dto(
        display_name: &str,
        host: &str,
        port: u16,
        user: Option<&str>,
        password: Option<&str>,
    ) -> RemoteHostAddRequestDto {
        RemoteHostAddRequestDto {
            display_name: display_name.to_string(),
            host: host.to_string(),
            port,
            user: user.map(str::to_string),
            config_source: "codegg".to_string(),
            identity_kind: None,
            identity_path: None,
            node_binary: None,
            password: password.map(|value| SecretInput::new(value).expect("test secret input")),
        }
    }

    fn test_supervisor(
        pool: SqlitePool,
        data_dir: PathBuf,
        connector: Arc<FakeConnector>,
        sleeper: Arc<dyn RetrySleeper>,
        event_log: Arc<EventLog>,
    ) -> Arc<RemoteHostSupervisor> {
        let connector: Arc<dyn RemoteHostConnector> = connector;
        Arc::new(RemoteHostSupervisor::for_tests(
            Some(pool),
            data_dir,
            event_log,
            connector,
            RemoteRetryPolicy::default(),
            sleeper,
            Duration::from_secs(2),
        ))
    }

    fn test_daemon(
        pool: SqlitePool,
        data_dir: &std::path::Path,
        connector: Arc<FakeConnector>,
        sleeper: Arc<dyn RetrySleeper>,
    ) -> CoreDaemon {
        let deps = CoreRuntimeDeps::new(Some(pool.clone()), None, None)
            .with_daemon_data_root(data_dir.to_path_buf());
        let mut daemon = CoreDaemon::with_deps(deps);
        let connector: Arc<dyn RemoteHostConnector> = connector;
        daemon.remote_hosts = Arc::new(RemoteHostSupervisor::for_tests(
            Some(pool),
            data_dir.to_path_buf(),
            daemon.event_log.clone(),
            connector,
            RemoteRetryPolicy::default(),
            sleeper,
            Duration::from_secs(2),
        ));
        daemon
            .workspaces
            .set_remote_host_gate(Some(Arc::new(SupervisorRemoteHostGate::new(Arc::clone(
                &daemon.remote_hosts,
            )))));
        daemon
    }

    async fn send_request(
        daemon: &CoreDaemon,
        request_id: &str,
        request: CoreRequest,
    ) -> CoreResponse {
        daemon
            .handle_request(crate::core::new_request(request_id.to_string(), request))
            .await
            .expect("daemon answers the request")
    }

    async fn send_request_for_client(
        daemon: &CoreDaemon,
        request_id: &str,
        request: CoreRequest,
        client_id: &str,
    ) -> CoreResponse {
        daemon
            .handle_request_for_client(
                crate::core::new_request(request_id.to_string(), request),
                client_id,
            )
            .await
            .expect("daemon answers the request")
    }

    fn error_response(response: &CoreResponse) -> (String, String) {
        match response {
            CoreResponse::Error { code, message } => (code.clone(), message.clone()),
            other => panic!("expected an error response, got {other:?}"),
        }
    }

    #[test]
    fn retry_delay_doubles_from_one_second_to_a_sixty_second_cap() {
        let policy = RemoteRetryPolicy::default();
        let delays: Vec<Duration> = (0..9).map(|attempt| policy.delay(attempt)).collect();
        assert_eq!(
            delays,
            vec![
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(8),
                Duration::from_secs(16),
                Duration::from_secs(32),
                Duration::from_secs(60),
                Duration::from_secs(60),
                Duration::from_secs(60),
            ]
        );
        assert_eq!(policy.delay(u32::MAX), Duration::from_secs(60));
        let custom = RemoteRetryPolicy {
            base: Duration::from_millis(250),
            max: Duration::from_secs(1),
        };
        let custom_delays: Vec<Duration> = (0..4).map(|attempt| custom.delay(attempt)).collect();
        assert_eq!(
            custom_delays,
            vec![
                Duration::from_millis(250),
                Duration::from_millis(500),
                Duration::from_secs(1),
                Duration::from_secs(1),
            ]
        );
    }

    #[test]
    fn status_tokens_and_supervisor_errors_map_to_wire_codes_and_audit_outcomes() {
        assert_eq!(RemoteHostStatus::default(), RemoteHostStatus::Disconnected);
        assert_eq!(RemoteHostStatus::Disconnected.wire(), "disconnected");
        assert_eq!(RemoteHostStatus::Connected.wire(), "connected");
        assert_eq!(RemoteHostStatus::Disconnected.detail(), None);
        assert_eq!(RemoteHostStatus::Connected.detail(), None);
        for (code, token) in [
            (RemoteFailureCode::AuthFailed, "auth_failed"),
            (RemoteFailureCode::NodeMissing, "node_missing"),
            (
                RemoteFailureCode::NodeProtocolMismatch,
                "node_protocol_mismatch",
            ),
            (RemoteFailureCode::SandboxUnavailable, "sandbox_unavailable"),
            (RemoteFailureCode::RemoteNodeLost, "remote_lost"),
            (RemoteFailureCode::TransportFailure, "transport_failure"),
        ] {
            let status = RemoteHostStatus::Error(code);
            assert_eq!(status.wire(), "error");
            assert_eq!(status.detail().as_deref(), Some(token));
        }

        assert_eq!(
            supervisor_error(&RemoteHostSupervisorError::Unavailable),
            (
                "remote_hosts_unavailable",
                "remote host storage is unavailable".to_string()
            )
        );
        assert_eq!(
            supervisor_error(&RemoteHostSupervisorError::Invalid(
                "host rejected".to_string()
            )),
            ("remote_host_invalid", "host rejected".to_string())
        );
        assert_eq!(
            supervisor_error(&RemoteHostSupervisorError::NotFound),
            ("remote_host_not_found", "remote host not found".to_string())
        );
        assert_eq!(
            supervisor_error(&RemoteHostSupervisorError::PasswordStore).0,
            "remote_host_credential_store_failed"
        );
        assert_eq!(
            supervisor_error(&RemoteHostSupervisorError::Storage).0,
            "remote_host_storage_failed"
        );
        assert_eq!(error_outcome("remote_host_invalid"), "invalid");
        assert_eq!(error_outcome("remote_host_invalid_credential"), "invalid");
        assert_eq!(error_outcome("remote_host_not_found"), "not_found");
        assert_eq!(
            error_outcome("remote_host_credential_store_failed"),
            "credential_store_failed"
        );
        assert_eq!(error_outcome("remote_hosts_unavailable"), "unavailable");
        assert_eq!(
            error_outcome("remote_host_storage_failed"),
            "storage_failed"
        );
        assert_eq!(error_outcome("remote_workspace_root_invalid"), "invalid");
        assert_eq!(error_outcome("remote_host_disconnected"), "unavailable");
        assert_eq!(error_outcome("remote_path_escape"), "unavailable");
        assert_eq!(error_outcome("remote_workspace_root_unavailable"), "failed");
        assert_eq!(
            error_outcome("remote_workspace_attach_invalid_response"),
            "invalid"
        );
        assert_eq!(error_outcome("remote_workspace_attach_failed"), "failed");
        assert_eq!(error_outcome("remote_project_invalid"), "invalid");
        assert_eq!(
            error_outcome("remote_project_workspace_not_found"),
            "not_found"
        );
        assert_eq!(error_outcome("remote_project_conflict"), "conflict");
        assert_eq!(error_outcome("project_catalog_unavailable"), "unavailable");
        assert_eq!(error_outcome("workspace_storage_failed"), "storage_failed");
        assert_eq!(error_outcome("some_other_code"), "failed");
    }

    #[tokio::test]
    async fn startup_connects_active_hosts_once_and_skips_tombstones() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let store = RemoteHostStore::new(pool.clone());
        let active = store
            .upsert(
                &host_input("Build box", "builder.example.com", 2222, Some("deploy")),
                false,
            )
            .await
            .unwrap();
        let removed = store
            .upsert(&host_input("Old box", "old.example.com", 22, None), false)
            .await
            .unwrap();
        store
            .delete(&removed.id)
            .await
            .unwrap()
            .expect("tombstone written");

        let connection = FakeConnection::new();
        let connector = FakeConnector::new([open(&connection)]);
        let (sleeper, delays) = RecordingSleeper::new();
        let supervisor = test_supervisor(
            pool,
            dir.path().to_path_buf(),
            connector.clone(),
            sleeper,
            Arc::new(EventLog::new(64)),
        );

        supervisor.start();
        supervisor.start();
        wait_until("the active host to connect", || {
            connector.calls() == 1
                && supervisor.status(active.id.as_str()) == RemoteHostStatus::Connected
        })
        .await;
        assert_eq!(connector.calls(), 1);
        assert_eq!(connector.max_in_flight(), 1);
        assert!(delays.lock().is_empty());
        assert!(supervisor.connection(active.id.as_str()).is_some());
        assert_eq!(
            supervisor.status(removed.id.as_str()),
            RemoteHostStatus::Disconnected
        );
        assert!(supervisor.connection(removed.id.as_str()).is_none());

        let summaries = supervisor.list_summaries().await.unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].host_id, active.id.as_str());
        assert_eq!(summaries[0].status, "connected");
        assert_eq!(summaries[0].status_detail, None);
        assert!(!summaries[0].has_password);

        supervisor.shutdown().await;
        assert_eq!(connection.shutdowns(), 1);
        assert_eq!(
            supervisor.status(active.id.as_str()),
            RemoteHostStatus::Disconnected
        );
        assert!(supervisor.connection(active.id.as_str()).is_none());
    }

    #[tokio::test]
    async fn worker_backs_off_after_failure_and_resets_after_a_connected_session() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let first = FakeConnection::new();
        let second = FakeConnection::new();
        let connector = FakeConnector::new([
            fail(RemoteFailureCode::AuthFailed),
            open(&first),
            open(&second),
        ]);
        let (sleeper, delays) = RecordingSleeper::new();
        let supervisor = test_supervisor(
            pool,
            dir.path().to_path_buf(),
            connector.clone(),
            sleeper,
            Arc::new(EventLog::new(64)),
        );
        let record = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, Some("deploy")),
                None,
            )
            .await
            .unwrap();
        wait_until("the retry to connect on the second attempt", || {
            connector.calls() == 2
                && supervisor.status(record.id.as_str()) == RemoteHostStatus::Connected
        })
        .await;
        assert_eq!(*delays.lock(), vec![Duration::from_secs(1)]);
        let first_dyn: Arc<dyn RemoteNodeConnection> = first.clone();
        assert!(Arc::ptr_eq(
            &supervisor
                .connection(record.id.as_str())
                .expect("first connection"),
            &first_dyn
        ));

        first.close(RemoteFailureCode::TransportFailure);
        wait_until("the transport loss to retry with a reset delay", || {
            connector.calls() == 3
                && supervisor.status(record.id.as_str()) == RemoteHostStatus::Connected
        })
        .await;
        assert_eq!(
            *delays.lock(),
            vec![Duration::from_secs(1), Duration::from_secs(1)]
        );
        let second_dyn: Arc<dyn RemoteNodeConnection> = second.clone();
        assert!(Arc::ptr_eq(
            &supervisor
                .connection(record.id.as_str())
                .expect("replacement connection"),
            &second_dyn
        ));

        supervisor.shutdown().await;
        assert_eq!(first.shutdowns(), 0);
        assert_eq!(second.shutdowns(), 1);
    }

    #[tokio::test]
    async fn force_connect_during_backoff_wakes_one_attempt_and_resets_the_counter() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let connection = FakeConnection::new();
        let connector = FakeConnector::new([
            fail(RemoteFailureCode::AuthFailed),
            fail(RemoteFailureCode::TransportFailure),
            open(&connection),
        ]);
        let (sleeper, delays) = GatedSleeper::new();
        let supervisor = test_supervisor(
            pool,
            dir.path().to_path_buf(),
            connector.clone(),
            sleeper.clone(),
            Arc::new(EventLog::new(64)),
        );
        let record = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, None),
                None,
            )
            .await
            .unwrap();
        wait_until("the first retry delay to start", || {
            delays.lock().len() == 1
        })
        .await;
        assert_eq!(connector.calls(), 1);
        assert_eq!(
            supervisor.status(record.id.as_str()),
            RemoteHostStatus::Error(RemoteFailureCode::AuthFailed)
        );

        let (_, status) = supervisor.force_connect(&record.id).await.unwrap();
        assert_eq!(
            status,
            RemoteHostStatus::Error(RemoteFailureCode::AuthFailed)
        );
        wait_until("the woken attempt to record its delay", || {
            delays.lock().len() == 2
        })
        .await;
        assert_eq!(connector.calls(), 2);
        assert_eq!(
            *delays.lock(),
            vec![Duration::from_secs(1), Duration::from_secs(1)]
        );
        assert_eq!(
            supervisor.status(record.id.as_str()),
            RemoteHostStatus::Error(RemoteFailureCode::TransportFailure)
        );

        sleeper.release(1);
        wait_until("the third attempt to connect", || {
            connector.calls() == 3
                && supervisor.status(record.id.as_str()) == RemoteHostStatus::Connected
        })
        .await;
        let (_, status) = supervisor.force_connect(&record.id).await.unwrap();
        assert_eq!(status, RemoteHostStatus::Connected);
        assert_eq!(connector.calls(), 3);

        supervisor.shutdown().await;
        assert_eq!(connection.shutdowns(), 1);
    }

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn delete_cancels_an_in_flight_connect_and_fences_its_completion() {
        let _env = EnvGuard::with_master_key("unit-test-remote-hosts-delete-key");
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let connection = FakeConnection::new();
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let connector = FakeConnector::new([gated(&gate, open(&connection))]);
        let (sleeper, _) = RecordingSleeper::new();
        let event_log = Arc::new(EventLog::new(64));
        let supervisor = test_supervisor(
            pool.clone(),
            dir.path().to_path_buf(),
            connector.clone(),
            sleeper,
            event_log.clone(),
        );
        let secret = "delete-inflight-secret";
        let record = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, None),
                Some(secret),
            )
            .await
            .unwrap();
        wait_until("the connect attempt to be in flight", || {
            connector.calls() == 1
        })
        .await;
        let credentials = RemoteCredentialStore::new(dir.path().to_path_buf());
        assert!(credentials.contains_password(record.id.as_str()).unwrap());
        assert!(record.has_password);
        assert!(supervisor.connection(record.id.as_str()).is_none());

        let mut events = event_log.subscribe();
        let outcome = supervisor.delete_host(&record.id).await.unwrap();
        assert!(outcome.record.deleted_at.is_some());
        assert!(!outcome.record.has_password);
        assert!(outcome.credential_removed);
        assert_eq!(connector.dropped(), 1);
        assert_eq!(
            supervisor.status(record.id.as_str()),
            RemoteHostStatus::Disconnected
        );
        assert!(supervisor.connection(record.id.as_str()).is_none());
        assert!(credentials
            .load_password(record.id.as_str())
            .unwrap()
            .is_none());
        assert!(!credentials.contains_password(record.id.as_str()).unwrap());
        let store = RemoteHostStore::new(pool);
        assert!(store.get_active(&record.id).await.unwrap().is_none());
        assert!(store
            .get_any(&record.id)
            .await
            .unwrap()
            .expect("tombstone survives")
            .deleted_at
            .is_some());

        gate.add_permits(1);
        let mut removed = false;
        while let Ok(envelope) = events.try_recv() {
            match envelope.payload {
                CoreEvent::RemoteHostRemoved { host_id } => {
                    assert_eq!(host_id, record.id.as_str());
                    removed = true;
                }
                CoreEvent::RemoteHostStatusChanged { host_id, .. } => {
                    panic!("removed host published a status change for {host_id}");
                }
                _ => {}
            }
        }
        assert!(removed, "delete must publish a removal event");
        assert_eq!(connector.calls(), 1);
        assert_eq!(connector.dropped(), 1);
        assert!(supervisor.connection(record.id.as_str()).is_none());
        assert_eq!(connection.shutdowns(), 0);
        assert_eq!(
            supervisor.status(record.id.as_str()),
            RemoteHostStatus::Disconnected
        );
    }

    #[tokio::test]
    async fn stale_generations_cannot_install_connections_or_overwrite_status() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let held = FakeConnection::new();
        let connector = FakeConnector::new([gated(
            &Arc::new(tokio::sync::Semaphore::new(0)),
            open(&held),
        )]);
        let (sleeper, _) = RecordingSleeper::new();
        let supervisor = test_supervisor(
            pool,
            dir.path().to_path_buf(),
            connector,
            sleeper,
            Arc::new(EventLog::new(64)),
        );
        let record = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, None),
                None,
            )
            .await
            .unwrap();
        let host_id = record.id.as_str().to_string();
        let generation = {
            let state = supervisor.inner.state.lock();
            state.get(&host_id).expect("runtime registered").generation
        };
        let stale = generation.wrapping_sub(1);
        let held_dyn: Arc<dyn RemoteNodeConnection> = held.clone();

        assert!(!supervisor
            .inner
            .install_connection_if_current(&host_id, stale, &held_dyn));
        assert!(!supervisor.inner.set_status_if_current(
            &host_id,
            stale,
            RemoteHostStatus::Connected,
            Vec::new()
        ));
        assert_eq!(supervisor.status(&host_id), RemoteHostStatus::Disconnected);
        assert!(supervisor.connection(&host_id).is_none());

        assert!(supervisor
            .inner
            .install_connection_if_current(&host_id, generation, &held_dyn));
        assert!(supervisor.inner.set_status_if_current(
            &host_id,
            generation,
            RemoteHostStatus::Connected,
            Vec::new()
        ));
        assert!(!supervisor.inner.set_status_if_current(
            &host_id,
            generation,
            RemoteHostStatus::Connected,
            Vec::new()
        ));
        assert!(!supervisor.inner.set_status_if_current(
            &host_id,
            stale,
            RemoteHostStatus::Error(RemoteFailureCode::AuthFailed),
            Vec::new()
        ));
        assert_eq!(supervisor.status(&host_id), RemoteHostStatus::Connected);

        supervisor
            .inner
            .clear_connection_if_current(&host_id, stale);
        assert!(supervisor.connection(&host_id).is_some());
        supervisor
            .inner
            .clear_connection_if_current(&host_id, generation);
        assert!(supervisor.connection(&host_id).is_none());

        supervisor.shutdown().await;
        assert_eq!(supervisor.status(&host_id), RemoteHostStatus::Disconnected);
    }

    #[tokio::test]
    async fn re_adding_the_same_endpoint_replaces_the_worker_without_overlapping_connects() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let first = FakeConnection::new();
        let second = FakeConnection::new();
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let connector = FakeConnector::new([gated(&gate, open(&first)), open(&second)]);
        let (sleeper, _) = RecordingSleeper::new();
        let supervisor = test_supervisor(
            pool,
            dir.path().to_path_buf(),
            connector.clone(),
            sleeper,
            Arc::new(EventLog::new(64)),
        );
        let original = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, Some("deploy")),
                None,
            )
            .await
            .unwrap();
        wait_until("the first connect to be blocked", || connector.calls() == 1).await;

        let renamed = supervisor
            .add_host(
                &host_input("Renamed box", "Builder.Example.COM", 2222, Some("deploy")),
                None,
            )
            .await
            .unwrap();
        assert_eq!(renamed.id, original.id);
        assert_eq!(renamed.display_name, "Renamed box");
        wait_until("the replacement worker to connect", || {
            connector.calls() == 2
                && supervisor.status(original.id.as_str()) == RemoteHostStatus::Connected
        })
        .await;
        assert_eq!(connector.dropped(), 1);
        assert_eq!(connector.max_in_flight(), 1);
        assert_eq!(first.shutdowns(), 0);
        let second_dyn: Arc<dyn RemoteNodeConnection> = second.clone();
        assert!(Arc::ptr_eq(
            &supervisor
                .connection(original.id.as_str())
                .expect("replacement connection"),
            &second_dyn
        ));

        let summaries = supervisor.list_summaries().await.unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].host_id, original.id.as_str());
        assert_eq!(summaries[0].display_name, "Renamed box");
        assert_eq!(summaries[0].status, "connected");

        supervisor.shutdown().await;
        assert_eq!(second.shutdowns(), 1);
    }

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn omitted_password_preserves_the_flag_and_tombstone_revival_drops_it() {
        let _env = EnvGuard::with_master_key("unit-test-remote-hosts-password-key");
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let connections = [
            FakeConnection::new(),
            FakeConnection::new(),
            FakeConnection::new(),
        ];
        let connector = FakeConnector::new(connections.iter().map(open));
        let (sleeper, _) = RecordingSleeper::new();
        let supervisor = test_supervisor(
            pool.clone(),
            dir.path().to_path_buf(),
            connector.clone(),
            sleeper,
            Arc::new(EventLog::new(64)),
        );
        let credentials = RemoteCredentialStore::new(dir.path().to_path_buf());
        let secret = "persisted-host-secret";
        let original = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, None),
                Some(secret),
            )
            .await
            .unwrap();
        assert!(original.has_password);
        wait_until("the first worker to load the password", || {
            connector.calls() == 1
        })
        .await;
        assert_eq!(connector.password_at(0).as_deref(), Some(secret));
        assert_eq!(
            credentials
                .load_password(original.id.as_str())
                .unwrap()
                .as_deref(),
            Some(secret)
        );

        let kept = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, None),
                None,
            )
            .await
            .unwrap();
        assert_eq!(kept.id, original.id);
        assert!(kept.has_password);
        wait_until("the second worker to load the password", || {
            connector.calls() == 2
        })
        .await;
        assert_eq!(connector.password_at(1).as_deref(), Some(secret));
        assert_eq!(
            credentials
                .load_password(original.id.as_str())
                .unwrap()
                .as_deref(),
            Some(secret)
        );

        let removed = supervisor.delete_host(&original.id).await.unwrap();
        assert!(removed.credential_removed);
        assert!(!removed.record.has_password);
        assert!(credentials
            .load_password(original.id.as_str())
            .unwrap()
            .is_none());

        let revived = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, None),
                None,
            )
            .await
            .unwrap();
        assert_eq!(revived.id, original.id);
        assert!(!revived.has_password);
        assert!(revived.deleted_at.is_none());
        wait_until("the revived worker to connect", || connector.calls() == 3).await;
        assert_eq!(connector.password_at(2), None);
        let store = RemoteHostStore::new(pool);
        let active = store.list_active().await.unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, original.id);

        supervisor.shutdown().await;
        assert_eq!(connections[0].shutdowns(), 1);
        assert_eq!(connections[1].shutdowns(), 1);
        assert_eq!(connections[2].shutdowns(), 1);
    }

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn credential_store_failure_rolls_back_new_rows_and_tombstone_revivals() {
        let env = EnvGuard::clean();
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, b"file").unwrap();
        env.set("CODEGG_MASTER_KEY_FILE", &blocker.join("master.key"));
        let pool = in_memory_pool().await;
        let data_dir = dir.path().join("data");
        let connector = FakeConnector::new(Vec::<Step>::new());
        let (sleeper, _) = RecordingSleeper::new();
        let supervisor = test_supervisor(
            pool.clone(),
            data_dir.clone(),
            connector,
            sleeper,
            Arc::new(EventLog::new(64)),
        );
        let store = RemoteHostStore::new(pool);
        let credentials = RemoteCredentialStore::new(data_dir);

        let error = supervisor
            .add_host(
                &host_input("Build box", "builder.example.com", 2222, None),
                Some("new-host-secret"),
            )
            .await
            .expect_err("credential failure must reject the add");
        assert!(matches!(error, RemoteHostSupervisorError::PasswordStore));
        assert!(store.list_all().await.unwrap().is_empty());
        assert!(!credentials.contains_password("rh_missing").unwrap());

        let active = store
            .upsert(
                &host_input("Active box", "active.example.com", 22, None),
                true,
            )
            .await
            .unwrap();
        let tombstoned = store
            .upsert(&host_input("Tomb box", "tomb.example.com", 22, None), true)
            .await
            .unwrap();
        store
            .delete(&tombstoned.id)
            .await
            .unwrap()
            .expect("tombstone written");
        let before_tombstone = store
            .get_any(&tombstoned.id)
            .await
            .unwrap()
            .expect("tombstone row");

        let error = supervisor
            .add_host(
                &host_input("Active box renamed", "active.example.com", 22, None),
                Some("active-secret"),
            )
            .await
            .expect_err("credential failure must reject the update");
        assert!(matches!(error, RemoteHostSupervisorError::PasswordStore));
        assert_eq!(
            store.get_any(&active.id).await.unwrap(),
            Some(active.clone())
        );

        let error = supervisor
            .add_host(
                &host_input("Tomb box", "tomb.example.com", 22, None),
                Some("revive-secret"),
            )
            .await
            .expect_err("credential failure must reject the revival");
        assert!(matches!(error, RemoteHostSupervisorError::PasswordStore));
        assert!(store.get_active(&tombstoned.id).await.unwrap().is_none());
        assert_eq!(
            store.get_any(&tombstoned.id).await.unwrap(),
            Some(before_tombstone)
        );
        assert!(!credentials.contains_password(active.id.as_str()).unwrap());
        assert!(!credentials
            .contains_password(tombstoned.id.as_str())
            .unwrap());
    }

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn handler_add_list_delete_round_trip_and_audit_without_passwords() {
        let _env = EnvGuard::with_master_key("unit-test-remote-hosts-handler-key");
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connection = FakeConnection::new();
        let connector = FakeConnector::new([open(&connection)]);
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let secret = "handler-add-secret";

        let added = send_request(
            &daemon,
            "req-host-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto(
                    "Build box",
                    "builder.example.com",
                    2222,
                    Some("deploy"),
                    Some(secret),
                ),
            },
        )
        .await;
        let summary = match added {
            CoreResponse::RemoteHostAdded { host } => host,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        assert_eq!(summary.display_name, "Build box");
        assert_eq!(summary.host, "builder.example.com");
        assert_eq!(summary.port, 2222);
        assert_eq!(summary.user.as_deref(), Some("deploy"));
        assert_eq!(summary.config_source, "codegg");
        assert!(summary.has_password);
        assert_eq!(summary.status, "disconnected");
        assert_eq!(summary.status_detail, None);
        let encoded = serde_json::to_value(&summary).expect("summary encodes");
        assert!(encoded.get("password").is_none());
        assert_eq!(encoded["has_password"].as_bool(), Some(true));
        assert!(!encoded.to_string().contains(secret));
        let host_id = summary.host_id.clone();
        let credentials = RemoteCredentialStore::new(data_dir.clone());
        assert_eq!(
            credentials.load_password(&host_id).unwrap().as_deref(),
            Some(secret)
        );
        wait_until("the handler-added host to connect", || {
            daemon.remote_hosts.status(&host_id) == RemoteHostStatus::Connected
        })
        .await;

        let listed = send_request(&daemon, "req-host-list", CoreRequest::RemoteHostList).await;
        let hosts = match listed {
            CoreResponse::RemoteHostList { hosts } => hosts,
            other => panic!("expected a remote host list, got {other:?}"),
        };
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].host_id, host_id);
        assert!(hosts[0].has_password);
        assert_eq!(hosts[0].status, "connected");
        assert!(!serde_json::to_string(&hosts[0]).unwrap().contains(secret));

        let deleted = send_request(
            &daemon,
            "req-host-delete",
            CoreRequest::RemoteHostDelete {
                host_id: host_id.clone(),
            },
        )
        .await;
        match deleted {
            CoreResponse::RemoteHostDeleted { host_id: removed } => assert_eq!(removed, host_id),
            other => panic!("expected a deleted acknowledgment, got {other:?}"),
        }
        assert!(!credentials.contains_password(&host_id).unwrap());
        assert_eq!(connection.shutdowns(), 1);

        let after = send_request(&daemon, "req-host-list-after", CoreRequest::RemoteHostList).await;
        match after {
            CoreResponse::RemoteHostList { hosts } => assert!(hosts.is_empty()),
            other => panic!("expected an empty host list, got {other:?}"),
        }

        let page = AuditStore::new(pool)
            .query(&AuditQueryFilter::new(None))
            .await
            .expect("query audit rows");
        assert_eq!(page.events.len(), 2);
        assert_eq!(page.events[0].action, "config_change");
        assert_eq!(page.events[0].correlation_id, "req-host-add");
        assert_eq!(
            page.events[0]
                .metadata
                .get("host.operation")
                .map(String::as_str),
            Some("host.add")
        );
        assert_eq!(
            page.events[0]
                .metadata
                .get("host.outcome")
                .map(String::as_str),
            Some("added")
        );
        assert_eq!(
            page.events[0].metadata.get("host.id").map(String::as_str),
            Some(host_id.as_str())
        );
        assert_eq!(
            page.events[0]
                .metadata
                .get("host.auth_fallback")
                .map(String::as_str),
            Some("true")
        );
        assert_eq!(
            page.events[0]
                .metadata
                .get("decision.outcome")
                .map(String::as_str),
            Some("allow")
        );
        assert_eq!(page.events[1].correlation_id, "req-host-delete");
        assert_eq!(
            page.events[1]
                .metadata
                .get("host.operation")
                .map(String::as_str),
            Some("host.delete")
        );
        assert_eq!(
            page.events[1]
                .metadata
                .get("host.outcome")
                .map(String::as_str),
            Some("deleted")
        );
        assert_eq!(
            page.events[1]
                .metadata
                .get("host.auth_record_removed")
                .map(String::as_str),
            Some("true")
        );
        assert_eq!(
            page.events[1]
                .metadata
                .get("host.status")
                .map(String::as_str),
            Some("disconnected")
        );
        for event in &page.events {
            assert!(event.metadata.values().all(|value| !value.contains(secret)));
        }
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn handler_connect_requests_force_connection_and_reports_unknown_hosts() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connector = FakeConnector::new(Vec::<Step>::new());
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);

        let added = send_request(
            &daemon,
            "req-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 2222, None, None),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        let connected = send_request(
            &daemon,
            "req-connect",
            CoreRequest::RemoteHostConnect {
                host_id: host_id.clone(),
            },
        )
        .await;
        match connected {
            CoreResponse::RemoteHostConnectRequested { host_id: requested } => {
                assert_eq!(requested, host_id)
            }
            other => panic!("expected a force connect acknowledgment, got {other:?}"),
        }

        let unknown = RemoteHostRef::parse("rh_unknownhost").expect("valid unknown host id");
        let response = send_request(
            &daemon,
            "req-connect-unknown",
            CoreRequest::RemoteHostConnect {
                host_id: unknown.as_str().to_string(),
            },
        )
        .await;
        assert_eq!(error_response(&response).0, "remote_host_not_found");
        let response = send_request(
            &daemon,
            "req-connect-invalid",
            CoreRequest::RemoteHostConnect {
                host_id: "not a host id".to_string(),
            },
        )
        .await;
        assert_eq!(error_response(&response).0, "remote_host_invalid");
        let response = send_request(
            &daemon,
            "req-delete-unknown",
            CoreRequest::RemoteHostDelete {
                host_id: unknown.as_str().to_string(),
            },
        )
        .await;
        assert_eq!(error_response(&response).0, "remote_host_not_found");
        let response = send_request(
            &daemon,
            "req-delete-invalid",
            CoreRequest::RemoteHostDelete {
                host_id: "bad/id".to_string(),
            },
        )
        .await;
        assert_eq!(error_response(&response).0, "remote_host_invalid");

        let page = AuditStore::new(pool)
            .query(&AuditQueryFilter::new(None))
            .await
            .expect("query audit rows");
        let observed: Vec<(&str, &str)> = page
            .events
            .iter()
            .map(|event| {
                (
                    event
                        .metadata
                        .get("host.operation")
                        .map(String::as_str)
                        .unwrap_or("missing"),
                    event
                        .metadata
                        .get("host.outcome")
                        .map(String::as_str)
                        .unwrap_or("missing"),
                )
            })
            .collect();
        assert_eq!(
            observed,
            vec![
                ("host.add", "added"),
                ("host.connect", "requested"),
                ("host.connect", "not_found"),
                ("host.connect", "invalid"),
                ("host.delete", "not_found"),
                ("host.delete", "invalid"),
            ]
        );
        let errors: Vec<&str> = page
            .events
            .iter()
            .filter_map(|event| event.metadata.get("error.code").map(String::as_str))
            .collect();
        assert_eq!(
            errors,
            vec![
                "remote_host_not_found",
                "remote_host_invalid",
                "remote_host_not_found",
                "remote_host_invalid",
            ]
        );
        daemon.remote_hosts.shutdown().await;
    }

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn handler_rejects_invalid_add_inputs_and_audits_only_redacted_codes() {
        let _env = EnvGuard::with_master_key("unit-test-remote-hosts-validation-key");
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connector = FakeConnector::new(Vec::<Step>::new());
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);

        let raw_password = serde_json::from_value::<RemoteHostAddRequestDto>(serde_json::json!({
            "display_name": "Build box",
            "host": "builder.example.com",
            "port": 22,
            "user": null,
            "config_source": "codegg",
            "identity_kind": null,
            "identity_path": null,
            "node_binary": null,
            "password": "bad-control-secret\nline",
        }))
        .expect("raw password deserializes before handler revalidation");

        let secrets = [
            "invalid-host-secret",
            "config-secret",
            "kind-mismatch-secret",
            "unknown-kind-secret",
            "blank-path-secret",
            "user-metachar-secret",
            "bad-binary-secret",
            "bad-control-secret",
        ];
        let cases: Vec<(CoreRequest, &str)> = vec![
            (
                CoreRequest::RemoteHostAdd {
                    request: add_dto(
                        "Build box",
                        "-oProxyCommand=evil",
                        22,
                        None,
                        Some(secrets[0]),
                    ),
                },
                "remote_host_invalid",
            ),
            (
                CoreRequest::RemoteHostAdd {
                    request: {
                        let mut dto = add_dto(
                            "Build box",
                            "builder.example.com",
                            22,
                            None,
                            Some(secrets[1]),
                        );
                        dto.config_source = "bogus".to_string();
                        dto
                    },
                },
                "remote_host_invalid",
            ),
            (
                CoreRequest::RemoteHostAdd {
                    request: {
                        let mut dto = add_dto(
                            "Build box",
                            "builder.example.com",
                            22,
                            None,
                            Some(secrets[2]),
                        );
                        dto.identity_kind = Some("file".to_string());
                        dto
                    },
                },
                "remote_host_invalid",
            ),
            (
                CoreRequest::RemoteHostAdd {
                    request: {
                        let mut dto = add_dto(
                            "Build box",
                            "builder.example.com",
                            22,
                            None,
                            Some(secrets[3]),
                        );
                        dto.identity_kind = Some("telepathy".to_string());
                        dto.identity_path = Some("/keys/build".to_string());
                        dto
                    },
                },
                "remote_host_invalid",
            ),
            (
                CoreRequest::RemoteHostAdd {
                    request: {
                        let mut dto = add_dto(
                            "Build box",
                            "builder.example.com",
                            22,
                            None,
                            Some(secrets[4]),
                        );
                        dto.identity_kind = Some("file".to_string());
                        dto.identity_path = Some("   ".to_string());
                        dto
                    },
                },
                "remote_host_invalid",
            ),
            (
                CoreRequest::RemoteHostAdd {
                    request: add_dto(
                        "Build box",
                        "builder.example.com",
                        22,
                        Some("root;id"),
                        Some(secrets[5]),
                    ),
                },
                "remote_host_invalid",
            ),
            (
                CoreRequest::RemoteHostAdd {
                    request: {
                        let mut dto = add_dto(
                            "Build box",
                            "builder.example.com",
                            22,
                            None,
                            Some(secrets[6]),
                        );
                        dto.node_binary = Some("/usr/bin/codegg;rm -rf /".to_string());
                        dto
                    },
                },
                "remote_host_invalid",
            ),
            (
                CoreRequest::RemoteHostAdd {
                    request: raw_password,
                },
                "remote_host_invalid_credential",
            ),
        ];
        let case_count = cases.len();
        let mut expected_error_codes: Vec<&str> = Vec::new();
        for (index, (request, expected)) in cases.into_iter().enumerate() {
            let request_id = format!("req-invalid-{index}");
            let response = send_request(&daemon, &request_id, request).await;
            let (code, _) = error_response(&response);
            assert_eq!(code, expected, "case {index}");
            let encoded = serde_json::to_string(&response).expect("response encodes");
            assert!(!encoded.contains("secret"), "case {index} echoed a secret");
            expected_error_codes.push(expected);
        }

        let page = AuditStore::new(pool.clone())
            .query(&AuditQueryFilter::new(None))
            .await
            .expect("query audit rows");
        assert_eq!(page.events.len(), case_count);
        let audit_error_codes: Vec<&str> = page
            .events
            .iter()
            .filter_map(|event| event.metadata.get("error.code").map(String::as_str))
            .collect();
        assert_eq!(audit_error_codes, expected_error_codes);
        for (index, event) in page.events.iter().enumerate() {
            assert_eq!(event.action, "config_change");
            assert_eq!(
                event.metadata.get("host.operation").map(String::as_str),
                Some("host.add")
            );
            assert_eq!(
                event.metadata.get("host.outcome").map(String::as_str),
                Some("invalid"),
                "case {index}"
            );
            for value in event.metadata.values() {
                for secret in secrets {
                    assert!(
                        !value.contains(secret),
                        "case {index} leaked a secret into audit metadata"
                    );
                }
            }
        }
        let store = RemoteHostStore::new(pool);
        assert!(store.list_all().await.unwrap().is_empty());
        assert!(!RemoteCredentialStore::new(data_dir).path().exists());
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn repos_panel_snapshot_carries_remote_host_groups_with_live_status() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connection = FakeConnection::new();
        let connector = FakeConnector::new([open(&connection)]);
        let sleeper: Arc<dyn RetrySleeper> = RecordingSleeper::new().0;
        let daemon = test_daemon(pool, &data_dir, connector, sleeper);
        let added = send_request(
            &daemon,
            "req-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto(
                    "Build box",
                    "builder.example.com",
                    2222,
                    Some("deploy"),
                    None,
                ),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        wait_until("the host to connect", || {
            daemon.remote_hosts.status(&host_id) == RemoteHostStatus::Connected
        })
        .await;

        let snapshot = daemon
            .repos_panel_snapshot()
            .await
            .expect("repos panel snapshot");
        assert_eq!(snapshot.remote_hosts.len(), 1);
        let group = &snapshot.remote_hosts[0];
        assert_eq!(group.host_id, host_id);
        assert_eq!(group.label, "Build box");
        assert_eq!(group.status, "connected");
        assert_eq!(group.status_detail, None);
        assert!(group.repos.is_empty());
        assert!(snapshot.repositories.is_empty());

        let deleted = send_request(
            &daemon,
            "req-delete",
            CoreRequest::RemoteHostDelete {
                host_id: host_id.clone(),
            },
        )
        .await;
        assert!(matches!(deleted, CoreResponse::RemoteHostDeleted { .. }));
        let snapshot = daemon
            .repos_panel_snapshot()
            .await
            .expect("repos panel snapshot after delete");
        assert!(snapshot.remote_hosts.is_empty());
        assert!(snapshot.repositories.is_empty());
        assert!(snapshot.generation > 1);
        assert_eq!(connection.shutdowns(), 1);
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn team_principals_fail_closed_for_remote_host_requests() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connector = FakeConnector::new(Vec::<Step>::new());
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let principal = codegg_core::identity::PrincipalId::parse("unregistered-remote")
            .expect("valid principal id");
        daemon.clients.register_with_principal(
            "remote-client".to_string(),
            principal.as_str().to_string(),
            None,
            codegg_core::transport_auth::AuthenticatedPrincipal::reconstructed(
                principal,
                codegg_core::team::PrincipalKind::Human,
                codegg_core::transport_auth::AuthMethod::PersonalToken,
                codegg_core::transport_auth::TransportClass::AuthenticatedRemote,
                "remote-client",
            ),
        );
        let secret = "denied-add-secret";
        let add = send_request_for_client(
            &daemon,
            "req-denied-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, None, Some(secret)),
            },
            "remote-client",
        )
        .await;
        assert_eq!(error_response(&add).0, "authorization_principal_inactive");
        assert!(!serde_json::to_string(&add)
            .expect("response encodes")
            .contains(secret));
        let list = send_request_for_client(
            &daemon,
            "req-denied-list",
            CoreRequest::RemoteHostList,
            "remote-client",
        )
        .await;
        assert_eq!(error_response(&list).0, "authorization_principal_inactive");
        let register = send_request_for_client(
            &daemon,
            "req-denied-register",
            register_remote_request("rh_123", "/srv/project"),
            "remote-client",
        )
        .await;
        assert_eq!(
            error_response(&register).0,
            "authorization_principal_inactive"
        );
        let store = RemoteHostStore::new(pool);
        assert!(store.list_all().await.unwrap().is_empty());
        assert!(!RemoteCredentialStore::new(data_dir).path().exists());
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn poolless_daemon_reports_remote_host_storage_as_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let deps =
            CoreRuntimeDeps::new(None, None, None).with_daemon_data_root(dir.path().to_path_buf());
        let daemon = CoreDaemon::with_deps(deps);
        for request in [
            CoreRequest::RemoteHostList,
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, None, None),
            },
            CoreRequest::RemoteHostDelete {
                host_id: "rh_123".to_string(),
            },
            CoreRequest::RemoteHostConnect {
                host_id: "rh_123".to_string(),
            },
            CoreRequest::WorkspaceRegisterRemote {
                request: WorkspaceRegisterRemoteRequestDto {
                    host_id: "rh_123".to_string(),
                    root: "/srv/project".to_string(),
                },
            },
        ] {
            let response = send_request(&daemon, "req-unavailable", request).await;
            assert_eq!(error_response(&response).0, "remote_hosts_unavailable");
        }
    }

    fn attach_result(canonical_root: &str) -> Value {
        serde_json::to_value(AttachResult {
            canonical_root: canonical_root.to_string(),
            working_directory: canonical_root.to_string(),
            tool_count: 3,
            requested_isolation: codegg_node_protocol::IsolationProfile::ReadOnly,
            obtained_isolation: codegg_node_protocol::IsolationFacts {
                backend: "none".to_string(),
                abi: None,
                guarantees: Vec::new(),
                limits: Vec::new(),
            },
            tools: Vec::new(),
        })
        .expect("attach result serializes")
    }

    #[tokio::test]
    async fn attach_workspace_caches_tool_metadata_for_session_lookup() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connection = FakeConnection::new();
        let descriptor = codegg_node_protocol::RemoteToolDescriptor {
            name: "read".to_string(),
            description: "read tool".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"path": {"type": "string"}}
            }),
            category: "read_only".to_string(),
            remote_class: "forwarded".to_string(),
            contract: None,
            expose_in_definitions: true,
            defer_loading: false,
            has_functional_backend: true,
        };
        let result = serde_json::to_value(AttachResult {
            canonical_root: "/srv/project".to_string(),
            working_directory: "/srv/project".to_string(),
            tool_count: 1,
            requested_isolation: codegg_node_protocol::IsolationProfile::WorkspaceWrite,
            obtained_isolation: codegg_node_protocol::IsolationFacts {
                backend: "none".to_string(),
                abi: None,
                guarantees: Vec::new(),
                limits: Vec::new(),
            },
            tools: vec![descriptor],
        })
        .expect("attach result");
        connection.queue_attach(Ok(result));
        let connector = FakeConnector::new([open(&connection)]);
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let added = send_request(
            &daemon,
            "req-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, None, None),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        wait_until("the host to connect", || {
            daemon.remote_hosts.status(&host_id) == RemoteHostStatus::Connected
        })
        .await;
        let host = RemoteHostRef::parse(&host_id).expect("host ref");
        let root = TargetRoot::new("/srv/project").expect("root");
        let attachment = daemon
            .remote_hosts
            .attach_workspace(&host, &root)
            .await
            .expect("attach workspace");
        assert_eq!(attachment.host_id, host_id);
        assert_eq!(attachment.canonical_root.as_str(), "/srv/project");
        assert_eq!(attachment.tool_count, 1);
        assert_eq!(attachment.tools.len(), 1);
        assert_eq!(attachment.tools[0].name, "read");
        assert_eq!(attachment.tools[0].remote_class, "forwarded");
        let cached = daemon
            .remote_hosts
            .cached_attachment(&host_id, "/srv/project")
            .expect("cached attachment");
        assert_eq!(cached.tools, attachment.tools);
        assert!(daemon
            .remote_hosts
            .cached_attachment(&host_id, "/srv/other")
            .is_none());
        daemon.remote_hosts.shutdown().await;
        assert!(daemon
            .remote_hosts
            .cached_attachment(&host_id, "/srv/project")
            .is_none());
    }

    fn register_remote_request(host_id: &str, root: &str) -> CoreRequest {
        CoreRequest::WorkspaceRegisterRemote {
            request: WorkspaceRegisterRemoteRequestDto {
                host_id: host_id.to_string(),
                root: root.to_string(),
            },
        }
    }

    #[tokio::test]
    async fn handler_registers_remote_workspace_and_project_after_node_attach() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connection = FakeConnection::new();
        connection.queue_attach(Ok(attach_result("/srv/project")));
        connection.queue_attach(Ok(attach_result("/srv/project")));
        let connector = FakeConnector::new([open(&connection)]);
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let added = send_request(
            &daemon,
            "req-remote-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, Some("deploy"), None),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        wait_until("the host to connect", || {
            daemon.remote_hosts.status(&host_id) == RemoteHostStatus::Connected
        })
        .await;

        let response = send_request(
            &daemon,
            "req-remote-register",
            register_remote_request(&host_id, "/srv/project/"),
        )
        .await;
        let (workspace, project) = match response {
            CoreResponse::WorkspaceRegisteredRemote { workspace, project } => (workspace, project),
            other => panic!("expected remote registration, got {other:?}"),
        };
        assert_eq!(workspace.target_kind, "ssh");
        assert_eq!(workspace.remote_host_id.as_deref(), Some(host_id.as_str()));
        assert_eq!(workspace.remote_root.as_deref(), Some("/srv/project"));
        assert_eq!(workspace.canonical_root, "");
        assert_eq!(workspace.display_name, "project");
        assert_eq!(project.registration_source, "remote-registration");
        assert_eq!(project.lifecycle, "active");

        let attach_calls: Vec<Value> = connection
            .requests()
            .into_iter()
            .filter(|(method, _)| method == "attach")
            .map(|(_, params)| params)
            .collect();
        assert_eq!(attach_calls.len(), 1);
        assert_eq!(attach_calls[0]["root"], "/srv/project/");

        let row =
            sqlx::query("SELECT target_kind, host_ref, canonical_root FROM workspace WHERE id = ?")
                .bind(&workspace.workspace_id)
                .fetch_one(&pool)
                .await
                .expect("workspace row");
        assert_eq!(row.get::<String, _>("target_kind"), "ssh");
        assert_eq!(row.get::<String, _>("host_ref"), host_id);
        assert_eq!(row.get::<String, _>("canonical_root"), "/srv/project");

        let locator = sqlx::query(
            "SELECT locator_kind, canonical_root, ssh_host, ssh_path FROM project_locator WHERE project_id = ?",
        )
        .bind(&project.project_id)
        .fetch_one(&pool)
        .await
        .expect("project locator row");
        assert_eq!(locator.get::<String, _>("locator_kind"), "ssh");
        assert_eq!(locator.get::<Option<String>, _>("canonical_root"), None);
        assert_eq!(locator.get::<String, _>("ssh_host"), host_id);
        assert_eq!(locator.get::<String, _>("ssh_path"), "/srv/project");

        let again = send_request(
            &daemon,
            "req-remote-register-again",
            register_remote_request(&host_id, "/srv/project"),
        )
        .await;
        let (again_workspace, again_project) = match again {
            CoreResponse::WorkspaceRegisteredRemote { workspace, project } => (workspace, project),
            other => panic!("expected remote registration, got {other:?}"),
        };
        assert_eq!(again_workspace.workspace_id, workspace.workspace_id);
        assert_eq!(again_project.project_id, project.project_id);
        let workspace_count: i64 = sqlx::query_scalar("SELECT count(*) FROM workspace")
            .fetch_one(&pool)
            .await
            .unwrap();
        let project_count: i64 = sqlx::query_scalar("SELECT count(*) FROM logical_project")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((workspace_count, project_count), (1, 1));

        let page = AuditStore::new(pool)
            .query(&AuditQueryFilter::new(None))
            .await
            .expect("query audit rows");
        let registration = page
            .events
            .iter()
            .find(|event| {
                event.correlation_id == "req-remote-register"
                    && event.metadata.get("host.operation").map(String::as_str)
                        == Some("workspace.register_remote")
            })
            .expect("registration audit row");
        assert_eq!(
            registration
                .metadata
                .get("host.outcome")
                .map(String::as_str),
            Some("registered")
        );
        assert_eq!(
            registration.metadata.get("host.id").map(String::as_str),
            Some(host_id.as_str())
        );
        assert_eq!(
            registration
                .metadata
                .get("workspace.id")
                .map(String::as_str),
            Some(workspace.workspace_id.as_str())
        );
        assert_eq!(
            registration.metadata.get("project.id").map(String::as_str),
            Some(project.project_id.as_str())
        );
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn remote_registration_refuses_unknown_invalid_root_disconnected_and_tombstoned() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connector = FakeConnector::new(Vec::<Step>::new());
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let unknown = send_request(
            &daemon,
            "req-unknown",
            register_remote_request("rh_unknownhost", "/srv/project"),
        )
        .await;
        assert_eq!(error_response(&unknown).0, "remote_host_not_found");
        let invalid = send_request(
            &daemon,
            "req-invalid-host",
            register_remote_request("not a host id", "/srv/project"),
        )
        .await;
        assert_eq!(error_response(&invalid).0, "remote_host_invalid");

        let added = send_request(
            &daemon,
            "req-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, None, None),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        let bad_root = send_request(
            &daemon,
            "req-bad-root",
            register_remote_request(&host_id, "relative/root"),
        )
        .await;
        assert_eq!(error_response(&bad_root).0, "remote_workspace_root_invalid");
        let disconnected = send_request(
            &daemon,
            "req-disconnected",
            register_remote_request(&host_id, "/srv/project"),
        )
        .await;
        assert_eq!(error_response(&disconnected).0, "remote_host_disconnected");

        let workspace_count: i64 = sqlx::query_scalar("SELECT count(*) FROM workspace")
            .fetch_one(&pool)
            .await
            .unwrap();
        let project_count: i64 = sqlx::query_scalar("SELECT count(*) FROM logical_project")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((workspace_count, project_count), (0, 0));

        let tombstoned = send_request(
            &daemon,
            "req-delete",
            CoreRequest::RemoteHostDelete {
                host_id: host_id.clone(),
            },
        )
        .await;
        assert!(matches!(tombstoned, CoreResponse::RemoteHostDeleted { .. }));
        let gone = send_request(
            &daemon,
            "req-tombstoned",
            register_remote_request(&host_id, "/srv/project"),
        )
        .await;
        assert_eq!(error_response(&gone).0, "remote_host_not_found");

        let page = AuditStore::new(pool)
            .query(&AuditQueryFilter::new(None))
            .await
            .expect("query audit rows");
        let observed: Vec<(&str, &str)> = page
            .events
            .iter()
            .filter(|event| {
                event.metadata.get("host.operation").map(String::as_str)
                    == Some("workspace.register_remote")
            })
            .map(|event| {
                (
                    event
                        .metadata
                        .get("host.outcome")
                        .map(String::as_str)
                        .unwrap_or("missing"),
                    event
                        .metadata
                        .get("error.code")
                        .map(String::as_str)
                        .unwrap_or("none"),
                )
            })
            .collect();
        assert_eq!(
            observed,
            vec![
                ("not_found", "remote_host_not_found"),
                ("invalid", "remote_host_invalid"),
                ("invalid", "remote_workspace_root_invalid"),
                ("unavailable", "remote_host_disconnected"),
                ("not_found", "remote_host_not_found"),
            ]
        );
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn remote_registration_maps_node_attach_refusals_and_invalid_responses() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connection = FakeConnection::new();
        let connector = FakeConnector::new([open(&connection)]);
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let added = send_request(
            &daemon,
            "req-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, None, None),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        wait_until("the host to connect", || {
            daemon.remote_hosts.status(&host_id) == RemoteHostStatus::Connected
        })
        .await;
        connection.queue_attach(Err(NodeClientError::Node(
            codegg_node_protocol::NodeError::new(ErrorClass::PathEscape, "escape"),
        )));
        let escape = send_request(
            &daemon,
            "req-escape",
            register_remote_request(&host_id, "/srv/../etc"),
        )
        .await;
        assert_eq!(error_response(&escape).0, "remote_path_escape");
        connection.queue_attach(Err(NodeClientError::Node(
            codegg_node_protocol::NodeError::new(ErrorClass::WorkspaceUnavailable, "missing"),
        )));
        let unavailable = send_request(
            &daemon,
            "req-unavailable",
            register_remote_request(&host_id, "/srv/missing"),
        )
        .await;
        assert_eq!(
            error_response(&unavailable).0,
            "remote_workspace_root_unavailable"
        );
        connection.queue_attach(Err(NodeClientError::Timeout));
        let timeout = send_request(
            &daemon,
            "req-timeout",
            register_remote_request(&host_id, "/srv/slow"),
        )
        .await;
        assert_eq!(error_response(&timeout).0, "remote_workspace_attach_failed");
        connection.queue_attach(Ok(serde_json::json!({ "canonical_root": "/srv/project" })));
        let malformed = send_request(
            &daemon,
            "req-malformed",
            register_remote_request(&host_id, "/srv/project"),
        )
        .await;
        assert_eq!(
            error_response(&malformed).0,
            "remote_workspace_attach_invalid_response"
        );
        connection.queue_attach(Ok(attach_result("relative/root")));
        let non_absolute = send_request(
            &daemon,
            "req-non-absolute",
            register_remote_request(&host_id, "/srv/project"),
        )
        .await;
        assert_eq!(
            error_response(&non_absolute).0,
            "remote_workspace_attach_invalid_response"
        );

        let workspace_count: i64 = sqlx::query_scalar("SELECT count(*) FROM workspace")
            .fetch_one(&pool)
            .await
            .unwrap();
        let project_count: i64 = sqlx::query_scalar("SELECT count(*) FROM logical_project")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((workspace_count, project_count), (0, 0));

        let page = AuditStore::new(pool)
            .query(&AuditQueryFilter::new(None))
            .await
            .expect("query audit rows");
        let observed: Vec<(&str, &str)> = page
            .events
            .iter()
            .filter(|event| {
                event.metadata.get("host.operation").map(String::as_str)
                    == Some("workspace.register_remote")
            })
            .map(|event| {
                (
                    event
                        .metadata
                        .get("host.outcome")
                        .map(String::as_str)
                        .unwrap_or("missing"),
                    event
                        .metadata
                        .get("error.code")
                        .map(String::as_str)
                        .unwrap_or("none"),
                )
            })
            .collect();
        assert_eq!(
            observed,
            vec![
                ("unavailable", "remote_path_escape"),
                ("failed", "remote_workspace_root_unavailable"),
                ("failed", "remote_workspace_attach_failed"),
                ("invalid", "remote_workspace_attach_invalid_response"),
                ("invalid", "remote_workspace_attach_invalid_response"),
            ]
        );
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn same_remote_root_on_two_hosts_registers_two_workspaces_and_survives_host_delete() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let first = FakeConnection::new();
        first.queue_attach(Ok(attach_result("/srv/project")));
        let second = FakeConnection::new();
        second.queue_attach(Ok(attach_result("/srv/project")));
        let revived = FakeConnection::new();
        revived.queue_attach(Ok(attach_result("/srv/project")));
        let connector = FakeConnector::new([open(&first), open(&second), open(&revived)]);
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let first_host = match send_request(
            &daemon,
            "req-add-first",
            CoreRequest::RemoteHostAdd {
                request: add_dto("First box", "first.example.com", 22, None, None),
            },
        )
        .await
        {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        let second_host = match send_request(
            &daemon,
            "req-add-second",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Second box", "second.example.com", 22, None, None),
            },
        )
        .await
        {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        wait_until("both hosts to connect", || {
            daemon.remote_hosts.status(&first_host) == RemoteHostStatus::Connected
                && daemon.remote_hosts.status(&second_host) == RemoteHostStatus::Connected
        })
        .await;
        let first_registration = send_request(
            &daemon,
            "req-register-first",
            register_remote_request(&first_host, "/srv/project"),
        )
        .await;
        let (first_workspace, first_project) = match first_registration {
            CoreResponse::WorkspaceRegisteredRemote { workspace, project } => (workspace, project),
            other => panic!("expected remote registration, got {other:?}"),
        };
        let second_registration = send_request(
            &daemon,
            "req-register-second",
            register_remote_request(&second_host, "/srv/project"),
        )
        .await;
        let (second_workspace, second_project) = match second_registration {
            CoreResponse::WorkspaceRegisteredRemote { workspace, project } => (workspace, project),
            other => panic!("expected remote registration, got {other:?}"),
        };
        assert_ne!(first_workspace.workspace_id, second_workspace.workspace_id);
        assert_ne!(first_project.project_id, second_project.project_id);
        assert_eq!(
            first_workspace.remote_host_id.as_deref(),
            Some(first_host.as_str())
        );
        assert_eq!(
            second_workspace.remote_host_id.as_deref(),
            Some(second_host.as_str())
        );
        assert_eq!(first_workspace.remote_root.as_deref(), Some("/srv/project"));
        assert_eq!(
            second_workspace.remote_root.as_deref(),
            Some("/srv/project")
        );

        let snapshot = daemon
            .repos_panel_snapshot()
            .await
            .expect("repos panel snapshot with remote repositories");
        assert!(
            snapshot.repositories.is_empty(),
            "remote projects must not appear in the local repository list"
        );
        assert_eq!(snapshot.remote_hosts.len(), 2);
        for (host_id, label, workspace_id, project_id) in [
            (
                &first_host,
                "First box",
                &first_workspace.workspace_id,
                &first_project.project_id,
            ),
            (
                &second_host,
                "Second box",
                &second_workspace.workspace_id,
                &second_project.project_id,
            ),
        ] {
            let group = snapshot
                .remote_hosts
                .iter()
                .find(|host| host.host_id == *host_id)
                .expect("host group present");
            assert_eq!(group.label, label);
            assert_eq!(group.repos.len(), 1);
            let repo = &group.repos[0];
            assert_eq!(repo.project_id, *project_id);
            assert_eq!(
                repo.root_workspace_id.as_deref(),
                Some(workspace_id.as_str())
            );
            assert_eq!(repo.kind, codegg_protocol::dto::RepoKindDto::Remote);
            assert_eq!(repo.remote_host_id.as_deref(), Some(host_id.as_str()));
            assert_eq!(repo.root, "/srv/project");
            assert_eq!(repo.label, "project");
            assert!(repo.sessions.is_empty());
        }

        let deleted = send_request(
            &daemon,
            "req-delete-first-host",
            CoreRequest::RemoteHostDelete {
                host_id: first_host.clone(),
            },
        )
        .await;
        assert!(matches!(deleted, CoreResponse::RemoteHostDeleted { .. }));
        let snapshot = daemon
            .repos_panel_snapshot()
            .await
            .expect("repos panel snapshot after host delete");
        assert!(
            snapshot.repositories.is_empty(),
            "tombstoning a host must not move its projects to the local list"
        );
        assert_eq!(snapshot.remote_hosts.len(), 1);
        assert_eq!(snapshot.remote_hosts[0].host_id, second_host);
        assert_eq!(snapshot.remote_hosts[0].repos.len(), 1);
        assert_eq!(
            snapshot.remote_hosts[0].repos[0].project_id,
            second_project.project_id
        );
        let catalog = codegg_core::project_catalog::ProjectCatalog::new(pool.clone());
        let still_bound = catalog
            .list_workspaces_for_project(
                &codegg_core::identity::ProjectId::parse(&first_project.project_id).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(still_bound.len(), 1);
        assert!(matches!(
            &still_bound[0].target,
            codegg_core::workspace::WorkspaceTarget::Ssh { host, root }
                if host.as_str() == first_host && root.as_str() == "/srv/project"
        ));
        let archived: Option<i64> =
            sqlx::query_scalar("SELECT time_archived FROM workspace WHERE id = ?")
                .bind(&first_workspace.workspace_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(archived, None);
        let project_archived: Option<i64> =
            sqlx::query_scalar("SELECT archived_at FROM logical_project WHERE id = ?")
                .bind(&first_project.project_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(project_archived, None);

        let restored_host = match send_request(
            &daemon,
            "req-readd-first",
            CoreRequest::RemoteHostAdd {
                request: add_dto("First box", "first.example.com", 22, None, None),
            },
        )
        .await
        {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a revived remote host summary, got {other:?}"),
        };
        assert_eq!(restored_host, first_host);
        wait_until("the revived host to reconnect", || {
            daemon.remote_hosts.status(&first_host) == RemoteHostStatus::Connected
        })
        .await;
        let snapshot = daemon
            .repos_panel_snapshot()
            .await
            .expect("repos panel snapshot after host re-add");
        assert_eq!(snapshot.remote_hosts.len(), 2);
        let revived_group = snapshot
            .remote_hosts
            .iter()
            .find(|host| host.host_id == first_host)
            .expect("readded host group present");
        assert_eq!(revived_group.repos.len(), 1);
        assert_eq!(revived_group.repos[0].project_id, first_project.project_id);
        assert_eq!(
            revived_group.repos[0].root_workspace_id.as_deref(),
            Some(first_workspace.workspace_id.as_str())
        );
        let re_registered = send_request(
            &daemon,
            "req-reregister-first",
            register_remote_request(&first_host, "/srv/project"),
        )
        .await;
        let (re_workspace, re_project) = match re_registered {
            CoreResponse::WorkspaceRegisteredRemote { workspace, project } => (workspace, project),
            other => panic!("expected remote registration after revive, got {other:?}"),
        };
        assert_eq!(re_workspace.workspace_id, first_workspace.workspace_id);
        assert_eq!(re_project.project_id, first_project.project_id);
        let workspace_total: i64 = sqlx::query_scalar("SELECT count(*) FROM workspace")
            .fetch_one(&pool)
            .await
            .unwrap();
        let project_total: i64 = sqlx::query_scalar("SELECT count(*) FROM logical_project")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((workspace_total, project_total), (2, 2));
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn attachment_reconnector_reattaches_on_a_fresh_connection_after_loss() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let first = FakeConnection::new();
        first.queue_attach(Ok(attach_result("/srv/project")));
        let second = FakeConnection::new();
        second.queue_attach(Ok(attach_result("/srv/project")));
        let connector = FakeConnector::new([open(&first), open(&second)]);
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let added = send_request(
            &daemon,
            "req-reconnect-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, None, None),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        wait_until("the host to connect", || {
            daemon.remote_hosts.status(&host_id) == RemoteHostStatus::Connected
        })
        .await;
        let host = RemoteHostRef::parse(&host_id).expect("host ref");
        let root = TargetRoot::new("/srv/project").expect("root");
        let attachment = daemon
            .remote_hosts
            .attach_workspace(&host, &root)
            .await
            .expect("initial attach");
        let stale = Arc::clone(&attachment.connection);
        let reconnector = attachment
            .reconnector
            .clone()
            .expect("attachment carries a reconnector");
        first.close(RemoteFailureCode::RemoteNodeLost);
        let second_dyn: Arc<dyn RemoteNodeConnection> = second.clone();
        let reattached = tokio::time::timeout(
            Duration::from_secs(5),
            reconnector.reconnect(&host_id, &root, &stale, Duration::from_secs(5)),
        )
        .await
        .expect("reconnect completes")
        .expect("reattach succeeds");
        assert!(
            Arc::ptr_eq(&reattached.connection, &second_dyn),
            "reattached workspace must bind the fresh connection"
        );
        assert_eq!(reattached.canonical_root.as_str(), "/srv/project");
        assert!(reattached.reconnector.is_some());
        let requests = second.requests();
        let attach = requests
            .iter()
            .find(|(method, _)| method == "attach")
            .expect("reattach RPC on the fresh connection");
        assert_eq!(attach.1["root"], "/srv/project");
        let cached = daemon
            .remote_hosts
            .cached_attachment(&host_id, "/srv/project")
            .expect("reattached workspace is cached");
        assert!(Arc::ptr_eq(&cached.connection, &second_dyn));
        daemon.remote_hosts.shutdown().await;
    }

    #[tokio::test]
    async fn repos_directory_requests_forward_to_the_node_and_map_typed_errors() {
        let pool = in_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let connection = FakeConnection::new();
        let connector = FakeConnector::new([open(&connection)]);
        let (sleeper, _) = RecordingSleeper::new();
        let daemon = test_daemon(pool.clone(), &data_dir, connector, sleeper);
        let added = send_request(
            &daemon,
            "req-dir-add",
            CoreRequest::RemoteHostAdd {
                request: add_dto("Build box", "builder.example.com", 22, None, None),
            },
        )
        .await;
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected a remote host summary, got {other:?}"),
        };
        wait_until("the host to connect", || {
            daemon.remote_hosts.status(&host_id) == RemoteHostStatus::Connected
        })
        .await;

        let listing = DirectoryListResult {
            path: "/srv/project".to_string(),
            parent: Some("/srv".to_string()),
            entries: vec![DirectoryEntry {
                name: "src".to_string(),
                path: "/srv/project/src".to_string(),
                is_dir: true,
            }],
            truncated: false,
        };
        connection.queue_response(
            "directory.list",
            Ok(serde_json::to_value(&listing).expect("listing")),
        );
        let response = send_request(
            &daemon,
            "req-dir-list",
            CoreRequest::ReposDirectoryList {
                path: Some("~".to_string()),
                host_id: Some(host_id.clone()),
            },
        )
        .await;
        let listing = match response {
            CoreResponse::ReposDirectoryList { listing } => listing,
            other => panic!("expected a remote listing, got {other:?}"),
        };
        assert_eq!(listing.host_id.as_deref(), Some(host_id.as_str()));
        assert_eq!(listing.path, "/srv/project");
        assert_eq!(listing.parent.as_deref(), Some("/srv"));
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "src");
        assert!(listing.entries[0].is_dir);
        assert!(!listing.truncated);

        let created = DirectoryCreateResult {
            entry: DirectoryEntry {
                name: "new".to_string(),
                path: "/srv/project/new".to_string(),
                is_dir: true,
            },
        };
        connection.queue_response(
            "directory.create",
            Ok(serde_json::to_value(&created).expect("created")),
        );
        let response = send_request(
            &daemon,
            "req-dir-create",
            CoreRequest::ReposDirectoryCreate {
                parent: "/srv/project".to_string(),
                name: "new".to_string(),
                host_id: Some(host_id.clone()),
            },
        )
        .await;
        match response {
            CoreResponse::ReposDirectoryCreated { entry } => {
                assert_eq!(entry.name, "new");
                assert_eq!(entry.path, "/srv/project/new");
                assert!(entry.is_dir);
            }
            other => panic!("expected a created directory, got {other:?}"),
        }
        let requests = connection.requests();
        let list_request = requests
            .iter()
            .find(|(method, _)| method == "directory.list")
            .expect("directory.list request");
        assert_eq!(list_request.1["path"], "~");
        let create_request = requests
            .iter()
            .find(|(method, _)| method == "directory.create")
            .expect("directory.create request");
        assert_eq!(create_request.1["parent"], "/srv/project");
        assert_eq!(create_request.1["name"], "new");

        let audit = AuditStore::new(pool.clone())
            .query(&AuditQueryFilter::new(None))
            .await
            .expect("query audit rows");
        let created_audit = audit
            .events
            .iter()
            .find(|event| event.correlation_id == "req-dir-create")
            .expect("remote directory creation audit row");
        assert_eq!(
            created_audit
                .metadata
                .get("remote.host_id")
                .map(String::as_str),
            Some(host_id.as_str())
        );
        assert_eq!(
            created_audit
                .metadata
                .get("repos.operation")
                .map(String::as_str),
            Some("repos.directory.create")
        );

        let before_invalid = connection.requests().len();
        let invalid = send_request(
            &daemon,
            "req-dir-invalid",
            CoreRequest::ReposDirectoryCreate {
                parent: "/srv/project".to_string(),
                name: "a/b".to_string(),
                host_id: Some(host_id.clone()),
            },
        )
        .await;
        assert_eq!(error_response(&invalid).0, "repos_directory_invalid_name");
        assert_eq!(connection.requests().len(), before_invalid);

        connection.queue_response(
            "directory.list",
            Err(NodeClientError::Node(codegg_node_protocol::NodeError::new(
                codegg_node_protocol::ErrorClass::NotFound,
                "directory not found",
            ))),
        );
        let missing = send_request(
            &daemon,
            "req-dir-missing",
            CoreRequest::ReposDirectoryList {
                path: Some("/srv/none".to_string()),
                host_id: Some(host_id.clone()),
            },
        )
        .await;
        assert_eq!(error_response(&missing).0, "repos_directory_not_found");

        let before_unknown = connection.requests().len();
        let unknown = send_request(
            &daemon,
            "req-dir-unknown",
            CoreRequest::ReposDirectoryList {
                path: None,
                host_id: Some("rh_missing".to_string()),
            },
        )
        .await;
        assert_eq!(error_response(&unknown).0, "remote_host_not_found");
        assert_eq!(connection.requests().len(), before_unknown);
        daemon.remote_hosts.shutdown().await;
    }
}
