//! Durable per-directory agent trust and allow-only repository inheritance.

use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::SqlitePool;

use crate::error::StorageError;

/// The durable answer for one canonical launch directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTrustState {
    Unanswered,
    Allowed,
    Denied,
}

impl AgentTrustState {
    /// Return the stored representation of this trust state.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unanswered => "unanswered",
            Self::Allowed => "allowed",
            Self::Denied => "denied",
        }
    }

    /// Parse a stored trust state, rejecting values outside the durable set.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "unanswered" => Ok(Self::Unanswered),
            "allowed" => Ok(Self::Allowed),
            "denied" => Ok(Self::Denied),
            other => Err(format!("unknown agent trust state {other:?}")),
        }
    }
}

/// The result of resolving trust for a launch directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTrustResolution {
    /// An explicit decision stored for this exact directory.
    Exact(AgentTrustState),
    /// A different checkout in this repository family was explicitly allowed.
    InheritedFromAllowedRepository,
    /// No exact decision or allowed repository-family decision exists.
    Unanswered,
}

/// Read and write durable agent trust grants without requiring a session.
#[derive(Clone)]
pub struct ProjectAgentTrustStore {
    pool: SqlitePool,
}

impl ProjectAgentTrustStore {
    /// Bind the store to a migrated daemon pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Upsert the decision for one canonical directory.
    ///
    /// Human decisions receive the current Unix-second timestamp; unanswered
    /// rows keep decided_at null.
    pub async fn record(
        &self,
        canonical_root: &str,
        git_common_dir: Option<&str>,
        state: AgentTrustState,
    ) -> Result<(), StorageError> {
        let now = now_seconds();
        let decided_at = match state {
            AgentTrustState::Unanswered => None,
            AgentTrustState::Allowed | AgentTrustState::Denied => Some(now),
        };
        sqlx::query("INSERT INTO project_agent_trust (canonical_root, state, git_common_dir, decided_at, updated_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(canonical_root) DO UPDATE SET state = excluded.state, git_common_dir = excluded.git_common_dir, decided_at = excluded.decided_at, updated_at = excluded.updated_at")
            .bind(canonical_root)
            .bind(state.as_str())
            .bind(git_common_dir)
            .bind(decided_at)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(database_error)?;
        Ok(())
    }

    /// Read the exact directory's state, if a row exists.
    pub async fn state_for(
        &self,
        canonical_root: &str,
    ) -> Result<Option<AgentTrustState>, StorageError> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT state FROM project_agent_trust WHERE canonical_root = ?")
                .bind(canonical_root)
                .fetch_optional(&self.pool)
                .await
                .map_err(database_error)?;
        value
            .map(|value| {
                AgentTrustState::parse(&value).map_err(|error| {
                    StorageError::Database(format!("invalid stored agent trust state: {error}"))
                })
            })
            .transpose()
    }

    /// Resolve exact trust first, then allow-only inheritance by Git common dir.
    pub async fn resolve(
        &self,
        canonical_root: &str,
        git_common_dir: Option<&str>,
    ) -> Result<AgentTrustResolution, StorageError> {
        if let Some(state) = self.state_for(canonical_root).await? {
            return Ok(AgentTrustResolution::Exact(state));
        }

        if let Some(git_common_dir) = git_common_dir {
            let allowed_rows: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM project_agent_trust WHERE git_common_dir = ? AND canonical_root <> ? AND state = 'allowed'",
            )
            .bind(git_common_dir)
            .bind(canonical_root)
            .fetch_one(&self.pool)
            .await
            .map_err(database_error)?;
            if allowed_rows > 0 {
                return Ok(AgentTrustResolution::InheritedFromAllowedRepository);
            }
        }

        Ok(AgentTrustResolution::Unanswered)
    }
}

fn database_error(error: sqlx::Error) -> StorageError {
    StorageError::Database(error.to_string())
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sqlx::SqlitePool;
    use std::str::FromStr;
    use std::time::Duration;

    fn options(url: &str) -> SqliteConnectOptions {
        SqliteConnectOptions::from_str(url)
            .expect("valid sqlite options")
            .create_if_missing(true)
            .busy_timeout(Duration::from_secs(10))
            .foreign_keys(true)
    }

    async fn isolated_pool() -> SqlitePool {
        let name = format!("agent_trust_{}", uuid::Uuid::new_v4().simple());
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options(&format!("file:{name}?mode=memory&cache=shared")))
            .await
            .expect("connect in-memory sqlite");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrations run inside the helper");
        pool
    }

    async fn wait_until_after_unix_second(second: i64) {
        tokio::time::timeout(Duration::from_secs(3), async {
            while now_seconds() <= second {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("Unix-second clock advances");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn migrate_creates_project_agent_trust_table() {
        let pool = isolated_pool().await;
        let table_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'project_agent_trust'",
        )
        .fetch_one(&pool)
        .await
        .expect("query migrated trust table");
        assert_eq!(table_count, 1, "v102 creates the trust table");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn recording_round_trips_each_state_and_decision_timestamp() {
        let pool = isolated_pool().await;
        let store = ProjectAgentTrustStore::new(pool.clone());
        for (index, state) in [
            AgentTrustState::Unanswered,
            AgentTrustState::Allowed,
            AgentTrustState::Denied,
        ]
        .into_iter()
        .enumerate()
        {
            let root = format!("/directory-{index}");
            store
                .record(&root, Some("/git/common"), state)
                .await
                .expect("record state");
            assert_eq!(
                store.state_for(&root).await.expect("read state"),
                Some(state),
                "state round-trips for {root}"
            );
            let decided_at: Option<i64> = sqlx::query_scalar(
                "SELECT decided_at FROM project_agent_trust WHERE canonical_root = ?",
            )
            .bind(&root)
            .fetch_one(&pool)
            .await
            .expect("read decision timestamp");
            assert_eq!(
                decided_at.is_some(),
                state != AgentTrustState::Unanswered,
                "only a human decision has a timestamp"
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn upsert_overwrites_state_and_moves_decided_at() {
        let pool = isolated_pool().await;
        let store = ProjectAgentTrustStore::new(pool.clone());
        store
            .record("/checkout", Some("/git/first"), AgentTrustState::Allowed)
            .await
            .expect("record initial allow");
        let first_decided_at: i64 = sqlx::query_scalar(
            "SELECT decided_at FROM project_agent_trust WHERE canonical_root = '/checkout'",
        )
        .fetch_one(&pool)
        .await
        .expect("read initial decision timestamp");
        wait_until_after_unix_second(first_decided_at).await;

        store
            .record("/checkout", Some("/git/second"), AgentTrustState::Denied)
            .await
            .expect("overwrite with denial");
        let second_decided_at: i64 = sqlx::query_scalar(
            "SELECT decided_at FROM project_agent_trust WHERE canonical_root = '/checkout'",
        )
        .fetch_one(&pool)
        .await
        .expect("read updated decision timestamp");
        assert_ne!(second_decided_at, first_decided_at);
        assert_eq!(
            store
                .state_for("/checkout")
                .await
                .expect("read overwritten state"),
            Some(AgentTrustState::Denied)
        );
        let common_dir: Option<String> = sqlx::query_scalar(
            "SELECT git_common_dir FROM project_agent_trust WHERE canonical_root = '/checkout'",
        )
        .fetch_one(&pool)
        .await
        .expect("read updated common dir");
        assert_eq!(common_dir.as_deref(), Some("/git/second"));

        store
            .record("/checkout", None, AgentTrustState::Unanswered)
            .await
            .expect("overwrite with unanswered");
        let unanswered_decided_at: Option<i64> = sqlx::query_scalar(
            "SELECT decided_at FROM project_agent_trust WHERE canonical_root = '/checkout'",
        )
        .fetch_one(&pool)
        .await
        .expect("read unanswered timestamp");
        assert_eq!(unanswered_decided_at, None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn explicitly_denied_worktree_wins_over_allowed_checkout() {
        let store = ProjectAgentTrustStore::new(isolated_pool().await);
        store
            .record("/repo/main", Some("/git/common"), AgentTrustState::Allowed)
            .await
            .expect("allow primary checkout");
        store
            .record(
                "/repo/worktree",
                Some("/git/common"),
                AgentTrustState::Denied,
            )
            .await
            .expect("deny this worktree");
        assert_eq!(
            store
                .resolve("/repo/worktree", Some("/git/common"))
                .await
                .expect("resolve denied worktree"),
            AgentTrustResolution::Exact(AgentTrustState::Denied)
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn new_worktree_inherits_allowed_state_only_through_common_dir() {
        let store = ProjectAgentTrustStore::new(isolated_pool().await);
        store
            .record("/repo/main", Some("/git/common"), AgentTrustState::Allowed)
            .await
            .expect("allow primary checkout");
        assert_eq!(
            store
                .resolve("/other/worktree", Some("/git/common"))
                .await
                .expect("resolve worktree in repository family"),
            AgentTrustResolution::InheritedFromAllowedRepository
        );
        assert_eq!(
            store
                .resolve("/repo/sibling", Some("/git/other"))
                .await
                .expect("resolve directory outside repository family"),
            AgentTrustResolution::Unanswered
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn denied_state_is_never_inherited() {
        let store = ProjectAgentTrustStore::new(isolated_pool().await);
        store
            .record(
                "/repo/blocked",
                Some("/git/common"),
                AgentTrustState::Denied,
            )
            .await
            .expect("deny source directory");
        assert_eq!(
            store
                .resolve("/repo/new-worktree", Some("/git/common"))
                .await
                .expect("resolve another checkout"),
            AgentTrustResolution::Unanswered
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn exact_unanswered_row_wins_over_allowed_family() {
        let store = ProjectAgentTrustStore::new(isolated_pool().await);
        store
            .record("/repo/main", Some("/git/common"), AgentTrustState::Allowed)
            .await
            .expect("allow primary checkout");
        store
            .record(
                "/repo/new-worktree",
                Some("/git/common"),
                AgentTrustState::Unanswered,
            )
            .await
            .expect("record unanswered exact row");
        assert_eq!(
            store
                .resolve("/repo/new-worktree", Some("/git/common"))
                .await
                .expect("resolve exact unanswered row"),
            AgentTrustResolution::Exact(AgentTrustState::Unanswered)
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_directory_resolves_to_unanswered() {
        let store = ProjectAgentTrustStore::new(isolated_pool().await);
        assert_eq!(
            store
                .resolve("/never-seen", None)
                .await
                .expect("resolve unknown directory"),
            AgentTrustResolution::Unanswered
        );
        assert_eq!(
            store
                .state_for("/never-seen")
                .await
                .expect("read unknown directory"),
            None
        );
    }

    #[test]
    fn parse_rejects_unknown_state() {
        assert!(AgentTrustState::parse("trusted").is_err());
    }
}
