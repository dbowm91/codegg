//! Secret-safe provider connection descriptors and lazy construction.
//!
//! A connection descriptor contains provider metadata and an opaque reference
//! to a record in [`CredentialStore`].  It deliberately never contains a
//! resolved secret.  The existing provider registration functions continue to
//! own environment/config compatibility; this module is the daemon-facing
//! seam for persisted connections.

use crate::auth_types::{
    Credential, CredentialCapability, CredentialKind, CredentialStore, StoredCredentialRecord,
};
use crate::Provider;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use thiserror::Error;
use url::Url;

/// An opaque reference to an existing encrypted credential-store record.
///
/// `account_id` is matched exactly.  In particular, resolution never falls
/// back from one account to another account or to a provider-wide record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct SecretRef {
    pub provider_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
}

impl SecretRef {
    pub fn new(provider_id: impl Into<String>, account_id: Option<String>) -> Self {
        Self {
            provider_id: provider_id.into(),
            account_id,
        }
    }

    pub fn provider(provider_id: impl Into<String>) -> Self {
        Self::new(provider_id, None::<String>)
    }
}

/// Provider implementation requested by a persisted connection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProviderKind {
    #[serde(rename = "openai")]
    OpenAi,
    Anthropic,
    Google,
    #[serde(rename = "azure_openai")]
    AzureOpenAi,
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible {
        provider_id: String,
    },
}

impl ProviderKind {
    fn implementation_id(&self) -> &str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
            Self::AzureOpenAi => "azure",
            Self::OpenAiCompatible { provider_id } => provider_id,
        }
    }

    fn default_name(&self) -> &str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Google => "Google",
            Self::AzureOpenAi => "Azure OpenAI",
            Self::OpenAiCompatible { provider_id } => provider_id,
        }
    }
}

/// Capability for one durable [`ProviderKind`], consistent with the
/// registration matrix in `crate::provider_core::credential_capability_for`.
///
/// Native `OpenAi`/`Anthropic`/`Google`/`AzureOpenAi` connections keep the
/// static API-key contract (`ApiKeyOnly`). `OpenAiCompatible` connections
/// report the setup-catalog capability for their provider ID so specialized
/// durable builders (MiniMax, OpenRouter, Zen) stay `ApiKeyOnly` while
/// ordinary compatible transports accept either kind (`ApiKeyOrBearer`) and
/// preserve it through `OpenAiCompatibleProvider::simple_with_credential`.
/// Unknown preset IDs keep the historical `ApiKeyOrBearer` compatible
/// default so ad-hoc gateways remain buildable.
pub fn capability_for_provider_kind(kind: &ProviderKind) -> CredentialCapability {
    match kind {
        ProviderKind::OpenAiCompatible { provider_id } => {
            crate::setup_catalog::setup_definition(provider_id)
                .map(|definition| definition.credential_capability)
                .unwrap_or(CredentialCapability::ApiKeyOrBearer)
        }
        ProviderKind::OpenAi
        | ProviderKind::Anthropic
        | ProviderKind::Google
        | ProviderKind::AzureOpenAi => CredentialCapability::ApiKeyOnly,
    }
}

/// Pre-commit rotation guard: returns `Ok(())` when a stored record's kind is
/// accepted by the target connection kind, or a typed
/// [`ConnectionError::UnsupportedCredentialKind`] otherwise.
///
/// Callers must invoke this before overwriting the existing store binding so
/// an incompatible rotation fails before commit and leaves the old
/// credential/runtime valid.
pub fn validate_rotation_kind(
    kind: &ProviderKind,
    record_kind: CredentialKind,
) -> Result<(), ConnectionError> {
    let capability = capability_for_provider_kind(kind);
    if capability.accepts(record_kind) {
        Ok(())
    } else {
        Err(ConnectionError::UnsupportedCredentialKind {
            provider_id: kind.implementation_id().to_string(),
            kind: record_kind,
        })
    }
}

/// Secret-free metadata persisted by the daemon for one provider connection.
///
/// `connection_id` identifies the configured connection and is intentionally
/// distinct from the provider implementation ID used by [`Provider::id`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderConnectionDescriptor {
    pub connection_id: String,
    pub provider: ProviderKind,
    pub secret_ref: SecretRef,
    /// Optional provider endpoint.  Query strings and fragments are rejected
    /// because endpoint metadata must not become a secret-bearing URL.
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

impl ProviderConnectionDescriptor {
    pub fn new(
        connection_id: impl Into<String>,
        provider: ProviderKind,
        secret_ref: SecretRef,
    ) -> Self {
        Self {
            connection_id: connection_id.into(),
            provider,
            secret_ref,
            base_url: None,
            display_name: None,
        }
    }

    pub fn openai(connection_id: impl Into<String>, secret_ref: SecretRef) -> Self {
        Self::new(connection_id, ProviderKind::OpenAi, secret_ref)
    }

    pub fn anthropic(connection_id: impl Into<String>, secret_ref: SecretRef) -> Self {
        Self::new(connection_id, ProviderKind::Anthropic, secret_ref)
    }

    pub fn openai_compatible(
        connection_id: impl Into<String>,
        provider_id: impl Into<String>,
        secret_ref: SecretRef,
        base_url: impl Into<String>,
    ) -> Self {
        let mut descriptor = Self::new(
            connection_id,
            ProviderKind::OpenAiCompatible {
                provider_id: provider_id.into(),
            },
            secret_ref,
        );
        descriptor.base_url = Some(base_url.into());
        descriptor
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    pub fn with_display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = Some(display_name.into());
        self
    }

    pub fn validate(&self) -> Result<(), ConnectionError> {
        if self.connection_id.trim().is_empty() {
            return Err(ConnectionError::InvalidDescriptor(
                "connection_id must not be empty".to_string(),
            ));
        }
        if self.secret_ref.provider_id.trim().is_empty() {
            return Err(ConnectionError::InvalidDescriptor(
                "secret_ref.provider_id must not be empty".to_string(),
            ));
        }
        if let ProviderKind::OpenAiCompatible { provider_id } = &self.provider {
            if provider_id.trim().is_empty() {
                return Err(ConnectionError::InvalidDescriptor(
                    "openai-compatible provider_id must not be empty".to_string(),
                ));
            }
            if self
                .base_url
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Err(ConnectionError::InvalidDescriptor(
                    "openai-compatible connections require base_url".to_string(),
                ));
            }
        }
        if let Some(base_url) = self.base_url.as_deref() {
            validate_base_url(base_url)?;
        }
        Ok(())
    }
}

/// Compatibility name for callers that use the shorter descriptor term.
pub type ConnectionDescriptor = ProviderConnectionDescriptor;
/// Compatibility name matching the domain terminology in the connection plan.
pub type ProviderConnection = ProviderConnectionDescriptor;
/// Compatibility name for provider-kind fields in older manager code.
pub type ConnectionKind = ProviderKind;
/// Compatibility name for secret-reference fields in older manager code.
pub type SecretReference = SecretRef;

fn validate_base_url(value: &str) -> Result<(), ConnectionError> {
    let url = Url::parse(value).map_err(|_| {
        ConnectionError::InvalidDescriptor("base_url must be a valid URL".to_string())
    })?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(ConnectionError::InvalidDescriptor(
            "base_url must use http or https and include a host".to_string(),
        ));
    }
    if url.username() != "" || url.password().is_some() || url.query().is_some() {
        return Err(ConnectionError::InvalidDescriptor(
            "base_url must not contain userinfo or a query string".to_string(),
        ));
    }
    if url.fragment().is_some() {
        return Err(ConnectionError::InvalidDescriptor(
            "base_url must not contain a fragment".to_string(),
        ));
    }
    Ok(())
}

/// Errors returned while resolving a [`SecretRef`].
#[derive(Debug, Error)]
pub enum SecretResolutionError {
    #[error("credential missing for provider '{provider_id}'{account}")]
    Missing {
        provider_id: String,
        account: AccountDescription,
    },
    #[error("credential expired for provider '{provider_id}'{account}")]
    Expired {
        provider_id: String,
        account: AccountDescription,
    },
    #[error("master key missing while resolving credential for provider '{provider_id}'")]
    MasterKeyMissing { provider_id: String },
    #[error("credential store error: {0}")]
    Store(#[source] crate::auth_types::AuthError),
}

/// Redacted account context used in secret-resolution diagnostics.
#[derive(Debug, Clone)]
pub struct AccountDescription(Option<String>);

impl fmt::Display for AccountDescription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.as_deref() {
            Some(account_id) => write!(f, " for account '{account_id}'"),
            None => Ok(()),
        }
    }
}

/// Source-independent credential lookup seam for a daemon connection manager.
pub trait SecretResolver: Send + Sync {
    fn resolve(&self, secret_ref: &SecretRef) -> Result<Credential, SecretResolutionError>;
}

/// Resolves secret references through the existing encrypted credential store.
///
/// The adapter performs metadata checks before decrypting and requires a
/// configured master key for an existing record.  It does not expose the store
/// records or provide a provider/account fallback path.
#[derive(Clone)]
pub struct CredentialStoreAdapter {
    store: Arc<CredentialStore>,
}

impl CredentialStoreAdapter {
    pub fn new(store: Arc<CredentialStore>) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &Arc<CredentialStore> {
        &self.store
    }
}

impl SecretResolver for CredentialStoreAdapter {
    fn resolve(&self, secret_ref: &SecretRef) -> Result<Credential, SecretResolutionError> {
        let record = self
            .store
            .list()
            .into_iter()
            .find(|record| matches_secret_ref(record, secret_ref))
            .ok_or_else(|| SecretResolutionError::Missing {
                provider_id: secret_ref.provider_id.clone(),
                account: AccountDescription(secret_ref.account_id.clone()),
            })?;

        let refreshable_oauth = record.encrypted_oauth.is_some();
        if !refreshable_oauth
            && record
                .expires_at
                .is_some_and(|expires_at| expires_at <= Utc::now())
        {
            return Err(SecretResolutionError::Expired {
                provider_id: secret_ref.provider_id.clone(),
                account: AccountDescription(secret_ref.account_id.clone()),
            });
        }

        if codegg_config::encryption::get_master_key().is_none() {
            return Err(SecretResolutionError::MasterKeyMissing {
                provider_id: secret_ref.provider_id.clone(),
            });
        }

        let credential = self
            .store
            .get_credential(&secret_ref.provider_id, secret_ref.account_id.as_deref())
            .map_err(SecretResolutionError::Store)?
            .ok_or_else(|| SecretResolutionError::Missing {
                provider_id: secret_ref.provider_id.clone(),
                account: AccountDescription(secret_ref.account_id.clone()),
            })?;
        if credential.oauth.is_none()
            && credential
                .expires_at
                .is_some_and(|expires_at| expires_at <= Utc::now())
        {
            return Err(SecretResolutionError::Expired {
                provider_id: secret_ref.provider_id.clone(),
                account: AccountDescription(secret_ref.account_id.clone()),
            });
        }

        Ok(credential)
    }
}

/// Compatibility name for the store-backed secret resolver.
pub type CredentialStoreSecretResolver = CredentialStoreAdapter;
/// Compatibility name for code that models the adapter as a resolver.
pub use SecretResolver as CredentialResolver;

/// Errors returned when a persisted connection cannot be constructed.
#[derive(Debug, Error)]
pub enum ConnectionError {
    #[error("invalid provider connection descriptor: {0}")]
    InvalidDescriptor(String),
    #[error("connection credential unavailable: {0}")]
    Credential(#[from] SecretResolutionError),
    #[error("credential kind '{kind:?}' is not supported by provider '{provider_id}'")]
    UnsupportedCredentialKind {
        provider_id: String,
        kind: CredentialKind,
    },
}

/// A daemon-facing provider construction seam.
pub trait ProviderFactory: Send + Sync {
    fn build(
        &self,
        descriptor: &ProviderConnectionDescriptor,
    ) -> Result<Box<dyn Provider>, ConnectionError>;
}

/// Default factory backed by a pluggable secret resolver.
///
/// Creating this factory is side-effect free.  Credential lookup, decryption,
/// HTTP client construction, and provider construction happen only in
/// [`ProviderFactory::build`].
pub struct ProviderConnectionFactory {
    resolver: Arc<dyn SecretResolver>,
    /// Test-support origin override, applied per constructed provider
    /// instance. `None` in every production build; see
    /// [`crate::opencode_go`] for the seam's constraints.
    #[cfg(any(test, feature = "capture-test-support"))]
    capture_base: Option<String>,
}

impl ProviderConnectionFactory {
    pub fn new(resolver: Arc<dyn SecretResolver>) -> Self {
        Self {
            resolver,
            #[cfg(any(test, feature = "capture-test-support"))]
            capture_base: None,
        }
    }

    pub fn from_store(store: Arc<CredentialStore>) -> Self {
        Self::new(Arc::new(CredentialStoreAdapter::new(store)))
    }

    /// Test-support: redirect only the capture origin for providers this
    /// factory constructs from here on. Scoped to this factory instance, so
    /// concurrent tests cannot observe each other's origin, and absent from
    /// production builds.
    #[cfg(any(test, feature = "capture-test-support"))]
    pub fn with_test_capture_base(mut self, base: &str) -> Self {
        self.capture_base = Some(base.trim_end_matches('/').to_string());
        self
    }
}

impl ProviderFactory for ProviderConnectionFactory {
    fn build(
        &self,
        descriptor: &ProviderConnectionDescriptor,
    ) -> Result<Box<dyn Provider>, ConnectionError> {
        descriptor.validate()?;
        let provider_id = descriptor.provider.implementation_id().to_string();
        let credential = match self.resolver.resolve(&descriptor.secret_ref) {
            Ok(credential) => credential,
            Err(SecretResolutionError::Missing { .. })
                if credential_is_optional(descriptor, &provider_id) =>
            {
                Credential::api_key(String::new())
            }
            Err(error) => return Err(error.into()),
        };
        let name = descriptor
            .display_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| descriptor.provider.default_name());

        // Test-support: the only construction path that differs from the
        // production one, and only in the capture origin.
        #[cfg(any(test, feature = "capture-test-support"))]
        if let Some(base) = &self.capture_base {
            if provider_id == crate::opencode_go::PROVIDER_ID {
                return crate::setup_catalog::build_opencode_go_with_capture_base(
                    &provider_id,
                    credential,
                    base,
                );
            }
        }

        // The setup catalog owns durable construction policy: native,
        // specialized (custom headers/requests), and generic compatible
        // builders all dispatch from one place so startup registration and
        // durable connections cannot drift.
        crate::setup_catalog::build_durable_provider(
            &provider_id,
            credential,
            descriptor.base_url.as_deref(),
            name,
        )
    }
}

fn credential_is_optional(
    descriptor: &ProviderConnectionDescriptor,
    implementation_id: &str,
) -> bool {
    let optional = |id: &str| {
        crate::setup_catalog::setup_definition(id)
            .is_some_and(|definition| !definition.credential_required)
    };
    optional(implementation_id) || optional(&descriptor.secret_ref.provider_id)
}

fn matches_secret_ref(record: &StoredCredentialRecord, secret_ref: &SecretRef) -> bool {
    record.provider_id == secret_ref.provider_id && record.account_id == secret_ref.account_id
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Duration};
    use std::sync::Mutex;
    use tempfile::tempdir;

    struct EnvGuard {
        _guard: std::sync::MutexGuard<'static, ()>,
        old_master: Option<String>,
        old_encryption: Option<String>,
        old_opencode: Option<String>,
        old_key_file: Option<String>,
    }

    impl EnvGuard {
        fn new() -> Self {
            let guard = crate::auth_types::test_support::lock_env();
            let old_master = std::env::var("CODEGG_MASTER_KEY").ok();
            let old_encryption = std::env::var("CODEGG_ENCRYPTION_KEY").ok();
            let old_opencode = std::env::var("OPENCODE_ENCRYPTION_KEY").ok();
            let old_key_file = std::env::var("CODEGG_MASTER_KEY_FILE").ok();
            std::env::remove_var("CODEGG_MASTER_KEY");
            std::env::remove_var("CODEGG_ENCRYPTION_KEY");
            std::env::remove_var("OPENCODE_ENCRYPTION_KEY");
            // Isolate the managed-key file so reads never observe the real
            // user key and writes never create it.
            std::env::set_var(
                "CODEGG_MASTER_KEY_FILE",
                std::env::temp_dir()
                    .join(format!(
                        "codegg-test-master-{}-{}.key",
                        std::process::id(),
                        uuid::Uuid::new_v4()
                    ))
                    .to_string_lossy()
                    .to_string(),
            );
            Self {
                _guard: guard,
                old_master,
                old_encryption,
                old_opencode,
                old_key_file,
            }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            restore_env("CODEGG_MASTER_KEY", self.old_master.take());
            restore_env("CODEGG_ENCRYPTION_KEY", self.old_encryption.take());
            restore_env("OPENCODE_ENCRYPTION_KEY", self.old_opencode.take());
            restore_env("CODEGG_MASTER_KEY_FILE", self.old_key_file.take());
        }
    }

    fn restore_env(name: &str, value: Option<String>) {
        if let Some(value) = value {
            std::env::set_var(name, value);
        } else {
            std::env::remove_var(name);
        }
    }

    fn stored_adapter(
        expires_at: Option<DateTime<Utc>>,
    ) -> (tempfile::TempDir, CredentialStoreAdapter) {
        let dir = tempdir().expect("tempdir");
        let store =
            Arc::new(CredentialStore::at_path(dir.path().join("credentials.json")).expect("store"));
        std::env::set_var("CODEGG_MASTER_KEY", "connection-test-master");
        store
            .put(
                "openai",
                Some("work"),
                CredentialKind::ApiKey,
                "connection-secret",
                expires_at,
                vec![],
            )
            .expect("put credential");
        std::env::remove_var("CODEGG_MASTER_KEY");
        (dir, CredentialStoreAdapter::new(store))
    }

    #[test]
    fn missing_account_is_explicit_and_does_not_fallback() {
        let _env = EnvGuard::new();
        let (_dir, adapter) = stored_adapter(None);
        let error = adapter
            .resolve(&SecretRef::new("openai", Some("personal".to_string())))
            .unwrap_err();
        assert!(matches!(error, SecretResolutionError::Missing { .. }));
    }

    #[test]
    fn expired_credential_is_reported_before_decryption() {
        let _env = EnvGuard::new();
        let (_dir, adapter) = stored_adapter(Some(Utc::now() - Duration::minutes(1)));
        let error = adapter
            .resolve(&SecretRef::new("openai", Some("work".to_string())))
            .unwrap_err();
        assert!(matches!(error, SecretResolutionError::Expired { .. }));
    }

    #[test]
    fn existing_credential_requires_master_key() {
        let _env = EnvGuard::new();
        let (_dir, adapter) = stored_adapter(None);
        let error = adapter
            .resolve(&SecretRef::new("openai", Some("work".to_string())))
            .unwrap_err();
        assert!(matches!(
            error,
            SecretResolutionError::MasterKeyMissing { .. }
        ));
    }

    #[test]
    fn adapter_round_trip_preserves_kind_and_expiry_without_exposing_secret() {
        let _env = EnvGuard::new();
        let dir = tempdir().expect("tempdir");
        let store =
            Arc::new(CredentialStore::at_path(dir.path().join("credentials.json")).expect("store"));
        let expires_at = Utc::now() + Duration::hours(1);
        std::env::set_var("CODEGG_MASTER_KEY", "connection-test-master");
        store
            .put(
                "compatible",
                None,
                CredentialKind::BearerToken,
                "connection-secret",
                Some(expires_at),
                vec![],
            )
            .expect("put credential");
        let adapter = CredentialStoreAdapter::new(store);
        let credential = adapter
            .resolve(&SecretRef::provider("compatible"))
            .expect("resolve");
        assert_eq!(credential.kind, CredentialKind::BearerToken);
        assert_eq!(credential.expires_at, Some(expires_at));
        assert_eq!(credential.secret, "connection-secret");

        let serialized = serde_json::to_string(&ProviderConnectionDescriptor::new(
            "connection-1",
            ProviderKind::OpenAi,
            SecretRef::provider("openai"),
        ))
        .expect("serialize descriptor");
        assert!(!serialized.contains("connection-secret"));
        assert!(!serialized.contains("encrypted_secret"));
    }

    struct FakeResolver {
        calls: Mutex<usize>,
        credential: Credential,
    }

    impl SecretResolver for FakeResolver {
        fn resolve(&self, _secret_ref: &SecretRef) -> Result<Credential, SecretResolutionError> {
            *self.calls.lock().unwrap() += 1;
            Ok(self.credential.clone())
        }
    }

    #[test]
    fn factory_is_lazy_and_builds_native_and_compatible_providers() {
        let resolver = Arc::new(FakeResolver {
            calls: Mutex::new(0),
            credential: Credential::api_key("factory-secret"),
        });
        let factory = ProviderConnectionFactory::new(resolver.clone());
        assert_eq!(*resolver.calls.lock().unwrap(), 0);

        let openai = ProviderConnectionDescriptor::openai(
            "openai-connection",
            SecretRef::provider("openai"),
        );
        assert_eq!(factory.build(&openai).expect("openai").id(), "openai");

        let anthropic = ProviderConnectionDescriptor::anthropic(
            "anthropic-connection",
            SecretRef::provider("anthropic"),
        );
        assert_eq!(
            factory.build(&anthropic).expect("anthropic").id(),
            "anthropic"
        );

        let compatible = ProviderConnectionDescriptor::openai_compatible(
            "gateway-connection",
            "gateway",
            SecretRef::provider("gateway"),
            "https://gateway.example/v1",
        );
        assert_eq!(
            factory.build(&compatible).expect("compatible").id(),
            "gateway"
        );

        let google = ProviderConnectionDescriptor::new(
            "google-connection",
            ProviderKind::Google,
            SecretRef::provider("google"),
        );
        assert_eq!(factory.build(&google).expect("google").id(), "google");

        let azure = ProviderConnectionDescriptor::new(
            "azure-connection",
            ProviderKind::AzureOpenAi,
            SecretRef::provider("azure"),
        )
        .with_base_url("https://azure.example");
        assert_eq!(factory.build(&azure).expect("azure").id(), "azure");

        assert_eq!(*resolver.calls.lock().unwrap(), 5);
    }

    #[test]
    fn descriptor_validation_rejects_secret_bearing_endpoint_metadata() {
        let descriptor =
            ProviderConnectionDescriptor::openai("connection-1", SecretRef::provider("openai"))
                .with_base_url("https://api.example/v1?api_key=secret");
        let error = descriptor.validate().unwrap_err();
        assert!(matches!(error, ConnectionError::InvalidDescriptor(_)));
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn openai_and_anthropic_reject_bearer_tokens_like_existing_registration() {
        let resolver = Arc::new(FakeResolver {
            calls: Mutex::new(0),
            credential: Credential::bearer("token", None),
        });
        let factory = ProviderConnectionFactory::new(resolver);
        let descriptor =
            ProviderConnectionDescriptor::openai("connection-1", SecretRef::provider("openai"));
        let error = match factory.build(&descriptor) {
            Ok(_) => panic!("bearer token should be rejected"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            ConnectionError::UnsupportedCredentialKind { .. }
        ));
    }

    #[test]
    fn descriptor_json_is_stable_and_secret_free() {
        let descriptor = ProviderConnectionDescriptor::openai_compatible(
            "connection-1",
            "gateway",
            SecretRef::new("gateway", Some("work".to_string())),
            "https://gateway.example/v1",
        )
        .with_display_name("Gateway");
        let value: serde_json::Value = serde_json::to_value(descriptor).expect("serialize");
        assert_eq!(value["connection_id"], "connection-1");
        assert_eq!(value["provider"]["type"], "openai_compatible");
        assert_eq!(value["secret_ref"]["account_id"], "work");
        assert_eq!(value.as_object().unwrap().len(), 5);
        assert!(!value.to_string().contains("connection-secret"));
        assert!(!value.to_string().contains("encrypted_secret"));
    }

    // ---- Durable bearer capability tests ----

    #[test]
    fn capability_matrix_matches_registration_contract() {
        assert_eq!(
            capability_for_provider_kind(&ProviderKind::OpenAiCompatible {
                provider_id: "xai".to_string()
            }),
            CredentialCapability::ApiKeyOrBearer
        );
        for kind in [
            ProviderKind::OpenAi,
            ProviderKind::Anthropic,
            ProviderKind::Google,
            ProviderKind::AzureOpenAi,
        ] {
            assert_eq!(
                capability_for_provider_kind(&kind),
                CredentialCapability::ApiKeyOnly,
                "durable {kind:?} must be ApiKeyOnly"
            );
        }
        // Registration matrix agreement for representative ids.
        assert_eq!(
            capability_for_provider_kind(&ProviderKind::OpenAiCompatible {
                provider_id: "gateway".to_string()
            }),
            crate::provider_core::credential_capability_for("xai")
        );
    }

    #[test]
    fn compatible_connection_accepts_bearer_and_preserves_kind() {
        let resolver = Arc::new(FakeResolver {
            calls: Mutex::new(0),
            credential: Credential::bearer("m010-durable-bearer", None),
        });
        let factory = ProviderConnectionFactory::new(resolver);
        let descriptor = ProviderConnectionDescriptor::openai_compatible(
            "connection-bearer",
            "gateway",
            SecretRef::provider("gateway"),
            "https://gateway.example/v1",
        );
        let provider = factory.build(&descriptor).expect("compatible bearer");
        assert_eq!(provider.id(), "gateway");
    }

    #[test]
    fn incompatible_kinds_reject_bearer_before_network() {
        let resolver = Arc::new(FakeResolver {
            calls: Mutex::new(0),
            credential: Credential::bearer("m010-durable-bearer", None),
        });
        let factory = ProviderConnectionFactory::new(resolver);
        for descriptor in [
            ProviderConnectionDescriptor::anthropic(
                "c-anthropic",
                SecretRef::provider("anthropic"),
            ),
            ProviderConnectionDescriptor::openai("c-openai", SecretRef::provider("openai")),
            ProviderConnectionDescriptor::new(
                "c-google",
                ProviderKind::Google,
                SecretRef::provider("google"),
            ),
            ProviderConnectionDescriptor::new(
                "c-azure",
                ProviderKind::AzureOpenAi,
                SecretRef::provider("azure"),
            )
            .with_base_url("https://azure.example"),
        ] {
            let err = match factory.build(&descriptor) {
                Ok(_) => panic!("bearer must be rejected for {:?}", descriptor.provider),
                Err(err) => err,
            };
            assert!(
                matches!(err, ConnectionError::UnsupportedCredentialKind { .. }),
                "expected UnsupportedCredentialKind, got {err:?}"
            );
            assert!(!format!("{err}").contains("m010-durable-bearer"));
        }
    }

    #[test]
    fn rotation_guard_fails_before_commit_for_incompatible_kind() {
        // Compatible rotation passes.
        assert!(validate_rotation_kind(
            &ProviderKind::OpenAiCompatible {
                provider_id: "gateway".to_string()
            },
            CredentialKind::BearerToken
        )
        .is_ok());
        // Incompatible rotation fails before any store overwrite, leaving the
        // old credential valid. The error carries no secret.
        let err = validate_rotation_kind(&ProviderKind::Anthropic, CredentialKind::BearerToken)
            .expect_err("bearer rotation to anthropic must fail");
        assert!(matches!(
            err,
            ConnectionError::UnsupportedCredentialKind { .. }
        ));
    }

    #[test]
    fn bearer_resolves_after_store_reopen_for_compatible_connection() {
        let _env = EnvGuard::new();
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("credentials.json");
        let expires_at = Utc::now() + chrono::Duration::hours(2);
        std::env::set_var("CODEGG_MASTER_KEY", "m010-durable-reopen");
        {
            let store = Arc::new(CredentialStore::at_path(path.clone()).expect("store"));
            store
                .put(
                    "gateway",
                    Some("work"),
                    CredentialKind::BearerToken,
                    "m010-reopen-bearer",
                    Some(expires_at),
                    vec![],
                )
                .expect("put");
        }
        // Simulate restart: reopen the same file, resolve, and build.
        let reopened = Arc::new(CredentialStore::at_path(path).expect("reopen"));
        let factory = ProviderConnectionFactory::from_store(reopened);
        let descriptor = ProviderConnectionDescriptor::openai_compatible(
            "connection-reopen",
            "gateway",
            SecretRef::new("gateway", Some("work".to_string())),
            "https://gateway.example/v1",
        );
        let provider = factory.build(&descriptor).expect("rebuild after reopen");
        assert_eq!(provider.id(), "gateway");
    }

    #[test]
    fn in_flight_instance_retains_captured_credential_across_failed_rotation() {
        // Old runtime stays usable when a rotation to an incompatible kind
        // fails validation before commit: the captured Arc is untouched.
        let good = Arc::new(FakeResolver {
            calls: Mutex::new(0),
            credential: Credential::api_key("m010-good-key"),
        });
        let factory = ProviderConnectionFactory::new(good);
        let descriptor =
            ProviderConnectionDescriptor::openai("c-old", SecretRef::provider("openai"));
        let old_instance = factory.build(&descriptor).expect("old instance");
        assert_eq!(old_instance.id(), "openai");

        // Failed rotation attempt never replaces the captured instance.
        let bad = Arc::new(FakeResolver {
            calls: Mutex::new(0),
            credential: Credential::bearer("m010-bad-bearer", None),
        });
        let bad_factory = ProviderConnectionFactory::new(bad);
        assert!(bad_factory.build(&descriptor).is_err());
        // Old instance is still valid for in-flight work.
        assert_eq!(old_instance.id(), "openai");
    }
}
