//! Dedicated encrypted SSH password store (ADR-0104, R003).
//!
//! Host rows keep only a `has_password` flag. Passwords live in their own
//! private file under the daemon remote directory, encrypted with the CodeGG
//! master key and written atomically with owner-only permissions. Errors never
//! carry plaintext, ciphertext or password length.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use codegg_providers::crypto::{decrypt_from_string, encrypt_to_string};

const FILE_VERSION: u32 = 1;
const CREDENTIALS_FILENAME: &str = "credentials.json";

#[derive(Debug, Error)]
pub enum RemoteCredentialError {
    #[error("invalid remote credential request: {0}")]
    Invalid(String),
    #[error("remote credential store is corrupt: {0}")]
    Corrupt(String),
    #[error("remote credential store permissions are insecure")]
    InsecurePermissions,
    #[error("remote credential master key is unavailable")]
    KeyUnavailable,
    #[error("remote credential encryption failed")]
    Crypto,
    #[error("remote credential storage error: {0}")]
    Io(String),
}

impl From<std::io::Error> for RemoteCredentialError {
    fn from(error: std::io::Error) -> Self {
        // Strip OS paths and content from IO messages at the boundary.
        let kind = error.kind();
        Self::Io(format!("{kind:?}"))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct CredentialFile {
    version: u32,
    #[serde(default)]
    hosts: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct RemoteCredentialStore {
    path: PathBuf,
}

impl RemoteCredentialStore {
    /// Store at `<data_dir>/remote/credentials.json`.
    pub fn new(data_dir: PathBuf) -> Self {
        Self::at_path(data_dir.join("remote").join(CREDENTIALS_FILENAME))
    }

    pub fn at_path(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Encrypt and store one host password. Existing passwords for other hosts
    /// are preserved; writing is atomic through a private temporary file.
    pub fn store_password(
        &self,
        host_id: &str,
        password: &str,
    ) -> Result<(), RemoteCredentialError> {
        validate_host_id(host_id)?;
        if password.is_empty() {
            return Err(RemoteCredentialError::Invalid(
                "password must not be empty".to_string(),
            ));
        }
        let mut file = self.load_for_write()?;
        let master_key = self.resolve_write_key(&file)?;
        let encrypted = encrypt_to_string(password, master_key.expose())
            .map_err(|_| RemoteCredentialError::Crypto)?;
        file.hosts.insert(host_id.to_string(), encrypted);
        file.version = FILE_VERSION;
        self.write_atomic(&file)
    }

    /// Decrypt one stored host password, or None when no record exists.
    pub fn load_password(&self, host_id: &str) -> Result<Option<String>, RemoteCredentialError> {
        validate_host_id(host_id)?;
        let file = self.load_existing()?;
        let Some(encrypted) = file.hosts.get(host_id) else {
            return Ok(None);
        };
        let master_key = codegg_config::encryption::master_key_with_source()
            .map(|(key, _)| key)
            .ok_or(RemoteCredentialError::KeyUnavailable)?;
        let plain = decrypt_from_string(encrypted, &master_key)
            .map_err(|_| RemoteCredentialError::Corrupt("decryption failed".to_string()))?;
        Ok(Some(plain))
    }

    /// Remove one host password. Returns true when a record was removed.
    pub fn remove_password(&self, host_id: &str) -> Result<bool, RemoteCredentialError> {
        validate_host_id(host_id)?;
        let mut file = self.load_for_write()?;
        let removed = file.hosts.remove(host_id).is_some();
        if removed {
            file.version = FILE_VERSION;
            self.write_atomic(&file)?;
        }
        Ok(removed)
    }

    pub fn contains_password(&self, host_id: &str) -> Result<bool, RemoteCredentialError> {
        validate_host_id(host_id)?;
        Ok(self.load_existing()?.hosts.contains_key(host_id))
    }

    fn load_for_write(&self) -> Result<CredentialFile, RemoteCredentialError> {
        if !self.path.exists() {
            return Ok(CredentialFile {
                version: FILE_VERSION,
                hosts: BTreeMap::new(),
            });
        }
        self.load_existing()
    }

    fn load_existing(&self) -> Result<CredentialFile, RemoteCredentialError> {
        if !self.path.exists() {
            return Ok(CredentialFile {
                version: FILE_VERSION,
                hosts: BTreeMap::new(),
            });
        }
        ensure_private_file(&self.path)?;
        let text = fs::read_to_string(&self.path).map_err(RemoteCredentialError::from)?;
        let file: CredentialFile = serde_json::from_str(&text)
            .map_err(|_| RemoteCredentialError::Corrupt("invalid JSON".to_string()))?;
        if file.version != FILE_VERSION {
            return Err(RemoteCredentialError::Corrupt(
                "unsupported credential file version".to_string(),
            ));
        }
        Ok(file)
    }

    fn resolve_write_key(
        &self,
        file: &CredentialFile,
    ) -> Result<codegg_config::encryption::ManagedMasterKey, RemoteCredentialError> {
        if codegg_config::encryption::master_key_with_source().is_some() {
            return codegg_config::encryption::get_or_create_master_key_for_store(true)
                .map_err(|_| RemoteCredentialError::KeyUnavailable);
        }
        let fresh = file.hosts.is_empty();
        codegg_config::encryption::get_or_create_master_key_for_store(fresh)
            .map_err(|_| RemoteCredentialError::KeyUnavailable)
    }

    fn write_atomic(&self, file: &CredentialFile) -> Result<(), RemoteCredentialError> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| RemoteCredentialError::Invalid("path has no parent".to_string()))?;
        ensure_private_dir(parent)?;
        let mut body = serde_json::to_string_pretty(file)
            .map_err(|_| RemoteCredentialError::Corrupt("serialization failed".to_string()))?;
        body.push('\n');
        let tmp = self.path.with_file_name(format!(
            ".credentials.tmp-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let result = (|| -> Result<(), RemoteCredentialError> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut handle = options.open(&tmp).map_err(RemoteCredentialError::from)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                handle
                    .set_permissions(fs::Permissions::from_mode(0o600))
                    .map_err(RemoteCredentialError::from)?;
            }
            handle
                .write_all(body.as_bytes())
                .map_err(RemoteCredentialError::from)?;
            handle.sync_all().map_err(RemoteCredentialError::from)?;
            drop(handle);
            fs::rename(&tmp, &self.path).map_err(RemoteCredentialError::from)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

fn validate_host_id(host_id: &str) -> Result<(), RemoteCredentialError> {
    if host_id.is_empty()
        || host_id.len() > 128
        || host_id
            .bytes()
            .any(|byte| !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
    {
        return Err(RemoteCredentialError::Invalid(
            "host id must be a bounded identifier".to_string(),
        ));
    }
    Ok(())
}

fn ensure_private_dir(path: &Path) -> Result<(), RemoteCredentialError> {
    fs::create_dir_all(path).map_err(RemoteCredentialError::from)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let metadata = fs::symlink_metadata(path).map_err(RemoteCredentialError::from)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(RemoteCredentialError::InsecurePermissions);
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(RemoteCredentialError::from)?;
        let metadata = fs::symlink_metadata(path).map_err(RemoteCredentialError::from)?;
        if metadata.mode() & 0o077 != 0 {
            return Err(RemoteCredentialError::InsecurePermissions);
        }
    }
    Ok(())
}

fn ensure_private_file(path: &Path) -> Result<(), RemoteCredentialError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(path).map_err(RemoteCredentialError::from)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(RemoteCredentialError::InsecurePermissions);
        }
        if metadata.mode() & 0o077 != 0 {
            return Err(RemoteCredentialError::InsecurePermissions);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    const TEST_KEY: &str = "unit-test-remote-credential-key";

    fn env_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    struct KeyGuard;
    impl Drop for KeyGuard {
        fn drop(&mut self) {
            std::env::remove_var("CODEGG_MASTER_KEY");
        }
    }

    fn with_test_key<R>(f: impl FnOnce() -> R) -> R {
        let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("CODEGG_MASTER_KEY", TEST_KEY);
        let _key_guard = KeyGuard;
        f()
    }

    #[test]
    fn stores_encrypted_owner_only_and_round_trips_without_plaintext_on_disk() {
        with_test_key(|| {
            let dir = tempfile::tempdir().unwrap();
            let store = RemoteCredentialStore::new(dir.path().to_path_buf());
            store
                .store_password("rh_test", "password-value-not-on-disk")
                .unwrap();
            let raw = fs::read_to_string(store.path()).unwrap();
            assert!(!raw.contains("password-value-not-on-disk"));
            assert_eq!(
                store.load_password("rh_test").unwrap().as_deref(),
                Some("password-value-not-on-disk")
            );
            assert!(store.contains_password("rh_test").unwrap());
            assert!(store.remove_password("rh_test").unwrap());
            assert!(!store.remove_password("rh_test").unwrap());
            assert_eq!(store.load_password("rh_test").unwrap(), None);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let dir_mode = fs::metadata(dir.path().join("remote"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777;
                let file_mode = fs::metadata(store.path()).unwrap().permissions().mode() & 0o777;
                assert_eq!(dir_mode, 0o700);
                assert_eq!(file_mode, 0o600);
            }
        });
    }

    #[test]
    fn corrupt_or_insecure_store_is_refused() {
        with_test_key(|| {
            let dir = tempfile::tempdir().unwrap();
            let store = RemoteCredentialStore::new(dir.path().to_path_buf());
            store.store_password("rh_test", "secret-value").unwrap();
            fs::write(store.path(), "not json").unwrap();
            assert!(matches!(
                store.load_password("rh_test"),
                Err(RemoteCredentialError::Corrupt(_))
            ));
            fs::write(
                store.path(),
                r#"{"version":1,"hosts":{"rh_x":"bad-ciphertext"}}"#,
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(store.path(), fs::Permissions::from_mode(0o600)).unwrap();
            }
            assert!(matches!(
                store.load_password("rh_x"),
                Err(RemoteCredentialError::Corrupt(_))
            ));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(store.path(), fs::Permissions::from_mode(0o644)).unwrap();
                assert!(matches!(
                    store.load_password("rh_x"),
                    Err(RemoteCredentialError::InsecurePermissions)
                ));
            }
        });
    }
}
