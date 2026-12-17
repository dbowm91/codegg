use chrono::Utc;
use codegg_core::goal::GoalStore;
use codegg_core::session::schema;
use codegg_core::session::{CreateSession, MessageStore, Session, SessionOrigin, SessionStore};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("sqlite pool");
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

fn listed_ids(sessions: &[Session]) -> Vec<&str> {
    sessions.iter().map(|session| session.id.as_str()).collect()
}

async fn create_action(sessions: &SessionStore, project: &str, title: &str) -> Session {
    sessions
        .create_with_origin(session_input(project, title), SessionOrigin::Action)
        .await
        .expect("create action session")
}

#[tokio::test(flavor = "current_thread")]
async fn ensure_delegated_child_converges_under_its_parent() {
    let sessions = SessionStore::new(pool().await);
    let parent = sessions
        .create_with_origin(
            session_input("/tmp/s016-parent", "Parent"),
            SessionOrigin::Explicit,
        )
        .await
        .expect("create parent session");
    let child_id = format!("{}-sub-7", parent.id);
    let first = sessions
        .ensure_delegated_child(&parent.id, &child_id)
        .await
        .expect("child row is created");
    let second = sessions
        .ensure_delegated_child(&parent.id, &child_id)
        .await
        .expect("child row converges");
    assert_eq!(first.id, child_id);
    assert_eq!(second.id, child_id);
    assert_eq!(second.parent_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(second.project_id, parent.project_id);
    assert!(sessions
        .ensure_delegated_child("missing-parent", "missing-child")
        .await
        .is_err());
}

async fn assert_still_hidden(sessions: &SessionStore, project: &str, id: &str) {
    let listed = sessions.list(project, 50).await.expect("list project");
    assert!(
        !listed_ids(&listed).contains(&id),
        "the session must start hidden; listed: {:?}",
        listed
            .iter()
            .map(|session| session.id.as_str())
            .collect::<Vec<_>>()
    );
}

async fn assert_listed(sessions: &SessionStore, project: &str, id: &str, held: &str) {
    let listed = sessions.list(project, 50).await.expect("list project");
    assert!(
        listed_ids(&listed).contains(&id),
        "a session holding {held} must be listed; listed: {:?}",
        listed
            .iter()
            .map(|session| session.id.as_str())
            .collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_action_session_with_no_content_is_absent_from_the_project_list() {
    let pool = pool().await;
    let sessions = SessionStore::new(pool);
    let project = "/tmp/s005-empty-action";
    let action = create_action(&sessions, project, "Held for an action").await;

    let listed = sessions.list(project, 50).await.expect("list project");

    assert!(
        !listed_ids(&listed).contains(&action.id.as_str()),
        "an action session with no content was listed: {:?}",
        listed
            .iter()
            .map(|session| (session.id.as_str(), session.title.as_str()))
            .collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_action_session_appears_once_it_holds_a_message() {
    let pool = pool().await;
    let sessions = SessionStore::new(pool.clone());
    let project = "/tmp/s005-message";
    let action = create_action(&sessions, project, "Held for a message").await;
    assert_still_hidden(&sessions, project, &action.id).await;

    MessageStore::new(pool)
        .create(&action.id, serde_json::json!({ "role": "user" }))
        .await
        .expect("append a message");

    assert_listed(&sessions, project, &action.id, "a message").await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_action_session_appears_once_it_holds_a_queued_prompt() {
    let pool = pool().await;
    let sessions = SessionStore::new(pool.clone());
    let project = "/tmp/s005-queue";
    let action = create_action(&sessions, project, "Held for a queued prompt").await;
    assert_still_hidden(&sessions, project, &action.id).await;

    // The queue writer resolves an owner principal the listing rule never reads.
    let now = Utc::now().timestamp_millis();
    sqlx::query(
        "INSERT INTO user_prompt_queue_entry \
         (id, session_id, ordinal, text, text_bytes, status, created_at_ms, updated_at_ms, expires_at_ms) \
         VALUES ('entry-s005', ?, 0, 'held prompt', 11, 'pending', ?, ?, ?)",
    )
    .bind(&action.id)
    .bind(now)
    .bind(now)
    .bind(now + 60_000)
    .execute(&pool)
    .await
    .expect("queue a prompt");

    assert_listed(&sessions, project, &action.id, "a queued prompt").await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_action_session_appears_once_it_holds_a_goal() {
    let pool = pool().await;
    let sessions = SessionStore::new(pool.clone());
    let project = "/tmp/s005-goal";
    let action = create_action(&sessions, project, "Held for a goal").await;
    assert_still_hidden(&sessions, project, &action.id).await;

    GoalStore::new(pool)
        .create_active(
            &action.id,
            project,
            "Prove the listing rule",
            "A goal is content",
            None,
            None,
            Vec::new(),
        )
        .await
        .expect("create a goal");

    assert_listed(&sessions, project, &action.id, "a goal").await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_action_session_appears_once_it_holds_a_share() {
    let pool = pool().await;
    let sessions = SessionStore::new(pool);
    let project = "/tmp/s005-share";
    let action = create_action(&sessions, project, "Held for a share").await;
    assert_still_hidden(&sessions, project, &action.id).await;

    sessions
        .share_session(&action.id)
        .await
        .expect("share the session");

    assert_listed(&sessions, project, &action.id, "a share").await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_session_the_user_created_is_listed_without_content() {
    let pool = pool().await;
    let sessions = SessionStore::new(pool);
    let project = "/tmp/s005-explicit";
    let explicit = sessions
        .create(session_input(project, "/new"))
        .await
        .expect("create explicit session");

    let listed = sessions.list(project, 50).await.expect("list project");

    assert!(
        listed_ids(&listed).contains(&explicit.id.as_str()),
        "an explicitly created session is listed even when it is empty"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_hidden_session_still_resolves_by_id() {
    let pool = pool().await;
    let sessions = SessionStore::new(pool);
    let project = "/tmp/s005-by-id";
    let action = create_action(&sessions, project, "Reachable by id").await;
    assert_still_hidden(&sessions, project, &action.id).await;

    let loaded = sessions.get(&action.id).await.expect("load by id");
    assert_eq!(
        loaded.map(|session| (session.id, session.origin)),
        Some((action.id.clone(), SessionOrigin::Action)),
        "the window that holds the session resolves it by id"
    );
    assert_eq!(
        sessions.message_count(&action.id).await.expect("count"),
        0,
        "a hidden session's transcript read is not an error"
    );
}
