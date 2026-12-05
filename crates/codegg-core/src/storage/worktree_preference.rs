//! Durable preferences keyed to a project's managed checkout.
//! Missing rows remain defaults, so off does not require a stored value.

use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::SqlitePool;

use crate::error::StorageError;
use crate::storage::begin_immediate;

/// The only preference keys admitted by this storage version.
pub const WORKTREE_PREFERENCE_KEYS: [&str; 2] = ["advisor.enabled", "advisor.model"];
/// Values stay bounded so the preference table cannot hold unbounded text.
pub const MAX_WORKTREE_PREFERENCE_VALUE_LEN: usize = 512;

/// Reject keys outside the bounded preference namespace.
pub fn validate_worktree_preference_key(key: &str) -> bool {
    WORKTREE_PREFERENCE_KEYS.contains(&key)
}

/// One persisted preference and its compare-and-set revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreePreference {
    /// The durable logical project identity.
    pub project_id: String,
    /// The managed checkout identity, or empty for the primary checkout.
    pub worktree_id: String,
    /// One of the admitted preference keys.
    pub key: String,
    /// The preference value stored for this checkout.
    pub value: String,
    /// Monotonic per-row token used to refuse stale writes.
    pub revision: i64,
    /// Epoch-millisecond timestamp of the last successful write.
    pub updated_at: i64,
}

/// Access the daemon's checkout-scoped preferences through its migrated pool.
#[derive(Clone)]
pub struct WorktreePreferences {
    pool: SqlitePool,
}

impl WorktreePreferences {
    /// Bind the store to the daemon pool that owns the preference table.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Read one preference; absence is the default, while database failures remain errors.
    pub async fn get_worktree_preference(
        &self,
        project_id: &str,
        worktree_id: &str,
        key: &str,
    ) -> Result<Option<WorktreePreference>, StorageError> {
        validate_key(key)?;
        let row: Option<WorktreePreferenceRow> = sqlx::query_as(
            "SELECT project_id, worktree_id, key, value, revision, updated_at FROM worktree_preference WHERE project_id = ? AND worktree_id = ? AND key = ?",
        )
        .bind(project_id)
        .bind(worktree_id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(row.map(WorktreePreference::from))
    }

    /// Compare-and-set one checkout value so a stale command cannot overwrite a newer choice.
    pub async fn set_worktree_preference(
        &self,
        project_id: &str,
        worktree_id: &str,
        key: &str,
        value: &str,
        expected_revision: Option<i64>,
    ) -> Result<WorktreePreference, StorageError> {
        validate_key(key)?;
        if value.len() > MAX_WORKTREE_PREFERENCE_VALUE_LEN {
            return Err(StorageError::Conflict(format!(
                "worktree preference value exceeds {MAX_WORKTREE_PREFERENCE_VALUE_LEN} bytes"
            )));
        }

        let mut tx = begin_immediate(&self.pool).await.map_err(database_error)?;
        let current_revision: Option<i64> = sqlx::query_scalar(
            "SELECT revision FROM worktree_preference WHERE project_id = ? AND worktree_id = ? AND key = ?",
        )
        .bind(project_id)
        .bind(worktree_id)
        .bind(key)
        .fetch_optional(&mut **tx)
        .await
        .map_err(database_error)?;

        let matches = match (current_revision, expected_revision) {
            (None, None | Some(0)) => true,
            (Some(current), Some(expected)) if current > 0 && current == expected => true,
            _ => false,
        };
        if !matches {
            return Err(revision_conflict(expected_revision, current_revision));
        }

        let revision = current_revision
            .map(|current| current.checked_add(1))
            .unwrap_or(Some(1))
            .ok_or_else(|| revision_conflict(expected_revision, current_revision))?;
        let updated_at = now_millis();
        match current_revision {
            Some(current) => {
                let result = sqlx::query(
                    "UPDATE worktree_preference SET value = ?, revision = ?, updated_at = ? WHERE project_id = ? AND worktree_id = ? AND key = ? AND revision = ?",
                )
                .bind(value)
                .bind(revision)
                .bind(updated_at)
                .bind(project_id)
                .bind(worktree_id)
                .bind(key)
                .bind(current)
                .execute(&mut **tx)
                .await
                .map_err(database_error)?;
                if result.rows_affected() != 1 {
                    let actual: Option<i64> = sqlx::query_scalar(
                        "SELECT revision FROM worktree_preference WHERE project_id = ? AND worktree_id = ? AND key = ?",
                    )
                    .bind(project_id)
                    .bind(worktree_id)
                    .bind(key)
                    .fetch_optional(&mut **tx)
                    .await
                    .map_err(database_error)?;
                    return Err(revision_conflict(expected_revision, actual));
                }
            }
            None => {
                sqlx::query(
                    "INSERT INTO worktree_preference (project_id, worktree_id, key, value, revision, updated_at) VALUES (?, ?, ?, ?, 1, ?)",
                )
                .bind(project_id)
                .bind(worktree_id)
                .bind(key)
                .bind(value)
                .bind(updated_at)
                .execute(&mut **tx)
                .await
                .map_err(database_error)?;
            }
        }

        tx.commit().await.map_err(database_error)?;
        Ok(WorktreePreference {
            project_id: project_id.to_string(),
            worktree_id: worktree_id.to_string(),
            key: key.to_string(),
            value: value.to_string(),
            revision,
            updated_at,
        })
    }

    /// Delete a preference so off and never-configured share the same default state.
    pub async fn delete_worktree_preference(
        &self,
        project_id: &str,
        worktree_id: &str,
        key: &str,
    ) -> Result<bool, StorageError> {
        validate_key(key)?;
        let result = sqlx::query(
            "DELETE FROM worktree_preference WHERE project_id = ? AND worktree_id = ? AND key = ?",
        )
        .bind(project_id)
        .bind(worktree_id)
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(database_error)?;
        Ok(result.rows_affected() > 0)
    }
}

type WorktreePreferenceRow = (String, String, String, String, i64, i64);

impl From<WorktreePreferenceRow> for WorktreePreference {
    fn from(
        (project_id, worktree_id, key, value, revision, updated_at): WorktreePreferenceRow,
    ) -> Self {
        Self {
            project_id,
            worktree_id,
            key,
            value,
            revision,
            updated_at,
        }
    }
}

fn validate_key(key: &str) -> Result<(), StorageError> {
    if validate_worktree_preference_key(key) {
        Ok(())
    } else {
        Err(StorageError::Conflict(format!(
            "unknown worktree preference key {key:?}"
        )))
    }
}

fn revision_conflict(expected: Option<i64>, current: Option<i64>) -> StorageError {
    StorageError::Conflict(format!(
        "worktree preference revision conflict: expected revision {expected:?}, current revision {current:?}"
    ))
}

fn database_error(error: sqlx::Error) -> StorageError {
    StorageError::Database(error.to_string())
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::time::Duration;

    async fn temp_pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(5))
            .connect("sqlite::memory:")
            .await
            .expect("connect to in-memory db");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate preference schema");
        pool
    }

    #[tokio::test(flavor = "current_thread")]
    async fn missing_preference_reads_as_none() {
        let prefs = WorktreePreferences::new(temp_pool().await);
        let got = prefs
            .get_worktree_preference("project", "", "advisor.enabled")
            .await
            .expect("read missing preference");
        assert!(got.is_none(), "a missing row is the default");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn preference_round_trip_advances_revision() {
        let prefs = WorktreePreferences::new(temp_pool().await);
        let first = prefs
            .set_worktree_preference("project", "", "advisor.enabled", "true", None)
            .await
            .expect("create preference");
        assert_eq!(first.revision, 1);
        let stored = prefs
            .get_worktree_preference("project", "", "advisor.enabled")
            .await
            .expect("read preference")
            .expect("created row exists");
        assert_eq!(stored, first);

        let second = prefs
            .set_worktree_preference(
                "project",
                "",
                "advisor.enabled",
                "false",
                Some(first.revision),
            )
            .await
            .expect("update current revision");
        assert_eq!(second.revision, first.revision + 1);
        assert_eq!(second.value, "false");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn stale_revision_conflict_reports_current_revision() {
        let prefs = WorktreePreferences::new(temp_pool().await);
        prefs
            .set_worktree_preference("project", "", "advisor.model", "model-a", None)
            .await
            .expect("create preference");
        let error = prefs
            .set_worktree_preference("project", "", "advisor.model", "model-b", Some(0))
            .await
            .expect_err("stale revision must not overwrite");
        assert!(
            matches!(error, StorageError::Conflict(message) if message.contains("current revision Some(1)"))
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn create_without_expected_revision_refuses_existing_row() {
        let prefs = WorktreePreferences::new(temp_pool().await);
        prefs
            .set_worktree_preference("project", "", "advisor.model", "model-a", None)
            .await
            .expect("create preference");
        let error = prefs
            .set_worktree_preference("project", "", "advisor.model", "model-b", None)
            .await
            .expect_err("create-only write must not overwrite");
        assert!(
            matches!(error, StorageError::Conflict(message) if message.contains("current revision Some(1)"))
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn zero_revision_means_expect_absent() {
        let prefs = WorktreePreferences::new(temp_pool().await);
        let created = prefs
            .set_worktree_preference("project", "", "advisor.enabled", "true", Some(0))
            .await
            .expect("zero is an alias for expect absent");
        assert_eq!(created.revision, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn delete_removes_the_row_and_is_false_when_absent() {
        let prefs = WorktreePreferences::new(temp_pool().await);
        prefs
            .set_worktree_preference("project", "", "advisor.enabled", "true", None)
            .await
            .expect("create preference");
        assert!(prefs
            .delete_worktree_preference("project", "", "advisor.enabled")
            .await
            .expect("delete preference"));
        assert!(!prefs
            .delete_worktree_preference("project", "", "advisor.enabled")
            .await
            .expect("delete absent preference"));
        assert!(prefs
            .get_worktree_preference("project", "", "advisor.enabled")
            .await
            .expect("read deleted preference")
            .is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_keys_and_overlong_values_are_refused() {
        let prefs = WorktreePreferences::new(temp_pool().await);
        assert!(validate_worktree_preference_key("advisor.enabled"));
        assert!(validate_worktree_preference_key("advisor.model"));
        assert!(!validate_worktree_preference_key("advisor.unknown"));
        let unknown = prefs
            .get_worktree_preference("project", "", "advisor.unknown")
            .await
            .expect_err("unknown key must be refused");
        assert!(matches!(unknown, StorageError::Conflict(_)));

        let long_value = "x".repeat(MAX_WORKTREE_PREFERENCE_VALUE_LEN + 1);
        let overlong = prefs
            .set_worktree_preference("project", "", "advisor.model", &long_value, None)
            .await
            .expect_err("overlong values must be refused");
        assert!(matches!(overlong, StorageError::Conflict(_)));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn migration_is_idempotent_at_current_layout_version() {
        let pool = temp_pool().await;
        let before: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("read migrated schema version");
        crate::session::schema::migrate(&pool)
            .await
            .expect("repeat migration");
        let after: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("read schema version after repeat");
        let table_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'worktree_preference'",
        )
        .fetch_one(&pool)
        .await
        .expect("confirm preference table exists once");
        assert_eq!(before, crate::storage::STORAGE_LAYOUT_VERSION as i64);
        assert_eq!(
            after, before,
            "a second migration leaves the version unchanged"
        );
        assert_eq!(table_count, 1);
    }
}
