//! Daemon-owned embedded Eggpass OAuth flows.
//!
//! The OAuth protocol primitives (PKCE/state validation, device polling,
//! authorization-code exchange, token refresh/revocation) live in the pinned
//! upstream `eggpass-auth` crate. This module owns the host side: in-memory
//! flow lifecycle, the localhost callback listener, connection provisioning
//! through the shared provider pipeline, and non-secret flow snapshots for the
//! frontend. Secrets never cross this boundary.

use crate::core::eggpool::{EggpoolError, ProviderConnectionProvisioner};
use codegg_protocol::provider::{OAuthFlowStateDto, ProviderConnectionScope, ProviderOAuthFlowDto};
use codegg_providers::{AuthError, OAuthProviderKind};
use eggpass_auth::{
    CancellationToken, Credentials, EggfetchClient, Error as EggpassError, OAuthClient,
    OAuthProviderConfig as EggpassProviderConfig, PendingAuthorization,
};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// How long a browser loopback sign-in may stay pending before it expires.
const LOOPBACK_FLOW_TIMEOUT: Duration = Duration::from_secs(600);
/// Bound on one callback HTTP request read.
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Bound on the complete HTTP request line + headers we will read.
const MAX_HTTP_REQUEST_BYTES: usize = 16 * 1024;
/// Bound on retained terminal flows (oldest terminal evicted first).
const MAX_RETAINED_FLOWS: usize = 64;
/// How long a terminal flow snapshot remains readable for late polls.
const TERMINAL_RETENTION: Duration = Duration::from_secs(600);
/// Bound on best-effort token revocation during connection deletion.
const REVOKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound on an OAuth error message surfaced through a flow snapshot.
const MAX_ERROR_MESSAGE_CHARS: usize = 300;

/// Factory for one provider OAuth profile. Production uses the pinned
/// eggpass-auth built-in profiles; tests inject local stub endpoints.
pub type OAuthProviderConfigFactory = Arc<
    dyn Fn(OAuthProviderKind, Option<&str>) -> Result<EggpassProviderConfig, AuthError>
        + Send
        + Sync,
>;

/// Typed, secret-free failure from starting or addressing an OAuth flow.
#[derive(Debug)]
pub enum OAuthFlowError {
    UnsupportedProvider(String),
    InvalidFlowId,
    FlowAlreadyExists(String),
    CredentialStoreUnavailable,
    Configuration(String),
    Start(String),
    NotFound(String),
}

impl OAuthFlowError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedProvider(_) => "unsupported_provider",
            Self::InvalidFlowId => "invalid_flow_id",
            Self::FlowAlreadyExists(_) => "oauth_flow_exists",
            Self::CredentialStoreUnavailable => "provider_connections_unavailable",
            Self::Configuration(_) => "oauth_configuration_invalid",
            Self::Start(_) => "oauth_start_failed",
            Self::NotFound(_) => "oauth_flow_not_found",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::UnsupportedProvider(provider_id) => {
                format!("Provider '{provider_id}' does not support OAuth sign-in")
            }
            Self::InvalidFlowId => "OAuth flow id is invalid".to_string(),
            Self::FlowAlreadyExists(flow_id) => {
                format!("OAuth flow '{flow_id}' already exists")
            }
            Self::CredentialStoreUnavailable => {
                "OAuth sign-in requires the daemon credential store".to_string()
            }
            Self::Configuration(message) => bounded_message(message),
            Self::Start(message) => bounded_message(message),
            Self::NotFound(flow_id) => format!("OAuth flow '{flow_id}' was not found"),
        }
    }

    fn from_config(error: AuthError) -> Self {
        Self::Configuration(error.to_string())
    }

    fn from_start(error: EggpassError) -> Self {
        match error {
            EggpassError::InvalidConfiguration(reason) => Self::Configuration(reason.to_string()),
            other => Self::Start(format!("OAuth sign-in could not start: {other}")),
        }
    }
}

impl fmt::Display for OAuthFlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for OAuthFlowError {}

/// Secret-free snapshot of one flow, convertible to the protocol DTO.
#[derive(Debug, Clone)]
pub struct OAuthFlowSnapshot {
    pub flow_id: String,
    pub provider_id: String,
    pub state: OAuthFlowStateDto,
    pub authorization_url: Option<String>,
    pub verification_uri: Option<String>,
    pub user_code: Option<String>,
    pub instructions: Option<String>,
    pub connection_id: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

impl OAuthFlowSnapshot {
    pub fn to_dto(&self) -> ProviderOAuthFlowDto {
        ProviderOAuthFlowDto {
            flow_id: self.flow_id.clone(),
            provider_id: self.provider_id.clone(),
            state: self.state,
            authorization_url: self.authorization_url.clone(),
            verification_uri: self.verification_uri.clone(),
            user_code: self.user_code.clone(),
            instructions: self.instructions.clone(),
            connection_id: self.connection_id.clone(),
            error_code: self.error_code.clone(),
            error_message: self.error_message.clone(),
        }
    }
}

struct FlowState {
    state: OAuthFlowStateDto,
    authorization_url: Option<String>,
    verification_uri: Option<String>,
    user_code: Option<String>,
    instructions: Option<String>,
    connection_id: Option<String>,
    error_code: Option<String>,
    error_message: Option<String>,
    updated_at: Instant,
}

impl FlowState {
    fn new() -> Self {
        Self {
            state: OAuthFlowStateDto::Starting,
            authorization_url: None,
            verification_uri: None,
            user_code: None,
            instructions: None,
            connection_id: None,
            error_code: None,
            error_message: None,
            updated_at: Instant::now(),
        }
    }
}

struct FlowRecord {
    flow_id: String,
    provider_id: String,
    kind: OAuthProviderKind,
    state: Mutex<FlowState>,
    cancel: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl FlowRecord {
    fn new(
        flow_id: String,
        provider_id: String,
        kind: OAuthProviderKind,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            flow_id,
            provider_id,
            kind,
            state: Mutex::new(FlowState::new()),
            cancel,
            task: Mutex::new(None),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FlowState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn snapshot(&self) -> OAuthFlowSnapshot {
        let state = self.lock();
        OAuthFlowSnapshot {
            flow_id: self.flow_id.clone(),
            provider_id: self.provider_id.clone(),
            state: state.state,
            authorization_url: state.authorization_url.clone(),
            verification_uri: state.verification_uri.clone(),
            user_code: state.user_code.clone(),
            instructions: state.instructions.clone(),
            connection_id: state.connection_id.clone(),
            error_code: state.error_code.clone(),
            error_message: state.error_message.clone(),
        }
    }

    fn state(&self) -> OAuthFlowStateDto {
        self.lock().state
    }

    fn set_pending(&self, fields: PendingFields) {
        let mut state = self.lock();
        if state.state != OAuthFlowStateDto::Starting {
            return;
        }
        state.state = OAuthFlowStateDto::Pending;
        state.authorization_url = fields.authorization_url;
        state.verification_uri = fields.verification_uri;
        state.user_code = fields.user_code;
        state.instructions = fields.instructions;
        state.error_code = None;
        state.error_message = None;
        state.updated_at = Instant::now();
    }

    fn set_instructions(&self, instructions: String) {
        let mut state = self.lock();
        if state.state == OAuthFlowStateDto::Pending {
            state.instructions = Some(instructions);
            state.updated_at = Instant::now();
        }
    }

    fn set_task(&self, handle: JoinHandle<()>) {
        let mut task = self
            .task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *task = Some(handle);
    }
}

struct PendingFields {
    authorization_url: Option<String>,
    verification_uri: Option<String>,
    user_code: Option<String>,
    instructions: Option<String>,
}

fn mark_cancelled(record: &FlowRecord) {
    let mut state = record.lock();
    if state.state.is_terminal() {
        return;
    }
    state.state = OAuthFlowStateDto::Cancelled;
    state.error_code = None;
    state.error_message = None;
    state.updated_at = Instant::now();
}

fn mark_expired(record: &FlowRecord) {
    let mut state = record.lock();
    if state.state.is_terminal() {
        return;
    }
    state.state = OAuthFlowStateDto::Expired;
    state.error_code = Some("oauth_flow_expired".to_string());
    state.error_message = Some("Sign-in expired. Start a new sign-in from /connect.".to_string());
    state.updated_at = Instant::now();
}

fn mark_failed(record: &FlowRecord, code: &str, message: &str) {
    let mut state = record.lock();
    if state.state.is_terminal() {
        return;
    }
    state.state = OAuthFlowStateDto::Failed;
    state.error_code = Some(sanitize_error_code(code));
    state.error_message = Some(bounded_message(message));
    state.updated_at = Instant::now();
}

fn mark_completed(record: &FlowRecord, connection_id: String, instructions: &str) {
    let mut state = record.lock();
    state.state = OAuthFlowStateDto::Completed;
    state.connection_id = Some(connection_id);
    state.error_code = None;
    state.error_message = None;
    state.instructions = Some(instructions.to_string());
    state.updated_at = Instant::now();
}

fn sanitize_error_code(code: &str) -> String {
    let sanitized: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .take(64)
        .collect();
    if sanitized.is_empty() {
        "oauth_failed".to_string()
    } else {
        sanitized
    }
}

fn bounded_message(message: &str) -> String {
    message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_ERROR_MESSAGE_CHARS)
        .collect()
}

fn fail_from_eggpass(record: &FlowRecord, error: &EggpassError) {
    match error {
        EggpassError::Cancelled => mark_cancelled(record),
        EggpassError::DeviceExpired | EggpassError::Timeout(_) => mark_expired(record),
        other => mark_failed(
            record,
            other.oauth_code().unwrap_or("oauth_failed"),
            &other.to_string(),
        ),
    }
}

fn validate_flow_id(flow_id: &str) -> bool {
    !flow_id.is_empty()
        && flow_id.len() <= 128
        && flow_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn provision_operation_id(flow_id: &str) -> String {
    format!("oauth-flow-{flow_id}")
}

fn default_config_factory() -> OAuthProviderConfigFactory {
    Arc::new(|kind, host_id| kind.provider_config(host_id))
}

/// Daemon-owned OAuth flow registry and lifecycle driver.
pub struct OAuthFlowService {
    provisioner: Arc<ProviderConnectionProvisioner>,
    config_factory: OAuthProviderConfigFactory,
    flows: Arc<dashmap::DashMap<String, Arc<FlowRecord>>>,
}

impl OAuthFlowService {
    /// Production service using the pinned eggpass-auth provider profiles.
    pub fn new(provisioner: Arc<ProviderConnectionProvisioner>) -> Self {
        Self::with_config_factory(provisioner, default_config_factory())
    }

    /// Build a service with an injected provider config factory (tests).
    pub fn with_config_factory(
        provisioner: Arc<ProviderConnectionProvisioner>,
        config_factory: OAuthProviderConfigFactory,
    ) -> Self {
        Self {
            provisioner,
            config_factory,
            flows: Arc::new(dashmap::DashMap::new()),
        }
    }

    fn host_id(&self) -> Result<String, OAuthFlowError> {
        let store = self
            .provisioner
            .credential_store_handle()
            .ok_or(OAuthFlowError::CredentialStoreUnavailable)?;
        store.oauth_host_id().map_err(OAuthFlowError::from_config)
    }

    fn existing_credentials(&self, kind: OAuthProviderKind) -> Option<Credentials> {
        let store = self.provisioner.credential_store_handle()?;
        let provider_id = kind.provider_id();
        for record in store.records_for_provider(provider_id) {
            if let Ok(Some(credentials)) =
                store.load_oauth_credentials(provider_id, record.account_id.as_deref(), kind)
            {
                return Some(credentials);
            }
        }
        None
    }

    fn build_config(
        &self,
        kind: OAuthProviderKind,
        host_id: Option<&str>,
    ) -> Result<EggpassProviderConfig, OAuthFlowError> {
        (self.config_factory)(kind, host_id).map_err(OAuthFlowError::from_config)
    }

    fn prune_terminal(&self) {
        let now = Instant::now();
        let mut terminal: Vec<(String, Instant)> = Vec::new();
        for entry in self.flows.iter() {
            let record = Arc::clone(entry.value());
            let state = record.lock();
            if state.state.is_terminal() {
                terminal.push((entry.key().clone(), state.updated_at));
            }
        }
        for (flow_id, updated_at) in &terminal {
            if now.duration_since(*updated_at) > TERMINAL_RETENTION {
                self.flows.remove(flow_id);
            }
        }
        terminal.sort_by_key(|(_, updated_at)| *updated_at);
        let remaining = terminal
            .iter()
            .filter(|(flow_id, _)| self.flows.contains_key(flow_id))
            .count();
        let mut remaining = remaining;
        for (flow_id, _) in &terminal {
            if remaining <= MAX_RETAINED_FLOWS {
                break;
            }
            if self.flows.remove(flow_id).is_some() {
                remaining = remaining.saturating_sub(1);
            }
        }
    }

    /// Start one OAuth sign-in flow and return its initial non-secret
    /// snapshot. Any pending flow for the same provider is cancelled first.
    pub async fn begin(
        &self,
        requested_flow_id: Option<String>,
        provider_id: &str,
        display_name: Option<String>,
        scope: ProviderConnectionScope,
    ) -> Result<OAuthFlowSnapshot, OAuthFlowError> {
        let kind = OAuthProviderKind::for_provider_id(provider_id)
            .ok_or_else(|| OAuthFlowError::UnsupportedProvider(provider_id.to_string()))?;
        let flow_id = match requested_flow_id {
            Some(flow_id) => {
                if !validate_flow_id(&flow_id) {
                    return Err(OAuthFlowError::InvalidFlowId);
                }
                if self.flows.contains_key(&flow_id) {
                    return Err(OAuthFlowError::FlowAlreadyExists(flow_id));
                }
                flow_id
            }
            None => format!("oauth-{}", uuid::Uuid::new_v4()),
        };

        // Config/host id resolution is synchronous; fail before registering a
        // flow so a configuration error cannot leave a stale pending record.
        let host_id = match kind {
            OAuthProviderKind::ChatGpt => Some(self.host_id()?),
            OAuthProviderKind::Xai => None,
        };
        let config = self.build_config(kind, host_id.as_deref())?;
        let existing = self.existing_credentials(kind);

        self.prune_terminal();
        self.cancel_pending_for_provider(provider_id);
        let cancel = CancellationToken::new();
        let record = Arc::new(FlowRecord::new(
            flow_id.clone(),
            provider_id.to_string(),
            kind,
            cancel.clone(),
        ));
        self.flows.insert(flow_id.clone(), Arc::clone(&record));

        let client = OAuthClient::new(EggfetchClient::new(), config);
        let result = match kind {
            OAuthProviderKind::Xai => {
                self.start_device_flow(&record, client, display_name, scope, &flow_id)
                    .await
            }
            OAuthProviderKind::ChatGpt => {
                self.start_loopback_flow(
                    &record,
                    client,
                    existing.as_ref(),
                    display_name,
                    scope,
                    &flow_id,
                )
                .await
            }
        };
        match result {
            Ok(()) => Ok(record.snapshot()),
            Err(error) => {
                if record.cancel.is_cancelled() {
                    mark_cancelled(&record);
                    Ok(record.snapshot())
                } else {
                    self.flows.remove(&flow_id);
                    Err(error)
                }
            }
        }
    }

    async fn start_device_flow(
        &self,
        record: &Arc<FlowRecord>,
        client: OAuthClient,
        display_name: Option<String>,
        scope: ProviderConnectionScope,
        flow_id: &str,
    ) -> Result<(), OAuthFlowError> {
        let device = match client.request_device_code().await {
            Ok(device) => device,
            Err(error) => {
                if record.cancel.is_cancelled() {
                    return Ok(());
                }
                return Err(OAuthFlowError::from_start(error));
            }
        };
        if record.cancel.is_cancelled() {
            return Ok(());
        }
        let instructions = match device.verification_uri_complete() {
            Some(complete) => format!(
                "Open {complete} and approve sign-in, or visit {} and enter code {}.",
                device.verification_uri(),
                device.user_code()
            ),
            None => format!(
                "Open {} and enter code {}.",
                device.verification_uri(),
                device.user_code()
            ),
        };
        record.set_pending(PendingFields {
            authorization_url: device.verification_uri_complete().map(str::to_string),
            verification_uri: Some(device.verification_uri().to_string()),
            user_code: Some(device.user_code().to_string()),
            instructions: Some(instructions),
        });
        if record.cancel.is_cancelled() {
            return Ok(());
        }

        let record_for_task = Arc::clone(record);
        let provisioner = Arc::clone(&self.provisioner);
        let kind = record.kind;
        let operation_id = provision_operation_id(flow_id);
        let task = tokio::spawn(async move {
            let result = client
                .poll_device_authorization(&device, &record_for_task.cancel, device.expires_in())
                .await;
            match result {
                Ok(credentials) => {
                    finish_authorization(
                        record_for_task,
                        provisioner,
                        kind,
                        credentials,
                        display_name,
                        scope,
                        operation_id,
                    )
                    .await;
                }
                Err(error) => fail_from_eggpass(&record_for_task, &error),
            }
        });
        record.set_task(task);
        Ok(())
    }

    async fn start_loopback_flow(
        &self,
        record: &Arc<FlowRecord>,
        client: OAuthClient,
        existing: Option<&Credentials>,
        display_name: Option<String>,
        scope: ProviderConnectionScope,
        flow_id: &str,
    ) -> Result<(), OAuthFlowError> {
        let listener = match TcpListener::bind(("127.0.0.1", 0)).await {
            Ok(listener) => listener,
            Err(error) => {
                if record.cancel.is_cancelled() {
                    return Ok(());
                }
                return Err(OAuthFlowError::Start(format!(
                    "Local sign-in callback listener could not bind: {error}"
                )));
            }
        };
        if record.cancel.is_cancelled() {
            return Ok(());
        }
        let port = listener
            .local_addr()
            .map_err(|error| {
                OAuthFlowError::Start(format!(
                    "Local sign-in callback listener has no address: {error}"
                ))
            })?
            .port();
        let redirect_origin = format!("http://127.0.0.1:{port}");
        let callback_path = client.provider().callback_path().to_string();
        let redirect_uri = format!("{redirect_origin}{callback_path}");
        let pending = match client.begin_authorization(&redirect_uri, existing) {
            Ok(pending) => pending,
            Err(error) => {
                if record.cancel.is_cancelled() {
                    return Ok(());
                }
                return Err(OAuthFlowError::from_start(error));
            }
        };
        let authorization_url = pending.authorization_url().to_string();
        record.set_pending(PendingFields {
            authorization_url: Some(authorization_url),
            verification_uri: None,
            user_code: None,
            instructions: Some(
                "Open the sign-in URL in your browser. This dialog updates when sign-in completes."
                    .to_string(),
            ),
        });
        if record.cancel.is_cancelled() {
            return Ok(());
        }

        let record_for_task = Arc::clone(record);
        let provisioner = Arc::clone(&self.provisioner);
        let kind = record.kind;
        let operation_id = provision_operation_id(flow_id);
        let task = tokio::spawn(async move {
            match wait_for_loopback_callback(
                listener,
                &redirect_origin,
                &client,
                &pending,
                &record_for_task.cancel,
                LOOPBACK_FLOW_TIMEOUT,
            )
            .await
            {
                LoopbackOutcome::Callback(callback_url) => {
                    match client.complete_authorization(pending, &callback_url).await {
                        Ok(credentials) => {
                            finish_authorization(
                                record_for_task,
                                provisioner,
                                kind,
                                credentials,
                                display_name,
                                scope,
                                operation_id,
                            )
                            .await;
                        }
                        Err(error) => fail_from_eggpass(&record_for_task, &error),
                    }
                }
                LoopbackOutcome::Cancelled => mark_cancelled(&record_for_task),
                LoopbackOutcome::Expired => mark_expired(&record_for_task),
                LoopbackOutcome::Closed => mark_failed(
                    &record_for_task,
                    "oauth_listener_closed",
                    "Local sign-in callback listener stopped unexpectedly",
                ),
            }
        });
        record.set_task(task);
        Ok(())
    }

    /// Current non-secret snapshot for one flow.
    pub fn status(&self, flow_id: &str) -> Result<OAuthFlowSnapshot, OAuthFlowError> {
        let record = self
            .flows
            .get(flow_id)
            .map(|entry| Arc::clone(entry.value()))
            .ok_or_else(|| OAuthFlowError::NotFound(flow_id.to_string()))?;
        Ok(record.snapshot())
    }

    /// Cancel one flow, stopping its listener/polling and discarding
    /// transient state. Completed flows are returned unchanged.
    pub fn cancel(&self, flow_id: &str) -> Result<OAuthFlowSnapshot, OAuthFlowError> {
        let record = self
            .flows
            .get(flow_id)
            .map(|entry| Arc::clone(entry.value()))
            .ok_or_else(|| OAuthFlowError::NotFound(flow_id.to_string()))?;
        self.cancel_record(&record);
        Ok(record.snapshot())
    }

    fn cancel_record(&self, record: &Arc<FlowRecord>) {
        if record.state().is_terminal() {
            return;
        }
        record.cancel.cancel();
        mark_cancelled(record);
        self.provisioner
            .cancel(&provision_operation_id(&record.flow_id));
    }

    /// Cancel every pending flow for a provider id (used by duplicate start
    /// and connection deletion).
    pub fn cancel_pending_for_provider(&self, provider_id: &str) {
        let records: Vec<Arc<FlowRecord>> = self
            .flows
            .iter()
            .filter(|entry| entry.value().provider_id == provider_id)
            .map(|entry| Arc::clone(entry.value()))
            .collect();
        for record in records {
            self.cancel_record(&record);
        }
    }

    /// Best-effort revocation of one stored OAuth credential during
    /// connection deletion. The local record is cleared by the provisioner
    /// regardless of whether the provider accepts the revocation request.
    pub async fn revoke_credentials(&self, provider_id: &str, credentials: &Credentials) {
        let Some(kind) = OAuthProviderKind::for_provider_id(provider_id) else {
            return;
        };
        let host_id = match kind {
            OAuthProviderKind::ChatGpt => self.host_id().ok(),
            OAuthProviderKind::Xai => None,
        };
        let config = match self.build_config(kind, host_id.as_deref()) {
            Ok(config) => config,
            Err(error) => {
                tracing::warn!(
                    %provider_id,
                    reason = %error,
                    "OAuth revocation skipped: provider configuration unavailable"
                );
                return;
            }
        };
        let client = OAuthClient::new(EggfetchClient::new(), config);
        let token = credentials
            .refresh_token()
            .unwrap_or_else(|| credentials.access_token());
        let client_id = (!credentials.client_id().is_empty()).then_some(credentials.client_id());
        match tokio::time::timeout(REVOKE_TIMEOUT, client.revoke(token, client_id)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(
                %provider_id,
                %error,
                "OAuth token revocation failed; local credential was cleared"
            ),
            Err(_) => tracing::warn!(
                %provider_id,
                "OAuth token revocation timed out; local credential was cleared"
            ),
        }
    }
}

impl Drop for OAuthFlowService {
    fn drop(&mut self) {
        // Dropping the daemon-owned service releases every pending loopback
        // listener and stops device polling; transient flow state never
        // outlives the service that owns it.
        for entry in self.flows.iter() {
            let record = Arc::clone(entry.value());
            record.cancel.cancel();
            let handle = record
                .task
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(handle) = handle {
                handle.abort();
            }
        }
    }
}

async fn finish_authorization(
    record: Arc<FlowRecord>,
    provisioner: Arc<ProviderConnectionProvisioner>,
    kind: OAuthProviderKind,
    credentials: Credentials,
    display_name: Option<String>,
    scope: ProviderConnectionScope,
    operation_id: String,
) {
    if record.cancel.is_cancelled() {
        mark_cancelled(&record);
        return;
    }
    record.set_instructions("Completing sign-in and verifying provider catalog…".to_string());
    let result = provisioner
        .create_oauth_connection(crate::core::eggpool::OAuthConnectionProvisionRequest {
            kind,
            credentials,
            display_name,
            scope,
            operation_id: Some(operation_id),
        })
        .await;
    match result {
        Ok(result) => mark_completed(
            &record,
            result.connection.id.clone(),
            "Sign-in complete. The provider connection is ready.",
        ),
        Err(EggpoolError::Cancelled) => mark_cancelled(&record),
        Err(error) => {
            if record.cancel.is_cancelled() {
                mark_cancelled(&record);
            } else {
                let code = crate::core::daemon::eggpool_error_code(&error);
                let message = crate::core::daemon::eggpool_error_message(&error);
                mark_failed(&record, code, message);
            }
        }
    }
}

enum LoopbackOutcome {
    Callback(String),
    Cancelled,
    Expired,
    Closed,
}

async fn wait_for_loopback_callback(
    listener: TcpListener,
    redirect_origin: &str,
    client: &OAuthClient,
    pending: &PendingAuthorization,
    cancel: &CancellationToken,
    timeout: Duration,
) -> LoopbackOutcome {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return LoopbackOutcome::Expired;
        }
        let accept = tokio::select! {
            _ = cancel.cancelled() => return LoopbackOutcome::Cancelled,
            _ = tokio::time::sleep_until(deadline) => return LoopbackOutcome::Expired,
            accepted = listener.accept() => accepted,
        };
        let mut stream = match accept {
            Ok((stream, peer)) if peer.ip().is_loopback() => stream,
            Ok((mut stream, _)) => {
                let _ = write_http_response(
                    &mut stream,
                    403,
                    "Sign-in callback connections are accepted from localhost only.",
                )
                .await;
                continue;
            }
            Err(_) => return LoopbackOutcome::Closed,
        };
        let target = tokio::select! {
            _ = cancel.cancelled() => return LoopbackOutcome::Cancelled,
            read = tokio::time::timeout(
                HTTP_READ_TIMEOUT,
                read_http_request_target(&mut stream),
            ) => match read {
                Ok(Ok(target)) => target,
                _ => {
                    let _ = write_http_response(
                        &mut stream,
                        400,
                        "Sign-in callback request was invalid.",
                    )
                    .await;
                    continue;
                }
            },
        };
        let callback_url = format!("{redirect_origin}{target}");
        match client.validate_authorization_callback(pending, &callback_url) {
            Ok(()) => {
                let _ = write_http_response(
                    &mut stream,
                    200,
                    "Sign-in received. You can close this window and return to CodeGG.",
                )
                .await;
                return LoopbackOutcome::Callback(callback_url);
            }
            Err(_) => {
                let _ = write_http_response(
                    &mut stream,
                    400,
                    "Sign-in callback was rejected. Return to CodeGG and start again.",
                )
                .await;
            }
        }
    }
}

async fn read_http_request_target(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "callback connection closed before request headers completed",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n")
            || buffer.windows(2).any(|window| window == b"\n\n")
        {
            break;
        }
        if buffer.len() > MAX_HTTP_REQUEST_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "callback request headers exceeded the bound",
            ));
        }
    }
    let text = String::from_utf8_lossy(&buffer);
    let request_line = text.lines().next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    if method != "GET"
        || !target.starts_with('/')
        || target.contains('#')
        || target.chars().any(|c| c.is_control() || c.is_whitespace())
        || target.len() > 4096
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "callback request target is invalid",
        ));
    }
    Ok(target.to_string())
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    message: &str,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        _ => "Error",
    };
    let escaped = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let body = format!("<!doctype html><html><body><p>{escaped}</p></body></html>");
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthConfig, AuthResolver, CredentialCapability, ResolverContext};
    use crate::core::daemon::CoreDaemon;
    use crate::core::new_request;
    use crate::protocol::core::{CoreRequest, CoreResponse};
    use codegg_core::authorization::{operation_descriptor, Capability, ScopeKind};
    use codegg_core::identity::ProviderConnectionId;
    use codegg_core::provider_connections::{ProviderConnectionState, ProviderConnectionStore};
    use codegg_protocol::provider::{
        CreateProviderConnectionRequest, ProviderCredentialKind, SecretInput,
    };
    use codegg_providers::{
        set_oauth_test_base, CredentialKind, CredentialStore, CHATGPT_OAUTH_PROVIDER_ID,
        XAI_OAUTH_PROVIDER_ID,
    };
    use eggpass_auth::{ClientIdPolicy, OAuthProviderConfig};
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    const OAUTH_ENV_NAMES: [&str; 4] = [
        "CODEGG_MASTER_KEY",
        "CODEGG_ENCRYPTION_KEY",
        "OPENCODE_ENCRYPTION_KEY",
        "CODEGG_MASTER_KEY_FILE",
    ];

    struct MasterEnvGuard {
        previous: [Option<String>; 4],
        _env: std::sync::MutexGuard<'static, ()>,
    }

    impl MasterEnvGuard {
        fn new(master: &str) -> Self {
            let env = crate::auth::test_support::lock_env();
            let previous = OAUTH_ENV_NAMES.map(|name| {
                let value = std::env::var(name).ok();
                std::env::remove_var(name);
                value
            });
            std::env::set_var("CODEGG_MASTER_KEY", master);
            Self {
                previous,
                _env: env,
            }
        }
    }

    impl Drop for MasterEnvGuard {
        fn drop(&mut self) {
            for (name, value) in OAUTH_ENV_NAMES.into_iter().zip(self.previous.iter_mut()) {
                match value.take() {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    struct TestEnv {
        _dir: tempfile::TempDir,
        pool: sqlx::SqlitePool,
        store: Arc<CredentialStore>,
        provisioner: Arc<ProviderConnectionProvisioner>,
        _master: MasterEnvGuard,
    }

    async fn migrated_pool() -> sqlx::SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory pool");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrate test pool");
        pool
    }

    async fn test_env(master: &str) -> TestEnv {
        let master_guard = MasterEnvGuard::new(master);
        let dir = tempfile::tempdir().expect("tmpdir");
        let store = Arc::new(
            CredentialStore::at_path(dir.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner = Arc::new(ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(Arc::clone(&store)),
        ));
        TestEnv {
            _dir: dir,
            pool,
            store,
            provisioner,
            _master: master_guard,
        }
    }

    fn test_provider_config(
        kind: OAuthProviderKind,
        host_id: Option<&str>,
        base: &str,
    ) -> Result<OAuthProviderConfig, AuthError> {
        match kind {
            OAuthProviderKind::Xai => {
                OAuthProviderConfig::custom("x.ai", kind.issuer(), eggpass_auth::XAI_CLIENT_ID)
                    .authorization_endpoint(format!("{base}/oauth2/authorize"))
                    .token_endpoint(format!("{base}/oauth2/token"))
                    .device_authorization_endpoint(format!("{base}/oauth2/device/code"))
                    .revocation_endpoint(format!("{base}/oauth2/revoke"))
                    .callback_path("/callback")
                    .scopes([
                        "openid",
                        "profile",
                        "email",
                        "offline_access",
                        "grok-cli:access",
                        "api:access",
                    ])
                    .authorization_parameter("referrer", "eggpass")
                    .device_parameter("referrer", "eggpass")
                    .trusted_device_host("accounts.x.ai")
                    .build()
                    .map_err(|error| AuthError::Invalid(error.to_string()))
            }
            OAuthProviderKind::ChatGpt => {
                let Some(host_id) = host_id else {
                    return Err(AuthError::Invalid(
                        "ChatGPT test configuration requires a host id".to_string(),
                    ));
                };
                OAuthProviderConfig::custom(
                    "OpenAI",
                    kind.issuer(),
                    eggpass_auth::OPENAI_ENTRY_CLIENT_ID,
                )
                .authorization_endpoint(format!("{base}/api/accounts/authorize"))
                .token_endpoint(format!("{base}/api/accounts/oauth/token"))
                .revocation_endpoint(format!("{base}/api/accounts/oauth/revoke"))
                .callback_path("/auth/callback")
                .client_id_policy(ClientIdPolicy::IssuedOnRegistration)
                .scopes([
                    "offline_access",
                    "resource.invoke",
                    "chatgpt.tokens.use.direct",
                ])
                .authorization_parameter("resource", eggpass_auth::OPENAI_RESOURCE)
                .authorization_parameter("ext_agent_host_id", host_id)
                .registration_parameter("agent_name_hint", "eggpass")
                .token_parameter("resource", eggpass_auth::OPENAI_RESOURCE)
                .build()
                .map_err(|error| AuthError::Invalid(error.to_string()))
            }
        }
    }

    fn service_for(env: &TestEnv, base: &str) -> Arc<OAuthFlowService> {
        let provisioner = Arc::clone(&env.provisioner);
        let base = base.to_string();
        Arc::new(OAuthFlowService::with_config_factory(
            provisioner,
            Arc::new(move |kind, host_id| test_provider_config(kind, host_id, &base)),
        ))
    }

    #[derive(Clone, Debug)]
    struct StubRequest {
        method: String,
        path: String,
        headers: HashMap<String, String>,
        body: String,
    }

    impl StubRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .get(&name.to_ascii_lowercase())
                .map(String::as_str)
        }

        fn form(&self) -> HashMap<String, String> {
            url::form_urlencoded::parse(self.body.as_bytes())
                .into_owned()
                .collect()
        }
    }

    struct StubResponse {
        status: u16,
        content_type: &'static str,
        body: String,
    }

    impl StubResponse {
        fn json(body: impl Into<String>) -> Self {
            Self {
                status: 200,
                content_type: "application/json",
                body: body.into(),
            }
        }

        fn status(status: u16, body: impl Into<String>) -> Self {
            Self {
                status,
                content_type: "application/json",
                body: body.into(),
            }
        }
    }

    struct StubServer {
        base: String,
        stop: Arc<AtomicBool>,
        requests: Arc<Mutex<Vec<StubRequest>>>,
        handle: Option<JoinHandle<()>>,
    }

    impl StubServer {
        fn start<F>(handler: F) -> Self
        where
            F: Fn(&StubRequest) -> StubResponse + Send + Sync + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind OAuth stub");
            listener.set_nonblocking(true).expect("nonblocking stub");
            let address = listener.local_addr().expect("stub address");
            let stop = Arc::new(AtomicBool::new(false));
            let requests = Arc::new(Mutex::new(Vec::new()));
            let handler = Arc::new(handler);
            let stop_thread = Arc::clone(&stop);
            let requests_thread = Arc::clone(&requests);
            let handle = thread::spawn(move || {
                while !stop_thread.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let Some(request) = read_stub_request(&mut stream) else {
                                continue;
                            };
                            let response = handler(&request);
                            requests_thread
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .push(request);
                            let reason = match response.status {
                                200 => "OK",
                                400 => "Bad Request",
                                401 => "Unauthorized",
                                404 => "Not Found",
                                500 => "Internal Server Error",
                                _ => "Status",
                            };
                            let head = format!(
                                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                response.status,
                                reason,
                                response.content_type,
                                response.body.len()
                            );
                            let _ = stream.write_all(head.as_bytes());
                            let _ = stream.write_all(response.body.as_bytes());
                            let _ = stream.flush();
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base: format!("http://{address}"),
                stop,
                requests,
                handle: Some(handle),
            }
        }

        fn stop(mut self) -> Vec<StubRequest> {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
            self.requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }
    }

    impl Drop for StubServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn read_stub_request(stream: &mut TcpStream) -> Option<StubRequest> {
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            match stream.read(&mut chunk) {
                Ok(0) => return None,
                Ok(read) => {
                    raw.extend_from_slice(&chunk[..read]);
                    if let Some(position) = raw.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        break position + 4;
                    }
                    if raw.len() > 128 * 1024 {
                        return None;
                    }
                }
                Err(_) => return None,
            }
        };
        let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
        let mut lines = head.split("\r\n");
        let request_line = lines.next().unwrap_or_default();
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let target = parts.next().unwrap_or_default().to_string();
        let path = target.split('?').next().unwrap_or_default().to_string();
        let mut headers = HashMap::new();
        let mut content_length = 0usize;
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_string();
                if name == "content-length" {
                    content_length = value.parse().unwrap_or(0);
                }
                headers.insert(name, value);
            }
        }
        while raw.len() < header_end + content_length {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => raw.extend_from_slice(&chunk[..read]),
                Err(_) => break,
            }
        }
        let end = (header_end + content_length).min(raw.len());
        let body = String::from_utf8_lossy(&raw[header_end..end]).to_string();
        Some(StubRequest {
            method,
            path,
            headers,
            body,
        })
    }

    fn query_map(url: &str) -> HashMap<String, String> {
        url::Url::parse(url)
            .expect("absolute URL")
            .query_pairs()
            .into_owned()
            .collect()
    }

    fn redirect_of(flow: &OAuthFlowSnapshot) -> (String, u16) {
        let authorization_url = flow
            .authorization_url
            .as_deref()
            .expect("authorization url present");
        let query = query_map(authorization_url);
        let redirect = query
            .get("redirect_uri")
            .expect("redirect_uri parameter")
            .clone();
        let parsed = url::Url::parse(&redirect).expect("loopback redirect URI");
        let port = parsed.port().expect("loopback redirect port");
        (redirect, port)
    }

    async fn send_callback(redirect_uri: &str, params: Vec<(String, String)>) -> (u16, String) {
        let redirect_uri = redirect_uri.to_string();
        tokio::task::spawn_blocking(move || {
            let parsed = url::Url::parse(&redirect_uri).expect("callback URL");
            let port = parsed.port().expect("callback port");
            let query = {
                let mut encoded = url::form_urlencoded::Serializer::new(String::new());
                encoded.extend_pairs(params);
                encoded.finish()
            };
            let target = if query.is_empty() {
                parsed.path().to_string()
            } else {
                format!("{}?{}", parsed.path(), query)
            };
            let mut stream = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port)))
                .expect("connect loopback callback listener");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("read timeout");
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .expect("write timeout");
            let request = format!(
                "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            );
            stream
                .write_all(request.as_bytes())
                .expect("write callback request");
            stream.flush().ok();
            let mut response = String::new();
            stream
                .read_to_string(&mut response)
                .expect("read callback response");
            let status = response
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|code| code.parse::<u16>().ok())
                .unwrap_or(0);
            let body = response
                .split_once("\r\n\r\n")
                .or_else(|| response.split_once("\n\n"))
                .map(|(_, body)| body.to_string())
                .unwrap_or_default();
            (status, body)
        })
        .await
        .expect("callback task joins")
    }

    async fn wait_for_flow<F>(
        service: &OAuthFlowService,
        flow_id: &str,
        predicate: F,
    ) -> OAuthFlowSnapshot
    where
        F: Fn(&OAuthFlowSnapshot) -> bool,
    {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = service.status(flow_id).expect("flow status");
            if predicate(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "flow did not reach expected state: {snapshot:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn wait_terminal(service: &OAuthFlowService, flow_id: &str) -> OAuthFlowSnapshot {
        wait_for_flow(service, flow_id, |snapshot| snapshot.state.is_terminal()).await
    }

    async fn wait_until_refused(port: u16) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let address = SocketAddr::from(([127, 0, 0, 1], port));
            let connected = tokio::task::spawn_blocking(move || {
                TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok()
            })
            .await
            .expect("connect probe joins");
            if !connected {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "listener on port {port} was not released"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    struct ExchangeGate {
        started: bool,
        release: bool,
        finished: bool,
    }

    struct TokenGate {
        state: Mutex<ExchangeGate>,
        signal: Condvar,
    }

    impl TokenGate {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(ExchangeGate {
                    started: false,
                    release: false,
                    finished: false,
                }),
                signal: Condvar::new(),
            })
        }

        fn block_exchange(&self) {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.started = true;
            self.signal.notify_all();
            while !state.release {
                state = self
                    .signal
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            state.finished = true;
            self.signal.notify_all();
        }

        fn release(&self) {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.release = true;
            self.signal.notify_all();
        }

        fn started(&self) -> bool {
            self.state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .started
        }

        fn finished(&self) -> bool {
            self.state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .finished
        }
    }

    struct GateReleaseGuard {
        gate: Arc<TokenGate>,
    }

    impl Drop for GateReleaseGuard {
        fn drop(&mut self) {
            self.gate.release();
        }
    }

    async fn daemon_begin_flow(
        daemon: &CoreDaemon,
        flow_id: &str,
        provider_id: &str,
        display_name: Option<&str>,
    ) -> ProviderOAuthFlowDto {
        let response = daemon
            .handle_request(new_request(
                format!("begin-{flow_id}"),
                CoreRequest::ProviderOAuthBegin {
                    provider_id: provider_id.to_string(),
                    display_name: display_name.map(str::to_string),
                    scope: ProviderConnectionScope::Personal {
                        owner_id: "local-user".to_string(),
                    },
                    flow_id: Some(flow_id.to_string()),
                },
            ))
            .await
            .expect("begin dispatch");
        match response {
            CoreResponse::ProviderOAuthFlow { flow } => flow,
            other => panic!("expected oauth flow response, got {other:?}"),
        }
    }

    async fn wait_daemon_flow<F>(
        daemon: &CoreDaemon,
        flow_id: &str,
        predicate: F,
    ) -> ProviderOAuthFlowDto
    where
        F: Fn(&ProviderOAuthFlowDto) -> bool,
    {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let response = daemon
                .handle_request(new_request(
                    "oauth-status".to_string(),
                    CoreRequest::ProviderOAuthStatus {
                        flow_id: flow_id.to_string(),
                    },
                ))
                .await
                .expect("oauth status dispatch");
            match response {
                CoreResponse::ProviderOAuthFlow { flow } => {
                    if predicate(&flow) {
                        return flow;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "daemon flow did not reach expected state: {flow:?}"
                    );
                }
                other => panic!("unexpected oauth status response: {other:?}"),
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn xai_device_flow_completes_persists_credentials_and_redacts_secrets() {
        let env = test_env("oauth-root-master-xai").await;
        let server = StubServer::start(|request| match request.path.as_str() {
            "/oauth2/device/code" => StubResponse::json(
                r#"{"device_code":"xai-device-code","user_code":"XAI-CODE","verification_uri":"https://accounts.x.ai/device","verification_uri_complete":"https://accounts.x.ai/device?user_code=XAI-CODE","expires_in":60,"interval":1}"#,
            ),
            "/oauth2/token" => StubResponse::json(
                r#"{"access_token":"xai-access-token","refresh_token":"xai-refresh-token","token_type":"Bearer","expires_in":3600,"scope":"offline_access api:access"}"#,
            ),
            "/v1/models" => {
                if request.header("authorization") == Some("Bearer xai-access-token") {
                    StubResponse::json(
                        r#"{"data":[{"id":"grok-oauth-test","name":"Grok OAuth Test"}]}"#,
                    )
                } else {
                    StubResponse::status(401, r#"{"error":{"message":"unauthorized"}}"#)
                }
            }
            _ => StubResponse::status(404, "not found"),
        });
        let xai_guard = set_oauth_test_base(XAI_OAUTH_PROVIDER_ID, &format!("{}/v1", server.base));
        let service = service_for(&env, &server.base);
        let flow = service
            .begin(
                Some("xai-flow-1".to_string()),
                XAI_OAUTH_PROVIDER_ID,
                Some("xai-device".to_string()),
                ProviderConnectionScope::Personal {
                    owner_id: "local-user".to_string(),
                },
            )
            .await
            .expect("xai device flow starts");
        assert_eq!(flow.state, OAuthFlowStateDto::Pending);
        assert_eq!(flow.user_code.as_deref(), Some("XAI-CODE"));
        assert_eq!(
            flow.verification_uri.as_deref(),
            Some("https://accounts.x.ai/device")
        );
        assert_eq!(
            flow.authorization_url.as_deref(),
            Some("https://accounts.x.ai/device?user_code=XAI-CODE")
        );
        assert!(flow
            .instructions
            .as_deref()
            .is_some_and(|text| text.contains("XAI-CODE")));
        let pending_text = format!("{:?}", flow.to_dto());
        for secret in ["xai-access-token", "xai-refresh-token", "xai-device-code"] {
            assert!(!pending_text.contains(secret));
        }

        let completed = wait_terminal(&service, "xai-flow-1").await;
        assert_eq!(completed.state, OAuthFlowStateDto::Completed);
        let connection_id = completed.connection_id.clone().expect("connection id");
        assert!(completed.error_code.is_none());
        assert!(completed.error_message.is_none());
        let completed_text = format!("{:?}", completed.to_dto());
        for secret in ["xai-access-token", "xai-refresh-token", "xai-device-code"] {
            assert!(!completed_text.contains(secret));
        }

        let connection_store = ProviderConnectionStore::new(env.pool.clone());
        let connection = connection_store
            .get(&ProviderConnectionId::parse(&connection_id).expect("connection id parses"))
            .await
            .expect("connection lookup")
            .expect("connection exists");
        assert_eq!(connection.state, ProviderConnectionState::Active);

        let records = env.store.records_for_provider(XAI_OAUTH_PROVIDER_ID);
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].account_id.as_deref(),
            Some(connection_id.as_str())
        );
        assert_eq!(records[0].kind, CredentialKind::BearerToken);
        assert!(records[0].encrypted_oauth.is_some());
        let file = std::fs::read_to_string(env.store.path()).expect("credential file");
        for secret in ["xai-access-token", "xai-refresh-token", "xai-device-code"] {
            assert!(
                !file.contains(secret),
                "credential file contains {secret:?}"
            );
        }
        let reloaded = CredentialStore::at_path(env.store.path().to_path_buf())
            .expect("reopen credential store")
            .load_oauth_credentials(
                XAI_OAUTH_PROVIDER_ID,
                Some(&connection_id),
                OAuthProviderKind::Xai,
            )
            .expect("load credentials")
            .expect("credentials present");
        assert_eq!(reloaded.access_token(), "xai-access-token");
        assert_eq!(reloaded.refresh_token(), Some("xai-refresh-token"));
        assert_eq!(reloaded.client_id(), eggpass_auth::XAI_CLIENT_ID);
        assert_eq!(reloaded.issuer(), OAuthProviderKind::Xai.issuer());

        let resolved = AuthResolver::new()
            .resolve(
                Some(&AuthConfig::Stored {
                    account_id: Some(connection_id.clone()),
                }),
                &ResolverContext {
                    provider_id: XAI_OAUTH_PROVIDER_ID.to_string(),
                    account_id: Some(connection_id.clone()),
                    store: Some(env.store.clone()),
                    capability: CredentialCapability::BearerOnly,
                    ..Default::default()
                },
            )
            .expect("resolve stored oauth credential")
            .expect("resolved credential");
        assert_eq!(resolved.credential.secret, "xai-access-token");
        assert!(resolved.credential.oauth.is_some());
        let debug = format!("{:?}", resolved.credential);
        assert!(!debug.contains("xai-access-token"));
        assert!(!debug.contains("xai-refresh-token"));

        drop(xai_guard);
        let requests = server.stop();
        let device_request = requests
            .iter()
            .find(|request| request.path == "/oauth2/device/code")
            .expect("device request");
        assert_eq!(device_request.method, "POST");
        let device_form = device_request.form();
        assert_eq!(
            device_form.get("client_id").map(String::as_str),
            Some(eggpass_auth::XAI_CLIENT_ID)
        );
        assert_eq!(
            device_form.get("referrer").map(String::as_str),
            Some("eggpass")
        );
        assert!(device_form
            .get("scope")
            .is_some_and(|scope| scope.contains("api:access")));
        let token_request = requests
            .iter()
            .find(|request| request.path == "/oauth2/token")
            .expect("token request");
        let token_form = token_request.form();
        assert_eq!(
            token_form.get("grant_type").map(String::as_str),
            Some("urn:ietf:params:oauth:grant-type:device_code")
        );
        assert_eq!(
            token_form.get("device_code").map(String::as_str),
            Some("xai-device-code")
        );
        assert_eq!(
            token_form.get("client_id").map(String::as_str),
            Some(eggpass_auth::XAI_CLIENT_ID)
        );
        let models_request = requests
            .iter()
            .find(|request| request.path == "/v1/models")
            .expect("models request");
        assert_eq!(models_request.method, "GET");
        assert_eq!(
            models_request.header("authorization"),
            Some("Bearer xai-access-token")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn chatgpt_loopback_flow_validates_callback_persists_credentials_and_reloads() {
        let env = test_env("oauth-root-master-chatgpt").await;
        let server = StubServer::start(|request| match request.path.as_str() {
            "/api/accounts/oauth/token" => StubResponse::json(
                r#"{"access_token":"chatgpt-access-token","refresh_token":"chatgpt-refresh-token","token_type":"Bearer","expires_in":3600}"#,
            ),
            "/v1/models" => {
                if request.header("authorization") == Some("Bearer chatgpt-access-token") {
                    StubResponse::json(
                        r#"{"models":[{"slug":"gpt-oauth-test","visibility":"list","display_name":"GPT OAuth Test","context_window":128000},{"slug":"hidden-model","visibility":"hide","display_name":"Hidden"}]}"#,
                    )
                } else {
                    StubResponse::status(401, r#"{"error":{"message":"unauthorized"}}"#)
                }
            }
            _ => StubResponse::status(404, "not found"),
        });
        let chatgpt_guard =
            set_oauth_test_base(CHATGPT_OAUTH_PROVIDER_ID, &format!("{}/v1", server.base));
        let service = service_for(&env, &server.base);
        let flow = service
            .begin(
                Some("chatgpt-flow-1".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                Some("chatgpt-web".to_string()),
                ProviderConnectionScope::Personal {
                    owner_id: "local-user".to_string(),
                },
            )
            .await
            .expect("chatgpt flow starts");
        assert_eq!(flow.state, OAuthFlowStateDto::Pending);
        let authorization_url = flow.authorization_url.clone().expect("authorization url");
        let query = query_map(&authorization_url);
        assert_eq!(query.get("response_type").map(String::as_str), Some("code"));
        assert_eq!(
            query.get("client_id").map(String::as_str),
            Some(eggpass_auth::OPENAI_ENTRY_CLIENT_ID)
        );
        assert_eq!(
            query.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(
            query.get("resource").map(String::as_str),
            Some(eggpass_auth::OPENAI_RESOURCE)
        );
        assert_eq!(
            query.get("agent_name_hint").map(String::as_str),
            Some("eggpass")
        );
        let host_id = query
            .get("ext_agent_host_id")
            .cloned()
            .expect("host id parameter");
        assert!(host_id.starts_with("urn:uuid:"), "{host_id}");
        assert_eq!(host_id, env.store.oauth_host_id().expect("host id"));
        let scope_param = query.get("scope").cloned().expect("scope param");
        assert!(scope_param.contains("offline_access"));
        assert!(scope_param.contains("resource.invoke"));
        assert!(scope_param.contains("chatgpt.tokens.use.direct"));
        assert!(!scope_param.contains("openid"));
        let code_challenge = query
            .get("code_challenge")
            .cloned()
            .expect("pkce challenge");
        let state = query.get("state").cloned().expect("state parameter");
        let (redirect_uri, port) = redirect_of(&flow);
        assert!(redirect_uri.starts_with("http://127.0.0.1:"));
        assert_eq!(
            query.get("redirect_uri").map(String::as_str),
            Some(redirect_uri.as_str())
        );

        let (status, body) = send_callback(
            &redirect_uri,
            vec![
                ("state".to_string(), "wrong-state".to_string()),
                ("code".to_string(), "auth-code-rejected".to_string()),
                ("client_id".to_string(), "issued-client-id".to_string()),
            ],
        )
        .await;
        assert_eq!(status, 400);
        assert!(body.contains("rejected"));
        assert_eq!(
            service.status("chatgpt-flow-1").expect("status").state,
            OAuthFlowStateDto::Pending
        );
        let wrong_path = format!("http://127.0.0.1:{port}/wrong");
        let (status, _body) = send_callback(
            &wrong_path,
            vec![
                ("state".to_string(), state.clone()),
                ("code".to_string(), "auth-code-wrong-path".to_string()),
                ("client_id".to_string(), "issued-client-id".to_string()),
            ],
        )
        .await;
        assert_eq!(status, 400);
        assert_eq!(
            service.status("chatgpt-flow-1").expect("status").state,
            OAuthFlowStateDto::Pending
        );

        let (status, body) = send_callback(
            &redirect_uri,
            vec![
                ("state".to_string(), state.clone()),
                ("code".to_string(), "auth-code-secret-123".to_string()),
                ("client_id".to_string(), "issued-client-123".to_string()),
                (
                    "scope".to_string(),
                    "offline_access resource.invoke chatgpt.tokens.use.direct".to_string(),
                ),
            ],
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("Sign-in received"), "{body}");
        let completed = wait_terminal(&service, "chatgpt-flow-1").await;
        assert_eq!(completed.state, OAuthFlowStateDto::Completed);
        let connection_id = completed.connection_id.clone().expect("connection id");
        assert!(completed.error_code.is_none());
        let completed_dto = completed.to_dto();
        let completed_debug = format!("{completed_dto:?}");
        let serialized = serde_json::to_string(&completed_dto).expect("serialize flow dto");
        for text in [&completed_debug, &serialized] {
            for secret in [
                "chatgpt-access-token",
                "chatgpt-refresh-token",
                "auth-code-secret-123",
            ] {
                assert!(!text.contains(secret), "flow output leaked {secret:?}");
            }
        }
        let completed_url = completed
            .authorization_url
            .clone()
            .expect("authorization url retained");
        assert!(!completed_url.contains("auth-code-secret-123"));

        let connection_store = ProviderConnectionStore::new(env.pool.clone());
        let connection = connection_store
            .get(&ProviderConnectionId::parse(&connection_id).expect("connection id"))
            .await
            .expect("lookup")
            .expect("connection");
        assert_eq!(connection.state, ProviderConnectionState::Active);
        let records = env.store.records_for_provider(CHATGPT_OAUTH_PROVIDER_ID);
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].account_id.as_deref(),
            Some(connection_id.as_str())
        );
        assert!(records[0].encrypted_oauth.is_some());
        let path = env.store.path().to_path_buf();
        let file = std::fs::read_to_string(&path).expect("credential file");
        for secret in [
            "chatgpt-access-token",
            "chatgpt-refresh-token",
            "auth-code-secret-123",
        ] {
            assert!(
                !file.contains(secret),
                "credential file contains {secret:?}"
            );
        }
        let reopened = CredentialStore::at_path(path.clone()).expect("reopen");
        assert_eq!(reopened.oauth_host_id().expect("host id"), host_id);
        let reloaded = reopened
            .load_oauth_credentials(
                CHATGPT_OAUTH_PROVIDER_ID,
                Some(&connection_id),
                OAuthProviderKind::ChatGpt,
            )
            .expect("load")
            .expect("credentials");
        assert_eq!(reloaded.access_token(), "chatgpt-access-token");
        assert_eq!(reloaded.refresh_token(), Some("chatgpt-refresh-token"));
        assert_eq!(reloaded.client_id(), "issued-client-123");
        assert_eq!(reloaded.issuer(), OAuthProviderKind::ChatGpt.issuer());
        let resolved = AuthResolver::new()
            .resolve(
                Some(&AuthConfig::Stored {
                    account_id: Some(connection_id.clone()),
                }),
                &ResolverContext {
                    provider_id: CHATGPT_OAUTH_PROVIDER_ID.to_string(),
                    account_id: Some(connection_id.clone()),
                    store: Some(env.store.clone()),
                    capability: CredentialCapability::BearerOnly,
                    ..Default::default()
                },
            )
            .expect("resolve")
            .expect("credential");
        assert_eq!(resolved.credential.secret, "chatgpt-access-token");
        assert!(resolved.credential.oauth.is_some());

        drop(chatgpt_guard);
        let requests = server.stop();
        let token_requests: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/api/accounts/oauth/token")
            .collect();
        assert_eq!(token_requests.len(), 1);
        let token_request = token_requests[0];
        assert_eq!(token_request.method, "POST");
        let token_form = token_request.form();
        assert_eq!(
            token_form.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            token_form.get("code").map(String::as_str),
            Some("auth-code-secret-123")
        );
        assert_eq!(
            token_form.get("redirect_uri").map(String::as_str),
            Some(redirect_uri.as_str())
        );
        assert_eq!(
            token_form.get("client_id").map(String::as_str),
            Some("issued-client-123")
        );
        assert_eq!(
            token_form.get("resource").map(String::as_str),
            Some(eggpass_auth::OPENAI_RESOURCE)
        );
        let verifier = token_form.get("code_verifier").expect("pkce verifier");
        assert!(verifier.len() >= 43);
        {
            use base64::Engine as _;
            use sha2::Digest as _;
            let expected_challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(sha2::Sha256::digest(verifier.as_bytes()));
            assert_eq!(expected_challenge, code_challenge);
        }
        let models_requests: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/v1/models")
            .collect();
        assert_eq!(models_requests.len(), 1);
        assert_eq!(models_requests[0].method, "GET");
        assert_eq!(
            models_requests[0].header("authorization"),
            Some("Bearer chatgpt-access-token")
        );

        let mut file_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read credential file"))
                .expect("parse credential file");
        file_json["records"][0]["encrypted_oauth"] = serde_json::json!("not-a-valid-envelope");
        std::fs::write(
            &path,
            serde_json::to_string(&file_json).expect("serialize credential file"),
        )
        .expect("write corrupted credential file");
        let corrupt = CredentialStore::at_path(path).expect("reopen corrupted store");
        let error = corrupt
            .load_oauth_credentials(
                CHATGPT_OAUTH_PROVIDER_ID,
                Some(&connection_id),
                OAuthProviderKind::ChatGpt,
            )
            .expect_err("corrupt credential reports re-auth");
        let message = error.to_string();
        assert!(message.contains("reconnect the provider"), "{message}");
        assert!(!message.contains("chatgpt-access-token"));
        assert!(!message.contains("chatgpt-refresh-token"));
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn duplicate_start_cancels_prior_flow_and_cancel_is_idempotent() {
        let env = test_env("oauth-root-master-duplicate").await;
        let server = StubServer::start(|_| StubResponse::status(404, "not found"));
        let service = service_for(&env, &server.base);
        let scope = || ProviderConnectionScope::Personal {
            owner_id: "local-user".to_string(),
        };
        let first = service
            .begin(
                Some("flow-one".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                None,
                scope(),
            )
            .await
            .expect("first flow");
        assert_eq!(first.state, OAuthFlowStateDto::Pending);
        let (_first_redirect, first_port) = redirect_of(&first);

        let second = service
            .begin(
                Some("flow-two".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                None,
                scope(),
            )
            .await
            .expect("second flow");
        assert_eq!(second.state, OAuthFlowStateDto::Pending);
        assert_eq!(
            service.status("flow-one").expect("first status").state,
            OAuthFlowStateDto::Cancelled
        );
        wait_until_refused(first_port).await;
        let (_second_redirect, second_port) = redirect_of(&second);

        let cancelled = service.cancel("flow-two").expect("cancel second flow");
        assert_eq!(cancelled.state, OAuthFlowStateDto::Cancelled);
        wait_until_refused(second_port).await;
        let cancelled_again = service.cancel("flow-two").expect("cancel idempotent");
        assert_eq!(cancelled_again.state, OAuthFlowStateDto::Cancelled);
        assert_eq!(
            service.status("flow-two").expect("second status").state,
            OAuthFlowStateDto::Cancelled
        );

        let duplicate = service
            .begin(
                Some("flow-one".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                None,
                scope(),
            )
            .await
            .expect_err("duplicate flow id");
        assert_eq!(duplicate.code(), "oauth_flow_exists");

        let invalid = service
            .begin(
                Some("bad flow/id".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                None,
                scope(),
            )
            .await
            .expect_err("invalid flow id");
        assert_eq!(invalid.code(), "invalid_flow_id");

        let unsupported = service
            .begin(Some("flow-openai".to_string()), "openai", None, scope())
            .await
            .expect_err("unsupported provider");
        assert_eq!(unsupported.code(), "unsupported_provider");

        let missing_status = service.status("missing-flow").expect_err("missing status");
        assert_eq!(missing_status.code(), "oauth_flow_not_found");
        let missing_cancel = service.cancel("missing-flow").expect_err("missing cancel");
        assert_eq!(missing_cancel.code(), "oauth_flow_not_found");

        assert!(env
            .store
            .records_for_provider(CHATGPT_OAUTH_PROVIDER_ID)
            .is_empty());
        let connections = ProviderConnectionStore::new(env.pool.clone())
            .list()
            .await
            .expect("list connections");
        assert!(connections.is_empty());
        let requests = server.stop();
        assert!(
            requests.is_empty(),
            "cancelled loopback flows must not issue HTTP requests: {requests:?}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn cancel_during_blocked_token_exchange_leaves_no_connection() {
        let env = test_env("oauth-root-master-cancel-race").await;
        let gate = TokenGate::new();
        let gate_for_server = Arc::clone(&gate);
        let server = StubServer::start(move |request| match request.path.as_str() {
            "/api/accounts/oauth/token" => {
                gate_for_server.block_exchange();
                StubResponse::json(
                    r#"{"access_token":"late-access","refresh_token":"late-refresh","token_type":"Bearer","expires_in":3600}"#,
                )
            }
            "/v1/models" => StubResponse::json(
                r#"{"models":[{"slug":"should-not-query","visibility":"list","display_name":"Should Not Query"}]}"#,
            ),
            _ => StubResponse::status(404, "not found"),
        });
        let _release_guard = GateReleaseGuard {
            gate: Arc::clone(&gate),
        };
        let _chatgpt_guard =
            set_oauth_test_base(CHATGPT_OAUTH_PROVIDER_ID, &format!("{}/v1", server.base));
        let service = service_for(&env, &server.base);
        let flow = service
            .begin(
                Some("chatgpt-cancel-race".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                Some("chatgpt-cancel".to_string()),
                ProviderConnectionScope::Personal {
                    owner_id: "local-user".to_string(),
                },
            )
            .await
            .expect("flow starts");
        let (redirect_uri, _port) = redirect_of(&flow);
        let state = query_map(flow.authorization_url.as_deref().expect("auth url"))
            .remove("state")
            .expect("state");
        let (status, _body) = send_callback(
            &redirect_uri,
            vec![
                ("state".to_string(), state),
                ("code".to_string(), "race-code".to_string()),
                ("client_id".to_string(), "race-client".to_string()),
            ],
        )
        .await;
        assert_eq!(status, 200);

        let deadline = Instant::now() + Duration::from_secs(5);
        while !gate.started() {
            assert!(Instant::now() < deadline, "token exchange did not start");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let cancelled = service
            .cancel("chatgpt-cancel-race")
            .expect("cancel during exchange");
        assert_eq!(cancelled.state, OAuthFlowStateDto::Cancelled);
        assert!(cancelled.connection_id.is_none());

        gate.release();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !gate.finished() {
            assert!(
                Instant::now() < deadline,
                "blocked token exchange did not finish"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;

        let snapshot = service.status("chatgpt-cancel-race").expect("final status");
        assert_eq!(snapshot.state, OAuthFlowStateDto::Cancelled);
        assert!(snapshot.connection_id.is_none());
        assert!(env
            .store
            .records_for_provider(CHATGPT_OAUTH_PROVIDER_ID)
            .is_empty());
        let connections = ProviderConnectionStore::new(env.pool.clone())
            .list()
            .await
            .expect("list");
        assert!(connections.is_empty());
        drop(service);
        let requests = server.stop();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/api/accounts/oauth/token")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/v1/models")
                .count(),
            0,
            "cancelled flow must not probe the provider"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn device_expiry_marks_flow_expired() {
        let env = test_env("oauth-root-master-device-expiry").await;
        let server = StubServer::start(|request| match request.path.as_str() {
            "/oauth2/device/code" => StubResponse::json(
                r#"{"device_code":"expiring-device","user_code":"EXPIRE","verification_uri":"https://accounts.x.ai/device","expires_in":1,"interval":1}"#,
            ),
            _ => StubResponse::status(404, "not found"),
        });
        let service = service_for(&env, &server.base);
        let flow = service
            .begin(
                Some("xai-expiring".to_string()),
                XAI_OAUTH_PROVIDER_ID,
                Some("xai-expiring".to_string()),
                ProviderConnectionScope::Personal {
                    owner_id: "local-user".to_string(),
                },
            )
            .await
            .expect("device flow starts");
        assert_eq!(flow.state, OAuthFlowStateDto::Pending);
        let expired = wait_terminal(&service, "xai-expiring").await;
        assert_eq!(expired.state, OAuthFlowStateDto::Expired);
        assert_eq!(expired.error_code.as_deref(), Some("oauth_flow_expired"));
        assert!(expired
            .error_message
            .as_deref()
            .is_some_and(|message| message.contains("expired")));
        assert!(expired.connection_id.is_none());
        assert!(env
            .store
            .records_for_provider(XAI_OAUTH_PROVIDER_ID)
            .is_empty());
        let requests = server.stop();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/oauth2/device/code")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/oauth2/token")
                .count(),
            0,
            "expired device flow never polls the token endpoint"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn failed_token_exchange_redacts_provider_details() {
        let env = test_env("oauth-root-master-failure-redaction").await;
        let server = StubServer::start(|request| match request.path.as_str() {
            "/api/accounts/oauth/token" => StubResponse::status(
                400,
                r#"{"error":"invalid_grant","error_description":"secret-provider-detail rejected","refresh_token":"provider-leaked-refresh","access_token":"provider-leaked-access"}"#,
            ),
            _ => StubResponse::status(404, "not found"),
        });
        let _chatgpt_guard =
            set_oauth_test_base(CHATGPT_OAUTH_PROVIDER_ID, &format!("{}/v1", server.base));
        let service = service_for(&env, &server.base);
        let flow = service
            .begin(
                Some("chatgpt-failing".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                Some("chatgpt-failing".to_string()),
                ProviderConnectionScope::Personal {
                    owner_id: "local-user".to_string(),
                },
            )
            .await
            .expect("flow starts");
        let (redirect_uri, _port) = redirect_of(&flow);
        let state = query_map(flow.authorization_url.as_deref().expect("auth url"))
            .remove("state")
            .expect("state");
        let (status, _body) = send_callback(
            &redirect_uri,
            vec![
                ("state".to_string(), state),
                ("code".to_string(), "auth-code-secret-999".to_string()),
                ("client_id".to_string(), "issued-client-fail".to_string()),
            ],
        )
        .await;
        assert_eq!(status, 200);
        let failed = wait_terminal(&service, "chatgpt-failing").await;
        assert_eq!(failed.state, OAuthFlowStateDto::Failed);
        assert_eq!(failed.error_code.as_deref(), Some("invalid_grant"));
        assert_eq!(
            failed.error_message.as_deref(),
            Some("OAuth endpoint returned HTTP 400 (invalid_grant)")
        );
        assert!(failed.connection_id.is_none());
        let dto = failed.to_dto();
        let serialized = serde_json::to_string(&dto).expect("serialize");
        let debug = format!("{dto:?}");
        for text in [&serialized, &debug] {
            for secret in [
                "auth-code-secret-999",
                "secret-provider-detail",
                "provider-leaked-refresh",
                "provider-leaked-access",
                "issued-client-fail",
            ] {
                assert!(
                    !text.contains(secret),
                    "flow output leaked {secret:?}: {text}"
                );
            }
        }
        assert!(env
            .store
            .records_for_provider(CHATGPT_OAUTH_PROVIDER_ID)
            .is_empty());
        let connections = ProviderConnectionStore::new(env.pool.clone())
            .list()
            .await
            .expect("list");
        assert!(connections.is_empty());
        let requests = server.stop();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/api/accounts/oauth/token")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/v1/models")
                .count(),
            0
        );
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn dropping_service_releases_listener_and_clears_flows() {
        let env = test_env("oauth-root-master-drop").await;
        let server = StubServer::start(|_| StubResponse::status(404, "not found"));
        let service = service_for(&env, &server.base);
        let flow = service
            .begin(
                Some("chatgpt-dropped".to_string()),
                CHATGPT_OAUTH_PROVIDER_ID,
                Some("chatgpt-dropped".to_string()),
                ProviderConnectionScope::Personal {
                    owner_id: "local-user".to_string(),
                },
            )
            .await
            .expect("flow starts");
        let (_redirect, port) = redirect_of(&flow);
        assert_eq!(
            service.status("chatgpt-dropped").expect("status").state,
            OAuthFlowStateDto::Pending
        );
        drop(service);
        wait_until_refused(port).await;
        let restarted = service_for(&env, &server.base);
        let error = restarted
            .status("chatgpt-dropped")
            .expect_err("flow does not survive service restart");
        assert_eq!(error.code(), "oauth_flow_not_found");
        assert!(env
            .store
            .records_for_provider(CHATGPT_OAUTH_PROVIDER_ID)
            .is_empty());
        let connections = ProviderConnectionStore::new(env.pool.clone())
            .list()
            .await
            .expect("list");
        assert!(connections.is_empty());
        let requests = server.stop();
        assert!(requests.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn daemon_routes_oauth_flows_and_connection_delete_cancels_and_revokes() {
        let env = test_env("oauth-root-master-daemon").await;
        let server = StubServer::start(|request| match request.path.as_str() {
            "/api/accounts/oauth/token" => StubResponse::json(
                r#"{"access_token":"chatgpt-daemon-access","refresh_token":"chatgpt-daemon-refresh","token_type":"Bearer","expires_in":3600}"#,
            ),
            "/v1/models" => {
                if request.header("authorization") == Some("Bearer chatgpt-daemon-access") {
                    StubResponse::json(
                        r#"{"models":[{"slug":"gpt-daemon-test","visibility":"list","display_name":"GPT Daemon Test","context_window":128000}]}"#,
                    )
                } else {
                    StubResponse::status(401, r#"{"error":{"message":"unauthorized"}}"#)
                }
            }
            "/api/accounts/oauth/revoke" => StubResponse::json("{}"),
            _ => StubResponse::status(404, "not found"),
        });
        let chatgpt_guard =
            set_oauth_test_base(CHATGPT_OAUTH_PROVIDER_ID, &format!("{}/v1", server.base));
        let service = Arc::new(OAuthFlowService::with_config_factory(
            Arc::clone(&env.provisioner),
            {
                let base = server.base.clone();
                Arc::new(move |kind, host_id| test_provider_config(kind, host_id, &base))
            },
        ));
        let mut daemon = CoreDaemon::new(Some(env.pool.clone()), None, None);
        daemon.eggpool_provisioner = Some(Arc::clone(&env.provisioner));
        daemon.oauth_flows = Some(Arc::clone(&service));

        let first = daemon_begin_flow(
            &daemon,
            "daemon-flow-1",
            CHATGPT_OAUTH_PROVIDER_ID,
            Some("chatgpt-daemon"),
        )
        .await;
        assert_eq!(first.flow_id, "daemon-flow-1");
        assert_eq!(first.state, OAuthFlowStateDto::Pending);
        let auth_url = first.authorization_url.clone().expect("authorization url");
        let query = query_map(&auth_url);
        let state = query.get("state").cloned().expect("state");
        let redirect = query.get("redirect_uri").cloned().expect("redirect_uri");
        let (status, body) = send_callback(
            &redirect,
            vec![
                ("state".to_string(), state),
                ("code".to_string(), "daemon-code".to_string()),
                ("client_id".to_string(), "issued-client-daemon".to_string()),
            ],
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("Sign-in received"), "{body}");
        let completed = wait_daemon_flow(&daemon, "daemon-flow-1", |flow| {
            flow.state == OAuthFlowStateDto::Completed
        })
        .await;
        let connection_id = completed.connection_id.clone().expect("connection id");
        assert!(completed.error_code.is_none());
        let flow_debug = format!("{completed:?}");
        for secret in [
            "chatgpt-daemon-access",
            "chatgpt-daemon-refresh",
            "daemon-code",
            "issued-client-daemon",
        ] {
            assert!(
                !flow_debug.contains(secret),
                "daemon flow DTO leaked {secret:?}"
            );
        }

        let second = daemon_begin_flow(
            &daemon,
            "daemon-flow-2",
            CHATGPT_OAUTH_PROVIDER_ID,
            Some("chatgpt-pending"),
        )
        .await;
        assert_eq!(second.state, OAuthFlowStateDto::Pending);
        let second_query = query_map(
            second
                .authorization_url
                .as_deref()
                .expect("second auth url"),
        );
        let second_redirect = second_query
            .get("redirect_uri")
            .expect("second redirect")
            .clone();
        let second_port = url::Url::parse(&second_redirect)
            .expect("second redirect URI")
            .port()
            .expect("second redirect port");

        let connection_store = ProviderConnectionStore::new(env.pool.clone());
        let parsed_id = ProviderConnectionId::parse(&connection_id).expect("connection id");
        let connection = connection_store
            .get(&parsed_id)
            .await
            .expect("lookup")
            .expect("connection");
        assert_eq!(connection.state, ProviderConnectionState::Active);
        let delete_response = daemon
            .handle_request(new_request(
                "delete-connection".to_string(),
                CoreRequest::ConnectionDelete {
                    connection_id: connection_id.clone(),
                    expected_revision: connection.revision,
                },
            ))
            .await
            .expect("delete dispatch");
        assert!(
            matches!(delete_response, CoreResponse::Ack),
            "unexpected delete response: {delete_response:?}"
        );
        assert!(connection_store
            .get(&parsed_id)
            .await
            .expect("lookup after delete")
            .is_none());
        assert!(env
            .store
            .records_for_provider(CHATGPT_OAUTH_PROVIDER_ID)
            .is_empty());
        let second_after_delete = wait_daemon_flow(&daemon, "daemon-flow-2", |flow| {
            flow.state == OAuthFlowStateDto::Cancelled
        })
        .await;
        assert!(second_after_delete.connection_id.is_none());
        wait_until_refused(second_port).await;

        let setup_response = daemon
            .handle_request(new_request(
                "setup-list".to_string(),
                CoreRequest::ProviderSetupList,
            ))
            .await
            .expect("setup list dispatch");
        let providers = match setup_response {
            CoreResponse::ProviderSetupList { providers } => providers,
            other => panic!("unexpected setup list response: {other:?}"),
        };
        let chatgpt_entry = providers
            .iter()
            .find(|entry| entry.id == CHATGPT_OAUTH_PROVIDER_ID)
            .expect("chatgpt oauth entry");
        assert!(chatgpt_entry.connectable);
        assert_eq!(chatgpt_entry.auth_flow, "oauth_loopback");
        assert_eq!(chatgpt_entry.credential_kinds, vec!["bearer".to_string()]);
        assert!(!chatgpt_entry.requires_endpoint);
        assert_eq!(chatgpt_entry.endpoint_policy, "fixed");
        let xai_entry = providers
            .iter()
            .find(|entry| entry.id == XAI_OAUTH_PROVIDER_ID)
            .expect("xai oauth entry");
        assert!(xai_entry.connectable);
        assert_eq!(xai_entry.auth_flow, "oauth_device");
        assert_eq!(xai_entry.credential_kinds, vec!["bearer".to_string()]);
        assert!(!xai_entry.requires_endpoint);

        let static_response = daemon
            .handle_request(new_request(
                "static-create".to_string(),
                CoreRequest::ProviderConnectionCreate {
                    request: CreateProviderConnectionRequest {
                        provider_id: CHATGPT_OAUTH_PROVIDER_ID.to_string(),
                        endpoint: None,
                        port: None,
                        tls_policy: None,
                        credential: Some(
                            SecretInput::new("sk-static-chatgpt-rejected").expect("secret"),
                        ),
                        credential_kind: ProviderCredentialKind::ApiKey,
                        display_name: None,
                        scope: ProviderConnectionScope::Personal {
                            owner_id: "local-user".to_string(),
                        },
                        operation_id: None,
                    },
                },
            ))
            .await
            .expect("static create dispatch");
        match static_response {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "oauth_flow_required");
                assert!(!message.contains("sk-static-chatgpt-rejected"));
            }
            other => panic!("expected typed static-create rejection, got {other:?}"),
        }

        let bare = CoreDaemon::new(None, None, None);
        let bare_status = bare
            .handle_request(new_request(
                "bare-status".to_string(),
                CoreRequest::ProviderOAuthStatus {
                    flow_id: "daemon-flow-1".to_string(),
                },
            ))
            .await
            .expect("bare status dispatch");
        match bare_status {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "provider_connections_unavailable");
                assert!(message.contains("credential store"), "{message}");
            }
            other => panic!("expected unavailable error, got {other:?}"),
        }
        let bare_begin = bare
            .handle_request(new_request(
                "bare-begin".to_string(),
                CoreRequest::ProviderOAuthBegin {
                    provider_id: XAI_OAUTH_PROVIDER_ID.to_string(),
                    display_name: None,
                    scope: ProviderConnectionScope::Personal {
                        owner_id: "local-user".to_string(),
                    },
                    flow_id: Some("bare-flow".to_string()),
                },
            ))
            .await
            .expect("bare begin dispatch");
        match bare_begin {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "provider_connections_unavailable");
                assert!(message.contains("credential store"), "{message}");
            }
            other => panic!("expected unavailable error, got {other:?}"),
        }

        drop(bare);
        drop(daemon);
        drop(service);
        drop(chatgpt_guard);
        let requests = server.stop();
        let token_requests: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/api/accounts/oauth/token")
            .collect();
        assert_eq!(token_requests.len(), 1);
        let token_form = token_requests[0].form();
        assert_eq!(
            token_form.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            token_form.get("code").map(String::as_str),
            Some("daemon-code")
        );
        assert_eq!(
            token_form.get("client_id").map(String::as_str),
            Some("issued-client-daemon")
        );
        let models: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/v1/models")
            .collect();
        assert_eq!(models.len(), 1);
        assert_eq!(
            models[0].header("authorization"),
            Some("Bearer chatgpt-daemon-access")
        );
        let revokes: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/api/accounts/oauth/revoke")
            .collect();
        assert_eq!(revokes.len(), 1, "deletion revokes the stored OAuth grant");
        let revoke_form = revokes[0].form();
        assert_eq!(
            revoke_form.get("token").map(String::as_str),
            Some("chatgpt-daemon-refresh")
        );
        assert_eq!(
            revoke_form.get("token_type_hint").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            revoke_form.get("client_id").map(String::as_str),
            Some("issued-client-daemon")
        );
    }

    #[test]
    fn oauth_requests_are_authorized_as_opaque_configure_or_read() {
        let begin = CoreRequest::ProviderOAuthBegin {
            provider_id: XAI_OAUTH_PROVIDER_ID.to_string(),
            display_name: None,
            scope: ProviderConnectionScope::Personal {
                owner_id: "local-user".to_string(),
            },
            flow_id: None,
        };
        let descriptor = operation_descriptor(&begin);
        assert_eq!(descriptor.operation, "provider_oauth_begin");
        assert_eq!(descriptor.scope_kind, ScopeKind::Opaque);
        assert_eq!(descriptor.capability, Some(Capability::ProjectConfigure));

        let status = operation_descriptor(&CoreRequest::ProviderOAuthStatus {
            flow_id: "flow".to_string(),
        });
        assert_eq!(status.operation, "provider_oauth_status");
        assert_eq!(status.scope_kind, ScopeKind::Opaque);
        assert_eq!(status.capability, Some(Capability::ProjectRead));

        let cancel = operation_descriptor(&CoreRequest::ProviderOAuthCancel {
            flow_id: "flow".to_string(),
        });
        assert_eq!(cancel.operation, "provider_oauth_cancel");
        assert_eq!(cancel.scope_kind, ScopeKind::Opaque);
        assert_eq!(cancel.capability, Some(Capability::ProjectConfigure));

        // OAuth flow requests carry only opaque flow identifiers and provider
        // bindings; no request variant accepts a token or client secret.
        let encoded = serde_json::to_string(&begin).expect("request serializes");
        assert!(encoded.contains("provider_o_auth_begin"), "{encoded}");
        assert!(!encoded.contains("access_token"), "{encoded}");
        assert!(!encoded.contains("refresh_token"), "{encoded}");
    }
}
