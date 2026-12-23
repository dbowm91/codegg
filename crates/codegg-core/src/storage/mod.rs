//! SQLite database storage layer.
//!
//! ## Storage ownership (Phase 3)
//!
//! The daemon's SQLite database is split into two distinct concerns:
//!
//! 1. **User-scoped daemon catalog** -- owns workspace records, session
//!    catalog and messages, notification history, durable jobs (Phase 4+),
//!    and daemon-global metadata. Created via [`init_daemon_catalog`].
//! 2. **Workspace-local legacy project store** -- a project-rooted
//!    `<workspace>/.codegg/sessions.db` retained for backward compat
//!    with existing sessions. Initialized via
//!    [`init_migrated_legacy_project_store`]; the un-migrated
//!    [`init_legacy_project_store`] is reserved for the legacy import
//!    tooling, which must be able to inspect a file before trusting it.

pub mod immediate;
pub mod paths;
pub mod preferences;
#[path = "../snippets/mod.rs"]
pub mod snippets;
pub mod worktree_preference;
pub use immediate::{begin_immediate, ImmediateWrite};
pub use paths::DaemonPaths;
pub use preferences::{
    parse_session_panel_sections, parse_statusline_segments, UserPreferences, KEY_MODEL_LAST_USED,
    KEY_SESSION_PANEL_SECTIONS, KEY_STATUSLINE_SEGMENTS, KEY_THEME_ACTIVE,
    MAX_SESSION_PANEL_SECTIONS, MAX_SESSION_PANEL_VALUE_LEN, MAX_STATUSLINE_SEGMENTS,
    MAX_STATUSLINE_VALUE_LEN,
};
pub use worktree_preference::{
    validate_worktree_preference_key, WorktreePreference, WorktreePreferences,
    MAX_WORKTREE_PREFERENCE_VALUE_LEN, WORKTREE_PREFERENCE_KEYS,
};

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;
use tracing::{debug, info, warn};

use crate::error::StorageError;

/// Storage layout marker. Bumped whenever the on-disk schema or
/// directory layout changes in a way that requires a deliberate
/// migration path. Existing project-local session databases can be
/// discovered and imported into the daemon catalog using this marker.
///
/// Two writer-permit migrations were renumbered from v84/v85 to v86/v87,
/// because v84 and v85 were already published. The constant tracks the
/// highest wired migration, which is now v87.
///
/// The `migrate_v84` of the reasoning-selection column -- the additive
/// `runtime_preferences.reasoning_selection` column -- was renumbered to
/// **v88**, because v84 (the additive network-intent preference) and v85
/// (the private index publication journal) were published first. The
/// constant therefore moves 87 → 88. The renumbering is additive and changes
/// the meaning of no published database: v88 is a new migration above every
/// published one.
///
/// ADR-0051 option B adds **v89**, the durable delegated-run transcript: one
/// append-only row table keyed by `AgentRunId`, plus its per-run aggregate.
///
/// Adds **v90**, the delegated run's attempt record.
/// ADR-0055 adds **v91**, the revisioned session-relative working directory.
/// A002 adds **v92**, the durable marker for exclusive read-only worktree leases,
/// and **v93**, the run's durable read-only placement projection flag.
///
/// Adds **v94**, the daemon's durable skill-promotion record, keyed on
/// the canonical `WorkspaceId`.
/// Migration markers: v96–v100; snippets v101; project agent trust v102; session origin v103; retry payload v104; model favorites v105; session pin stack and archive cause v106; durable remote hosts v107.
pub const STORAGE_LAYOUT_VERSION: u32 = 107;

pub struct Database {
    pool: SqlitePool,
}

impl Database {
    pub async fn new(path: &str) -> Result<Self, StorageError> {
        let pool = connect_and_configure(path, 10).await?;
        crate::session::schema::migrate(&pool).await?;

        let db = Self { pool };

        db.try_checkpoint_wal().await;

        db.spawn_background_integrity_check().await;

        Ok(db)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn migrate(&self) -> Result<(), StorageError> {
        crate::session::schema::migrate(&self.pool).await
    }

    pub async fn health_check(&self) -> Result<(), StorageError> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .map_err(|e| StorageError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn close(self) {
        if let Err(e) = self.checkpoint_wal().await {
            warn!("WAL checkpoint on close failed: {}", e);
        }
        self.pool.close().await;
    }

    async fn checkpoint_wal(&self) -> Result<(), StorageError> {
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.pool)
            .await
            .map_err(|e| StorageError::Database(format!("WAL checkpoint failed: {}", e)))?;
        Ok(())
    }

    async fn try_checkpoint_wal(&self) {
        if let Err(e) = self.checkpoint_wal().await {
            debug!("WAL checkpoint (non-fatal): {}", e);
        }
    }

    async fn spawn_background_integrity_check(&self) {
        let pool = self.pool.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if let Err(e) = run_quick_integrity_check(&pool).await {
                warn!("database integrity check warning: {}", e);
            }
        });
    }
}

/// Initialize the user-scoped daemon catalog database. The catalog owns
/// workspace records, session catalog and messages, notification
/// history, and Phase 4+ durable job metadata. It does NOT own
/// workspace-local artifacts such as RunStore data.
///
/// Use the supplied [`DaemonPaths`] to resolve platform-appropriate
/// locations. The default paths follow the operating system's
/// user-data conventions:
/// - macOS: `~/Library/Application Support/codegg/codegg.db`
/// - Linux: `$XDG_DATA_HOME/codegg/codegg.db` (or `~/.local/share/`)
pub async fn init_daemon_catalog(paths: &DaemonPaths) -> Result<SqlitePool, StorageError> {
    let db_path = paths.catalog_db_path();
    init_pool_at(&db_path).await
}

/// Initialize the user-scoped daemon catalog after applying all migrations.
///
/// Migration deliberately uses a single-connection pool because the schema
/// migrator runs its statements inside an explicit transaction. The migrated
/// pool is closed before the normal runtime pool is opened so daemon startup
/// has one obvious, reusable bootstrap contract.
pub async fn init_migrated_daemon_catalog(paths: &DaemonPaths) -> Result<SqlitePool, StorageError> {
    let migration_pool = init_pool_at_for_migration(&paths.catalog_db_path()).await?;
    crate::session::schema::migrate(&migration_pool).await?;
    migration_pool.close().await;
    init_daemon_catalog(paths).await
}

/// Initialize a legacy project-local SQLite database at
/// `<project_root>/.codegg/sessions.db`. Retained for backward compat
/// and for the migration tooling that imports legacy project databases
/// into the daemon catalog.
///
/// New code MUST NOT use this for production storage; production
/// daemons use [`init_daemon_catalog`] instead.
pub async fn init_legacy_project_store(project_root: &Path) -> Result<SqlitePool, StorageError> {
    let db_path = project_root.join(".codegg").join("sessions.db");
    init_pool_at(&db_path).await
}

/// Initialize the legacy project store **and apply all migrations**, so the
/// returned pool is immediately usable by `SessionStore` / `MessageStore`.
///
/// [`init_legacy_project_store`] deliberately does not migrate: the legacy
/// import tooling opens the same path to decide whether a file is a real
/// legacy session database, and migrating first would make that probe
/// self-fulfilling. Every *consumer* of the project store — the CLI session
/// commands, the in-process core, and the standalone server — wants the
/// schema, not the probe, and must use this entry point instead.
///
/// Migration uses a single-connection pool because the schema migrator runs
/// its statements inside an explicit transaction; the migrated pool is closed
/// before the normal runtime pool is opened, mirroring
/// [`init_migrated_daemon_catalog`].
pub async fn init_migrated_legacy_project_store(
    project_root: &Path,
) -> Result<SqlitePool, StorageError> {
    let db_path = project_root.join(".codegg").join("sessions.db");
    let migration_pool = init_pool_at_for_migration(&db_path).await?;
    crate::session::schema::migrate(&migration_pool).await?;
    migration_pool.close().await;
    init_pool_at(&db_path).await
}

/// Initialize a SQLite pool at the given path, ensuring the parent
/// directory exists and applying the standard pragmas.
pub async fn init_pool_at(db_path: &Path) -> Result<SqlitePool, StorageError> {
    let dir = db_path.parent().ok_or_else(|| {
        StorageError::Database(format!("invalid database path: {}", db_path.display()))
    })?;

    debug!("initializing database at: {}", db_path.display());

    if !dir.exists() {
        info!("creating database directory: {}", dir.display());
        tokio::fs::create_dir_all(dir).await.map_err(|e| {
            StorageError::Database(format!(
                "failed to create database directory {}: {}",
                dir.display(),
                e
            ))
        })?;
    }

    let dir_metadata = tokio::fs::metadata(dir).await.map_err(|e| {
        StorageError::Database(format!(
            "cannot access database directory {}: {}",
            dir.display(),
            e
        ))
    })?;

    if dir_metadata.permissions().readonly() {
        return Err(StorageError::Database(format!(
            "database directory {} is read-only",
            dir.display()
        )));
    }

    let db_path_str = db_path.to_string_lossy().to_string();

    let pool = connect_and_configure(&db_path_str, 10).await?;

    info!(
        "database initialized successfully at: {}",
        db_path.display()
    );

    Ok(pool)
}

/// Initialize a SQLite pool with one connection for schema migration.
///
/// The historical schema migrator uses an explicit transaction while it
/// accepts a pool. A single-connection pool keeps every migration statement
/// on that transaction's connection and prevents a fresh catalog from
/// self-deadlocking while it is bootstrapped.
pub async fn init_pool_at_for_migration(db_path: &Path) -> Result<SqlitePool, StorageError> {
    let dir = db_path.parent().ok_or_else(|| {
        StorageError::Database(format!("invalid database path: {}", db_path.display()))
    })?;
    tokio::fs::create_dir_all(dir).await.map_err(|e| {
        StorageError::Database(format!(
            "failed to create database directory {}: {}",
            dir.display(),
            e
        ))
    })?;
    connect_and_configure(&db_path.to_string_lossy(), 1).await
}

async fn connect_and_configure(
    path: &str,
    max_connections: u32,
) -> Result<SqlitePool, StorageError> {
    // Per-connection pragmas MUST ride the connect options, not a
    // post-connect query: a `PRAGMA busy_timeout` executed through the
    // pool touches exactly one pooled connection, leaving every other
    // connection at busy_timeout=0 (instant SQLITE_BUSY on transient
    // contention — observed as dropped projection publications under
    // concurrent turn + subscription load in E2E). Builder options
    // apply to every connection the pool opens.
    let options = SqliteConnectOptions::from_str(path)
        .map_err(|e| StorageError::Database(format!("invalid database path {}: {}", path, e)))?
        .create_if_missing(true)
        .busy_timeout(Duration::from_secs(30))
        .foreign_keys(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .synchronous(sqlx::sqlite::SqliteSynchronous::Normal);

    let pool = SqlitePoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(30))
        .connect_with(options)
        .await
        .map_err(|e| StorageError::Database(format!("failed to open database {}: {}", path, e)))?;

    sqlx::query(
        r#"
        PRAGMA journal_mode=WAL;
        PRAGMA wal_autocheckpoint = 1000;
        PRAGMA synchronous = NORMAL;
        PRAGMA mmap_size = 268435456;
        PRAGMA cache_size = -2000;
        PRAGMA temp_store = MEMORY;
        PRAGMA foreign_keys = ON;
        "#,
    )
    .execute(&pool)
    .await
    .map_err(|e| StorageError::Database(e.to_string()))?;

    Ok(pool)
}

/// Legacy, ambiguous entry point retained for tests and standalone
/// invocations. Production daemons use [`init_daemon_catalog`]. The
/// caller-supplied `project_dir` controls where the database file is
/// created; an empty string falls back to the user config directory.
///
/// This wrapper intentionally retains the same ambiguous
/// `<dir>/.codegg/sessions.db` layout so legacy callers do not need to
/// change at the call site. New code MUST NOT use this.
#[deprecated(
    since = "0.1.0",
    note = "Use init_daemon_catalog or init_legacy_project_store instead"
)]
pub async fn init(project_dir: &str) -> Result<SqlitePool, StorageError> {
    if project_dir.is_empty() {
        // Empty project_dir resolves to the user config directory,
        // matching the historical behavior.
        let dir = dirs::config_dir()
            .map(|d| d.join("codegg"))
            .unwrap_or_else(|| PathBuf::from(".codegg"));
        let db_path = dir.join("sessions.db");
        return init_pool_at(&db_path).await;
    }
    let path = std::path::PathBuf::from(project_dir);
    init_legacy_project_store(&path).await
}

async fn run_quick_integrity_check(pool: &SqlitePool) -> Result<(), StorageError> {
    let result: (String,) = sqlx::query_as("PRAGMA quick_check")
        .fetch_one(pool)
        .await
        .map_err(|e| StorageError::Database(format!("integrity check failed: {}", e)))?;

    if result.0 != "ok" {
        return Err(StorageError::Database(format!(
            "integrity check found issues: {}",
            result.0
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn init_daemon_catalog_creates_user_scoped_db() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = DaemonPaths::with_overrides(Some(tmp.path().to_path_buf()), None);
        let pool = init_daemon_catalog(&paths).await.unwrap();
        // The catalog path is constructed from the override data root.
        let expected = tmp.path().join("codegg.db");
        assert!(
            expected.exists(),
            "catalog db should exist at {:?}",
            expected
        );
        let _: (i64,) = sqlx::query_as("SELECT 1").fetch_one(&pool).await.unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn connect_and_configure_applies_busy_timeout_to_every_pool_connection() {
        let tmp = tempfile::tempdir().unwrap();
        let database = format!(
            "sqlite://{}",
            tmp.path().join("busy-timeout.sqlite").display()
        );
        let pool = connect_and_configure(&database, 3).await.unwrap();
        let mut connections = Vec::new();
        for _ in 0..3 {
            connections.push(pool.acquire().await.unwrap());
        }

        for connection in &mut connections {
            let (timeout_ms,): (i64,) = sqlx::query_as("PRAGMA busy_timeout")
                .fetch_one(&mut **connection)
                .await
                .unwrap();
            assert_eq!(timeout_ms, 30_000);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn init_legacy_project_store_anchors_at_codegg_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_legacy_project_store(tmp.path()).await.unwrap();
        let expected = tmp.path().join(".codegg").join("sessions.db");
        assert!(
            expected.exists(),
            "legacy project db should exist at {:?}",
            expected
        );
        let _: (i64,) = sqlx::query_as("SELECT 1").fetch_one(&pool).await.unwrap();
    }

    /// The initializer applies migrations so session stores can query the
    /// returned pool.
    #[tokio::test(flavor = "current_thread")]
    async fn init_migrated_legacy_project_store_creates_session_schema() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_migrated_legacy_project_store(tmp.path())
            .await
            .unwrap();

        let count: (i64,) = sqlx::query_as("SELECT count(*) FROM session")
            .fetch_one(&pool)
            .await
            .expect("session table must exist after the migrated initializer");
        assert_eq!(count.0, 0);
    }

    /// The un-migrated initializer must stay un-migrated: the legacy import
    /// tooling uses it to decide whether a file is a real legacy database.
    #[tokio::test(flavor = "current_thread")]
    async fn init_legacy_project_store_does_not_migrate() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = init_legacy_project_store(tmp.path()).await.unwrap();

        let err = sqlx::query_as::<_, (i64,)>("SELECT count(*) FROM session")
            .fetch_one(&pool)
            .await
            .expect_err("legacy initializer must leave the schema unmigrated");
        assert!(
            format!("{err}").contains("session"),
            "unexpected error: {err}"
        );
    }
}
