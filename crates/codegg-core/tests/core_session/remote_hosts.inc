//! Durable remote host storage contract (ADR-0105, R003): migration v107,
//! endpoint normalization/revival and tombstone preservation of bound rows.

use codegg_core::remote_host::{
    RemoteConfigSource, RemoteHostInput, RemoteHostStore, RemoteIdentityReference,
};
use codegg_core::session::schema;
use codegg_core::storage::STORAGE_LAYOUT_VERSION;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

async fn memory_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite");
    schema::migrate(&pool).await.expect("schema migration");
    pool
}

fn host_input(host: &str, port: u16, name: &str) -> RemoteHostInput {
    RemoteHostInput {
        display_name: name.to_string(),
        host: host.to_string(),
        port,
        user: Some("sugarwookie".to_string()),
        config_source: RemoteConfigSource::Codegg,
        identity: Some(RemoteIdentityReference::File {
            path: "/home/test/.ssh/id_ed25519".to_string(),
        }),
        node_binary: None,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn migration_107_creates_host_table_and_reopen_preserves_tombstones() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("catalog.db");
    let url = format!("sqlite://{}", path.display());
    let options = SqliteConnectOptions::from_str(&url)
        .expect("sqlite url")
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .expect("file sqlite");
    schema::migrate(&pool).await.expect("migration to current");
    let version: i64 = sqlx::query("SELECT version FROM migration_version WHERE id = 1")
        .fetch_one(&pool)
        .await
        .expect("version row")
        .get("version");
    assert_eq!(version, STORAGE_LAYOUT_VERSION as i64);
    assert_eq!(STORAGE_LAYOUT_VERSION, 107);

    let store = RemoteHostStore::new(pool.clone());
    let host = store
        .upsert(&host_input("Example.COM", 22, "Alpha"), true)
        .await
        .expect("insert host");
    // Bind a remote workspace row to this host, then tombstone it and reopen.
    sqlx::query(
        "INSERT INTO workspace (id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened, time_archived) VALUES (?, 'ssh', ?, ?, ?, 1, 1, NULL)",
    )
    .bind("ws_remote_test")
    .bind(host.id.as_str())
    .bind("/srv/repo")
    .bind("repo")
    .execute(&pool)
    .await
    .expect("insert remote workspace");
    let deleted = store
        .delete(&host.id)
        .await
        .expect("delete")
        .expect("tombstone exists");
    assert!(deleted.is_deleted());
    assert!(!deleted.has_password);
    store
        .set_has_password(&host.id, true)
        .await
        .expect("set flag");
    pool.close().await;

    let reopened = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("reopen sqlite");
    schema::migrate(&reopened).await.expect("re-migrate");
    let store = RemoteHostStore::new(reopened.clone());
    assert!(store.list_active().await.expect("active list").is_empty());
    let all = store.list_all().await.expect("all hosts");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, host.id);
    assert!(all[0].is_deleted());
    let workspace: Option<String> =
        sqlx::query("SELECT host_ref FROM workspace WHERE id = 'ws_remote_test'")
            .fetch_optional(&reopened)
            .await
            .expect("workspace row")
            .map(|row| row.get("host_ref"));
    assert_eq!(workspace.as_deref(), Some(host.id.as_str()));
}

#[tokio::test(flavor = "current_thread")]
async fn endpoint_upsert_revives_same_id_and_updates_settings() {
    let store = RemoteHostStore::new(memory_pool().await);
    let first = store
        .upsert(&host_input("host.example", 22, "First"), false)
        .await
        .expect("first");
    let second = store
        .upsert(&host_input("host.example", 22, "Renamed"), false)
        .await
        .expect("second");
    assert_eq!(first.id, second.id);
    assert_eq!(second.display_name, "Renamed");
    assert_eq!(store.list_active().await.unwrap().len(), 1);

    let tombstoned = store.delete(&first.id).await.unwrap().unwrap();
    assert!(tombstoned.is_deleted());
    assert!(store.get_active(&first.id).await.unwrap().is_none());
    let revived = store
        .upsert(
            &RemoteHostInput {
                display_name: "Revived".to_string(),
                user: Some("sugarwookie".to_string()),
                ..host_input("HOST.EXAMPLE", 22, "Revived")
            },
            true,
        )
        .await
        .expect("revive");
    assert_eq!(revived.id, first.id);
    assert!(!revived.is_deleted());
    assert!(revived.has_password);
    assert_eq!(revived.display_name, "Revived");

    let other = store
        .upsert(
            &RemoteHostInput {
                user: Some("other".to_string()),
                ..host_input("host.example", 22, "Other user")
            },
            false,
        )
        .await
        .expect("different user endpoint");
    assert_ne!(other.id, first.id);
    let other_port = store
        .upsert(
            &RemoteHostInput {
                port: 2222,
                ..host_input("host.example", 2222, "Other port")
            },
            false,
        )
        .await
        .expect("different port endpoint");
    assert_ne!(other_port.id, first.id);
    assert_eq!(store.list_all().await.unwrap().len(), 3);
}

#[tokio::test(flavor = "current_thread")]
async fn delete_of_unknown_or_already_deleted_host_is_none() {
    let store = RemoteHostStore::new(memory_pool().await);
    let missing = codegg_core::workspace::RemoteHostRef::parse("rh_missing").unwrap();
    assert!(store.delete(&missing).await.unwrap().is_none());
    let host = store
        .upsert(&host_input("once.example", 22, "Once"), false)
        .await
        .unwrap();
    assert!(store.delete(&host.id).await.unwrap().is_some());
    assert!(store.delete(&host.id).await.unwrap().is_none());
}
