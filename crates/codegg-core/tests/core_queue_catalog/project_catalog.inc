//! Integration tests for the project catalog service.

use chrono::Utc;
use codegg_core::identity::{NodeId, ProjectId};
use codegg_core::project_catalog::{
    CatalogError, HealthStatus, Locator, ProjectCatalog, RegisterLocalProject,
};
use codegg_core::project_storage::ProjectStorage;
use codegg_core::session::schema;
use codegg_core::workspace::{WorkspaceId, WorkspaceRecord};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;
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

async fn concurrent_pool() -> (SqlitePool, tempfile::TempDir) {
    let directory = tempdir().unwrap();
    let path = directory.path().join("catalog.db");
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(true);
    let setup = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    schema::migrate(&setup).await.unwrap();
    setup.close().await;
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .unwrap();
    (pool, directory)
}

fn workspace(root: &std::path::Path, name: &str) -> WorkspaceRecord {
    let now = Utc::now();
    WorkspaceRecord {
        id: WorkspaceId::new(),
        target: codegg_core::workspace::WorkspaceTarget::Local,
        canonical_root: root.to_path_buf(),
        display_name: name.to_string(),
        created_at: now,
        last_opened_at: now,
        archived_at: None,
    }
}

async fn register_workspace(storage: &ProjectStorage, ws: &WorkspaceRecord) {
    let evidence =
        codegg_core::repository_lineage::classify_remote_urls(["https://example.test/repo"]);
    storage
        .reconcile_workspace(ws, &evidence, "test")
        .await
        .unwrap();
}

async fn insert_bound_sessions(
    pool: &SqlitePool,
    project_id: &ProjectId,
    workspace_id: &WorkspaceId,
    count: usize,
) -> Vec<String> {
    let now = Utc::now().timestamp_millis();
    let legacy_project_id = format!("legacy-{}", uuid::Uuid::new_v4());
    sqlx::query("INSERT INTO project (id, worktree, name, time_created, time_updated, sandboxes) VALUES (?, '', 'legacy', ?, ?, '[]')")
        .bind(&legacy_project_id)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .unwrap();

    let mut ids = Vec::new();
    for index in 0..count {
        let session_id = format!("session-{}", uuid::Uuid::new_v4());
        sqlx::query("INSERT INTO session (id, project_id, workspace_id, slug, directory, title, version, time_created, time_updated) VALUES (?, ?, ?, ?, '', ?, 'test', ?, ?)")
            .bind(&session_id)
            .bind(&legacy_project_id)
            .bind(workspace_id.as_str())
            .bind(format!("slug-{index}"))
            .bind(format!("Session {index}"))
            .bind(now)
            .bind(now)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO session_project_binding (session_id, project_id, workspace_id, status, source, revision, time_created, time_updated) VALUES (?, ?, ?, 'resolved', 'test', 1, ?, ?)")
            .bind(&session_id)
            .bind(project_id.as_str())
            .bind(workspace_id.as_str())
            .bind(now)
            .bind(now)
            .execute(pool)
            .await
            .unwrap();
        ids.push(session_id);
    }
    ids
}

async fn insert_workspace_row(pool: &SqlitePool, ws: &WorkspaceRecord) {
    sqlx::query("INSERT INTO workspace (id, canonical_root, display_name, time_created, time_last_opened, time_archived) VALUES (?, ?, ?, ?, ?, NULL)")
        .bind(ws.id.as_str())
        .bind(ws.canonical_root.to_string_lossy().to_string())
        .bind(&ws.display_name)
        .bind(ws.created_at.timestamp_millis())
        .bind(ws.last_opened_at.timestamp_millis())
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn project_update_renames_rebinds_and_preserves_session_identity() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());
    let old_root = tempdir().unwrap();
    let new_root = tempdir().unwrap();
    let old_ws = workspace(old_root.path(), "old-root");
    let new_ws = workspace(new_root.path(), "new-root");
    insert_workspace_row(&p, &old_ws).await;
    insert_workspace_row(&p, &new_ws).await;
    let project = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "Before".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &old_ws.id,
            "test",
        )
        .await
        .unwrap();
    let sessions = insert_bound_sessions(&p, &project.project_id, &old_ws.id, 2).await;

    let result = catalog
        .update_project(
            &project.project_id,
            "After",
            &new_ws.id,
            project.updated_at.timestamp_millis(),
            "test-update",
        )
        .await
        .unwrap();
    assert_eq!(result.project.display_name, "After");
    assert_eq!(result.rebound_session_ids.len(), 2);
    assert_eq!(
        catalog
            .list_workspaces_for_project(&project.project_id)
            .await
            .unwrap()
            .iter()
            .map(|workspace| workspace.workspace_id.clone())
            .collect::<Vec<_>>(),
        vec![new_ws.id.clone()]
    );
    for session_id in sessions {
        let binding: (String, String) = sqlx::query_as(
            "SELECT project_id, workspace_id FROM session_project_binding WHERE session_id = ?",
        )
        .bind(&session_id)
        .fetch_one(&p)
        .await
        .unwrap();
        assert_eq!(binding.0, project.project_id.to_string());
        assert_eq!(binding.1, new_ws.id.to_string());
        let session_workspace: String =
            sqlx::query_scalar("SELECT workspace_id FROM session WHERE id = ?")
                .bind(&session_id)
                .fetch_one(&p)
                .await
                .unwrap();
        assert_eq!(session_workspace, new_ws.id.to_string());
    }
    assert!(matches!(
        catalog
            .update_project(
                &project.project_id,
                "Lost update",
                &old_ws.id,
                project.updated_at.timestamp_millis(),
                "test-update",
            )
            .await,
        Err(CatalogError::Conflict(_))
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn project_update_refuses_a_workspace_owned_by_another_project() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());
    let first_root = tempdir().unwrap();
    let second_root = tempdir().unwrap();
    let first_ws = workspace(first_root.path(), "first-root");
    let second_ws = workspace(second_root.path(), "second-root");
    insert_workspace_row(&p, &first_ws).await;
    insert_workspace_row(&p, &second_ws).await;
    let first = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "First".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &first_ws.id,
            "test",
        )
        .await
        .unwrap();
    let second = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "Second Owner".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &second_ws.id,
            "test",
        )
        .await
        .unwrap();

    let error = catalog
        .update_project(
            &first.project_id,
            "First Renamed",
            &second_ws.id,
            first.updated_at.timestamp_millis(),
            "test-update",
        )
        .await
        .unwrap_err();
    assert!(matches!(error, CatalogError::Conflict(_)));
    assert!(error.to_string().contains(&second.display_name));
    assert_eq!(
        catalog
            .get_project(&first.project_id)
            .await
            .unwrap()
            .display_name,
        "First"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn concurrent_project_updates_use_revision_compare_and_swap() {
    let (p, _database_dir) = concurrent_pool().await;
    let catalog = ProjectCatalog::new(p.clone());
    let original_root = tempdir().unwrap();
    let first_root = tempdir().unwrap();
    let second_root = tempdir().unwrap();
    let original_ws = workspace(original_root.path(), "original-root");
    let first_ws = workspace(first_root.path(), "first-root");
    let second_ws = workspace(second_root.path(), "second-root");
    insert_workspace_row(&p, &original_ws).await;
    insert_workspace_row(&p, &first_ws).await;
    insert_workspace_row(&p, &second_ws).await;
    let project = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "Concurrent".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &original_ws.id,
            "test",
        )
        .await
        .unwrap();
    let expected_revision = project.updated_at.timestamp_millis();
    let first_update = catalog.update_project(
        &project.project_id,
        "First winner",
        &first_ws.id,
        expected_revision,
        "test-update",
    );
    let second_update = catalog.update_project(
        &project.project_id,
        "Second winner",
        &second_ws.id,
        expected_revision,
        "test-update",
    );
    let (first, second) = tokio::join!(first_update, second_update);
    assert_ne!(first.is_ok(), second.is_ok());
    let loser = if let Err(error) = first {
        error
    } else {
        second.unwrap_err()
    };
    assert!(matches!(loser, CatalogError::Conflict(_)), "got {loser:?}");
    let current = catalog.get_project(&project.project_id).await.unwrap();
    assert!(matches!(
        current.display_name.as_str(),
        "First winner" | "Second winner"
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn injected_project_update_failure_rolls_back_name_and_bindings() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());
    let original_root = tempdir().unwrap();
    let new_root = tempdir().unwrap();
    let original_ws = workspace(original_root.path(), "original-root");
    let new_ws = workspace(new_root.path(), "new-root");
    insert_workspace_row(&p, &original_ws).await;
    insert_workspace_row(&p, &new_ws).await;
    let project = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "Before failure".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &original_ws.id,
            "test",
        )
        .await
        .unwrap();
    sqlx::query(&format!(
        "CREATE TRIGGER fail_project_rebind BEFORE INSERT ON workspace_project_binding WHEN new.project_id = '{}' BEGIN SELECT RAISE(ABORT, 'injected project rebind failure'); END",
        project.project_id.as_str()
    ))
        .execute(&p)
        .await
        .unwrap();

    assert!(catalog
        .update_project(
            &project.project_id,
            "Must roll back",
            &new_ws.id,
            project.updated_at.timestamp_millis(),
            "test-update",
        )
        .await
        .is_err());
    assert_eq!(
        catalog
            .get_project(&project.project_id)
            .await
            .unwrap()
            .display_name,
        "Before failure"
    );
    let bound = catalog
        .list_workspaces_for_project(&project.project_id)
        .await
        .unwrap();
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].workspace_id, original_ws.id);
}

#[tokio::test(flavor = "current_thread")]
async fn migration_v28_is_additive_and_idempotent() {
    let p = pool().await;
    // Running migrate again should succeed (idempotent)
    schema::migrate(&p).await.unwrap();

    // Verify new tables exist
    let table_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('project_locator', 'project_health', 'legacy_catalog_association_marker')",
    )
    .fetch_one(&p)
    .await
    .unwrap();
    assert_eq!(table_count, 3, "all three new tables should exist");

    // Verify new columns exist on logical_project
    let col_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('logical_project') WHERE name IN ('archived_at', 'description', 'tags', 'registration_source', 'time_last_opened')",
    )
    .fetch_one(&p)
    .await
    .unwrap();
    assert_eq!(col_count, 5, "all five new columns should exist");
}

#[tokio::test(flavor = "current_thread")]
async fn register_local_project_with_registered_workspace() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "My Project");
    // Insert the workspace directly without binding it to a project so
    // the catalog can register a project for it.
    sqlx::query("INSERT INTO workspace (id, canonical_root, display_name, time_created, time_last_opened, time_archived) VALUES (?, ?, ?, ?, ?, NULL)")
        .bind(ws.id.as_str())
        .bind(ws.canonical_root.to_string_lossy().to_string())
        .bind(&ws.display_name)
        .bind(ws.created_at.timestamp_millis())
        .bind(ws.last_opened_at.timestamp_millis())
        .execute(&p).await.unwrap();

    let input = RegisterLocalProject {
        display_name: "My Project".to_string(),
        description: Some("A test project".to_string()),
        tags: vec!["rust".to_string()],
        primary_repository_id: None,
    };

    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    assert_eq!(record.display_name, "My Project");
    assert_eq!(record.description, Some("A test project".to_string()));
    assert_eq!(record.tags, vec!["rust".to_string()]);
    assert_eq!(record.registration_source, "test");
    assert!(record.archived_at.is_none());

    // Verify workspace binding exists
    let bindings = catalog
        .list_workspaces_for_project(&record.project_id)
        .await
        .unwrap();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].workspace_id, ws.id);
}

#[tokio::test(flavor = "current_thread")]
async fn register_local_project_with_unregistered_root_returns_invalid_value() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());

    let ws_id = WorkspaceId::new();
    let input = RegisterLocalProject {
        display_name: "Test".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };

    let result = catalog.register_local_project(input, &ws_id, "test").await;
    assert!(result.is_err());
    assert!(matches!(result, Err(CatalogError::InvalidValue(_))));
}

#[tokio::test(flavor = "current_thread")]
async fn distinct_workspaces_get_distinct_projects_even_with_shared_lineage() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root1 = tempdir().unwrap();
    let root2 = tempdir().unwrap();
    let ws1 = workspace(root1.path(), "First");
    let ws2 = workspace(root2.path(), "Second");

    // Repository lineage is metadata; directory bindings define project identity.
    let evidence =
        codegg_core::repository_lineage::classify_remote_urls(["https://example.test/repo"]);
    storage
        .reconcile_workspace(&ws1, &evidence, "test")
        .await
        .unwrap();
    storage
        .reconcile_workspace(&ws2, &evidence, "test")
        .await
        .unwrap();

    // Register both via catalog
    let input1 = RegisterLocalProject {
        display_name: "First".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let input2 = RegisterLocalProject {
        display_name: "Second".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };

    let r1 = catalog
        .register_local_project(input1, &ws1.id, "test")
        .await
        .unwrap();
    let r2 = catalog
        .register_local_project(input2, &ws2.id, "test")
        .await
        .unwrap();

    assert_ne!(r1.project_id, r2.project_id);
    assert_eq!(
        catalog
            .list_workspaces_for_project(&r1.project_id)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        catalog
            .list_workspaces_for_project(&r2.project_id)
            .await
            .unwrap()
            .len(),
        1
    );

    // Reopening either root resolves its original project.
    let reopened = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "ignored on reopen".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &ws1.id,
            "test-reopen",
        )
        .await
        .unwrap();
    assert_eq!(r1.project_id, reopened.project_id);
}

#[tokio::test(flavor = "current_thread")]
async fn grandfathered_multi_root_project_is_readable_but_not_extended() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());
    let first_root = tempdir().unwrap();
    let second_root = tempdir().unwrap();
    let third_root = tempdir().unwrap();
    let first = workspace(first_root.path(), "First historical root");
    let second = workspace(second_root.path(), "Second historical root");
    let third = workspace(third_root.path(), "New root");
    for workspace in [&first, &second, &third] {
        insert_workspace_row(&p, workspace).await;
    }
    let project = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "Historical project".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &first.id,
            "test",
        )
        .await
        .unwrap();
    let now = Utc::now().timestamp_millis();
    sqlx::query(
        "INSERT INTO workspace_project_binding (workspace_id, project_id, repository_id, worktree_id, node_id, locator, status, source, revision, time_created, time_updated) VALUES (?, ?, NULL, NULL, NULL, ?, 'resolved', 'legacy', 1, ?, ?)",
    )
    .bind(second.id.as_str())
    .bind(project.project_id.as_str())
    .bind(second.canonical_root.to_string_lossy().as_ref())
    .bind(now)
    .bind(now)
    .execute(&p)
    .await
    .unwrap();

    assert_eq!(
        catalog
            .list_workspaces_for_project(&project.project_id)
            .await
            .unwrap()
            .len(),
        2
    );
    let new_project = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "New root".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &third.id,
            "test",
        )
        .await
        .unwrap();
    assert_ne!(new_project.project_id, project.project_id);
    assert_eq!(
        catalog
            .list_workspaces_for_project(&project.project_id)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test(flavor = "current_thread")]
async fn archive_preserves_related_rows() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "Archivable");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "Archivable".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    // Set health
    catalog
        .set_health(&record.project_id, HealthStatus::Available, "test")
        .await
        .unwrap();

    // Attach a locator
    let locator = Locator::Ssh {
        host: "example.com".to_string(),
        port: Some(22),
        user: None,
        path: "/repo".to_string(),
        label: None,
    };
    catalog
        .attach_locator(&record.project_id, locator, "test")
        .await
        .unwrap();

    // Archive
    let archived = catalog
        .archive_project(&record.project_id, "test")
        .await
        .unwrap();
    assert!(archived.archived_at.is_some());

    // Workspace binding still exists
    let bindings = catalog
        .list_workspaces_for_project(&record.project_id)
        .await
        .unwrap();
    assert_eq!(bindings.len(), 1);

    // Health record still exists
    let health = catalog.get_health(&record.project_id).await.unwrap();
    assert!(health.is_some());

    // Locator still exists
    let locators = catalog.list_locators(&record.project_id).await.unwrap();
    assert_eq!(locators.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn list_excludes_archived_by_default() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "ListTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "ListTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    // Active shows up
    let all_active = catalog.list_projects(false).await.unwrap();
    assert_eq!(all_active.len(), 1);

    // Archive it
    catalog
        .archive_project(&record.project_id, "test")
        .await
        .unwrap();

    // No longer shows with include_archived=false
    let active = catalog.list_projects(false).await.unwrap();
    assert!(active.is_empty());

    // Shows with include_archived=true
    let all = catalog.list_projects(true).await.unwrap();
    assert_eq!(all.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn restore_clears_archived_at() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "RestoreTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "RestoreTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    // Archive then restore
    catalog
        .archive_project(&record.project_id, "test")
        .await
        .unwrap();
    let restored = catalog
        .restore_project(&record.project_id, "test")
        .await
        .unwrap();
    assert!(restored.archived_at.is_none());
    assert_eq!(
        restored.lifecycle,
        codegg_core::project_storage::ProjectLifecycle::Active
    );
}

#[tokio::test(flavor = "current_thread")]
async fn delete_project_atomically_cascades_sessions_and_owned_bindings() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());
    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "DestroyTest");
    register_workspace(&storage, &ws).await;
    let record = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "DestroyTest".to_string(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &ws.id,
            "test",
        )
        .await
        .unwrap();
    let sessions = insert_bound_sessions(&p, &record.project_id, &ws.id, 2).await;
    sqlx::query("INSERT INTO project_membership (project_id, principal_id, role, state, revision, time_created, time_updated) VALUES (?, 'principal-test', 'owner', 'active', 1, 1, 1)")
        .bind(record.project_id.as_str())
        .execute(&p)
        .await
        .unwrap();

    assert!(catalog.delete_project(&record.project_id, 2).await.is_err());
    catalog
        .archive_project(&record.project_id, "test")
        .await
        .unwrap();
    assert!(catalog.delete_project(&record.project_id, 1).await.is_err());
    let before_confirm: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session WHERE id IN (?, ?)")
        .bind(&sessions[0])
        .bind(&sessions[1])
        .fetch_one(&p)
        .await
        .unwrap();
    assert_eq!(before_confirm, 2);
    let result = catalog.delete_project(&record.project_id, 2).await.unwrap();
    assert_eq!(result.deleted_session_count(), 2);
    let mut expected_session_ids = sessions.clone();
    expected_session_ids.sort();
    assert_eq!(result.deleted_session_ids, expected_session_ids);
    assert_eq!(
        catalog
            .get_project(&record.project_id)
            .await
            .unwrap_err()
            .to_string(),
        format!("catalog record not found: project {}", record.project_id)
    );
    let remaining_sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM session WHERE id IN (?, ?)")
            .bind(&sessions[0])
            .bind(&sessions[1])
            .fetch_one(&p)
            .await
            .unwrap();
    let remaining_session_bindings: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM session_project_binding WHERE project_id = ?")
            .bind(record.project_id.as_str())
            .fetch_one(&p)
            .await
            .unwrap();
    let remaining_workspace_bindings: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workspace_project_binding WHERE project_id = ?")
            .bind(record.project_id.as_str())
            .fetch_one(&p)
            .await
            .unwrap();
    let remaining_memberships: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM project_membership WHERE project_id = ?")
            .bind(record.project_id.as_str())
            .fetch_one(&p)
            .await
            .unwrap();
    let workspace_still_registered: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workspace WHERE id = ?")
            .bind(ws.id.as_str())
            .fetch_one(&p)
            .await
            .unwrap();
    assert_eq!(remaining_sessions, 0);
    assert_eq!(remaining_session_bindings, 0);
    assert_eq!(remaining_workspace_bindings, 0);
    assert_eq!(remaining_memberships, 0);
    assert_eq!(workspace_still_registered, 1);
}

#[tokio::test(flavor = "current_thread")]
async fn failed_project_delete_rolls_back_sessions_and_bindings() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());
    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "FailedDestroyTest");
    register_workspace(&storage, &ws).await;
    let record = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "FailedDestroyTest".to_string(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &ws.id,
            "test",
        )
        .await
        .unwrap();
    let sessions = insert_bound_sessions(&p, &record.project_id, &ws.id, 1).await;
    catalog
        .archive_project(&record.project_id, "test")
        .await
        .unwrap();
    sqlx::query("CREATE TRIGGER fail_logical_project_delete BEFORE DELETE ON logical_project BEGIN SELECT RAISE(ABORT, 'injected project delete failure'); END")
        .execute(&p)
        .await
        .unwrap();

    assert!(catalog.delete_project(&record.project_id, 1).await.is_err());
    assert!(catalog.get_project(&record.project_id).await.is_ok());
    let session_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session WHERE id = ?")
        .bind(&sessions[0])
        .fetch_one(&p)
        .await
        .unwrap();
    let session_binding_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM session_project_binding WHERE session_id = ?")
            .bind(&sessions[0])
            .fetch_one(&p)
            .await
            .unwrap();
    let workspace_binding_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workspace_project_binding WHERE project_id = ?")
            .bind(record.project_id.as_str())
            .fetch_one(&p)
            .await
            .unwrap();
    assert_eq!(session_count, 1);
    assert_eq!(session_binding_count, 1);
    assert_eq!(workspace_binding_count, 1);
}

#[tokio::test(flavor = "current_thread")]
async fn attach_ssh_locator_stores_placeholder() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "SSHTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "SSHTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    let locator = Locator::Ssh {
        host: "git.example.com".to_string(),
        port: Some(2222),
        user: Some("dev".to_string()),
        path: "/repos/my-project".to_string(),
        label: Some("production".to_string()),
    };
    let stored = catalog
        .attach_locator(&record.project_id, locator, "test")
        .await
        .unwrap();

    // Verify the stored record
    assert!(!stored.locator.is_local());
    assert!(stored.display_summary.starts_with("ssh:"));
    // No path leakage in summary
    assert!(!stored.display_summary.contains("/repos/my-project"));

    // Verify in list
    let locators = catalog.list_locators(&record.project_id).await.unwrap();
    assert_eq!(locators.len(), 1);
    assert!(!locators[0].locator.is_local());
}

#[tokio::test(flavor = "current_thread")]
async fn restart_hydration_returns_expected_counts() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "HydrationTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "HydrationTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    let report = catalog.restart_hydration().await.unwrap();
    assert_eq!(report.active_project_count, 1);
    assert_eq!(report.total_project_count, 1);
    assert_eq!(report.health_count, 0);
    assert_eq!(report.locator_count, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn mark_opened_updates_timestamp() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "MarkTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "MarkTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    assert!(record.time_last_opened_at.is_none());

    catalog.mark_opened(&record.project_id).await.unwrap();

    let refreshed = catalog.get_project(&record.project_id).await.unwrap();
    assert!(refreshed.time_last_opened_at.is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn count_by_lifecycle() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let counts = catalog.count_by_lifecycle().await.unwrap();
    assert_eq!(counts.total, 0);

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "CountTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "CountTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    let counts = catalog.count_by_lifecycle().await.unwrap();
    assert_eq!(counts.active, 1);
    assert_eq!(counts.archived, 0);
    assert_eq!(counts.total, 1);

    catalog
        .archive_project(&record.project_id, "test")
        .await
        .unwrap();

    let counts = catalog.count_by_lifecycle().await.unwrap();
    assert_eq!(counts.active, 0);
    assert_eq!(counts.archived, 1);
    assert_eq!(counts.total, 1);
}

#[tokio::test(flavor = "current_thread")]
async fn detach_locator() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "DetachTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "DetachTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    let locator = Locator::LinkedNode {
        node_id: NodeId::new(),
        alias: None,
        path_hint: None,
    };
    let stored = catalog
        .attach_locator(&record.project_id, locator, "test")
        .await
        .unwrap();

    catalog.detach_locator(&stored.id).await.unwrap();

    let locators = catalog.list_locators(&record.project_id).await.unwrap();
    assert!(locators.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn set_health_placeholder() {
    let p = pool().await;
    let storage = ProjectStorage::new(p.clone());
    let catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "HealthTest");
    register_workspace(&storage, &ws).await;

    let input = RegisterLocalProject {
        display_name: "HealthTest".to_string(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };
    let record = catalog
        .register_local_project(input, &ws.id, "test")
        .await
        .unwrap();

    let health = catalog
        .set_health(&record.project_id, HealthStatus::Unavailable, "test")
        .await
        .unwrap();
    assert_eq!(health.status, HealthStatus::Unavailable);

    let fetched = catalog
        .get_health(&record.project_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fetched.status, HealthStatus::Unavailable);
}

#[tokio::test(flavor = "current_thread")]
async fn get_project_not_found() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());

    let result = catalog.get_project(&ProjectId::new()).await;
    assert!(matches!(result, Err(CatalogError::NotFound(_))));
}

#[tokio::test(flavor = "current_thread")]
async fn archive_nonexistent_project_returns_not_found() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());

    let result = catalog.archive_project(&ProjectId::new(), "test").await;
    assert!(matches!(result, Err(CatalogError::NotFound(_))));
}

#[tokio::test(flavor = "current_thread")]
async fn restore_nonexistent_project_returns_not_found() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());

    let result = catalog.restore_project(&ProjectId::new(), "test").await;
    assert!(matches!(result, Err(CatalogError::NotFound(_))));
}

#[tokio::test(flavor = "current_thread")]
async fn conservative_legacy_association_idempotent() {
    use codegg_core::project_catalog::conservative_legacy_association;

    let p = pool().await;

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "LegacyTest");

    // Register workspace first (without binding to project)
    sqlx::query(
        "INSERT INTO workspace (id, canonical_root, display_name, time_created, time_last_opened) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(ws.id.as_str())
    .bind(ws.canonical_root.to_string_lossy().as_ref())
    .bind(&ws.display_name)
    .bind(ws.created_at.timestamp_millis())
    .bind(ws.last_opened_at.timestamp_millis())
    .execute(&p)
    .await
    .unwrap();

    // Run association
    let report = conservative_legacy_association(&p, std::slice::from_ref(&ws), "test_legacy")
        .await
        .unwrap();
    assert!(!report.already_migrated);
    assert!(report.projects_associated <= report.diagnostics_recorded + 1);

    // Run again — should be idempotent
    let report2 = conservative_legacy_association(&p, std::slice::from_ref(&ws), "test_legacy")
        .await
        .unwrap();
    assert!(report2.already_migrated);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_duplicate_registration_converges() {
    let (p, _dir) = concurrent_pool().await;
    let storage = ProjectStorage::new(p.clone());
    let _catalog = ProjectCatalog::new(p.clone());

    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "Concurrent");
    register_workspace(&storage, &ws).await;

    let mut handles = vec![];
    for _ in 0..4 {
        let pool = p.clone();
        let ws_id = ws.id.clone();
        handles.push(tokio::spawn(async move {
            let catalog = ProjectCatalog::new(pool);
            let input = RegisterLocalProject {
                display_name: "Concurrent".to_string(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            };
            catalog
                .register_local_project(input, &ws_id, "test")
                .await
                .unwrap()
        }));
    }

    let mut project_ids = vec![];
    for handle in handles {
        let record = handle.await.unwrap();
        project_ids.push(record.project_id);
    }

    // All should converge to the same project
    for id in &project_ids[1..] {
        assert_eq!(*id, project_ids[0]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_first_registration_for_one_workspace_coalesces() {
    let (p, _dir) = concurrent_pool().await;
    let catalog = ProjectCatalog::new(p.clone());
    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "Concurrent first open");
    insert_workspace_row(&p, &ws).await;
    let make_input = || RegisterLocalProject {
        display_name: "Concurrent first open".into(),
        description: None,
        tags: vec![],
        primary_repository_id: None,
    };

    let (first, second) = tokio::join!(
        catalog.register_local_project(make_input(), &ws.id, "open-a"),
        catalog.register_local_project(make_input(), &ws.id, "open-b")
    );
    let first = first.unwrap();
    let second = second.unwrap();
    assert_eq!(first.project_id, second.project_id);
    let projects: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM logical_project")
        .fetch_one(&p)
        .await
        .unwrap();
    assert_eq!(projects, 1);
}

async fn insert_panel_session_row(
    pool: &SqlitePool,
    project_id: &ProjectId,
    session_project_id: &str,
    workspace_id: &str,
    title: &str,
    archived: bool,
) -> String {
    let now = Utc::now().timestamp_millis();
    let id = format!("session-{}", uuid::Uuid::new_v4());
    sqlx::query(
        "INSERT INTO session (id, project_id, workspace_id, slug, directory, title, version, time_created, time_updated, time_archived, archive_cause) VALUES (?, ?, ?, ?, '', ?, 'test', ?, ?, ?, 'user')",
    )
    .bind(&id)
    .bind(session_project_id)
    .bind(workspace_id)
    .bind(title.to_lowercase())
    .bind(title)
    .bind(now)
    .bind(now)
    .bind(archived.then_some(now))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO session_project_binding (session_id, project_id, workspace_id, status, source, revision, time_created, time_updated) VALUES (?, ?, ?, 'resolved', 'test', 1, ?, ?)",
    )
    .bind(&id)
    .bind(project_id.as_str())
    .bind(workspace_id)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .unwrap();
    id
}

#[tokio::test(flavor = "current_thread")]
async fn panel_removal_archives_active_sessions_and_restore_keeps_user_archives() {
    let p = pool().await;
    let catalog = ProjectCatalog::new(p.clone());
    let root = tempdir().unwrap();
    let ws = workspace(root.path(), "panel-repo");
    insert_workspace_row(&p, &ws).await;
    register_workspace(&ProjectStorage::new(p.clone()), &ws).await;
    let project = catalog
        .register_local_project(
            RegisterLocalProject {
                display_name: "panel-repo".into(),
                description: None,
                tags: vec![],
                primary_repository_id: None,
            },
            &ws.id,
            "test",
        )
        .await
        .unwrap();
    let legacy_project_id = format!("legacy-{}", uuid::Uuid::new_v4());
    let now = Utc::now().timestamp_millis();
    sqlx::query("INSERT INTO project (id, worktree, name, time_created, time_updated, sandboxes) VALUES (?, '', 'legacy', ?, ?, '[]')")
        .bind(&legacy_project_id)
        .bind(now)
        .bind(now)
        .execute(&p)
        .await
        .unwrap();
    let active_a = insert_panel_session_row(
        &p,
        &project.project_id,
        &legacy_project_id,
        ws.id.as_str(),
        "Active A",
        false,
    )
    .await;
    let active_b = insert_panel_session_row(
        &p,
        &project.project_id,
        &legacy_project_id,
        ws.id.as_str(),
        "Active B",
        false,
    )
    .await;
    let user_archived = insert_panel_session_row(
        &p,
        &project.project_id,
        &legacy_project_id,
        ws.id.as_str(),
        "User Archived",
        true,
    )
    .await;
    sqlx::query("INSERT INTO session_pin (session_id, pin_order, pinned_at) VALUES (?, 0, 1)")
        .bind(&active_a)
        .execute(&p)
        .await
        .unwrap();

    let removed = catalog
        .remove_project_for_panel(&project.project_id, "test-remove")
        .await
        .unwrap();
    assert!(removed.project.is_archived());
    let mut archived = removed.archived_session_ids.clone();
    archived.sort();
    let mut expected = vec![active_a.clone(), active_b.clone()];
    expected.sort();
    assert_eq!(archived, expected);
    let row_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM session WHERE project_id = ?")
        .bind(&legacy_project_id)
        .fetch_one(&p)
        .await
        .unwrap();
    assert_eq!(row_count, 3, "removing a repo must not delete session rows");
    let cause_a: Option<String> =
        sqlx::query_scalar("SELECT archive_cause FROM session WHERE id = ?")
            .bind(&active_a)
            .fetch_one(&p)
            .await
            .unwrap();
    assert_eq!(cause_a.as_deref(), Some("project_removal"));
    let archived_at: Option<i64> =
        sqlx::query_scalar("SELECT time_archived FROM session WHERE id = ?")
            .bind(&active_b)
            .fetch_one(&p)
            .await
            .unwrap();
    assert!(archived_at.is_some());
    let user_row: (Option<i64>, String) =
        sqlx::query_as("SELECT time_archived, archive_cause FROM session WHERE id = ?")
            .bind(&user_archived)
            .fetch_one(&p)
            .await
            .unwrap();
    assert!(user_row.0.is_some());
    assert_eq!(user_row.1, "user");
    let pin_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM session_pin WHERE session_id = ?")
            .bind(&active_a)
            .fetch_one(&p)
            .await
            .unwrap();
    assert_eq!(pin_count, 1, "pins survive repository removal");

    let restored = catalog
        .restore_project_for_panel(&project.project_id, "test-restore")
        .await
        .unwrap();
    assert!(!restored.project.is_archived());
    let mut restored_ids = restored.restored_session_ids.clone();
    restored_ids.sort();
    assert_eq!(restored_ids, expected);
    let active_state: Vec<(String, Option<i64>, String)> = sqlx::query_as(
        "SELECT s.id, s.time_archived, s.archive_cause FROM session s JOIN session_project_binding b ON b.session_id = s.id WHERE b.project_id = ? ORDER BY s.id ASC",
    )
    .bind(project.project_id.as_str())
    .fetch_all(&p)
    .await
    .unwrap();
    for (id, time_archived, cause) in &active_state {
        if id == &user_archived {
            assert!(time_archived.is_some(), "user archive must stay archived");
            assert_eq!(cause, "user");
        } else {
            assert!(time_archived.is_none(), "removed session must be restored");
            assert_eq!(cause, "user");
        }
    }
    let pin_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM session_pin WHERE session_id = ?")
            .bind(&active_a)
            .fetch_one(&p)
            .await
            .unwrap();
    assert_eq!(pin_after, 1);

    let second_restore = catalog
        .restore_project_for_panel(&project.project_id, "test-restore")
        .await
        .unwrap();
    assert!(second_restore.restored_session_ids.is_empty());
    let second_remove = catalog
        .remove_project_for_panel(&project.project_id, "test-remove")
        .await
        .unwrap();
    assert_eq!(second_remove.archived_session_ids.len(), 2);
    let missing = catalog
        .remove_project_for_panel(&ProjectId::new(), "test-remove")
        .await
        .expect_err("removing an unknown project must fail");
    assert!(matches!(missing, CatalogError::NotFound(_)));
}
