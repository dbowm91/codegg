//! Durable remote SSH host records and endpoint identity (ADR-0105, R003).
//!
//! The table stores connection metadata only. Password material lives in the
//! dedicated encrypted credential file (`src/remote/credentials.rs`); this
//! module stores only `has_password`. Deleting a host writes a tombstone and
//! preserves every remote workspace, project and session row.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::fmt;
use thiserror::Error;

use crate::storage::immediate::begin_immediate;
use crate::workspace::RemoteHostRef;

pub const MAX_REMOTE_HOST_DISPLAY_NAME_BYTES: usize = 128;
pub const MAX_REMOTE_HOST_ADDRESS_BYTES: usize = 253;
pub const MAX_REMOTE_HOST_USER_BYTES: usize = 64;
pub const MAX_REMOTE_HOST_PATH_BYTES: usize = 4096;
pub const DEFAULT_REMOTE_HOST_PORT: u16 = 22;

#[derive(Debug, Error)]
pub enum RemoteHostError {
    #[error("invalid remote host: {0}")]
    Invalid(String),
    #[error("remote host not found")]
    NotFound,
    #[error("remote host storage error: {0}")]
    Storage(String),
}

impl From<sqlx::Error> for RemoteHostError {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteConfigSource {
    #[default]
    Codegg,
    System,
}

impl RemoteConfigSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Codegg => "codegg",
            Self::System => "system",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "codegg" => Some(Self::Codegg),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteIdentityReference {
    File { path: String },
    AgentSocket { path: String },
}

impl RemoteIdentityReference {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::File { .. } => "file",
            Self::AgentSocket { .. } => "agent_socket",
        }
    }

    pub fn path(&self) -> &str {
        match self {
            Self::File { path } | Self::AgentSocket { path } => path,
        }
    }
}

/// Caller-supplied host settings. Never contains a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteHostInput {
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub config_source: RemoteConfigSource,
    pub identity: Option<RemoteIdentityReference>,
    pub node_binary: Option<String>,
}

/// Canonicalized host settings used for storage and endpoint identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedRemoteHost {
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub config_source: RemoteConfigSource,
    pub identity: Option<RemoteIdentityReference>,
    pub node_binary: Option<String>,
    /// Normalized (user, lowercase host, port) unique key.
    pub endpoint_key: String,
}

fn valid_host_component(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_REMOTE_HOST_ADDRESS_BYTES
        && !host.starts_with('-')
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
}

fn valid_user_component(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= MAX_REMOTE_HOST_USER_BYTES
        && user
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

fn validate_path(field: &str, value: &str) -> Result<(), RemoteHostError> {
    if value.is_empty()
        || value.len() > MAX_REMOTE_HOST_PATH_BYTES
        || value
            .chars()
            .any(|ch| ch == '\0' || ch == '\n' || ch == '\r')
    {
        return Err(RemoteHostError::Invalid(format!(
            "{field} must be a bounded path without control characters"
        )));
    }
    Ok(())
}

/// Node override: either the default executable name `codegg` or a single
/// absolute POSIX path without shell metacharacters.
pub fn validate_node_binary(value: &str) -> Result<(), RemoteHostError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_REMOTE_HOST_PATH_BYTES {
        return Err(RemoteHostError::Invalid(
            "node binary must be a bounded path".to_string(),
        ));
    }
    if trimmed == "codegg" {
        return Ok(());
    }
    if !trimmed.starts_with('/') {
        return Err(RemoteHostError::Invalid(
            "node binary must be 'codegg' or an absolute path".to_string(),
        ));
    }
    let valid = trimmed.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_' | b'+' | b'@')
    });
    if !valid || trimmed.contains("//") || trimmed.split('/').any(|part| part == "..") {
        return Err(RemoteHostError::Invalid(
            "node binary path contains unsupported characters or traversal".to_string(),
        ));
    }
    Ok(())
}

impl RemoteHostInput {
    pub fn normalize(&self) -> Result<NormalizedRemoteHost, RemoteHostError> {
        let host = self.host.trim();
        if !valid_host_component(host) {
            return Err(RemoteHostError::Invalid(
                "host must be a bounded address that does not start with '-'".to_string(),
            ));
        }
        if self.port == 0 {
            return Err(RemoteHostError::Invalid(
                "port must be between 1 and 65535".to_string(),
            ));
        }
        let user = self
            .user
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(user) = user.as_deref() {
            if !valid_user_component(user) {
                return Err(RemoteHostError::Invalid(
                    "user must be a bounded SSH user name".to_string(),
                ));
            }
        }
        let mut display_name = self.display_name.trim().to_string();
        if display_name.is_empty() {
            display_name = host.to_string();
        }
        if display_name.len() > MAX_REMOTE_HOST_DISPLAY_NAME_BYTES
            || display_name.chars().any(char::is_control)
        {
            return Err(RemoteHostError::Invalid(
                "display name must be bounded and contain no control characters".to_string(),
            ));
        }
        if let Some(identity) = &self.identity {
            validate_path("identity path", identity.path())?;
        }
        let node_binary = self
            .node_binary
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(node_binary) = node_binary.as_deref() {
            validate_node_binary(node_binary)?;
        }
        let endpoint_key = endpoint_key(user.as_deref(), host, self.port);
        Ok(NormalizedRemoteHost {
            display_name,
            host: host.to_string(),
            port: self.port,
            user,
            config_source: self.config_source,
            identity: self.identity.clone(),
            node_binary,
            endpoint_key,
        })
    }
}

/// Normalized endpoint identity. Host case does not create a second identity;
/// the SSH user remains case-sensitive.
pub fn endpoint_key(user: Option<&str>, host: &str, port: u16) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}",
        user.unwrap_or(""),
        host.trim().to_ascii_lowercase(),
        port
    )
}

/// Generate a fresh opaque host identity accepted by [RemoteHostRef].
pub fn new_remote_host_id() -> RemoteHostRef {
    RemoteHostRef::parse(&format!("rh_{}", uuid::Uuid::new_v4().simple()))
        .expect("generated remote host id satisfies the identity lexical contract")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteHostRecord {
    pub id: RemoteHostRef,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub config_source: RemoteConfigSource,
    pub identity: Option<RemoteIdentityReference>,
    pub node_binary: Option<String>,
    pub has_password: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

impl RemoteHostRecord {
    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }
}

impl fmt::Display for RemoteHostRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}@{})", self.id.as_str(), self.host, self.port)
    }
}

fn row_to_record(row: sqlx::sqlite::SqliteRow) -> Result<RemoteHostRecord, RemoteHostError> {
    let id: String = row.try_get("id")?;
    let display_name: String = row.try_get("display_name")?;
    let host: String = row.try_get("host")?;
    let port: i64 = row.try_get("port")?;
    let user: Option<String> = row.try_get("user_name")?;
    let config_source: String = row.try_get("config_source")?;
    let identity_kind: Option<String> = row.try_get("identity_kind")?;
    let identity_path: Option<String> = row.try_get("identity_path")?;
    let node_binary: Option<String> = row.try_get("node_binary")?;
    let has_password: i64 = row.try_get("has_password")?;
    let created_ms: i64 = row.try_get("time_created")?;
    let updated_ms: i64 = row.try_get("time_updated")?;
    let deleted_ms: Option<i64> = row.try_get("deleted_at")?;
    let identity = match (identity_kind.as_deref(), identity_path) {
        (None, None) => None,
        (Some("file"), Some(path)) => Some(RemoteIdentityReference::File { path }),
        (Some("agent_socket"), Some(path)) => Some(RemoteIdentityReference::AgentSocket { path }),
        _ => {
            return Err(RemoteHostError::Storage(
                "stored remote host identity reference is malformed".to_string(),
            ))
        }
    };
    let config_source = RemoteConfigSource::parse(&config_source).ok_or_else(|| {
        RemoteHostError::Storage("stored remote host config source is unknown".to_string())
    })?;
    let to_time = |ms: i64| {
        DateTime::<Utc>::from_timestamp_millis(ms).ok_or_else(|| {
            RemoteHostError::Storage("stored remote host timestamp is invalid".to_string())
        })
    };
    Ok(RemoteHostRecord {
        id: RemoteHostRef::parse(&id).map_err(|_| {
            RemoteHostError::Storage("stored remote host id is invalid".to_string())
        })?,
        display_name,
        host,
        port: u16::try_from(port).map_err(|_| {
            RemoteHostError::Storage("stored remote host port is invalid".to_string())
        })?,
        user,
        config_source,
        identity,
        node_binary,
        has_password: has_password != 0,
        created_at: to_time(created_ms)?,
        updated_at: to_time(updated_ms)?,
        deleted_at: deleted_ms.map(to_time).transpose()?,
    })
}

#[derive(Debug, Clone)]
pub struct RemoteHostStore {
    pool: sqlx::SqlitePool,
}

impl RemoteHostStore {
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Self { pool }
    }

    /// Insert a new host or update/revive the row for the same normalized
    /// endpoint, preserving its stable id and creation time.
    pub async fn upsert(
        &self,
        input: &RemoteHostInput,
        has_password: bool,
    ) -> Result<RemoteHostRecord, RemoteHostError> {
        let normalized = input.normalize()?;
        let now_ms = Utc::now().timestamp_millis();
        let mut tx = begin_immediate(&self.pool).await?;
        let existing = sqlx::query("SELECT id FROM remote_host WHERE endpoint_key = ?")
            .bind(&normalized.endpoint_key)
            .fetch_optional(&mut **tx)
            .await?;

        let (identity_kind, identity_path) = match &normalized.identity {
            None => (None, None),
            Some(RemoteIdentityReference::File { path }) => (Some("file"), Some(path.clone())),
            Some(RemoteIdentityReference::AgentSocket { path }) => {
                (Some("agent_socket"), Some(path.clone()))
            }
        };
        let id = match existing {
            Some(row) => {
                let id: String = row.try_get("id")?;
                sqlx::query(
                    r#"UPDATE remote_host SET
                        display_name = ?, host = ?, port = ?, user_name = ?,
                        config_source = ?, identity_kind = ?, identity_path = ?,
                        node_binary = ?, has_password = ?, time_updated = ?,
                        deleted_at = NULL
                       WHERE endpoint_key = ?"#,
                )
                .bind(&normalized.display_name)
                .bind(&normalized.host)
                .bind(i64::from(normalized.port))
                .bind(&normalized.user)
                .bind(normalized.config_source.as_str())
                .bind(identity_kind)
                .bind(identity_path)
                .bind(&normalized.node_binary)
                .bind(i64::from(has_password))
                .bind(now_ms)
                .bind(&normalized.endpoint_key)
                .execute(&mut **tx)
                .await?;
                id
            }
            None => {
                let id = new_remote_host_id();
                sqlx::query(
                    r#"INSERT INTO remote_host (
                        id, display_name, host, port, user_name, config_source,
                        identity_kind, identity_path, node_binary, has_password,
                        endpoint_key, time_created, time_updated, deleted_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)"#,
                )
                .bind(id.as_str())
                .bind(&normalized.display_name)
                .bind(&normalized.host)
                .bind(i64::from(normalized.port))
                .bind(&normalized.user)
                .bind(normalized.config_source.as_str())
                .bind(identity_kind)
                .bind(identity_path)
                .bind(&normalized.node_binary)
                .bind(i64::from(has_password))
                .bind(&normalized.endpoint_key)
                .bind(now_ms)
                .bind(now_ms)
                .execute(&mut **tx)
                .await?;
                id.as_str().to_string()
            }
        };
        tx.commit().await?;
        self.get_any(&RemoteHostRef::parse(&id).expect("stored id is valid"))
            .await?
            .ok_or(RemoteHostError::NotFound)
    }

    /// Return one host row by id. Tombstoned rows are included for revival
    /// and for keeping bound workspaces resolvable.
    pub async fn get_any(
        &self,
        id: &RemoteHostRef,
    ) -> Result<Option<RemoteHostRecord>, RemoteHostError> {
        let row = sqlx::query(
            r#"SELECT id, display_name, host, port, user_name, config_source,
                      identity_kind, identity_path, node_binary, has_password,
                      time_created, time_updated, deleted_at
               FROM remote_host WHERE id = ?"#,
        )
        .bind(id.as_str())
        .fetch_optional(&self.pool)
        .await?;
        row.map(row_to_record).transpose()
    }

    /// Return one active (non-tombstoned) host row by id.
    pub async fn get_active(
        &self,
        id: &RemoteHostRef,
    ) -> Result<Option<RemoteHostRecord>, RemoteHostError> {
        Ok(self
            .get_any(id)
            .await?
            .filter(|record| !record.is_deleted()))
    }

    /// Return one host row (including tombstones) by its normalized endpoint key.
    pub async fn get_by_endpoint_key(
        &self,
        key: &str,
    ) -> Result<Option<RemoteHostRecord>, RemoteHostError> {
        let row = sqlx::query("SELECT id FROM remote_host WHERE endpoint_key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let id: String = row.try_get("id")?;
        let id = RemoteHostRef::parse(&id).map_err(|_| {
            RemoteHostError::Storage("stored remote host id is invalid".to_string())
        })?;
        self.get_any(&id).await
    }

    /// Undo an `upsert` when the following credential write failed. A row
    /// that did not exist before is removed; an existing row is restored
    /// verbatim (including its tombstone and password-presence flag) under
    /// its original identity.
    pub async fn restore_after_failed_credential(
        &self,
        before: Option<&RemoteHostRecord>,
        after_id: &RemoteHostRef,
    ) -> Result<(), RemoteHostError> {
        let Some(before) = before else {
            sqlx::query("DELETE FROM remote_host WHERE id = ?")
                .bind(after_id.as_str())
                .execute(&self.pool)
                .await?;
            return Ok(());
        };
        let (identity_kind, identity_path) = match &before.identity {
            None => (None, None),
            Some(RemoteIdentityReference::File { path }) => (Some("file"), Some(path.as_str())),
            Some(RemoteIdentityReference::AgentSocket { path }) => {
                (Some("agent_socket"), Some(path.as_str()))
            }
        };
        sqlx::query(
            r#"UPDATE remote_host SET
                display_name = ?, host = ?, port = ?, user_name = ?,
                config_source = ?, identity_kind = ?, identity_path = ?,
                node_binary = ?, has_password = ?, endpoint_key = ?,
                time_created = ?, time_updated = ?, deleted_at = ?
               WHERE id = ?"#,
        )
        .bind(&before.display_name)
        .bind(&before.host)
        .bind(i64::from(before.port))
        .bind(&before.user)
        .bind(before.config_source.as_str())
        .bind(identity_kind)
        .bind(identity_path)
        .bind(&before.node_binary)
        .bind(i64::from(before.has_password))
        .bind(endpoint_key(
            before.user.as_deref(),
            &before.host,
            before.port,
        ))
        .bind(before.created_at.timestamp_millis())
        .bind(before.updated_at.timestamp_millis())
        .bind(before.deleted_at.map(|time| time.timestamp_millis()))
        .bind(before.id.as_str())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// All active hosts in deterministic display order.
    pub async fn list_active(&self) -> Result<Vec<RemoteHostRecord>, RemoteHostError> {
        let rows = sqlx::query(
            r#"SELECT id, display_name, host, port, user_name, config_source,
                      identity_kind, identity_path, node_binary, has_password,
                      time_created, time_updated, deleted_at
               FROM remote_host WHERE deleted_at IS NULL
               ORDER BY display_name COLLATE NOCASE ASC, id ASC"#,
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_to_record).collect()
    }

    /// All host rows, including tombstones, ordered by creation time.
    pub async fn list_all(&self) -> Result<Vec<RemoteHostRecord>, RemoteHostError> {
        let rows = sqlx::query(
            r#"SELECT id, display_name, host, port, user_name, config_source,
                      identity_kind, identity_path, node_binary, has_password,
                      time_created, time_updated, deleted_at
               FROM remote_host ORDER BY time_created ASC, id ASC"#,
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_to_record).collect()
    }

    /// Tombstone one active host without touching workspaces, projects,
    /// sessions or pins. Returns the tombstoned record, or None when the host
    /// is unknown or already deleted.
    pub async fn delete(
        &self,
        id: &RemoteHostRef,
    ) -> Result<Option<RemoteHostRecord>, RemoteHostError> {
        let now_ms = Utc::now().timestamp_millis();
        let mut tx = begin_immediate(&self.pool).await?;
        let changed = sqlx::query(
            r#"UPDATE remote_host
               SET deleted_at = ?, has_password = 0, time_updated = ?
               WHERE id = ? AND deleted_at IS NULL"#,
        )
        .bind(now_ms)
        .bind(now_ms)
        .bind(id.as_str())
        .execute(&mut **tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_any(id).await
    }

    /// Update the password-presence flag without touching other metadata.
    pub async fn set_has_password(
        &self,
        id: &RemoteHostRef,
        has_password: bool,
    ) -> Result<bool, RemoteHostError> {
        let changed = sqlx::query(
            "UPDATE remote_host SET has_password = ?, time_updated = ? WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(i64::from(has_password))
        .bind(Utc::now().timestamp_millis())
        .bind(id.as_str())
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(host: &str, user: Option<&str>, port: u16) -> RemoteHostInput {
        RemoteHostInput {
            display_name: "Host".to_string(),
            host: host.to_string(),
            port,
            user: user.map(str::to_string),
            config_source: RemoteConfigSource::Codegg,
            identity: None,
            node_binary: None,
        }
    }

    #[test]
    fn endpoint_identity_normalizes_host_case_but_not_user_case() {
        let lower = input("Example.COM", Some("Alice"), 22).normalize().unwrap();
        let upper = input("example.com", Some("Alice"), 22).normalize().unwrap();
        assert_eq!(lower.endpoint_key, upper.endpoint_key);
        let other_user = input("example.com", Some("alice"), 22).normalize().unwrap();
        assert_ne!(lower.endpoint_key, other_user.endpoint_key);
        let other_port = input("example.com", Some("Alice"), 2222)
            .normalize()
            .unwrap();
        assert_ne!(lower.endpoint_key, other_port.endpoint_key);
    }

    #[test]
    fn validation_rejects_injection_and_unbounded_fields() {
        for bad in ["-oProxyCommand=evil", "host name", "", "host\nline"] {
            assert!(matches!(
                input(bad, None, 22).normalize(),
                Err(RemoteHostError::Invalid(_))
            ));
        }
        assert!(matches!(
            input("host", None, 0).normalize(),
            Err(RemoteHostError::Invalid(_))
        ));
        let mut too_long = input("host", None, 22);
        too_long.display_name = "x".repeat(MAX_REMOTE_HOST_DISPLAY_NAME_BYTES + 1);
        assert!(matches!(
            too_long.normalize(),
            Err(RemoteHostError::Invalid(_))
        ));
        let mut bad_user = input("host", Some("root;id"), 22);
        assert!(matches!(
            bad_user.normalize(),
            Err(RemoteHostError::Invalid(_))
        ));
        bad_user.user = None;
        bad_user.node_binary = Some("/usr/bin/codegg;rm -rf /".to_string());
        assert!(matches!(
            bad_user.normalize(),
            Err(RemoteHostError::Invalid(_))
        ));
        bad_user.node_binary = Some("/opt/codegg/bin/codegg".to_string());
        assert!(bad_user.normalize().is_ok());
        bad_user.node_binary = Some("codegg".to_string());
        assert!(bad_user.normalize().is_ok());
    }
}
