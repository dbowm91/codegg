//! Resolve the catalog project's primary checkout for the project-agent authority.
//!
//! The checkout is read from the project's durable workspace binding, not
//! supplied by a document caller. A managed worktree has a non-null
//! worktree_id and is deliberately not a primary-checkout candidate.

use std::path::PathBuf;

/// Resolve the first durably bound primary checkout for a project.
///
/// Project-agent documents must be rooted in the catalog's own primary
/// checkout, which can differ from the session workspace. Reading the binding
/// here keeps callers from choosing an arbitrary checkout path.
pub async fn resolve_project_primary_checkout(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> Result<Option<PathBuf>, String> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT workspace.canonical_root FROM workspace_project_binding AS binding \
         JOIN workspace ON workspace.id = binding.workspace_id \
         WHERE binding.project_id = ? AND binding.worktree_id IS NULL \
         ORDER BY binding.time_created, binding.workspace_id LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| format!("identity storage database error: {error}"))?;
    Ok(row.map(|(root,)| PathBuf::from(root)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::WorkspaceId;
    use crate::project_storage::{ProjectStorage, WorkspaceBindingRecord};
    use crate::session::schema;
    use crate::workspace::{WorkspaceRecord, WorkspaceTarget};
    use chrono::Utc;
    use sqlx::{sqlite::SqlitePoolOptions, SqlitePool};
    use std::path::Path;
    use tempfile::tempdir;

    async fn pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        schema::migrate(&pool).await.unwrap();
        pool
    }

    async fn bind_workspace(
        pool: &SqlitePool,
        root: &Path,
        name: &str,
        remote: &str,
    ) -> WorkspaceBindingRecord {
        let now = Utc::now();
        let workspace = WorkspaceRecord {
            id: WorkspaceId::new(),
            target: WorkspaceTarget::Local,
            canonical_root: root.to_path_buf(),
            display_name: name.to_owned(),
            created_at: now,
            last_opened_at: now,
            archived_at: None,
        };
        let evidence = crate::repository_lineage::classify_remote_urls([remote]);
        ProjectStorage::new(pool.clone())
            .reconcile_workspace(&workspace, &evidence, "project-agent-root-test")
            .await
            .unwrap()
            .binding
    }

    #[tokio::test(flavor = "current_thread")]
    async fn primary_checkout_resolution_excludes_managed_and_unknown_projects() {
        let pool = pool().await;
        let primary = tempdir().unwrap();
        let primary_binding = bind_workspace(
            &pool,
            primary.path(),
            "Primary",
            "https://example.test/primary",
        )
        .await;
        let resolved = resolve_project_primary_checkout(&pool, primary_binding.project_id.as_str())
            .await
            .unwrap();
        assert_eq!(resolved.as_deref(), Some(primary.path()));

        let managed = tempdir().unwrap();
        let managed_binding = bind_workspace(
            &pool,
            managed.path(),
            "Managed worktree",
            "https://example.test/managed",
        )
        .await;
        sqlx::query("UPDATE workspace_project_binding SET worktree_id = ? WHERE workspace_id = ?")
            .bind("managed-worktree")
            .bind(managed_binding.workspace_id.as_str())
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            resolve_project_primary_checkout(&pool, managed_binding.project_id.as_str())
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            resolve_project_primary_checkout(&pool, "unknown-project")
                .await
                .unwrap(),
            None
        );
    }
}
