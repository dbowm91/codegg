#![cfg(test)]
use super::{session_ledger_report_lines, Cli, Commands, DoctorSubsystem};
use clap::Parser;
use codegg::session::request_ledger::{
    RequestLedgerHealth, TurnRequestAttempt, TurnRequestLedgerStore, TurnRequestOutcome,
};
use std::str::FromStr;

async fn ledger_pool() -> sqlx::SqlitePool {
    let name = format!("doctor_ledger_{}", uuid::Uuid::new_v4().simple());
    let options = sqlx::sqlite::SqliteConnectOptions::from_str(&format!(
        "file:{name}?mode=memory&cache=shared"
    ))
    .expect("valid sqlite options")
    .create_if_missing(true)
    .busy_timeout(std::time::Duration::from_secs(10));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("connect in-memory sqlite");
    codegg::session::schema::migrate(&pool)
        .await
        .expect("migrations run inside the helper");
    pool
}

#[test]
fn an_empty_ledger_reports_no_rows() {
    let lines = session_ledger_report_lines(&RequestLedgerHealth {
        total_rows: 0,
        last: None,
    });
    assert_eq!(lines, vec!["ledger: no ledger rows".to_string()]);
}

#[tokio::test(flavor = "current_thread")]
async fn the_report_prints_the_last_digests_and_never_a_body() {
    let store = TurnRequestLedgerStore::new(ledger_pool().await);
    let id = store
        .record_attempt(TurnRequestAttempt {
            session_id: "session-doctor",
            turn_index: 2,
            attempt_index: 1,
            attempt_id: "attempt-9",
            model: "doctor-model",
            effort: Some("high"),
            system_digest: "system-digest",
            tools_digest: "tools-digest",
            message_digest: "message-digest",
            message_count: 12,
            section_digests: None,
        })
        .await
        .expect("seed one attempt");
    store
        .settle_attempt(
            &id,
            TurnRequestOutcome::Failed,
            Some("request body carrying SECRET-MARKER-9f3"),
        )
        .await
        .expect("settle the seeded attempt");

    let health = store.ledger_health().await.expect("read ledger health");
    let rendered = session_ledger_report_lines(&health).join("\n");
    assert!(rendered.contains("ledger: 1 row(s) retained"), "{rendered}");
    assert!(rendered.contains("turn=2 attempt=1"), "{rendered}");
    assert!(rendered.contains("outcome=failed"), "{rendered}");
    assert!(rendered.contains("system=system-digest"), "{rendered}");
    assert!(rendered.contains("tools=tools-digest"), "{rendered}");
    assert!(rendered.contains("message=message-digest"), "{rendered}");
    assert!(rendered.contains("body: present"), "{rendered}");
    assert!(
        !rendered.contains("SECRET-MARKER-9f3"),
        "the diagnostic prints digests, never a body: {rendered}"
    );
}

#[test]
fn the_session_subsystem_is_selectable() {
    let cli =
        Cli::try_parse_from(["codegg", "doctor", "session"]).expect("the session subsystem parses");
    match cli.command {
        Some(Commands::Doctor { subsystem, .. }) => {
            assert_eq!(subsystem, Some(DoctorSubsystem::Session));
        }
        other => panic!("unexpected command: {other:?}"),
    }
}
