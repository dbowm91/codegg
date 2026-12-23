use super::common;

use std::sync::Arc;

use codegg_core::projection_replay::retention::RetentionPolicy;
use codegg_core::projection_replay::store::ProjectionReplayStore;
use codegg_protocol::projection::event::{ProjectionEnvelope, ProjectionEvent};

#[tokio::test]
async fn retention_prunes_old_events() {
    let pool = common::projection_replay::test_pool().await;
    let store = Arc::new(ProjectionReplayStore::new(pool));
    let (desc, _) = store
        .get_or_create_session_stream("s1", "p1", None)
        .await
        .unwrap();
    let sid = desc.stream_id.as_str();

    for i in 0..20 {
        let env = ProjectionEnvelope::session_event(
            i,
            0,
            "s1",
            None,
            ProjectionEvent::Diagnostic {
                code: "c".into(),
                message: "m".into(),
            },
        );
        let seq = store.next_event_seq(sid).await.unwrap();
        store.insert_event(sid, seq, &env).await.unwrap();
        store.update_high_water(sid, seq).await.unwrap();
    }

    let policy = RetentionPolicy {
        session_max_events: 10,
        ..Default::default()
    };

    let report = policy.maintenance_tick(&store, 0).await.unwrap();

    assert!(report.events_pruned > 0);
    let events = store.events_after(sid, 0, 100, u64::MAX).await.unwrap();
    assert_eq!(
        events.len(),
        10,
        "retention must keep exactly session_max_events after pruning"
    );
}

#[tokio::test]
async fn checkpoint_row_is_readable_and_maintenance_reports_only_writes() {
    let pool = common::projection_replay::test_pool().await;
    let store = Arc::new(ProjectionReplayStore::new(pool));
    let (desc, _) = store
        .get_or_create_session_stream("s1", "p1", None)
        .await
        .unwrap();
    let sid = desc.stream_id.as_str();

    for i in 0..300 {
        let env = ProjectionEnvelope::session_event(
            i,
            0,
            "s1",
            None,
            ProjectionEvent::Diagnostic {
                code: "c".into(),
                message: "m".into(),
            },
        );
        let seq = store.next_event_seq(sid).await.unwrap();
        store.insert_event(sid, seq, &env).await.unwrap();
        store.update_high_water(sid, seq).await.unwrap();
    }

    let snapshot_json = r#"{"event_seq":300,"generated_at_ms":1000}"#;
    store
        .write_checkpoint(sid, 300, desc.projection_version, snapshot_json)
        .await
        .unwrap();
    let checkpoint_count_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM projection_checkpoint WHERE stream_id = ?")
            .bind(sid)
            .fetch_one(store.pool())
            .await
            .unwrap();
    let report = RetentionPolicy::default()
        .maintenance_tick(&store, 0)
        .await
        .unwrap();
    let checkpoint_count_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM projection_checkpoint WHERE stream_id = ?")
            .bind(sid)
            .fetch_one(store.pool())
            .await
            .unwrap();

    assert_eq!(
        i64::try_from(report.checkpoints_written).unwrap(),
        checkpoint_count_after - checkpoint_count_before
    );
    assert_eq!(checkpoint_count_after, checkpoint_count_before);
    let checkpoint = store
        .load_checkpoint_at_or_before(sid, 300)
        .await
        .unwrap()
        .expect("the explicit checkpoint write leaves a readable row");
    assert_eq!(checkpoint.checkpoint_seq, 300);
    assert_eq!(checkpoint.projection_version, desc.projection_version);
    assert_eq!(checkpoint.snapshot_bytes, snapshot_json.len() as i64);
    let snapshot: serde_json::Value = serde_json::from_str(&checkpoint.snapshot_json).unwrap();
    assert_eq!(snapshot["event_seq"], 300);
}

#[tokio::test]
async fn max_checkpoints_per_stream_enforced() {
    let pool = common::projection_replay::test_pool().await;
    let store = Arc::new(ProjectionReplayStore::new(pool));
    let (desc, _) = store
        .get_or_create_session_stream("s1", "p1", None)
        .await
        .unwrap();
    let sid = desc.stream_id.as_str();

    for i in 0..5 {
        store
            .write_checkpoint(sid, i * 100, 1, r#"{"data":"x"}"#)
            .await
            .unwrap();
    }

    let deleted = store.prune_old_checkpoints(sid, 2).await.unwrap();
    assert_eq!(deleted, 3);
}

#[tokio::test]
async fn maintenance_tick_quarantines_corrupt_streams() {
    let pool = common::projection_replay::test_pool().await;
    let store = Arc::new(ProjectionReplayStore::new(pool));
    let (desc, _) = store
        .get_or_create_session_stream("s1", "p1", None)
        .await
        .unwrap();

    sqlx::query("UPDATE projection_stream SET high_water_seq = 999, next_seq = 5 WHERE id = ?")
        .bind(desc.stream_id.as_str())
        .execute(store.pool())
        .await
        .unwrap();

    let policy = RetentionPolicy::default();
    let _ = policy.maintenance_tick(&store, 0).await;
}
