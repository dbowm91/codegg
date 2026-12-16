//! Auth and credential types for provider authentication.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use thiserror::Error;

// --- AuthError ---

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("credential not found for provider '{0}'")]
    NotFound(String),

    #[error("credential expired for provider '{0}'")]
    Expired(String),

    /// Several usable records exist for one provider and nothing binds this
    /// lookup to one of them.
    ///
    /// The store keeps every record a rotation or `/connect` ever wrote, so a
    /// provider can hold an orphaned key beside the live one. Picking the
    /// first record would inherit on-disk insertion order and silently
    /// authenticate with a key the user replaced, so the choice is refused
    /// and every candidate is named instead. `candidates` is a
    /// comma-separated account-id list (or the literal `no-account` for a
    /// legacy account-less record); no secret is ever rendered here.
    #[error(
        "several credentials are stored for provider '{provider_id}' with no provider connection bound to one of them (accounts: {candidates}); bind one with /connect or remove the unused accounts"
    )]
    AmbiguousCredential {
        provider_id: String,
        candidates: String,
    },

    #[error(
        "no usable master key for new credential material; fresh installs bootstrap a managed key automatically, otherwise restore the historical CODEGG_MASTER_KEY (CODEGG_ENCRYPTION_KEY / OPENCODE_ENCRYPTION_KEY aliases) that encrypted the existing store; refusing to generate a replacement key over existing ciphertext"
    )]
    MasterKeyMissing,

    #[error("crypto error: {0}")]
    Crypto(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("auth mode '{0}' is recognized but not yet implemented in this build")]
    Unsupported(String),

    #[error("invalid auth configuration: {0}")]
    Invalid(String),

    #[error("external command '{command}' failed: {message}")]
    ExternalCommand { command: String, message: String },
}

impl From<crate::crypto::CryptoError> for AuthError {
    fn from(value: crate::crypto::CryptoError) -> Self {
        AuthError::Crypto(value.to_string())
    }
}

impl From<codegg_config::encryption::MasterKeyError> for AuthError {
    fn from(value: codegg_config::encryption::MasterKeyError) -> Self {
        match &value {
            codegg_config::encryption::MasterKeyError::MissingWithExistingCiphertext { .. } => {
                AuthError::MasterKeyMissing
            }
            codegg_config::encryption::MasterKeyError::Io(e) => {
                AuthError::Io(std::io::Error::new(e.kind(), value.to_string()))
            }
            _ => AuthError::Crypto(value.to_string()),
        }
    }
}

// --- CredentialKind ---

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    ApiKey,
    BearerToken,
}

// --- CredentialCapability ---
//
// Provider-registration capability describing which stored credential kinds a
// provider path can consume. Defined once in the auth owner so factories do
// not duplicate the classification per call site. See
// `crate::provider_core::credential_capability_for` for the built-in matrix.

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum CredentialCapability {
    /// Static API-key string only (e.g. `x-api-key` transports and all
    /// `String`-contract factories). Stored bearer records are rejected
    /// explicitly and never reinterpreted as API keys.
    #[default]
    ApiKeyOnly,
    /// Full `Credential` envelope; either an API key or a bearer token is
    /// accepted and the kind is preserved end-to-end.
    ApiKeyOrBearer,
    /// OAuth-backed bearer envelope only. Static API keys are rejected; the
    /// credential must carry an embedded OAuth binding.
    BearerOnly,
}

impl CredentialCapability {
    pub fn accepts(&self, kind: CredentialKind) -> bool {
        match self {
            CredentialCapability::ApiKeyOnly => kind == CredentialKind::ApiKey,
            CredentialCapability::ApiKeyOrBearer => true,
            CredentialCapability::BearerOnly => kind == CredentialKind::BearerToken,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            CredentialCapability::ApiKeyOnly => "api_key_only",
            CredentialCapability::ApiKeyOrBearer => "api_key_or_bearer",
            CredentialCapability::BearerOnly => "bearer_only",
        }
    }
}

/// Actionable diagnostic for an explicitly bound stored credential whose kind
/// the target provider path cannot consume. Contains no secret material.
pub fn incompatible_credential_message(
    provider_id: &str,
    kind: CredentialKind,
    capability: CredentialCapability,
) -> String {
    let kind_label = match kind {
        CredentialKind::ApiKey => "api-key",
        CredentialKind::BearerToken => "bearer",
    };
    let hint = match capability {
        CredentialCapability::BearerOnly => {
            "complete OAuth sign-in for this provider with /connect"
        }
        CredentialCapability::ApiKeyOnly | CredentialCapability::ApiKeyOrBearer => {
            "store an API-key credential for this provider/account"
        }
    };
    format!(
        "stored {kind_label} credential for provider '{provider_id}' is not supported by this provider path (capability: {}); {hint}",
        capability.as_str()
    )
}

// --- Credential ---

#[derive(Clone)]
pub struct Credential {
    pub kind: CredentialKind,
    pub secret: String,
    pub expires_at: Option<DateTime<Utc>>,
    /// Present for OAuth connections: refreshes and retries through the
    /// embedded eggpass-auth `TokenManager`.
    pub oauth: Option<std::sync::Arc<crate::oauth::OAuthBinding>>,
}

// Repo policy: never log secrets. The derived Debug would render the
// plaintext secret, so mask it explicitly.
impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credential")
            .field("kind", &self.kind)
            .field("secret", &mask_secret(&self.secret))
            .field("expires_at", &self.expires_at)
            .field(
                "oauth",
                &self
                    .oauth
                    .as_ref()
                    .map(|binding| binding.provider_id().to_string()),
            )
            .finish()
    }
}

impl Credential {
    pub fn api_key(secret: impl Into<String>) -> Self {
        Self {
            kind: CredentialKind::ApiKey,
            secret: secret.into(),
            expires_at: None,
            oauth: None,
        }
    }

    pub fn bearer(secret: impl Into<String>, expires_at: Option<DateTime<Utc>>) -> Self {
        Self {
            kind: CredentialKind::BearerToken,
            secret: secret.into(),
            expires_at,
            oauth: None,
        }
    }

    /// Build an OAuth-backed bearer credential from a stored binding and its
    /// current access token.
    pub fn oauth_bearer(
        secret: impl Into<String>,
        expires_at: Option<DateTime<Utc>>,
        binding: std::sync::Arc<crate::oauth::OAuthBinding>,
    ) -> Self {
        Self {
            kind: CredentialKind::BearerToken,
            secret: secret.into(),
            expires_at,
            oauth: Some(binding),
        }
    }

    /// True when this credential refreshes through an embedded OAuth binding.
    pub fn is_oauth(&self) -> bool {
        self.oauth.is_some()
    }

    pub fn authorization_header_value(&self) -> String {
        match self.kind {
            CredentialKind::ApiKey | CredentialKind::BearerToken => {
                format!("Bearer {}", self.secret)
            }
        }
    }
}

pub fn mask_secret(secret: &str) -> String {
    let mask_char = '\u{2022}';
    let max_len = 16;
    let rendered = mask_char.to_string().repeat(max_len);
    if secret.is_empty() {
        String::new()
    } else {
        rendered
    }
}

/// Number of trailing credential characters a connection hint may reveal.
///
/// Four is the whole budget. A hint is a disclosure, and it is only ever
/// justified as a *last-characters* discriminator for two otherwise identical
/// rows in an interactive picker.
pub const CREDENTIAL_HINT_TAIL_LEN: usize = 4;

/// Render a bounded, non-secret discriminator for a stored credential.
///
/// Returns `…LooA`-style text: an ellipsis followed by **exactly**
/// [`CREDENTIAL_HINT_TAIL_LEN`] trailing characters, and nothing else. The
/// leading characters of a key are never rendered — a prefix is far more
/// identifying than a tail, because vendor key formats share prefixes.
///
/// # Scope
///
/// This is for the **interactive connection picker only**, where two
/// connections can share a display name and the user must be able to say
/// which key they are about to rotate. It is deliberately *not* wired into
/// `codegg auth status`, which reports "no plaintext, no ciphertext, no
/// fingerprint" and must keep doing so.
///
/// `None` when there is no credential to hint at, or when the secret is shorter
/// than the tail budget — hinting would then disclose the entire value.
pub fn credential_tail_hint(secret: &str) -> Option<String> {
    let tail: Vec<char> = secret.chars().collect();
    if tail.len() < CREDENTIAL_HINT_TAIL_LEN {
        return None;
    }
    let rendered: String = tail[tail.len() - CREDENTIAL_HINT_TAIL_LEN..]
        .iter()
        .collect();
    Some(format!("…{rendered}"))
}

// --- AuthConfig ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthConfig {
    ApiKey {
        env: Option<String>,
        value: Option<String>,
        encrypted_value: Option<String>,
    },
    Stored {
        account_id: Option<String>,
    },
    ExternalCommand {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        timeout_ms: Option<u64>,
    },
    OAuthDevice {
        client_id: String,
        #[serde(default)]
        scopes: Vec<String>,
        auth_url: String,
        token_url: String,
    },
    None,
}

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig::ApiKey {
            env: None,
            value: None,
            encrypted_value: None,
        }
    }
}

impl AuthConfig {
    pub fn is_api_key(&self) -> bool {
        matches!(self, AuthConfig::ApiKey { .. })
    }

    pub fn is_supported(&self) -> bool {
        matches!(self, AuthConfig::ApiKey { .. } | AuthConfig::Stored { .. })
    }
}

// --- ExternalCommandProvider ---

#[derive(Debug, Clone)]
pub struct ExternalCredential {
    pub command: String,
    pub args: Vec<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct ExternalCommandProvider;

impl ExternalCommandProvider {
    pub fn new() -> Self {
        Self
    }

    pub fn fetch(&self, cred: &ExternalCredential) -> Result<Credential, AuthError> {
        if cred.command.trim().is_empty() {
            return Err(AuthError::Invalid("external command is empty".to_string()));
        }
        Err(AuthError::Unsupported(
            "ExternalCommand requires async timeout plumbing".to_string(),
        ))
    }
}

// --- Resolver types ---

#[derive(Debug, Clone, Default)]
pub struct ResolverContext {
    pub provider_id: String,
    pub account_id: Option<String>,
    pub legacy_api_key: Option<String>,
    pub legacy_decrypted: Option<String>,
    pub store: Option<std::sync::Arc<CredentialStore>>,
    pub env_override: Option<String>,
    /// Accepted stored credential kinds for the target provider path.
    /// Defaults to `ApiKeyOnly` so direct resolver callers preserve the
    /// historical API-key-only store filtering unless they opt in.
    /// `resolve_provider_credential` sets this from the executable
    /// provider capability matrix.
    pub capability: CredentialCapability,
}

#[derive(Debug, Clone)]
pub struct ResolvedAuth {
    pub credential: Credential,
    pub source: ResolvedAuthSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedAuthSource {
    EnvExplicit,
    EnvConventional,
    InlineValue,
    EncryptedConfig,
    UserStore,
    /// A durable provider connection's own bound account. Wins over every
    /// other source for the turn that connection speaks for.
    ConnectionBinding,
    LegacyApiKey,
    LegacyDecrypted,
    ExternalCommand,
}

impl ResolvedAuthSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            ResolvedAuthSource::EnvExplicit => "env(explicit)",
            ResolvedAuthSource::EnvConventional => "env(conventional)",
            ResolvedAuthSource::InlineValue => "config(inline)",
            ResolvedAuthSource::EncryptedConfig => "config(encrypted)",
            ResolvedAuthSource::UserStore => "user_store",
            ResolvedAuthSource::ConnectionBinding => "connection_binding",
            ResolvedAuthSource::LegacyApiKey => "legacy(api_key)",
            ResolvedAuthSource::LegacyDecrypted => "legacy(decrypted)",
            ResolvedAuthSource::ExternalCommand => "external_command",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AuthResolver {
    #[allow(dead_code)]
    external: ExternalCommandProvider,
}

impl AuthResolver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resolve(
        &self,
        auth: Option<&AuthConfig>,
        ctx: &ResolverContext,
    ) -> Result<Option<ResolvedAuth>, AuthError> {
        if let Some(cfg) = auth {
            match cfg {
                AuthConfig::ApiKey {
                    env,
                    value,
                    encrypted_value,
                } => {
                    if let Some(env_name) = ctx.env_override.as_deref().or(env.as_deref()) {
                        if let Some(v) = read_env(env_name) {
                            return Ok(Some(resolved(
                                Credential::api_key(v),
                                ResolvedAuthSource::EnvExplicit,
                            )));
                        }
                    }
                    let conventional = conventional_env_for(&ctx.provider_id);
                    if let Some(v) = read_env(&conventional) {
                        return Ok(Some(resolved(
                            Credential::api_key(v),
                            ResolvedAuthSource::EnvConventional,
                        )));
                    }
                    if let Some(v) = value {
                        if !v.is_empty() {
                            return Ok(Some(resolved(
                                Credential::api_key(v.clone()),
                                ResolvedAuthSource::InlineValue,
                            )));
                        }
                    }
                    if let Some(enc) = encrypted_value {
                        if let Some(master) = codegg_config::encryption::get_master_key() {
                            match crate::crypto::decrypt_from_string(enc, &master) {
                                Ok(plain) => {
                                    return Ok(Some(resolved(
                                        Credential::api_key(plain),
                                        ResolvedAuthSource::EncryptedConfig,
                                    )));
                                }
                                Err(e) => {
                                    return Err(AuthError::Crypto(format!(
                                        "decrypt encrypted_value: {e}"
                                    )));
                                }
                            }
                        } else {
                            return Err(AuthError::MasterKeyMissing);
                        }
                    }
                }
                AuthConfig::Stored { account_id } => {
                    let store = ctx
                        .store
                        .as_ref()
                        .ok_or_else(|| AuthError::NotFound(ctx.provider_id.clone()))?;
                    let account = account_id.clone().or_else(|| ctx.account_id.clone());
                    let record = match store.find_record(&ctx.provider_id, account.as_deref()) {
                        Some(record) => record,
                        None => return Err(AuthError::NotFound(ctx.provider_id.clone())),
                    };
                    if record.encrypted_oauth.is_none() && is_expired(record.expires_at) {
                        return Err(AuthError::Expired(ctx.provider_id.clone()));
                    }
                    if !ctx.capability.accepts(record.kind) {
                        return Err(AuthError::Unsupported(incompatible_credential_message(
                            &ctx.provider_id,
                            record.kind,
                            ctx.capability,
                        )));
                    }
                    match store.get_credential(&ctx.provider_id, account.as_deref())? {
                        Some(credential) => {
                            if credential.oauth.is_none() && is_expired(credential.expires_at) {
                                return Err(AuthError::Expired(ctx.provider_id.clone()));
                            }
                            if credential.secret.is_empty() {
                                return Err(AuthError::NotFound(ctx.provider_id.clone()));
                            }
                            return Ok(Some(resolved(credential, ResolvedAuthSource::UserStore)));
                        }
                        None => {
                            // No master key to decrypt: preserve the historical
                            // Stored-miss contract rather than inventing a new
                            // fallback.
                            return Err(AuthError::NotFound(ctx.provider_id.clone()));
                        }
                    }
                }
                AuthConfig::ExternalCommand { .. } => {
                    return Err(AuthError::Unsupported("ExternalCommand".to_string()));
                }
                AuthConfig::OAuthDevice { .. } => {
                    return Err(AuthError::Unsupported("OAuthDevice".to_string()));
                }
                AuthConfig::None => return Ok(None),
            }
        }

        // No auth: try conventional env var, then legacy fields.
        if let Some(env_name) = ctx.env_override.as_deref() {
            if let Some(v) = read_env(env_name) {
                return Ok(Some(resolved(
                    Credential::api_key(v),
                    ResolvedAuthSource::EnvExplicit,
                )));
            }
        }
        let conventional = conventional_env_for(&ctx.provider_id);
        if let Some(v) = read_env(&conventional) {
            return Ok(Some(resolved(
                Credential::api_key(v),
                ResolvedAuthSource::EnvConventional,
            )));
        }
        if let Some(ref k) = ctx.legacy_api_key {
            if !k.is_empty() {
                return Ok(Some(resolved(
                    Credential::api_key(k.clone()),
                    ResolvedAuthSource::LegacyApiKey,
                )));
            }
        }
        if let Some(ref k) = ctx.legacy_decrypted {
            if !k.is_empty() {
                return Ok(Some(resolved(
                    Credential::api_key(k.clone()),
                    ResolvedAuthSource::LegacyDecrypted,
                )));
            }
        }
        if let Some(store) = ctx.store.as_ref() {
            if let Some(record) = store.find_record(&ctx.provider_id, ctx.account_id.as_deref()) {
                if record.encrypted_oauth.is_none() && is_expired(record.expires_at) {
                    return Err(AuthError::Expired(ctx.provider_id.clone()));
                }
                if !ctx.capability.accepts(record.kind) {
                    return Err(AuthError::Unsupported(incompatible_credential_message(
                        &ctx.provider_id,
                        record.kind,
                        ctx.capability,
                    )));
                }
                match store.get_credential(&ctx.provider_id, ctx.account_id.as_deref())? {
                    Some(credential) => {
                        if credential.oauth.is_none() && is_expired(credential.expires_at) {
                            return Err(AuthError::Expired(ctx.provider_id.clone()));
                        }
                        if !credential.secret.is_empty() {
                            return Ok(Some(resolved(credential, ResolvedAuthSource::UserStore)));
                        }
                    }
                    None => {
                        // No master key: fall through to Ok(None) so
                        // env/config paths still work without a key.
                    }
                }
            }
        }
        Ok(None)
    }
}

fn resolved(credential: Credential, source: ResolvedAuthSource) -> ResolvedAuth {
    ResolvedAuth { credential, source }
}

fn is_expired(expires_at: Option<DateTime<Utc>>) -> bool {
    expires_at.is_some_and(|expires_at| expires_at <= Utc::now())
}

fn read_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn conventional_env_for(provider_id: &str) -> String {
    let upper = provider_id.to_uppercase().replace('-', "_");
    format!("{upper}_API_KEY")
}

pub fn conventional_env_map() -> std::collections::HashMap<&'static str, &'static str> {
    let mut m = std::collections::HashMap::new();
    m.insert("anthropic", "ANTHROPIC_API_KEY");
    m.insert("openai", "OPENAI_API_KEY");
    m.insert("google", "GOOGLE_API_KEY");
    m.insert("openrouter", "OPENROUTER_API_KEY");
    m.insert("opencode_zen", "OPENCODE_ZEN_API_KEY");
    m.insert("mistral", "MISTRAL_API_KEY");
    m.insert("groq", "GROQ_API_KEY");
    m.insert("deepinfra", "DEEPINFRA_API_KEY");
    m.insert("cerebras", "CEREBRAS_API_KEY");
    m.insert("cohere", "COHERE_API_KEY");
    m.insert("together", "TOGETHERAI_API_KEY");
    m.insert("perplexity", "PERPLEXITY_API_KEY");
    m.insert("xai", "XAI_API_KEY");
    m.insert("venice", "VENICE_API_KEY");
    m.insert("minimax", "MINIMAX_API_KEY");
    m.insert("opencode_go", "OPENCODE_GO_API_KEY");
    m.insert("generalcompute", "GENERALCOMPUTE_API_KEY");
    m
}

// --- CredentialStore ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredCredentialRecord {
    pub provider_id: String,
    pub account_id: Option<String>,
    pub kind: CredentialKind,
    pub encrypted_secret: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Encrypted eggpass-auth credential envelope for OAuth records. Absent
    /// on static API-key/bearer records, which older code paths continue to
    /// read unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted_oauth: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    records: Vec<StoredCredentialRecord>,
    /// Installation-stable OAuth host identifier (ChatGPT requires it on
    /// every authorization request). Persisted once beside the records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oauth_host_id: Option<String>,
}

#[derive(Debug)]
struct CredentialStoreInner {
    path: PathBuf,
    records: Mutex<Vec<StoredCredentialRecord>>,
    oauth_host_id: Mutex<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct CredentialStore {
    inner: std::sync::Arc<CredentialStoreInner>,
}

impl CredentialStore {
    pub fn at_default_location() -> Result<Self, AuthError> {
        let base = codegg_config::paths::global_config_path()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .or_else(|| dirs::config_dir().map(|d| d.join("codegg")))
            .ok_or_else(|| {
                AuthError::Invalid("could not determine user config directory".to_string())
            })?;
        let path = base.join("credentials.json");
        Self::at_path(path)
    }

    pub fn at_path(path: PathBuf) -> Result<Self, AuthError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let (records, oauth_host_id) = load_from_disk(&path).unwrap_or_default();
        Ok(Self {
            inner: std::sync::Arc::new(CredentialStoreInner {
                path,
                records: Mutex::new(records),
                oauth_host_id: Mutex::new(oauth_host_id),
            }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    fn host_id_snapshot(&self) -> Option<String> {
        self.inner
            .oauth_host_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn put(
        &self,
        provider_id: &str,
        account_id: Option<&str>,
        kind: CredentialKind,
        secret: &str,
        expires_at: Option<DateTime<Utc>>,
        scopes: Vec<String>,
    ) -> Result<(), AuthError> {
        // Create-on-write resolver: an explicit
        // environment key wins, an existing managed key is reused, and a
        // fresh store atomically creates one. A store that already holds
        // encrypted material without a usable key fails with
        // `MasterKeyMissing` instead of orphaning that ciphertext.
        let host_id = self.host_id_snapshot();
        let master = self.resolve_write_key()?;
        let encrypted = crate::crypto::encrypt_to_string(secret, master.expose())?;
        let now = Utc::now();
        let mut records = self
            .inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let existing = records
            .iter_mut()
            .find(|r| r.provider_id == provider_id && r.account_id.as_deref() == account_id);
        if let Some(rec) = existing {
            rec.kind = kind;
            rec.encrypted_secret = encrypted;
            rec.expires_at = expires_at;
            rec.scopes = scopes;
            rec.encrypted_oauth = None;
            rec.updated_at = now;
        } else {
            records.push(StoredCredentialRecord {
                provider_id: provider_id.to_string(),
                account_id: account_id.map(|s| s.to_string()),
                kind,
                encrypted_secret: encrypted,
                expires_at,
                scopes,
                created_at: now,
                updated_at: now,
                encrypted_oauth: None,
            });
        }
        write_to_disk(&self.inner.path, &records, host_id.as_deref())
    }

    /// Persist an embedded OAuth credential set at one exact account binding.
    ///
    /// The access token is also encrypted into `encrypted_secret` so existing
    /// metadata/hint/redaction paths see a normal bearer record; the full
    /// eggpass-auth credential envelope (including the refresh token) lives
    /// only in the additive `encrypted_oauth` field.
    pub fn put_oauth(
        &self,
        provider_id: &str,
        account_id: Option<&str>,
        kind: crate::oauth::OAuthProviderKind,
        credentials: &eggpass_auth::Credentials,
    ) -> Result<(), AuthError> {
        if kind.provider_id() != provider_id {
            return Err(AuthError::Invalid(format!(
                "provider '{provider_id}' is not an OAuth provider"
            )));
        }
        if credentials.access_token().is_empty() || credentials.client_id().is_empty() {
            return Err(AuthError::Invalid(format!(
                "OAuth credential for provider '{provider_id}' is incomplete"
            )));
        }
        let issuer = credentials.issuer();
        if !issuer.is_empty() && issuer != kind.issuer() {
            return Err(AuthError::Invalid(format!(
                "OAuth credential for provider '{provider_id}' belongs to a different issuer"
            )));
        }
        let host_id = self.host_id_snapshot();
        let master = self.resolve_write_key()?;
        let envelope = crate::oauth::encode_oauth_envelope(kind, credentials)?;
        let encrypted_oauth = crate::crypto::encrypt_to_string(&envelope, master.expose())?;
        let encrypted_secret =
            crate::crypto::encrypt_to_string(credentials.access_token(), master.expose())?;
        let expires_at = credentials
            .expires_at()
            .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds, 0));
        let scopes = credentials
            .scope()
            .map(|scope| {
                scope
                    .split_whitespace()
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let now = Utc::now();
        let mut records = self
            .inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let existing = records
            .iter_mut()
            .find(|r| r.provider_id == provider_id && r.account_id.as_deref() == account_id);
        if let Some(rec) = existing {
            rec.kind = CredentialKind::BearerToken;
            rec.encrypted_secret = encrypted_secret;
            rec.expires_at = expires_at;
            rec.scopes = scopes;
            rec.encrypted_oauth = Some(encrypted_oauth);
            rec.updated_at = now;
        } else {
            records.push(StoredCredentialRecord {
                provider_id: provider_id.to_string(),
                account_id: account_id.map(|s| s.to_string()),
                kind: CredentialKind::BearerToken,
                encrypted_secret,
                expires_at,
                scopes,
                created_at: now,
                updated_at: now,
                encrypted_oauth: Some(encrypted_oauth),
            });
        }
        write_to_disk(&self.inner.path, &records, host_id.as_deref())
    }

    /// Read and decode the stored OAuth credential envelope for one exact
    /// account. Returns `Ok(None)` when no record exists.
    pub fn load_oauth_credentials(
        &self,
        provider_id: &str,
        account_id: Option<&str>,
        expected_kind: crate::oauth::OAuthProviderKind,
    ) -> Result<Option<eggpass_auth::Credentials>, AuthError> {
        let rec = match self.find_record(provider_id, account_id) {
            Some(rec) => rec,
            None => return Ok(None),
        };
        let Some(encrypted_oauth) = rec.encrypted_oauth.as_deref() else {
            return Err(AuthError::Invalid(format!(
                "stored credential for provider '{provider_id}' is not an OAuth credential; reconnect the provider"
            )));
        };
        let master = match codegg_config::encryption::get_master_key() {
            Some(master) => master,
            None => return Err(AuthError::MasterKeyMissing),
        };
        let envelope =
            crate::crypto::decrypt_from_string(encrypted_oauth, &master).map_err(|_| {
                AuthError::Invalid(format!(
                    "stored OAuth credential for provider '{provider_id}' is corrupt; reconnect the provider"
                ))
            })?;
        crate::oauth::decode_oauth_envelope(provider_id, expected_kind, &envelope).map(Some)
    }

    /// Best-effort read for connection deletion/revocation; corrupt material
    /// yields `None` so cleanup still removes the record.
    pub fn oauth_credentials(
        &self,
        provider_id: &str,
        account_id: Option<&str>,
    ) -> Result<Option<eggpass_auth::Credentials>, AuthError> {
        let Some(kind) = crate::oauth::OAuthProviderKind::for_provider_id(provider_id) else {
            return Ok(None);
        };
        match self.load_oauth_credentials(provider_id, account_id, kind) {
            Ok(value) => Ok(value),
            Err(AuthError::Invalid(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Installation-stable OAuth host id, generated once and persisted with
    /// the credential store.
    pub fn oauth_host_id(&self) -> Result<String, AuthError> {
        let mut host = self
            .inner
            .oauth_host_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = host.clone() {
            return Ok(existing);
        }
        let generated = eggpass_provider::provider::openai::generate_host_id();
        *host = Some(generated.clone());
        let records = self
            .inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        write_to_disk(&self.inner.path, &records, host.as_deref())?;
        Ok(generated)
    }

    /// Canonical create-on-write key resolver for this store. Reads stay on
    /// [`codegg_config::encryption::get_master_key`]; only this write path
    /// may bootstrap a managed key, and only when the store is genuinely
    /// fresh (no in-memory records and no persisted encrypted material).
    fn resolve_write_key(&self) -> Result<codegg_config::encryption::ManagedMasterKey, AuthError> {
        // Fast path: an explicit environment key or an existing managed key
        // resolves without creating anything. `get_or_create` returns it
        // directly; the `true` freshness bit is only consulted when no key
        // exists, which cannot happen on this path.
        if codegg_config::encryption::master_key_with_source().is_some() {
            return codegg_config::encryption::get_or_create_master_key_for_store(true)
                .map_err(AuthError::from);
        }
        let is_default = codegg_config::encryption::default_credential_path()
            .is_some_and(|default| default == self.inner.path);
        if is_default {
            // Default location: the canonical bootstrap also guards the
            // sibling MCP token store against cross-store orphaning.
            return codegg_config::encryption::get_or_create_master_key().map_err(AuthError::from);
        }
        let fresh = self
            .inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty()
            && !codegg_config::encryption::credential_file_has_encrypted_material(&self.inner.path);
        codegg_config::encryption::get_or_create_master_key_for_store(fresh)
            .map_err(AuthError::from)
    }

    pub fn remove(&self, provider_id: &str, account_id: Option<&str>) -> Result<bool, AuthError> {
        let host_id = self.host_id_snapshot();
        let mut records = self
            .inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let original_len = records.len();
        if account_id == Some("*") {
            records.retain(|r| r.provider_id != provider_id);
        } else {
            records.retain(|r| {
                !(r.provider_id == provider_id && r.account_id.as_deref() == account_id)
            });
        }
        let removed = records.len() != original_len;
        if removed {
            write_to_disk(&self.inner.path, &records, host_id.as_deref())?;
        }
        Ok(removed)
    }

    pub fn list(&self) -> Vec<StoredCredentialRecord> {
        self.inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Every record stored for one provider, in on-disk order.
    ///
    /// Selection code that cannot name a single account must use this to
    /// prove a choice is unambiguous. [`Self::list`] is deliberately
    /// unsorted, so "first match" here is insertion order — which is exactly
    /// the coin flip callers must not inherit.
    pub fn records_for_provider(&self, provider_id: &str) -> Vec<StoredCredentialRecord> {
        self.inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .filter(|record| record.provider_id == provider_id)
            .cloned()
            .collect()
    }

    pub fn get_plaintext(
        &self,
        provider_id: &str,
        account_id: Option<&str>,
        mut predicate: impl FnMut(&StoredCredentialRecord) -> bool,
    ) -> Result<Option<String>, AuthError> {
        let master = match codegg_config::encryption::get_master_key() {
            Some(m) => m,
            None => return Ok(None),
        };
        let records = self
            .inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let rec = records
            .iter()
            .find(|r| {
                r.provider_id == provider_id
                    && r.account_id.as_deref() == account_id
                    && predicate(r)
            })
            .cloned();
        drop(records);
        let Some(rec) = rec else {
            return Ok(None);
        };
        let plain = crate::crypto::decrypt_from_string(&rec.encrypted_secret, &master)?;
        Ok(Some(plain))
    }

    /// Exact-match metadata lookup for one provider/account binding.
    ///
    /// The store enforces one record per `(provider_id, account_id)` binding
    /// (`put` replaces in place), so this lookup is deterministic and never
    /// guesses across accounts or kinds.
    pub fn find_record(
        &self,
        provider_id: &str,
        account_id: Option<&str>,
    ) -> Option<StoredCredentialRecord> {
        self.inner
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .find(|r| r.provider_id == provider_id && r.account_id.as_deref() == account_id)
            .cloned()
    }

    /// Decrypt one exact binding into a full [`Credential`], preserving
    /// [`CredentialKind`] and `expires_at`.
    ///
    /// Returns `Ok(None)` when no record exists or when no master key is
    /// configured (matching `get_plaintext` semantics so env/config paths
    /// still work without a key). Expiry and capability checks are the
    /// resolver's responsibility so it can return distinct typed errors.
    pub fn get_credential(
        &self,
        provider_id: &str,
        account_id: Option<&str>,
    ) -> Result<Option<Credential>, AuthError> {
        let rec = match self.find_record(provider_id, account_id) {
            Some(rec) => rec,
            None => return Ok(None),
        };
        let master = match codegg_config::encryption::get_master_key() {
            Some(m) => m,
            None => return Ok(None),
        };
        let plain = crate::crypto::decrypt_from_string(&rec.encrypted_secret, &master)?;
        let oauth = match rec.encrypted_oauth.as_deref() {
            Some(_) => {
                let kind = crate::oauth::OAuthProviderKind::for_provider_id(provider_id)
                    .ok_or_else(|| {
                        AuthError::Invalid(format!(
                            "stored OAuth credential belongs to unknown provider '{provider_id}'"
                        ))
                    })?;
                let _ = self.load_oauth_credentials(provider_id, account_id, kind)?;
                let binding = crate::oauth::OAuthBinding::from_store(
                    self.clone(),
                    provider_id,
                    account_id,
                    kind,
                )?;
                Some(std::sync::Arc::new(binding))
            }
            None => None,
        };
        Ok(Some(Credential {
            kind: rec.kind,
            secret: plain,
            expires_at: rec.expires_at,
            oauth,
        }))
    }
}

fn load_from_disk(path: &Path) -> Option<(Vec<StoredCredentialRecord>, Option<String>)> {
    let text = fs::read_to_string(path).ok()?;
    let parsed: StoreFile = serde_json::from_str(&text).ok()?;
    Some((parsed.records, parsed.oauth_host_id))
}

fn write_to_disk(
    path: &Path,
    records: &[StoredCredentialRecord],
    oauth_host_id: Option<&str>,
) -> Result<(), AuthError> {
    let file = StoreFile {
        version: 1,
        records: records.to_vec(),
        oauth_host_id: oauth_host_id.map(str::to_string),
    };
    let mut body = serde_json::to_string_pretty(&file)?;
    body.push('\n');
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("credentials.json"),
        uuid::Uuid::new_v4()
    ));
    let write_result = (|| -> Result<(), AuthError> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp)?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }

    if let Err(error) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(error.into());
    }
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

pub fn summarize(records: &[StoredCredentialRecord]) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for r in records {
        *out.entry(r.provider_id.clone()).or_insert(0) += 1;
    }
    out
}

// --- Test support ---

#[doc(hidden)]
pub mod test_support {
    use std::sync::{Mutex, MutexGuard};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    pub fn env_lock() -> &'static Mutex<()> {
        &ENV_LOCK
    }

    pub fn lock_env() -> MutexGuard<'static, ()> {
        env_lock().lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn credential_debug_masks_secret() {
        let credential = Credential::api_key("sk-super-secret-value");
        let rendered = format!("{credential:?}");
        assert!(!rendered.contains("sk-super-secret-value"));
        assert!(rendered.contains("Credential"));
    }

    /// A connection hint is a disclosure. It is exactly four trailing
    /// characters behind one ellipsis, and nothing else.
    #[test]
    fn credential_tail_hint_is_exactly_four_trailing_characters() {
        let hint = credential_tail_hint("sk-live-LooA").expect("a long enough key hints");
        assert_eq!(hint, "…LooA");
        assert_eq!(
            hint.chars().count(),
            5,
            "one ellipsis plus exactly four chars"
        );
        assert_eq!(
            hint.trim_start_matches('…').chars().count(),
            CREDENTIAL_HINT_TAIL_LEN
        );
    }

    /// A prefix is far more identifying than a tail — vendor key formats share
    /// prefixes, tails do not — so nothing but the tail may ever appear.
    #[test]
    fn credential_tail_hint_never_leaks_a_prefix() {
        let secret = "sk-live-proj-9f2a-secret-LooA";
        let hint = credential_tail_hint(secret).expect("hint");
        let rendered_tail = hint.trim_start_matches('…');

        // The load-bearing invariant: the rendered characters are a *suffix* of
        // the secret, exactly the tail budget wide, and the hint is that suffix
        // behind one ellipsis with nothing else added.
        assert_eq!(rendered_tail, "LooA");
        assert_eq!(rendered_tail.chars().count(), CREDENTIAL_HINT_TAIL_LEN);
        assert!(
            secret.ends_with(rendered_tail),
            "a hint must be a suffix of the secret, never a prefix or an interior slice"
        );
        assert_eq!(
            hint,
            format!("…{}", &secret[secret.len() - CREDENTIAL_HINT_TAIL_LEN..]),
            "the hint carries the tail and nothing else"
        );
        for forbidden in ["sk-live", "proj-9f2a", "secret"] {
            assert!(
                !hint.contains(forbidden),
                "hint {hint:?} leaked the prefix fragment {forbidden:?}"
            );
        }
    }

    /// Absent, never an empty string and never a short secret rendered whole.
    #[test]
    fn credential_tail_hint_is_absent_when_it_would_disclose_the_secret() {
        assert_eq!(credential_tail_hint(""), None, "no credential, no hint");
        assert_eq!(
            credential_tail_hint("abc"),
            None,
            "a secret shorter than the tail budget must not be rendered whole"
        );
        assert_eq!(credential_tail_hint("abcd"), Some("…abcd".to_owned()));
    }

    #[test]
    fn credential_store_recovers_from_poisoned_lock() {
        let path =
            std::env::temp_dir().join(format!("codegg-credentials-{}", uuid::Uuid::new_v4()));
        let store = CredentialStore::at_path(path.clone()).unwrap();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = store.inner.records.lock().unwrap();
            panic!("poison credential store lock");
        }));

        assert!(store.list().is_empty());
        let _ = std::fs::remove_file(path);
    }

    struct MasterGuard {
        prev_master: Option<String>,
        prev_enc: Option<String>,
        prev_opencode: Option<String>,
        prev_key_file: Option<String>,
        _env: std::sync::MutexGuard<'static, ()>,
    }

    impl MasterGuard {
        fn with_master(master: &str) -> Self {
            let env = test_support::lock_env();
            let prev_master = std::env::var("CODEGG_MASTER_KEY").ok();
            let prev_enc = std::env::var("CODEGG_ENCRYPTION_KEY").ok();
            let prev_opencode = std::env::var("OPENCODE_ENCRYPTION_KEY").ok();
            let prev_key_file = std::env::var("CODEGG_MASTER_KEY_FILE").ok();
            std::env::set_var("CODEGG_MASTER_KEY", master);
            std::env::remove_var("CODEGG_ENCRYPTION_KEY");
            std::env::remove_var("OPENCODE_ENCRYPTION_KEY");
            Self {
                prev_master,
                prev_enc,
                prev_opencode,
                prev_key_file,
                _env: env,
            }
        }
    }

    impl Drop for MasterGuard {
        fn drop(&mut self) {
            if let Some(v) = self.prev_master.take() {
                std::env::set_var("CODEGG_MASTER_KEY", v);
            } else {
                std::env::remove_var("CODEGG_MASTER_KEY");
            }
            if let Some(v) = self.prev_enc.take() {
                std::env::set_var("CODEGG_ENCRYPTION_KEY", v);
            } else {
                std::env::remove_var("CODEGG_ENCRYPTION_KEY");
            }
            if let Some(v) = self.prev_opencode.take() {
                std::env::set_var("OPENCODE_ENCRYPTION_KEY", v);
            } else {
                std::env::remove_var("OPENCODE_ENCRYPTION_KEY");
            }
            if let Some(v) = self.prev_key_file.take() {
                std::env::set_var("CODEGG_MASTER_KEY_FILE", v);
            } else {
                std::env::remove_var("CODEGG_MASTER_KEY_FILE");
            }
        }
    }

    fn temp_store() -> (tempfile::TempDir, Arc<CredentialStore>) {
        let dir = tempfile::tempdir().expect("tmpdir");
        let store =
            Arc::new(CredentialStore::at_path(dir.path().join("credentials.json")).expect("store"));
        (dir, store)
    }

    fn stored_ctx(
        provider: &str,
        account: Option<&str>,
        store: &Arc<CredentialStore>,
        capability: CredentialCapability,
    ) -> ResolverContext {
        ResolverContext {
            provider_id: provider.to_string(),
            account_id: account.map(|s| s.to_string()),
            store: Some(store.clone()),
            capability,
            ..Default::default()
        }
    }

    #[test]
    fn bearer_debug_masks_secret() {
        let credential = Credential::bearer("bearer-sentinel-123", None);
        let rendered = format!("{credential:?}");
        assert!(!rendered.contains("bearer-sentinel-123"));
        assert!(rendered.contains("BearerToken"));
    }

    #[test]
    fn stored_api_key_resolves_under_both_capabilities() {
        let _master = MasterGuard::with_master("m010-api-key-both-caps");
        let (_dir, store) = temp_store();
        store
            .put(
                "cap_test",
                Some("acct"),
                CredentialKind::ApiKey,
                "stored-api-sentinel",
                None,
                vec![],
            )
            .expect("put");
        let resolver = AuthResolver::new();
        let auth = AuthConfig::Stored {
            account_id: Some("acct".to_string()),
        };
        for capability in [
            CredentialCapability::ApiKeyOnly,
            CredentialCapability::ApiKeyOrBearer,
        ] {
            let ctx = stored_ctx("cap_test", None, &store, capability);
            let resolved = resolver
                .resolve(Some(&auth), &ctx)
                .expect("ok")
                .expect("some");
            assert_eq!(resolved.credential.secret, "stored-api-sentinel");
            assert_eq!(resolved.credential.kind, CredentialKind::ApiKey);
            assert_eq!(resolved.source, ResolvedAuthSource::UserStore);
        }
    }

    #[test]
    fn stored_bearer_resolves_under_compatible_capability() {
        let _master = MasterGuard::with_master("m010-bearer-compatible");
        let (_dir, store) = temp_store();
        store
            .put(
                "cap_bearer",
                Some("acct"),
                CredentialKind::BearerToken,
                "bearer-sentinel-compat",
                None,
                vec![],
            )
            .expect("put");
        let resolver = AuthResolver::new();
        let auth = AuthConfig::Stored {
            account_id: Some("acct".to_string()),
        };
        let ctx = stored_ctx(
            "cap_bearer",
            None,
            &store,
            CredentialCapability::ApiKeyOrBearer,
        );
        let resolved = resolver
            .resolve(Some(&auth), &ctx)
            .expect("ok")
            .expect("some");
        assert_eq!(resolved.credential.secret, "bearer-sentinel-compat");
        assert_eq!(resolved.credential.kind, CredentialKind::BearerToken);
        assert_eq!(resolved.source, ResolvedAuthSource::UserStore);
        assert_eq!(
            resolved.credential.authorization_header_value(),
            "Bearer bearer-sentinel-compat"
        );
    }

    #[test]
    fn stored_bearer_rejected_under_api_key_only_with_typed_error() {
        let _master = MasterGuard::with_master("m010-bearer-incompat");
        let (_dir, store) = temp_store();
        store
            .put(
                "cap_incompat",
                Some("acct"),
                CredentialKind::BearerToken,
                "bearer-sentinel-incompat",
                None,
                vec![],
            )
            .expect("put");
        let resolver = AuthResolver::new();
        let auth = AuthConfig::Stored {
            account_id: Some("acct".to_string()),
        };
        let ctx = stored_ctx(
            "cap_incompat",
            None,
            &store,
            CredentialCapability::ApiKeyOnly,
        );
        let err = match resolver.resolve(Some(&auth), &ctx) {
            Ok(_) => panic!("bearer under ApiKeyOnly must fail"),
            Err(err) => err,
        };
        assert!(
            matches!(err, AuthError::Unsupported(_)),
            "expected Unsupported, got {err:?}"
        );
        let rendered = format!("{err}");
        assert!(
            !rendered.contains("bearer-sentinel-incompat"),
            "error must not leak secret"
        );
        assert!(rendered.contains("cap_incompat"));
    }

    #[test]
    fn fallback_bearer_rejected_under_api_key_only() {
        let _master = MasterGuard::with_master("m010-fallback-incompat");
        let (_dir, store) = temp_store();
        store
            .put(
                "cap_fallback",
                None,
                CredentialKind::BearerToken,
                "bearer-sentinel-fallback",
                None,
                vec![],
            )
            .expect("put");
        let resolver = AuthResolver::new();
        // No AuthConfig: fallback store path with ApiKeyOnly must be explicit.
        let ctx = stored_ctx(
            "cap_fallback",
            None,
            &store,
            CredentialCapability::ApiKeyOnly,
        );
        let err = match resolver.resolve(None, &ctx) {
            Ok(_) => panic!("fallback bearer under ApiKeyOnly must fail"),
            Err(err) => err,
        };
        assert!(matches!(err, AuthError::Unsupported(_)));
        assert!(!format!("{err}").contains("bearer-sentinel-fallback"));
    }

    #[test]
    fn fallback_bearer_resolves_under_compatible() {
        let _master = MasterGuard::with_master("m010-fallback-compat");
        let (_dir, store) = temp_store();
        store
            .put(
                "cap_fallback_ok",
                None,
                CredentialKind::BearerToken,
                "bearer-sentinel-fallback-ok",
                None,
                vec![],
            )
            .expect("put");
        let resolver = AuthResolver::new();
        let ctx = stored_ctx(
            "cap_fallback_ok",
            None,
            &store,
            CredentialCapability::ApiKeyOrBearer,
        );
        let resolved = resolver.resolve(None, &ctx).expect("ok").expect("some");
        assert_eq!(resolved.credential.kind, CredentialKind::BearerToken);
        assert_eq!(resolved.source, ResolvedAuthSource::UserStore);
    }

    #[test]
    fn expired_bearer_fails_before_transport() {
        let _master = MasterGuard::with_master("m010-expired-bearer");
        let (_dir, store) = temp_store();
        let expired = Utc::now() - chrono::Duration::minutes(5);
        store
            .put(
                "cap_expired",
                Some("acct"),
                CredentialKind::BearerToken,
                "bearer-sentinel-expired",
                Some(expired),
                vec![],
            )
            .expect("put");
        let resolver = AuthResolver::new();
        let auth = AuthConfig::Stored {
            account_id: Some("acct".to_string()),
        };
        let ctx = stored_ctx(
            "cap_expired",
            None,
            &store,
            CredentialCapability::ApiKeyOrBearer,
        );
        let err = match resolver.resolve(Some(&auth), &ctx) {
            Ok(_) => panic!("expired bearer must fail"),
            Err(err) => err,
        };
        assert!(matches!(err, AuthError::Expired(_)));
        assert!(!format!("{err}").contains("bearer-sentinel-expired"));
    }

    #[test]
    fn expired_api_key_fails_before_transport() {
        let _master = MasterGuard::with_master("m010-expired-apikey");
        let (_dir, store) = temp_store();
        let expired = Utc::now() - chrono::Duration::minutes(5);
        store
            .put(
                "cap_expired_key",
                None,
                CredentialKind::ApiKey,
                "api-sentinel-expired",
                Some(expired),
                vec![],
            )
            .expect("put");
        let resolver = AuthResolver::new();
        let ctx = stored_ctx(
            "cap_expired_key",
            None,
            &store,
            CredentialCapability::ApiKeyOnly,
        );
        let err = match resolver.resolve(None, &ctx) {
            Ok(_) => panic!("expired api key must fail"),
            Err(err) => err,
        };
        assert!(matches!(err, AuthError::Expired(_)));
    }

    #[test]
    fn external_command_and_oauth_remain_unsupported() {
        let resolver = AuthResolver::new();
        let ctx = ResolverContext {
            provider_id: "cap_unsupported".to_string(),
            ..Default::default()
        };
        let external = AuthConfig::ExternalCommand {
            command: "some-cli".to_string(),
            args: vec![],
            timeout_ms: None,
        };
        assert!(matches!(
            resolver.resolve(Some(&external), &ctx),
            Err(AuthError::Unsupported(_))
        ));
        let oauth = AuthConfig::OAuthDevice {
            client_id: "id".to_string(),
            scopes: vec![],
            auth_url: "https://example.invalid/auth".to_string(),
            token_url: "https://example.invalid/token".to_string(),
        };
        assert!(matches!(
            resolver.resolve(Some(&oauth), &ctx),
            Err(AuthError::Unsupported(_))
        ));
        assert!(matches!(
            ExternalCommandProvider::new().fetch(&ExternalCredential {
                command: "some-cli".to_string(),
                args: vec![],
                timeout_ms: None,
            }),
            Err(AuthError::Unsupported(_))
        ));
    }

    #[test]
    fn store_reopen_retains_kind_and_expiry() {
        let _master = MasterGuard::with_master("m010-reopen-kind");
        let dir = tempfile::tempdir().expect("tmpdir");
        let path = dir.path().join("credentials.json");
        let expires_at = Utc::now() + chrono::Duration::hours(1);
        {
            let store = CredentialStore::at_path(path.clone()).expect("store");
            store
                .put(
                    "cap_reopen",
                    Some("acct"),
                    CredentialKind::BearerToken,
                    "bearer-sentinel-reopen",
                    Some(expires_at),
                    vec![],
                )
                .expect("put");
        }
        let reopened = CredentialStore::at_path(path).expect("reopen");
        let record = reopened
            .find_record("cap_reopen", Some("acct"))
            .expect("record");
        assert_eq!(record.kind, CredentialKind::BearerToken);
        assert_eq!(record.expires_at, Some(expires_at));
        let credential = reopened
            .get_credential("cap_reopen", Some("acct"))
            .expect("ok")
            .expect("some");
        assert_eq!(credential.kind, CredentialKind::BearerToken);
        assert_eq!(credential.secret, "bearer-sentinel-reopen");
    }

    #[test]
    fn store_put_replaces_kind_for_same_binding() {
        let _master = MasterGuard::with_master("m010-replace-kind");
        let (_dir, store) = temp_store();
        store
            .put(
                "cap_replace",
                Some("acct"),
                CredentialKind::ApiKey,
                "api-first",
                None,
                vec![],
            )
            .expect("put api");
        store
            .put(
                "cap_replace",
                Some("acct"),
                CredentialKind::BearerToken,
                "bearer-second",
                None,
                vec![],
            )
            .expect("put bearer");
        let records = store.list();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].kind, CredentialKind::BearerToken);
    }

    #[test]
    fn capability_accepts_only_declared_kinds() {
        assert!(CredentialCapability::ApiKeyOnly.accepts(CredentialKind::ApiKey));
        assert!(!CredentialCapability::ApiKeyOnly.accepts(CredentialKind::BearerToken));
        assert!(CredentialCapability::ApiKeyOrBearer.accepts(CredentialKind::ApiKey));
        assert!(CredentialCapability::ApiKeyOrBearer.accepts(CredentialKind::BearerToken));
        assert_eq!(
            CredentialCapability::default(),
            CredentialCapability::ApiKeyOnly
        );
    }

    // ---- First-run managed-key bootstrap ----

    struct BootstrapEnv {
        prev_master: Option<String>,
        prev_enc: Option<String>,
        prev_opencode: Option<String>,
        prev_file: Option<String>,
        _env: std::sync::MutexGuard<'static, ()>,
    }

    impl BootstrapEnv {
        /// Clears every master-key env var and points the managed-key file
        /// at `key_path` (isolated HOME/XDG/config root).
        fn clean_with_key_file(key_path: &Path) -> Self {
            let env = test_support::lock_env();
            let prev_master = std::env::var("CODEGG_MASTER_KEY").ok();
            let prev_enc = std::env::var("CODEGG_ENCRYPTION_KEY").ok();
            let prev_opencode = std::env::var("OPENCODE_ENCRYPTION_KEY").ok();
            let prev_file = std::env::var("CODEGG_MASTER_KEY_FILE").ok();
            std::env::remove_var("CODEGG_MASTER_KEY");
            std::env::remove_var("CODEGG_ENCRYPTION_KEY");
            std::env::remove_var("OPENCODE_ENCRYPTION_KEY");
            std::env::set_var("CODEGG_MASTER_KEY_FILE", key_path);
            Self {
                prev_master,
                prev_enc,
                prev_opencode,
                prev_file,
                _env: env,
            }
        }
    }

    impl Drop for BootstrapEnv {
        fn drop(&mut self) {
            for (name, value) in [
                ("CODEGG_MASTER_KEY", self.prev_master.take()),
                ("CODEGG_ENCRYPTION_KEY", self.prev_enc.take()),
                ("OPENCODE_ENCRYPTION_KEY", self.prev_opencode.take()),
                ("CODEGG_MASTER_KEY_FILE", self.prev_file.take()),
            ] {
                if let Some(value) = value {
                    std::env::set_var(name, value);
                } else {
                    std::env::remove_var(name);
                }
            }
        }
    }

    #[test]
    fn fresh_store_put_bootstraps_managed_key_and_restart_decrypts() {
        let dir = tempfile::tempdir().expect("tmpdir");
        let key_path = dir.path().join("master.key");
        let store_path = dir.path().join("credentials.json");
        let _env = BootstrapEnv::clean_with_key_file(&key_path);

        let store = CredentialStore::at_path(store_path.clone()).expect("store");
        store
            .put(
                "bootstrap_provider",
                None,
                CredentialKind::ApiKey,
                "bootstrap-sentinel",
                None,
                vec![],
            )
            .expect("first write bootstraps managed key");
        assert!(key_path.exists(), "one managed key must be created");

        // Restart with no key env decrypts through the managed key.
        drop(store);
        let reopened = CredentialStore::at_path(store_path).expect("reopen");
        let credential = reopened
            .get_credential("bootstrap_provider", None)
            .expect("decrypt")
            .expect("some");
        assert_eq!(credential.secret, "bootstrap-sentinel");
    }

    #[test]
    fn explicit_env_key_writes_without_creating_managed_file() {
        let dir = tempfile::tempdir().expect("tmpdir");
        let key_path = dir.path().join("master.key");
        let _env = BootstrapEnv::clean_with_key_file(&key_path);
        std::env::set_var("CODEGG_MASTER_KEY", "m001-explicit-env-master");

        let (_store_dir, store) = temp_store();
        store
            .put(
                "env_provider",
                None,
                CredentialKind::ApiKey,
                "env-sentinel",
                None,
                vec![],
            )
            .expect("put with explicit key");
        assert!(
            !key_path.exists(),
            "explicit environment keys must not create a managed key"
        );
    }

    #[test]
    fn orphaned_store_refuses_replacement_key() {
        let dir = tempfile::tempdir().expect("tmpdir");
        let key_path = dir.path().join("master.key");
        let store_path = dir.path().join("credentials.json");
        let _env = BootstrapEnv::clean_with_key_file(&key_path);
        std::env::set_var("CODEGG_MASTER_KEY", "m001-historical-master");

        let store = CredentialStore::at_path(store_path.clone()).expect("store");
        store
            .put(
                "orphan_provider",
                None,
                CredentialKind::ApiKey,
                "historical-sentinel",
                None,
                vec![],
            )
            .expect("seed with historical key");
        // Lose the historical key with no managed fallback in place.
        std::env::remove_var("CODEGG_MASTER_KEY");
        assert!(!key_path.exists());

        let err = store
            .put(
                "orphan_provider",
                None,
                CredentialKind::ApiKey,
                "replacement-sentinel",
                None,
                vec![],
            )
            .unwrap_err();
        assert!(
            matches!(err, AuthError::MasterKeyMissing),
            "orphaned material must keep MasterKeyMissing, got {err:?}"
        );
        assert!(
            !key_path.exists(),
            "no new key may be generated over existing ciphertext"
        );
        let rendered = format!("{err}");
        assert!(rendered.contains("master key"));
        assert!(!rendered.contains("historical-sentinel"));
        assert!(!rendered.contains("replacement-sentinel"));
    }

    #[test]
    fn concurrent_first_puts_converge_on_one_key() {
        let dir = tempfile::tempdir().expect("tmpdir");
        let key_path = dir.path().join("master.key");
        let store_path = dir.path().join("credentials.json");
        let _env = BootstrapEnv::clean_with_key_file(&key_path);

        let store = Arc::new(CredentialStore::at_path(store_path).expect("store"));
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let store = Arc::clone(&store);
                std::thread::spawn(move || {
                    store
                        .put(
                            &format!("concurrent_provider_{i}"),
                            None,
                            CredentialKind::ApiKey,
                            &format!("concurrent-sentinel-{i}"),
                            None,
                            vec![],
                        )
                        .expect("concurrent first put");
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("join");
        }
        assert!(key_path.exists());
        for i in 0..8 {
            let credential = store
                .get_credential(&format!("concurrent_provider_{i}"), None)
                .expect("decrypt")
                .expect("some");
            assert_eq!(credential.secret, format!("concurrent-sentinel-{i}"));
        }
    }

    #[test]
    fn bootstrap_errors_and_key_types_are_secret_free() {
        let dir = tempfile::tempdir().expect("tmpdir");
        let key_path = dir.path().join("master.key");
        let _env = BootstrapEnv::clean_with_key_file(&key_path);

        let resolved =
            codegg_config::encryption::get_or_create_master_key_for_store(true).expect("bootstrap");
        assert!(!format!("{resolved:?}").contains(resolved.expose()));
        assert!(format!("{resolved:?}").contains("[redacted]"));

        let err = codegg_config::encryption::get_or_create_master_key_at(
            &dir.path().join("other.key"),
            false,
        )
        .unwrap_err();
        assert!(!format!("{err:?}").contains(resolved.expose()));
        assert!(!format!("{err}").contains(resolved.expose()));
    }
}
