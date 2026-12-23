//! Workspace IDs are stable opaque keys; each persisted session binds to one canonical workspace.
//! The registry rejects path aliases; execution uses `ExecutionContext`, never process-global cwd.
//! See `architecture/workspace.md`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use thiserror::Error;
use tokio::sync::Mutex;

use crate::error::StorageError;
use crate::identity::{validate_identity, IdentityParseError};

/// Opaque, stable identifier for a registered workspace.
///
/// The string content is a UUIDv4 produced by the registry at registration
/// time. It is intentionally not derived from the canonical path so that
/// display paths can change (renames, host moves) without renaming
/// identifiers. Equality is structural (string compare) and the type is
/// `Hash` so it can be used as a map key.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkspaceId(String);

impl WorkspaceId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    /// Parse a persisted or protocol workspace identity using the common
    /// identity lexical contract. `new_unchecked` remains for compatibility
    /// with existing internal fixtures and legacy storage hydration.
    pub fn parse(value: &str) -> Result<Self, IdentityParseError> {
        validate_identity("workspace_id", value)?;
        Ok(Self(value.to_owned()))
    }

    /// Wrap an already-validated identifier. Prefer
    /// [`WorkspaceRegistry::register`] for new workspaces.
    pub fn new_unchecked(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl Default for WorkspaceId {
    fn default() -> Self {
        Self::new()
    }
}

impl AsRef<str> for WorkspaceId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::str::FromStr for WorkspaceId {
    type Err = IdentityParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<&str> for WorkspaceId {
    type Error = IdentityParseError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl std::fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Stable opaque identity for a remote host. It is an identifier, not a
/// connection string, username, credential, or transport address.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct RemoteHostRef(String);

impl RemoteHostRef {
    pub fn parse(value: &str) -> Result<Self, IdentityParseError> {
        validate_identity("remote_host_ref", value)?;
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for RemoteHostRef {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

impl std::fmt::Display for RemoteHostRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub const MAX_TARGET_ROOT_LENGTH: usize = 4096;

/// An absolute remote root represented only as validated text. It deliberately
/// has no path traits or conversion into a local filesystem path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct TargetRoot(String);

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TargetRootError {
    #[error("target root must be an absolute POSIX path")]
    Relative,
    #[error("target root contains a NUL byte")]
    ContainsNul,
    #[error("target root contains a control character")]
    ContainsControlCharacter,
    #[error("target root exceeds the {MAX_TARGET_ROOT_LENGTH}-byte limit")]
    TooLong,
}

impl TargetRoot {
    pub fn new(value: impl Into<String>) -> Result<Self, TargetRootError> {
        let value = value.into();
        if value.len() > MAX_TARGET_ROOT_LENGTH {
            return Err(TargetRootError::TooLong);
        }
        if value.contains('\0') {
            return Err(TargetRootError::ContainsNul);
        }
        if value.chars().any(char::is_control) {
            return Err(TargetRootError::ContainsControlCharacter);
        }
        if !value.starts_with('/') {
            return Err(TargetRootError::Relative);
        }
        Ok(Self(value))
    }

    /// Text view of the remote path; this is never a local Path view.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_absolute(&self) -> bool {
        self.0.starts_with('/')
    }

    pub fn is_root(&self) -> bool {
        self.0 == "/"
    }
}

impl<'de> Deserialize<'de> for TargetRoot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

/// Workspace execution identity. SSH targets carry only an opaque host
/// reference and a validated text root; they carry no transport or credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkspaceTarget {
    #[default]
    Local,
    Ssh {
        host: RemoteHostRef,
        root: TargetRoot,
    },
}

impl WorkspaceTarget {
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    pub fn remote_parts(&self) -> Option<(&RemoteHostRef, &TargetRoot)> {
        match self {
            Self::Local => None,
            Self::Ssh { host, root } => Some((host, root)),
        }
    }
}

/// A resolved path remains bound to its execution target. Remote values never
/// expose a local Path or PathBuf conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedWorkspacePath {
    Local(PathBuf),
    Remote {
        host: RemoteHostRef,
        root: TargetRoot,
    },
}

impl ResolvedWorkspacePath {
    pub fn into_local_path(self) -> Result<PathBuf, PathPolicyError> {
        match self {
            Self::Local(path) => Ok(path),
            Self::Remote { .. } => Err(PathPolicyError::RemoteTargetNotLocal),
        }
    }
}

/// Persisted registry entry for a single workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceRecord {
    pub id: WorkspaceId,
    /// Meaningful only for WorkspaceTarget::Local. Remote roots live only in
    /// the validated target arm and this compatibility field remains empty.
    pub canonical_root: PathBuf,
    #[serde(default)]
    pub target: WorkspaceTarget,
    pub display_name: String,
    pub created_at: DateTime<Utc>,
    pub last_opened_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

impl WorkspaceRecord {
    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }
}

/// Errors produced by the path policy helpers on [`ExecutionContext`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PathPolicyError {
    #[error("path '{0}' escapes workspace root '{1}'")]
    OutsideWorkspace(PathBuf, PathBuf),

    #[error("absolute path '{0}' is not under any allowed root")]
    OutsideAllowedRoots(PathBuf),

    #[error("path '{0}' traverses through an unsupported alias (symlink/hardlink)")]
    UnsupportedAlias(PathBuf),

    #[error("path '{0}' could not be canonicalized: {1}")]
    CanonicalizationFailed(PathBuf, String),

    #[error("empty path is not permitted")]
    EmptyPath,

    #[error("path contains NUL byte")]
    ContainsNul,

    #[error("remote target paths cannot be materialized as local paths")]
    RemoteTargetNotLocal,

    #[error("remote target path is not valid UTF-8")]
    InvalidTargetPathEncoding,
    #[error("remote target path contains a control character")]
    TargetPathContainsControlCharacter,

    #[error("remote target path '{path}' escapes workspace root '{root}'")]
    OutsideTargetWorkspace { path: String, root: String },

    #[error("remote target path '{0}' is not under any allowed root")]
    OutsideTargetAllowedRoots(String),

    #[error("remote target path exceeds the {MAX_TARGET_ROOT_LENGTH}-byte limit")]
    TargetPathTooLong,
}

/// Live state of a remote host as seen by the workspace registry's host gate.
///
/// The gate distinguishes a host that is not registered (or is tombstoned)
/// from an active host that is not currently connected. Both refuse remote
/// workspace registration, but with different typed errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteWorkspaceHostState {
    Active,
    Disconnected,
    NotFound,
}

/// Daemon-owned authority answering whether a remote host is active and
/// connected. `WorkspaceRegistry` holds this gate behind a replaceable slot so
/// the daemon can install the live supervisor and tests can swap it.
#[async_trait::async_trait]
pub trait RemoteWorkspaceHostGate: Send + Sync {
    async fn host_state(&self, host: &RemoteHostRef) -> RemoteWorkspaceHostState;
}

/// Errors produced by [`WorkspaceRegistry`] operations.
#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("workspace root '{0}' must be an absolute, non-symlink path")]
    InvalidRootPath(PathBuf),
    #[error("workspace root '{0}' does not exist or is not a directory")]
    NotADirectory(PathBuf),

    #[error("workspace root '{0}' could not be canonicalized: {1}")]
    CanonicalizationFailed(PathBuf, String),

    #[error("workspace '{0}' not found")]
    NotFound(String),

    #[error("storage failure: {0}")]
    Storage(#[from] StorageError),

    #[error("remote host '{0}' is not registered")]
    RemoteHostNotFound(RemoteHostRef),

    #[error("remote host '{0}' is not connected")]
    RemoteHostDisconnected(RemoteHostRef),

    #[error("remote host operations are unavailable for '{0}'")]
    RemoteHostUnavailable(RemoteHostRef),

    #[error("the remote host could not attach the requested workspace root")]
    RemoteWorkspaceRootUnavailable,

    #[error("the node refused the remote target path as an escape")]
    RemoteTargetPathEscape,

    #[error("remote workspace operations cannot use local filesystem paths")]
    RemotePathUnavailable,
}

/// Storage backend trait for `WorkspaceRegistry`.
///
/// The default implementation [`SqliteWorkspaceStore`] persists into the
/// same database as sessions. Tests can substitute an in-memory store
/// without touching SQLite.
#[async_trait::async_trait]
// Stable >=1.99 flags the #[must_use] injected by the async-trait expansion
// (the desugared future is already must_use). Suppressed at the macro site;
// no behavior change.
#[allow(clippy::double_must_use)]
pub trait WorkspaceStore: Send + Sync {
    async fn upsert(&self, record: &WorkspaceRecord) -> Result<(), WorkspaceError>;
    async fn load_by_id(&self, id: &str) -> Result<Option<WorkspaceRecord>, WorkspaceError>;
    async fn load_by_canonical_root(
        &self,
        canonical_root: &Path,
    ) -> Result<Option<WorkspaceRecord>, WorkspaceError>;
    /// Target-qualified lookup for a remote workspace. Remote roots are
    /// validated text, never local filesystem paths.
    async fn load_by_target(
        &self,
        host: &RemoteHostRef,
        root: &TargetRoot,
    ) -> Result<Option<WorkspaceRecord>, WorkspaceError>;
    async fn list(&self, include_archived: bool) -> Result<Vec<WorkspaceRecord>, WorkspaceError>;
    async fn archive(&self, id: &str) -> Result<(), WorkspaceError>;
    async fn touch_last_opened(&self, id: &str) -> Result<(), WorkspaceError>;
}

/// SQLite-backed implementation of [`WorkspaceStore`].
/// Workspace and session rows share one canonical database file per workspace root.
pub struct SqliteWorkspaceStore {
    pool: sqlx::SqlitePool,
}

impl SqliteWorkspaceStore {
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Self { pool }
    }
}

fn workspace_record_from_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<WorkspaceRecord, WorkspaceError> {
    let id: String = row
        .try_get("id")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
    let target_kind: String = row
        .try_get("target_kind")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
    let host_ref: String = row
        .try_get("host_ref")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
    let root: String = row
        .try_get("canonical_root")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
    let display_name: String = row
        .try_get("display_name")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
    let created_at_ms: i64 = row
        .try_get("time_created")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
    let last_opened_at_ms: i64 = row
        .try_get("time_last_opened")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
    let archived_at_ms: Option<i64> = row
        .try_get("time_archived")
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;

    let target = match target_kind.as_str() {
        "local" if host_ref.is_empty() => WorkspaceTarget::Local,
        "local" => {
            return Err(WorkspaceError::Storage(StorageError::Database(
                "local workspace has a non-empty host reference".to_string(),
            )))
        }
        "ssh" => WorkspaceTarget::Ssh {
            host: RemoteHostRef::parse(&host_ref).map_err(|_| {
                WorkspaceError::Storage(StorageError::Database(
                    "stored remote host reference is invalid".to_string(),
                ))
            })?,
            root: TargetRoot::new(root.clone()).map_err(|_| {
                WorkspaceError::Storage(StorageError::Database(
                    "stored remote target root is invalid".to_string(),
                ))
            })?,
        },
        _ => {
            return Err(WorkspaceError::Storage(StorageError::Database(
                "stored workspace target kind is invalid".to_string(),
            )))
        }
    };
    let canonical_root = if target.is_local() {
        PathBuf::from(root)
    } else {
        PathBuf::new()
    };
    let created_at = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(created_at_ms)
        .ok_or_else(|| {
            WorkspaceError::Storage(StorageError::Database(
                "stored workspace creation time is invalid".to_string(),
            ))
        })?;
    let last_opened_at = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(last_opened_at_ms)
        .ok_or_else(|| {
            WorkspaceError::Storage(StorageError::Database(
                "stored workspace last-opened time is invalid".to_string(),
            ))
        })?;

    Ok(WorkspaceRecord {
        id: WorkspaceId::new_unchecked(id),
        target,
        canonical_root,
        display_name,
        created_at,
        last_opened_at,
        archived_at: archived_at_ms
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis),
    })
}

#[async_trait::async_trait]
impl WorkspaceStore for SqliteWorkspaceStore {
    async fn upsert(&self, record: &WorkspaceRecord) -> Result<(), WorkspaceError> {
        let (target_kind, host_ref, root) = match &record.target {
            WorkspaceTarget::Local => (
                "local",
                "",
                record
                    .canonical_root
                    .as_os_str()
                    .to_string_lossy()
                    .into_owned(),
            ),
            WorkspaceTarget::Ssh { host, root } => ("ssh", host.as_str(), root.as_str().to_owned()),
        };
        sqlx::query(
            r#"
            INSERT INTO workspace (
                id, target_kind, host_ref, canonical_root, display_name,
                time_created, time_last_opened, time_archived
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                target_kind = excluded.target_kind,
                host_ref = excluded.host_ref,
                canonical_root = excluded.canonical_root,
                display_name = excluded.display_name,
                time_last_opened = excluded.time_last_opened,
                time_archived = excluded.time_archived
            "#,
        )
        .bind(record.id.as_str())
        .bind(target_kind)
        .bind(host_ref)
        .bind(root)
        .bind(&record.display_name)
        .bind(record.created_at.timestamp_millis())
        .bind(record.last_opened_at.timestamp_millis())
        .bind(record.archived_at.map(|d| d.timestamp_millis()))
        .execute(&self.pool)
        .await
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
        Ok(())
    }

    async fn load_by_id(&self, id: &str) -> Result<Option<WorkspaceRecord>, WorkspaceError> {
        let row = sqlx::query(
            "SELECT id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened, time_archived FROM workspace WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;

        row.map(workspace_record_from_row).transpose()
    }

    async fn load_by_canonical_root(
        &self,
        canonical_root: &Path,
    ) -> Result<Option<WorkspaceRecord>, WorkspaceError> {
        let row = sqlx::query(
            "SELECT id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened, time_archived FROM workspace WHERE target_kind = 'local' AND host_ref = '' AND canonical_root = ?",
        )
        .bind(canonical_root.as_os_str().to_string_lossy().as_ref())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;

        row.map(workspace_record_from_row).transpose()
    }

    async fn load_by_target(
        &self,
        host: &RemoteHostRef,
        root: &TargetRoot,
    ) -> Result<Option<WorkspaceRecord>, WorkspaceError> {
        let row = sqlx::query(
            "SELECT id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened, time_archived FROM workspace WHERE target_kind = 'ssh' AND host_ref = ? AND canonical_root = ?",
        )
        .bind(host.as_str())
        .bind(root.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;

        row.map(workspace_record_from_row).transpose()
    }

    async fn list(&self, include_archived: bool) -> Result<Vec<WorkspaceRecord>, WorkspaceError> {
        let rows = if include_archived {
            sqlx::query(
                "SELECT id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened, time_archived FROM workspace ORDER BY time_last_opened DESC",
            )
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(
                "SELECT id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened, time_archived FROM workspace WHERE time_archived IS NULL ORDER BY time_last_opened DESC",
            )
            .fetch_all(&self.pool)
            .await
        }
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;

        rows.into_iter().map(workspace_record_from_row).collect()
    }

    async fn archive(&self, id: &str) -> Result<(), WorkspaceError> {
        sqlx::query(
            "UPDATE workspace SET time_archived = ? WHERE id = ? AND time_archived IS NULL",
        )
        .bind(Utc::now().timestamp_millis())
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
        Ok(())
    }

    async fn touch_last_opened(&self, id: &str) -> Result<(), WorkspaceError> {
        sqlx::query("UPDATE workspace SET time_last_opened = ? WHERE id = ?")
            .bind(Utc::now().timestamp_millis())
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| WorkspaceError::Storage(StorageError::Database(e.to_string())))?;
        Ok(())
    }
}

#[derive(Default)]
pub struct InMemoryWorkspaceStore {
    inner: Mutex<Vec<WorkspaceRecord>>,
}

impl InMemoryWorkspaceStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait::async_trait]
impl WorkspaceStore for InMemoryWorkspaceStore {
    async fn upsert(&self, record: &WorkspaceRecord) -> Result<(), WorkspaceError> {
        let mut guard = self.inner.lock().await;
        if let Some(existing) = guard.iter_mut().find(|r| r.id == record.id) {
            *existing = record.clone();
        } else {
            guard.push(record.clone());
        }
        Ok(())
    }

    async fn load_by_id(&self, id: &str) -> Result<Option<WorkspaceRecord>, WorkspaceError> {
        let guard = self.inner.lock().await;
        Ok(guard.iter().find(|r| r.id.as_str() == id).cloned())
    }

    async fn load_by_canonical_root(
        &self,
        canonical_root: &Path,
    ) -> Result<Option<WorkspaceRecord>, WorkspaceError> {
        let guard = self.inner.lock().await;
        Ok(guard
            .iter()
            .find(|r| r.target.is_local() && r.canonical_root == canonical_root)
            .cloned())
    }

    async fn load_by_target(
        &self,
        host: &RemoteHostRef,
        root: &TargetRoot,
    ) -> Result<Option<WorkspaceRecord>, WorkspaceError> {
        let guard = self.inner.lock().await;
        Ok(guard
            .iter()
            .find(|record| {
                matches!(
                    &record.target,
                    WorkspaceTarget::Ssh { host: record_host, root: record_root }
                        if record_host == host && record_root == root
                )
            })
            .cloned())
    }

    async fn list(&self, include_archived: bool) -> Result<Vec<WorkspaceRecord>, WorkspaceError> {
        let guard = self.inner.lock().await;
        Ok(guard
            .iter()
            .filter(|r| include_archived || !r.is_archived())
            .cloned()
            .collect())
    }

    async fn archive(&self, id: &str) -> Result<(), WorkspaceError> {
        let mut guard = self.inner.lock().await;
        if let Some(existing) = guard.iter_mut().find(|r| r.id.as_str() == id) {
            if existing.archived_at.is_none() {
                existing.archived_at = Some(Utc::now());
            }
        }
        Ok(())
    }

    async fn touch_last_opened(&self, id: &str) -> Result<(), WorkspaceError> {
        let mut guard = self.inner.lock().await;
        if let Some(existing) = guard.iter_mut().find(|r| r.id.as_str() == id) {
            existing.last_opened_at = Utc::now();
        }
        Ok(())
    }
}

/// Daemon-owned registry: dedupes canonical roots, owns active workspace
/// state, and persists via the supplied [`WorkspaceStore`].
///
/// `register` canonicalizes the input path, rejects nonexistent /
/// non-directory / symlink-escaping inputs, and atomically returns an
/// existing record if one already points at the canonical root. This is
/// the single producer of [`WorkspaceId`] values. Once a workspace is
/// registered, all subsequent reads come from the registry's in-memory
/// index, not the store.
/// Crash-consistency: `by_id`/`by_root` are in-memory indexes hydrated
/// from the store on `load`; the store is authoritative. Multi-map updates
/// hold `register_lock` but are not atomic across crashes — rebuild from
/// the store on startup.
pub struct WorkspaceRegistry {
    store: Arc<dyn WorkspaceStore>,
    by_id: DashMap<String, Arc<WorkspaceRecord>>,
    /// Local-only canonical root index.
    by_root: DashMap<PathBuf, WorkspaceId>,
    /// Target-qualified remote index. Keyed by stable host id plus the
    /// node-canonicalized remote root text; it never contains a local path.
    by_target: DashMap<(RemoteHostRef, TargetRoot), WorkspaceId>,
    /// Replaceable daemon host gate (active/disconnected/not found). The
    /// daemon installs it after constructing the remote host supervisor;
    /// tests that swap `remote_hosts` re-install it.
    host_gate: parking_lot::RwLock<Option<Arc<dyn RemoteWorkspaceHostGate>>>,
    /// Serializes the check-then-insert registration slow path so two
    /// concurrent first-time registrations of the same canonical root
    /// cannot mint distinct IDs and leave inconsistent index maps.
    register_lock: Mutex<()>,
}

impl WorkspaceRegistry {
    /// Build a registry backed by the given store. Hydrates the in-memory
    /// index from the store so that subsequent lookups are O(1).
    pub async fn load(store: Arc<dyn WorkspaceStore>) -> Result<Arc<Self>, WorkspaceError> {
        let records = store.list(true).await?;
        let registry = Arc::new(Self {
            store,
            by_id: DashMap::new(),
            by_root: DashMap::new(),
            by_target: DashMap::new(),
            host_gate: parking_lot::RwLock::new(None),
            register_lock: Mutex::new(()),
        });
        for record in records {
            registry
                .by_id
                .insert(record.id.as_str().to_string(), Arc::new(record.clone()));
            match &record.target {
                WorkspaceTarget::Local => {
                    registry
                        .by_root
                        .insert(record.canonical_root.clone(), record.id.clone());
                }
                WorkspaceTarget::Ssh { host, root } => {
                    registry
                        .by_target
                        .insert((host.clone(), root.clone()), record.id.clone());
                }
            }
        }
        Ok(registry)
    }

    /// Construct a registry with the given store but without hydrating
    /// the in-memory index. The caller must call
    /// [`WorkspaceRegistry::hydrate_from_store`] to load existing rows.
    /// Construction is infallible (no async work), which is convenient
    /// inside constructors that can't easily `await`.
    pub fn new_for_tests(store: Arc<dyn WorkspaceStore>) -> Arc<Self> {
        Arc::new(Self {
            store,
            by_id: DashMap::new(),
            by_root: DashMap::new(),
            by_target: DashMap::new(),
            host_gate: parking_lot::RwLock::new(None),
            register_lock: Mutex::new(()),
        })
    }

    pub async fn hydrate_from_store(&self) -> Result<(), WorkspaceError> {
        let records = self.store.list(true).await?;
        for record in records {
            let id_str = record.id.as_str().to_string();
            let canon = record.canonical_root.clone();
            if !self.by_id.contains_key(&id_str) {
                self.by_id.insert(id_str, Arc::new(record.clone()));
            }
            match &record.target {
                WorkspaceTarget::Local if !self.by_root.contains_key(&canon) => {
                    self.by_root.insert(canon, record.id.clone());
                }
                WorkspaceTarget::Ssh { host, root } => {
                    let key = (host.clone(), root.clone());
                    if !self.by_target.contains_key(&key) {
                        self.by_target.insert(key, record.id.clone());
                    }
                }
                WorkspaceTarget::Local => {}
            }
        }
        Ok(())
    }

    /// Register a new workspace rooted at `root`, or return the existing
    /// record if one already targets the canonical path. Refreshes
    /// `last_opened_at` on existing records so the UI lists recently-used
    /// workspaces first.
    pub async fn get_or_register(
        &self,
        root: &Path,
    ) -> Result<Arc<WorkspaceRecord>, WorkspaceError> {
        let (canonical_root, display_name) = canonicalize_workspace_root(root).await?;

        if let Some(existing) = self.by_root.get(&canonical_root) {
            let existing_id = existing.clone();
            drop(existing);
            // Refresh last-opened in the store (best-effort, non-fatal).
            if let Err(e) = self.store.touch_last_opened(existing_id.as_str()).await {
                tracing::warn!(error = %e, workspace_id = %existing_id, "workspace last-opened touch failed");
            }
            if let Some(cached) = self.by_id.get(existing_id.as_str()) {
                return Ok(cached.clone());
            }
        }
        // Serialize the check-then-insert slow path: two concurrent
        // first-time registrations of the same root must not mint two
        // IDs. The loser of the race re-checks below and adopts the
        // winner's record.
        let _registration = self.register_lock.lock().await;
        // Double-checked lookup after acquiring the registration lock.
        if let Some(existing_id) = self.by_root.get(&canonical_root).map(|e| e.clone()) {
            drop(_registration);
            // Refresh last-opened in the store (best-effort, non-fatal).
            if let Err(e) = self.store.touch_last_opened(existing_id.as_str()).await {
                tracing::warn!(error = %e, workspace_id = %existing_id, "workspace last-opened touch failed");
            }
            if let Some(cached) = self.by_id.get(existing_id.as_str()) {
                return Ok(cached.clone());
            }
        }
        // A freshly restarted daemon may receive registration before its
        // optional eager hydration completes. Resolve the durable canonical
        // root before attempting an insert so restart registration remains
        // idempotent under the database uniqueness constraint.
        if let Some(record) = self.store.load_by_canonical_root(&canonical_root).await? {
            let id = record.id.clone();
            let arc = Arc::new(record);
            self.by_id.insert(id.as_str().to_string(), arc.clone());
            self.by_root.insert(canonical_root, id);
            return Ok(arc);
        }

        let now = Utc::now();
        let record = WorkspaceRecord {
            id: WorkspaceId::new(),
            target: WorkspaceTarget::Local,
            canonical_root: canonical_root.clone(),
            display_name,
            created_at: now,
            last_opened_at: now,
            archived_at: None,
        };

        self.store.upsert(&record).await?;
        let id_str = record.id.as_str().to_string();
        let arc = Arc::new(record);
        self.by_id.insert(id_str.clone(), arc.clone());
        self.by_root.insert(canonical_root, arc.id.clone());
        Ok(arc)
    }

    /// Install or replace the daemon-owned live host gate. The daemon
    /// installs it once its remote host supervisor exists; tests that
    /// replace `remote_hosts` re-install the gate for the new supervisor.
    pub fn set_remote_host_gate(&self, gate: Option<Arc<dyn RemoteWorkspaceHostGate>>) {
        *self.host_gate.write() = gate;
    }

    /// Register a host-canonicalized remote root under a stable host id.
    ///
    /// The host gate must confirm the host is active and connected. A host
    /// that is unknown or tombstoned is refused distinctly from an active
    /// host that is merely disconnected. The root is already validated
    /// text and never enters the local filesystem canonicalizer.
    pub async fn get_or_register_remote(
        &self,
        host: RemoteHostRef,
        root: TargetRoot,
    ) -> Result<Arc<WorkspaceRecord>, WorkspaceError> {
        let gate = self.host_gate.read().clone();
        let Some(gate) = gate else {
            return Err(WorkspaceError::RemoteHostUnavailable(host));
        };
        match gate.host_state(&host).await {
            RemoteWorkspaceHostState::Active => {}
            RemoteWorkspaceHostState::Disconnected => {
                return Err(WorkspaceError::RemoteHostDisconnected(host));
            }
            RemoteWorkspaceHostState::NotFound => {
                return Err(WorkspaceError::RemoteHostNotFound(host));
            }
        }

        let target_key = (host.clone(), root.clone());
        if let Some(existing_id) = self
            .by_target
            .get(&target_key)
            .map(|entry| entry.value().clone())
        {
            if let Err(error) = self.store.touch_last_opened(existing_id.as_str()).await {
                tracing::warn!(error = %error, workspace_id = %existing_id, "remote workspace last-opened touch failed");
            }
            if let Some(cached) = self.by_id.get(existing_id.as_str()) {
                return Ok(cached.clone());
            }
        }

        let _registration = self.register_lock.lock().await;
        if let Some(existing_id) = self
            .by_target
            .get(&target_key)
            .map(|entry| entry.value().clone())
        {
            drop(_registration);
            if let Err(error) = self.store.touch_last_opened(existing_id.as_str()).await {
                tracing::warn!(error = %error, workspace_id = %existing_id, "remote workspace last-opened touch failed");
            }
            if let Some(cached) = self.by_id.get(existing_id.as_str()) {
                return Ok(cached.clone());
            }
        }
        if let Some(record) = self.store.load_by_target(&host, &root).await? {
            let id = record.id.clone();
            let arc = Arc::new(record);
            self.by_id.insert(id.as_str().to_string(), arc.clone());
            self.by_target.insert(target_key, id);
            return Ok(arc);
        }

        let now = Utc::now();
        let record = WorkspaceRecord {
            id: WorkspaceId::new(),
            target: WorkspaceTarget::Ssh {
                host: host.clone(),
                root: root.clone(),
            },
            canonical_root: PathBuf::new(),
            display_name: remote_workspace_display_name(&root),
            created_at: now,
            last_opened_at: now,
            archived_at: None,
        };
        self.store.upsert(&record).await?;
        let id = record.id.clone();
        let arc = Arc::new(record);
        self.by_id.insert(id.as_str().to_string(), arc.clone());
        self.by_target.insert(target_key, id);
        Ok(arc)
    }

    pub async fn resolve(&self, id: &WorkspaceId) -> Option<Arc<WorkspaceRecord>> {
        if let Some(cached) = self.by_id.get(id.as_str()) {
            return Some(cached.clone());
        }
        // Hydrate from the store on miss.
        if let Ok(Some(record)) = self.store.load_by_id(id.as_str()).await {
            let arc = Arc::new(record);
            self.by_id.insert(id.as_str().to_string(), arc.clone());
            return Some(arc);
        }
        None
    }

    pub async fn resolve_root(&self, root: &Path) -> Option<Arc<WorkspaceRecord>> {
        let Ok((canonical, _)) = canonicalize_workspace_root(root).await else {
            return None;
        };
        if let Some(id) = self.by_root.get(&canonical) {
            return self.resolve(&id).await;
        }
        if let Ok(Some(record)) = self.store.load_by_canonical_root(&canonical).await {
            let id = record.id.clone();
            let arc = Arc::new(record);
            self.by_id.insert(id.as_str().to_string(), arc.clone());
            self.by_root.insert(canonical, id);
            return Some(arc);
        }
        None
    }

    pub async fn archive(&self, id: &WorkspaceId) -> Result<(), WorkspaceError> {
        self.store.archive(id.as_str()).await?;
        if let Some(mut entry) = self.by_id.get_mut(id.as_str()) {
            let mut rec = (**entry).clone();
            rec.archived_at = Some(Utc::now());
            *entry = Arc::new(rec);
        }
        Ok(())
    }

    pub async fn list(
        &self,
        include_archived: bool,
    ) -> Result<Vec<Arc<WorkspaceRecord>>, WorkspaceError> {
        let records = self.store.list(include_archived).await?;
        Ok(records.into_iter().map(Arc::new).collect())
    }

    /// Test-only helper to insert a synthetic record without going through
    /// the canonical `get_or_register` path. Used by workspace services
    /// tests that need a workspace record but don't need a real on-disk
    /// project root (or are working against an in-memory store).
    #[doc(hidden)]
    pub async fn upsert_test_record(&self, record: Arc<WorkspaceRecord>) {
        let id_str = record.id.as_str().to_string();
        let canon = record.canonical_root.clone();
        let target = record.target.clone();
        let owned: WorkspaceRecord = (*record).clone();
        if let Err(e) = self.store.upsert(&owned).await {
            tracing::warn!(error = %e, "failed to upsert test workspace record");
        }
        self.by_id.insert(id_str, record);
        match target {
            WorkspaceTarget::Local => {
                self.by_root.insert(canon, owned.id);
            }
            WorkspaceTarget::Ssh { host, root } => {
                self.by_target.insert((host, root), owned.id);
            }
        }
    }
}

/// Display name for a remote workspace root: the final path component, or
/// the root itself when it has none. This is display text only; the root's
/// identity remains `(host, root)`.
fn remote_workspace_display_name(root: &TargetRoot) -> String {
    let trimmed = root.as_str().trim_end_matches('/');
    let name = trimmed
        .rsplit('/')
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| root.as_str());
    let mut end = name.len().min(255);
    while end > 0 && !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].to_string()
}

/// Canonicalize a workspace root path for registration.
///
/// Rules:
/// 1. The path must exist.
/// 2. The path must be absolute and the root itself cannot be a symlink.
/// 3. The path is canonicalized against its filesystem so all stored roots
///    use their resolved identity.
async fn canonicalize_workspace_root(root: &Path) -> Result<(PathBuf, String), WorkspaceError> {
    if !root.is_absolute() {
        return Err(WorkspaceError::InvalidRootPath(root.to_path_buf()));
    }
    let root_metadata = tokio::fs::symlink_metadata(root).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            WorkspaceError::NotADirectory(root.to_path_buf())
        } else {
            WorkspaceError::CanonicalizationFailed(root.to_path_buf(), e.to_string())
        }
    })?;
    if root_metadata.file_type().is_symlink() {
        return Err(WorkspaceError::InvalidRootPath(root.to_path_buf()));
    }
    let metadata = tokio::fs::metadata(root).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            WorkspaceError::NotADirectory(root.to_path_buf())
        } else {
            WorkspaceError::CanonicalizationFailed(root.to_path_buf(), e.to_string())
        }
    })?;
    if !metadata.is_dir() {
        return Err(WorkspaceError::NotADirectory(root.to_path_buf()));
    }
    let canonical = tokio::fs::canonicalize(root)
        .await
        .map_err(|e| WorkspaceError::CanonicalizationFailed(root.to_path_buf(), e.to_string()))?;
    let display_name = canonical
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| canonical.to_string_lossy().into_owned());
    Ok((canonical, display_name))
}

/// Immutable, daemon-resolved execution context that flows through every
/// execution path. Holders must treat the context as read-only: every
/// field is reached by shared reference, and path resolution is the
/// only correct way to materialize a working directory or path.
#[derive(Debug)]
pub struct ExecutionContext {
    pub workspace_id: WorkspaceId,
    pub target: WorkspaceTarget,
    /// Local-only path state. These fields are empty for remote targets; a
    /// remote root is held only by the text-only target fields below.
    pub workspace_root: PathBuf,
    /// Immutable per-turn default directory. It never expands allowed roots.
    pub working_directory: PathBuf,
    pub session_id: Option<String>,
    /// Additional roots that may be read by tools/cwd requests. Always
    /// starts with `workspace_root`; may be widened by configuration.
    pub allowed_read_roots: Arc<[PathBuf]>,
    /// Additional roots that may be written. Always starts with
    /// `workspace_root`; may be widened by configuration.
    pub allowed_write_roots: Arc<[PathBuf]>,
    /// Remote text roots, scoped by target host. Empty for local targets.
    pub remote_working_directory: Option<TargetRoot>,
    pub remote_allowed_read_roots: Arc<[TargetRoot]>,
    pub remote_allowed_write_roots: Arc<[TargetRoot]>,
    /// Cancellation signal for the entire execution attempt. Every
    /// subsystem that owns long-running work should select on this.
    pub cancellation: tokio_util::sync::CancellationToken,
}

impl ExecutionContext {
    /// Construct a fresh execution context for a session/turn.
    pub fn new(
        workspace: Arc<WorkspaceRecord>,
        session_id: Option<String>,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Arc<Self> {
        let target = workspace.target.clone();
        let (root, remote_root) = match &target {
            WorkspaceTarget::Local => (workspace.canonical_root.clone(), None),
            WorkspaceTarget::Ssh { root, .. } => (PathBuf::new(), Some(root.clone())),
        };
        let (allowed_read_roots, allowed_write_roots) = if target.is_local() {
            (Arc::from([root.clone()]), Arc::from([root.clone()]))
        } else {
            (Arc::from([]), Arc::from([]))
        };
        let remote_allowed_read_roots = remote_root
            .as_ref()
            .map(|root| Arc::<[TargetRoot]>::from([root.clone()]))
            .unwrap_or_else(|| Arc::from([]));
        let remote_allowed_write_roots = remote_allowed_read_roots.clone();
        Arc::new(Self {
            workspace_id: workspace.id.clone(),
            target,
            workspace_root: root.clone(),
            working_directory: root,
            session_id,
            allowed_read_roots,
            allowed_write_roots,
            remote_working_directory: remote_root,
            remote_allowed_read_roots,
            remote_allowed_write_roots,
            cancellation,
        })
    }

    /// Construct an execution context with caller-supplied allowed roots
    /// (for example, when widening access to test fixtures or
    /// pre-baked integration-test sandboxes).
    pub fn with_allowed_roots(
        workspace: Arc<WorkspaceRecord>,
        session_id: Option<String>,
        read_roots: Vec<PathBuf>,
        write_roots: Vec<PathBuf>,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Arc<Self> {
        if !workspace.target.is_local() {
            // PathBuf grants are local-only and cannot widen a remote target.
            return Self::new(workspace, session_id, cancellation);
        }
        let root = workspace.canonical_root.clone();
        let mut read = vec![root.clone()];
        for r in read_roots {
            if !read.iter().any(|p| p == &r) {
                read.push(r);
            }
        }
        let mut write = vec![root.clone()];
        for w in write_roots {
            if !write.iter().any(|p| p == &w) {
                write.push(w);
            }
        }
        Arc::new(Self {
            workspace_id: workspace.id.clone(),
            target: WorkspaceTarget::Local,
            workspace_root: root.clone(),
            working_directory: root,
            session_id,
            allowed_read_roots: Arc::from(read.into_boxed_slice()),
            allowed_write_roots: Arc::from(write.into_boxed_slice()),
            remote_working_directory: None,
            remote_allowed_read_roots: Arc::from([]),
            remote_allowed_write_roots: Arc::from([]),
            cancellation,
        })
    }

    /// Construct a remote context using only roots already interpreted by its target host.
    /// This is an internal domain seam; no authenticated request exposes it in this milestone.
    pub fn with_remote_allowed_roots(
        workspace: Arc<WorkspaceRecord>,
        session_id: Option<String>,
        read_roots: Vec<TargetRoot>,
        write_roots: Vec<TargetRoot>,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Result<Arc<Self>, WorkspaceError> {
        let Some((_, root)) = workspace.target.remote_parts() else {
            return Err(WorkspaceError::RemotePathUnavailable);
        };
        let target = workspace.target.clone();
        let mut read = vec![root.clone()];
        for allowed in read_roots {
            if !read.contains(&allowed) {
                read.push(allowed);
            }
        }
        let mut write = vec![root.clone()];
        for allowed in write_roots {
            if !write.contains(&allowed) {
                write.push(allowed);
            }
        }
        Ok(Arc::new(Self {
            workspace_id: workspace.id.clone(),
            target,
            workspace_root: PathBuf::new(),
            working_directory: PathBuf::new(),
            session_id,
            allowed_read_roots: Arc::from([]),
            allowed_write_roots: Arc::from([]),
            remote_working_directory: Some(root.clone()),
            remote_allowed_read_roots: Arc::from(read.into_boxed_slice()),
            remote_allowed_write_roots: Arc::from(write.into_boxed_slice()),
            cancellation,
        }))
    }

    /// Return a turn-scoped copy with a canonical default directory beneath
    /// the immutable workspace root. The authorization ceiling is unchanged.
    pub fn with_working_directory(
        self: &Arc<Self>,
        directory: PathBuf,
    ) -> Result<Arc<Self>, WorkspaceError> {
        if !self.target.is_local() {
            return Err(WorkspaceError::RemotePathUnavailable);
        }
        let canonical = directory.canonicalize().map_err(|error| {
            WorkspaceError::CanonicalizationFailed(directory.clone(), error.to_string())
        })?;
        if !canonical.is_dir() || !canonical.starts_with(&self.workspace_root) {
            return Err(WorkspaceError::InvalidRootPath(canonical));
        }
        Ok(Arc::new(Self {
            workspace_id: self.workspace_id.clone(),
            target: self.target.clone(),
            workspace_root: self.workspace_root.clone(),
            working_directory: canonical,
            session_id: self.session_id.clone(),
            allowed_read_roots: self.allowed_read_roots.clone(),
            allowed_write_roots: self.allowed_write_roots.clone(),
            remote_working_directory: self.remote_working_directory.clone(),
            remote_allowed_read_roots: self.remote_allowed_read_roots.clone(),
            remote_allowed_write_roots: self.remote_allowed_write_roots.clone(),
            cancellation: self.cancellation.clone(),
        }))
    }

    /// Return a turn-scoped remote copy with a host-resolved default
    /// working directory. The directory must lie within the context's
    /// remote write roots; local path fields remain empty and no remote
    /// value is converted to a local path.
    pub fn with_remote_working_directory(
        self: &Arc<Self>,
        directory: TargetRoot,
    ) -> Result<Arc<Self>, WorkspaceError> {
        if self.target.remote_parts().is_none() {
            return Err(WorkspaceError::RemotePathUnavailable);
        }
        if !remote_path_within_any(directory.as_str(), &self.remote_allowed_write_roots) {
            return Err(WorkspaceError::RemoteTargetPathEscape);
        }
        Ok(Arc::new(Self {
            workspace_id: self.workspace_id.clone(),
            target: self.target.clone(),
            workspace_root: PathBuf::new(),
            working_directory: PathBuf::new(),
            session_id: self.session_id.clone(),
            allowed_read_roots: self.allowed_read_roots.clone(),
            allowed_write_roots: self.allowed_write_roots.clone(),
            remote_working_directory: Some(directory),
            remote_allowed_read_roots: self.remote_allowed_read_roots.clone(),
            remote_allowed_write_roots: self.remote_allowed_write_roots.clone(),
            cancellation: self.cancellation.clone(),
        }))
    }

    /// Pick the directory a command should run in. `None` means "use
    /// the workspace root"; a relative path is resolved under the
    /// workspace root; an absolute path must fall under an explicitly
    /// allowed root (workspace plus extras) that is also writable.
    pub async fn resolve_relative_cwd(
        &self,
        requested: Option<&Path>,
    ) -> Result<ResolvedWorkspacePath, PathPolicyError> {
        if let Some((host, target_root)) = self.target.remote_parts() {
            let working = self
                .remote_working_directory
                .as_ref()
                .unwrap_or(target_root);
            let Some(requested) = requested.filter(|path| !path.as_os_str().is_empty()) else {
                return Ok(ResolvedWorkspacePath::Remote {
                    host: host.clone(),
                    root: working.clone(),
                });
            };
            let resolved = resolve_remote_path(
                requested,
                working,
                &self.remote_allowed_read_roots,
                target_root,
            )?;
            if !remote_path_within_any(resolved.as_str(), &self.remote_allowed_write_roots) {
                return Err(PathPolicyError::OutsideTargetAllowedRoots(
                    requested.to_string_lossy().into_owned(),
                ));
            }
            return Ok(ResolvedWorkspacePath::Remote {
                host: host.clone(),
                root: resolved,
            });
        }

        let path = match requested {
            None => self.working_directory.clone(),
            Some(p) if p.as_os_str().is_empty() => self.working_directory.clone(),
            Some(p) if p.is_absolute() => {
                let canonical = self.pick_allowed_root(p, &self.allowed_read_roots).await?;
                if !path_within_any(&canonical, &self.allowed_write_roots) {
                    return Err(PathPolicyError::OutsideAllowedRoots(p.to_path_buf()));
                }
                canonical
            }
            Some(p) => resolve_under_root(&self.working_directory, p).await?,
        };
        Ok(ResolvedWorkspacePath::Local(path))
    }

    /// Verify and canonicalize a *read* access target. Relative paths
    /// resolve under the workspace root. Absolute paths must fall under
    /// an explicitly allowed read root. Existing files are canonicalized
    /// directly; paths that don't yet exist canonicalize the nearest
    /// existing ancestor and append the missing suffix.
    pub async fn resolve_read_path(
        &self,
        requested: &Path,
    ) -> Result<ResolvedWorkspacePath, PathPolicyError> {
        if let Some((host, target_root)) = self.target.remote_parts() {
            let working = self
                .remote_working_directory
                .as_ref()
                .unwrap_or(target_root);
            let root = resolve_remote_path(
                requested,
                working,
                &self.remote_allowed_read_roots,
                target_root,
            )?;
            return Ok(ResolvedWorkspacePath::Remote {
                host: host.clone(),
                root,
            });
        }
        self.resolve_path_with_allowed(requested, &self.allowed_read_roots)
            .await
            .map(ResolvedWorkspacePath::Local)
    }

    /// Verify and canonicalize a *write* access target. Same rules as
    /// read, plus the destination must also lie under
    /// `allowed_write_roots`.
    pub async fn resolve_write_path(
        &self,
        requested: &Path,
    ) -> Result<ResolvedWorkspacePath, PathPolicyError> {
        if let Some((host, target_root)) = self.target.remote_parts() {
            let working = self
                .remote_working_directory
                .as_ref()
                .unwrap_or(target_root);
            let root = resolve_remote_path(
                requested,
                working,
                &self.remote_allowed_write_roots,
                target_root,
            )?;
            return Ok(ResolvedWorkspacePath::Remote {
                host: host.clone(),
                root,
            });
        }
        self.resolve_path_with_allowed(requested, &self.allowed_write_roots)
            .await
            .map(ResolvedWorkspacePath::Local)
    }

    async fn resolve_path_with_allowed(
        &self,
        requested: &Path,
        allowed_roots: &[PathBuf],
    ) -> Result<PathBuf, PathPolicyError> {
        if requested.as_os_str().is_empty() {
            return Err(PathPolicyError::EmptyPath);
        }
        let candidate: PathBuf = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.working_directory.join(requested)
        };
        // Canonicalize when possible. For paths that don't exist yet,
        // canonicalize the nearest existing ancestor and append the
        // missing suffix. This avoids rejecting newly-introduced files.
        // Resolve twice so a component replaced by a symlink between the
        // nearest-ancestor lookup and the policy check is re-evaluated before
        // the final containment decision.
        let canonical = canonicalize_existing(&canonicalize_existing(&candidate).await?).await?;
        if path_within_any(&canonical, allowed_roots) {
            Ok(canonical)
        } else if requested.is_absolute() {
            Err(PathPolicyError::OutsideAllowedRoots(
                requested.to_path_buf(),
            ))
        } else {
            Err(PathPolicyError::OutsideWorkspace(
                canonical,
                self.workspace_root.clone(),
            ))
        }
    }

    async fn pick_allowed_root(
        &self,
        requested: &Path,
        allowed_roots: &[PathBuf],
    ) -> Result<PathBuf, PathPolicyError> {
        let canonical = canonicalize_existing(requested).await?;
        if !path_within_any(&canonical, allowed_roots) {
            return Err(PathPolicyError::OutsideAllowedRoots(
                requested.to_path_buf(),
            ));
        }
        Ok(canonical)
    }
}

fn resolve_remote_path(
    requested: &Path,
    working_directory: &TargetRoot,
    allowed_roots: &[TargetRoot],
    workspace_root: &TargetRoot,
) -> Result<TargetRoot, PathPolicyError> {
    if requested.as_os_str().is_empty() {
        return Err(PathPolicyError::EmptyPath);
    }
    let requested_text = requested
        .to_str()
        .ok_or(PathPolicyError::InvalidTargetPathEncoding)?;
    if requested_text.contains('\0') {
        return Err(PathPolicyError::ContainsNul);
    }
    if requested_text.chars().any(char::is_control) {
        return Err(PathPolicyError::TargetPathContainsControlCharacter);
    }
    let is_absolute = requested_text.starts_with('/');
    let joined = if is_absolute {
        requested_text.to_owned()
    } else {
        format!(
            "{}/{requested_text}",
            working_directory.as_str().trim_end_matches('/')
        )
    };
    if joined.len() > MAX_TARGET_ROOT_LENGTH {
        return Err(PathPolicyError::TargetPathTooLong);
    }
    let resolved = normalize_remote_absolute(&joined);
    if remote_path_within_any(&resolved, allowed_roots) {
        return TargetRoot::new(resolved).map_err(|error| match error {
            TargetRootError::TooLong => PathPolicyError::TargetPathTooLong,
            TargetRootError::ContainsNul => PathPolicyError::ContainsNul,
            TargetRootError::ContainsControlCharacter => {
                PathPolicyError::TargetPathContainsControlCharacter
            }
            TargetRootError::Relative => PathPolicyError::InvalidTargetPathEncoding,
        });
    }
    if is_absolute {
        Err(PathPolicyError::OutsideTargetAllowedRoots(resolved))
    } else {
        Err(PathPolicyError::OutsideTargetWorkspace {
            path: resolved,
            root: workspace_root.as_str().to_owned(),
        })
    }
}

fn normalize_remote_absolute(path: &str) -> String {
    let mut components = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            value => components.push(value),
        }
    }
    if components.is_empty() {
        return "/".to_owned();
    }
    format!("/{}", components.join("/"))
}

fn remote_path_within_any(candidate: &str, roots: &[TargetRoot]) -> bool {
    roots.iter().any(|root| {
        let normalized_root = normalize_remote_absolute(root.as_str());
        normalized_root == "/"
            || candidate == normalized_root
            || candidate
                .strip_prefix(&normalized_root)
                .is_some_and(|suffix| suffix.starts_with('/'))
    })
}

/// Canonicalize a path that may not yet exist. Walks up until a
/// directory exists, canonicalizes that ancestor, then reattaches the
/// trailing segments. Returns an `OutsideWorkspace` error when the
/// nearest existing ancestor is *not* under the workspace root (which
/// catches attempted escapes that target a not-yet-existing `..`).
///
/// Canonicalize a path that may not yet exist, refusing an escape with a typed
/// error. The shared prefix helper is synchronous and cannot fail.
async fn canonicalize_existing(path: &Path) -> Result<PathBuf, PathPolicyError> {
    if path.as_os_str().is_empty() {
        return Err(PathPolicyError::EmptyPath);
    }
    if let Ok(existing) = tokio::fs::canonicalize(path).await {
        return Ok(existing);
    }
    let mut current: PathBuf = path.to_path_buf();
    let mut suffix_segments: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if tokio::fs::metadata(&current).await.is_ok() {
            let canon = tokio::fs::canonicalize(&current).await.map_err(|e| {
                PathPolicyError::CanonicalizationFailed(path.to_path_buf(), e.to_string())
            })?;
            let mut joined = canon;
            for seg in suffix_segments.iter().rev() {
                joined.push(seg);
            }
            // The missing suffix may have become present (or changed) while
            // it was being reconstructed. Prefer a full canonicalization
            // when it now succeeds so newly-created symlinks cannot bypass
            // the caller's containment check.
            return Ok(tokio::fs::canonicalize(&joined).await.unwrap_or(joined));
        }
        match current.file_name() {
            Some(name) => {
                suffix_segments.push(name.to_os_string());
                current.pop();
            }
            None => {
                return Err(PathPolicyError::CanonicalizationFailed(
                    path.to_path_buf(),
                    "no existing ancestor".to_string(),
                ));
            }
        }
    }
}

async fn resolve_under_root(root: &Path, requested: &Path) -> Result<PathBuf, PathPolicyError> {
    let joined = root.join(requested);
    let canonical = canonicalize_existing(&joined).await?;
    if !canonical.starts_with(root) {
        return Err(PathPolicyError::OutsideWorkspace(
            canonical,
            root.to_path_buf(),
        ));
    }
    Ok(canonical)
}

fn path_within_any(candidate: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| candidate.starts_with(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("marker.txt"), label).unwrap();
        dir
    }

    fn remote_workspace() -> WorkspaceRecord {
        let now = Utc::now();
        WorkspaceRecord {
            id: WorkspaceId::new(),
            target: WorkspaceTarget::Ssh {
                host: RemoteHostRef::parse("host-a").unwrap(),
                root: TargetRoot::new("/srv/project").unwrap(),
            },
            canonical_root: PathBuf::new(),
            display_name: "remote-test".to_string(),
            created_at: now,
            last_opened_at: now,
            archived_at: None,
        }
    }

    #[test]
    fn target_root_accepts_bounded_absolute_text() {
        let root = TargetRoot::new("/srv/project").unwrap();
        assert_eq!(root.as_str(), "/srv/project");
        assert!(root.is_absolute());
        assert!(!root.is_root());
        assert!(TargetRoot::new("/").unwrap().is_root());
    }

    #[test]
    fn target_root_rejects_relative_text() {
        assert_eq!(
            TargetRoot::new("relative/path").unwrap_err(),
            TargetRootError::Relative
        );
    }

    #[test]
    fn target_root_rejects_nul() {
        assert_eq!(
            TargetRoot::new("/srv/project\0hidden").unwrap_err(),
            TargetRootError::ContainsNul
        );
    }

    #[test]
    fn target_root_rejects_control_characters() {
        assert_eq!(
            TargetRoot::new("/srv/project\nchild").unwrap_err(),
            TargetRootError::ContainsControlCharacter
        );
    }

    #[test]
    fn target_root_rejects_excessive_length() {
        let root = format!("/{}", "x".repeat(MAX_TARGET_ROOT_LENGTH));
        assert_eq!(TargetRoot::new(root).unwrap_err(), TargetRootError::TooLong);
    }

    #[test]
    fn workspace_target_distinguishes_local_and_remote_text_roots() {
        let remote = WorkspaceTarget::Ssh {
            host: RemoteHostRef::parse("host-a").unwrap(),
            root: TargetRoot::new("/srv/project").unwrap(),
        };
        assert!(WorkspaceTarget::Local.is_local());
        assert!(!remote.is_local());
        assert_eq!(remote.remote_parts().unwrap().1.as_str(), "/srv/project");
    }

    struct StaticHostGate(RemoteWorkspaceHostState);

    #[async_trait::async_trait]
    impl RemoteWorkspaceHostGate for StaticHostGate {
        async fn host_state(&self, _host: &RemoteHostRef) -> RemoteWorkspaceHostState {
            self.0
        }
    }

    fn host_a() -> RemoteHostRef {
        RemoteHostRef::parse("host-a").unwrap()
    }

    fn host_b() -> RemoteHostRef {
        RemoteHostRef::parse("host-b").unwrap()
    }

    fn srv_root() -> TargetRoot {
        TargetRoot::new("/srv/project").unwrap()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_registration_without_gate_refuses_and_creates_nothing() {
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.unwrap();
        let result = registry.get_or_register_remote(host_a(), srv_root()).await;
        assert!(matches!(
            result,
            Err(WorkspaceError::RemoteHostUnavailable(host)) if host == host_a()
        ));
        assert!(registry.list(true).await.unwrap().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_registration_distinguishes_unknown_and_disconnected_hosts() {
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.unwrap();
        registry.set_remote_host_gate(Some(Arc::new(StaticHostGate(
            RemoteWorkspaceHostState::NotFound,
        ))));
        let missing = registry.get_or_register_remote(host_a(), srv_root()).await;
        assert!(matches!(
            missing,
            Err(WorkspaceError::RemoteHostNotFound(host)) if host == host_a()
        ));
        registry.set_remote_host_gate(Some(Arc::new(StaticHostGate(
            RemoteWorkspaceHostState::Disconnected,
        ))));
        let offline = registry.get_or_register_remote(host_a(), srv_root()).await;
        assert!(matches!(
            offline,
            Err(WorkspaceError::RemoteHostDisconnected(host)) if host == host_a()
        ));
        assert!(registry.list(true).await.unwrap().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_registration_is_target_scoped_idempotent_and_hydrates() {
        let store: Arc<dyn WorkspaceStore> = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(Arc::clone(&store)).await.unwrap();
        registry.set_remote_host_gate(Some(Arc::new(StaticHostGate(
            RemoteWorkspaceHostState::Active,
        ))));
        let first = registry
            .get_or_register_remote(host_a(), srv_root())
            .await
            .unwrap();
        assert!(first.target.remote_parts().is_some());
        assert!(first.canonical_root.as_os_str().is_empty());
        assert_eq!(first.display_name, "project");
        let again = registry
            .get_or_register_remote(host_a(), srv_root())
            .await
            .unwrap();
        assert_eq!(first.id, again.id);
        let other_host = registry
            .get_or_register_remote(host_b(), srv_root())
            .await
            .unwrap();
        assert_ne!(first.id, other_host.id);
        assert_eq!(registry.list(true).await.unwrap().len(), 2);
        let stored = store
            .load_by_target(&host_a(), &srv_root())
            .await
            .unwrap()
            .expect("remote workspace is persisted by target");
        assert_eq!(stored.id, first.id);

        let reloaded = WorkspaceRegistry::load(Arc::clone(&store)).await.unwrap();
        let resolved = reloaded.resolve(&first.id).await.unwrap();
        assert_eq!(
            resolved
                .target
                .remote_parts()
                .map(|(h, r)| (h.as_str(), r.as_str())),
            Some(("host-a", "/srv/project"))
        );
        assert!(resolved.canonical_root.as_os_str().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_resolvers_stay_target_scoped_and_refuse_escape() {
        let context = ExecutionContext::with_remote_allowed_roots(
            Arc::new(remote_workspace()),
            Some("remote-session".to_string()),
            Vec::new(),
            Vec::new(),
            Default::default(),
        )
        .unwrap();
        let resolved = context
            .resolve_read_path(Path::new("src/lib.rs"))
            .await
            .unwrap();
        assert!(matches!(
            &resolved,
            ResolvedWorkspacePath::Remote { host, root }
                if host.as_str() == "host-a" && root.as_str() == "/srv/project/src/lib.rs"
        ));
        assert_eq!(
            resolved.into_local_path().unwrap_err(),
            PathPolicyError::RemoteTargetNotLocal
        );
        assert!(matches!(
            context
                .resolve_read_path(Path::new("../../etc/passwd"))
                .await,
            Err(PathPolicyError::OutsideTargetWorkspace { .. })
        ));
        assert!(matches!(
            context.resolve_write_path(Path::new("/etc/passwd")).await,
            Err(PathPolicyError::OutsideTargetAllowedRoots(_))
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_execution_context_keeps_local_paths_empty_and_scopes_remote_cwd() {
        let context = ExecutionContext::new(
            Arc::new(remote_workspace()),
            Some("remote-session".to_string()),
            Default::default(),
        );
        assert_eq!(
            context
                .target
                .remote_parts()
                .map(|(host, root)| (host.as_str(), root.as_str())),
            Some(("host-a", "/srv/project"))
        );
        assert!(context.workspace_root.as_os_str().is_empty());
        assert!(context.working_directory.as_os_str().is_empty());
        assert_eq!(
            context
                .remote_working_directory
                .as_ref()
                .map(TargetRoot::as_str),
            Some("/srv/project")
        );
        let local = temp_root("local");
        assert!(matches!(
            context.with_working_directory(local.path().to_path_buf()),
            Err(WorkspaceError::RemotePathUnavailable)
        ));
        let nested = context
            .with_remote_working_directory(TargetRoot::new("/srv/project/crates").unwrap())
            .expect("nested remote working directory within the workspace root");
        assert!(nested.workspace_root.as_os_str().is_empty());
        assert!(nested.working_directory.as_os_str().is_empty());
        let resolved = nested.resolve_relative_cwd(None).await.unwrap();
        assert!(matches!(
            resolved,
            ResolvedWorkspacePath::Remote { host, root }
                if host.as_str() == "host-a" && root.as_str() == "/srv/project/crates"
        ));
        assert!(matches!(
            context.with_remote_working_directory(TargetRoot::new("/etc").unwrap()),
            Err(WorkspaceError::RemoteTargetPathEscape)
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_target_round_trips_after_database_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("workspace.db");
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&database)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        crate::session::schema::migrate(&pool).await.unwrap();
        let store = SqliteWorkspaceStore::new(pool.clone());
        let record = remote_workspace();
        store.upsert(&record).await.unwrap();
        drop(store);
        pool.close().await;

        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&database)
            .create_if_missing(false)
            .foreign_keys(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        crate::session::schema::migrate(&pool).await.unwrap();
        let store = SqliteWorkspaceStore::new(pool);
        let reopened = store.load_by_id(record.id.as_str()).await.unwrap().unwrap();
        assert_eq!(reopened.target, record.target);
        assert!(reopened.canonical_root.as_os_str().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn session_default_working_directory_is_separate_from_workspace_ceiling() {
        let dir = temp_root("root");
        let nested = dir.path().join("crates");
        std::fs::create_dir(&nested).unwrap();
        let registry = WorkspaceRegistry::load(Arc::new(InMemoryWorkspaceStore::new()))
            .await
            .unwrap();
        let record = registry.get_or_register(dir.path()).await.unwrap();
        let root_context =
            ExecutionContext::new(record.clone(), Some("session-1".into()), Default::default());
        let context = root_context.with_working_directory(nested.clone()).unwrap();
        assert_eq!(context.workspace_root, record.canonical_root);
        assert_eq!(context.working_directory, nested.canonicalize().unwrap());
        assert_eq!(
            context
                .resolve_relative_cwd(None)
                .await
                .unwrap()
                .into_local_path()
                .unwrap(),
            context.working_directory
        );
        assert_eq!(
            context
                .resolve_read_path(Path::new("Cargo.toml"))
                .await
                .unwrap()
                .into_local_path()
                .unwrap(),
            nested.canonicalize().unwrap().join("Cargo.toml")
        );
        assert!(context
            .with_working_directory(dir.path().parent().unwrap().to_path_buf())
            .is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn registers_and_dedupes_canonical_root() {
        let dir = temp_root("a");
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store.clone()).await.unwrap();

        let first = registry.get_or_register(dir.path()).await.unwrap();
        let again = registry.get_or_register(dir.path()).await.unwrap();
        assert_eq!(first.id, again.id);
        // A symlink alias is refused instead of being treated as a second
        // user-selected project directory.
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
        assert!(matches!(
            registry.get_or_register(&alias).await,
            Err(WorkspaceError::InvalidRootPath(_))
        ));

        let all = registry.list(false).await.unwrap();
        assert_eq!(all.len(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rejects_nonexistent_and_files() {
        let dir = temp_root("a");
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.unwrap();

        let missing = dir.path().join("nope");
        assert!(matches!(
            registry.get_or_register(&missing).await,
            Err(WorkspaceError::NotADirectory(_))
        ));

        let file = dir.path().join("marker.txt");
        assert!(matches!(
            registry.get_or_register(&file).await,
            Err(WorkspaceError::NotADirectory(_))
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rejects_relative_root_before_resolving_against_process_cwd() {
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.unwrap();
        assert!(matches!(
            registry
                .get_or_register(Path::new("relative/project"))
                .await,
            Err(WorkspaceError::InvalidRootPath(_))
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn archive_filter_and_resolve() {
        let dir = temp_root("a");
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.unwrap();
        let rec = registry.get_or_register(dir.path()).await.unwrap();
        assert!(registry.list(false).await.unwrap().len() == 1);
        registry.archive(&rec.id).await.unwrap();
        assert!(registry.list(false).await.unwrap().is_empty());
        let archived = registry.list(true).await.unwrap();
        assert!(archived.iter().all(|r| r.is_archived()));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execution_context_resolves_cwd() {
        let dir = temp_root("a");
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.unwrap();
        let rec = registry.get_or_register(dir.path()).await.unwrap();
        let ctx = ExecutionContext::new(rec.clone(), Some("s".into()), Default::default());

        // None => workspace root
        let cwd = ctx
            .resolve_relative_cwd(None)
            .await
            .unwrap()
            .into_local_path()
            .unwrap();
        assert_eq!(cwd, rec.canonical_root);

        // Relative subdir resolves under workspace root
        let sub_rel = Path::new("sub");
        let cwd_rel = ctx
            .resolve_relative_cwd(Some(sub_rel))
            .await
            .unwrap()
            .into_local_path()
            .unwrap();
        assert!(cwd_rel.starts_with(&rec.canonical_root));
        assert!(cwd_rel.ends_with("sub"));

        // Relative escape via `..` rejected
        let escape = Path::new("../escape");
        match ctx.resolve_relative_cwd(Some(escape)).await {
            Err(PathPolicyError::OutsideWorkspace(_, _)) => {}
            other => panic!("expected outside-workspace error, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn read_and_write_paths_check_allowed_roots() {
        let workspace_dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace_dir.path().join("src")).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.unwrap();
        let rec = registry
            .get_or_register(workspace_dir.path())
            .await
            .unwrap();
        let ctx = ExecutionContext::new(rec.clone(), None, Default::default());

        // Inside workspace
        let inside = workspace_dir.path().join("src");
        assert!(ctx.resolve_read_path(&inside).await.is_ok());
        assert!(ctx.resolve_write_path(&inside).await.is_ok());

        // Relative escape via `..`
        let escape = Path::new("../escaped");
        assert!(matches!(
            ctx.resolve_read_path(escape).await,
            Err(PathPolicyError::OutsideWorkspace(_, _))
        ));

        // Absolute path outside any allowed root
        let outside = elsewhere.path();
        let canonical_outside = std::fs::canonicalize(outside).unwrap();
        assert!(matches!(
            ctx.resolve_read_path(&canonical_outside).await,
            Err(PathPolicyError::OutsideAllowedRoots(_))
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn path_resolution_rejects_empty_paths() {
        assert_eq!(
            canonicalize_existing(Path::new("")).await.unwrap_err(),
            PathPolicyError::EmptyPath,
        );
    }
}
