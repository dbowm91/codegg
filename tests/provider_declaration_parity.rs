use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use codegg::core::eggpool::ProviderConnectionProvisioner;
use codegg::core::session_selection::connection_credential_locators;
use codegg::identity::ProviderConnectionId;
use codegg::provider::{register_builtin_with_config_for_turn, CredentialStore, ProviderRegistry};
use codegg_core::provider_connections::{ProviderConnectionState, ProviderConnectionStore};
use sqlx::sqlite::SqlitePoolOptions;

const CONNECTION_ID: &str = "declaration-parity";
const DECLARED_KEY: &str = "declared-parity-key";
const MASTER_KEY: &str = "provider-declaration-parity-synthetic-master";
const ENV_NAMES: [&str; 10] = [
    "HOME",
    "XDG_CONFIG_HOME",
    "APPDATA",
    "USERPROFILE",
    "CODEGG_TUI_CONFIG",
    "CODEGG_MASTER_KEY",
    "CODEGG_ENCRYPTION_KEY",
    "OPENCODE_ENCRYPTION_KEY",
    "CODEGG_MASTER_KEY_FILE",
    "OPENAI_API_KEY",
];

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct IsolatedEnvironment {
    previous: [Option<OsString>; ENV_NAMES.len()],
    _lock: MutexGuard<'static, ()>,
}

impl IsolatedEnvironment {
    fn new(home: &Path) -> Self {
        let lock = ENV_LOCK.lock().expect("environment lock");
        let previous = ENV_NAMES.map(std::env::var_os);
        for name in ENV_NAMES {
            std::env::remove_var(name);
        }
        std::env::set_var("HOME", home);
        std::env::set_var("USERPROFILE", home);
        std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
        std::env::set_var("APPDATA", home.join("AppData").join("Roaming"));
        std::env::set_var("CODEGG_MASTER_KEY", MASTER_KEY);
        Self {
            previous,
            _lock: lock,
        }
    }
}

impl Drop for IsolatedEnvironment {
    fn drop(&mut self) {
        for (name, value) in ENV_NAMES.into_iter().zip(self.previous.iter_mut()) {
            if let Some(value) = value.take() {
                std::env::set_var(name, value);
            } else {
                std::env::remove_var(name);
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct TurnAuthSnapshot {
    connection_id: String,
    registration_key: String,
    provider_ref: String,
    account_ref: String,
    credential: String,
}

fn write_handwritten_declaration(config_path: &Path, auth: &str) {
    let contents = format!(
        r#"{{
  "version": "1",
  "connections": {{
    "{CONNECTION_ID}": {{
      "provider_kind": "openai",
      "display_name": "declaration-parity",
      "endpoint": "https://api.openai.com/v1",
      "tls_policy": "required",
      "auth": {auth},
      "enabled": true
    }}
  }}
}}
"#
    );
    std::fs::write(config_path, contents).expect("write hand-written global declaration");
}

async fn materialized_turn_auth(
    pool: &sqlx::SqlitePool,
    credentials: &Arc<CredentialStore>,
) -> TurnAuthSnapshot {
    let connection_store = ProviderConnectionStore::new(pool.clone());
    let id = ProviderConnectionId::parse(CONNECTION_ID).expect("valid connection id");
    let connection = connection_store
        .get(&id)
        .await
        .expect("read materialized connection")
        .expect("declaration materializes a connection");
    assert_eq!(
        connection.state,
        ProviderConnectionState::Active,
        "a resolved declaration must materialize as Active"
    );
    let binding = connection
        .secret_binding
        .as_ref()
        .expect("an authenticated connection must have a secret binding");
    assert_eq!(
        binding.provider_ref, "openai",
        "the materialized binding must name its declared provider"
    );
    assert_eq!(
        binding.account_ref, CONNECTION_ID,
        "the materialized binding must use the declaration account"
    );

    let mut locators = connection_credential_locators(&connection_store).await;
    assert_eq!(
        locators.len(),
        1,
        "the sole active bound declaration must produce one turn locator"
    );
    let (registration_key, locator) = locators
        .pop()
        .expect("the active declaration has a turn locator");
    assert_eq!(
        registration_key, "openai",
        "one active connection registers under its provider kind"
    );
    assert_eq!(
        locator.provider_ref, binding.provider_ref,
        "the turn locator must follow the materialized provider binding"
    );
    assert_eq!(
        locator.account_ref, binding.account_ref,
        "the turn locator must follow the materialized account binding"
    );

    let credential = credentials
        .get_credential(&locator.provider_ref, Some(&locator.account_ref))
        .expect("resolve the exact bound credential")
        .expect("the active binding must refer to a stored credential");
    assert_eq!(
        credential.secret, DECLARED_KEY,
        "the turn locator must resolve the declared synthetic credential"
    );
    let mut registry = ProviderRegistry::new();
    register_builtin_with_config_for_turn(
        &mut registry,
        &codegg::config::schema::Config::default(),
        "openai",
        &registration_key,
        Some(&locator),
        Some(credentials),
    )
    .expect("the turn registry must resolve this connection's credential");
    assert!(
        registry.get(&registration_key).is_some(),
        "the resolved connection must register a turn-capable provider"
    );

    TurnAuthSnapshot {
        connection_id: connection.id.to_string(),
        registration_key,
        provider_ref: locator.provider_ref,
        account_ref: locator.account_ref,
        credential: credential.secret,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn inline_and_stored_declarations_materialize_the_same_active_turn_credential() {
    let directory = tempfile::tempdir().expect("isolated config and credential directory");
    let _environment = IsolatedEnvironment::new(directory.path());
    let fallback_path =
        codegg::config::paths::global_config_path().expect("isolated global config path");
    let config_dir = fallback_path
        .parent()
        .expect("global config path has a parent");
    std::fs::create_dir_all(config_dir).expect("create isolated global config directory");
    let config_path = config_dir.join("codegg.jsonc");
    assert!(
        config_path.starts_with(directory.path()),
        "the declaration file must stay inside the temporary directory"
    );
    let credentials = Arc::new(
        CredentialStore::at_path(directory.path().join("credentials/credentials.json"))
            .expect("isolated credential store"),
    );
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory pool");
    codegg_core::session::schema::migrate(&pool)
        .await
        .expect("migrate in-memory provider connection pool");
    let provisioner = ProviderConnectionProvisioner::with_credential_store_and_config_path(
        pool.clone(),
        Some(credentials.clone()),
        config_path.clone(),
    );

    write_handwritten_declaration(
        &config_path,
        r#"{ "type": "api_key", "value": "declared-parity-key" }"#,
    );
    assert_eq!(
        codegg::config::paths::global_config_path().as_deref(),
        Some(config_path.as_path()),
        "the provisioner must read the temporary global declaration file"
    );
    let listed = provisioner
        .list()
        .await
        .expect("listing reconciles the inline-key declaration without network access");
    assert_eq!(
        listed.len(),
        1,
        "the inline declaration must be visible after reconciliation"
    );
    let inline = materialized_turn_auth(&pool, &credentials).await;

    let existing_credential = credentials
        .get_credential("openai", Some(CONNECTION_ID))
        .expect("read existing stored credential")
        .expect("inline reconciliation must persist the resolved credential");
    assert_eq!(
        existing_credential.secret, DECLARED_KEY,
        "the stored-auth phase must start with the same credential already present"
    );
    write_handwritten_declaration(
        &config_path,
        r#"{ "type": "stored", "account_id": "declaration-parity" }"#,
    );
    provisioner
        .list()
        .await
        .expect("listing reconciles the stored-key declaration without network access");
    let stored = materialized_turn_auth(&pool, &credentials).await;

    assert_eq!(
        stored, inline,
        "moving the declaration auth source to the existing store entry must preserve the connection and turn credential"
    );
    pool.close().await;
}
