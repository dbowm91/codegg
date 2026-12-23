//! Daemon-owned provider-connection provisioning: a narrow slice over the encrypted
//! credential store and provider-connection metadata, canonical via
//! [`ProviderConnectionProvisioner`]; Eggpool is a compatible-proxy preset.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{
    collections::{hash_map::DefaultHasher, HashSet},
    hash::{Hash, Hasher},
};

use dashmap::DashMap;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use codegg_config::config_write::{apply_delta, apply_deltas_to_path, ConfigDelta};
use codegg_config::schema::{
    AuthConfig as ConfigAuthConfig, ConnectionDeclaration, ConnectionScope, ConnectionScopeKind,
    ConnectionTlsPolicy,
};
use codegg_config::ConfigLayerKind;
use codegg_core::identity::{PrincipalId, ProjectId, ProviderConnectionId};
use codegg_core::provider_connections::{
    Endpoint, NewProviderConnection, ProviderConnection, ProviderConnectionState, ProviderKind,
    ProviderScope, SecretBindingLocator, SecretRef, TlsPolicy,
};
use codegg_protocol::provider::{
    ConnectionHealthDto, ConnectionProvisioningStatusDto, ConnectionRefreshStatusDto,
    ConnectionRotateChange, ConnectionRotateStatusDto, CreateEggpoolConnectionRequest,
    CreateEggpoolConnectionResult, CreateProviderConnectionRequest, EggpoolConnectionScope,
    EggpoolTlsPolicy, ProviderConnectionImportReportDto, ProviderConnectionImportSkipDto,
    ProviderConnectionScope, ProviderConnectionSummaryDto, ProviderCredentialKind,
    ProviderModelDto, ProviderTlsPolicy, SecretInputRef,
};
use codegg_providers::qualification::{CatalogOutcome, CredentialVerification};
use codegg_providers::setup_catalog::{
    self, SetupAuthFlow, SetupEndpointPolicy, SetupProbeStrategy, AZURE_ID, CUSTOM_COMPATIBLE_ID,
    EGGPOOL_PRESET_ID,
};

const WORKFLOW_TIMEOUT: Duration = Duration::from_secs(20);
type RefreshCell = tokio::sync::OnceCell<Result<ConnectionRefreshStatusDto, RefreshError>>;
type RefreshFlights = DashMap<ProviderConnectionId, Arc<RefreshCell>>;

#[derive(Debug, Error)]
pub enum EggpoolError {
    #[error("invalid Eggpool endpoint: {0}")]
    InvalidEndpoint(String),
    #[error("invalid connection scope: {0}")]
    InvalidScope(String),
    #[error("unsupported provider '{0}'")]
    UnsupportedProvider(String),
    #[error("credential kind is not supported by this provider")]
    UnsupportedCredentialKind,
    #[error("credential is required for this provider")]
    CredentialRequired,
    #[error("provider '{0}' requires an OAuth sign-in flow")]
    OAuthFlowRequired(String),
    #[error("credential store unavailable")]
    CredentialStore,
    #[error(
        "no usable master key for existing encrypted material; restore the historical CODEGG_MASTER_KEY"
    )]
    MasterKeyMissing,
    #[error("connection provisioning conflict")]
    Conflict,
    #[error("connection name '{0}' is already in use for this provider")]
    NameTaken(String),
    #[error("connection provisioning was cancelled")]
    Cancelled,
    #[error("Eggpool probe failed: {0:?}")]
    Probe(ProbeReason),
    #[error("connection persistence failed")]
    Storage,
    #[error("global provider connection configuration could not be read")]
    DeclarationRead,
    #[error(
        "global provider connection declaration changed during write; retry after re-reading it"
    )]
    DeclarationConflict,
    #[error("global provider connection declaration could not be written")]
    DeclarationWrite,
    #[error("provider connection declaration is invalid or cannot be materialized")]
    InvalidDeclaration,
    #[error("provider connection declaration is not in the global configuration layer")]
    GlobalDeclarationRequired,
    #[error("rotation failed: {0}")]
    Rotation(#[from] RotationError),
    #[error("refresh failed: {0}")]
    Refresh(#[from] RefreshError),
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RotationError {
    #[error("connection not found")]
    NotFound,
    #[error("connection revision is stale")]
    StaleRevision,
    #[error("connection lifecycle state does not permit rotation")]
    InvalidState,
    #[error("rotation secret handle is unavailable")]
    SecretUnavailable,
    #[error("endpoint policy rejected")]
    EndpointPolicy,
    #[error("rotation probe failed")]
    ProbeFailed,
    #[error("credential was rejected by the provider")]
    CredentialRejected,
    #[error("rotation cancelled")]
    Cancelled,
    #[error("rotation persistence failed")]
    Storage,
    #[error("the rotated declaration is not valid: {0}")]
    DeclarationInvalid(String),
    #[error("the configuration file changed while the rotation was committing")]
    DeclarationConflict,
    #[error("the configuration file could not be written")]
    DeclarationWrite,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RefreshError {
    #[error("connection not found")]
    NotFound,
    #[error("connection revision is stale")]
    StaleRevision,
    #[error("connection is disabled")]
    Disabled,
    #[error("credential is missing")]
    CredentialMissing,
    #[error("credential was rejected by the provider")]
    CredentialRejected,
    #[error("connection is tombstoned")]
    Tombstoned,
    #[error("refresh probe timed out")]
    Timeout,
    #[error("endpoint policy rejected")]
    EndpointPolicy,
    #[error("bounded provider response rejected")]
    BoundedBody,
    #[error("refresh was cancelled")]
    Cancelled,
    #[error("refresh is backing off after a recent failure")]
    Backoff,
    #[error("refresh persistence failed")]
    Storage,
    #[error("refresh failed")]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeReason {
    AuthenticationFailed,
    Unreachable,
    Timeout,
    TlsFailed,
    RedirectDisallowed,
    UnsupportedApi,
    InvalidJson,
    EmptyCatalog,
    CatalogOversized,
    Cancelled,
}

impl ProbeReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::AuthenticationFailed => "authentication_failed",
            Self::Unreachable => "endpoint_unreachable",
            Self::Timeout => "probe_timeout",
            Self::TlsFailed => "tls_failed",
            Self::RedirectDisallowed => "redirect_disallowed",
            Self::UnsupportedApi => "unsupported_api",
            Self::InvalidJson => "invalid_json",
            Self::EmptyCatalog => "empty_catalog",
            Self::CatalogOversized => "catalog_oversized",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Input for provisioning one OAuth-backed provider connection.
pub struct OAuthConnectionProvisionRequest {
    pub kind: codegg_providers::OAuthProviderKind,
    pub credentials: eggpass_auth::Credentials,
    pub display_name: Option<String>,
    pub scope: ProviderConnectionScope,
    pub operation_id: Option<String>,
}

#[derive(Debug, Clone)]
enum ProvisionCredential<'a> {
    None,
    Static(&'a str),
    OAuth {
        kind: codegg_providers::OAuthProviderKind,
        credentials: &'a eggpass_auth::Credentials,
    },
}

impl ProvisionCredential<'_> {
    fn is_some(&self) -> bool {
        !matches!(self, Self::None)
    }
}

#[derive(Debug, Clone)]
struct NormalizedSpec {
    provider_id: String,
    provider_storage_key: String,
    endpoint: Endpoint,
    tls_policy: TlsPolicy,
    scope: ProviderScope,
    display_name: String,
    credential_kind: codegg_providers::CredentialKind,
    probe_strategy: SetupProbeStrategy,
    has_credential: bool,
}

#[derive(Debug, Clone)]
struct ProbedModel {
    id: String,
    name: String,
    context_window: u64,
    max_output_tokens: Option<u64>,
    supports_tools: bool,
    supports_vision: bool,
}

#[derive(Debug, Clone)]
struct ProbeResult {
    models: Vec<ProbedModel>,
    catalog_revision: String,
    duration_ms: u64,
    /// What this probe proved about the credential (catalog reachability is separate).
    credential: CredentialVerification,
}

struct RotationSecret {
    value: String,
    expires_at: Instant,
}

/// What one import run did or would have done; never carries a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionImportReport {
    pub run_id: String,
    pub dry_run: bool,
    pub file: String,
    pub declarations_written: Vec<String>,
    pub adopted: Vec<String>,
    pub skipped: Vec<ConnectionImportSkip>,
}

impl ConnectionImportReport {
    pub fn to_dto(&self) -> ProviderConnectionImportReportDto {
        ProviderConnectionImportReportDto {
            run_id: self.run_id.clone(),
            dry_run: self.dry_run,
            file: self.file.clone(),
            declarations_written: self.declarations_written.clone(),
            adopted: self.adopted.clone(),
            skipped: self
                .skipped
                .iter()
                .map(|skip| ProviderConnectionImportSkipDto {
                    id: skip.id.clone(),
                    reason: skip.reason.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionImportSkip {
    pub id: String,
    pub reason: String,
}

/// Crash-consistency: per-connection maps are ephemeral caches; the SQL store is
/// authoritative, and multi-map updates may drop cached status rebuilt on demand.
/// Canonical provider-neutral provisioning service; `EggpoolProvisioner` is an alias.
#[derive(Clone)]
pub struct ProviderConnectionProvisioner {
    pool: sqlx::SqlitePool,
    credential_store: Option<Arc<codegg_providers::CredentialStore>>,
    declaration_config_path: Option<PathBuf>,
    #[cfg(test)]
    _test_declaration_config_dir: Option<Arc<tempfile::TempDir>>,
    operations: Arc<DashMap<String, CancellationToken>>,
    refreshes: Arc<RefreshFlights>,
    refresh_statuses: Arc<DashMap<String, ConnectionRefreshStatusDto>>,
    rotation_secrets: Arc<DashMap<String, RotationSecret>>,
    rotation_statuses: Arc<DashMap<String, ConnectionRotateStatusDto>>,
    refresh_cap: Arc<Semaphore>,
    refresh_failures: Arc<DashMap<ProviderConnectionId, u32>>,
    refresh_next_at: Arc<DashMap<ProviderConnectionId, Instant>>,
    background_started: Arc<AtomicBool>,
    reconciled: Arc<AtomicBool>,
}

/// Compatibility alias for the historical Eggpool-specific service name.
pub type EggpoolProvisioner = ProviderConnectionProvisioner;
pub type ProviderProvisionError = EggpoolError;

/// Identity of the connection being provisioned, threaded as one value.
#[derive(Clone, Copy)]
struct ProvisioningTarget<'a> {
    operation_id: &'a str,
    connection_id: &'a ProviderConnectionId,
    account_id: &'a str,
    connection: &'a NewProviderConnection,
}

impl ProviderConnectionProvisioner {
    /// The daemon's provisioner, writing to the user's global configuration file.
    /// Crate-private because it resolves the user's own file; tests pass an isolated path.
    pub(crate) fn new(pool: sqlx::SqlitePool) -> Self {
        let credential_store = codegg_providers::CredentialStore::at_default_location()
            .ok()
            .map(Arc::new);
        Self::with_credential_store(pool, credential_store)
    }

    /// Crate-private for the same reason: resolves the user's global configuration file.
    pub(crate) fn with_credential_store(
        pool: sqlx::SqlitePool,
        credential_store: Option<Arc<codegg_providers::CredentialStore>>,
    ) -> Self {
        #[cfg(test)]
        let provisioner = {
            let directory =
                Arc::new(tempfile::tempdir().expect("isolated provider config directory"));
            let path = directory.path().join("codegg.yaml");
            let mut provisioner = Self::build(pool, credential_store, Some(path));
            provisioner._test_declaration_config_dir = Some(directory);
            provisioner
        };
        #[cfg(not(test))]
        let provisioner = Self::build(pool, credential_store, None);
        provisioner
    }

    /// A provisioner whose declarations are written to `declaration_config_path`.
    /// Tests must name an isolated file because the declaration write is real.
    pub fn with_credential_store_and_config_path(
        pool: sqlx::SqlitePool,
        credential_store: Option<Arc<codegg_providers::CredentialStore>>,
        declaration_config_path: PathBuf,
    ) -> Self {
        Self::build(pool, credential_store, Some(declaration_config_path))
    }

    fn build(
        pool: sqlx::SqlitePool,
        credential_store: Option<Arc<codegg_providers::CredentialStore>>,
        declaration_config_path: Option<PathBuf>,
    ) -> Self {
        Self {
            pool,
            credential_store,
            declaration_config_path,
            #[cfg(test)]
            _test_declaration_config_dir: None,
            operations: Arc::new(DashMap::new()),
            refreshes: Arc::new(DashMap::new()),
            refresh_statuses: Arc::new(DashMap::new()),
            rotation_secrets: Arc::new(DashMap::new()),
            rotation_statuses: Arc::new(DashMap::new()),
            refresh_cap: Arc::new(Semaphore::new(
                codegg_config::schema::Config::load()
                    .ok()
                    .and_then(|config| config.provider_connections)
                    .map(|config| config.global_refresh_cap.max(1))
                    .unwrap_or(4),
            )),
            refresh_failures: Arc::new(DashMap::new()),
            refresh_next_at: Arc::new(DashMap::new()),
            background_started: Arc::new(AtomicBool::new(false)),
            reconciled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Start the optional bounded health refresh loop; disabled by default, never part of daemon startup.
    pub fn start_background_refresh(self: &Arc<Self>) {
        let enabled = codegg_config::schema::Config::load()
            .ok()
            .and_then(|config| config.provider_connections)
            .map(|config| config.background_refresh)
            .unwrap_or(false);
        if !enabled || self.background_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let provisioner = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                let store = codegg_core::provider_connections::ProviderConnectionStore::new(
                    provisioner.pool.clone(),
                );
                let Ok(connections) = store.list().await else {
                    continue;
                };
                for connection in connections {
                    if connection.state != ProviderConnectionState::Active {
                        continue;
                    }
                    if let Err(error) = provisioner
                        .refresh(&connection.id, connection.revision)
                        .await
                    {
                        tracing::warn!(?error, connection_id = %connection.id, "eggpool background refresh failed");
                    }
                }
            }
        });
    }

    pub(crate) fn credential_store_handle(&self) -> Option<Arc<codegg_providers::CredentialStore>> {
        self.credential_store.clone()
    }

    /// The provider reference and stored OAuth credential for one connection, read before deletion.
    pub(crate) async fn connection_secret_context(
        &self,
        connection_id: &ProviderConnectionId,
    ) -> Option<(String, Option<eggpass_auth::Credentials>)> {
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        let connection = store.get(connection_id).await.ok().flatten()?;
        let binding = connection.secret_binding?;
        let credentials = self.credential_store.as_ref().and_then(|store| {
            store
                .oauth_credentials(&binding.provider_ref, Some(&binding.account_ref))
                .ok()
                .flatten()
        });
        Some((binding.provider_ref, credentials))
    }

    /// Compatibility adapter: legacy Eggpool-named request runs through the generic service.
    pub async fn create(
        &self,
        request: CreateEggpoolConnectionRequest,
    ) -> Result<CreateEggpoolConnectionResult, EggpoolError> {
        self.create_connection(CreateProviderConnectionRequest::from(request))
            .await
    }

    /// Provision one durable provider connection through the shared sequence: validate/
    /// normalize → global declaration → journal → credential write → bounded probe/model
    /// discovery → materialized connection and catalog. No network I/O in the final SQLite transaction; secrets never reach SQLite, logs, or responses.
    pub async fn create_connection(
        &self,
        request: CreateProviderConnectionRequest,
    ) -> Result<CreateEggpoolConnectionResult, EggpoolError> {
        self.create_connection_inner(request, None).await
    }

    /// Provision from a completed daemon-owned OAuth flow through the same pipeline as static provisioning.
    pub async fn create_oauth_connection(
        &self,
        request: OAuthConnectionProvisionRequest,
    ) -> Result<CreateEggpoolConnectionResult, EggpoolError> {
        let provider_id = request.kind.provider_id().to_string();
        let inner = CreateProviderConnectionRequest {
            provider_id,
            endpoint: None,
            port: None,
            tls_policy: None,
            credential: None,
            credential_kind: ProviderCredentialKind::Bearer,
            display_name: request.display_name,
            scope: request.scope,
            operation_id: request.operation_id,
        };
        self.create_connection_inner(inner, Some((request.kind, request.credentials)))
            .await
    }

    async fn create_connection_inner(
        &self,
        request: CreateProviderConnectionRequest,
        oauth: Option<(
            codegg_providers::OAuthProviderKind,
            eggpass_auth::Credentials,
        )>,
    ) -> Result<CreateEggpoolConnectionResult, EggpoolError> {
        self.reconcile_once().await?;
        let spec = normalize_generic(&request, oauth.as_ref().map(|(kind, _)| *kind))?;
        let operation_id = request
            .operation_id
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| format!("prov-{}", uuid::Uuid::new_v4()));
        let connection_id = ProviderConnectionId::new();
        let account_id = connection_id.as_str().to_owned();
        let secret_ref = SecretRef::new();
        let idempotency_key = idempotency_key(&spec);
        let scope_parts = storage_scope(&spec.scope);
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());

        // Replacement, not refusal: re-running `/connect` under an existing name rotates the
        // credential; a bad key fails without destroying the working configuration. Names identify one connection per endpoint.
        let named = sqlx::query_as::<_, (String, i64, String, String, String, String)>(
            "SELECT id, revision, endpoint, tls_policy, scope_kind, scope_ref FROM provider_connections WHERE provider_kind = ? AND display_name = ? AND state = 'active'",
        )
        .bind(&spec.provider_storage_key)
        .bind(&spec.display_name)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| EggpoolError::Storage)?;
        let superseded = match named.as_slice() {
            [] => None,
            [(id, revision, endpoint, tls, scope_kind, scope_ref)]
                if endpoint.as_str() == spec.endpoint.as_str()
                    && tls.as_str() == tls_key(spec.tls_policy)
                    && scope_kind.as_str() == scope_parts.0
                    && scope_ref.as_str() == scope_parts.1 =>
            {
                Some((id.clone(), *revision))
            }
            _ => return Err(EggpoolError::NameTaken(spec.display_name.clone())),
        };
        if let Some((existing_id, _)) = superseded.as_ref() {
            let existing_id =
                ProviderConnectionId::parse(existing_id).map_err(|_| EggpoolError::Storage)?;
            if !store
                .is_config_materialized(&existing_id)
                .await
                .map_err(|_| EggpoolError::Storage)?
            {
                return Err(EggpoolError::NameTaken(spec.display_name.clone()));
            }
            tracing::info!(
                %existing_id,
                provider = %spec.provider_id,
                "replacing an existing active connection for this provider"
            );
        }

        // In-flight duplicate guard counts only non-terminal states; `committed` provisioning is terminal.
        if sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM provider_provisioning WHERE idempotency_key = ? AND state IN ('staged', 'probing')",
        )
        .bind(&idempotency_key)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| EggpoolError::Storage)?
            > 0
        {
            return Err(EggpoolError::Conflict);
        }

        // `idempotency_key` is UNIQUE for the row's lifetime, so retire superseded terminal rows
        // before inserting a new attempt; otherwise retry-after-disconnect is a permanent Conflict.
        if let Err(error) = sqlx::query(
            "DELETE FROM provider_provisioning WHERE idempotency_key = ? AND state IN ('committed', 'failed', 'cancelled')",
        )
        .bind(&idempotency_key)
        .execute(&self.pool)
        .await
        {
            tracing::warn!(?error, "eggpool superseded provisioning cleanup failed");
            return Err(EggpoolError::Storage);
        }

        let declaration = declaration_for_spec(&spec, &account_id);
        write_global_declaration(
            self.declaration_config_path.as_deref(),
            &connection_id,
            &declaration,
        )?;
        let connection_input = provider_connection_input(&spec, &account_id, secret_ref.clone())?;
        store
            .materialize_declaration(
                &connection_id,
                connection_input.clone(),
                ProviderConnectionState::ProvisioningRotating,
            )
            .await
            .map_err(|_| EggpoolError::Storage)?;

        let now = now_millis();
        sqlx::query(
            "INSERT INTO provider_provisioning (operation_id, connection_id, idempotency_key, provider_kind, display_name, endpoint, tls_policy, scope_kind, scope_ref, secret_ref, secret_provider_ref, secret_account_ref, state, time_created, time_updated) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'staged', ?, ?)",
        )
        .bind(&operation_id)
        .bind(connection_id.as_str())
        .bind(&idempotency_key)
        .bind(&spec.provider_storage_key)
        .bind(&spec.display_name)
        .bind(spec.endpoint.as_str())
        .bind(tls_key(spec.tls_policy))
        .bind(scope_parts.0)
        .bind(scope_parts.1)
        .bind(secret_ref.as_str())
        .bind(&spec.provider_id)
        .bind(&account_id)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|_| EggpoolError::Conflict)?;

        let cancel = CancellationToken::new();
        store
            .add_reference(
                &connection_id,
                codegg_core::provider_connections::ProviderConnectionReferenceKind::ProvisioningOperation,
                &operation_id,
            )
            .await
            .map_err(|_| EggpoolError::Storage)?;
        self.operations.insert(operation_id.clone(), cancel.clone());
        let credential = match oauth.as_ref() {
            Some((kind, credentials)) => ProvisionCredential::OAuth {
                kind: *kind,
                credentials,
            },
            None => match request.credential.as_ref() {
                Some(credential) => ProvisionCredential::Static(credential.expose()),
                None => ProvisionCredential::None,
            },
        };
        let result = self
            .create_inner(
                credential,
                &spec,
                ProvisioningTarget {
                    operation_id: &operation_id,
                    connection_id: &connection_id,
                    account_id: &account_id,
                    connection: &connection_input,
                },
                superseded,
                cancel,
            )
            .await;
        self.operations.remove(&operation_id);
        if result.is_err() {
            if spec.has_credential {
                self.mark_declaration_credential_missing(&connection_id, &connection_input)
                    .await;
            } else {
                if let Err(error) = remove_global_declaration(
                    self.declaration_config_path.as_deref(),
                    &connection_id,
                ) {
                    tracing::warn!(
                        %error,
                        %connection_id,
                        reason = "declaration_removal_failed",
                        "credentialless provider declaration could not be removed"
                    );
                }
                self.mark_declaration_failed(&connection_id, &connection_input)
                    .await;
            }
        }
        if let Err(error) = store
            .remove_reference(
                &connection_id,
                codegg_core::provider_connections::ProviderConnectionReferenceKind::ProvisioningOperation,
                &operation_id,
            )
            .await
        {
            tracing::warn!(?error, %operation_id, "eggpool provisioning reference cleanup failed");
        }
        result
    }

    async fn create_inner(
        &self,
        credential: ProvisionCredential<'_>,
        spec: &NormalizedSpec,
        target: ProvisioningTarget<'_>,
        superseded: Option<(String, i64)>,
        cancel: CancellationToken,
    ) -> Result<CreateEggpoolConnectionResult, EggpoolError> {
        let ProvisioningTarget {
            operation_id,
            connection_id,
            account_id,
            connection,
        } = target;
        let store = if credential.is_some() {
            Some(
                self.credential_store
                    .clone()
                    .ok_or(EggpoolError::CredentialStore)?,
            )
        } else {
            None
        };
        // Credential writes use the create-on-write resolver: pre-existing material without a
        // usable key fails closed as `MasterKeyMissing`; compensation removes exactly this binding.
        if let Some(store) = store.as_ref() {
            let write_result = match &credential {
                ProvisionCredential::None => Ok(()),
                ProvisionCredential::Static(secret) => store.put(
                    &spec.provider_id,
                    Some(account_id),
                    spec.credential_kind,
                    secret,
                    None,
                    Vec::new(),
                ),
                ProvisionCredential::OAuth { kind, credentials } => {
                    store.put_oauth(&spec.provider_id, Some(account_id), *kind, credentials)
                }
            };
            if let Err(error) = write_result {
                self.fail(operation_id, ProbeReason::AuthenticationFailed.code())
                    .await;
                return Err(match error {
                    codegg_providers::AuthError::MasterKeyMissing => EggpoolError::MasterKeyMissing,
                    _ => EggpoolError::CredentialStore,
                });
            }
        }

        if cancel.is_cancelled() {
            self.compensate(
                operation_id,
                &spec.provider_id,
                account_id,
                store.as_ref(),
                None,
            )
            .await;
            return Err(EggpoolError::Cancelled);
        }
        if sqlx::query(
            "UPDATE provider_provisioning SET state = 'probing', time_updated = ? WHERE operation_id = ?",
        )
            .bind(now_millis())
            .bind(operation_id)
            .execute(&self.pool)
            .await
            .is_err()
        {
            self.compensate(
                operation_id,
                &spec.provider_id,
                account_id,
                store.as_ref(),
                Some("connection_storage_error"),
            )
            .await;
            return Err(EggpoolError::Storage);
        }

        // Bounded validation/model discovery runs outside the final transaction.
        let probe_secret = match &credential {
            ProvisionCredential::Static(secret) => *secret,
            _ => "",
        };
        let oauth_credential = match &credential {
            ProvisionCredential::OAuth { .. } => store
                .as_ref()
                .and_then(|store| {
                    store
                        .get_credential(&spec.provider_id, Some(account_id))
                        .ok()
                        .flatten()
                })
                .map(Some)
                .ok_or(EggpoolError::Probe(ProbeReason::AuthenticationFailed)),
            _ => Ok(None),
        };
        let probe = match oauth_credential {
            Err(error) => Err(error),
            Ok(oauth_credential) => match spec.probe_strategy {
                SetupProbeStrategy::AuthenticatedCompatibleCatalog => tokio::time::timeout(
                    WORKFLOW_TIMEOUT,
                    probe(
                        spec.endpoint.as_str(),
                        probe_secret,
                        Some(spec.provider_id.as_str()),
                        cancel.clone(),
                    ),
                )
                .await
                .map_err(|_| EggpoolError::Probe(ProbeReason::Timeout))?
                .map_err(EggpoolError::Probe),
                SetupProbeStrategy::ProviderCatalog => {
                    probe_provider_catalog(spec, probe_secret, oauth_credential, cancel.clone())
                        .await
                        .map_err(EggpoolError::Probe)
                }
            },
        };
        let mut probe = match probe {
            Ok(value) => value,
            Err(EggpoolError::Probe(ProbeReason::Cancelled)) => {
                self.compensate(
                    operation_id,
                    &spec.provider_id,
                    account_id,
                    store.as_ref(),
                    None,
                )
                .await;
                return Err(EggpoolError::Cancelled);
            }
            Err(error) => {
                self.compensate(
                    operation_id,
                    &spec.provider_id,
                    account_id,
                    store.as_ref(),
                    Some(error_code(&error)),
                )
                .await;
                return Err(error);
            }
        };
        if !spec.has_credential {
            probe.credential = CredentialVerification::NoCredentialRequired;
        }

        if cancel.is_cancelled() {
            self.compensate(
                operation_id,
                &spec.provider_id,
                account_id,
                store.as_ref(),
                None,
            )
            .await;
            return Err(EggpoolError::Cancelled);
        }

        let result = self
            .finalize(
                operation_id,
                connection_id,
                connection,
                spec,
                superseded.as_ref(),
                &probe,
            )
            .await;
        if result.is_err() {
            self.compensate(
                operation_id,
                &spec.provider_id,
                account_id,
                store.as_ref(),
                Some("connection_storage_error"),
            )
            .await;
        } else if let Some((old_id, _)) = superseded {
            // Retire the superseded connection in place inside the publish transaction; its declaration
            // leaves the file (the authority), while its row and history stay for diagnostics.
            if let Ok(old_id) = ProviderConnectionId::parse(&old_id) {
                if let Err(error) =
                    remove_global_declaration(self.declaration_config_path.as_deref(), &old_id)
                {
                    tracing::warn!(
                        %error,
                        %old_id,
                        reason = "declaration_removal_failed",
                        "replaced provider connection declaration could not be removed"
                    );
                }
            }
        }
        result
    }

    async fn finalize(
        &self,
        operation_id: &str,
        connection_id: &ProviderConnectionId,
        connection_input: &NewProviderConnection,
        spec: &NormalizedSpec,
        superseded: Option<&(String, i64)>,
        probe: &ProbeResult,
    ) -> Result<CreateEggpoolConnectionResult, EggpoolError> {
        let connection =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone())
                .materialize_declaration(
                    connection_id,
                    connection_input.clone(),
                    ProviderConnectionState::Active,
                )
                .await
                .map_err(|_| EggpoolError::Storage)?;
        let connection_revision = connection.revision;
        let mut tx = self.pool.begin().await.map_err(|_| EggpoolError::Storage)?;
        let mut retired_connection_id: Option<&str> = None;

        // Retire the replaced connection in the same transaction that publishes the replacement,
        // so a failed probe leaves the previous connection intact and selectable.
        if let Some((existing_id, _)) = superseded {
            let now = now_millis();
            let retired = sqlx::query(
                "UPDATE provider_connections SET state = 'disabled', revision = revision + 1, time_updated = ? WHERE id = ? AND state = 'active'",
            )
            .bind(now)
            .bind(existing_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| EggpoolError::Storage)?;
            if retired.rows_affected() == 1 {
                retired_connection_id = Some(existing_id.as_str());
                let revision: i64 =
                    sqlx::query_scalar("SELECT revision FROM provider_connections WHERE id = ?")
                        .bind(existing_id)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(|_| EggpoolError::Storage)?;
                sqlx::query(
                    "INSERT INTO provider_connection_lifecycle (connection_id, state, revision, time_updated) VALUES (?, 'tombstoned', ?, ?) ON CONFLICT(connection_id) DO UPDATE SET state = 'tombstoned', revision = excluded.revision, time_updated = excluded.time_updated",
                )
                .bind(existing_id)
                .bind(revision)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(|_| EggpoolError::Storage)?;
                let catalog_revision: Option<String> = sqlx::query_scalar(
                    "SELECT catalog_revision FROM provider_connection_health WHERE connection_id = ?",
                )
                .bind(existing_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| EggpoolError::Storage)?
                .flatten();
                sqlx::query(
                    "INSERT INTO provider_connection_tombstones (connection_id, tombstoned_at, tombstoned_by_actor, last_known_revision, last_known_catalog_revision, last_known_endpoint_authority) VALUES (?, ?, 'local_operator', ?, ?, ?) ON CONFLICT(connection_id) DO UPDATE SET tombstoned_at = excluded.tombstoned_at, last_known_revision = excluded.last_known_revision, last_known_catalog_revision = excluded.last_known_catalog_revision, last_known_endpoint_authority = excluded.last_known_endpoint_authority",
                )
                .bind(existing_id)
                .bind(now)
                .bind(revision)
                .bind(catalog_revision)
                .bind(spec.endpoint.as_str())
                .execute(&mut *tx)
                .await
                .map_err(|_| EggpoolError::Storage)?;
                sqlx::query(
                    "INSERT INTO provider_connection_audit_events (event_id, connection_id, action, actor_seam, old_revision, new_revision, endpoint_authority, outcome, time_created) VALUES (?, ?, 'replace:superseded', 'local_operator', ?, ?, ?, 'committed', ?)",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(existing_id)
                .bind(revision - 1)
                .bind(revision)
                .bind(spec.endpoint.as_str())
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(|_| EggpoolError::Storage)?;
            }
        }
        sqlx::query("INSERT INTO provider_connection_health (connection_id, revision, status, credential_status, duration_ms, checked_at, catalog_revision) VALUES (?, ?, 'healthy', ?, ?, ?, ?)")
            .bind(connection_id.as_str())
            .bind(connection_revision as i64)
            .bind(probe.credential.code())
            .bind(probe.duration_ms as i64)
            .bind(now_millis())
            .bind(&probe.catalog_revision)
            .execute(&mut *tx)
            .await
            .map_err(|_| EggpoolError::Storage)?;
        if let Some(retired_connection_id) = retired_connection_id {
            let repointed = sqlx::query(
                "UPDATE session SET provider_connection_id = ?, provider_connection_revision = ?, model_catalog_revision = ? WHERE provider_connection_id = ?",
            )
            .bind(connection_id.as_str())
            .bind(connection_revision as i64)
            .bind(&probe.catalog_revision)
            .bind(retired_connection_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| EggpoolError::Storage)?;
            tracing::info!(
                retired_connection_id = %retired_connection_id,
                new_connection_id = %connection_id,
                display_name = %spec.display_name,
                sessions_repointed = repointed.rows_affected(),
                "repointed session pins after connection rotation"
            );
        }
        for model in &probe.models {
            sqlx::query("INSERT INTO provider_connection_models (connection_id, revision, model_id, model_name, context_window, max_output_tokens, supports_tools, supports_vision) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(connection_id.as_str())
                .bind(connection_revision as i64)
                .bind(&model.id)
                .bind(&model.name)
                .bind(model.context_window as i64)
                .bind(model.max_output_tokens.map(|v| v as i64))
                .bind(i64::from(model.supports_tools))
                .bind(i64::from(model.supports_vision))
                .execute(&mut *tx)
                .await
                .map_err(|_| EggpoolError::Storage)?;
        }
        sqlx::query("UPDATE provider_provisioning SET state = 'committed', time_updated = ? WHERE operation_id = ? AND state = 'probing'")
            .bind(now_millis())
            .bind(operation_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| EggpoolError::Storage)?;
        tx.commit().await.map_err(|_| EggpoolError::Storage)?;

        // Drop the superseded credential binding once the replacement is durable; otherwise a stale key can win resolution.
        if let Some((existing_id, _)) = superseded {
            let previous_binding: Option<(String, String)> = sqlx::query_as(
                "SELECT secret_provider_ref, secret_account_ref FROM provider_connections WHERE id = ?",
            )
            .bind(existing_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| EggpoolError::Storage)?;
            if let Some((provider_ref, account_ref)) = previous_binding {
                if let Some(store) = self.credential_store.clone() {
                    self.prune_superseded_credential(
                        &store,
                        &provider_ref,
                        &account_ref,
                        Some(existing_id),
                        connection_input
                            .secret_binding
                            .as_ref()
                            .map(|binding| binding.account_ref.as_str()),
                    )
                    .await;
                }
            }
        }

        let connection =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone())
                .get(connection_id)
                .await
                .map_err(|_| EggpoolError::Storage)?
                .ok_or(EggpoolError::Storage)?;
        let provider_kind = connection.provider_kind.clone();
        let config = super::load_config_or_default();
        Ok(CreateEggpoolConnectionResult {
            operation_id: operation_id.to_owned(),
            connection: self
                .summary(&connection, Some(&probe.catalog_revision), Some(probe))
                .await?,
            models: probe
                .models
                .iter()
                .map(|model| model_dto(&config, &provider_kind, model))
                .collect(),
            catalog_revision: probe.catalog_revision.clone(),
        })
    }

    async fn compensate(
        &self,
        operation_id: &str,
        provider_ref: &str,
        account_id: &str,
        store: Option<&std::sync::Arc<codegg_providers::CredentialStore>>,
        failure_code: Option<&str>,
    ) {
        if let Some(store) = store {
            if let Err(error) = store.remove(provider_ref, Some(account_id)) {
                tracing::warn!(?error, %operation_id, "eggpool compensate credential removal failed");
            }
        }
        let (state, code) =
            failure_code.map_or(("cancelled", "cancelled"), |code| ("failed", code));
        if let Err(error) = sqlx::query("UPDATE provider_provisioning SET state = ?, failure_code = ?, time_updated = ? WHERE operation_id = ? AND state <> 'committed'")
            .bind(state)
            .bind(code)
            .bind(now_millis())
            .bind(operation_id)
            .execute(&self.pool)
            .await
        {
            tracing::error!(?error, %operation_id, "eggpool compensate state transition failed");
        }
    }

    async fn fail(&self, operation_id: &str, code: &str) {
        if let Err(error) = sqlx::query("UPDATE provider_provisioning SET state = 'failed', failure_code = ?, time_updated = ? WHERE operation_id = ?")
            .bind(code)
            .bind(now_millis())
            .bind(operation_id)
            .execute(&self.pool)
            .await
        {
            tracing::error!(?error, %operation_id, "eggpool fail state transition failed");
        }
    }

    pub fn cancel(&self, operation_id: &str) -> bool {
        if let Some(token) = self.operations.get(operation_id) {
            token.cancel();
            true
        } else {
            false
        }
    }

    pub async fn status(
        &self,
        operation_id: &str,
    ) -> Result<ConnectionProvisioningStatusDto, EggpoolError> {
        self.reconcile_once().await?;
        sqlx::query_as::<_, (String, String, String, Option<String>)> (
            "SELECT operation_id, state, connection_id, failure_code FROM provider_provisioning WHERE operation_id = ?",
        )
        .bind(operation_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| EggpoolError::Storage)?
        .map(|(operation_id, state, connection_id, reason_code)| ConnectionProvisioningStatusDto {
            operation_id,
            state,
            connection_id: Some(connection_id),
            reason_code,
        })
        .ok_or(EggpoolError::Storage)
    }

    pub async fn list(&self) -> Result<Vec<ProviderConnectionSummaryDto>, EggpoolError> {
        self.reconcile_once().await?;
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        let connections = store.list().await.map_err(|_| EggpoolError::Storage)?;
        let mut result = Vec::with_capacity(connections.len());
        for connection in &connections {
            result.push(self.summary(connection, None, None).await?);
        }
        Ok(result)
    }

    pub async fn models(
        &self,
        connection_id: &ProviderConnectionId,
    ) -> Result<(Option<String>, Vec<ProviderModelDto>), EggpoolError> {
        let revision: i64 =
            sqlx::query_scalar("SELECT revision FROM provider_connections WHERE id = ?")
                .bind(connection_id.as_str())
                .fetch_optional(&self.pool)
                .await
                .map_err(|_| EggpoolError::Storage)?
                .ok_or(EggpoolError::Storage)?;
        let catalog_revision = sqlx::query_scalar::<_, Option<String>>(
            "SELECT catalog_revision FROM provider_connection_health WHERE connection_id = ? AND revision = ?",
        )
        .bind(connection_id.as_str())
        .bind(revision)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| EggpoolError::Storage)?
        .flatten();
        let rows = sqlx::query_as::<_, (String, String, i64, Option<i64>, i64, i64)>(
            "SELECT model_id, model_name, context_window, max_output_tokens, supports_tools, supports_vision FROM provider_connection_models WHERE connection_id = ? AND revision = ? ORDER BY model_id",
        )
        .bind(connection_id.as_str())
        .bind(revision)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| EggpoolError::Storage)?;
        // Reasoning capability resolves against the serving provider kind as well as the model.
        let provider_kind =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone())
                .get(connection_id)
                .await
                .map_err(|_| EggpoolError::Storage)?
                .map(|connection| connection.provider_kind);
        let config = super::load_config_or_default();
        Ok((
            catalog_revision,
            rows.into_iter()
                .map(|(id, name, context, max, tools, vision)| {
                    let reasoning_capability = provider_kind.as_ref().map(|provider_kind| {
                        crate::core::session_selection::reasoning_capability_dto(
                            &config,
                            provider_kind,
                            &id,
                        )
                    });
                    ProviderModelDto {
                        id,
                        name,
                        context_window: context as u64,
                        max_output_tokens: max.map(|v| v as u64),
                        supports_tools: tools != 0,
                        supports_vision: vision != 0,
                        reasoning_capability,
                    }
                })
                .collect(),
        ))
    }

    /// Register a bounded local secret for a rotation; the handle is the only protocol
    /// value while plaintext stays in this daemon-owned map.
    pub fn register_rotation_secret(&self, secret: SecretInputRef, value: String) -> bool {
        if value.is_empty()
            || value.len() > codegg_protocol::provider::SecretInput::MAX_LEN
            || value.chars().any(char::is_control)
        {
            return false;
        }
        let now = Instant::now();
        self.rotation_secrets
            .retain(|_, entry| entry.expires_at > now);
        if self.rotation_secrets.len() >= 32 {
            return false;
        }
        self.rotation_secrets.insert(
            secret.handle,
            RotationSecret {
                value,
                expires_at: now + Duration::from_secs(300),
            },
        );
        true
    }

    pub async fn rotate(
        &self,
        request_id: &str,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
        change: ConnectionRotateChange,
        secret: SecretInputRef,
        delete_previous_on_commit: bool,
    ) -> Result<ConnectionRotateStatusDto, RotationError> {
        let cancel = CancellationToken::new();
        self.operations
            .insert(request_id.to_owned(), cancel.clone());
        self.rotation_statuses.insert(
            request_id.to_owned(),
            ConnectionRotateStatusDto {
                request_id: request_id.to_owned(),
                connection_id: connection_id.to_string(),
                state: "probing".to_owned(),
                new_revision: None,
                catalog_revision: None,
                error_code: None,
            },
        );
        let result = self
            .rotate_inner(
                request_id,
                connection_id,
                expected_revision,
                change,
                secret,
                delete_previous_on_commit,
                cancel,
            )
            .await;
        self.operations.remove(request_id);
        match &result {
            Ok(status) => {
                self.rotation_statuses
                    .insert(request_id.to_owned(), status.clone());
            }
            Err(error) => {
                self.rotation_statuses.insert(
                    request_id.to_owned(),
                    ConnectionRotateStatusDto {
                        request_id: request_id.to_owned(),
                        connection_id: connection_id.to_string(),
                        state: if matches!(error, RotationError::Cancelled) {
                            "cancelled"
                        } else {
                            "failed"
                        }
                        .to_owned(),
                        new_revision: None,
                        catalog_revision: None,
                        error_code: Some(rotation_error_code(error).to_owned()),
                    },
                );
            }
        }
        result
    }

    async fn rotate_inner(
        &self,
        request_id: &str,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
        change: ConnectionRotateChange,
        secret: SecretInputRef,
        delete_previous_on_commit: bool,
        cancel: CancellationToken,
    ) -> Result<ConnectionRotateStatusDto, RotationError> {
        let result = self
            .rotate_transaction(
                request_id,
                connection_id,
                expected_revision,
                change,
                secret,
                delete_previous_on_commit,
                cancel,
            )
            .await;
        if let Err(error) = sqlx::query(
            "DELETE FROM provider_connection_lifecycle WHERE connection_id = ? AND state = 'provisioning_rotating'",
        )
        .bind(connection_id.as_str())
        .execute(&self.pool)
        .await
        {
            tracing::warn!(?error, connection_id = %connection_id, "eggpool rotate lifecycle cleanup failed");
        }
        result
    }

    async fn rotate_transaction(
        &self,
        request_id: &str,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
        change: ConnectionRotateChange,
        secret: SecretInputRef,
        delete_previous_on_commit: bool,
        cancel: CancellationToken,
    ) -> Result<ConnectionRotateStatusDto, RotationError> {
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        let current = store
            .get(connection_id)
            .await
            .map_err(|_| RotationError::Storage)?
            .ok_or(RotationError::NotFound)?;
        if current.revision != expected_revision {
            return Err(RotationError::StaleRevision);
        }
        if !matches!(current.state, ProviderConnectionState::Active) {
            return Err(RotationError::InvalidState);
        }
        sqlx::query(
            "INSERT INTO provider_connection_lifecycle (connection_id, state, revision, time_updated) VALUES (?, 'provisioning_rotating', ?, ?) ON CONFLICT(connection_id) DO UPDATE SET state = excluded.state, revision = excluded.revision, time_updated = excluded.time_updated",
        )
        .bind(connection_id.as_str())
        .bind(expected_revision as i64)
        .bind(now_millis())
        .execute(&self.pool)
        .await
        .map_err(|_| RotationError::Storage)?;

        let changes_credential = matches!(
            change,
            ConnectionRotateChange::CredentialOnly
                | ConnectionRotateChange::CredentialAndEndpoint { .. }
        );
        if !changes_credential {
            let _ = self.rotation_secrets.remove(&secret.handle);
        }
        let old_binding = current.secret_binding.clone();
        let staged_secret = if changes_credential {
            Some(
                self.rotation_secrets
                    .remove(&secret.handle)
                    .filter(|(_, value)| value.expires_at > Instant::now())
                    .map(|(_, value)| value.value)
                    .ok_or(RotationError::SecretUnavailable)?,
            )
        } else {
            None
        };
        let (endpoint, tls_policy, display_name) = match &change {
            ConnectionRotateChange::CredentialOnly => (
                current.endpoint.clone(),
                current.tls_policy,
                current.display_name.clone(),
            ),
            ConnectionRotateChange::EndpointOnly {
                endpoint,
                tls_policy,
                display_name,
            }
            | ConnectionRotateChange::CredentialAndEndpoint {
                endpoint,
                tls_policy,
                display_name,
            } => {
                let policy = parse_tls_policy(tls_policy).ok_or(RotationError::EndpointPolicy)?;
                let endpoint =
                    Endpoint::new(endpoint, policy).map_err(|_| RotationError::EndpointPolicy)?;
                (
                    endpoint,
                    policy,
                    display_name
                        .clone()
                        .unwrap_or_else(|| current.display_name.clone()),
                )
            }
        };

        let credential_store = self.credential_store.clone();
        // Staged rotation credentials live under the connection's own provider namespace.
        let provider_ref = old_binding
            .as_ref()
            .map(|binding| binding.provider_ref.clone())
            .unwrap_or_else(|| EGGPOOL_PRESET_ID.to_string());
        let optional_credential = provider_is_credential_optional(&provider_ref);
        let (binding, probe_secret, used_credential) = if let Some(value) = staged_secret.as_deref()
        {
            let credential_store = credential_store.as_ref().ok_or(RotationError::Storage)?;
            let account = format!("rot-{}", uuid::Uuid::new_v4());
            let secret_ref = SecretRef::new();
            credential_store
                .put(
                    &provider_ref,
                    Some(&account),
                    codegg_providers::CredentialKind::ApiKey,
                    value,
                    None,
                    Vec::new(),
                )
                .map_err(|_| RotationError::Storage)?;
            (
                codegg_core::provider_connections::SecretBindingLocator::new(
                    secret_ref,
                    &provider_ref,
                    &account,
                )
                .map_err(|_| RotationError::Storage)?,
                value.to_owned(),
                true,
            )
        } else {
            let binding = old_binding
                .clone()
                .ok_or(RotationError::SecretUnavailable)?;
            let stored = match credential_store.as_ref() {
                Some(store) => store
                    .get_plaintext(&provider_ref, Some(&binding.account_ref), |_| true)
                    .map_err(|_| RotationError::Storage)?,
                None => None,
            };
            match stored {
                Some(value) => (binding, value, true),
                None if optional_credential => (binding, String::new(), false),
                None if credential_store.is_none() => return Err(RotationError::Storage),
                None => return Err(RotationError::SecretUnavailable),
            }
        };
        let probe_result = tokio::time::timeout(
            WORKFLOW_TIMEOUT,
            probe(
                endpoint.as_str(),
                &probe_secret,
                Some(current.provider_kind.as_str()),
                cancel,
            ),
        )
        .await
        .map_err(|_| RotationError::ProbeFailed)?
        .map_err(|error| match error {
            ProbeReason::Cancelled => RotationError::Cancelled,
            // A real completion rejecting the staged key reports credential rejection; rotation never commits.
            ProbeReason::AuthenticationFailed => RotationError::CredentialRejected,
            _ => RotationError::ProbeFailed,
        });
        let mut probe_result = match probe_result {
            Ok(result) => result,
            Err(error) => {
                if staged_secret.is_some() {
                    if let Some(credential_store) = credential_store.as_ref() {
                        if let Err(error) =
                            credential_store.remove(&provider_ref, Some(&binding.account_ref))
                        {
                            tracing::warn!(?error, "eggpool staged credential cleanup failed");
                        }
                    }
                }
                return Err(error);
            }
        };
        if !used_credential {
            probe_result.credential = CredentialVerification::NoCredentialRequired;
        }

        let new_revision = current.revision.saturating_add(1);
        // The configuration file is the authority for a connection's definition: rotation writes
        // the declaration it commits so the next reconcile does not undo the row.
        let declaration = declaration_for_rotation(
            connection_id,
            &current,
            &endpoint,
            tls_policy,
            &display_name,
            &binding,
            used_credential,
        )
        .map_err(RotationError::DeclarationInvalid)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| RotationError::Storage)?;
        let projected = NewProviderConnection {
            provider_kind: provider_kind_from_declaration(&binding.provider_ref),
            display_name: display_name.clone(),
            endpoint: endpoint.clone(),
            tls_policy,
            scope: current.scope.clone(),
            secret_binding: Some(binding.clone()),
        };
        let updated = store
            .apply_definition(
                &mut tx,
                connection_id,
                &projected,
                ProviderConnectionState::Active,
                new_revision,
                Some(expected_revision),
            )
            .await
            .map_err(|_| RotationError::Storage)?;
        if updated != 1 {
            drop(tx);
            if staged_secret.is_some() {
                if let Some(credential_store) = credential_store.as_ref() {
                    let _ = credential_store.remove(&provider_ref, Some(&binding.account_ref));
                }
            }
            return Err(RotationError::StaleRevision);
        }
        // The declaration is written before the transaction commits, so a failed file write rolls
        // the row back and a failed commit leaves the file for reconcile to project.
        if let Err(error) = write_global_declaration(
            self.declaration_config_path.as_deref(),
            connection_id,
            &declaration,
        ) {
            let _ = tx.rollback().await;
            if staged_secret.is_some() {
                if let Some(credential_store) = credential_store.as_ref() {
                    let _ = credential_store.remove(&provider_ref, Some(&binding.account_ref));
                }
            }
            return Err(rotation_declaration_error(error));
        }
        // Write the ownership marker after the declaration; a marker without a declaration would
        // let reconcile purge the row it was meant to describe.
        store
            .adopt_config_materialized_in(&mut tx, connection_id)
            .await
            .map_err(|_| RotationError::Storage)?;
        let old_catalog = sqlx::query_scalar::<_, Option<String>>(
            "SELECT catalog_revision FROM provider_connection_health WHERE connection_id = ?",
        )
        .bind(connection_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| RotationError::Storage)?
        .flatten();
        // The copy shortcut is valid only when the previous revision holds the catalog; matching
        // digests alone can copy nothing while stranding an empty catalog.
        let previous_catalog_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connection_models WHERE connection_id = ? AND revision = ?",
        )
        .bind(connection_id.as_str())
        .bind(expected_revision as i64)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| RotationError::Storage)?;
        let catalog_unchanged = previous_catalog_rows > 0
            && old_catalog.as_deref() == Some(probe_result.catalog_revision.as_str());
        if catalog_unchanged {
            sqlx::query(
                "INSERT INTO provider_connection_models (connection_id, revision, model_id, model_name, context_window, max_output_tokens, supports_tools, supports_vision) SELECT connection_id, ?, model_id, model_name, context_window, max_output_tokens, supports_tools, supports_vision FROM provider_connection_models WHERE connection_id = ? AND revision = ?",
            )
            .bind(new_revision as i64)
            .bind(connection_id.as_str())
            .bind(expected_revision as i64)
            .execute(&mut *tx)
            .await
            .map_err(|_| RotationError::Storage)?;
        } else {
            for model in &probe_result.models {
                sqlx::query("INSERT INTO provider_connection_models (connection_id, revision, model_id, model_name, context_window, max_output_tokens, supports_tools, supports_vision) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
                    .bind(connection_id.as_str())
                    .bind(new_revision as i64)
                    .bind(&model.id)
                    .bind(&model.name)
                    .bind(model.context_window as i64)
                    .bind(model.max_output_tokens.map(|v| v as i64))
                    .bind(i64::from(model.supports_tools))
                    .bind(i64::from(model.supports_vision))
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| RotationError::Storage)?;
            }
        }
        // A rotation/refresh re-derives the credential verdict from this probe; upsert because a
        // config-materialized connection has no health row before its first probe.
        sqlx::query("INSERT INTO provider_connection_health (connection_id, revision, status, credential_status, reason_code, duration_ms, checked_at, catalog_revision) VALUES (?, ?, 'healthy', ?, NULL, ?, ?, ?) ON CONFLICT(connection_id) DO UPDATE SET revision = excluded.revision, status = excluded.status, credential_status = excluded.credential_status, reason_code = NULL, duration_ms = excluded.duration_ms, checked_at = excluded.checked_at, catalog_revision = excluded.catalog_revision")
            .bind(connection_id.as_str())
            .bind(new_revision as i64)
            .bind(probe_result.credential.code())
            .bind(probe_result.duration_ms as i64)
            .bind(now_millis())
            .bind(&probe_result.catalog_revision)
            .execute(&mut *tx)
            .await
            .map_err(|_| RotationError::Storage)?;
        sqlx::query(
            "DELETE FROM provider_connection_lifecycle WHERE connection_id = ? AND state = 'provisioning_rotating'",
        )
        .bind(connection_id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|_| RotationError::Storage)?;
        sqlx::query(
            "INSERT INTO provider_connection_audit_events (event_id, connection_id, action, actor_seam, old_revision, new_revision, endpoint_authority, outcome, duration_ms, time_created) VALUES (?, ?, 'rotate', 'local_operator', ?, ?, ?, 'committed', ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(connection_id.as_str())
        .bind(expected_revision as i64)
        .bind(new_revision as i64)
        .bind(endpoint.to_string())
        .bind(probe_result.duration_ms as i64)
        .bind(now_millis())
        .execute(&mut *tx)
        .await
        .map_err(|_| RotationError::Storage)?;
        tx.commit().await.map_err(|_| RotationError::Storage)?;

        if staged_secret.is_some() && delete_previous_on_commit {
            if let (Some(old), Some(credential_store)) = (old_binding, credential_store.as_ref()) {
                self.prune_superseded_credential(
                    credential_store,
                    &old.provider_ref,
                    &old.account_ref,
                    Some(connection_id.as_str()),
                    Some(&binding.account_ref),
                )
                .await;
            }
        }
        Ok(ConnectionRotateStatusDto {
            request_id: request_id.to_owned(),
            connection_id: connection_id.to_string(),
            state: "committed".to_owned(),
            new_revision: Some(new_revision),
            catalog_revision: Some(probe_result.catalog_revision),
            error_code: None,
        })
    }

    pub async fn refresh(
        &self,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
    ) -> Result<ConnectionRefreshStatusDto, RefreshError> {
        let operation_id = format!("refresh-{}", uuid::Uuid::new_v4());
        self.refresh_with_operation(&operation_id, connection_id, expected_revision)
            .await
    }

    pub async fn refresh_with_operation(
        &self,
        operation_id: &str,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
    ) -> Result<ConnectionRefreshStatusDto, RefreshError> {
        if self
            .refresh_next_at
            .get(connection_id)
            .is_some_and(|next| *next > Instant::now())
        {
            return Err(RefreshError::Backoff);
        }
        let cancel = CancellationToken::new();
        self.operations
            .insert(operation_id.to_owned(), cancel.clone());
        self.refresh_statuses.insert(
            operation_id.to_owned(),
            ConnectionRefreshStatusDto {
                operation_id: operation_id.to_owned(),
                connection_id: connection_id.to_string(),
                state: "running".to_owned(),
                revision: None,
                catalog_revision: None,
                error_code: None,
            },
        );
        let cell = self
            .refreshes
            .entry(connection_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::OnceCell::new()))
            .clone();
        let result = cell
            .get_or_init(|| async {
                self.refresh_inner(operation_id, connection_id, expected_revision, cancel)
                    .await
            })
            .await
            .clone();
        self.refreshes.remove(connection_id);
        self.operations.remove(operation_id);
        if let Err(error) = &result {
            if matches!(
                error,
                RefreshError::Timeout
                    | RefreshError::EndpointPolicy
                    | RefreshError::BoundedBody
                    | RefreshError::CredentialRejected
                    | RefreshError::Unknown
            ) {
                let attempt = self
                    .refresh_failures
                    .entry(connection_id.clone())
                    .and_modify(|attempt| *attempt = attempt.saturating_add(1))
                    .or_insert(1)
                    .to_owned();
                let config = super::load_config_or_default();
                let base = config
                    .provider_connections
                    .unwrap_or_default()
                    .refresh_backoff_base_ms
                    .max(1);
                let exponential = base.saturating_mul(1u64 << attempt.min(16));
                let mut hasher = DefaultHasher::new();
                connection_id.hash(&mut hasher);
                attempt.hash(&mut hasher);
                let jitter = (exponential / 5).saturating_mul(hasher.finish() % 100) / 100;
                self.refresh_next_at.insert(
                    connection_id.clone(),
                    Instant::now()
                        + Duration::from_millis(exponential.saturating_add(jitter).min(3_600_000)),
                );
            }
            if let Err(db_error) = sqlx::query(
                "UPDATE provider_connection_health SET status = 'unhealthy', reason_code = ?, checked_at = ?, credential_status = CASE WHEN ? THEN ? ELSE credential_status END WHERE connection_id = ? AND revision = ?",
            )
            .bind(refresh_error_code(error))
            .bind(now_millis())
            // Only a genuine typed 401/403 moves the credential axis; transient/storage failures
            // leave `credential_status` untouched so a bad network day never erases verification.
            .bind(i64::from(matches!(error, RefreshError::CredentialRejected)))
            .bind(CredentialVerification::AuthenticationFailed.code())
            .bind(connection_id.as_str())
            .bind(expected_revision as i64)
            .execute(&self.pool)
            .await
            {
                tracing::warn!(?db_error, connection_id = %connection_id, "eggpool health write failed");
            }
        }
        if result.is_ok() {
            self.refresh_failures.remove(connection_id);
            self.refresh_next_at.remove(connection_id);
        }
        self.refresh_statuses.insert(
            operation_id.to_owned(),
            result
                .clone()
                .unwrap_or_else(|error| ConnectionRefreshStatusDto {
                    operation_id: operation_id.to_owned(),
                    connection_id: connection_id.to_string(),
                    state: if matches!(error, RefreshError::Cancelled) {
                        "cancelled"
                    } else {
                        "failed"
                    }
                    .to_owned(),
                    revision: None,
                    catalog_revision: None,
                    error_code: Some(refresh_error_code(&error).to_owned()),
                }),
        );
        result
    }

    pub fn refresh_status(&self, operation_id: &str) -> Option<ConnectionRefreshStatusDto> {
        self.refresh_statuses
            .get(operation_id)
            .map(|entry| entry.value().clone())
    }

    pub fn rotation_status(&self, request_id: &str) -> Option<ConnectionRotateStatusDto> {
        self.rotation_statuses
            .get(request_id)
            .map(|entry| entry.value().clone())
    }

    /// Purge durable metadata, then best-effort remove the exact credential binding;
    /// the metadata transaction is the authoritative purge boundary.
    pub async fn purge(
        &self,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
    ) -> Result<
        codegg_core::provider_connections::PurgeOutcome,
        codegg_core::provider_connections::ProviderConnectionError,
    > {
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        self.purge_with_store(&store, connection_id, expected_revision)
            .await
    }

    /// One-step delete for `d`: tombstone then purge through [`Self::purge`]; a `Blocked`
    /// outcome leaves the tombstone for `p` to finish.
    pub async fn delete(
        &self,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
    ) -> Result<
        codegg_core::provider_connections::PurgeOutcome,
        codegg_core::provider_connections::ProviderConnectionError,
    > {
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        // Read the binding before the row goes away so the credential is dropped with it.
        let current = store.get(connection_id).await?;
        if current.is_some() && store.is_config_materialized(connection_id).await? {
            let declarations = read_global_declarations(self.declaration_config_path.as_deref())
                .map_err(|_| {
                    codegg_core::provider_connections::ProviderConnectionError::Invalid(
                        "global provider connection configuration could not be read".to_owned(),
                    )
                })?;
            if declarations.contains_key(connection_id.as_str()) {
                remove_global_declaration(self.declaration_config_path.as_deref(), connection_id)
                    .map_err(|_| {
                    codegg_core::provider_connections::ProviderConnectionError::Invalid(
                        "global provider connection declaration could not be removed".to_owned(),
                    )
                })?;
            }
        }
        let binding = current.and_then(|connection| connection.secret_binding);
        let outcome = store
            .delete_permanently(connection_id, expected_revision)
            .await?;
        self.drop_credential_if_purged(binding, &outcome);
        Ok(outcome)
    }

    async fn purge_with_store(
        &self,
        store: &codegg_core::provider_connections::ProviderConnectionStore,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
    ) -> Result<
        codegg_core::provider_connections::PurgeOutcome,
        codegg_core::provider_connections::ProviderConnectionError,
    > {
        let binding = store
            .get(connection_id)
            .await?
            .and_then(|connection| connection.secret_binding);
        let outcome = store.purge(connection_id, expected_revision).await?;
        self.drop_credential_if_purged(binding, &outcome);
        Ok(outcome)
    }

    /// Drop the credential a removed connection pointed at, only on `Purged`; a `Blocked`
    /// tombstone still needs its binding diagnosable/purgeable.
    fn drop_credential_if_purged(
        &self,
        binding: Option<codegg_core::provider_connections::SecretBindingLocator>,
        outcome: &codegg_core::provider_connections::PurgeOutcome,
    ) {
        if !matches!(
            outcome,
            codegg_core::provider_connections::PurgeOutcome::Purged
        ) {
            return;
        }
        if let (Some(binding), Some(credentials)) = (binding, self.credential_store.clone()) {
            if let Err(error) =
                credentials.remove(&binding.provider_ref, Some(&binding.account_ref))
            {
                tracing::warn!(
                    ?error,
                    "eggpool purge credential cleanup failed; reconciliation will retry"
                );
            }
        }
    }

    async fn refresh_inner(
        &self,
        operation_id: &str,
        connection_id: &ProviderConnectionId,
        expected_revision: u64,
        cancel: CancellationToken,
    ) -> Result<ConnectionRefreshStatusDto, RefreshError> {
        let _permit = tokio::select! {
            _ = cancel.cancelled() => return Err(RefreshError::Cancelled),
            permit = self.refresh_cap.clone().acquire_owned() => {
                permit.map_err(|_| RefreshError::Cancelled)?
            }
        };
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        let current = store
            .get(connection_id)
            .await
            .map_err(|_| RefreshError::Storage)?
            .ok_or(RefreshError::NotFound)?;
        if current.revision != expected_revision {
            return Err(RefreshError::StaleRevision);
        }
        match current.state {
            ProviderConnectionState::Active => {}
            ProviderConnectionState::Disabled => return Err(RefreshError::Disabled),
            ProviderConnectionState::CredentialMissing => {
                return Err(RefreshError::CredentialMissing)
            }
            ProviderConnectionState::Tombstoned => return Err(RefreshError::Tombstoned),
            _ => return Err(RefreshError::Unknown),
        }
        let binding = current
            .secret_binding
            .clone()
            .ok_or(RefreshError::CredentialMissing)?;
        let optional_credential = provider_is_credential_optional(&binding.provider_ref);
        let stored_key = match self.credential_store.clone() {
            Some(store) => store
                .get_plaintext(&binding.provider_ref, Some(&binding.account_ref), |_| true)
                .map_err(|_| RefreshError::CredentialMissing)?,
            None => None,
        };
        let (api_key, used_credential) = match stored_key {
            Some(value) => (value, true),
            None if optional_credential => (String::new(), false),
            None => return Err(RefreshError::CredentialMissing),
        };
        let config = super::load_config_or_default();
        let refresh_config = config.provider_connections.unwrap_or_default();
        let probe_options = codegg_providers::EggpoolProbeOptions {
            connect_timeout: Duration::from_millis(refresh_config.refresh_connect_timeout_ms),
            request_timeout: Duration::from_millis(refresh_config.refresh_read_timeout_ms),
            overall_timeout: Duration::from_millis(refresh_config.refresh_overall_timeout_ms),
            ..codegg_providers::EggpoolProbeOptions::default()
        };
        let mut probe_result = tokio::time::timeout(
            Duration::from_millis(refresh_config.refresh_overall_timeout_ms),
            probe_with_options(
                current.endpoint.as_str(),
                &api_key,
                Some(current.provider_kind.as_str()),
                cancel,
                probe_options,
            ),
        )
        .await
        .map_err(|_| RefreshError::Timeout)?
        .map_err(|error| match error {
            ProbeReason::Timeout => RefreshError::Timeout,
            ProbeReason::CatalogOversized => RefreshError::BoundedBody,
            ProbeReason::Cancelled => RefreshError::Cancelled,
            // A typed 401/403 from an authenticated request is the only refresh failure about the credential.
            ProbeReason::AuthenticationFailed => RefreshError::CredentialRejected,
            ProbeReason::RedirectDisallowed | ProbeReason::TlsFailed => {
                RefreshError::EndpointPolicy
            }
            _ => RefreshError::Unknown,
        })?;
        if !used_credential {
            probe_result.credential = CredentialVerification::NoCredentialRequired;
        }
        let mut tx = self.pool.begin().await.map_err(|_| RefreshError::Storage)?;
        let old_catalog = sqlx::query_scalar::<_, Option<String>>(
            "SELECT catalog_revision FROM provider_connection_health WHERE connection_id = ?",
        )
        .bind(connection_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| RefreshError::Storage)?
        .flatten();
        // A matching digest means upstream did not change, but missing local rows at the current
        // revision still require a rebuild; treat an absent catalog as changed.
        let current_catalog_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connection_models WHERE connection_id = ? AND revision = ?",
        )
        .bind(connection_id.as_str())
        .bind(current.revision as i64)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| RefreshError::Storage)?;
        let catalog_changed = current_catalog_rows == 0
            || old_catalog.as_deref() != Some(probe_result.catalog_revision.as_str());
        let revision = if catalog_changed {
            let next = current.revision.saturating_add(1);
            sqlx::query("UPDATE provider_connections SET revision = ?, time_updated = ? WHERE id = ? AND revision = ?")
                .bind(next as i64)
                .bind(now_millis())
                .bind(connection_id.as_str())
                .bind(expected_revision as i64)
                .execute(&mut *tx)
                .await
                .map_err(|_| RefreshError::StaleRevision)?;
            for model in &probe_result.models {
                sqlx::query("INSERT INTO provider_connection_models (connection_id, revision, model_id, model_name, context_window, max_output_tokens, supports_tools, supports_vision) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
                    .bind(connection_id.as_str())
                    .bind(next as i64)
                    .bind(&model.id)
                    .bind(&model.name)
                    .bind(model.context_window as i64)
                    .bind(model.max_output_tokens.map(|v| v as i64))
                    .bind(i64::from(model.supports_tools))
                    .bind(i64::from(model.supports_vision))
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| RefreshError::Storage)?;
            }
            next
        } else {
            current.revision
        };
        // A refresh rediscovers with the same credential, so only an accepted completion promotes
        // the credential axis; `Unverified` leaves the stored verdict untouched.
        let promotes_credential = probe_result.credential.is_verified()
            || matches!(
                probe_result.credential,
                CredentialVerification::NoCredentialRequired
            );
        // Upsert: a config-materialized connection has no health row until a probe observes it.
        sqlx::query("INSERT INTO provider_connection_health (connection_id, revision, status, credential_status, reason_code, duration_ms, checked_at, catalog_revision) VALUES (?, ?, 'healthy', ?, NULL, ?, ?, ?) ON CONFLICT(connection_id) DO UPDATE SET revision = excluded.revision, status = excluded.status, credential_status = CASE WHEN ? THEN excluded.credential_status ELSE credential_status END, reason_code = NULL, duration_ms = excluded.duration_ms, checked_at = excluded.checked_at, catalog_revision = excluded.catalog_revision")
            .bind(connection_id.as_str())
            .bind(revision as i64)
            .bind(probe_result.credential.code())
            .bind(probe_result.duration_ms as i64)
            .bind(now_millis())
            .bind(&probe_result.catalog_revision)
            .bind(i64::from(promotes_credential))
            .execute(&mut *tx)
            .await
            .map_err(|_| RefreshError::Storage)?;
        sqlx::query(
            "INSERT INTO provider_connection_audit_events (event_id, connection_id, action, actor_seam, old_revision, new_revision, endpoint_authority, outcome, duration_ms, time_created) VALUES (?, ?, 'refresh', 'daemon_refresh', ?, ?, ?, 'committed', ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(connection_id.as_str())
        .bind(current.revision as i64)
        .bind(revision as i64)
        .bind(current.endpoint.to_string())
        .bind(probe_result.duration_ms as i64)
        .bind(now_millis())
        .execute(&mut *tx)
        .await
        .map_err(|_| RefreshError::Storage)?;
        tx.commit().await.map_err(|_| RefreshError::Storage)?;
        Ok(ConnectionRefreshStatusDto {
            operation_id: operation_id.to_owned(),
            connection_id: connection_id.to_string(),
            state: "completed".to_owned(),
            revision: Some(revision),
            catalog_revision: Some(probe_result.catalog_revision),
            error_code: None,
        })
    }

    async fn summary(
        &self,
        connection: &ProviderConnection,
        catalog_revision: Option<&str>,
        probe: Option<&ProbeResult>,
    ) -> Result<ProviderConnectionSummaryDto, EggpoolError> {
        let health_row = sqlx::query_as::<_, (String, Option<String>, i64, i64, Option<String>, String)>(
            "SELECT status, reason_code, checked_at, duration_ms, catalog_revision, credential_status FROM provider_connection_health WHERE connection_id = ?",
        )
        .bind(connection.id.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| EggpoolError::Storage)?
        ;
        let catalog_from_health = health_row.as_ref().and_then(|row| row.4.clone());
        let health = health_row.map(
            |(status, reason_code, checked_at, duration_ms, _, credential_status)| {
                ConnectionHealthDto {
                    status,
                    reason_code,
                    checked_at,
                    duration_ms: duration_ms as u64,
                    credential_status: Some(credential_status),
                }
            },
        );
        let model_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM provider_connection_models WHERE connection_id = ? AND revision = ?")
            .bind(connection.id.as_str())
            .bind(connection.revision as i64)
            .fetch_one(&self.pool)
            .await
            .map_err(|_| EggpoolError::Storage)?;
        let credential_hint = self.credential_hint(connection).await;
        Ok(ProviderConnectionSummaryDto {
            id: connection.id.to_string(),
            provider_kind: connection.provider_kind.as_str().to_owned(),
            display_name: connection.display_name.clone(),
            endpoint: connection.endpoint.to_string(),
            tls_policy: tls_key(connection.tls_policy).to_owned(),
            scope: scope_display(&connection.scope),
            state: state_key(connection.state).to_owned(),
            revision: connection.revision,
            model_count: probe
                .map(|p| p.models.len())
                .unwrap_or(model_count as usize),
            catalog_revision: catalog_revision
                .map(ToOwned::to_owned)
                .or(catalog_from_health),
            health,
            credential_hint,
        })
    }

    /// Bounded, non-secret discriminator for the bound credential: decryption happens here
    /// and only the `…abcd` tail reaches the wire; plaintext is dropped immediately.
    /// Cleanup is narrow: only the previous binding of a rotated/replaced connection, and only when provably unreferenced by any other connection row.
    async fn prune_superseded_credential(
        &self,
        store: &codegg_providers::CredentialStore,
        provider_ref: &str,
        account_ref: &str,
        rotated_connection_id: Option<&str>,
        keep_account: Option<&str>,
    ) {
        if keep_account == Some(account_ref) {
            return;
        }
        let referenced = self
            .credential_account_referenced(provider_ref, account_ref, rotated_connection_id)
            .await;
        if referenced {
            tracing::warn!(
                provider_ref,
                account_ref,
                "superseded credential is still bound by another connection; keeping it"
            );
            return;
        }
        if let Err(error) = store.remove(provider_ref, Some(account_ref)) {
            tracing::warn!(
                ?error,
                provider_ref,
                account_ref,
                "eggpool superseded credential cleanup failed"
            );
        }
    }

    /// `true` when a connection other than `except` still binds this account; raw SQL stays in this store.
    async fn credential_account_referenced(
        &self,
        provider_ref: &str,
        account_ref: &str,
        except: Option<&str>,
    ) -> bool {
        let count = match except {
            Some(except) => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM provider_connections WHERE secret_provider_ref = ? AND secret_account_ref = ? AND id <> ?",
                )
                .bind(provider_ref)
                .bind(account_ref)
                .bind(except)
                .fetch_one(&self.pool)
                .await
            }
            None => {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM provider_connections WHERE secret_provider_ref = ? AND secret_account_ref = ?",
                )
                .bind(provider_ref)
                .bind(account_ref)
                .fetch_one(&self.pool)
                .await
            }
        };
        match count {
            Ok(count) => count > 0,
            // A read failure must never authorize a deletion.
            Err(error) => {
                tracing::warn!(
                    ?error,
                    provider_ref,
                    account_ref,
                    "credential reference check failed; keeping the superseded credential"
                );
                true
            }
        }
    }

    /// Best-effort: an unreadable credential store degrades the picker rather than failing a connection list.
    async fn credential_hint(&self, connection: &ProviderConnection) -> Option<String> {
        let store = self.credential_store.as_ref()?;
        let binding = connection.secret_binding.as_ref()?;
        let plaintext = store
            .get_plaintext(&binding.provider_ref, Some(&binding.account_ref), |_| true)
            .ok()??;
        codegg_providers::credential_tail_hint(&plaintext)
    }

    async fn mark_declaration_credential_missing(
        &self,
        connection_id: &ProviderConnectionId,
        connection: &NewProviderConnection,
    ) {
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        if let Err(error) = store
            .materialize_declaration(
                connection_id,
                connection.clone(),
                ProviderConnectionState::CredentialMissing,
            )
            .await
        {
            tracing::warn!(?error, %connection_id, "provider declaration credential-missing state could not be retained");
        }
    }

    async fn mark_declaration_failed(
        &self,
        connection_id: &ProviderConnectionId,
        connection: &NewProviderConnection,
    ) {
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        if let Err(error) = store
            .materialize_declaration(
                connection_id,
                connection.clone(),
                ProviderConnectionState::Error,
            )
            .await
        {
            tracing::warn!(?error, %connection_id, "failed provider declaration state could not be retained");
        }
    }

    async fn reconcile_once(&self) -> Result<(), EggpoolError> {
        if !self.reconciled.load(Ordering::Acquire) {
            if let Err(error) = sqlx::query(
                "DELETE FROM provider_connection_references WHERE reference_kind = 'provisioning_operation' AND reference_id NOT IN (SELECT operation_id FROM provider_provisioning WHERE state IN ('staged', 'probing'))",
            )
            .execute(&self.pool)
            .await
            {
                tracing::warn!(?error, "provider connection orphan reference cleanup failed");
            }
            let rows = sqlx::query_as::<_, (String, String, String)>(
                "SELECT operation_id, secret_provider_ref, secret_account_ref FROM provider_provisioning WHERE state IN ('staged', 'probing')",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|_| EggpoolError::Storage)?;
            if rows.is_empty() {
                self.reconciled.store(true, Ordering::Release);
            } else if let Some(credentials) = self.credential_store.clone() {
                for (operation_id, provider, account) in rows {
                    if let Err(error) = credentials.remove(&provider, Some(&account)) {
                        tracing::warn!(?error, %operation_id, "provider connection credential cleanup failed");
                    }
                    if let Err(error) = sqlx::query("UPDATE provider_provisioning SET state = 'failed', failure_code = 'daemon_restarted', time_updated = ? WHERE operation_id = ?")
                        .bind(now_millis())
                        .bind(operation_id.clone())
                        .execute(&self.pool)
                        .await
                    {
                        tracing::error!(?error, %operation_id, "provider connection restart state transition failed");
                    }
                }
                self.reconciled.store(true, Ordering::Release);
            }
        }

        let declarations = read_global_declarations(self.declaration_config_path.as_deref())?;
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        let in_progress = sqlx::query_scalar::<_, String>(
            "SELECT connection_id FROM provider_provisioning WHERE state IN ('staged', 'probing')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|_| EggpoolError::Storage)?
        .into_iter()
        .collect::<HashSet<_>>();
        let mut declared_ids = HashSet::with_capacity(declarations.len());
        for (raw_id, declaration) in declarations {
            let id = ProviderConnectionId::parse(&raw_id)
                .map_err(|_| EggpoolError::InvalidDeclaration)?;
            declared_ids.insert(raw_id.clone());
            if in_progress.contains(&raw_id) {
                continue;
            }
            let declaration = declaration
                .resolve(
                    &raw_id,
                    Some(ConfigLayerKind::Global),
                    Some(codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID),
                )
                .map_err(|_| EggpoolError::InvalidDeclaration)?;
            let current = store.get(&id).await.map_err(|_| EggpoolError::Storage)?;
            let was_config_materialized = if current.is_some() {
                store
                    .is_config_materialized(&id)
                    .await
                    .map_err(|_| EggpoolError::Storage)?
            } else {
                false
            };
            let (input, state) =
                declaration_input(&id, &declaration, self.credential_store.as_ref())?;
            let mut retraction_failed = false;
            if was_config_materialized {
                if let Some(previous) = current.as_ref().and_then(|row| row.secret_binding.as_ref())
                {
                    let retained = input.secret_binding.as_ref().is_some_and(|binding| {
                        binding.provider_ref == previous.provider_ref
                            && binding.account_ref == previous.account_ref
                    });
                    if !retained {
                        match self.credential_store.as_ref() {
                            Some(credentials) => {
                                if credentials
                                    .remove(&previous.provider_ref, Some(&previous.account_ref))
                                    .is_err()
                                {
                                    tracing::warn!(
                                        %id,
                                        provider_id = %previous.provider_ref,
                                        account_id = %previous.account_ref,
                                        reason = "credential_store_retraction_failed",
                                        "provider declaration credential could not be retracted"
                                    );
                                    retraction_failed = true;
                                }
                            }
                            None => {
                                tracing::warn!(
                                    %id,
                                    provider_id = %previous.provider_ref,
                                    account_id = %previous.account_ref,
                                    reason = "credential_store_unavailable",
                                    "provider declaration credential could not be retracted"
                                );
                                retraction_failed = true;
                            }
                        }
                    }
                }
            }
            match store.materialize_declaration(&id, input, state).await {
                Ok(_) => {}
                // One un-materializable declaration must not fail the pass.
                Err(codegg_core::provider_connections::ProviderConnectionError::Conflict) => {
                    tracing::warn!(
                        %id,
                        reason = "materialization_conflict",
                        "declared provider connection cannot be materialized"
                    );
                }
                Err(_) => return Err(EggpoolError::InvalidDeclaration),
            }
            if retraction_failed {
                return Err(EggpoolError::CredentialStore);
            }
        }

        for id in store
            .config_materialized_ids()
            .await
            .map_err(|_| EggpoolError::Storage)?
        {
            if declared_ids.contains(id.as_str()) || in_progress.contains(id.as_str()) {
                continue;
            }
            let Some(connection) = store.get(&id).await.map_err(|_| EggpoolError::Storage)? else {
                continue;
            };
            // A replaced connection keeps its row; an explicit removal is purged.
            if connection.state == ProviderConnectionState::Tombstoned
                && self.retired_by_replacement(&id).await
            {
                continue;
            }
            match self.delete(&id, connection.revision).await {
                Ok(codegg_core::provider_connections::PurgeOutcome::Blocked(_)) => {
                    tracing::warn!(%id, "provider connection removal is pending an in-flight reference");
                }
                Ok(codegg_core::provider_connections::PurgeOutcome::Purged) => {}
                Err(_) => return Err(EggpoolError::Storage),
            }
        }
        Ok(())
    }

    /// Whether the catalog retired this connection by replacement (row stays) or removal (row purged).
    async fn retired_by_replacement(&self, id: &ProviderConnectionId) -> bool {
        let count = async |action: &'static str| {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM provider_connection_audit_events WHERE connection_id = ? AND action = ?",
            )
            .bind(id.as_str())
            .bind(action)
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0)
        };
        if count("replace:superseded").await == 0 {
            return false;
        }
        count("transition:tombstoned").await == 0
    }

    /// Import provider connections that predate the configuration file. One-time migration
    /// run only on operator request: one atomic file replace, dry run writes nothing. Candidates
    /// are rows with no `config:materialized` event; an existing declaration adopts its row;
    /// the ownership marker is recorded after the file write.
    pub async fn import_declarations(
        &self,
        dry_run: bool,
    ) -> Result<ConnectionImportReport, EggpoolError> {
        let path = self
            .declaration_config_path
            .clone()
            .or_else(codegg_config::global_config_path)
            .ok_or(EggpoolError::DeclarationRead)?;
        let declarations = read_global_declarations(self.declaration_config_path.as_deref())?;
        let store =
            codegg_core::provider_connections::ProviderConnectionStore::new(self.pool.clone());
        let rows = store.list().await.map_err(|_| EggpoolError::Storage)?;
        let owned = store
            .config_materialized_ids()
            .await
            .map_err(|_| EggpoolError::Storage)?
            .into_iter()
            .map(|id| id.as_str().to_owned())
            .collect::<HashSet<_>>();

        let mut report = ConnectionImportReport {
            run_id: uuid::Uuid::new_v4().to_string(),
            dry_run,
            file: path.display().to_string(),
            declarations_written: Vec::new(),
            adopted: Vec::new(),
            skipped: Vec::new(),
        };
        let mut deltas: Vec<ConfigDelta> = Vec::new();
        for row in &rows {
            let id = row.id.as_str();
            // The file owns this row; a vanished declaration is a removal, never resurrected by import.
            if owned.contains(id) {
                continue;
            }
            // The declaration wins: the row is taken over, not rewritten.
            if declarations.contains_key(id) {
                report.adopted.push(id.to_owned());
                continue;
            }
            if let Some(reason) = import_skip_reason(row.state) {
                report.skipped.push(ConnectionImportSkip {
                    id: id.to_owned(),
                    reason: reason.to_owned(),
                });
                continue;
            }
            match declaration_for_import(&row.id, row) {
                Ok(declaration) => {
                    let value = serde_json::to_value(&declaration)
                        .map_err(|_| EggpoolError::InvalidDeclaration)?;
                    deltas.push(ConfigDelta::from_segments(["connections", id], value));
                    report.declarations_written.push(id.to_owned());
                }
                Err(reason) => report.skipped.push(ConnectionImportSkip {
                    id: id.to_owned(),
                    reason,
                }),
            }
        }
        if dry_run {
            return Ok(report);
        }
        if !deltas.is_empty() {
            apply_deltas_to_path(&path, ConfigLayerKind::Global, &deltas).map_err(|error| {
                match error {
                    codegg_config::config_write::ConfigWriteError::Conflict { .. } => {
                        EggpoolError::DeclarationConflict
                    }
                    codegg_config::config_write::ConfigWriteError::InvalidConnectionId {
                        ..
                    } => EggpoolError::InvalidDeclaration,
                    _ => EggpoolError::DeclarationWrite,
                }
            })?;
        }
        let mut taken = report.declarations_written.clone();
        taken.extend(report.adopted.iter().cloned());
        for id in &taken {
            let Ok(connection_id) = ProviderConnectionId::parse(id) else {
                continue;
            };
            if let Err(error) = store.adopt_config_materialized(&connection_id).await {
                // The declaration is in the file but the row is not yet owned; the next run adopts it.
                tracing::warn!(%id, ?error, "imported provider connection could not be adopted");
            }
        }
        if !taken.is_empty() {
            write_import_receipt(&path, &report)?;
        }
        Ok(report)
    }
}

fn read_global_declarations(
    path_override: Option<&Path>,
) -> Result<std::collections::HashMap<String, ConnectionDeclaration>, EggpoolError> {
    let path = path_override
        .map(Path::to_path_buf)
        .or_else(codegg_config::global_config_path)
        .ok_or(EggpoolError::DeclarationRead)?;
    if !path.exists() {
        return Ok(std::collections::HashMap::new());
    }
    let config = codegg_config::load_config(&path).map_err(|_| EggpoolError::DeclarationRead)?;
    config
        .validate()
        .map_err(|_| EggpoolError::InvalidDeclaration)?;
    Ok(config.connections.unwrap_or_default())
}

fn write_global_declaration(
    path_override: Option<&Path>,
    id: &ProviderConnectionId,
    declaration: &ConnectionDeclaration,
) -> Result<(), EggpoolError> {
    let value = serde_json::to_value(declaration).map_err(|_| EggpoolError::InvalidDeclaration)?;
    let delta = ConfigDelta::from_segments(["connections", id.as_str()], value);
    apply_global_declaration_delta(path_override, &delta)
}

fn remove_global_declaration(
    path_override: Option<&Path>,
    id: &ProviderConnectionId,
) -> Result<(), EggpoolError> {
    let delta = ConfigDelta::remove_from_segments(["connections", id.as_str()]);
    apply_global_declaration_delta(path_override, &delta)
}

fn apply_global_declaration_delta(
    path_override: Option<&Path>,
    delta: &ConfigDelta,
) -> Result<(), EggpoolError> {
    let result = match path_override {
        Some(path) => {
            codegg_config::config_write::apply_delta_to_path(path, ConfigLayerKind::Global, delta)
        }
        None => apply_delta(ConfigLayerKind::Global, delta),
    };
    result.map(|_| ()).map_err(|error| match error {
        codegg_config::config_write::ConfigWriteError::Conflict { .. } => {
            EggpoolError::DeclarationConflict
        }
        codegg_config::config_write::ConfigWriteError::InvalidConnectionId { .. } => {
            EggpoolError::InvalidDeclaration
        }
        _ => EggpoolError::DeclarationWrite,
    })
}

/// The declaration scope a row's scope projects onto.
fn connection_scope(scope: &ProviderScope) -> ConnectionScope {
    match scope {
        ProviderScope::Personal { owner } => ConnectionScope {
            kind: ConnectionScopeKind::Personal,
            owner: Some(owner.as_str().to_owned()),
            project_id: None,
            deployment_id: None,
        },
        ProviderScope::Project { project_id } => ConnectionScope {
            kind: ConnectionScopeKind::Project,
            owner: None,
            project_id: Some(project_id.as_str().to_owned()),
            deployment_id: None,
        },
        ProviderScope::Deployment { deployment_id } => ConnectionScope {
            kind: ConnectionScopeKind::Deployment,
            owner: None,
            project_id: None,
            deployment_id: Some(deployment_id.clone()),
        },
    }
}

/// The declaration that describes a connection the rotation just declared, resolved as
/// the file resolves it so a form the file would refuse is never written.
fn declaration_for_rotation(
    id: &ProviderConnectionId,
    current: &ProviderConnection,
    endpoint: &Endpoint,
    tls_policy: TlsPolicy,
    display_name: &str,
    binding: &codegg_core::provider_connections::SecretBindingLocator,
    has_credential: bool,
) -> Result<ConnectionDeclaration, String> {
    let declaration = ConnectionDeclaration {
        provider_kind: Some(binding.provider_ref.clone()),
        display_name: Some(display_name.to_owned()),
        endpoint: Some(endpoint.as_str().to_owned()),
        tls_policy: Some(match tls_policy {
            TlsPolicy::Required => ConnectionTlsPolicy::Required,
            TlsPolicy::Optional => ConnectionTlsPolicy::Optional,
            TlsPolicy::Disabled => ConnectionTlsPolicy::Disabled,
        }),
        scope: Some(connection_scope(&current.scope)),
        auth: Some(if has_credential {
            ConfigAuthConfig::Stored {
                account_id: Some(binding.account_ref.clone()),
            }
        } else {
            ConfigAuthConfig::None
        }),
        account_id: Some(binding.account_ref.clone()),
        enabled: Some(true),
    };
    declaration
        .resolve(
            id.as_str(),
            Some(ConfigLayerKind::Global),
            Some(codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID),
        )
        .map_err(|errors| errors.join("; "))
}

fn declaration_for_spec(spec: &NormalizedSpec, account_id: &str) -> ConnectionDeclaration {
    ConnectionDeclaration {
        provider_kind: Some(spec.provider_id.clone()),
        display_name: Some(spec.display_name.clone()),
        endpoint: Some(spec.endpoint.as_str().to_owned()),
        tls_policy: Some(match spec.tls_policy {
            TlsPolicy::Required => ConnectionTlsPolicy::Required,
            TlsPolicy::Optional => ConnectionTlsPolicy::Optional,
            TlsPolicy::Disabled => ConnectionTlsPolicy::Disabled,
        }),
        scope: Some(connection_scope(&spec.scope)),
        auth: Some(if spec.has_credential {
            ConfigAuthConfig::Stored {
                account_id: Some(account_id.to_owned()),
            }
        } else {
            ConfigAuthConfig::None
        }),
        account_id: Some(account_id.to_owned()),
        enabled: Some(true),
    }
}

fn import_skip_reason(state: ProviderConnectionState) -> Option<&'static str> {
    match state {
        ProviderConnectionState::Active | ProviderConnectionState::CredentialMissing => None,
        ProviderConnectionState::Disabled => Some("the connection is disabled"),
        ProviderConnectionState::Tombstoned => Some("the connection is retired"),
        ProviderConnectionState::ProvisioningRotating => {
            Some("the connection is still provisioning")
        }
        ProviderConnectionState::Error => Some("the connection is in an error state"),
        ProviderConnectionState::Stale => Some("the connection is stale"),
    }
}

/// The declaration for a row the file has not described yet; every field comes from
/// the row, including the credential provider reference.
fn declaration_for_row(row: &ProviderConnection) -> Result<ConnectionDeclaration, String> {
    let binding = row.secret_binding.as_ref();
    let provider_kind = match binding {
        Some(binding) => binding.provider_ref.clone(),
        None => row
            .provider_kind
            .storage_key()
            .map_err(|error| error.to_string())?,
    };
    let account_id = binding
        .map(|binding| binding.account_ref.clone())
        .unwrap_or_else(|| row.id.as_str().to_owned());
    Ok(ConnectionDeclaration {
        provider_kind: Some(provider_kind),
        display_name: Some(row.display_name.clone()),
        endpoint: Some(row.endpoint.as_str().to_owned()),
        tls_policy: Some(match row.tls_policy {
            TlsPolicy::Required => ConnectionTlsPolicy::Required,
            TlsPolicy::Optional => ConnectionTlsPolicy::Optional,
            TlsPolicy::Disabled => ConnectionTlsPolicy::Disabled,
        }),
        scope: Some(connection_scope(&row.scope)),
        auth: Some(ConfigAuthConfig::Stored {
            account_id: Some(account_id.clone()),
        }),
        account_id: Some(account_id),
        enabled: Some(true),
    })
}

/// The declaration an import writes, resolved as the file resolves it; an undescribable
/// row is reported instead of written.
fn declaration_for_import(
    id: &ProviderConnectionId,
    row: &ProviderConnection,
) -> Result<ConnectionDeclaration, String> {
    let declaration = declaration_for_row(row)?;
    let resolved = declaration
        .resolve(
            id.as_str(),
            Some(ConfigLayerKind::Global),
            Some(codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID),
        )
        .map_err(|errors| errors.join("; "))?;
    let tls_policy = match resolved.tls_policy {
        Some(ConnectionTlsPolicy::Required) => TlsPolicy::Required,
        Some(ConnectionTlsPolicy::Optional) => TlsPolicy::Optional,
        Some(ConnectionTlsPolicy::Disabled) => TlsPolicy::Disabled,
        None => return Err("the declaration has no TLS policy".to_owned()),
    };
    Endpoint::new(resolved.endpoint.as_deref().unwrap_or_default(), tls_policy)
        .map_err(|error| error.to_string())?;
    Ok(resolved)
}

/// Durable record of one import run beside the configuration file; the row ownership
/// marker, not this receipt, makes a second run take nothing.
fn write_import_receipt(
    config_path: &Path,
    report: &ConnectionImportReport,
) -> Result<(), EggpoolError> {
    let path = config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("connection-import.json");
    let imported = report
        .declarations_written
        .iter()
        .chain(report.adopted.iter())
        .cloned()
        .collect::<Vec<_>>();
    let skipped = report
        .skipped
        .iter()
        .map(|skip| serde_json::json!({ "id": skip.id, "reason": skip.reason }))
        .collect::<Vec<_>>();
    let receipt = serde_json::json!({
        "run_id": report.run_id,
        "file": report.file,
        "time_created": now_millis(),
        "imported": imported,
        "skipped": skipped,
    });
    let body = serde_json::to_vec_pretty(&receipt).map_err(|_| EggpoolError::DeclarationWrite)?;
    write_file_atomically(&path, &body)
}

/// Write a file through a temporary name and rename; a partial receipt would read as "took nothing".
fn write_file_atomically(path: &Path, contents: &[u8]) -> Result<(), EggpoolError> {
    let temporary = path.with_extension(format!(
        "json.tmp.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&temporary, contents).map_err(|_| EggpoolError::DeclarationWrite)?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        tracing::warn!(%error, path = %path.display(), "import receipt could not be replaced");
        return Err(EggpoolError::DeclarationWrite);
    }
    Ok(())
}

fn provider_is_credential_optional(provider_id: &str) -> bool {
    setup_catalog::setup_definition(provider_id)
        .is_some_and(|definition| !definition.credential_required)
}

fn provider_connection_input(
    spec: &NormalizedSpec,
    account_id: &str,
    secret_ref: SecretRef,
) -> Result<NewProviderConnection, EggpoolError> {
    let provider_kind = provider_kind_from_declaration(&spec.provider_id);
    let secret_binding =
        SecretBindingLocator::new(secret_ref, spec.provider_id.clone(), account_id)
            .map_err(|_| EggpoolError::Storage)?;
    Ok(NewProviderConnection {
        provider_kind,
        display_name: spec.display_name.clone(),
        endpoint: spec.endpoint.clone(),
        tls_policy: spec.tls_policy,
        scope: spec.scope.clone(),
        secret_binding: Some(secret_binding),
    })
}

fn declaration_input(
    id: &ProviderConnectionId,
    declaration: &ConnectionDeclaration,
    credentials: Option<&Arc<codegg_providers::CredentialStore>>,
) -> Result<(NewProviderConnection, ProviderConnectionState), EggpoolError> {
    let provider_id = declaration
        .provider_kind
        .as_deref()
        .ok_or(EggpoolError::InvalidDeclaration)?;
    let provider_kind = provider_kind_from_declaration(provider_id);
    let display_name = declaration
        .display_name
        .clone()
        .ok_or(EggpoolError::InvalidDeclaration)?;
    let endpoint_value = declaration
        .endpoint
        .as_deref()
        .ok_or(EggpoolError::InvalidDeclaration)?;
    let tls_policy = match declaration
        .tls_policy
        .ok_or(EggpoolError::InvalidDeclaration)?
    {
        ConnectionTlsPolicy::Required => TlsPolicy::Required,
        ConnectionTlsPolicy::Optional => TlsPolicy::Optional,
        ConnectionTlsPolicy::Disabled => TlsPolicy::Disabled,
    };
    let endpoint =
        Endpoint::new(endpoint_value, tls_policy).map_err(|_| EggpoolError::InvalidDeclaration)?;
    let scope = declaration
        .scope
        .as_ref()
        .ok_or(EggpoolError::InvalidDeclaration)?;
    let scope = match scope.kind {
        ConnectionScopeKind::Personal => ProviderScope::personal(
            PrincipalId::parse(
                scope
                    .owner
                    .as_deref()
                    .ok_or(EggpoolError::InvalidDeclaration)?,
            )
            .map_err(|_| EggpoolError::InvalidDeclaration)?,
        ),
        ConnectionScopeKind::Project => ProviderScope::project(
            ProjectId::parse(
                scope
                    .project_id
                    .as_deref()
                    .ok_or(EggpoolError::InvalidDeclaration)?,
            )
            .map_err(|_| EggpoolError::InvalidDeclaration)?,
        ),
        ConnectionScopeKind::Deployment => ProviderScope::deployment(
            scope
                .deployment_id
                .clone()
                .ok_or(EggpoolError::InvalidDeclaration)?,
        )
        .map_err(|_| EggpoolError::InvalidDeclaration)?,
    };
    let auth = declaration
        .auth
        .as_ref()
        .ok_or(EggpoolError::InvalidDeclaration)?;
    let account_id = match auth {
        ConfigAuthConfig::Stored { account_id } => {
            account_id.as_deref().unwrap_or(id.as_str()).to_owned()
        }
        _ => id.as_str().to_owned(),
    };
    let desired_binding = SecretBindingLocator::new(
        SecretRef::parse(id.as_str()).map_err(|_| EggpoolError::InvalidDeclaration)?,
        provider_id.to_owned(),
        account_id.clone(),
    )
    .map_err(|_| EggpoolError::InvalidDeclaration)?;
    let stored_auth = matches!(auth, ConfigAuthConfig::Stored { .. });
    let credential_optional = provider_is_credential_optional(provider_id);
    let provider_auth = provider_auth_config(auth);
    let resolver_context = codegg_providers::ResolverContext {
        provider_id: provider_id.to_owned(),
        account_id: stored_auth.then(|| account_id.clone()),
        store: if stored_auth {
            credentials.cloned()
        } else {
            None
        },
        capability: codegg_providers::credential_capability_for(provider_id),
        ..Default::default()
    };
    let mut secret_binding = None;
    let mut credential_reason = None;
    if matches!(auth, ConfigAuthConfig::None) && credential_optional {
        secret_binding = Some(desired_binding);
    } else {
        match codegg_providers::AuthResolver::new().resolve(Some(&provider_auth), &resolver_context)
        {
            Ok(Some(resolved)) if !resolved.credential.secret.is_empty() => {
                if let Some(credentials) = credentials {
                    let existing = credentials
                        .get_credential(provider_id, Some(&account_id))
                        .ok()
                        .flatten();
                    // An OAuth refreshable envelope is authoritative; never overwrite with plaintext bearer projection.
                    let oauth_preserved = existing
                        .as_ref()
                        .is_some_and(|credential| credential.is_oauth())
                        && resolved.credential.is_oauth();
                    let unchanged = oauth_preserved
                        || existing.as_ref().is_some_and(|credential| {
                            credential.secret == resolved.credential.secret
                                && credential.kind == resolved.credential.kind
                                && credential.expires_at == resolved.credential.expires_at
                        });
                    if !unchanged {
                        if credentials
                            .find_record(provider_id, Some(&account_id))
                            .is_some()
                        {
                            tracing::info!(
                                %id,
                                provider_id,
                                account_id,
                                "config-materialized connection overwrites an existing credential"
                            );
                        }
                        if let Err(error) = credentials.put(
                            provider_id,
                            Some(&account_id),
                            resolved.credential.kind,
                            &resolved.credential.secret,
                            resolved.credential.expires_at,
                            Vec::new(),
                        ) {
                            credential_reason = Some(declaration_auth_failure_reason(&error));
                            if credentials.remove(provider_id, Some(&account_id)).is_err() {
                                tracing::warn!(
                                    %id,
                                    provider_id,
                                    account_id,
                                    reason = "credential_store_cleanup_failed",
                                    "provider declaration credential cleanup failed"
                                );
                            }
                        } else {
                            secret_binding = Some(desired_binding);
                        }
                    } else {
                        secret_binding = Some(desired_binding);
                    }
                } else {
                    credential_reason = Some("credential_store_unavailable");
                }
            }
            Ok(Some(_)) => credential_reason = Some("empty_credential"),
            Ok(None) => credential_reason = Some("no_credential_resolved"),
            Err(error) => credential_reason = Some(declaration_auth_failure_reason(&error)),
        }
    }
    if let Some(reason) = credential_reason {
        tracing::warn!(
            %id,
            provider_id,
            account_id,
            reason,
            "provider declaration credential could not be resolved"
        );
    }
    let state = if declaration.enabled == Some(false) {
        ProviderConnectionState::Disabled
    } else if secret_binding.is_some() {
        ProviderConnectionState::Active
    } else {
        ProviderConnectionState::CredentialMissing
    };
    Ok((
        NewProviderConnection {
            provider_kind,
            display_name,
            endpoint,
            tls_policy,
            scope,
            secret_binding,
        },
        state,
    ))
}

fn provider_auth_config(auth: &ConfigAuthConfig) -> codegg_providers::AuthConfig {
    match auth {
        ConfigAuthConfig::ApiKey {
            env,
            value,
            encrypted_value,
        } => codegg_providers::AuthConfig::ApiKey {
            env: env.clone(),
            value: value.clone(),
            encrypted_value: encrypted_value.clone(),
        },
        ConfigAuthConfig::Stored { account_id } => codegg_providers::AuthConfig::Stored {
            account_id: account_id.clone(),
        },
        ConfigAuthConfig::ExternalCommand {
            command,
            args,
            timeout_ms,
        } => codegg_providers::AuthConfig::ExternalCommand {
            command: command.clone(),
            args: args.clone(),
            timeout_ms: *timeout_ms,
        },
        ConfigAuthConfig::OAuthDevice {
            client_id,
            scopes,
            auth_url,
            token_url,
        } => codegg_providers::AuthConfig::OAuthDevice {
            client_id: client_id.clone(),
            scopes: scopes.clone(),
            auth_url: auth_url.clone(),
            token_url: token_url.clone(),
        },
        ConfigAuthConfig::None => codegg_providers::AuthConfig::None,
    }
}

fn declaration_auth_failure_reason(error: &codegg_providers::AuthError) -> &'static str {
    match error {
        codegg_providers::AuthError::NotFound(_) => "credential_not_found",
        codegg_providers::AuthError::Expired(_) => "credential_expired",
        codegg_providers::AuthError::AmbiguousCredential { .. } => "credential_ambiguous",
        codegg_providers::AuthError::MasterKeyMissing => "master_key_missing",
        codegg_providers::AuthError::Crypto(_) => "credential_decryption_failed",
        codegg_providers::AuthError::Io(_) => "credential_store_io_failed",
        codegg_providers::AuthError::Json(_) => "credential_store_data_invalid",
        codegg_providers::AuthError::Unsupported(_) => "unsupported_auth_mode",
        codegg_providers::AuthError::Invalid(_) => "invalid_auth_configuration",
        codegg_providers::AuthError::ExternalCommand { .. } => "external_auth_failed",
    }
}

fn provider_kind_from_declaration(provider_id: &str) -> ProviderKind {
    match provider_id {
        "eggpool" => ProviderKind::Eggpool,
        "openai_compatible" => ProviderKind::OpenAiCompatible,
        "openai" => ProviderKind::OpenAi,
        "anthropic" => ProviderKind::Anthropic,
        "google" => ProviderKind::Google,
        "azure_openai" => ProviderKind::AzureOpenAi,
        value if value == EGGPOOL_PRESET_ID => ProviderKind::Eggpool,
        value if value == AZURE_ID => ProviderKind::AzureOpenAi,
        value if value == CUSTOM_COMPATIBLE_ID => ProviderKind::OpenAiCompatible,
        value if value.starts_with("other:") => {
            ProviderKind::Other(value.trim_start_matches("other:").to_owned())
        }
        value => ProviderKind::Other(value.to_owned()),
    }
}

/// Provider-neutral normalization driven by the setup catalog: fixed endpoints resolve
/// to the catalog URL, endpoint-requiring providers validate a full user URL, proxies reuse preset normalization.
fn normalize_generic(
    request: &CreateProviderConnectionRequest,
    oauth: Option<codegg_providers::OAuthProviderKind>,
) -> Result<NormalizedSpec, EggpoolError> {
    let provider_id = request.provider_id.trim();
    if provider_id.is_empty() || provider_id.chars().any(char::is_control) {
        return Err(EggpoolError::UnsupportedProvider(
            request.provider_id.clone(),
        ));
    }
    let definition = setup_catalog::setup_definition(provider_id)
        .ok_or_else(|| EggpoolError::UnsupportedProvider(provider_id.to_string()))?;
    if !definition.connectable {
        return Err(EggpoolError::UnsupportedProvider(provider_id.to_string()));
    }
    let (credential_kind, has_credential) = if let Some(kind) = oauth {
        let expected_flow = match kind {
            codegg_providers::OAuthProviderKind::Xai => SetupAuthFlow::OAuthDevice,
            codegg_providers::OAuthProviderKind::ChatGpt => SetupAuthFlow::OAuthLoopback,
        };
        if kind.provider_id() != provider_id || definition.auth_flow != expected_flow {
            return Err(EggpoolError::UnsupportedProvider(provider_id.to_string()));
        }
        if request.credential.is_some() {
            return Err(EggpoolError::UnsupportedCredentialKind);
        }
        (codegg_providers::CredentialKind::BearerToken, true)
    } else {
        if definition.auth_flow != SetupAuthFlow::Credential {
            return Err(EggpoolError::OAuthFlowRequired(provider_id.to_string()));
        }
        let credential_kind = match request.credential_kind {
            ProviderCredentialKind::ApiKey => codegg_providers::CredentialKind::ApiKey,
            ProviderCredentialKind::Bearer => codegg_providers::CredentialKind::BearerToken,
        };
        if !definition.credential_capability.accepts(credential_kind) {
            return Err(EggpoolError::UnsupportedCredentialKind);
        }
        if definition.credential_required && request.credential.is_none() {
            return Err(EggpoolError::CredentialRequired);
        }
        (credential_kind, request.credential.is_some())
    };
    let mut display_name =
        display_name_for(request.display_name.as_deref(), definition.display_name)?;
    let mut scope = scope_from_generic(&request.scope)?;
    let (endpoint, tls_policy) = match definition.endpoint_policy {
        SetupEndpointPolicy::Fixed { base_url } => {
            if request
                .endpoint
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
                || request.port.is_some()
                || request.tls_policy.is_some()
            {
                return Err(EggpoolError::InvalidEndpoint(
                    "endpoint is managed by the provider definition".into(),
                ));
            }
            let endpoint = Endpoint::new(base_url, TlsPolicy::Required)
                .map_err(|error| EggpoolError::InvalidEndpoint(error.to_string()))?;
            (endpoint, TlsPolicy::Required)
        }
        SetupEndpointPolicy::OptionalOverride { default_base_url } => {
            if request.port.is_some() {
                return Err(EggpoolError::InvalidEndpoint(
                    "explicit ports are only supported by proxy presets".into(),
                ));
            }
            match request
                .endpoint
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                Some(raw) => endpoint_from_user_url(raw, request.tls_policy)?,
                None => {
                    let base_url = default_base_url.ok_or_else(|| {
                        EggpoolError::InvalidEndpoint("provider has no default endpoint".into())
                    })?;
                    endpoint_from_user_url(base_url, None)?
                }
            }
        }
        SetupEndpointPolicy::RequiredEndpoint => {
            if request.port.is_some() {
                return Err(EggpoolError::InvalidEndpoint(
                    "explicit ports are only supported by proxy presets".into(),
                ));
            }
            let raw = request
                .endpoint
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| EggpoolError::InvalidEndpoint("endpoint is required".into()))?;
            endpoint_from_user_url(raw, request.tls_policy)?
        }
        SetupEndpointPolicy::ProxyPreset { default_port } => {
            let compat = CreateEggpoolConnectionRequest {
                host: request.endpoint.clone().unwrap_or_default(),
                port: request.port,
                tls_policy: request
                    .tls_policy
                    .unwrap_or(ProviderTlsPolicy::Required)
                    .into(),
                api_key: request
                    .credential
                    .clone()
                    .ok_or(EggpoolError::CredentialRequired)?,
                display_name: Some(display_name.clone()),
                scope: request.scope.clone().into(),
                operation_id: request.operation_id.clone(),
            };
            let normalized = normalize_endpoint(&compat, default_port, definition.display_name)?;
            // Adopt the preset's scope/display so host and generic forms agree exactly.
            display_name = normalized.display_name;
            scope = normalized.scope;
            (normalized.endpoint, normalized.tls_policy)
        }
    };
    Ok(NormalizedSpec {
        provider_id: provider_id.to_string(),
        provider_storage_key: storage_provider_kind(provider_id)?,
        endpoint,
        tls_policy,
        scope,
        display_name,
        credential_kind,
        probe_strategy: definition.probe_strategy,
        has_credential,
    })
}

/// Storage `provider_kind` for one setup-catalog provider: native keys stay, every
/// other catalog provider is `other:{id}`, unknown IDs rejected before any write.
fn storage_provider_kind(provider_id: &str) -> Result<String, EggpoolError> {
    match provider_id {
        EGGPOOL_PRESET_ID => Ok(EGGPOOL_PRESET_ID.to_string()),
        "openai" => Ok("openai".to_string()),
        "anthropic" => Ok("anthropic".to_string()),
        "google" => Ok("google".to_string()),
        AZURE_ID => Ok("azure_openai".to_string()),
        CUSTOM_COMPATIBLE_ID => Ok("openai_compatible".to_string()),
        _ if setup_catalog::setup_definition(provider_id).is_some() => {
            Ok(format!("other:{provider_id}"))
        }
        _ => Err(EggpoolError::UnsupportedProvider(provider_id.to_string())),
    }
}

fn display_name_for(requested: Option<&str>, default: &str) -> Result<String, EggpoolError> {
    if let Some(requested) = requested {
        let display_name = requested.trim();
        if display_name.is_empty()
            || display_name.len() > 200
            || display_name.chars().any(char::is_control)
        {
            return Err(EggpoolError::InvalidEndpoint(
                "display name is invalid".into(),
            ));
        }
        if !codegg_core::session::qualified_model::is_grammar_safe_name(display_name) {
            return Err(EggpoolError::InvalidEndpoint(
                "display name must contain only letters, digits, '.', '_' or '-'".into(),
            ));
        }
        return Ok(display_name.to_owned());
    }

    // Defaults are generated metadata: replace unsafe runs, bound the label, keep empty default usable.
    let mut display_name = String::new();
    let mut separator_pending = false;
    for character in default.trim().chars() {
        if display_name.len() == 200 {
            break;
        }
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
            display_name.push(character);
            separator_pending = false;
        } else if !display_name.is_empty() && !separator_pending {
            display_name.push('-');
            separator_pending = true;
        }
    }
    if display_name.is_empty() {
        display_name.push_str("connection");
    }
    Ok(display_name)
}

fn scope_from_generic(scope: &ProviderConnectionScope) -> Result<ProviderScope, EggpoolError> {
    let scope = match scope {
        ProviderConnectionScope::Personal { owner_id } => ProviderScope::personal(
            PrincipalId::parse(owner_id)
                .map_err(|_| EggpoolError::InvalidScope("owner id is invalid".into()))?,
        ),
        ProviderConnectionScope::Project { project_id } => ProviderScope::project(
            ProjectId::parse(project_id)
                .map_err(|_| EggpoolError::InvalidScope("project id is invalid".into()))?,
        ),
        ProviderConnectionScope::Deployment { deployment_id } => {
            ProviderScope::deployment(deployment_id.clone())
                .map_err(|_| EggpoolError::InvalidScope("deployment id is invalid".into()))?
        }
    };
    Ok(scope)
}

/// Validate a caller-supplied full base URL for endpoint-requiring/override-capable
/// providers; rejects userinfo, query, fragment, control chars, traversal before network.
fn validate_user_endpoint(raw: &str) -> Result<String, EggpoolError> {
    let invalid = |message: &str| EggpoolError::InvalidEndpoint(message.into());
    let value = raw.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(invalid("endpoint must be a non-empty URL"));
    }
    if has_path_traversal(value) {
        return Err(invalid("path traversal is not permitted"));
    }
    let parsed = url::Url::parse(value).map_err(|_| invalid("endpoint must be a valid URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(invalid("only HTTP(S) endpoints are supported"));
    }
    if parsed.username() != ""
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(invalid("userinfo, query, and fragment are not permitted"));
    }
    if parsed.port() == Some(0) {
        return Err(invalid("port must be in range 1..=65535"));
    }
    if parsed
        .path_segments()
        .map(|mut segments| segments.any(|segment| segment == ".."))
        .unwrap_or(false)
    {
        return Err(invalid("path traversal is not permitted"));
    }
    Ok(value.trim_end_matches('/').to_owned())
}

fn has_path_traversal(value: &str) -> bool {
    let path = value.split(['?', '#']).next().unwrap_or_default();
    path.split('/').any(|segment| {
        segment == ".."
            || segment.eq_ignore_ascii_case("%2e%2e")
            || segment.eq_ignore_ascii_case("%2e.%2e")
            || segment.eq_ignore_ascii_case(".%2e")
    })
}

fn endpoint_from_user_url(
    raw: &str,
    tls_policy: Option<ProviderTlsPolicy>,
) -> Result<(Endpoint, TlsPolicy), EggpoolError> {
    let url = validate_user_endpoint(raw)?;
    let policy = match tls_policy {
        Some(ProviderTlsPolicy::Required) => TlsPolicy::Required,
        Some(ProviderTlsPolicy::Optional) => TlsPolicy::Optional,
        Some(ProviderTlsPolicy::Disabled) => TlsPolicy::Disabled,
        None if url.starts_with("https://") => TlsPolicy::Required,
        None => TlsPolicy::Disabled,
    };
    let endpoint = Endpoint::new(&url, policy)
        .map_err(|error| EggpoolError::InvalidEndpoint(error.to_string()))?;
    Ok((endpoint, policy))
}

struct NormalizedEndpoint {
    endpoint: Endpoint,
    tls_policy: TlsPolicy,
    scope: ProviderScope,
    display_name: String,
}

/// Shared host/port/TLS/path normalization for proxy presets.
fn normalize_endpoint(
    request: &CreateEggpoolConnectionRequest,
    default_port: u16,
    default_display: &str,
) -> Result<NormalizedEndpoint, EggpoolError> {
    if request.host.chars().any(char::is_control) || request.host.trim().is_empty() {
        return Err(EggpoolError::InvalidEndpoint(
            "host is empty or contains control characters".into(),
        ));
    }
    let policy = match request.tls_policy {
        EggpoolTlsPolicy::Required => TlsPolicy::Required,
        EggpoolTlsPolicy::Optional => TlsPolicy::Optional,
        EggpoolTlsPolicy::Disabled => TlsPolicy::Disabled,
    };
    let raw = request.host.trim();
    let scheme = if raw.contains("://") {
        String::new()
    } else if policy == TlsPolicy::Disabled {
        "http://".to_owned()
    } else {
        "https://".to_owned()
    };
    let parsed = url::Url::parse(&format!("{scheme}{raw}"))
        .map_err(|_| EggpoolError::InvalidEndpoint("host must be a valid HTTP(S) origin".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(EggpoolError::InvalidEndpoint(
            "only HTTP(S) hosts are supported".into(),
        ));
    }
    if parsed.username() != ""
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(EggpoolError::InvalidEndpoint(
            "userinfo, query, and fragment are not permitted".into(),
        ));
    }
    if parsed.path().split('/').any(|segment| {
        segment == ".."
            || segment.eq_ignore_ascii_case("%2e%2e")
            || segment.eq_ignore_ascii_case("%2e.%2e")
            || segment.eq_ignore_ascii_case(".%2e")
    }) {
        return Err(EggpoolError::InvalidEndpoint(
            "path traversal is not permitted".into(),
        ));
    }
    if request.port.is_some() && parsed.port().is_some() && request.port != parsed.port() {
        return Err(EggpoolError::InvalidEndpoint(
            "explicit port conflicts with host port".into(),
        ));
    }
    let port = request.port.or(parsed.port()).unwrap_or(default_port);
    if port == 0 {
        return Err(EggpoolError::InvalidEndpoint(
            "port must be in range 1..=65535".into(),
        ));
    }
    let mut origin = parsed;
    origin
        .set_port(Some(port))
        .map_err(|_| EggpoolError::InvalidEndpoint("invalid port".into()))?;
    match policy {
        TlsPolicy::Required if origin.scheme() != "https" => {
            return Err(EggpoolError::InvalidEndpoint("TLS is required".into()))
        }
        TlsPolicy::Disabled if origin.scheme() != "http" => {
            return Err(EggpoolError::InvalidEndpoint(
                "TLS must be disabled for HTTP".into(),
            ))
        }
        _ => {}
    }
    let mut path = origin.path().trim_end_matches('/').to_owned();
    if path.is_empty() {
        path = "/v1".into();
    } else if !path.ends_with("/v1") {
        path.push_str("/v1");
    }
    origin.set_path(&path);
    let endpoint = Endpoint::new(origin.as_str(), policy)
        .map_err(|e| EggpoolError::InvalidEndpoint(e.to_string()))?;
    let display_name = request
        .display_name
        .as_deref()
        .unwrap_or(default_display)
        .trim();
    if display_name.is_empty()
        || display_name.len() > 200
        || display_name.chars().any(char::is_control)
    {
        return Err(EggpoolError::InvalidEndpoint(
            "display name is invalid".into(),
        ));
    }
    let scope = match &request.scope {
        EggpoolConnectionScope::Personal { owner_id } => ProviderScope::personal(
            PrincipalId::parse(owner_id)
                .map_err(|_| EggpoolError::InvalidScope("owner id is invalid".into()))?,
        ),
        EggpoolConnectionScope::Project { project_id } => ProviderScope::project(
            ProjectId::parse(project_id)
                .map_err(|_| EggpoolError::InvalidScope("project id is invalid".into()))?,
        ),
        EggpoolConnectionScope::Deployment { deployment_id } => {
            ProviderScope::deployment(deployment_id.clone())
                .map_err(|_| EggpoolError::InvalidScope("deployment id is invalid".into()))?
        }
    };
    Ok(NormalizedEndpoint {
        endpoint,
        tls_policy: policy,
        scope,
        display_name: display_name.to_owned(),
    })
}

async fn probe(
    endpoint: &str,
    api_key: &str,
    provider_id: Option<&str>,
    cancel: CancellationToken,
) -> Result<ProbeResult, ProbeReason> {
    probe_with_options(
        endpoint,
        api_key,
        provider_id,
        cancel,
        codegg_providers::EggpoolProbeOptions::default(),
    )
    .await
}

/// Bounded credential-verification budget: a real one-token completion, tighter than
/// the caller's workflow timeout and never inheriting a long refresh timeout.
const CREDENTIAL_VERIFY_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CREDENTIAL_VERIFY_TIMEOUT: Duration = Duration::from_secs(10);

async fn probe_with_options(
    endpoint: &str,
    api_key: &str,
    provider_id: Option<&str>,
    cancel: CancellationToken,
    options: codegg_providers::EggpoolProbeOptions,
) -> Result<ProbeResult, ProbeReason> {
    let started = Instant::now();
    // Generic compatible validation: explicit http(s) endpoint, no injected Eggpool default port.
    let probe = codegg_providers::CompatibleProbe::new(
        endpoint,
        codegg_providers::EggpoolApiKey::from(api_key),
        options,
    )
    .map_err(|error| map_probe_reason(error.reason_code()))?;
    let provider_cancel = codegg_providers::EggpoolCancellationToken::new();
    let summary = tokio::select! {
        _ = cancel.cancelled() => {
            provider_cancel.cancel();
            return Err(ProbeReason::Cancelled);
        }
        result = probe.probe(&provider_cancel) => result.map_err(|error| map_probe_reason(error.reason_code()))?
    };
    let discovered: Vec<ProbedModel> = summary
        .models
        .into_iter()
        .map(|model| ProbedModel {
            id: model.id,
            name: model.name,
            context_window: 128_000,
            max_output_tokens: None,
            supports_tools: true,
            supports_vision: false,
        })
        .collect();
    if discovered.is_empty() {
        return Err(ProbeReason::EmptyCatalog);
    }
    let models = qualify_routable_models(provider_id, discovered)?;
    // Compute catalog revision after qualification; digesting raw discovery would report
    // "catalog changed" against a freshly provisioned connection.
    let catalog_revision = codegg_providers::eggpool::digest_models(
        &models
            .iter()
            .map(|model| codegg_providers::EggpoolModelSummary {
                id: model.id.clone(),
                name: model.name.clone(),
            })
            .collect::<Vec<_>>(),
    );
    // A `/models` 2xx is a catalog fact, not credential evidence; `Verified` requires a
    // real completion because some endpoints answer unauthenticated readers with 200.
    let credential = verify_probe_credential(
        endpoint,
        api_key,
        provider_id,
        &models,
        &cancel,
        &provider_cancel,
    )
    .await?;
    Ok(ProbeResult {
        models,
        catalog_revision,
        duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        credential,
    })
}

/// Keep only models the shared wire profile can actually route. Refresh/rotate discovery
/// reads `/models` alone and would otherwise promote unroutable ids (`wire_unresolved`).
/// Providers the shared profile does not adapt are returned untouched; no reviewed contract.
fn qualify_routable_models(
    provider_id: Option<&str>,
    models: Vec<ProbedModel>,
) -> Result<Vec<ProbedModel>, ProbeReason> {
    let Some(provider_id) = provider_id else {
        return Ok(models);
    };
    if codegg_providers::provider_profile::shared_provider_id(provider_id).is_none() {
        return Ok(models);
    }
    let routable: Vec<ProbedModel> = models
        .into_iter()
        .filter(|model| {
            codegg_providers::provider_profile::resolve_route(provider_id, &model.id).is_ok()
        })
        .collect();
    // If qualification empties a non-empty catalog, fail the probe and keep the current
    // catalog instead of stranding the connection with zero models.
    if routable.is_empty() {
        return Err(ProbeReason::EmptyCatalog);
    }
    Ok(routable)
}

/// Run the bounded credential-verification completion: accepted → `Verified`; 401/403
/// fails the probe (`AuthenticationFailed`); empty catalog, unresolvable surface,
/// transport/non-auth failure → `Unverified` (never a promotion).
async fn verify_probe_credential(
    endpoint: &str,
    api_key: &str,
    provider_id: Option<&str>,
    models: &[ProbedModel],
    cancel: &CancellationToken,
    provider_cancel: &codegg_providers::EggpoolCancellationToken,
) -> Result<CredentialVerification, ProbeReason> {
    // Empty catalog leaves nothing to verify; report unverified rather than claiming Verified.
    let Some(model) = pick_verification_model(provider_id, models) else {
        return Ok(CredentialVerification::Unverified);
    };
    let verifier = codegg_providers::CompatibleCredentialProbe::new(
        endpoint,
        codegg_providers::EggpoolApiKey::from(api_key),
        provider_id,
        codegg_providers::CredentialProbeOptions {
            connect_timeout: CREDENTIAL_VERIFY_CONNECT_TIMEOUT,
            request_timeout: CREDENTIAL_VERIFY_TIMEOUT,
            overall_timeout: CREDENTIAL_VERIFY_TIMEOUT,
        },
    )
    .map_err(|error| map_probe_reason(error.reason_code()))?;
    let outcome = tokio::select! {
        _ = cancel.cancelled() => {
            provider_cancel.cancel();
            return Err(ProbeReason::Cancelled);
        }
        result = verifier.verify(model, provider_cancel) => result
            .map_err(|error| map_probe_reason(error.reason_code()))?
    };
    match outcome {
        codegg_providers::CredentialVerificationOutcome::Accepted => {
            Ok(CredentialVerification::Verified)
        }
        // A typed 401/403 from a real completion proves a bad key and must abort the probe.
        codegg_providers::CredentialVerificationOutcome::Rejected => {
            Err(ProbeReason::AuthenticationFailed)
        }
        codegg_providers::CredentialVerificationOutcome::Inconclusive => {
            Ok(CredentialVerification::Unverified)
        }
    }
}

/// Choose the verification model: prefer a routable tool-capable model, then any
/// routable model, then tool-capable, then anything. An unroutable first entry would
/// make verification inconclusive. Returns `None` only for an empty catalog.
fn pick_verification_model<'a>(
    provider_id: Option<&str>,
    models: &'a [ProbedModel],
) -> Option<&'a str> {
    let routes = |model: &ProbedModel| {
        provider_id
            .and_then(|id| codegg_providers::provider_profile::resolve_route(id, &model.id).ok())
            .is_some()
    };
    models
        .iter()
        .find(|model| model.supports_tools && routes(model))
        .or_else(|| models.iter().find(|model| routes(model)))
        .or_else(|| models.iter().find(|model| model.supports_tools))
        .or_else(|| models.first())
        .map(|model| model.id.as_str())
}

fn map_probe_reason(reason: codegg_providers::EggpoolProbeReasonCode) -> ProbeReason {
    match reason {
        codegg_providers::EggpoolProbeReasonCode::Auth => ProbeReason::AuthenticationFailed,
        codegg_providers::EggpoolProbeReasonCode::Unreachable => ProbeReason::Unreachable,
        codegg_providers::EggpoolProbeReasonCode::Timeout => ProbeReason::Timeout,
        codegg_providers::EggpoolProbeReasonCode::Cancelled => ProbeReason::Cancelled,
        codegg_providers::EggpoolProbeReasonCode::Redirect => ProbeReason::RedirectDisallowed,
        codegg_providers::EggpoolProbeReasonCode::Tls => ProbeReason::TlsFailed,
        codegg_providers::EggpoolProbeReasonCode::InvalidJson => ProbeReason::InvalidJson,
        codegg_providers::EggpoolProbeReasonCode::Unsupported => ProbeReason::UnsupportedApi,
        codegg_providers::EggpoolProbeReasonCode::Empty => ProbeReason::EmptyCatalog,
        codegg_providers::EggpoolProbeReasonCode::Oversized => ProbeReason::CatalogOversized,
        codegg_providers::EggpoolProbeReasonCode::InvalidInput => ProbeReason::UnsupportedApi,
    }
}

/// Catalog discovery through the canonical provider definition and `Provider::models()`
/// behind cancellation/timeout bounds; provider-specific errors map to the generic
/// taxonomy. Success is only `Unverified` unless a typed auth error proves rejection.
async fn probe_provider_catalog(
    spec: &NormalizedSpec,
    secret: &str,
    oauth_credential: Option<codegg_providers::Credential>,
    cancel: CancellationToken,
) -> Result<ProbeResult, ProbeReason> {
    use codegg_providers::Provider as _;

    const MODEL_COUNT_LIMIT: usize = 256;
    const MODEL_STRING_LIMIT: usize = 256;

    let started = Instant::now();
    let credential = oauth_credential.unwrap_or_else(|| match spec.credential_kind {
        codegg_providers::CredentialKind::ApiKey => {
            codegg_providers::Credential::api_key(secret.to_owned())
        }
        codegg_providers::CredentialKind::BearerToken => {
            codegg_providers::Credential::bearer(secret.to_owned(), None)
        }
    });
    let provider = setup_catalog::build_durable_provider(
        &spec.provider_id,
        credential,
        Some(spec.endpoint.as_str()),
        &spec.display_name,
    )
    .map_err(|_| ProbeReason::UnsupportedApi)?;
    if cancel.is_cancelled() {
        return Err(ProbeReason::Cancelled);
    }
    let models = tokio::select! {
        _ = cancel.cancelled() => return Err(ProbeReason::Cancelled),
        result = tokio::time::timeout(WORKFLOW_TIMEOUT, provider.models()) => match result {
            Err(_) => return Err(ProbeReason::Timeout),
            Ok(Err(error)) => return Err(map_provider_error_reason(&error)),
            Ok(Ok(models)) => models,
        }
    };
    if models.len() > MODEL_COUNT_LIMIT {
        return Err(ProbeReason::CatalogOversized);
    }
    let mut probed = Vec::with_capacity(models.len());
    for model in &models {
        if model.id.trim().is_empty() {
            continue;
        }
        if model.id.chars().count() > MODEL_STRING_LIMIT
            || model.name.chars().count() > MODEL_STRING_LIMIT
        {
            return Err(ProbeReason::CatalogOversized);
        }
        probed.push(ProbedModel {
            id: model.id.clone(),
            name: if model.name.is_empty() {
                model.id.clone()
            } else {
                model.name.clone()
            },
            context_window: u64::try_from(model.context_window).unwrap_or(u64::MAX),
            max_output_tokens: model
                .max_output_tokens
                .map(|value| u64::try_from(value).unwrap_or(u64::MAX)),
            supports_tools: model.supports_tools,
            supports_vision: model.supports_vision,
        });
    }
    if probed.is_empty() {
        return Err(ProbeReason::EmptyCatalog);
    }
    let catalog_revision = codegg_providers::eggpool::digest_models(
        &probed
            .iter()
            .map(|model| codegg_providers::EggpoolModelSummary {
                id: model.id.clone(),
                name: model.name.clone(),
            })
            .collect::<Vec<_>>(),
    );
    let credential = CredentialVerification::from_probe(
        spec.probe_strategy.credential_evidence(),
        &CatalogOutcome::Available {
            model_count: probed.len(),
            revision: catalog_revision.clone(),
            duration_ms: 0,
        },
        false,
    );
    Ok(ProbeResult {
        models: probed,
        catalog_revision,
        duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        // `Provider::models()` success is a catalog fact, never credential evidence; classification
        // lands on `Unverified`, and real inference feedback promotes later.
        credential,
    })
}

fn map_provider_error_reason(error: &codegg_providers::ProviderError) -> ProbeReason {
    // Typed classification only: `error_class() == "auth"` covers `Auth` and 401/403 API errors.
    match error.error_class() {
        "auth" => ProbeReason::AuthenticationFailed,
        "timeout" => ProbeReason::Timeout,
        _ => ProbeReason::UnsupportedApi,
    }
}

fn error_code(error: &EggpoolError) -> &'static str {
    match error {
        EggpoolError::Probe(reason) => reason.code(),
        EggpoolError::Cancelled => "cancelled",
        EggpoolError::CredentialStore => "credential_store_unavailable",
        EggpoolError::OAuthFlowRequired(_) => "oauth_flow_required",
        EggpoolError::MasterKeyMissing => "master_key_missing",
        EggpoolError::InvalidEndpoint(_) => "invalid_endpoint",
        EggpoolError::InvalidScope(_) => "invalid_scope",
        EggpoolError::UnsupportedProvider(_) => "unsupported_provider",
        EggpoolError::UnsupportedCredentialKind => "unsupported_credential_kind",
        EggpoolError::CredentialRequired => "credential_required",
        EggpoolError::Conflict => "connection_conflict",
        EggpoolError::NameTaken(_) => "connection_name_taken",
        EggpoolError::Storage => "connection_storage_error",
        EggpoolError::DeclarationRead => "connection_declaration_read_failed",
        EggpoolError::DeclarationConflict => "connection_declaration_conflict",
        EggpoolError::DeclarationWrite => "connection_declaration_write_failed",
        EggpoolError::InvalidDeclaration => "invalid_connection_declaration",
        EggpoolError::GlobalDeclarationRequired => "global_connection_required",
        EggpoolError::Rotation(_) => "connection_rotation_failed",
        EggpoolError::Refresh(_) => "connection_refresh_failed",
    }
}

fn model_dto(
    config: &crate::config::schema::Config,
    provider_kind: &ProviderKind,
    model: &ProbedModel,
) -> ProviderModelDto {
    ProviderModelDto {
        id: model.id.clone(),
        name: model.name.clone(),
        context_window: model.context_window,
        max_output_tokens: model.max_output_tokens,
        supports_tools: model.supports_tools,
        supports_vision: model.supports_vision,
        reasoning_capability: Some(crate::core::session_selection::reasoning_capability_dto(
            config,
            provider_kind,
            &model.id,
        )),
    }
}
fn idempotency_key(spec: &NormalizedSpec) -> String {
    let mut h = Sha256::new();
    h.update(spec.provider_id.as_bytes());
    h.update([0]);
    h.update(spec.display_name.as_bytes());
    h.update([0]);
    h.update(spec.endpoint.as_str().as_bytes());
    h.update([0]);
    h.update(format!("{:?}", spec.scope).as_bytes());
    format!("sha256:{}", hex::encode(h.finalize()))
}
fn storage_scope(scope: &ProviderScope) -> (&'static str, &str) {
    match scope {
        ProviderScope::Personal { owner } => ("personal", owner.as_str()),
        ProviderScope::Project { project_id } => ("project", project_id.as_str()),
        ProviderScope::Deployment { deployment_id } => ("deployment", deployment_id.as_str()),
    }
}
fn scope_display(scope: &ProviderScope) -> String {
    let (kind, value) = storage_scope(scope);
    format!("{kind}:{value}")
}
fn tls_key(policy: TlsPolicy) -> &'static str {
    match policy {
        TlsPolicy::Required => "required",
        TlsPolicy::Optional => "optional",
        TlsPolicy::Disabled => "disabled",
    }
}

fn parse_tls_policy(value: &str) -> Option<TlsPolicy> {
    match value {
        "required" => Some(TlsPolicy::Required),
        "optional" => Some(TlsPolicy::Optional),
        "disabled" => Some(TlsPolicy::Disabled),
        _ => None,
    }
}

fn refresh_error_code(error: &RefreshError) -> &'static str {
    match error {
        RefreshError::NotFound => "not_found",
        RefreshError::StaleRevision => "stale_revision",
        RefreshError::Disabled => "disabled",
        RefreshError::CredentialMissing => "credential_missing",
        RefreshError::CredentialRejected => "credential_authentication_failed",
        RefreshError::Tombstoned => "tombstoned",
        RefreshError::Timeout => "timeout",
        RefreshError::EndpointPolicy => "endpoint_policy",
        RefreshError::BoundedBody => "bounded_body",
        RefreshError::Cancelled => "cancelled",
        RefreshError::Backoff => "backoff",
        RefreshError::Storage => "storage",
        RefreshError::Unknown => "unknown",
    }
}

/// The rotation error a failed declaration write maps to.
fn rotation_declaration_error(error: EggpoolError) -> RotationError {
    match error {
        EggpoolError::DeclarationConflict => RotationError::DeclarationConflict,
        EggpoolError::InvalidDeclaration => RotationError::DeclarationInvalid(
            "the declaration the rotation writes is not valid".to_owned(),
        ),
        _ => RotationError::DeclarationWrite,
    }
}

fn rotation_error_code(error: &RotationError) -> &'static str {
    match error {
        RotationError::NotFound => "not_found",
        RotationError::StaleRevision => "stale_revision",
        RotationError::InvalidState => "invalid_state",
        RotationError::SecretUnavailable => "secret_unavailable",
        RotationError::EndpointPolicy => "endpoint_policy",
        RotationError::ProbeFailed => "probe_failed",
        RotationError::CredentialRejected => "credential_authentication_failed",
        RotationError::Cancelled => "cancelled",
        RotationError::Storage => "storage",
        RotationError::DeclarationInvalid(_) => "declaration_invalid",
        RotationError::DeclarationConflict => "declaration_conflict",
        RotationError::DeclarationWrite => "declaration_write",
    }
}

fn state_key(state: ProviderConnectionState) -> &'static str {
    match state {
        ProviderConnectionState::Active => "active",
        ProviderConnectionState::Disabled => "disabled",
        ProviderConnectionState::CredentialMissing => "credential_missing",
        ProviderConnectionState::ProvisioningRotating => "provisioning_rotating",
        ProviderConnectionState::Tombstoned => "tombstoned",
        ProviderConnectionState::Error => "error",
        ProviderConnectionState::Stale => "stale",
    }
}
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_protocol::provider::{
        ConnectionRotateChange, EggpoolConnectionScope, EggpoolTlsPolicy, SecretInput,
        SecretInputRef,
    };
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use tempfile::tempdir;

    struct MasterKeyGuard {
        previous: [Option<String>; 4],
        _env_lock: std::sync::MutexGuard<'static, ()>,
    }

    impl MasterKeyGuard {
        fn new(value: &str) -> Self {
            let env_lock = crate::auth::test_support::lock_env();
            let names = [
                "CODEGG_MASTER_KEY",
                "CODEGG_ENCRYPTION_KEY",
                "OPENCODE_ENCRYPTION_KEY",
                "CODEGG_MASTER_KEY_FILE",
            ];
            let previous = names.map(|name| {
                let previous = std::env::var(name).ok();
                std::env::remove_var(name);
                previous
            });
            std::env::set_var("CODEGG_MASTER_KEY", value);
            Self {
                previous,
                _env_lock: env_lock,
            }
        }
    }

    impl Drop for MasterKeyGuard {
        fn drop(&mut self) {
            for (name, value) in [
                "CODEGG_MASTER_KEY",
                "CODEGG_ENCRYPTION_KEY",
                "OPENCODE_ENCRYPTION_KEY",
                "CODEGG_MASTER_KEY_FILE",
            ]
            .into_iter()
            .zip(self.previous.iter_mut())
            {
                if let Some(value) = value.take() {
                    std::env::set_var(name, value);
                } else {
                    std::env::remove_var(name);
                }
            }
        }
    }

    /// HTTP requests one successful probe makes: catalog read plus verification completion;
    /// fixtures must serve both or the completion turns into a transport error.
    const PROBE_REQUEST_COUNT: usize = 2;

    /// Idle window a fake endpoint waits for an additional request before giving up;
    /// the first request keeps the long readiness barrier, later ones only need the gap.
    const EXTRA_REQUEST_IDLE: Duration = Duration::from_millis(750);
    /// Reconnection fixtures exercise sequential probes and tolerate concurrent CI load.
    const REPEATED_PROBE_REQUEST_IDLE: Duration = Duration::from_secs(5);

    /// Raw HTTP response for one request head.
    fn http_response(status: u16, body: &str) -> String {
        let reason = if status == 200 { "OK" } else { "ERROR" };
        format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    /// Serve `count` sequential requests through `responder`, which receives the request
    /// line so a fixture can answer catalog and completion differently.
    fn spawn_fake_endpoint<F>(
        label: &str,
        count: usize,
        delay: Duration,
        responder: F,
    ) -> (String, thread::JoinHandle<String>)
    where
        F: Fn(&str) -> String + Send + 'static,
    {
        spawn_fake_endpoint_with_idle(label, count, delay, EXTRA_REQUEST_IDLE, responder)
    }

    fn spawn_fake_endpoint_with_idle<F>(
        label: &str,
        count: usize,
        delay: Duration,
        extra_request_idle: Duration,
        responder: F,
    ) -> (String, thread::JoinHandle<String>)
    where
        F: Fn(&str) -> String + Send + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind fake endpoint");
        listener
            .set_nonblocking(true)
            .expect("configure fake endpoint listener");
        let address = listener.local_addr().expect("fake endpoint address");
        let additional_request_idle = if count > PROBE_REQUEST_COUNT {
            REPEATED_PROBE_REQUEST_IDLE
        } else {
            extra_request_idle
        };
        let join = thread::spawn(move || {
            let mut log = String::new();
            for index in 0..count {
                let deadline = std::time::Instant::now()
                    + if index == 0 {
                        Duration::from_secs(5)
                    } else {
                        additional_request_idle
                    };
                let Ok((mut stream, _)) = accept_until(&listener, deadline) else {
                    break;
                };
                if stream.set_nonblocking(false).is_err() {
                    break;
                }
                // Read the complete request body before closing so POST body writes do not race
                // headers into a TCP reset.
                let request = read_fake_http_request(&mut stream).expect("read fake request");
                if !delay.is_zero() {
                    thread::sleep(delay);
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                let request_line = text.lines().next().unwrap_or_default();
                let _ = stream.write_all(responder(request_line).as_bytes());
                log.push_str(&text);
                log.push('\n');
            }
            log
        });
        let _ = label;
        (format!("http://{address}"), join)
    }

    fn read_fake_http_request(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
        const MAX_REQUEST_BYTES: usize = 1024 * 1024;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut request = Vec::new();
        let mut buffer = [0_u8; 4096];
        let mut body_len = None;
        let mut header_end = None;
        loop {
            if let (Some(header_end), Some(body_len)) = (header_end, body_len) {
                if request.len() >= header_end + 4 + body_len {
                    return Ok(request);
                }
            }
            if request.len() >= MAX_REQUEST_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "fake HTTP request exceeds test bound",
                ));
            }
            let count = stream.read(&mut buffer)?;
            if count == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "fake HTTP request ended before its declared body",
                ));
            }
            request.extend_from_slice(&buffer[..count]);
            if header_end.is_none() {
                if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                    header_end = Some(index);
                    let headers = String::from_utf8_lossy(&request[..index]);
                    body_len = Some(
                        headers
                            .lines()
                            .skip(1)
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0),
                    );
                }
            }
        }
    }

    /// Accept one connection until `deadline`.
    fn accept_until(
        listener: &TcpListener,
        deadline: std::time::Instant,
    ) -> std::io::Result<(std::net::TcpStream, std::net::SocketAddr)> {
        loop {
            match listener.accept() {
                Ok(pair) => return Ok(pair),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "fake endpoint accept timed out",
                        ));
                    }
                    // Sleep rather than spin while fixtures sit out their second-request window.
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Catalog body the fake endpoints serve for `/models`.
    const FAKE_CATALOG_BODY: &str = r#"{"data":[{"id":"eggpool-model","name":"Eggpool Model"}]}"#;

    /// Fake Eggpool endpoint serving `count` requests (a probe is `PROBE_REQUEST_COUNT`).
    /// Returns the address; the join handle yields the full request log.
    fn fake_eggpool_repeating(
        count: usize,
        delay: Duration,
    ) -> (String, thread::JoinHandle<String>) {
        // Replacement performs SQLite assertions between probes, so the fake must outlive that gap.
        spawn_fake_endpoint_with_idle("eggpool", count, delay, Duration::from_secs(5), |_| {
            http_response(200, FAKE_CATALOG_BODY)
        })
    }

    /// Fake endpoint answering 200 plus a one-model catalog for both requests.
    fn fake_eggpool(delay: Duration) -> (String, thread::JoinHandle<String>) {
        fake_eggpool_repeating(PROBE_REQUEST_COUNT, delay)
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

    fn normalize_preset(
        request: &CreateEggpoolConnectionRequest,
    ) -> Result<NormalizedEndpoint, EggpoolError> {
        normalize_endpoint(
            request,
            codegg_providers::setup_catalog::EGGPOOL_PRESET_DEFAULT_PORT,
            "Eggpool",
        )
    }

    fn request(host: &str) -> CreateEggpoolConnectionRequest {
        CreateEggpoolConnectionRequest {
            host: host.into(),
            port: None,
            tls_policy: EggpoolTlsPolicy::Disabled,
            api_key: SecretInput::new("test-key").unwrap(),
            display_name: None,
            scope: EggpoolConnectionScope::Personal {
                owner_id: "local-user".into(),
            },
            operation_id: None,
        }
    }

    fn generic_request(provider_id: &str) -> CreateProviderConnectionRequest {
        CreateProviderConnectionRequest {
            provider_id: provider_id.into(),
            endpoint: None,
            port: None,
            tls_policy: None,
            credential: Some(SecretInput::new("generic-test-key").unwrap()),
            credential_kind: ProviderCredentialKind::ApiKey,
            display_name: None,
            scope: ProviderConnectionScope::Personal {
                owner_id: "local-user".into(),
            },
            operation_id: None,
        }
    }

    const DECLARED_AUTH_ENV_NAME: &str = "CODEGG_DECLARED_AUTH_TEST_KEY";
    const DECLARED_AUTH_ENV_NAMES: [&str; 6] = [
        "CODEGG_MASTER_KEY",
        "CODEGG_ENCRYPTION_KEY",
        "OPENCODE_ENCRYPTION_KEY",
        "CODEGG_MASTER_KEY_FILE",
        "OPENAI_API_KEY",
        DECLARED_AUTH_ENV_NAME,
    ];

    struct DeclaredAuthEnvGuard {
        previous: [Option<String>; 6],
        _env_lock: std::sync::MutexGuard<'static, ()>,
    }

    impl DeclaredAuthEnvGuard {
        fn new(master_key: &str) -> Self {
            let env_lock = crate::auth::test_support::lock_env();
            let previous = DECLARED_AUTH_ENV_NAMES.map(|name| {
                let previous = std::env::var(name).ok();
                std::env::remove_var(name);
                previous
            });
            std::env::set_var("CODEGG_MASTER_KEY", master_key);
            Self {
                previous,
                _env_lock: env_lock,
            }
        }

        fn set_credential(&self, value: &str) {
            std::env::set_var(DECLARED_AUTH_ENV_NAME, value);
        }
    }

    impl Drop for DeclaredAuthEnvGuard {
        fn drop(&mut self) {
            for (name, value) in DECLARED_AUTH_ENV_NAMES
                .into_iter()
                .zip(self.previous.iter_mut())
            {
                if let Some(value) = value.take() {
                    std::env::set_var(name, value);
                } else {
                    std::env::remove_var(name);
                }
            }
        }
    }

    fn declared_auth_declaration(
        auth: ConfigAuthConfig,
        scope: Option<ConnectionScope>,
    ) -> ConnectionDeclaration {
        ConnectionDeclaration {
            provider_kind: Some("openai".to_owned()),
            display_name: Some("declared-openai".to_owned()),
            endpoint: Some("https://api.openai.com/v1".to_owned()),
            tls_policy: Some(ConnectionTlsPolicy::Required),
            scope,
            auth: Some(auth),
            account_id: None,
            enabled: Some(true),
        }
    }

    fn declared_auth_scope() -> ConnectionScope {
        ConnectionScope {
            kind: ConnectionScopeKind::Personal,
            owner: Some(codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID.to_owned()),
            project_id: None,
            deployment_id: None,
        }
    }

    async fn assert_declared_turn_pin(
        pool: &sqlx::SqlitePool,
        credentials: &Arc<codegg_providers::CredentialStore>,
        expected_secret: &str,
    ) {
        let connection_store =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let locators =
            crate::core::session_selection::connection_credential_locators(&connection_store).await;
        let Some((registration_key, locator)) =
            locators.into_iter().find(|(key, _)| key == "openai")
        else {
            panic!("active declaration must produce an OpenAI turn locator");
        };
        assert_eq!(locator.provider_ref, "openai");
        let credential = credentials
            .get_credential(&locator.provider_ref, Some(&locator.account_ref))
            .expect("read exact bound credential")
            .expect("bound credential exists");
        assert!(
            credential.secret == expected_secret,
            "bound credential matches declaration"
        );

        let mut registry = codegg_providers::ProviderRegistry::new();
        codegg_providers::register_builtin_with_config_for_turn(
            &mut registry,
            &codegg_config::schema::Config::default(),
            "openai",
            &registration_key,
            Some(&locator),
            Some(credentials),
        )
        .expect("turn registration resolves the bound credential");
        assert!(registry.get(&registration_key).is_some());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn declared_api_key_value_materializes_and_pins_its_credential() {
        let _env = DeclaredAuthEnvGuard::new("declared-value-master");
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let account_id = "declared-value";
        credentials
            .put(
                "openai",
                Some(account_id),
                codegg_providers::CredentialKind::ApiKey,
                "operator-stored-key",
                None,
                Vec::new(),
            )
            .expect("seed existing account credential");
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credentials.clone()),
        );
        let id = ProviderConnectionId::parse(account_id).expect("connection id");
        let declaration = declared_auth_declaration(
            ConfigAuthConfig::ApiKey {
                env: None,
                value: Some("declared-value-key".to_owned()),
                encrypted_value: None,
            },
            Some(declared_auth_scope()),
        );
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("write declaration");

        provisioner
            .reconcile_once()
            .await
            .expect("reconcile declaration");
        let connection_store =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let connection = connection_store
            .get(&id)
            .await
            .expect("read connection")
            .expect("materialized connection");
        assert_eq!(connection.state, ProviderConnectionState::Active);
        let binding = connection.secret_binding.expect("credential binding");
        assert_eq!(binding.account_ref, account_id);
        assert_declared_turn_pin(&pool, &credentials, "declared-value-key").await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn declared_api_key_env_materializes_when_set() {
        let _env = DeclaredAuthEnvGuard::new("declared-env-set-master");
        _env.set_credential("declared-env-key");
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credentials.clone()),
        );
        let id = ProviderConnectionId::parse("declared-env-set").expect("connection id");
        let declaration = declared_auth_declaration(
            ConfigAuthConfig::ApiKey {
                env: Some(DECLARED_AUTH_ENV_NAME.to_owned()),
                value: None,
                encrypted_value: None,
            },
            Some(declared_auth_scope()),
        );
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("write declaration");

        provisioner
            .reconcile_once()
            .await
            .expect("reconcile declaration");
        let connection_store =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let connection = connection_store
            .get(&id)
            .await
            .expect("read connection")
            .expect("materialized connection");
        assert_eq!(connection.state, ProviderConnectionState::Active);
        assert_declared_turn_pin(&pool, &credentials, "declared-env-key").await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn declared_api_key_env_without_value_is_missing_and_unbound() {
        let _env = DeclaredAuthEnvGuard::new("declared-env-missing-master");
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credentials.clone()),
        );
        let id = ProviderConnectionId::parse("declared-env-missing").expect("connection id");
        let declaration = declared_auth_declaration(
            ConfigAuthConfig::ApiKey {
                env: Some(DECLARED_AUTH_ENV_NAME.to_owned()),
                value: None,
                encrypted_value: None,
            },
            Some(declared_auth_scope()),
        );
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("write declaration");

        provisioner
            .reconcile_once()
            .await
            .expect("reconcile declaration");
        let connection_store =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool);
        let connection = connection_store
            .get(&id)
            .await
            .expect("read connection")
            .expect("materialized connection");
        assert_eq!(connection.state, ProviderConnectionState::CredentialMissing);
        assert!(connection.secret_binding.is_none());
        assert!(credentials
            .find_record("openai", Some(id.as_str()))
            .is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn removing_declared_env_reference_retracts_bound_credential() {
        let _env = DeclaredAuthEnvGuard::new("declared-env-retract-master");
        _env.set_credential("declared-env-retract-key");
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credentials.clone()),
        );
        let id = ProviderConnectionId::parse("declared-env-retract").expect("connection id");
        let mut declaration = declared_auth_declaration(
            ConfigAuthConfig::ApiKey {
                env: Some(DECLARED_AUTH_ENV_NAME.to_owned()),
                value: None,
                encrypted_value: None,
            },
            Some(declared_auth_scope()),
        );
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("write declaration");
        credentials
            .put(
                "openai",
                Some(id.as_str()),
                codegg_providers::CredentialKind::ApiKey,
                "declared-env-retract-key",
                None,
                Vec::new(),
            )
            .expect("seed previously imported account");
        let connection_store =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let endpoint = Endpoint::new("https://api.openai.com/v1", TlsPolicy::Required)
            .expect("valid endpoint");
        let binding = SecretBindingLocator::new(
            SecretRef::parse(id.as_str()).expect("secret ref"),
            "openai",
            id.as_str(),
        )
        .expect("secret binding");
        connection_store
            .materialize_declaration(
                &id,
                NewProviderConnection {
                    provider_kind: ProviderKind::OpenAi,
                    display_name: "declared-openai".to_owned(),
                    endpoint,
                    tls_policy: TlsPolicy::Required,
                    scope: ProviderScope::personal(
                        PrincipalId::parse(codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID)
                            .expect("local owner id"),
                    ),
                    secret_binding: Some(binding),
                },
                ProviderConnectionState::Active,
            )
            .await
            .expect("seed config-materialized connection");

        provisioner
            .reconcile_once()
            .await
            .expect("resolve env declaration");
        declaration.auth = Some(ConfigAuthConfig::ApiKey {
            env: None,
            value: None,
            encrypted_value: None,
        });
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("remove env reference");
        provisioner
            .reconcile_once()
            .await
            .expect("retract unresolved credential");

        assert!(
            credentials
                .find_record("openai", Some(id.as_str()))
                .is_none(),
            "credential store entry is retracted"
        );
        let connection = connection_store
            .get(&id)
            .await
            .expect("read connection")
            .expect("materialized connection");
        assert_eq!(connection.state, ProviderConnectionState::CredentialMissing);
        assert!(connection.secret_binding.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn global_declaration_without_scope_materializes_with_local_owner() {
        let _env = DeclaredAuthEnvGuard::new("declared-scope-master");
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            ProviderConnectionProvisioner::with_credential_store(pool.clone(), Some(credentials));
        let id = ProviderConnectionId::parse("declared-no-scope").expect("connection id");
        let declaration = ConnectionDeclaration {
            provider_kind: Some("openai".to_owned()),
            endpoint: Some("https://api.openai.com/v1".to_owned()),
            ..ConnectionDeclaration::default()
        };
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("write declaration");

        provisioner
            .reconcile_once()
            .await
            .expect("reconcile declaration");
        let connection_store =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool);
        let connection = connection_store
            .get(&id)
            .await
            .expect("read connection")
            .expect("materialized connection");
        assert!(matches!(
            connection.scope,
            ProviderScope::Personal { owner }
                if owner.as_str() == codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID
        ));
        assert_eq!(connection.state, ProviderConnectionState::CredentialMissing);
        assert!(connection.secret_binding.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unchanged_declared_credential_reconcile_does_not_write_store() {
        let _env = DeclaredAuthEnvGuard::new("declared-idempotent-master");
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credentials.clone()),
        );
        let id = ProviderConnectionId::parse("declared-idempotent").expect("connection id");
        let declaration = declared_auth_declaration(
            ConfigAuthConfig::ApiKey {
                env: None,
                value: Some("declared-idempotent-key".to_owned()),
                encrypted_value: None,
            },
            Some(declared_auth_scope()),
        );
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("write declaration");
        provisioner
            .reconcile_once()
            .await
            .expect("initial reconcile");
        let first = credentials
            .find_record("openai", Some(id.as_str()))
            .expect("first reconcile imports credential");
        let connection_store =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let revision = connection_store
            .get(&id)
            .await
            .expect("read connection")
            .expect("materialized connection")
            .revision;

        provisioner
            .reconcile_once()
            .await
            .expect("unchanged reconcile");
        let second = credentials
            .find_record("openai", Some(id.as_str()))
            .expect("credential remains stored");
        let second_revision = connection_store
            .get(&id)
            .await
            .expect("read connection")
            .expect("materialized connection")
            .revision;
        assert!(
            first.encrypted_secret == second.encrypted_secret
                && first.updated_at == second.updated_at,
            "unchanged reconcile does not rewrite credential record"
        );
        assert_eq!(revision, second_revision);
    }

    /// A row the configuration file never described (no `config:materialized` event).
    async fn legacy_connection_row(pool: &sqlx::SqlitePool) -> ProviderConnection {
        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        store
            .create(NewProviderConnection {
                provider_kind: ProviderKind::OpenAiCompatible,
                display_name: "legacy-connection".to_owned(),
                endpoint: Endpoint::new("https://legacy.example/v1", TlsPolicy::Required)
                    .expect("legacy endpoint"),
                tls_policy: TlsPolicy::Required,
                scope: ProviderScope::personal(
                    PrincipalId::parse(codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID)
                        .expect("owner id"),
                ),
                secret_binding: Some(
                    SecretBindingLocator::new(
                        SecretRef::parse("legacy-secret").expect("secret ref"),
                        "custom".to_owned(),
                        "legacy-account".to_owned(),
                    )
                    .expect("secret binding"),
                ),
            })
            .await
            .expect("seed legacy connection row")
    }

    async fn import_fixture(
        pool: &sqlx::SqlitePool,
    ) -> (
        ProviderConnectionProvisioner,
        Arc<codegg_providers::CredentialStore>,
        ProviderConnection,
    ) {
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        credentials
            .put(
                "custom",
                Some("legacy-account"),
                codegg_providers::CredentialKind::ApiKey,
                "legacy-key",
                None,
                Vec::new(),
            )
            .expect("seed credential");
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credentials.clone()),
        );
        let row = legacy_connection_row(pool).await;
        (provisioner, credentials, row)
    }

    fn import_receipt_path(provisioner: &ProviderConnectionProvisioner) -> PathBuf {
        provisioner
            .declaration_config_path
            .as_deref()
            .and_then(Path::parent)
            .expect("configuration directory")
            .join("connection-import.json")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_import_writes_one_declaration_per_unrecorded_row() {
        let _env = DeclaredAuthEnvGuard::new("import-master");
        let pool = migrated_pool().await;
        let (provisioner, _credentials, row) = import_fixture(&pool).await;

        let report = provisioner
            .import_declarations(false)
            .await
            .expect("import declarations");

        assert_eq!(
            report.declarations_written,
            vec![row.id.as_str().to_owned()]
        );
        assert!(report.adopted.is_empty(), "nothing was adopted");
        assert!(report.skipped.is_empty(), "nothing was skipped");
        assert!(!report.dry_run);

        let declarations = read_global_declarations(provisioner.declaration_config_path.as_deref())
            .expect("read declarations");
        let declaration = declarations
            .get(row.id.as_str())
            .expect("the imported declaration is in the file");
        assert_eq!(declaration.provider_kind.as_deref(), Some("custom"));
        assert_eq!(
            declaration.display_name.as_deref(),
            Some("legacy-connection")
        );
        assert_eq!(
            declaration.endpoint.as_deref(),
            Some("https://legacy.example/v1")
        );
        assert_eq!(declaration.tls_policy, Some(ConnectionTlsPolicy::Required));
        assert_eq!(declaration.enabled, Some(true));

        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        assert!(
            store
                .is_config_materialized(&row.id)
                .await
                .expect("ownership marker"),
            "the imported row is owned by the file"
        );

        let receipt = std::fs::read_to_string(import_receipt_path(&provisioner))
            .expect("read import receipt");
        assert!(
            receipt.contains(row.id.as_str()),
            "the receipt names the id"
        );
        assert!(
            receipt.contains(&report.run_id),
            "the receipt names the run"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_second_import_takes_nothing_and_leaves_the_file_alone() {
        let _env = DeclaredAuthEnvGuard::new("import-idempotent-master");
        let pool = migrated_pool().await;
        let (provisioner, _credentials, _row) = import_fixture(&pool).await;
        provisioner
            .import_declarations(false)
            .await
            .expect("first import");
        let file = std::fs::read_to_string(
            provisioner
                .declaration_config_path
                .as_deref()
                .expect("configuration path"),
        )
        .expect("read configuration file");

        let second = provisioner
            .import_declarations(false)
            .await
            .expect("second import");

        assert!(
            second.declarations_written.is_empty(),
            "nothing was written"
        );
        assert!(second.adopted.is_empty(), "nothing was adopted");
        assert!(second.skipped.is_empty(), "nothing was skipped");
        let after = std::fs::read_to_string(
            provisioner
                .declaration_config_path
                .as_deref()
                .expect("configuration path"),
        )
        .expect("read configuration file");
        assert_eq!(file, after, "a second import does not rewrite the file");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_import_adopts_a_row_the_file_already_declares() {
        let _env = DeclaredAuthEnvGuard::new("import-adopt-master");
        let pool = migrated_pool().await;
        let (provisioner, _credentials, row) = import_fixture(&pool).await;
        let hand_written = ConnectionDeclaration {
            provider_kind: Some("custom".to_owned()),
            display_name: Some("hand-written".to_owned()),
            endpoint: Some("https://legacy.example/v1".to_owned()),
            tls_policy: Some(ConnectionTlsPolicy::Required),
            scope: Some(declared_auth_scope()),
            auth: Some(ConfigAuthConfig::Stored {
                account_id: Some("legacy-account".to_owned()),
            }),
            account_id: Some("legacy-account".to_owned()),
            enabled: Some(true),
        };
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &row.id,
            &hand_written,
        )
        .expect("write declaration");

        let report = provisioner
            .import_declarations(false)
            .await
            .expect("import declarations");

        assert!(
            report.declarations_written.is_empty(),
            "the declaration in the file is not rewritten"
        );
        assert_eq!(report.adopted, vec![row.id.as_str().to_owned()]);
        let declarations = read_global_declarations(provisioner.declaration_config_path.as_deref())
            .expect("read declarations");
        assert_eq!(
            declarations
                .get(row.id.as_str())
                .expect("the declaration is still in the file")
                .display_name
                .as_deref(),
            Some("hand-written"),
            "the file stays authoritative for the declaration"
        );
        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        assert!(
            store
                .is_config_materialized(&row.id)
                .await
                .expect("ownership marker"),
            "the adopted row is owned by the file"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_dry_run_import_writes_nothing() {
        let _env = DeclaredAuthEnvGuard::new("import-dry-run-master");
        let pool = migrated_pool().await;
        let (provisioner, _credentials, row) = import_fixture(&pool).await;

        let report = provisioner
            .import_declarations(true)
            .await
            .expect("dry-run import");

        assert!(report.dry_run);
        assert_eq!(
            report.declarations_written,
            vec![row.id.as_str().to_owned()]
        );
        assert!(
            !provisioner
                .declaration_config_path
                .as_deref()
                .expect("configuration path")
                .exists(),
            "a dry run writes no configuration file"
        );
        assert!(
            !import_receipt_path(&provisioner).exists(),
            "a dry run writes no receipt"
        );
        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        assert!(
            !store
                .is_config_materialized(&row.id)
                .await
                .expect("ownership marker"),
            "a dry run records no ownership"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_imported_declaration_projects_onto_the_row_it_describes() {
        let _env = DeclaredAuthEnvGuard::new("import-projection-master");
        let pool = migrated_pool().await;
        let (provisioner, _credentials, row) = import_fixture(&pool).await;
        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let before = store
            .get(&row.id)
            .await
            .expect("read connection")
            .expect("legacy row");

        provisioner
            .import_declarations(false)
            .await
            .expect("import declarations");
        provisioner
            .reconcile_once()
            .await
            .expect("reconcile the imported declaration");

        let after = store
            .get(&row.id)
            .await
            .expect("read connection")
            .expect("projected row");
        assert_eq!(
            before.revision, after.revision,
            "the projection of the row's own declaration does not move the revision"
        );
        assert_eq!(
            before.secret_binding, after.secret_binding,
            "the row keeps its own secret reference"
        );
        assert_eq!(after.state, ProviderConnectionState::Active);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn declared_api_key_encrypted_value_materializes_credential() {
        let master_key = "declared-encrypted-master";
        let _env = DeclaredAuthEnvGuard::new(master_key);
        let secret = "declared-encrypted-key";
        let encrypted = codegg_providers::crypto::encrypt_to_string(secret, master_key)
            .expect("encrypt test credential");
        let directory = tempdir().expect("credential tempdir");
        let credentials = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credentials.clone()),
        );
        let id = ProviderConnectionId::parse("declared-encrypted").expect("connection id");
        let declaration = declared_auth_declaration(
            ConfigAuthConfig::ApiKey {
                env: None,
                value: None,
                encrypted_value: Some(encrypted),
            },
            Some(declared_auth_scope()),
        );
        write_global_declaration(
            provisioner.declaration_config_path.as_deref(),
            &id,
            &declaration,
        )
        .expect("write declaration");

        provisioner
            .reconcile_once()
            .await
            .expect("reconcile declaration");
        assert_declared_turn_pin(&pool, &credentials, secret).await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn stored_declaration_round_trips_account_without_plaintext_key() {
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(pool, None);
        let request = generic_request("openai");
        let spec = normalize_generic(&request, None).expect("normalize provider request");
        let id = ProviderConnectionId::new();
        let declaration = declaration_for_spec(&spec, "account-test");
        let path = provisioner
            .declaration_config_path
            .as_deref()
            .expect("tests use an isolated global config path");

        write_global_declaration(Some(path), &id, &declaration).expect("write declaration");
        let contents = std::fs::read_to_string(path).expect("read isolated declaration file");
        assert!(contents.contains("account-test"));
        assert!(!contents.contains("generic-test-key"));
        assert_eq!(
            read_global_declarations(Some(path))
                .expect("read declaration")
                .get(id.as_str()),
            Some(&declaration)
        );

        let (materialized, state) =
            declaration_input(&id, &declaration, None).expect("convert declaration");
        assert_eq!(materialized.scope, spec.scope);
        assert_eq!(state, ProviderConnectionState::CredentialMissing);
        assert!(materialized.secret_binding.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn reconciliation_adopts_hand_edits_and_keeps_blocked_removal_pending() {
        let pool = migrated_pool().await;
        let provisioner = ProviderConnectionProvisioner::with_credential_store(pool.clone(), None);
        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let request = generic_request("openai");
        let spec = normalize_generic(&request, None).expect("normalize provider request");
        let id = ProviderConnectionId::new();
        let mut declaration = declaration_for_spec(&spec, "hand-edit-account");
        let path = provisioner
            .declaration_config_path
            .as_deref()
            .expect("tests use an isolated global config path");

        write_global_declaration(Some(path), &id, &declaration).expect("seed declaration");
        provisioner
            .reconcile_once()
            .await
            .expect("initial materialization");
        let first = store
            .get(&id)
            .await
            .unwrap()
            .expect("materialized connection");
        assert_eq!(first.revision, 1);
        assert_eq!(first.state, ProviderConnectionState::CredentialMissing);

        declaration.display_name = Some("Hand-edited-name".to_owned());
        write_global_declaration(Some(path), &id, &declaration).expect("edit declaration");
        provisioner.reconcile_once().await.expect("adopt hand edit");
        let edited = store.get(&id).await.unwrap().expect("edited connection");
        assert_eq!(edited.id, id);
        assert_eq!(edited.revision, 2);
        assert_eq!(edited.display_name, "Hand-edited-name");

        store
            .add_reference(
                &id,
                codegg_core::provider_connections::ProviderConnectionReferenceKind::ProvisioningOperation,
                "blocked-removal",
            )
            .await
            .unwrap();
        remove_global_declaration(Some(path), &id).expect("remove declaration");
        provisioner
            .reconcile_once()
            .await
            .expect("pending removal reconciliation");
        let tombstone = store.get(&id).await.unwrap().expect("blocked row remains");
        assert_eq!(tombstone.state, ProviderConnectionState::Tombstoned);
        let journal: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM provider_connection_audit_events WHERE connection_id = ?",
        )
        .bind(id.as_str())
        .fetch_all(&pool)
        .await
        .expect("the pending removal's journal");
        assert!(
            journal.contains(&"transition:tombstoned".to_owned()),
            "a pending removal must be reconstructible from the journal alone: {journal:?}"
        );

        store
            .remove_reference(
                &id,
                codegg_core::provider_connections::ProviderConnectionReferenceKind::ProvisioningOperation,
                "blocked-removal",
            )
            .await
            .unwrap();
        provisioner
            .reconcile_once()
            .await
            .expect("finish pending removal");
        assert!(store.get(&id).await.unwrap().is_none());
    }

    /// Fake endpoint with configurable status/body, serving `PROBE_REQUEST_COUNT`.
    fn fake_status_server(
        status: u16,
        body: String,
        delay: Duration,
    ) -> (String, thread::JoinHandle<String>) {
        spawn_fake_endpoint("status", PROBE_REQUEST_COUNT, delay, move |_| {
            http_response(status, &body)
        })
    }

    /// A catalog endpoint that serves 200 to any key while completions reject it — the
    /// real OpenCode Go shape, showing a catalog 2xx is not credential evidence.
    fn fake_catalog_ok_completion_forbidden(
        catalog_body: String,
    ) -> (String, thread::JoinHandle<String>) {
        spawn_fake_endpoint(
            "catalog-ok-completion-forbidden",
            PROBE_REQUEST_COUNT,
            Duration::ZERO,
            move |request_line| {
                if request_line.ends_with("/models HTTP/1.1") {
                    http_response(200, &catalog_body)
                } else {
                    http_response(
                        403,
                        r#"{"error":"An active OpenCode Go subscription is required"}"#,
                    )
                }
            },
        )
    }

    fn closed_port_url() -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind closed-port probe");
        let address = listener.local_addr().expect("closed-port address");
        drop(listener);
        format!("http://{address}")
    }

    fn oversized_catalog_body() -> String {
        let mut body = String::from(r#"{"data":["#);
        for index in 0..300 {
            if index > 0 {
                body.push(',');
            }
            body.push_str(&format!(r#"{{"id":"oversized-model-{index:03}"}}"#));
        }
        body.push_str("]}");
        body
    }

    async fn storage_rows_contain(pool: &sqlx::SqlitePool, needle: &str) -> bool {
        let tables = [
            "provider_connections",
            "provider_provisioning",
            "provider_connection_health",
            "provider_connection_models",
        ];
        for table in tables {
            let count: i64 = sqlx::query_scalar(&format!(
                "SELECT COUNT(*) FROM {table} WHERE {}",
                match table {
                    "provider_connections" => {
                        "id LIKE '%' || ? || '%' OR display_name LIKE '%' || ? || '%' OR endpoint LIKE '%' || ? || '%'"
                    }
                    "provider_provisioning" => {
                        "operation_id LIKE '%' || ? || '%' OR display_name LIKE '%' || ? || '%' OR endpoint LIKE '%' || ? || '%'"
                    }
                    "provider_connection_health" => {
                        "connection_id LIKE '%' || ? || '%' OR status LIKE '%' || ? || '%' OR reason_code LIKE '%' || ? || '%'"
                    }
                    _ => {
                        "connection_id LIKE '%' || ? || '%' OR model_id LIKE '%' || ? || '%' OR model_name LIKE '%' || ? || '%'"
                    }
                }
            ))
            .bind(needle)
            .bind(needle)
            .bind(needle)
            .fetch_one(pool)
            .await
            .expect("secret scan");
            if count > 0 {
                return true;
            }
        }
        false
    }

    #[test]
    fn omitted_port_uses_eggpool_default_and_v1_path() {
        let spec = normalize_preset(&request("127.0.0.1")).unwrap();
        assert_eq!(spec.endpoint.as_str(), "http://127.0.0.1:11300/v1");
    }

    #[test]
    fn conflicting_ports_are_rejected() {
        let mut req = request("http://127.0.0.1:9000");
        req.port = Some(9001);
        assert!(matches!(
            normalize_preset(&req),
            Err(EggpoolError::InvalidEndpoint(_))
        ));
    }

    #[test]
    fn tls_and_explicit_port_matrix_is_deterministic() {
        let mut req = request("https://eggpool.example:9443/v1/");
        req.port = Some(9443);
        req.tls_policy = EggpoolTlsPolicy::Required;
        assert_eq!(
            normalize_preset(&req).unwrap().endpoint.as_str(),
            "https://eggpool.example:9443/v1"
        );

        let mut optional = request("eggpool.example");
        optional.tls_policy = EggpoolTlsPolicy::Optional;
        assert_eq!(
            normalize_preset(&optional).unwrap().endpoint.as_str(),
            "https://eggpool.example:11300/v1"
        );

        let mut required_http = request("http://eggpool.example");
        required_http.tls_policy = EggpoolTlsPolicy::Required;
        assert!(matches!(
            normalize_preset(&required_http),
            Err(EggpoolError::InvalidEndpoint(_))
        ));

        let disabled_https = request("https://eggpool.example");
        assert!(matches!(
            normalize_preset(&disabled_https),
            Err(EggpoolError::InvalidEndpoint(_))
        ));
    }

    #[test]
    fn endpoint_rejects_encoded_traversal_and_secret_material() {
        for host in [
            "https://eggpool.example/%2e%2e/private",
            "https://user:secret@eggpool.example",
            "https://eggpool.example?api_key=secret",
            "https://eggpool.example/#secret",
        ] {
            assert!(matches!(
                normalize_preset(&request(host)),
                Err(EggpoolError::InvalidEndpoint(_))
            ));
        }
    }

    #[test]
    fn probe_reason_mapping_is_bounded_and_stable() {
        let cases = [
            (
                codegg_providers::EggpoolProbeReasonCode::Auth,
                ProbeReason::AuthenticationFailed,
                "authentication_failed",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Unreachable,
                ProbeReason::Unreachable,
                "endpoint_unreachable",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Timeout,
                ProbeReason::Timeout,
                "probe_timeout",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Tls,
                ProbeReason::TlsFailed,
                "tls_failed",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Redirect,
                ProbeReason::RedirectDisallowed,
                "redirect_disallowed",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::InvalidJson,
                ProbeReason::InvalidJson,
                "invalid_json",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Unsupported,
                ProbeReason::UnsupportedApi,
                "unsupported_api",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Empty,
                ProbeReason::EmptyCatalog,
                "empty_catalog",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Oversized,
                ProbeReason::CatalogOversized,
                "catalog_oversized",
            ),
            (
                codegg_providers::EggpoolProbeReasonCode::Cancelled,
                ProbeReason::Cancelled,
                "cancelled",
            ),
        ];
        for (provider_reason, expected, code) in cases {
            let mapped = map_probe_reason(provider_reason);
            assert_eq!(mapped, expected);
            assert_eq!(mapped.code(), code);
        }
    }

    #[test]
    fn secret_input_debug_is_redacted() {
        let input = SecretInput::new("test-key").unwrap();
        assert!(!format!("{input:?}").contains("test-key"));
        assert!(!serde_json::to_string(&input).unwrap().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn successful_provision_persists_redacted_connection_and_catalog() {
        let _master = MasterKeyGuard::new("eggpool-workflow-test-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        // Two probes (initial connect and replacement), each catalog + verification completion.
        let (host, server) = fake_eggpool_repeating(2 * PROBE_REQUEST_COUNT, Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let mut create_request = request(&host);
        create_request.operation_id = Some("prov-success".to_string());
        let result = provisioner
            .create(create_request)
            .await
            .expect("provision succeeds");

        assert_eq!(result.connection.endpoint, format!("{host}/v1"));
        assert_eq!(result.models.len(), 1);
        assert_eq!(result.connection.model_count, 1);
        assert_eq!(credential_store.list().len(), 1);
        assert_ne!(credential_store.list()[0].encrypted_secret, "test-key");

        let active: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_connections WHERE state = 'active'")
                .fetch_one(&pool)
                .await
                .expect("active count");
        let models: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM provider_connection_models")
            .fetch_one(&pool)
            .await
            .expect("model count");
        assert_eq!(active, 1);
        assert_eq!(models, 1);

        // Re-adding the same name replaces the connection: `/connect` is how a credential rotates.
        let first_id = result.connection.id.clone();
        let replacement = match provisioner.create(request(&host)).await {
            Ok(replacement) => replacement,
            Err(error) => {
                let requests = server
                    .join()
                    .expect("fake server joins after replacement error");
                panic!(
                    "an equivalent connection must replace, not conflict: {error}; served requests:\n{requests}"
                );
            }
        };
        assert_ne!(
            replacement.connection.id, first_id,
            "replacement must publish a new connection id"
        );
        let active: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_connections WHERE state = 'active'")
                .fetch_one(&pool)
                .await
                .expect("active count");
        assert_eq!(active, 1, "replacement must leave exactly one active row");
        let superseded_state: String =
            sqlx::query_scalar("SELECT state FROM provider_connections WHERE id = ?")
                .bind(&first_id)
                .fetch_one(&pool)
                .await
                .expect("superseded state");
        // The legacy `state` column admits active/disabled/credential_missing; the tombstone
        // lives in provider_connection_lifecycle.
        assert_eq!(
            superseded_state, "disabled",
            "the replaced connection must leave the active set"
        );
        let lifecycle_state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM provider_connection_lifecycle WHERE connection_id = ?",
        )
        .bind(&first_id)
        .fetch_optional(&pool)
        .await
        .expect("lifecycle state");
        assert_eq!(
            lifecycle_state.as_deref(),
            Some("tombstoned"),
            "the replaced connection must be tombstoned in the authoritative lifecycle table"
        );

        let raw_requests = server.join().expect("fake server joins");
        let served = raw_requests
            .lines()
            .filter(|line| line.starts_with("GET ") || line.starts_with("POST "))
            .count();
        assert_eq!(
            served,
            2 * PROBE_REQUEST_COUNT,
            "both probes must have been served, catalog plus verification each"
        );
        assert!(raw_requests.contains("/v1/models"));
        assert!(raw_requests.contains("authorization: Bearer test-key"));
        assert!(
            raw_requests.contains("/v1/chat/completions"),
            "a credential verdict must come from a real completion, not the catalog"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn committed_provisioning_row_does_not_block_reconnecting_same_provider() {
        // `provider_provisioning.idempotency_key` is permanently UNIQUE; a committed journal
        // row must not block a new attempt (active-connection check owns duplicates).
        let _master = MasterKeyGuard::new("eggpool-readd-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));

        let (host_a, server_a) = fake_eggpool(Duration::ZERO);
        let mut first = request(&host_a);
        first.operation_id = Some("prov-readd-1".to_string());
        provisioner
            .create(first)
            .await
            .expect("first connect succeeds");
        server_a.join().expect("first fake server joins");

        let committed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_provisioning WHERE state = 'committed'",
        )
        .fetch_one(&pool)
        .await
        .expect("committed count");
        assert_eq!(
            committed, 1,
            "first connect must leave a committed journal row"
        );

        // Remove and reconnect to the same endpoint: a stale committed journal row must not
        // reject the attempt (probe failure is acceptable, pre-flight Conflict is not).
        sqlx::query("DELETE FROM provider_connections")
            .execute(&pool)
            .await
            .expect("remove prior connection");
        let mut second = request(&host_a);
        second.operation_id = Some("prov-readd-2".to_string());
        let outcome = provisioner.create(second).await;
        assert!(
            !matches!(outcome, Err(EggpoolError::Conflict)),
            "reconnecting the same provider endpoint must not be rejected as a \
             conflict; got {outcome:?}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn connection_replacement_repoints_only_sessions_pinned_to_the_retired_id() {
        let _master = MasterKeyGuard::new("eggpool-session-repoint-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let catalog_reads = std::sync::atomic::AtomicUsize::new(0);
        let (host, server) = spawn_fake_endpoint(
            "eggpool-session-repoint",
            PROBE_REQUEST_COUNT * 3,
            Duration::ZERO,
            move |request_line| {
                let body = if request_line.starts_with("GET ")
                    && catalog_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2
                {
                    r#"{"data":[{"id":"eggpool-model-next","name":"Next model"}]}"#
                } else {
                    FAKE_CATALOG_BODY
                };
                http_response(200, body)
            },
        );

        let mut first_request = request(&host);
        first_request.display_name = Some("work".to_owned());
        first_request.operation_id = Some("session-repoint-first".to_owned());
        let first = provisioner
            .create(first_request)
            .await
            .expect("first connection provisions");
        let mut sibling_request = request(&host);
        sibling_request.display_name = Some("other".to_owned());
        sibling_request.operation_id = Some("session-repoint-sibling".to_owned());
        let sibling = provisioner
            .create(sibling_request)
            .await
            .expect("same-kind sibling provisions");

        sqlx::query(
            "INSERT INTO project (id, worktree, time_created, time_updated, sandboxes) VALUES ('eggpool-session-project', '/eggpool-session-project', 0, 0, '[]')",
        )
        .execute(&pool)
        .await
        .expect("project fixture");
        for (session_id, connection_id, revision, catalog_revision) in [
            (
                "session-retired-a",
                Some(first.connection.id.as_str()),
                Some(7_i64),
                Some(first.catalog_revision.as_str()),
            ),
            (
                "session-retired-b",
                Some(first.connection.id.as_str()),
                Some(8_i64),
                Some(first.catalog_revision.as_str()),
            ),
            (
                "session-sibling",
                Some(sibling.connection.id.as_str()),
                Some(9_i64),
                Some("sibling-catalog"),
            ),
            ("session-unpinned", None, None, None),
        ] {
            sqlx::query(
                "INSERT INTO session (id, project_id, slug, directory, title, version, time_created, time_updated, provider_connection_id, provider_connection_revision, model_catalog_revision) VALUES (?, 'eggpool-session-project', ?, '/', 'test', '1', 0, 0, ?, ?, ?)",
            )
            .bind(session_id)
            .bind(session_id)
            .bind(connection_id)
            .bind(revision)
            .bind(catalog_revision)
            .execute(&pool)
            .await
            .expect("session fixture");
        }

        let mut replacement_request = request(&host);
        replacement_request.display_name = Some("work".to_owned());
        replacement_request.operation_id = Some("session-repoint-replacement".to_owned());
        let replacement = provisioner
            .create(replacement_request)
            .await
            .expect("replacement provisions");
        server.join().expect("fake server joins");

        assert_ne!(first.catalog_revision, replacement.catalog_revision);
        // id, pinned connection, its revision, the catalog the pin was made against.
        type SessionPinRow = (String, Option<String>, Option<i64>, Option<String>);
        let sessions: Vec<SessionPinRow> = sqlx::query_as(
            "SELECT id, provider_connection_id, provider_connection_revision, model_catalog_revision FROM session ORDER BY id",
        )
            .fetch_all(&pool)
            .await
            .expect("sessions after replacement");
        assert_eq!(
            sessions,
            vec![
                (
                    "session-retired-a".to_owned(),
                    Some(replacement.connection.id.clone()),
                    Some(1),
                    Some(replacement.catalog_revision.clone()),
                ),
                (
                    "session-retired-b".to_owned(),
                    Some(replacement.connection.id.clone()),
                    Some(1),
                    Some(replacement.catalog_revision.clone()),
                ),
                (
                    "session-sibling".to_owned(),
                    Some(sibling.connection.id),
                    Some(9),
                    Some("sibling-catalog".to_owned()),
                ),
                ("session-unpinned".to_owned(), None, None, None),
            ],
            "only pins on the retired connection move, and they take the new revision and catalog"
        );
    }

    #[test]
    fn unsafe_explicit_display_name_is_refused_with_the_allowed_character_set() {
        let error = display_name_for(Some("unsafe name"), "default")
            .expect_err("an explicit unaddressable name must be rejected");
        match error {
            EggpoolError::InvalidEndpoint(message) => assert!(
                message.contains("letters, digits, '.', '_' or '-'"),
                "the refusal names the permitted set: {message}"
            ),
            other => panic!("unexpected error for unsafe display name: {other:?}"),
        }
    }

    #[test]
    fn safe_explicit_display_name_is_accepted() {
        assert_eq!(
            display_name_for(Some("a.b_c-1"), "unused-default").expect("safe name"),
            "a.b_c-1"
        );
    }

    #[test]
    fn default_display_name_is_sanitized_and_always_usable() {
        let sanitized = display_name_for(None, "Provider name/legacy").expect("default name");
        assert_eq!(sanitized, "Provider-name-legacy");
        assert!(codegg_core::session::qualified_model::is_grammar_safe_name(
            &sanitized
        ));

        let empty = display_name_for(None, "").expect("empty defaults use a fallback");
        assert_eq!(empty, "connection");
        assert!(codegg_core::session::qualified_model::is_grammar_safe_name(
            &empty
        ));

        let long_default = "x".repeat(201);
        let bounded = display_name_for(None, &long_default).expect("long defaults are bounded");
        assert_eq!(bounded.len(), 200);
        assert!(codegg_core::session::qualified_model::is_grammar_safe_name(
            &bounded
        ));
    }

    /// The display name is the connection's identity within its provider; a second name is a second connection.
    #[tokio::test(flavor = "current_thread")]
    async fn a_second_name_adds_a_connection_beside_the_first() {
        let _master = MasterKeyGuard::new("eggpool-two-names-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let (host, server) = fake_eggpool_repeating(PROBE_REQUEST_COUNT * 2, Duration::ZERO);

        let mut personal = request(&host);
        personal.display_name = Some("personal".to_string());
        personal.operation_id = Some("prov-two-names-1".to_string());
        let first = provisioner
            .create(personal)
            .await
            .expect("the first name provisions");

        let mut work = request(&host);
        work.display_name = Some("work".to_string());
        work.operation_id = Some("prov-two-names-2".to_string());
        let second = provisioner
            .create(work)
            .await
            .expect("a second name provisions beside the first");
        server.join().expect("fake server joins");

        let active: Vec<String> = sqlx::query_scalar(
            "SELECT display_name FROM provider_connections WHERE state = 'active' ORDER BY display_name",
        )
        .fetch_all(&pool)
        .await
        .expect("active names");
        assert_eq!(
            active,
            vec!["personal".to_string(), "work".to_string()],
            "each name keeps its own live connection"
        );
        let journal: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_provisioning WHERE state = 'committed'",
        )
        .fetch_one(&pool)
        .await
        .expect("journal rows");
        assert_eq!(
            journal, 2,
            "the second name must not retire the first connection's provisioning record"
        );

        // Removing one same-kind connection leaves its sibling and credential intact.
        let first_id = ProviderConnectionId::parse(&first.connection.id).unwrap();
        let outcome = provisioner
            .delete(&first_id, first.connection.revision)
            .await
            .expect("the first connection removes");
        assert!(
            matches!(
                outcome,
                codegg_core::provider_connections::PurgeOutcome::Purged
            ),
            "an unreferenced connection purges cleanly"
        );
        let remaining: Vec<String> = sqlx::query_scalar(
            "SELECT display_name FROM provider_connections WHERE state = 'active' ORDER BY display_name",
        )
        .fetch_all(&pool)
        .await
        .expect("remaining active names");
        assert_eq!(remaining, vec!["work".to_string()]);
        assert_eq!(
            credential_store.list().len(),
            1,
            "only the removed sibling's credential is dropped"
        );
        let survivor: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connections WHERE id = ? AND display_name = 'work' AND state = 'active'",
        )
        .bind(&second.connection.id)
        .fetch_one(&pool)
        .await
        .expect("the sibling row");
        assert_eq!(survivor, 1, "the sibling keeps its own identity");
    }

    /// Reusing a name rotates that connection rather than adding one.
    #[tokio::test(flavor = "current_thread")]
    async fn reusing_a_name_replaces_that_connection() {
        let _master = MasterKeyGuard::new("eggpool-reuse-name-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let (host, server) = fake_eggpool_repeating(PROBE_REQUEST_COUNT * 2, Duration::ZERO);

        for (index, operation) in ["prov-reuse-name-1", "prov-reuse-name-2"]
            .iter()
            .enumerate()
        {
            let mut reused = request(&host);
            reused.display_name = Some("work".to_string());
            reused.operation_id = Some((*operation).to_string());
            provisioner.create(reused).await.unwrap_or_else(|error| {
                panic!("attempt {index} with the same name must succeed: {error:?}")
            });
        }
        server.join().expect("fake server joins");

        let states: Vec<String> = sqlx::query_scalar(
            "SELECT state FROM provider_connections WHERE display_name = 'work' ORDER BY state",
        )
        .fetch_all(&pool)
        .await
        .expect("states");
        assert_eq!(
            states,
            vec!["active".to_string(), "disabled".to_string()],
            "the same name replaces the connection it names"
        );
    }

    /// The journal is the audit trail: `replace:superseded` for rotation, `transition:tombstoned`
    /// for removal; reconcile reconstructs pending removals from those actions.
    #[tokio::test(flavor = "current_thread")]
    async fn the_journal_keeps_a_rotated_row_out_of_the_removal_set() {
        let _master = MasterKeyGuard::new("eggpool-journal-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let (host, server) = fake_eggpool_repeating(PROBE_REQUEST_COUNT * 2, Duration::ZERO);

        let mut first = request(&host);
        first.display_name = Some("work".to_string());
        first.operation_id = Some("prov-journal-1".to_owned());
        let created = provisioner
            .create(first)
            .await
            .expect("first connection provisions");
        let mut second = request(&host);
        second.display_name = Some("work".to_string());
        second.operation_id = Some("prov-journal-2".to_owned());
        let replacement = provisioner
            .create(second)
            .await
            .expect("the rotation provisions");
        server.join().expect("fake server joins");

        let retired = ProviderConnectionId::parse(&created.connection.id).expect("connection id");
        assert_ne!(
            retired.as_str(),
            replacement.connection.id,
            "a rotation writes a fresh connection id"
        );
        let actions: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM provider_connection_audit_events WHERE connection_id = ? ORDER BY action",
        )
        .bind(retired.as_str())
        .fetch_all(&pool)
        .await
        .expect("the retired connection's journal");
        assert!(
            actions.contains(&"replace:superseded".to_owned()),
            "the rotation must be recorded in the journal: {actions:?}"
        );
        assert!(
            !actions.contains(&"transition:tombstoned".to_owned()),
            "a rotation is not an explicit removal: {actions:?}"
        );

        // A retired declaration leaves a config-materialized row with no declaration behind it.
        provisioner
            .reconcile_once()
            .await
            .expect("reconcile after the rotation");
        let survivor =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone())
                .get(&retired)
                .await
                .expect("read the retired row")
                .expect("a rotated row keeps its tombstone");
        assert_eq!(
            survivor.state,
            ProviderConnectionState::Tombstoned,
            "the journal must keep the rotated row out of the removal set"
        );
    }

    /// A removed connection's credential is dropped with it; an orphaned credential makes
    /// the turn resolver refuse the store as ambiguous.
    #[tokio::test(flavor = "current_thread")]
    async fn a_removal_drops_the_credential_with_the_row() {
        let _master = MasterKeyGuard::new("eggpool-removal-credential-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();
        assert_eq!(
            credential_store.list().len(),
            1,
            "the provisioned connection holds exactly one credential"
        );

        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        store
            .add_reference(
                &connection_id,
                codegg_core::provider_connections::ProviderConnectionReferenceKind::ProvisioningOperation,
                "blocked-delete",
            )
            .await
            .unwrap();
        let blocked = provisioner
            .delete(&connection_id, result.connection.revision)
            .await
            .expect("a blocked removal reports its blocker");
        let codegg_core::provider_connections::PurgeOutcome::Blocked(blockers) = blocked else {
            panic!("a referenced connection must not purge silently");
        };
        assert!(
            blockers.contains(
                &codegg_core::provider_connections::PurgeBlocker::ProvisioningOperation {
                    operation_id: "blocked-delete".to_string(),
                }
            ),
            "the blocking reference must be named: {blockers:?}"
        );
        assert_eq!(
            credential_store.list().len(),
            1,
            "a blocked removal keeps the credential it still references"
        );
        let tombstone = store
            .get(&connection_id)
            .await
            .unwrap()
            .expect("a blocked removal leaves a tombstone");
        store
            .remove_reference(
                &connection_id,
                codegg_core::provider_connections::ProviderConnectionReferenceKind::ProvisioningOperation,
                "blocked-delete",
            )
            .await
            .unwrap();
        provisioner
            .purge(&connection_id, tombstone.revision)
            .await
            .expect("the removal succeeds once the blocker clears");

        assert!(
            credential_store.list().is_empty(),
            "the credential must be dropped with the row that referenced it"
        );
        assert!(
            store.get(&connection_id).await.unwrap().is_none(),
            "the removed row must be gone"
        );
    }

    /// One name may not address two endpoints, because `provider:name/model` resolves to one connection.
    #[tokio::test(flavor = "current_thread")]
    async fn a_name_may_not_address_two_endpoints() {
        let _master = MasterKeyGuard::new("eggpool-name-taken-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let (host, server) = fake_eggpool(Duration::ZERO);

        let mut first = request(&host);
        first.display_name = Some("work".to_string());
        first.operation_id = Some("prov-name-taken-1".to_string());
        provisioner.create(first).await.expect("first endpoint");
        server.join().expect("fake server joins");

        let mut elsewhere = request("127.0.0.1");
        elsewhere.port = Some(9);
        elsewhere.display_name = Some("work".to_string());
        elsewhere.operation_id = Some("prov-name-taken-2".to_string());
        let error = provisioner
            .create(elsewhere)
            .await
            .expect_err("the name is already pointing at another endpoint");
        assert!(
            matches!(error, EggpoolError::NameTaken(_)),
            "a taken name must be a typed refusal, not a replacement: {error:?}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn concurrent_equivalent_provisioning_still_conflicts() {
        // A genuinely in-flight attempt still rejects a second equivalent one.
        let _master = MasterKeyGuard::new("eggpool-readd-guard-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, _server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        // Warm reconciliation first; it fails rows left staged by a crashed daemon.
        provisioner.reconcile_once().await.expect("warm reconcile");
        let submitted = request(&host);
        let spec = normalize_generic(
            &CreateProviderConnectionRequest::from(submitted.clone()),
            None,
        )
        .expect("normalize");
        let key = idempotency_key(&spec);
        sqlx::query(
            "INSERT INTO provider_provisioning (operation_id, connection_id, idempotency_key, provider_kind, display_name, endpoint, tls_policy, scope_kind, scope_ref, secret_ref, secret_provider_ref, secret_account_ref, state, time_created, time_updated) VALUES ('op-inflight', 'conn-inflight', ?, ?, ?, ?, ?, ?, ?, 'sr', ?, 'acct', 'probing', 0, 0)",
        )
        .bind(&key)
        .bind(&spec.provider_storage_key)
        .bind(&spec.display_name)
        .bind(spec.endpoint.as_str())
        .bind(tls_key(spec.tls_policy))
        .bind("personal")
        .bind("local-user")
        .bind(&spec.provider_id)
        .execute(&pool)
        .await
        .expect("stage in-flight row");

        let error = provisioner
            .create(submitted)
            .await
            .expect_err("an in-flight equivalent operation must still conflict");
        assert!(matches!(error, EggpoolError::Conflict));
    }

    struct CleanProfileGuard {
        previous: [Option<String>; 4],
        _env_lock: std::sync::MutexGuard<'static, ()>,
    }

    impl CleanProfileGuard {
        fn new() -> Self {
            let env_lock = crate::auth::test_support::lock_env();
            let names = [
                "CODEGG_MASTER_KEY",
                "CODEGG_ENCRYPTION_KEY",
                "OPENCODE_ENCRYPTION_KEY",
                "CODEGG_MASTER_KEY_FILE",
            ];
            let previous = names.map(|name| {
                let previous = std::env::var(name).ok();
                std::env::remove_var(name);
                previous
            });
            Self {
                previous,
                _env_lock: env_lock,
            }
        }
    }

    impl Drop for CleanProfileGuard {
        fn drop(&mut self) {
            for (name, value) in [
                "CODEGG_MASTER_KEY",
                "CODEGG_ENCRYPTION_KEY",
                "OPENCODE_ENCRYPTION_KEY",
                "CODEGG_MASTER_KEY_FILE",
            ]
            .into_iter()
            .zip(self.previous.iter_mut())
            {
                if let Some(value) = value.take() {
                    std::env::set_var(name, value);
                } else {
                    std::env::remove_var(name);
                }
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn clean_profile_provision_bootstraps_managed_key_without_env() {
        // A fresh local profile with legacy master-key vars absent bootstraps one managed key.
        let _clean = CleanProfileGuard::new();
        let directory = tempdir().expect("credential tempdir");
        std::env::set_var(
            "CODEGG_MASTER_KEY_FILE",
            directory.path().join("master.key"),
        );
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("clean-profile provision bootstraps managed key");
        server.join().expect("fake server joins");

        assert_eq!(result.connection.endpoint, format!("{host}/v1"));
        assert_eq!(result.models.len(), 1);
        assert!(directory.path().join("master.key").exists());
        let account = credential_store.list()[0].account_id.clone();
        let credential = credential_store
            .get_credential("eggpool", account.as_deref())
            .expect("decrypt");
        assert!(credential.is_some());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rotation_commits_new_revision_and_removes_only_previous_credential() {
        let _master = MasterKeyGuard::new("eggpool-workflow-rotation-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();

        let failed = provisioner
            .rotate(
                "rotation-invalid-endpoint",
                &connection_id,
                result.connection.revision,
                ConnectionRotateChange::EndpointOnly {
                    endpoint: "http://user:secret@example.invalid".to_owned(),
                    tls_policy: "disabled".to_owned(),
                    display_name: None,
                },
                SecretInputRef::new("unused-rotation-handle").unwrap(),
                false,
            )
            .await;
        assert!(matches!(failed, Err(RotationError::EndpointPolicy)));
        assert_eq!(
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone())
                .get(&connection_id)
                .await
                .unwrap()
                .unwrap()
                .revision,
            result.connection.revision
        );

        let (rotated_host, rotated_server) = fake_eggpool(Duration::ZERO);
        let secret_ref = SecretInputRef::new("rotation-secret-handle").unwrap();
        assert!(provisioner.register_rotation_secret(secret_ref.clone(), "rotated-key".to_owned()));
        let status = provisioner
            .rotate(
                "rotation-success",
                &connection_id,
                result.connection.revision,
                ConnectionRotateChange::CredentialAndEndpoint {
                    endpoint: format!("{rotated_host}/v1"),
                    tls_policy: "disabled".to_owned(),
                    // The rotation writes the declaration it commits; the file carries an addressable name.
                    display_name: Some("Rotated-Eggpool".to_owned()),
                },
                secret_ref,
                true,
            )
            .await
            .expect("rotation succeeds");
        rotated_server.join().expect("rotation fake server joins");

        assert_eq!(status.state, "committed");
        assert_eq!(status.new_revision, Some(result.connection.revision + 1));
        assert_eq!(credential_store.list().len(), 1);
        let stored = codegg_core::provider_connections::ProviderConnectionStore::new(pool)
            .get(&connection_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.revision, result.connection.revision + 1);
        assert_eq!(stored.endpoint.as_str(), format!("{rotated_host}/v1"));
        assert_eq!(stored.display_name, "Rotated-Eggpool");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_rotation_survives_the_next_reconcile() {
        // The file is authoritative: a rotation that changed only the row would be undone by
        // the next reconcile, so it must write the declaration it commits.
        let _master = MasterKeyGuard::new("eggpool-workflow-rotation-reconcile-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();

        let (rotated_host, rotated_server) = fake_eggpool(Duration::ZERO);
        let secret_ref = SecretInputRef::new("rotation-secret-handle").unwrap();
        assert!(provisioner.register_rotation_secret(secret_ref.clone(), "rotated-key".to_owned()));
        provisioner
            .rotate(
                "rotation-reconcile",
                &connection_id,
                result.connection.revision,
                ConnectionRotateChange::CredentialAndEndpoint {
                    endpoint: format!("{rotated_host}/v1"),
                    tls_policy: "disabled".to_owned(),
                    display_name: None,
                },
                secret_ref,
                true,
            )
            .await
            .expect("rotation succeeds");
        rotated_server.join().expect("rotation fake server joins");

        provisioner
            .reconcile_once()
            .await
            .expect("reconcile after the rotation");
        let reconciled =
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone())
                .get(&connection_id)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(
            reconciled.endpoint.as_str(),
            format!("{rotated_host}/v1"),
            "the reconcile must not revert a committed rotation"
        );
        assert!(
            reconciled.secret_binding.is_some(),
            "the rotated credential must survive the reconcile"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_rotation_refuses_a_display_name_the_file_would_not_carry() {
        // The file refuses non-addressable names; the rotation must refuse too and leave
        // both row and file untouched.
        let _master = MasterKeyGuard::new("eggpool-workflow-rotation-name-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();

        let (rotated_host, rotated_server) = fake_eggpool(Duration::ZERO);
        let secret_ref = SecretInputRef::new("rotation-secret-handle").unwrap();
        assert!(provisioner.register_rotation_secret(secret_ref.clone(), "rotated-key".to_owned()));
        let refused = provisioner
            .rotate(
                "rotation-unsafe-name",
                &connection_id,
                result.connection.revision,
                ConnectionRotateChange::CredentialAndEndpoint {
                    endpoint: format!("{rotated_host}/v1"),
                    tls_policy: "disabled".to_owned(),
                    display_name: Some("Rotated Eggpool".to_owned()),
                },
                secret_ref,
                true,
            )
            .await;
        rotated_server.join().expect("rotation fake server joins");
        assert!(
            matches!(refused, Err(RotationError::DeclarationInvalid(_))),
            "a display name the file would refuse must not be committed"
        );
        let unchanged = codegg_core::provider_connections::ProviderConnectionStore::new(pool)
            .get(&connection_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.revision, result.connection.revision);
        assert_eq!(unchanged.endpoint.as_str(), format!("{host}/v1"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rotation_never_prunes_a_credential_another_connection_still_binds() {
        // Pruning removes only unreferenced credentials; a shared credential is kept, so
        // simulate two connections sharing an account by cloning the row.
        let _master = MasterKeyGuard::new("eggpool-rotation-shared-credential-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();
        let shared_account = credential_store.list()[0]
            .account_id
            .clone()
            .expect("provisioned connection has an account");
        let shared_provider = credential_store.list()[0].provider_id.clone();

        // A second connection shares the account the rotation supersedes.
        let other_id = ProviderConnectionId::new();
        sqlx::query(
            "INSERT INTO provider_connections (id, provider_kind, display_name, endpoint, tls_policy, scope_kind, scope_ref, secret_ref, secret_provider_ref, secret_account_ref, state, revision, time_created, time_updated) SELECT ?, provider_kind, 'Shared', endpoint, tls_policy, 'personal', 'shared-scope', 'shared-secret', ?, ?, 'active', 1, ?, ? FROM provider_connections WHERE id = ?",
        )
        .bind(other_id.as_str())
        .bind(&shared_provider)
        .bind(shared_account.as_str())
        .bind(now_millis())
        .bind(now_millis())
        .bind(connection_id.as_str())
        .execute(&pool)
        .await
        .expect("shared-connection row inserts");

        let (rotated_host, rotated_server) = fake_eggpool(Duration::ZERO);
        let secret_ref = SecretInputRef::new("shared-rotation-handle").unwrap();
        assert!(provisioner.register_rotation_secret(secret_ref.clone(), "rotated-key".to_owned()));
        let status = provisioner
            .rotate(
                "rotation-shared-credential",
                &connection_id,
                result.connection.revision,
                ConnectionRotateChange::CredentialAndEndpoint {
                    endpoint: format!("{rotated_host}/v1"),
                    tls_policy: "disabled".to_owned(),
                    display_name: None,
                },
                secret_ref,
                true,
            )
            .await
            .expect("rotation succeeds");
        rotated_server.join().expect("rotation fake server joins");
        assert_eq!(status.state, "committed");

        // The superseded account is still bound by `other_id`, so it survives and decrypts.
        assert!(
            credential_store
                .find_record(&shared_provider, Some(&shared_account))
                .is_some(),
            "a credential another connection binds must never be pruned"
        );
        assert!(credential_store
            .get_credential(&shared_provider, Some(&shared_account))
            .expect("decrypt")
            .is_some());

        // The rotation installed one new record and pruned only unreferenced ones.
        let accounts: Vec<String> = credential_store
            .list()
            .into_iter()
            .map(|record| record.account_id.unwrap_or_default())
            .collect();
        assert_eq!(
            accounts.len(),
            2,
            "the rotation must add one record and keep the shared one: {accounts:?}"
        );
        assert!(
            accounts.contains(&shared_account),
            "the shared record must remain in {accounts:?}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rotation_refuses_a_credential_the_endpoint_catalog_but_not_completion_rejects() {
        // A key passing catalog discovery but failing a real completion must not be installable.
        let _master = MasterKeyGuard::new("eggpool-rotation-credential-rejected-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();
        assert_eq!(
            credential_status_of(&pool, &result.connection.id, result.connection.revision).await,
            Some("verified".to_string()),
            "precondition: the working credential is verified"
        );

        let (rotated_host, rotated_server) = fake_catalog_ok_completion_forbidden(
            r#"{"data":[{"id":"eggpool-model","name":"Eggpool Model"}]}"#.to_string(),
        );
        let secret_ref = SecretInputRef::new("rotation-dead-key").unwrap();
        assert!(provisioner.register_rotation_secret(secret_ref.clone(), "dead-key".to_owned()));
        let error = provisioner
            .rotate(
                "rotation-dead-credential",
                &connection_id,
                result.connection.revision,
                // Point the endpoint at the fixture that rejects completions.
                ConnectionRotateChange::CredentialAndEndpoint {
                    endpoint: format!("{rotated_host}/v1"),
                    tls_policy: "disabled".to_owned(),
                    display_name: None,
                },
                secret_ref,
                true,
            )
            .await
            .expect_err("a completion-rejected key must not rotate");
        rotated_server.join().expect("rotation fake server joins");

        assert_eq!(error, RotationError::CredentialRejected);
        assert_eq!(
            rotation_error_code(&RotationError::CredentialRejected),
            "credential_authentication_failed",
            "the operator needs a reason code that names the credential"
        );
        assert_eq!(
            provisioner
                .rotation_status("rotation-dead-credential")
                .map(|status| status.error_code),
            Some(Some("credential_authentication_failed".to_owned()))
        );
        assert_eq!(
            codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone())
                .get(&connection_id)
                .await
                .unwrap()
                .unwrap()
                .revision,
            result.connection.revision,
            "a rejected rotation must not commit a revision"
        );
        assert_eq!(
            credential_store.list().len(),
            1,
            "the staged secret must be dropped, leaving the previous binding"
        );
        assert_eq!(
            credential_status_of(&pool, &result.connection.id, result.connection.revision).await,
            Some("verified".to_string()),
            "the previously installed credential keeps its own verdict"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_refresh_leaves_a_verified_credential_untouched() {
        // Cancellation is not credential evidence; never erase a durable `verified` on it.
        let _master = MasterKeyGuard::new("eggpool-refresh-cancel-verdict-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();
        let revision = result.connection.revision;

        let (refresh_host, refresh_server) = fake_eggpool(Duration::from_millis(400));
        sqlx::query("UPDATE provider_connections SET endpoint = ? WHERE id = ?")
            .bind(format!("{refresh_host}/v1"))
            .bind(connection_id.as_str())
            .execute(&pool)
            .await
            .unwrap();

        let running = provisioner.clone();
        let running_id = connection_id.clone();
        let task = tokio::spawn(async move {
            running
                .refresh_with_operation("refresh-cancelled", &running_id, revision)
                .await
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if provisioner
                .refresh_status("refresh-cancelled")
                .is_some_and(|status| status.state == "running")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            provisioner.cancel("refresh-cancelled"),
            "the refresh must be cancellable while it runs"
        );
        let outcome = task.await.unwrap();
        assert!(
            matches!(outcome, Err(RefreshError::Cancelled)),
            "a cancelled refresh reports cancellation, got {outcome:?}"
        );
        let _ = refresh_server.join();

        assert_eq!(
            credential_status_of(&pool, &result.connection.id, revision).await,
            Some("verified".to_string()),
            "cancellation must leave the credential axis exactly as it was"
        );
    }

    fn probed(ids: &[&str]) -> Vec<ProbedModel> {
        ids.iter()
            .map(|id| ProbedModel {
                id: (*id).to_string(),
                name: (*id).to_string(),
                context_window: 128_000,
                max_output_tokens: None,
                supports_tools: true,
                supports_vision: false,
            })
            .collect()
    }

    fn kept(result: Result<Vec<ProbedModel>, ProbeReason>) -> Vec<String> {
        result
            .expect("qualification keeps at least one model")
            .into_iter()
            .map(|model| model.id)
            .collect()
    }

    /// A refresh must not advertise a model the agent loop cannot dispatch; qualification
    /// drops ids without a reviewed wire mapping.
    #[test]
    fn refresh_qualification_drops_models_with_no_reviewed_wire_mapping() {
        let qualified = kept(qualify_routable_models(
            Some("opencode_go"),
            probed(&["cat-jam-free", "mimo-v2.6-flash", "omen-alpha"]),
        ));
        assert_eq!(qualified, vec!["mimo-v2.6-flash".to_string()]);
    }

    /// Qualification applies only to providers the shared profile adapts; others are untouched.
    #[test]
    fn unadapted_providers_keep_every_discovered_model() {
        let models = probed(&["some-model", "another-model"]);
        assert_eq!(
            kept(qualify_routable_models(
                Some("generalcompute"),
                models.clone()
            )),
            vec!["some-model".to_string(), "another-model".to_string()]
        );
        assert_eq!(
            kept(qualify_routable_models(None, models)),
            vec!["some-model".to_string(), "another-model".to_string()]
        );
    }

    /// A wholly unroutable catalog fails the probe and keeps existing rows instead of
    /// stranding the connection at zero models.
    #[test]
    fn a_catalog_with_nothing_routable_is_refused_not_committed_as_empty() {
        assert!(matches!(
            qualify_routable_models(Some("opencode_go"), probed(&["cat-jam-free"])),
            Err(ProbeReason::EmptyCatalog)
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn one_active_connection_is_the_authority_for_its_provider() {
        let _master = MasterKeyGuard::new("eggpool-connection-authority-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();
        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let provider_kind = store
            .get(&connection_id)
            .await
            .unwrap()
            .unwrap()
            .provider_kind
            .as_str()
            .to_string();

        let locators = crate::core::session_selection::connection_credential_locators(&store).await;
        assert_eq!(locators.len(), 1, "one active connection is authority");
        assert_eq!(locators[0].0, provider_kind);
        assert_eq!(
            locators[0].1.account_ref,
            credential_store.list()[0]
                .account_id
                .clone()
                .expect("provisioned connection has an account")
        );

        // Two active connections of one kind yield one entry per connection, keyed by name.
        let second_id = ProviderConnectionId::new();
        sqlx::query(
            "INSERT INTO provider_connections (id, provider_kind, display_name, endpoint, tls_policy, scope_kind, scope_ref, secret_ref, secret_provider_ref, secret_account_ref, state, revision, time_created, time_updated) SELECT ?, provider_kind, 'Second', endpoint, tls_policy, 'personal', 'second-scope', 'second-secret', secret_provider_ref, secret_account_ref, 'active', 1, ?, ? FROM provider_connections WHERE id = ?",
        )
        .bind(second_id.as_str())
        .bind(now_millis())
        .bind(now_millis())
        .bind(connection_id.as_str())
        .execute(&pool)
        .await
        .expect("second-connection row inserts");
        let two = crate::core::session_selection::connection_credential_locators(&store).await;
        assert_eq!(
            two.len(),
            2,
            "two active connections are two answers: not one, and not none"
        );
        let mut keys = two.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
        keys.sort();
        assert!(
            keys.iter()
                .all(|key| key.starts_with(&format!("{provider_kind}:"))),
            "each of two active connections registers under its own name: {keys:?}"
        );
        assert_ne!(
            keys[0], keys[1],
            "one key may never answer for two different connections"
        );
        assert!(
            !keys.iter().any(|key| key == &provider_kind),
            "the bare kind must not stay registered for a kind with two connections"
        );

        // Only `active` speaks; disabling one restores a single answer.
        sqlx::query("UPDATE provider_connections SET state = 'disabled' WHERE id = ?")
            .bind(second_id.as_str())
            .execute(&pool)
            .await
            .expect("disable second connection");
        let restored = crate::core::session_selection::connection_credential_locators(&store).await;
        assert_eq!(restored.len(), 1, "a disabled connection is not authority");
        assert_eq!(
            restored[0].0, provider_kind,
            "the surviving connection keeps the bare key it had before the sibling existed"
        );

        // And with none active there is nothing to say.
        sqlx::query("UPDATE provider_connections SET state = 'disabled' WHERE id = ?")
            .bind(connection_id.as_str())
            .execute(&pool)
            .await
            .expect("disable first connection");
        assert!(
            crate::core::session_selection::connection_credential_locators(&store)
                .await
                .is_empty()
        );
    }

    /// A catalog stranded behind a revision bump must be rebuildable; absent rows at the
    /// current revision count as changed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn refresh_rebuilds_a_catalog_stranded_behind_a_revision_bump() {
        let _master = MasterKeyGuard::new("eggpool-stranded-catalog-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();
        let seeded = result.connection.revision;

        let models_at = |revision: u64| {
            let pool = pool.clone();
            let id = connection_id.clone();
            async move {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM provider_connection_models WHERE connection_id = ? AND revision = ?",
                )
                .bind(id.as_str())
                .bind(revision as i64)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        assert!(
            models_at(seeded).await > 0,
            "provision seeds the catalog at the connection revision"
        );

        // Rows surviving only at older revisions leave the catalog stranded.
        sqlx::query(
            "DELETE FROM provider_connection_models WHERE connection_id = ? AND revision >= ?",
        )
        .bind(connection_id.as_str())
        .bind(seeded as i64)
        .execute(&pool)
        .await
        .unwrap();
        let stranded = seeded + 3;
        sqlx::query("UPDATE provider_connections SET revision = ? WHERE id = ?")
            .bind(stranded as i64)
            .bind(connection_id.as_str())
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            models_at(stranded).await,
            0,
            "the catalog is now absent at the current revision"
        );

        // An unchanged upstream model digest alone does not take the no-op branch:
        // a missing catalog still rebuilds.
        let (refresh_host, refresh_server) = fake_eggpool(Duration::ZERO);
        sqlx::query("UPDATE provider_connections SET endpoint = ? WHERE id = ?")
            .bind(format!("{refresh_host}/v1"))
            .bind(connection_id.as_str())
            .execute(&pool)
            .await
            .unwrap();

        let outcome = provisioner
            .refresh_with_operation("refresh-stranded", &connection_id, stranded)
            .await
            .expect("refresh succeeds");
        refresh_server.join().expect("refresh fake server joins");

        let refreshed_to = outcome.revision.expect("refresh reports a revision");
        let rebuilt = models_at(refreshed_to).await;
        assert!(
            rebuilt > 0,
            "refresh must rebuild a missing catalog even when the upstream digest is unchanged; revision {refreshed_to} holds no models"
        );
    }

    /// A config-materialized connection has no health row until a probe observes it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn refresh_records_health_for_a_config_materialized_connection() {
        let _master = MasterKeyGuard::new("eggpool-materialized-health-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone());
        let connection_id = ProviderConnectionId::parse("declared-eggpool").expect("connection id");
        credential_store
            .put(
                "eggpool",
                Some(connection_id.as_str()),
                codegg_providers::CredentialKind::ApiKey,
                "test-key",
                None,
                Vec::new(),
            )
            .expect("seed declared credential");
        let (host, server) = fake_eggpool(Duration::ZERO);
        let endpoint =
            Endpoint::new(&format!("{host}/v1"), TlsPolicy::Disabled).expect("valid endpoint");
        let binding = SecretBindingLocator::new(
            SecretRef::parse(connection_id.as_str()).expect("secret ref"),
            "eggpool",
            connection_id.as_str(),
        )
        .expect("secret binding");
        store
            .materialize_declaration(
                &connection_id,
                NewProviderConnection {
                    provider_kind: ProviderKind::Eggpool,
                    display_name: "declared-eggpool".to_owned(),
                    endpoint,
                    tls_policy: TlsPolicy::Disabled,
                    scope: ProviderScope::personal(
                        PrincipalId::parse(codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID)
                            .expect("local owner id"),
                    ),
                    secret_binding: Some(binding),
                },
                ProviderConnectionState::Active,
            )
            .await
            .expect("materialize config connection");
        let health_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connection_health WHERE connection_id = ?",
        )
        .bind(connection_id.as_str())
        .fetch_one(&pool)
        .await
        .expect("count health rows");
        assert_eq!(
            health_rows, 0,
            "materializing a declaration records no probe observation"
        );

        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let outcome = provisioner
            .refresh_with_operation("refresh-declared", &connection_id, 1)
            .await
            .expect("refresh succeeds");
        server.join().expect("refresh fake server joins");

        let revision = outcome.revision.expect("refresh reports a revision");
        let catalog_revision = outcome
            .catalog_revision
            .expect("refresh reports a catalog revision");
        let (stored_revision, stored_catalog_revision, stored_credential_status): (
            i64,
            Option<String>,
            String,
        ) = sqlx::query_as(
            "SELECT revision, catalog_revision, credential_status FROM provider_connection_health WHERE connection_id = ?",
        )
        .bind(connection_id.as_str())
        .fetch_one(&pool)
        .await
        .expect("refresh records a health row for a config-materialized connection");
        assert_eq!(stored_revision, revision as i64);
        assert_eq!(
            stored_catalog_revision.as_deref(),
            Some(catalog_revision.as_str()),
            "the health row carries the probe's catalog revision"
        );
        assert_eq!(
            stored_credential_status,
            CredentialVerification::Verified.code(),
            "the first probe's credential verdict is recorded"
        );
        let selection_revision = codegg_core::session::selection_catalog::catalog_revision_for(
            &store,
            &connection_id,
            revision,
        )
        .await
        .expect("read catalog revision")
        .expect("the selection service can read the refreshed catalog revision");
        assert_eq!(
            selection_revision, catalog_revision,
            "the selection service sees the same catalog revision the dialog offers"
        );
        let models: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connection_models WHERE connection_id = ? AND revision = ?",
        )
        .bind(connection_id.as_str())
        .bind(revision as i64)
        .fetch_one(&pool)
        .await
        .expect("count models");
        assert!(models > 0, "refresh installs the catalog at its revision");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn refresh_coalesces_and_preserves_revision_for_unchanged_catalog() {
        let _master = MasterKeyGuard::new("eggpool-workflow-refresh-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("initial provision succeeds");
        server.join().expect("initial fake server joins");
        let connection_id = ProviderConnectionId::parse(&result.connection.id).unwrap();

        let (refresh_host, refresh_server) = fake_eggpool(Duration::from_millis(100));
        sqlx::query("UPDATE provider_connections SET endpoint = ? WHERE id = ?")
            .bind(format!("{refresh_host}/v1"))
            .bind(connection_id.as_str())
            .execute(&pool)
            .await
            .unwrap();

        let first = provisioner.clone();
        let first_id = connection_id.clone();
        let revision = result.connection.revision;
        let first_task = tokio::spawn(async move {
            first
                .refresh_with_operation("refresh-a", &first_id, revision)
                .await
        });
        let mut running_seen = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if provisioner
                .refresh_status("refresh-a")
                .is_some_and(|status| status.state == "running")
            {
                running_seen = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            running_seen,
            "first refresh did not enter the running state"
        );
        let second = provisioner.clone();
        let second_id = connection_id.clone();
        let second_task = tokio::spawn(async move {
            second
                .refresh_with_operation("refresh-b", &second_id, revision)
                .await
        });
        let first_result = first_task.await.unwrap().unwrap();
        let second_result = second_task.await.unwrap().unwrap();
        refresh_server.join().expect("refresh fake server joins");

        assert_eq!(first_result.state, "completed");
        assert_eq!(second_result.state, "completed");
        assert_eq!(first_result.revision, Some(revision));
        assert_eq!(second_result.revision, Some(revision));
        let stored_revision: i64 =
            sqlx::query_scalar("SELECT revision FROM provider_connections WHERE id = ?")
                .bind(connection_id.as_str())
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(stored_revision, revision as i64);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancellation_compensates_operation_owned_credential() {
        let _master = MasterKeyGuard::new("eggpool-workflow-cancel-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::from_millis(250));
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let mut request = request(&host);
        request.operation_id = Some("prov-cancel".to_string());
        let running = provisioner.clone();
        let task = tokio::spawn(async move { running.create(request).await });
        tokio::time::sleep(Duration::from_millis(25)).await;
        let mut cancelled = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if provisioner.cancel("prov-cancel") {
                cancelled = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(cancelled, "provisioning operation was not registered");
        let result = task.await.expect("provision task joins");
        assert!(matches!(result, Err(EggpoolError::Cancelled)));
        // Wake the fixture if cancellation happened before the request reached the listener.
        let wake_address = host.strip_prefix("http://").unwrap_or(&host);
        let _ = std::net::TcpStream::connect(wake_address);
        let _ = server.join();

        let active: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_connections WHERE state = 'active'")
                .fetch_one(&pool)
                .await
                .expect("active count");
        assert_eq!(active, 0);
        assert!(credential_store.list().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generic_direct_provider_provision_succeeds_without_network() {
        let _master = MasterKeyGuard::new("generic-direct-provision-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        // Point the request at a local fake so discovery never dials a real upstream.
        let body = r#"{"data":[{"id":"model-a","name":"Model A"},{"id":"model-b","name":"Model B"},{"id":"model-c","name":"Model C"}]}"#.to_string();
        let (host, server) = fake_status_server(200, body, Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));

        let mut request = generic_request("openai");
        request.endpoint = Some(host.clone());
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        assert!(!format!("{request:?}").contains("generic-test-key"));
        let result = provisioner
            .create_connection(request)
            .await
            .expect("ordinary direct provision succeeds");
        server.join().expect("fake server joins");

        assert_eq!(result.connection.provider_kind, "openai");
        assert_eq!(result.connection.endpoint, format!("{host}/"));
        assert_eq!(result.models.len(), 3);
        assert_eq!(result.connection.model_count, 3);
        assert!(!result.catalog_revision.is_empty());
        // The credential is encrypted at rest and the secret never reaches SQLite or snapshots.
        assert_eq!(credential_store.list().len(), 1);
        assert_ne!(
            credential_store.list()[0].encrypted_secret,
            "generic-test-key"
        );
        assert!(!storage_rows_contain(&pool, "generic-test-key").await);
        let snapshot = serde_json::to_value(&result).expect("result serializes");
        assert!(!snapshot.to_string().contains("generic-test-key"));

        // Equivalent resubmission replaces the connection rather than refusing; replacement is
        // decided before the probe (row tombstoned only after success).
        let superseded: Option<(String, i64)> = sqlx::query_as(
            "SELECT id, revision FROM provider_connections WHERE provider_kind = ? AND endpoint = ? AND state = 'active'",
        )
        .bind(&result.connection.provider_kind)
        .bind(&result.connection.endpoint)
        .fetch_optional(&pool)
        .await
        .expect("existing connection is discoverable for replacement");
        assert!(
            superseded.is_some(),
            "an equivalent active connection must be treated as replaceable, \
             not as a refusal"
        );
    }

    /// A connection's endpoint belongs to the provider catalog: fixed providers reject a
    /// caller endpoint; optional-override providers fall back to the catalog default.
    #[test]
    fn a_connect_derives_its_endpoint_from_the_provider_catalog() {
        let fixed = normalize_generic(&generic_request("google"), None)
            .expect("a fixed-endpoint provider resolves with no operator endpoint");
        assert_eq!(
            fixed.endpoint.as_str().trim_end_matches('/'),
            setup_catalog::GOOGLE_ENDPOINT.trim_end_matches('/'),
            "the endpoint is the catalog's"
        );
        let mut overridden = generic_request("google");
        overridden.endpoint = Some("https://example.invalid/v1".to_owned());
        let error = normalize_generic(&overridden, None)
            .expect_err("a fixed-endpoint provider owns its endpoint");
        assert!(
            matches!(&error, EggpoolError::InvalidEndpoint(message) if message
                .contains("managed by the provider definition")),
            "the refusal names the reason: {error:?}"
        );
        let optional = normalize_generic(&generic_request("openai"), None)
            .expect("an optional-override provider falls back to the catalog");
        assert_eq!(
            optional.endpoint.as_str().trim_end_matches('/'),
            setup_catalog::OPENAI_BASE_URL.trim_end_matches('/'),
            "the fallback endpoint is the catalog's"
        );
        for (provider_id, expected) in [
            ("ollama", setup_catalog::OLLAMA_BASE_URL),
            ("lm_studio", setup_catalog::LM_STUDIO_BASE_URL),
        ] {
            let mut local = generic_request(provider_id);
            local.credential = None;
            let spec = normalize_generic(&local, None).unwrap_or_else(|error| {
                panic!("{provider_id} resolves without a credential: {error:?}")
            });
            assert_eq!(
                spec.endpoint.as_str().trim_end_matches('/'),
                expected.trim_end_matches('/'),
                "{provider_id} uses its loopback default"
            );
            assert_eq!(
                spec.tls_policy,
                TlsPolicy::Disabled,
                "{provider_id} loopback default is plain HTTP"
            );
            assert!(!spec.has_credential);
        }
        let mut local_custom = generic_request("custom");
        local_custom.credential = None;
        local_custom.endpoint = Some("http://127.0.0.1:9000/v1".to_string());
        let spec = normalize_generic(&local_custom, None).expect("custom accepts no credential");
        assert!(!spec.has_credential);
        assert_eq!(spec.tls_policy, TlsPolicy::Disabled);
    }

    /// The declaration the connect path resolves reaches the configuration file, so the
    /// address lives in the file the operator reads; parsing also proves it is valid.
    #[tokio::test(flavor = "current_thread")]
    async fn a_connect_writes_the_declaration_it_resolved_into_the_configuration_file() {
        let _master = MasterKeyGuard::new("generic-connect-declaration-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let body = r#"{"data":[{"id":"model-a","name":"Model A"}]}"#.to_string();
        let (host, server) = fake_status_server(200, body, Duration::ZERO);
        let provisioner = ProviderConnectionProvisioner::with_credential_store(
            pool.clone(),
            Some(credential_store.clone()),
        );

        let mut request = generic_request("openai");
        request.endpoint = Some(host.clone());
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        let result = provisioner
            .create_connection(request)
            .await
            .expect("connect succeeds against the local fake");
        server.join().expect("fake server joins");

        let declarations = read_global_declarations(provisioner.declaration_config_path.as_deref())
            .expect("the connect path wrote a readable configuration file");
        let declaration = declarations.get(&result.connection.id).unwrap_or_else(|| {
            panic!(
                "the configuration file names no declaration for {}",
                result.connection.id
            )
        });
        assert_eq!(
            declaration.endpoint.as_deref(),
            Some(result.connection.endpoint.as_str()),
            "the file carries the endpoint the connection resolved"
        );
        assert_eq!(declaration.provider_kind.as_deref(), Some("openai"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generic_eggpool_preset_provision_succeeds_through_generic_service() {
        let _master = MasterKeyGuard::new("generic-eggpool-provision-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));

        let mut create_request = generic_request("eggpool");
        create_request.endpoint = Some(host.clone());
        create_request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        create_request.operation_id = Some("prov-generic-eggpool".to_string());
        let result = provisioner
            .create_connection(create_request)
            .await
            .expect("eggpool preset provision succeeds");
        let raw_request = server.join().expect("fake server joins");

        assert_eq!(result.connection.provider_kind, "eggpool");
        assert_eq!(result.connection.endpoint, format!("{host}/v1"));
        assert_eq!(result.models.len(), 1);
        assert!(raw_request.contains("/v1/models"));
        assert!(raw_request.contains("authorization: Bearer generic-test-key"));
        assert!(!storage_rows_contain(&pool, "generic-test-key").await);

        // The legacy compat adapter reaches the same row shape (one shared service); replacement
        // details are covered by the other replacement tests.
        let superseded: Option<(String, i64)> = sqlx::query_as(
            "SELECT id, revision FROM provider_connections WHERE provider_kind = ? AND endpoint = ? AND state = 'active'",
        )
        .bind(&result.connection.provider_kind)
        .bind(&result.connection.endpoint)
        .fetch_optional(&pool)
        .await
        .expect("generic row is discoverable for the compat adapter");
        assert!(
            superseded.is_some(),
            "the compat adapter must observe the generic row as replaceable"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generic_custom_compatible_provision_succeeds() {
        let _master = MasterKeyGuard::new("generic-custom-provision-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let body = r#"{"data":[{"id":"custom-model","name":"Custom Model"}]}"#.to_string();
        let (host, server) = fake_status_server(200, body, Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));

        let mut request = generic_request("custom");
        request.endpoint = Some(host.clone());
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        request.credential_kind = ProviderCredentialKind::Bearer;
        let result = provisioner
            .create_connection(request)
            .await
            .expect("custom compatible provision succeeds");
        server.join().expect("fake server joins");

        assert_eq!(result.connection.provider_kind, "openai_compatible");
        assert_eq!(result.connection.endpoint, format!("{host}/"));
        assert_eq!(result.models.len(), 1);
        assert_eq!(result.models[0].id, "custom-model");

        // Credentialless custom endpoints still provision, refresh, and record the honest verdict.
        let (anonymous_host, anonymous_server) = spawn_fake_endpoint(
            "credentialless-custom",
            PROBE_REQUEST_COUNT,
            Duration::ZERO,
            |_| {
                http_response(
                    200,
                    r#"{"data":[{"id":"local-model","name":"Local Model"}]}"#,
                )
            },
        );
        let mut anonymous = generic_request("custom");
        anonymous.credential = None;
        anonymous.endpoint = Some(anonymous_host.clone());
        anonymous.tls_policy = Some(ProviderTlsPolicy::Disabled);
        anonymous.display_name = Some("local-gateway".to_string());
        anonymous.operation_id = Some("prov-anonymous-custom".to_string());
        let anonymous_result = provisioner
            .create_connection(anonymous)
            .await
            .expect("custom endpoint provisions without a credential");
        assert_eq!(
            anonymous_result.connection.provider_kind,
            "openai_compatible"
        );
        assert_eq!(anonymous_result.models.len(), 1);
        assert_eq!(anonymous_result.models[0].id, "local-model");
        let credential_status: String = sqlx::query_scalar(
            "SELECT credential_status FROM provider_connection_health WHERE connection_id = ?",
        )
        .bind(&anonymous_result.connection.id)
        .fetch_one(&pool)
        .await
        .expect("health row");
        assert_eq!(credential_status, "no_credential_required");
        let declarations = read_global_declarations(provisioner.declaration_config_path.as_deref())
            .expect("read declarations");
        assert_eq!(
            declarations
                .get(&anonymous_result.connection.id)
                .and_then(|declaration| declaration.auth.clone()),
            Some(ConfigAuthConfig::None),
            "a credentialless connection declares auth: none"
        );
        let anonymous_id = ProviderConnectionId::parse(&anonymous_result.connection.id).unwrap();
        provisioner
            .reconcile_once()
            .await
            .expect("reconcile keeps a credentialless declaration active");
        let row = codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone())
            .get(&anonymous_id)
            .await
            .unwrap()
            .expect("credentialless row remains");
        assert_eq!(row.state, ProviderConnectionState::Active);
        let refreshed = provisioner
            .refresh(&anonymous_id, row.revision)
            .await
            .expect("a credentialless connection refreshes");
        assert_eq!(refreshed.state, "completed");
        let raw_requests = anonymous_server
            .join()
            .expect("anonymous fake server joins");
        assert!(
            !raw_requests.to_ascii_lowercase().contains("authorization:"),
            "a credentialless probe must not send an Authorization header: {raw_requests}"
        );
        assert_eq!(
            credential_store.list().len(),
            1,
            "credentialless provisioning stores no credential"
        );

        // A local provider entry builds through its catalog definition without a key.
        let (local_host, local_server) = spawn_fake_endpoint_with_idle(
            "credentialless-ollama",
            1,
            Duration::ZERO,
            Duration::ZERO,
            |_| {
                http_response(
                    200,
                    r#"{"data":[{"id":"llama-local","name":"Llama Local"}]}"#,
                )
            },
        );
        let mut local = generic_request("ollama");
        local.credential = None;
        local.endpoint = Some(local_host);
        local.tls_policy = Some(ProviderTlsPolicy::Disabled);
        local.display_name = Some("ollama-local".to_string());
        local.operation_id = Some("prov-local-ollama".to_string());
        let local_result = provisioner
            .create_connection(local)
            .await
            .expect("local provider provisions without a credential");
        let local_requests = local_server.join().expect("local fake server joins");
        assert_eq!(local_result.connection.provider_kind, "ollama");
        assert_eq!(local_result.models.len(), 1);
        assert_eq!(local_result.models[0].id, "llama-local");
        assert!(
            !local_requests
                .to_ascii_lowercase()
                .contains("authorization:"),
            "a credentialless local probe must not send an Authorization header: {local_requests}"
        );
        let local_status: String = sqlx::query_scalar(
            "SELECT credential_status FROM provider_connection_health WHERE connection_id = ?",
        )
        .bind(&local_result.connection.id)
        .fetch_one(&pool)
        .await
        .expect("local health row");
        assert_eq!(local_status, "no_credential_required");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generic_invalid_credential_maps_to_bounded_reason() {
        let _master = MasterKeyGuard::new("generic-invalid-credential-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_status_server(
            401,
            r#"{"error":"bad-key-must-not-leak"}"#.to_string(),
            Duration::ZERO,
        );
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));

        let mut request = generic_request("eggpool");
        request.endpoint = Some(host);
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        let error = provisioner
            .create_connection(request)
            .await
            .expect_err("invalid credential must fail");
        server.join().expect("fake server joins");

        assert!(matches!(
            error,
            EggpoolError::Probe(ProbeReason::AuthenticationFailed)
        ));
        assert_eq!(error_code(&error), "authentication_failed");
        assert!(!error.to_string().contains("bad-key-must-not-leak"));
        // Ownership-aware compensation removed the staged credential and left no durable connection.
        assert!(credential_store.list().is_empty());
        let active: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_connections WHERE state = 'active'")
                .fetch_one(&pool)
                .await
                .expect("active count");
        assert_eq!(active, 0);
        let failed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_provisioning WHERE state = 'failed' AND failure_code = 'authentication_failed'",
        )
        .fetch_one(&pool)
        .await
        .expect("failed count");
        assert_eq!(failed, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generic_unavailable_endpoint_maps_to_unreachable() {
        let _master = MasterKeyGuard::new("generic-unreachable-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));

        let mut request = generic_request("eggpool");
        request.endpoint = Some(closed_port_url());
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        let error = provisioner
            .create_connection(request)
            .await
            .expect_err("unreachable endpoint must fail");
        assert!(matches!(
            error,
            EggpoolError::Probe(ProbeReason::Unreachable)
        ));
        assert!(credential_store.list().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generic_oversized_catalog_is_rejected() {
        let _master = MasterKeyGuard::new("generic-oversized-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_status_server(200, oversized_catalog_body(), Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));

        let mut request = generic_request("eggpool");
        request.endpoint = Some(host);
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        let error = provisioner
            .create_connection(request)
            .await
            .expect_err("oversized catalog must fail");
        server.join().expect("fake server joins");
        assert!(matches!(
            error,
            EggpoolError::Probe(ProbeReason::CatalogOversized)
        ));
        assert!(credential_store.list().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn generic_cancellation_compensates_operation_owned_credential() {
        let _master = MasterKeyGuard::new("generic-cancel-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_status_server(
            200,
            r#"{"data":[{"id":"slow-model"}]}"#.to_string(),
            Duration::from_millis(250),
        );
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let mut request = generic_request("eggpool");
        request.endpoint = Some(host.clone());
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        request.operation_id = Some("prov-generic-cancel".to_string());
        let running = provisioner.clone();
        let task = tokio::spawn(async move { running.create_connection(request).await });
        tokio::time::sleep(Duration::from_millis(25)).await;
        let mut cancelled = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if provisioner.cancel("prov-generic-cancel") {
                cancelled = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(cancelled, "provisioning operation was not registered");
        let result = task.await.expect("provision task joins");
        assert!(matches!(result, Err(EggpoolError::Cancelled)));
        let wake_address = host.strip_prefix("http://").unwrap_or(&host);
        let _ = std::net::TcpStream::connect(wake_address);
        let _ = server.join();
        assert!(credential_store.list().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn generic_restart_reconciliation_fails_staged_and_cleans_credential() {
        let _master = MasterKeyGuard::new("generic-reconcile-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        // Simulate a crash between staged journal write and final transaction.
        credential_store
            .put(
                "openai",
                Some("stale-account"),
                codegg_providers::CredentialKind::ApiKey,
                "stale-secret",
                None,
                Vec::new(),
            )
            .expect("stage stale credential");
        sqlx::query(
            "INSERT INTO provider_provisioning (operation_id, connection_id, idempotency_key, provider_kind, display_name, endpoint, tls_policy, scope_kind, scope_ref, secret_ref, secret_provider_ref, secret_account_ref, state, time_created, time_updated) VALUES ('op-stale', 'conn-stale', 'key-stale', 'openai', 'Stale', 'https://api.openai.com/v1', 'required', 'personal', 'local-user', 'secret-ref', 'openai', 'stale-account', 'staged', 0, 0)",
        )
        .execute(&pool)
        .await
        .expect("stage stale row");

        // A fresh provisioner reconciles the staged row closed and removes its credential,
        // while a new ordinary provision succeeds against a local fake.
        let body = r#"{"data":[{"id":"model-a","name":"Model A"}]}"#.to_string();
        let (host, server) = fake_status_server(200, body, Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let mut request = generic_request("openai");
        request.endpoint = Some(host);
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        let result = provisioner
            .create_connection(request)
            .await
            .expect("post-restart provision succeeds");
        server.join().expect("fake server joins");
        assert_eq!(result.connection.provider_kind, "openai");

        let (state, code): (String, Option<String>) = sqlx::query_as(
            "SELECT state, failure_code FROM provider_provisioning WHERE operation_id = 'op-stale'",
        )
        .fetch_one(&pool)
        .await
        .expect("stale row");
        assert_eq!(state, "failed");
        assert_eq!(code.as_deref(), Some("daemon_restarted"));
        assert!(
            credential_store
                .list()
                .iter()
                .all(|record| record.account_id.as_deref() != Some("stale-account")),
            "stale operation-owned credential must be cleaned"
        );
    }

    #[test]
    fn generic_unsupported_provider_and_credential_kind_are_typed() {
        let unknown = normalize_generic(&generic_request("no_such_provider"), None)
            .expect_err("unknown provider must be rejected");
        assert!(matches!(unknown, EggpoolError::UnsupportedProvider(_)));

        let mut bearer_for_api_key_only = generic_request("openai");
        bearer_for_api_key_only.credential_kind = ProviderCredentialKind::Bearer;
        let kind_error = normalize_generic(&bearer_for_api_key_only, None)
            .expect_err("bearer must be rejected for an API-key-only provider");
        assert!(matches!(
            kind_error,
            EggpoolError::UnsupportedCredentialKind
        ));

        let mut endpoint_for_fixed = generic_request("mistral");
        endpoint_for_fixed.endpoint = Some("https://mistral.example/v1".to_string());
        assert!(matches!(
            normalize_generic(&endpoint_for_fixed, None),
            Err(EggpoolError::InvalidEndpoint(_))
        ));

        let mut missing_endpoint = generic_request("custom");
        missing_endpoint.tls_policy = Some(ProviderTlsPolicy::Disabled);
        assert!(matches!(
            normalize_generic(&missing_endpoint, None),
            Err(EggpoolError::InvalidEndpoint(_))
        ));

        let secret_leak = normalize_generic(&generic_request("azure"), None)
            .expect_err("azure without an endpoint must fail");
        assert!(!format!("{secret_leak:?}").contains("generic-test-key"));

        let mut missing_credential = generic_request("openai");
        missing_credential.credential = None;
        assert!(matches!(
            normalize_generic(&missing_credential, None),
            Err(EggpoolError::CredentialRequired)
        ));

        let mut malformed_custom = generic_request("custom");
        malformed_custom.credential = None;
        malformed_custom.endpoint = Some("ftp://local.example/v1".to_string());
        assert!(matches!(
            normalize_generic(&malformed_custom, None),
            Err(EggpoolError::InvalidEndpoint(_))
        ));
    }
    #[test]
    fn direct_probe_error_mapping_is_bounded() {
        use codegg_providers::ProviderError;
        assert_eq!(
            map_provider_error_reason(&ProviderError::Auth("x".to_string())),
            ProbeReason::AuthenticationFailed
        );
        assert_eq!(
            map_provider_error_reason(&ProviderError::Timeout("x".to_string())),
            ProbeReason::Timeout
        );
        assert_eq!(
            map_provider_error_reason(&ProviderError::RateLimit),
            ProbeReason::UnsupportedApi
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rotation_uses_the_connection_credential_namespace() {
        use codegg_core::identity::ProviderConnectionId;

        let _master = MasterKeyGuard::new("generic-rotation-namespace-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));

        let body = r#"{"data":[{"id":"rot-model"}]}"#.to_string();
        let (host, server) = fake_status_server(200, body, Duration::ZERO);
        let mut create_request = generic_request("custom");
        create_request.endpoint = Some(host);
        create_request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        create_request.credential_kind = ProviderCredentialKind::Bearer;
        let created = provisioner
            .create_connection(create_request)
            .await
            .expect("custom provision succeeds");
        server.join().expect("fake server joins");
        assert_eq!(created.connection.provider_kind, "openai_compatible");
        let connection_id = ProviderConnectionId::parse(&created.connection.id).unwrap();

        // Endpoint-only rotation resolves the stored credential in the connection's own namespace.
        let (rotated_host, rotated_server) = fake_status_server(
            200,
            r#"{"data":[{"id":"rot-model"}]}"#.to_string(),
            Duration::ZERO,
        );
        let status = provisioner
            .rotate(
                "rotation-namespace",
                &connection_id,
                created.connection.revision,
                ConnectionRotateChange::EndpointOnly {
                    endpoint: rotated_host,
                    tls_policy: "disabled".to_owned(),
                    display_name: None,
                },
                SecretInputRef::new("unused-rotation-handle").unwrap(),
                false,
            )
            .await
            .expect("endpoint-only rotation succeeds");
        rotated_server.join().expect("rotation fake server joins");

        assert_eq!(status.state, "committed");
        let records = credential_store.list();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].provider_id, "custom");
    }

    // Catalog reachability and credential verification are separate facts.

    /// Read the durable credential verdict for a connection revision.
    async fn credential_status_of(
        pool: &sqlx::SqlitePool,
        connection_id: &str,
        revision: u64,
    ) -> Option<String> {
        sqlx::query_scalar::<_, String>(
            "SELECT credential_status FROM provider_connection_health \
             WHERE connection_id = ? AND revision = ?",
        )
        .bind(connection_id)
        .bind(i64::try_from(revision).unwrap_or(i64::MAX))
        .fetch_optional(pool)
        .await
        .expect("credential status row")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn connection_summary_carries_a_bounded_masked_credential_tail() {
        // Two connections can share a display name and differ by key; a hint is at most four
        // trailing characters, computed daemon-side and never logged.
        let _master = MasterKeyGuard::new("summary-credential-hint-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("provision succeeds");
        server.join().expect("fake server joins");

        let secret = "test-key";
        let summary = provisioner
            .list()
            .await
            .expect("connection list renders")
            .into_iter()
            .find(|connection| connection.id == result.connection.id)
            .expect("the provisioned connection is listed");

        let hint = summary
            .credential_hint
            .clone()
            .expect("a bound credential hints");
        assert_eq!(hint, "…-key");
        assert_eq!(
            hint.trim_start_matches('\u{2026}').chars().count(),
            codegg_providers::CREDENTIAL_HINT_TAIL_LEN
        );
        assert!(
            !storage_rows_contain(&pool, secret).await,
            "the plaintext must never reach a durable row"
        );
        let wire = serde_json::to_string(&summary).expect("summary serializes");
        assert!(wire.contains("credential_hint"));
        assert!(
            !wire.contains(secret),
            "only the bounded tail may cross the wire, never the key"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn connection_summary_omits_the_hint_without_a_credential_binding() {
        let _master = MasterKeyGuard::new("summary-no-hint-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_eggpool(Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store.clone()));
        let result = provisioner
            .create(request(&host))
            .await
            .expect("provision succeeds");
        server.join().expect("fake server joins");

        // The row is a projection of the file, so model an unusable binding by removing the
        // credential record the reconcile pass would have written.
        let account_id = result.connection.id.to_string();
        let record = credential_store
            .list()
            .into_iter()
            .find(|record| record.account_id.as_deref() == Some(account_id.as_str()))
            .expect("the provisioned credential is in the store");
        credential_store
            .remove(&record.provider_id, record.account_id.as_deref())
            .expect("remove the credential record");
        let summary = provisioner
            .list()
            .await
            .expect("connection list renders without a binding")
            .into_iter()
            .find(|connection| connection.id == result.connection.id)
            .expect("the provisioned connection is listed");

        assert_eq!(summary.credential_hint, None, "no binding means no hint");
        let wire = serde_json::to_string(&summary).expect("summary serializes");
        assert!(
            !wire.contains("credential_hint"),
            "an absent hint must be omitted from the wire, not sent as null or empty"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn static_catalog_connection_is_never_reported_as_verified() {
        // `openai` catalog discovery proves only catalog reachability; serve it locally and
        // assert the credential axis is unknown, never verified.
        let _master = MasterKeyGuard::new("m010-static-catalog-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let body = r#"{"data":[{"id":"model-a","name":"Model A"}]}"#.to_string();
        let (host, server) = fake_status_server(200, body, Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));

        let mut request = generic_request("openai");
        request.endpoint = Some(host);
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        let result = provisioner
            .create_connection(request)
            .await
            .expect("static-catalog provision succeeds");
        server.join().expect("fake server joins");
        let health = result
            .connection
            .health
            .as_ref()
            .expect("provisioning records health");

        assert_eq!(health.status, "healthy");
        assert_eq!(
            health.credential_status.as_deref(),
            Some("unverified"),
            "catalog discovery must not verify a credential"
        );
        assert_ne!(health.credential_status.as_deref(), Some("verified"));
        assert_eq!(
            credential_status_of(&pool, &result.connection.id, result.connection.revision).await,
            Some("unverified".to_string())
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn accepted_completion_is_the_only_thing_that_verifies_the_credential() {
        // `custom` needs a bounded completion; catalog 2xx alone proves nothing.
        let _master = MasterKeyGuard::new("m010-verified-completion-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_status_server(
            200,
            r#"{"data":[{"id":"custom-model"}]}"#.to_string(),
            Duration::ZERO,
        );
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));

        let mut request = generic_request("custom");
        request.endpoint = Some(host.clone());
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        request.credential_kind = ProviderCredentialKind::Bearer;
        let result = provisioner
            .create_connection(request)
            .await
            .expect("compatible provision succeeds");
        let raw = server.join().expect("fake server joins");

        assert!(
            raw.contains("/models"),
            "the catalog request must still be made"
        );
        assert!(
            raw.contains("/chat/completions"),
            "verification must spend a real completion, not a metadata read"
        );
        assert_eq!(
            result
                .connection
                .health
                .as_ref()
                .and_then(|health| health.credential_status.as_deref()),
            Some("verified"),
            "an accepted completion is genuine positive credential evidence"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_catalog_that_answers_any_key_never_verifies_the_credential() {
        // Real OpenCode Go answers 200 to `/models` without auth; provisioning must refuse
        // a key that fails completions rather than record `verified`.
        let _master = MasterKeyGuard::new("m010-catalog-is-not-credential-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_catalog_ok_completion_forbidden(
            r#"{"data":[{"id":"opencode-go-model"}]}"#.to_string(),
        );
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));

        let mut request = generic_request("custom");
        request.endpoint = Some(host);
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        request.credential_kind = ProviderCredentialKind::Bearer;
        let error = provisioner
            .create_connection(request)
            .await
            .expect_err("a completion-rejected credential must not provision");
        let raw = server.join().expect("fake server joins");

        assert!(
            raw.contains("/models"),
            "the catalog endpoint really did answer 200"
        );
        assert!(
            raw.contains("/chat/completions"),
            "the rejection has to come from a real completion"
        );
        assert!(
            matches!(
                error,
                EggpoolError::Probe(ProbeReason::AuthenticationFailed)
            ),
            "a completion-level 401/403 must surface as a credential failure, got {error:?}"
        );
        let verified: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connection_health WHERE credential_status = 'verified'",
        )
        .fetch_one(&pool)
        .await
        .expect("verified count");
        assert_eq!(
            verified, 0,
            "a catalog 2xx must never persist as a verified credential"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_empty_catalog_never_claims_a_verified_credential() {
        // Empty catalog has nothing to verify; honest verdict is unverified.
        let _master = MasterKeyGuard::new("m010-empty-catalog-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) = fake_status_server(200, r#"{"data":[]}"#.to_string(), Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));

        let mut request = generic_request("custom");
        request.endpoint = Some(host);
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        request.credential_kind = ProviderCredentialKind::Bearer;
        let error = provisioner
            .create_connection(request)
            .await
            .expect_err("an empty catalog must not provision");
        server.join().expect("fake server joins");

        assert!(
            matches!(error, EggpoolError::Probe(ProbeReason::EmptyCatalog)),
            "an empty catalog is a catalog fact, got {error:?}"
        );
        assert_eq!(
            pick_verification_model(Some("openai_compatible"), &[]),
            None
        );
        let verified: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connection_health WHERE credential_status = 'verified'",
        )
        .fetch_one(&pool)
        .await
        .expect("verified count");
        assert_eq!(verified, 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rejected_credential_fails_provisioning_without_a_health_row() {
        // A typed 401 from the authenticated probe must fail and leave no durable verified verdict.
        let _master = MasterKeyGuard::new("m010-rejected-credential-master");
        let directory = tempdir().expect("credential tempdir");
        let credential_store = Arc::new(
            codegg_providers::CredentialStore::at_path(directory.path().join("credentials.json"))
                .expect("credential store"),
        );
        let pool = migrated_pool().await;
        let (host, server) =
            fake_status_server(403, r#"{"error":"forbidden"}"#.to_string(), Duration::ZERO);
        let provisioner =
            EggpoolProvisioner::with_credential_store(pool.clone(), Some(credential_store));

        let mut request = generic_request("custom");
        request.endpoint = Some(host);
        request.tls_policy = Some(ProviderTlsPolicy::Disabled);
        request.credential_kind = ProviderCredentialKind::Bearer;
        let error = provisioner
            .create_connection(request)
            .await
            .expect_err("rejected credential must fail provisioning");
        server.join().expect("fake server joins");

        assert!(matches!(
            error,
            EggpoolError::Probe(ProbeReason::AuthenticationFailed)
        ));
        let verified: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provider_connection_health WHERE credential_status = 'verified'",
        )
        .fetch_one(&pool)
        .await
        .expect("verified count");
        assert_eq!(
            verified, 0,
            "a rejected credential must never persist as verified"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn inference_outcome_promotes_and_demotes_within_one_revision() {
        // Real inference is the first authenticated signal a catalog-only connection produces.
        let _master = MasterKeyGuard::new("m010-inference-feedback-master");
        let pool = migrated_pool().await;
        sqlx::query(
            "INSERT INTO provider_connections (id, provider_kind, display_name, endpoint, tls_policy, scope_kind, scope_ref, secret_ref, secret_provider_ref, secret_account_ref, state, revision, time_created, time_updated) \
             VALUES ('conn-1', 'openai', 'OpenAI', 'https://api.openai.com/v1', 'system', 'personal', 'local-user', 'sr', 'openai', 'acct', 'active', 1, 0, 0)",
        )
        .execute(&pool)
        .await
        .expect("connection row");
        sqlx::query(
            "INSERT INTO provider_connection_health (connection_id, revision, status, credential_status, duration_ms, checked_at) \
             VALUES ('conn-1', 1, 'healthy', 'unverified', 5, 0)",
        )
        .execute(&pool)
        .await
        .expect("health row");

        let reporter =
            super::super::provider_qualification::ProviderConnectionCredentialReporter::new(
                pool.clone(),
                Arc::from("conn-1"),
                1,
            );

        // 1. An inconclusive (transient) outcome writes nothing at all.
        assert!(
            !reporter
                .record(
                    super::super::provider_qualification::InferenceCredentialOutcome::Inconclusive
                )
                .await
        );
        assert_eq!(
            credential_status_of(&pool, "conn-1", 1).await,
            Some("unverified".to_string()),
            "a transient failure must not move the credential axis"
        );

        // 2. An authenticated success establishes verified.
        assert!(
            reporter
                .record(
                    super::super::provider_qualification::InferenceCredentialOutcome::Authenticated
                )
                .await
        );
        assert_eq!(
            credential_status_of(&pool, "conn-1", 1).await,
            Some("verified".to_string())
        );

        // 3. A later genuine 401/403 for the same revision marks it rejected.
        assert!(reporter
            .record(
                super::super::provider_qualification::InferenceCredentialOutcome::AuthenticationFailed
            )
            .await);
        assert_eq!(
            credential_status_of(&pool, "conn-1", 1).await,
            Some("authentication_failed".to_string())
        );
        let reason: Option<String> = sqlx::query_scalar(
            "SELECT reason_code FROM provider_connection_health WHERE connection_id = 'conn-1'",
        )
        .fetch_one(&pool)
        .await
        .expect("reason code");
        assert_eq!(reason.as_deref(), Some("credential_authentication_failed"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn inference_outcome_for_a_stale_revision_is_discarded() {
        // A verdict describes one credential; a late turn must not mark a rotated credential bad.
        let _master = MasterKeyGuard::new("m010-stale-revision-master");
        let pool = migrated_pool().await;
        sqlx::query(
            "INSERT INTO provider_connection_health (connection_id, revision, status, credential_status, duration_ms, checked_at) \
             VALUES ('conn-2', 2, 'healthy', 'unverified', 5, 0)",
        )
        .execute(&pool)
        .await
        .expect("health row");

        let stale = super::super::provider_qualification::ProviderConnectionCredentialReporter::new(
            pool.clone(),
            Arc::from("conn-2"),
            1,
        );
        assert!(
            !stale
                .record(
                    super::super::provider_qualification::InferenceCredentialOutcome::AuthenticationFailed
                )
                .await,
            "a verdict for revision 1 must not match revision 2"
        );
        assert_eq!(
            credential_status_of(&pool, "conn-2", 2).await,
            Some("unverified".to_string())
        );

        let current =
            super::super::provider_qualification::ProviderConnectionCredentialReporter::new(
                pool.clone(),
                Arc::from("conn-2"),
                2,
            );
        assert!(
            current
                .record(
                    super::super::provider_qualification::InferenceCredentialOutcome::Authenticated
                )
                .await
        );
        assert_eq!(
            credential_status_of(&pool, "conn-2", 2).await,
            Some("verified".to_string())
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn legacy_health_rows_migrate_to_the_conservative_unverified_axis() {
        // Pre-credential-axis rows have no authenticated evidence and land on `unverified`.
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory pool");
        // Build the pre-v69 shape: the original table without credential_status.
        sqlx::query(
            "CREATE TABLE provider_connection_health (
                connection_id TEXT PRIMARY KEY,
                revision INTEGER NOT NULL CHECK (revision > 0),
                status TEXT NOT NULL CHECK (status IN ('healthy', 'unhealthy')),
                reason_code TEXT,
                duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
                checked_at INTEGER NOT NULL,
                catalog_revision TEXT
            )",
        )
        .execute(&pool)
        .await
        .expect("legacy health table");
        sqlx::query(
            "INSERT INTO provider_connection_health (connection_id, revision, status, duration_ms, checked_at, catalog_revision) \
             VALUES ('legacy-1', 1, 'healthy', 12, 0, 'digest')",
        )
        .execute(&pool)
        .await
        .expect("legacy row");

        sqlx::query(
            "ALTER TABLE provider_connection_health ADD COLUMN credential_status TEXT NOT NULL \
             DEFAULT 'unverified' CHECK (credential_status IN \
             ('verified', 'unverified', 'authentication_failed', 'no_credential_required'))",
        )
        .execute(&pool)
        .await
        .expect("v69 add column");

        let migrated: String =
            sqlx::query_scalar("SELECT credential_status FROM provider_connection_health WHERE connection_id = 'legacy-1'")
                .fetch_one(&pool)
                .await
                .expect("migrated legacy row");
        assert_eq!(migrated, "unverified");

        // The CHECK constraint rejects a value outside the typed contract.
        let rejected = sqlx::query(
            "UPDATE provider_connection_health SET credential_status = 'healthy' WHERE connection_id = 'legacy-1'",
        )
        .execute(&pool)
        .await;
        assert!(
            rejected.is_err(),
            "credential_status must reject values outside the typed contract"
        );
    }
}
