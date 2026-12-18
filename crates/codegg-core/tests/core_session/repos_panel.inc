//! Repositories-panel storage contract: ordered pin stack, archive causes,
//! unique incrementing fork titles, and the v106 migration (ADR-0103).

use codegg_core::session::schema;
use codegg_core::session::{
    allocate_fork_title, CreateSession, SessionStore, ARCHIVE_CAUSE_PROJECT_REMOVAL,
    ARCHIVE_CAUSE_USER,
};
use codegg_core::storage::STORAGE_LAYOUT_VERSION;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;
use std::time::Duration;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite");
    schema::migrate(&pool).await.expect("schema migration");
    pool
}

fn session_input(project: &str, title: &str) -> CreateSession {
    CreateSession {
        project_id: project.to_string(),
        directory: project.to_string(),
        title: Some(title.to_string()),
        ..Default::default()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn pin_stack_appends_compacts_and_preserves_archived_pins() {
    let sessions = SessionStore::new(pool().await);
    let project = "/tmp/repos-pins";
    let first = sessions
        .create(session_input(project, "First"))
        .await
        .expect("first session");
    let second = sessions
        .create(session_input(project, "Second"))
        .await
        .expect("second session");
    let third = sessions
        .create(session_input(project, "Third"))
        .await
        .expect("third session");

    let pinned_first = sessions.toggle_pin(&first.id).await.expect("pin first");
    assert!(pinned_first.pinned);
    assert_eq!(pinned_first.pin_order, Some(0));
    let pinned_second = sessions.toggle_pin(&second.id).await.expect("pin second");
    assert_eq!(pinned_second.pin_order, Some(1));
    let pinned_third = sessions.toggle_pin(&third.id).await.expect("pin third");
    assert_eq!(pinned_third.pin_order, Some(2));

    // Unpinning the middle row compacts only later pins.
    let unpinned = sessions.toggle_pin(&second.id).await.expect("unpin second");
    assert!(!unpinned.pinned);
    assert_eq!(unpinned.pin_order, None);
    let after_unpin: Vec<(String, i64)> = sessions
        .list_pins()
        .await
        .expect("list pins")
        .into_iter()
        .map(|pin| (pin.session_id, pin.pin_order))
        .collect();
    assert_eq!(
        after_unpin,
        vec![(first.id.clone(), 0), (third.id.clone(), 1)]
    );

    // Re-pinning appends to the end of the stack.
    let repinned = sessions
        .toggle_pin(&second.id)
        .await
        .expect("re-pin second");
    assert_eq!(repinned.pin_order, Some(2));

    // Archiving keeps the pin row hidden in place, so restore returns order.
    sessions
        .archive_with_cause(&third.id, ARCHIVE_CAUSE_USER)
        .await
        .expect("archive third");
    let pinned_ids: Vec<String> = sessions
        .list_pins()
        .await
        .expect("list pins with archived row")
        .into_iter()
        .map(|pin| pin.session_id)
        .collect();
    assert_eq!(
        pinned_ids,
        vec![first.id.clone(), third.id.clone(), second.id.clone()]
    );
    sessions
        .unarchive(&third.id)
        .await
        .expect("unarchive third");
    let restored_ids: Vec<String> = sessions
        .list_pins()
        .await
        .expect("list pins after unarchive")
        .into_iter()
        .map(|pin| pin.session_id)
        .collect();
    assert_eq!(
        restored_ids,
        vec![first.id.clone(), third.id.clone(), second.id.clone()]
    );

    // Deleting a session removes its pin and compacts later orders.
    sessions
        .soft_delete(&first.id)
        .await
        .expect("soft delete first");
    let after_delete: Vec<(String, i64)> = sessions
        .list_pins()
        .await
        .expect("list pins after delete")
        .into_iter()
        .map(|pin| (pin.session_id, pin.pin_order))
        .collect();
    assert_eq!(
        after_delete,
        vec![(third.id.clone(), 0), (second.id.clone(), 1)]
    );

    let missing = sessions
        .toggle_pin("missing-session")
        .await
        .expect_err("pinning a missing session must fail");
    assert!(matches!(
        missing,
        codegg_core::error::StorageError::NotFound(_)
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn archive_cause_round_trips_and_normalizes_unknown_causes() {
    let sessions = SessionStore::new(pool().await);
    let session = sessions
        .create(session_input("/tmp/repos-cause", "Caused"))
        .await
        .expect("session");
    assert_eq!(
        sessions.archive_cause(&session.id).await.expect("cause"),
        Some(ARCHIVE_CAUSE_USER.to_string())
    );

    sessions
        .archive_with_cause(&session.id, ARCHIVE_CAUSE_PROJECT_REMOVAL)
        .await
        .expect("project removal archive");
    assert_eq!(
        sessions.archive_cause(&session.id).await.expect("cause"),
        Some(ARCHIVE_CAUSE_PROJECT_REMOVAL.to_string())
    );

    sessions.unarchive(&session.id).await.expect("unarchive");
    assert_eq!(
        sessions.archive_cause(&session.id).await.expect("cause"),
        Some(ARCHIVE_CAUSE_USER.to_string())
    );

    sessions
        .archive_with_cause(&session.id, "unrecognized")
        .await
        .expect("archive with unknown cause");
    assert_eq!(
        sessions.archive_cause(&session.id).await.expect("cause"),
        Some(ARCHIVE_CAUSE_USER.to_string())
    );
    assert_eq!(
        sessions
            .archive_cause("missing-session")
            .await
            .expect("missing cause"),
        None
    );
}

#[tokio::test(flavor = "current_thread")]
async fn fork_titles_increment_and_skip_archived_but_not_deleted_titles() {
    assert_eq!(allocate_fork_title("  Parent  ", &[]), "Parent 1");
    assert_eq!(allocate_fork_title("   ", &[]), "Session 1");
    assert_eq!(
        allocate_fork_title("Parent", &["Parent 1".to_string(), "Parent 2".to_string()]),
        "Parent 3"
    );

    let sessions = SessionStore::new(pool().await);
    let project = "/tmp/repos-fork";
    let parent = sessions
        .create(session_input(project, "Parent"))
        .await
        .expect("parent");
    let archived_taken = sessions
        .create(session_input(project, "Parent 1"))
        .await
        .expect("archived title holder");
    sessions
        .archive_with_cause(&archived_taken.id, ARCHIVE_CAUSE_USER)
        .await
        .expect("archive holder");

    // Archived sessions still reserve their title.
    let first_child = sessions
        .fork_as(&parent.id, "child-first")
        .await
        .expect("first fork");
    assert_eq!(first_child.title, "Parent 2");
    assert_eq!(first_child.slug, "parent-2");
    assert_eq!(first_child.parent_id.as_deref(), Some(parent.id.as_str()));

    // Soft-deleted sessions do not reserve their title.
    let deleted_holder = sessions
        .create(session_input(project, "Parent 3"))
        .await
        .expect("deleted title holder");
    sessions
        .soft_delete(&deleted_holder.id)
        .await
        .expect("soft delete holder");
    let second_child = sessions
        .fork_as(&parent.id, "child-second")
        .await
        .expect("second fork");
    assert_eq!(second_child.title, "Parent 3");

    // Forking the same child id converges on the existing child.
    let converged = sessions
        .fork_as(&parent.id, "child-second")
        .await
        .expect("idempotent fork");
    assert_eq!(converged.id, "child-second");
    assert_eq!(converged.title, "Parent 3");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_forks_of_one_parent_allocate_distinct_titles() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("repos_fork_race.db");
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
        .expect("sqlite url")
        .create_if_missing(true)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .expect("file sqlite pool");
    schema::migrate(&pool).await.expect("migrate");
    let parent = SessionStore::new(pool.clone())
        .create(session_input("/tmp/repos-fork-race", "Race"))
        .await
        .expect("parent");

    let first_store = SessionStore::new(pool.clone());
    let second_store = SessionStore::new(pool.clone());
    let first_fork = first_store.fork_as(&parent.id, "race-child-a");
    let second_fork = second_store.fork_as(&parent.id, "race-child-b");
    let (first, second) = tokio::join!(first_fork, second_fork);
    let first = first.expect("first concurrent fork");
    let second = second.expect("second concurrent fork");
    let mut titles = vec![first.title, second.title];
    titles.sort();
    assert_eq!(titles, vec!["Race 1".to_string(), "Race 2".to_string()]);
}

#[tokio::test(flavor = "current_thread")]
async fn migration_v106_preserves_archived_rows_and_pins_across_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("repos_migration.db");
    let url = format!("sqlite://{}", path.display());
    let options = SqliteConnectOptions::from_str(&url)
        .expect("sqlite url")
        .create_if_missing(true)
        .foreign_keys(true);
    let setup = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .expect("setup pool");
    sqlx::query(
        "CREATE TABLE migration_version (id INTEGER PRIMARY KEY, version INTEGER NOT NULL)",
    )
    .execute(&setup)
    .await
    .expect("migration_version");
    sqlx::query("INSERT INTO migration_version (id, version) VALUES (1, 105)")
        .execute(&setup)
        .await
        .expect("seed version 105");
    sqlx::query("CREATE TABLE session (id TEXT PRIMARY KEY, time_archived INTEGER)")
        .execute(&setup)
        .await
        .expect("legacy session table");
    sqlx::query("INSERT INTO session (id, time_archived) VALUES ('legacy-active', NULL)")
        .execute(&setup)
        .await
        .expect("active legacy row");
    sqlx::query("INSERT INTO session (id, time_archived) VALUES ('legacy-archived', 42)")
        .execute(&setup)
        .await
        .expect("archived legacy row");

    schema::migrate(&setup).await.expect("upgrade to current");
    let version: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
        .fetch_one(&setup)
        .await
        .expect("read version");
    assert_eq!(version, STORAGE_LAYOUT_VERSION as i64);
    let causes: Vec<(String, String)> =
        sqlx::query_as("SELECT id, archive_cause FROM session ORDER BY id ASC")
            .fetch_all(&setup)
            .await
            .expect("read archive causes");
    assert_eq!(
        causes,
        vec![
            ("legacy-active".to_string(), "user".to_string()),
            ("legacy-archived".to_string(), "user".to_string()),
        ]
    );
    sqlx::query(
        "INSERT INTO session_pin (session_id, pin_order, pinned_at) VALUES ('legacy-active', 0, 100)",
    )
    .execute(&setup)
    .await
    .expect("pin legacy session");
    setup.close().await;

    let reopened = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("reopen pool");
    let cause: String =
        sqlx::query_scalar("SELECT archive_cause FROM session WHERE id = 'legacy-archived'")
            .fetch_one(&reopened)
            .await
            .expect("archived cause after reopen");
    assert_eq!(cause, "user");
    let pinned: (String, i64) =
        sqlx::query_as("SELECT session_id, pin_order FROM session_pin WHERE pin_order = 0")
            .fetch_one(&reopened)
            .await
            .expect("pin row after reopen");
    assert_eq!(pinned, ("legacy-active".to_string(), 0));
    let index: String = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_session_pin_order'",
    )
    .fetch_one(&reopened)
    .await
    .expect("pin order index present");
    assert_eq!(index, "idx_session_pin_order");
    schema::migrate(&reopened)
        .await
        .expect("second migrate is idempotent");
}
