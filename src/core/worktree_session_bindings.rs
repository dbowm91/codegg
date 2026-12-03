//! The session-store answer to "is anything still standing on this checkout".
//!
//! [`codegg_core::worktree_service::WorktreeService::cleanup`] refuses to
//! remove a managed checkout while a non-archived session is bound to its
//! workspace. The core worktree domain does not depend on the session store, so
//! the daemon supplies this adapter from the same pool the session store writes
//! — the shape `DurableWorktreeOwnerResolver` already uses to read the run
//! store.

use codegg_core::worktree_service::WorktreeSessionBindings;
use sqlx::SqlitePool;
use std::path::Path;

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
    async fn open_sessions(&self, checkout: &Path) -> Result<usize, String> {
        // The checkout's path is the identity. A managed worktree records the
        // workspace its launch started *from* while the session it creates is
        // bound to the checkout's own workspace, so comparing workspace ids
        // counts zero for every launch-created checkout.
        //
        // Two readings of "standing on this checkout", both conservative: the
        // session's own directory, and a workspace the catalog roots there. A
        // checkout that matches neither is one nothing is standing on.
        //
        // `time_archived` is when the operator retired the session and
        // `time_deleted` when it was removed; either one means nothing is
        // standing on the checkout any more. The delegated-reuse rule in
        // `scheduler/executors.rs` asks the same question, and a soft-deleted
        // session is no more a standing writer than an archived one.
        let path = checkout.to_string_lossy().into_owned();
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM session \
             WHERE time_archived IS NULL AND time_deleted IS NULL \
               AND (directory = ? \
                    OR workspace_id IN (SELECT id FROM workspace WHERE canonical_root = ?))",
        )
        .bind(path.as_str())
        .bind(path.as_str())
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
        directory: &str,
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
             VALUES (?, 'project-1', ?, ?, ?, ?, '1', 1, 1, ?, ?)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(id)
        .bind(directory)
        .bind(id)
        .bind(archived.then_some(2_i64))
        .bind(deleted.then_some(3_i64))
        .execute(pool)
        .await
        .expect("insert a session row");
    }

    /// The path is the identity: the open sessions that name this checkout, and
    /// only those, are counted. Archived and deleted ones have left.
    #[tokio::test(flavor = "current_thread")]
    async fn only_open_sessions_at_the_checkout_are_counted() {
        let pool = isolated_pool().await;
        let bindings = SqliteWorktreeSessionBindings::new(pool.clone());

        add_session(&pool, "open-1", "ws-a", "/checkouts/a", false, false).await;
        add_session(&pool, "open-2", "ws-a", "/checkouts/a", false, false).await;
        add_session(&pool, "archived", "ws-a", "/checkouts/a", true, false).await;
        add_session(&pool, "deleted", "ws-a", "/checkouts/a", false, true).await;
        add_session(&pool, "elsewhere", "ws-b", "/checkouts/b", false, false).await;

        assert_eq!(
            bindings
                .open_sessions(Path::new("/checkouts/a"))
                .await
                .expect("read the count"),
            2,
            "only the two open sessions at this checkout stand on it"
        );
    }

    /// A session whose directory is spelled differently is still on the checkout
    /// when its workspace is rooted there — the fact the launch records when it
    /// registers the checkout, and the reason the count cannot rely on the
    /// session's own directory alone.
    #[tokio::test(flavor = "current_thread")]
    async fn a_session_bound_to_a_workspace_rooted_at_the_checkout_is_counted() {
        let pool = isolated_pool().await;
        let bindings = SqliteWorktreeSessionBindings::new(pool.clone());
        sqlx::query(
            "INSERT INTO workspace (id, target_kind, host_ref, canonical_root, display_name, \
             time_created, time_last_opened) \
             VALUES ('ws-rooted', 'local', '', '/checkouts/a', 'wt-a', 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("insert the checkout workspace");
        add_session(
            &pool,
            "bound",
            "ws-rooted",
            "/private/checkouts/a",
            false,
            false,
        )
        .await;

        assert_eq!(
            bindings
                .open_sessions(Path::new("/checkouts/a"))
                .await
                .expect("read the count"),
            1,
            "a workspace rooted at the checkout is the checkout"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_checkout_with_no_sessions_reads_as_zero_not_as_a_failure() {
        let pool = isolated_pool().await;
        let bindings = SqliteWorktreeSessionBindings::new(pool.clone());
        add_session(&pool, "archived", "occupied", "/checkouts/a", true, false).await;

        assert_eq!(
            bindings
                .open_sessions(Path::new("/checkouts/free"))
                .await
                .expect("read the count"),
            0,
            "an archived session leaves the checkout free"
        );
    }
}
