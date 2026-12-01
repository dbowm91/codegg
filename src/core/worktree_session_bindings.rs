//! The session-store answer to "is anything still standing on this checkout".
//!
//! [`codegg_core::worktree_service::WorktreeService::cleanup`] refuses to
//! remove a managed checkout while a non-archived session is bound to its
//! workspace. The core worktree domain does not depend on the session store, so
//! the daemon supplies this adapter from the same pool the session store writes
//! — the shape `DurableWorktreeOwnerResolver` already uses to read the run
//! store.

use codegg_core::identity::WorkspaceId;
use codegg_core::worktree_service::WorktreeSessionBindings;
use sqlx::SqlitePool;

/// Counts the sessions still standing on a workspace.
pub struct SqliteWorktreeSessionBindings {
    pool: SqlitePool,
}

impl SqliteWorktreeSessionBindings {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait::async_trait]
impl WorktreeSessionBindings for SqliteWorktreeSessionBindings {
    async fn open_sessions(&self, workspace_id: &WorkspaceId) -> Result<usize, String> {
        // `time_archived` is when the operator retired the session and
        // `time_deleted` when it was removed; either one means nothing is
        // standing on the checkout any more. The delegated-reuse rule in
        // `scheduler/executors.rs` asks the same question, and a soft-deleted
        // session is no more a standing writer than an archived one.
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM session \
             WHERE workspace_id = ? AND time_archived IS NULL AND time_deleted IS NULL",
        )
        .bind(workspace_id.as_str())
        .fetch_one(&self.pool)
        .await
        .map_err(|error| error.to_string())?;
        Ok(count.max(0) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;
    use std::time::Duration;

    /// A migrated pool. Foreign keys stay off: these tests write `session`
    /// rows on a synthetic project id to exercise the count predicate, not the
    /// project relation.
    async fn isolated_pool() -> SqlitePool {
        let name = format!("worktree_bindings_{}", uuid::Uuid::new_v4().simple());
        let options =
            SqliteConnectOptions::from_str(&format!("file:{name}?mode=memory&cache=shared"))
                .expect("valid sqlite options")
                .create_if_missing(true)
                .busy_timeout(Duration::from_secs(10));
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect in-memory sqlite");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrations run inside the helper");
        pool
    }

    async fn add_session(
        pool: &SqlitePool,
        id: &str,
        workspace_id: &str,
        archived: bool,
        deleted: bool,
    ) {
        // The sessions need a project to belong to; one row serves every case.
        sqlx::query(
            "INSERT OR IGNORE INTO project (id, worktree, time_created, time_updated, \
             sandboxes) VALUES ('project-1', '/tmp/project', 1, 1, '[]')",
        )
        .execute(pool)
        .await
        .expect("insert the project the sessions belong to");
        sqlx::query(
            "INSERT INTO session (id, project_id, workspace_id, slug, directory, title, \
             version, time_created, time_updated, time_archived, time_deleted) \
             VALUES (?, 'project-1', ?, ?, '/tmp/checkout', ?, '1', 1, 1, ?, ?)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(id)
        .bind(id)
        .bind(archived.then_some(2_i64))
        .bind(deleted.then_some(3_i64))
        .execute(pool)
        .await
        .expect("insert a session row");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn only_open_sessions_on_the_same_workspace_are_counted() {
        let pool = isolated_pool().await;
        let bindings = SqliteWorktreeSessionBindings::new(pool.clone());
        let workspace = WorkspaceId::new();

        add_session(&pool, "open-1", workspace.as_str(), false, false).await;
        add_session(&pool, "open-2", workspace.as_str(), false, false).await;
        add_session(&pool, "archived", workspace.as_str(), true, false).await;
        add_session(&pool, "deleted", workspace.as_str(), false, true).await;
        add_session(&pool, "elsewhere", "another-workspace", false, false).await;

        assert_eq!(
            bindings
                .open_sessions(&workspace)
                .await
                .expect("read the count"),
            2,
            "only the two open sessions on this workspace stand on it"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_workspace_with_no_sessions_reads_as_zero_not_as_a_failure() {
        let pool = isolated_pool().await;
        let bindings = SqliteWorktreeSessionBindings::new(pool.clone());
        add_session(&pool, "archived", "occupied", true, false).await;

        assert_eq!(
            bindings
                .open_sessions(&WorkspaceId::new())
                .await
                .expect("read the count"),
            0,
            "an archived session leaves the workspace free"
        );
    }
}
