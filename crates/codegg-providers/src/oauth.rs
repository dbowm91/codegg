//! Embedded Eggpass OAuth provider bindings and token lifecycle.
//!
//! This module owns the *host* side of eggpass-auth: it persists the
//! credential records through the existing encrypted credential store, builds
//! provider configurations from the pinned upstream profiles, and exposes
//! coalesced token refresh through `TokenManager`. OAuth transport, PKCE/state
//! validation, device polling and token exchange all remain in `eggpass-auth`;
//! request shaping and Responses translation remain in `eggpass-provider`.

use crate::auth_types::{AuthError, CredentialStore};
use eggpass_auth::{Credentials, OAuthClient, OAuthProviderConfig, TokenManager};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Stable provider id for the x.ai OAuth setup-catalog entry.
pub const XAI_OAUTH_PROVIDER_ID: &str = "xai_oauth";
/// Stable provider id for the ChatGPT OAuth setup-catalog entry.
pub const CHATGPT_OAUTH_PROVIDER_ID: &str = "chatgpt_oauth";

/// The two embedded OAuth providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthProviderKind {
    Xai,
    ChatGpt,
}

impl OAuthProviderKind {
    /// Resolve the OAuth provider kind from a setup-catalog provider id.
    pub fn for_provider_id(provider_id: &str) -> Option<Self> {
        match provider_id {
            XAI_OAUTH_PROVIDER_ID => Some(Self::Xai),
            CHATGPT_OAUTH_PROVIDER_ID => Some(Self::ChatGpt),
            _ => None,
        }
    }

    /// The setup-catalog provider id / credential-store provider key.
    pub fn provider_id(self) -> &'static str {
        match self {
            Self::Xai => XAI_OAUTH_PROVIDER_ID,
            Self::ChatGpt => CHATGPT_OAUTH_PROVIDER_ID,
        }
    }

    /// Human-readable provider name for diagnostics (never a secret).
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Xai => "x.ai",
            Self::ChatGpt => "ChatGPT",
        }
    }

    /// Build the pinned upstream OAuth provider profile.
    ///
    /// ChatGPT requires the installation's stable host id on every
    /// authorization request; x.ai uses its public client configuration.
    pub fn provider_config(self, host_id: Option<&str>) -> Result<OAuthProviderConfig, AuthError> {
        match self {
            Self::Xai => Ok(OAuthProviderConfig::xai()),
            Self::ChatGpt => {
                let host_id = host_id.ok_or_else(|| {
                    AuthError::Invalid(
                        "ChatGPT OAuth requires a persisted installation host id".to_string(),
                    )
                })?;
                OAuthProviderConfig::openai_with_host_id(host_id).map_err(|error| {
                    AuthError::Invalid(format!(
                        "ChatGPT OAuth provider configuration is invalid: {error}"
                    ))
                })
            }
        }
    }

    /// The issuer the upstream profile validates stored credentials against.
    pub fn issuer(self) -> &'static str {
        match self {
            Self::Xai => eggpass_provider::provider::xai::ISSUER,
            Self::ChatGpt => eggpass_provider::provider::openai::ISSUER,
        }
    }
}

/// Versioned envelope stored (encrypted) in `StoredCredentialRecord::encrypted_oauth`.
#[derive(Debug, Serialize, Deserialize)]
struct OAuthStoredEnvelope {
    version: u8,
    provider: OAuthProviderKind,
    credentials: Credentials,
}

const OAUTH_ENVELOPE_VERSION: u8 = 1;

/// Encode a credential set for encrypted-at-rest storage.
pub(crate) fn encode_oauth_envelope(
    kind: OAuthProviderKind,
    credentials: &Credentials,
) -> Result<String, AuthError> {
    let envelope = OAuthStoredEnvelope {
        version: OAUTH_ENVELOPE_VERSION,
        provider: kind,
        credentials: credentials.clone(),
    };
    serde_json::to_string(&envelope).map_err(AuthError::from)
}

/// Decode and validate a stored OAuth envelope.
///
/// Error messages never include ciphertext, tokens, or client ids.
pub(crate) fn decode_oauth_envelope(
    provider_id: &str,
    expected_kind: OAuthProviderKind,
    envelope_json: &str,
) -> Result<Credentials, AuthError> {
    let envelope: OAuthStoredEnvelope = serde_json::from_str(envelope_json).map_err(|_| {
        AuthError::Invalid(format!(
            "stored OAuth credential for provider '{provider_id}' is corrupt; reconnect the provider"
        ))
    })?;
    if envelope.version != OAUTH_ENVELOPE_VERSION || envelope.provider != expected_kind {
        return Err(AuthError::Invalid(format!(
            "stored OAuth credential for provider '{provider_id}' has an unsupported shape; reconnect the provider"
        )));
    }
    if envelope.credentials.access_token().is_empty() || envelope.credentials.client_id().is_empty()
    {
        return Err(AuthError::Invalid(format!(
            "stored OAuth credential for provider '{provider_id}' is incomplete; reconnect the provider"
        )));
    }
    Ok(envelope.credentials)
}

/// Map an eggpass-auth error into a secret-free provider auth error.
pub fn map_eggpass_error(provider_id: &str, error: eggpass_auth::Error) -> AuthError {
    use eggpass_auth::Error as E;
    match error {
        E::NotLoggedIn => AuthError::NotFound(provider_id.to_string()),
        E::Storage(_) => AuthError::Invalid(format!(
            "stored OAuth credential for provider '{provider_id}' is unreadable; reconnect the provider"
        )),
        E::NoRefreshToken => AuthError::Invalid(format!(
            "stored OAuth credential for provider '{provider_id}' has no refresh token; reconnect the provider"
        )),
        E::InvalidConfiguration(_) => AuthError::Invalid(format!(
            "stored OAuth credential for provider '{provider_id}' does not match its provider profile; reconnect the provider"
        )),
        E::Cancelled => AuthError::Invalid(format!(
            "OAuth request for provider '{provider_id}' was cancelled"
        )),
        other => AuthError::Invalid(format!(
            "OAuth request for provider '{provider_id}' failed: {other}"
        )),
    }
}

/// Caller-owned credential storage adapter passed to `eggpass_auth::TokenManager`.
#[derive(Clone)]
struct StoreOAuthBridge {
    store: CredentialStore,
    provider_id: String,
    account_id: Option<String>,
    kind: OAuthProviderKind,
}

impl eggpass_auth::CredentialStore for StoreOAuthBridge {
    fn load(
        &self,
    ) -> impl Future<Output = Result<Option<Credentials>, eggpass_auth::StorageError>> + Send {
        let store = self.store.clone();
        let provider_id = self.provider_id.clone();
        let account_id = self.account_id.clone();
        let kind = self.kind;
        async move {
            store
                .load_oauth_credentials(&provider_id, account_id.as_deref(), kind)
                .map_err(|error| eggpass_auth::StorageError::new(error.to_string()))
        }
    }

    fn save(
        &self,
        credentials: Credentials,
    ) -> impl Future<Output = Result<(), eggpass_auth::StorageError>> + Send {
        let store = self.store.clone();
        let provider_id = self.provider_id.clone();
        let account_id = self.account_id.clone();
        let kind = self.kind;
        async move {
            store
                .put_oauth(&provider_id, account_id.as_deref(), kind, &credentials)
                .map_err(|error| eggpass_auth::StorageError::new(error.to_string()))
        }
    }

    fn clear(&self) -> impl Future<Output = Result<(), eggpass_auth::StorageError>> + Send {
        let store = self.store.clone();
        let provider_id = self.provider_id.clone();
        let account_id = self.account_id.clone();
        async move {
            store
                .remove(&provider_id, account_id.as_deref())
                .map(|_| ())
                .map_err(|error| eggpass_auth::StorageError::new(error.to_string()))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ManagerKey {
    store_path: PathBuf,
    provider_id: String,
    account_id: Option<String>,
}

type ManagerCache = Mutex<HashMap<ManagerKey, Weak<TokenManager<StoreOAuthBridge>>>>;

fn manager_cache() -> &'static ManagerCache {
    static CACHE: OnceLock<ManagerCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A live OAuth credential binding for one stored account.
///
/// The binding carries a shared `TokenManager` so concurrent requests for the
/// same account coalesce proactive refresh and bounded 401 refresh-and-retry.
/// It never renders tokens in `Debug` output.
#[derive(Clone)]
pub struct OAuthBinding {
    provider_id: String,
    kind: OAuthProviderKind,
    manager: Arc<TokenManager<StoreOAuthBridge>>,
}

impl fmt::Debug for OAuthBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthBinding")
            .field("provider_id", &self.provider_id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl OAuthBinding {
    /// Build (or reuse) the binding for one credential-store account.
    pub fn from_store(
        store: CredentialStore,
        provider_id: &str,
        account_id: Option<&str>,
        kind: OAuthProviderKind,
    ) -> Result<Self, AuthError> {
        if kind.provider_id() != provider_id {
            return Err(AuthError::Invalid(format!(
                "provider '{provider_id}' is not an OAuth provider"
            )));
        }
        let host_id = match kind {
            OAuthProviderKind::ChatGpt => Some(store.oauth_host_id()?),
            OAuthProviderKind::Xai => None,
        };
        let config = kind.provider_config(host_id.as_deref())?;
        let key = ManagerKey {
            store_path: store.path().to_path_buf(),
            provider_id: provider_id.to_string(),
            account_id: account_id.map(str::to_string),
        };
        let mut cache = manager_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = cache.get(&key).and_then(Weak::upgrade) {
            return Ok(Self {
                provider_id: provider_id.to_string(),
                kind,
                manager: existing,
            });
        }
        let bridge = StoreOAuthBridge {
            store,
            provider_id: provider_id.to_string(),
            account_id: account_id.map(str::to_string),
            kind,
        };
        let client = OAuthClient::new(eggpass_auth::EggfetchClient::new(), config);
        let manager = Arc::new(TokenManager::new(client, bridge));
        cache.insert(key, Arc::downgrade(&manager));
        Ok(Self {
            provider_id: provider_id.to_string(),
            kind,
            manager,
        })
    }

    pub fn provider_id(&self) -> &str {
        &self.provider_id
    }

    pub fn kind(&self) -> OAuthProviderKind {
        self.kind
    }

    /// Return a usable access token, refreshing proactively when near expiry.
    pub async fn access_token(&self) -> Result<String, AuthError> {
        self.manager
            .access_token()
            .await
            .map_err(|error| map_eggpass_error(&self.provider_id, error))
    }

    /// Refresh only if the rejected token is still current (bounded 401 retry).
    pub async fn force_refresh(&self, failed_access_token: &str) -> Result<String, AuthError> {
        self.manager
            .force_refresh(failed_access_token)
            .await
            .map_err(|error| map_eggpass_error(&self.provider_id, error))
    }

    /// Read the current credentials without refreshing.
    pub async fn current_credentials(&self) -> Result<Option<Credentials>, AuthError> {
        self.manager
            .current()
            .await
            .map_err(|error| map_eggpass_error(&self.provider_id, error))
    }

    /// Remove the stored credentials for this binding.
    pub async fn clear(&self) -> Result<(), AuthError> {
        self.manager
            .clear()
            .await
            .map_err(|error| map_eggpass_error(&self.provider_id, error))
    }

    /// Build a binding with a caller-supplied OAuth profile. Test-only seam
    /// for directing refresh at a loopback stub; absent from shipped builds.
    #[cfg(any(test, feature = "capture-test-support"))]
    #[doc(hidden)]
    pub fn with_config_for_test(
        store: CredentialStore,
        provider_id: &str,
        account_id: Option<&str>,
        kind: OAuthProviderKind,
        config: OAuthProviderConfig,
    ) -> Result<Self, AuthError> {
        if kind.provider_id() != provider_id {
            return Err(AuthError::Invalid(format!(
                "provider '{provider_id}' is not an OAuth provider"
            )));
        }
        let bridge = StoreOAuthBridge {
            store,
            provider_id: provider_id.to_string(),
            account_id: account_id.map(str::to_string),
            kind,
        };
        let client = OAuthClient::new(eggpass_auth::EggfetchClient::new(), config);
        Ok(Self {
            provider_id: provider_id.to_string(),
            kind,
            manager: Arc::new(TokenManager::new(client, bridge)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth_types::{
        AuthConfig, AuthResolver, Credential, CredentialCapability, CredentialKind, ResolverContext,
    };
    use crate::{ChatEvent, ChatRequest, ContentPart, Message, Provider, ProviderRequestContext};
    use eggpass_auth::OAuthProviderConfig;
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    struct OAuthEnvGuard {
        previous: [Option<String>; 4],
        _env: std::sync::MutexGuard<'static, ()>,
    }

    impl OAuthEnvGuard {
        fn new(master: &str) -> Self {
            let env = crate::auth_types::test_support::lock_env();
            let names = [
                "CODEGG_MASTER_KEY",
                "CODEGG_ENCRYPTION_KEY",
                "OPENCODE_ENCRYPTION_KEY",
                "CODEGG_MASTER_KEY_FILE",
            ];
            let previous = names.map(|name| {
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

    impl Drop for OAuthEnvGuard {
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
                match value.take() {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    fn credentials(
        kind: OAuthProviderKind,
        access: &str,
        refresh: Option<&str>,
        expires_at: Option<i64>,
    ) -> Credentials {
        let mut value = serde_json::json!({
            "access_token": access,
            "token_type": "Bearer",
            "scope": "offline_access api:access",
            "client_id": "oauth-test-client",
            "issuer": kind.issuer(),
            "expires_at": expires_at,
            "obtained_at": Credentials::now_unix(),
        });
        if let Some(refresh) = refresh {
            value["refresh_token"] = serde_json::json!(refresh);
        }
        serde_json::from_value(value).expect("OAuth credentials from JSON")
    }

    fn temp_store(dir: &tempfile::TempDir) -> CredentialStore {
        CredentialStore::at_path(dir.path().join("credentials.json")).expect("credential store")
    }

    fn test_config(kind: OAuthProviderKind, base: &str) -> OAuthProviderConfig {
        OAuthProviderConfig::custom("OAuth Test", kind.issuer(), "oauth-test-client")
            .authorization_endpoint(format!("{base}/oauth2/authorize"))
            .token_endpoint(format!("{base}/oauth2/token"))
            .device_authorization_endpoint(format!("{base}/oauth2/device/code"))
            .revocation_endpoint(format!("{base}/oauth2/revoke"))
            .callback_path("/callback")
            .scopes(["openid", "offline_access", "api:access"])
            .trusted_device_host("accounts.x.ai")
            .build()
            .expect("test OAuth config")
    }

    fn oauth_binding_with_stub(
        store: CredentialStore,
        account: Option<&str>,
        kind: OAuthProviderKind,
        base: &str,
    ) -> Arc<OAuthBinding> {
        Arc::new(
            OAuthBinding::with_config_for_test(
                store,
                kind.provider_id(),
                account,
                kind,
                test_config(kind, base),
            )
            .expect("OAuth binding"),
        )
    }

    #[derive(Clone, Debug)]
    struct StubRequest {
        method: String,
        target: String,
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
    }

    struct StubResponse {
        status: u16,
        content_type: &'static str,
        body: String,
        delay: Duration,
    }

    impl StubResponse {
        fn json(body: impl Into<String>) -> Self {
            Self {
                status: 200,
                content_type: "application/json",
                body: body.into(),
                delay: Duration::ZERO,
            }
        }

        fn sse(body: impl Into<String>) -> Self {
            Self {
                status: 200,
                content_type: "text/event-stream",
                body: body.into(),
                delay: Duration::ZERO,
            }
        }

        fn status(status: u16, body: impl Into<String>) -> Self {
            Self {
                status,
                content_type: "application/json",
                body: body.into(),
                delay: Duration::ZERO,
            }
        }

        fn with_delay(mut self, delay: Duration) -> Self {
            self.delay = delay;
            self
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
                            if !response.delay.is_zero() {
                                thread::sleep(response.delay);
                            }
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
            target,
            path,
            headers,
            body,
        })
    }

    fn form_pairs(body: &str) -> HashMap<String, String> {
        url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect()
    }

    fn oauth_chat_request(model: &str) -> ChatRequest {
        ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: "hello".to_string().into(),
                }],
            }],
            model: model.to_string(),
            tools: None,
            system: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: ProviderRequestContext::default(),
        }
    }

    #[test]
    fn provider_kind_round_trips_setup_ids() {
        assert_eq!(
            OAuthProviderKind::for_provider_id(XAI_OAUTH_PROVIDER_ID),
            Some(OAuthProviderKind::Xai)
        );
        assert_eq!(
            OAuthProviderKind::for_provider_id(CHATGPT_OAUTH_PROVIDER_ID),
            Some(OAuthProviderKind::ChatGpt)
        );
        assert_eq!(OAuthProviderKind::for_provider_id("xai"), None);
        assert_eq!(OAuthProviderKind::Xai.provider_id(), XAI_OAUTH_PROVIDER_ID);
        assert_eq!(
            OAuthProviderKind::ChatGpt.provider_id(),
            CHATGPT_OAUTH_PROVIDER_ID
        );
    }

    #[test]
    fn oauth_binding_debug_never_renders_credentials() {
        let _master = OAuthEnvGuard::new("oauth-test-master-debug");
        let dir = tempfile::tempdir().expect("tmpdir");
        let store = temp_store(&dir);
        let kind = OAuthProviderKind::Xai;
        let access = "access-debug-secret";
        let refresh = "refresh-debug-secret";
        let creds = credentials(
            kind,
            access,
            Some(refresh),
            Some(Credentials::now_unix() + 3600),
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &creds)
            .expect("put oauth");
        let binding = OAuthBinding::with_config_for_test(
            store,
            kind.provider_id(),
            Some("acct"),
            kind,
            test_config(kind, "http://127.0.0.1:1"),
        )
        .expect("binding");
        let debug = format!("{binding:?}");
        assert!(debug.contains("Xai"));
        assert!(!debug.contains(access));
        assert!(!debug.contains(refresh));
        assert!(!debug.contains("oauth-test-client"));
    }

    #[test]
    fn oauth_credentials_are_encrypted_redacted_and_round_trip() {
        let _master = OAuthEnvGuard::new("oauth-test-master-roundtrip");
        let dir = tempfile::tempdir().expect("tmpdir");
        let path = dir.path().join("credentials.json");
        let store = CredentialStore::at_path(path.clone()).expect("store");
        let kind = OAuthProviderKind::ChatGpt;
        let access = "access-secret-roundtrip-123";
        let refresh = "refresh-secret-roundtrip-456";
        let creds = credentials(
            kind,
            access,
            Some(refresh),
            Some(Credentials::now_unix() + 3600),
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &creds)
            .expect("put oauth");
        let file = std::fs::read_to_string(&path).expect("file");
        for secret in [access, refresh, "oauth-test-client"] {
            assert!(
                !file.contains(secret),
                "credential file contains plaintext {secret:?}"
            );
        }
        let record = store
            .find_record(kind.provider_id(), Some("acct"))
            .expect("record");
        assert_eq!(record.kind, CredentialKind::BearerToken);
        assert!(record.encrypted_oauth.is_some());
        assert_eq!(record.scopes, vec!["offline_access", "api:access"]);
        let loaded = store
            .load_oauth_credentials(kind.provider_id(), Some("acct"), kind)
            .expect("load")
            .expect("some");
        assert_eq!(loaded.access_token(), access);
        assert_eq!(loaded.refresh_token(), Some(refresh));
        assert_eq!(loaded.client_id(), "oauth-test-client");
        assert_eq!(loaded.issuer(), kind.issuer());
        let credential = store
            .get_credential(kind.provider_id(), Some("acct"))
            .expect("credential")
            .expect("some");
        assert!(credential.is_oauth());
        assert_eq!(credential.secret, access);
        let debug = format!("{credential:?}");
        assert!(!debug.contains(access));
        assert!(!debug.contains(refresh));
        let creds_debug = format!("{creds:?}");
        assert!(!creds_debug.contains(access));
        assert!(!creds_debug.contains(refresh));
        assert!(!creds_debug.contains("oauth-test-client"));
        let reopened = CredentialStore::at_path(path).expect("reopen");
        let reloaded = reopened
            .load_oauth_credentials(kind.provider_id(), Some("acct"), kind)
            .expect("reload")
            .expect("some");
        assert_eq!(reloaded.refresh_token(), Some(refresh));
    }

    #[test]
    fn oauth_host_id_is_generated_once_and_persisted_across_reopen() {
        let _master = OAuthEnvGuard::new("oauth-test-master-host-id");
        let dir = tempfile::tempdir().expect("tmpdir");
        let path = dir.path().join("credentials.json");
        let store = CredentialStore::at_path(path.clone()).expect("store");
        let first = store.oauth_host_id().expect("host id");
        assert!(first.starts_with("urn:uuid:"), "{first}");
        assert_eq!(first.len(), 45);
        store
            .put(
                "openai",
                Some("acct"),
                CredentialKind::ApiKey,
                "sk-static",
                None,
                vec![],
            )
            .expect("static put");
        let reopened = CredentialStore::at_path(path).expect("reopen");
        assert_eq!(reopened.oauth_host_id().expect("host id from disk"), first);
        let other_dir = tempfile::tempdir().expect("tmpdir");
        let other = temp_store(&other_dir);
        assert_ne!(other.oauth_host_id().expect("other host id"), first);
    }

    #[test]
    fn oauth_store_rejects_wrong_issuer_and_reports_corruption_as_reauth() {
        let _master = OAuthEnvGuard::new("oauth-test-master-corrupt");
        let dir = tempfile::tempdir().expect("tmpdir");
        let path = dir.path().join("credentials.json");
        let store = CredentialStore::at_path(path.clone()).expect("store");
        let kind = OAuthProviderKind::Xai;

        let mut value = serde_json::to_value(credentials(
            kind,
            "access-secret",
            Some("refresh-secret"),
            Some(Credentials::now_unix() + 3600),
        ))
        .expect("json");
        value["issuer"] = serde_json::json!("https://evil.example");
        let wrong_issuer: Credentials =
            serde_json::from_value(value).expect("wrong issuer credentials");
        let error = store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &wrong_issuer)
            .expect_err("wrong issuer");
        let message = error.to_string();
        assert!(message.contains("different issuer"), "{message}");
        assert!(!message.contains("access-secret"));
        assert!(!message.contains("refresh-secret"));

        let empty = credentials(kind, "", Some("refresh-secret"), None);
        assert!(store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &empty)
            .is_err());
        assert!(store
            .put_oauth(
                "openai",
                Some("acct"),
                kind,
                &credentials(kind, "access", None, None)
            )
            .is_err());

        let decoded = decode_oauth_envelope(kind.provider_id(), kind, "not-json")
            .expect_err("corrupt envelope");
        let message = decoded.to_string();
        assert!(message.contains("reconnect the provider"), "{message}");
        assert!(!message.contains("access-secret"));
        let wrong_kind = encode_oauth_envelope(
            OAuthProviderKind::ChatGpt,
            &credentials(
                OAuthProviderKind::ChatGpt,
                "access-secret",
                Some("refresh-secret"),
                None,
            ),
        )
        .expect("encode");
        let decoded = decode_oauth_envelope(kind.provider_id(), kind, &wrong_kind)
            .expect_err("wrong provider kind");
        assert!(decoded.to_string().contains("unsupported shape"));

        let creds = credentials(
            kind,
            "access-secret-tamper",
            Some("refresh-secret-tamper"),
            None,
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &creds)
            .expect("put");
        let mut file: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read file"))
                .expect("parse file");
        file["records"][0]["encrypted_oauth"] = serde_json::json!("not-a-valid-envelope");
        std::fs::write(&path, serde_json::to_string(&file).expect("serialize file"))
            .expect("write file");
        let reopened = CredentialStore::at_path(path).expect("reopen");
        let error = reopened
            .load_oauth_credentials(kind.provider_id(), Some("acct"), kind)
            .expect_err("corrupt record");
        let message = error.to_string();
        assert!(message.contains("reconnect the provider"), "{message}");
        assert!(!message.contains("access-secret-tamper"));
        assert!(!message.contains("refresh-secret-tamper"));
        assert!(reopened
            .oauth_credentials(kind.provider_id(), Some("acct"))
            .expect("best effort read")
            .is_none());
        let error = reopened
            .get_credential(kind.provider_id(), Some("acct"))
            .expect_err("get_credential rejects corrupt oauth");
        assert!(
            error.to_string().contains("reconnect the provider"),
            "{error}"
        );
    }

    #[test]
    fn oauth_expired_record_is_refreshable_under_bearer_only() {
        let _master = OAuthEnvGuard::new("oauth-test-master-resolver");
        let dir = tempfile::tempdir().expect("tmpdir");
        let store = Arc::new(temp_store(&dir));
        let kind = OAuthProviderKind::Xai;
        let expired = Credentials::now_unix() - 120;
        let creds = credentials(kind, "expired-access", Some("refresh-token"), Some(expired));
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &creds)
            .expect("put");
        let ctx = ResolverContext {
            provider_id: kind.provider_id().to_string(),
            account_id: None,
            store: Some(store.clone()),
            capability: CredentialCapability::BearerOnly,
            ..Default::default()
        };
        let resolved = AuthResolver::new()
            .resolve(
                Some(&AuthConfig::Stored {
                    account_id: Some("acct".into()),
                }),
                &ctx,
            )
            .expect("expired OAuth token resolves as refreshable")
            .expect("resolved");
        assert_eq!(resolved.credential.secret, "expired-access");
        assert!(resolved.credential.oauth.is_some());
        let api_ctx = ResolverContext {
            provider_id: kind.provider_id().to_string(),
            account_id: None,
            store: Some(store.clone()),
            capability: CredentialCapability::ApiKeyOnly,
            ..Default::default()
        };
        let error = AuthResolver::new()
            .resolve(
                Some(&AuthConfig::Stored {
                    account_id: Some("acct".into()),
                }),
                &api_ctx,
            )
            .expect_err("API-key capability rejects bearer-only OAuth");
        assert!(
            error
                .to_string()
                .contains("is not supported by this provider path"),
            "{error}"
        );

        // Static API-key material cannot satisfy a bearer-only OAuth provider.
        let static_kind = OAuthProviderKind::ChatGpt;
        store
            .put(
                static_kind.provider_id(),
                Some("acct"),
                CredentialKind::ApiKey,
                "sk-static-for-oauth-provider",
                None,
                vec![],
            )
            .expect("static put");
        let bearer_only_ctx = ResolverContext {
            provider_id: static_kind.provider_id().to_string(),
            account_id: None,
            store: Some(store),
            capability: CredentialCapability::BearerOnly,
            ..Default::default()
        };
        let error = AuthResolver::new()
            .resolve(
                Some(&AuthConfig::Stored {
                    account_id: Some("acct".into()),
                }),
                &bearer_only_ctx,
            )
            .expect_err("bearer-only capability rejects static API key");
        let message = error.to_string();
        assert!(message.contains("complete OAuth sign-in"), "{message}");
        assert!(!message.contains("sk-static-for-oauth-provider"));
    }

    #[tokio::test]
    async fn oauth_binding_refreshes_expired_token_and_persists_rotation() {
        let _master = OAuthEnvGuard::new("oauth-test-master-refresh");
        let dir = tempfile::tempdir().expect("tmpdir");
        let path = dir.path().join("credentials.json");
        let store = CredentialStore::at_path(path.clone()).expect("store");
        let kind = OAuthProviderKind::Xai;
        let expired = credentials(
            kind,
            "old-access-token",
            Some("old-refresh-token"),
            Some(Credentials::now_unix() - 60),
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &expired)
            .expect("put");
        let server = StubServer::start(|request| {
            if request.path == "/oauth2/token" {
                StubResponse::json(
                    r#"{"access_token":"new-access-token","refresh_token":"new-refresh-token","token_type":"Bearer","expires_in":3600,"scope":"offline_access api:access"}"#,
                )
            } else {
                StubResponse::status(404, "not found")
            }
        });
        let binding = oauth_binding_with_stub(store, Some("acct"), kind, &server.base);
        assert_eq!(
            binding.access_token().await.expect("refresh"),
            "new-access-token"
        );
        assert_eq!(
            binding.access_token().await.expect("reuse"),
            "new-access-token"
        );
        let requests = server.stop();
        assert_eq!(requests.len(), 1, "one refresh request");
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/oauth2/token");
        let form = form_pairs(&requests[0].body);
        assert_eq!(
            form.get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            form.get("refresh_token").map(String::as_str),
            Some("old-refresh-token")
        );
        assert_eq!(
            form.get("client_id").map(String::as_str),
            Some("oauth-test-client")
        );
        let reloaded = CredentialStore::at_path(path)
            .expect("reopen")
            .load_oauth_credentials(kind.provider_id(), Some("acct"), kind)
            .expect("load")
            .expect("some");
        assert_eq!(reloaded.access_token(), "new-access-token");
        assert_eq!(reloaded.refresh_token(), Some("new-refresh-token"));
        assert_eq!(reloaded.client_id(), "oauth-test-client");
    }

    #[tokio::test]
    async fn oauth_refresh_coalesces_concurrent_callers() {
        let _master = OAuthEnvGuard::new("oauth-test-master-coalesce");
        let dir = tempfile::tempdir().expect("tmpdir");
        let store = temp_store(&dir);
        let kind = OAuthProviderKind::Xai;
        let expired = credentials(
            kind,
            "old-access",
            Some("refresh-coalesce"),
            Some(Credentials::now_unix() - 10),
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &expired)
            .expect("put");
        let server = StubServer::start(|request| {
            if request.path == "/oauth2/token" {
                StubResponse::json(
                    r#"{"access_token":"coalesced-access","refresh_token":"coalesced-refresh","token_type":"Bearer","expires_in":3600}"#,
                )
                .with_delay(Duration::from_millis(150))
            } else {
                StubResponse::status(404, "not found")
            }
        });
        let binding = oauth_binding_with_stub(store, Some("acct"), kind, &server.base);
        let mut handles = Vec::new();
        for _ in 0..8 {
            let binding = Arc::clone(&binding);
            handles.push(tokio::spawn(async move {
                tokio::task::yield_now().await;
                binding.access_token().await
            }));
        }
        for handle in handles {
            let token = handle.await.expect("join").expect("token");
            assert_eq!(token, "coalesced-access");
        }
        let requests = server.stop();
        let token_requests = requests
            .iter()
            .filter(|request| request.path == "/oauth2/token")
            .count();
        assert_eq!(
            token_requests, 1,
            "concurrent refresh must coalesce to one token request"
        );
    }

    #[tokio::test]
    async fn oauth_chat_completions_refreshes_once_and_retries_after_401() {
        let _master = OAuthEnvGuard::new("oauth-test-master-401-ok");
        let dir = tempfile::tempdir().expect("tmpdir");
        let store = temp_store(&dir);
        let kind = OAuthProviderKind::Xai;
        let creds = credentials(
            kind,
            "old-access",
            Some("401-refresh"),
            Some(Credentials::now_unix() + 3600),
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &creds)
            .expect("put");
        let server = StubServer::start(|request| match request.path.as_str() {
            "/oauth2/token" => StubResponse::json(
                r#"{"access_token":"fresh-access","refresh_token":"fresh-refresh","token_type":"Bearer","expires_in":3600}"#,
            ),
            "/v1/chat/completions" => {
                if request.header("authorization") == Some("Bearer fresh-access") {
                    StubResponse::sse(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                    )
                } else {
                    StubResponse::status(401, r#"{"error":{"message":"expired"}}"#)
                }
            }
            _ => StubResponse::status(404, "not found"),
        });
        let binding = oauth_binding_with_stub(store, Some("acct"), kind, &server.base);
        let provider = crate::openai_compatible::OpenAiCompatibleProvider::simple_with_credential(
            kind.provider_id(),
            "x.ai (OAuth)",
            Credential::oauth_bearer("old-access", None, binding),
            &format!("{}/v1", server.base),
        );
        let mut events = provider
            .stream(&oauth_chat_request("grok-test"))
            .await
            .expect("stream starts");
        let mut text = String::new();
        while let Some(event) = events.next().await {
            if let ChatEvent::TextDelta(delta) = event.expect("event") {
                text.push_str(&delta);
            }
        }
        assert_eq!(text, "ok");
        let requests = server.stop();
        let token_requests: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/oauth2/token")
            .collect();
        assert_eq!(token_requests.len(), 1, "exactly one refresh request");
        let token_form = form_pairs(&token_requests[0].body);
        assert_eq!(
            token_form.get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            token_form.get("refresh_token").map(String::as_str),
            Some("401-refresh")
        );
        let chat_requests: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/v1/chat/completions")
            .collect();
        assert_eq!(chat_requests.len(), 2, "original request plus one retry");
        assert_eq!(
            chat_requests[0].header("authorization"),
            Some("Bearer old-access")
        );
        assert_eq!(
            chat_requests[1].header("authorization"),
            Some("Bearer fresh-access")
        );
        assert_eq!(chat_requests[0].body, chat_requests[1].body);
    }

    #[tokio::test]
    async fn oauth_chat_completions_401_retry_is_bounded_to_one_refresh() {
        let _master = OAuthEnvGuard::new("oauth-test-master-401-bound");
        let dir = tempfile::tempdir().expect("tmpdir");
        let store = temp_store(&dir);
        let kind = OAuthProviderKind::Xai;
        let creds = credentials(
            kind,
            "old-access",
            Some("401-refresh-bounded"),
            Some(Credentials::now_unix() + 3600),
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &creds)
            .expect("put");
        let server = StubServer::start(|request| match request.path.as_str() {
            "/oauth2/token" => StubResponse::json(
                r#"{"access_token":"still-rejected","token_type":"Bearer","expires_in":3600}"#,
            ),
            "/v1/chat/completions" => {
                StubResponse::status(401, r#"{"error":{"message":"rejected"}}"#)
            }
            _ => StubResponse::status(404, "not found"),
        });
        let binding = oauth_binding_with_stub(store, Some("acct"), kind, &server.base);
        let provider = crate::openai_compatible::OpenAiCompatibleProvider::simple_with_credential(
            kind.provider_id(),
            "x.ai (OAuth)",
            Credential::oauth_bearer("old-access", None, binding),
            &format!("{}/v1", server.base),
        );
        let result = provider.stream(&oauth_chat_request("grok-test")).await;
        assert!(result.is_err(), "persistent 401 must fail the request");
        let requests = server.stop();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/oauth2/token")
                .count(),
            1,
            "refresh runs at most once"
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.path == "/v1/chat/completions")
                .count(),
            2,
            "request is replayed at most once"
        );
    }

    #[tokio::test]
    async fn oauth_chatgpt_responses_refreshes_once_and_retries_after_401() {
        let _master = OAuthEnvGuard::new("oauth-test-master-chatgpt-401");
        let dir = tempfile::tempdir().expect("tmpdir");
        let store = temp_store(&dir);
        let kind = OAuthProviderKind::ChatGpt;
        let creds = credentials(
            kind,
            "old-chatgpt-access",
            Some("chatgpt-refresh"),
            Some(Credentials::now_unix() + 3600),
        );
        store
            .put_oauth(kind.provider_id(), Some("acct"), kind, &creds)
            .expect("put");
        let server = StubServer::start(|request| match request.path.as_str() {
            "/oauth2/token" => StubResponse::json(
                r#"{"access_token":"fresh-chatgpt-access","refresh_token":"fresh-chatgpt-refresh","token_type":"Bearer","expires_in":3600}"#,
            ),
            "/v1/responses" => {
                if request.header("authorization") == Some("Bearer fresh-chatgpt-access") {
                    StubResponse::sse(
                        "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"model\":\"gpt-5.4\"}}\n\nevent: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1,\"total_tokens\":2}}}\n\n",
                    )
                } else {
                    StubResponse::status(401, r#"{"error":{"message":"expired"}}"#)
                }
            }
            _ => StubResponse::status(404, "not found"),
        });
        let binding = oauth_binding_with_stub(store, Some("acct"), kind, &server.base);
        let provider = crate::chatgpt::ChatGptProvider::new(
            kind.provider_id(),
            "ChatGPT (OAuth)",
            Credential::oauth_bearer("old-chatgpt-access", None, binding),
            &format!("{}/v1", server.base),
        );
        let mut events = provider
            .stream(&oauth_chat_request("gpt-5.4"))
            .await
            .expect("stream starts");
        let mut text = String::new();
        while let Some(event) = events.next().await {
            if let ChatEvent::TextDelta(delta) = event.expect("event") {
                text.push_str(&delta);
            }
        }
        assert_eq!(text, "ok");
        let requests = server.stop();
        let responses: Vec<_> = requests
            .iter()
            .filter(|request| request.path == "/v1/responses")
            .collect();
        assert_eq!(responses.len(), 2);
        assert_eq!(
            responses[0].header("authorization"),
            Some("Bearer old-chatgpt-access")
        );
        assert_eq!(
            responses[1].header("authorization"),
            Some("Bearer fresh-chatgpt-access")
        );
        assert_eq!(responses[0].body, responses[1].body);
        let body: serde_json::Value =
            serde_json::from_str(&responses[1].body).expect("responses body");
        assert_eq!(body["stream"], serde_json::json!(true));
        assert_eq!(body["store"], serde_json::json!(false));
        assert!(body["input"].is_array());
        assert!(requests
            .iter()
            .any(|request| request.path == "/oauth2/token"));
    }

    #[tokio::test]
    async fn oauth_catalog_entries_build_providers_on_oauth_test_origin() {
        let server = StubServer::start(|request| {
            if request.path == "/v1/models" {
                if request.header("authorization") == Some("Bearer chatgpt-catalog-token") {
                    StubResponse::json(
                        r#"{"models":[{"slug":"gpt-oauth-test","visibility":"list","display_name":"GPT OAuth Test"}]}"#,
                    )
                } else {
                    StubResponse::json(
                        r#"{"data":[{"id":"grok-oauth-test","name":"Grok OAuth Test"}]}"#,
                    )
                }
            } else {
                StubResponse::status(404, "not found")
            }
        });
        let base = format!("{}/v1", server.base);
        let xai_guard =
            crate::setup_catalog::set_oauth_test_base(crate::setup_catalog::XAI_OAUTH_ID, &base);
        let chatgpt_guard = crate::setup_catalog::set_oauth_test_base(
            crate::setup_catalog::CHATGPT_OAUTH_ID,
            &base,
        );
        let xai = crate::setup_catalog::build_durable_provider(
            crate::XAI_OAUTH_PROVIDER_ID,
            Credential::bearer("xai-catalog-token", None),
            None,
            "x.ai (OAuth)",
        )
        .expect("xai oauth provider");
        let models = xai.models().await.expect("xai models");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "grok-oauth-test");
        let chatgpt = crate::setup_catalog::build_durable_provider(
            crate::CHATGPT_OAUTH_PROVIDER_ID,
            Credential::bearer("chatgpt-catalog-token", None),
            None,
            "ChatGPT (OAuth)",
        )
        .expect("chatgpt oauth provider");
        let models = chatgpt.models().await.expect("chatgpt models");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-oauth-test");
        drop(xai_guard);
        drop(chatgpt_guard);
        let requests = server.stop();
        assert_eq!(requests.len(), 2);
        assert!(requests
            .iter()
            .all(|request| request.method == "GET" && request.path == "/v1/models"));
        assert!(requests
            .iter()
            .any(|request| request.header("authorization") == Some("Bearer xai-catalog-token")));
        assert!(requests.iter().any(|request| {
            request.header("authorization") == Some("Bearer chatgpt-catalog-token")
        }));
    }
}
