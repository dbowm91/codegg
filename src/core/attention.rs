use std::sync::Arc;

use codegg_protocol::core::{AttentionClass, CoreEvent};

use super::daemon::CoreDaemon;

const ATTENTION_LABEL_MAX_CHARS: usize = 80;
const PROJECT_LABEL_MAX_CHARS: usize = 44;
const SESSION_LABEL_MAX_CHARS: usize = 32;
const LABEL_SEPARATOR: &str = " / ";
const UNKNOWN_PROJECT_LABEL: &str = "Unknown project";
const UNKNOWN_SESSION_LABEL: &str = "unknown session";
const UNKNOWN_PROJECT_ID: &str = "unknown";

fn normalize_label_part(value: &str, max_chars: usize) -> String {
    let without_controls: String = value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let normalized: String = without_controls
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let truncated: String = normalized.chars().take(max_chars).collect();
    truncated.trim_end().to_string()
}

pub(crate) fn compose_attention_label(
    project_display_name: Option<&str>,
    project_id: Option<&str>,
    session_title: Option<&str>,
    session_id: &str,
) -> String {
    let project_source = project_display_name
        .filter(|value| !value.trim().is_empty())
        .or_else(|| project_id.filter(|value| !value.trim().is_empty()))
        .unwrap_or(UNKNOWN_PROJECT_LABEL);
    let mut project = normalize_label_part(project_source, PROJECT_LABEL_MAX_CHARS);
    if project.is_empty() {
        project = UNKNOWN_PROJECT_LABEL.to_string();
    }
    let session_name = super::notification::spoken_session_name(session_title, Some(session_id));
    let mut session = normalize_label_part(&session_name, SESSION_LABEL_MAX_CHARS);
    if session.is_empty() {
        session = UNKNOWN_SESSION_LABEL.to_string();
    }
    format!("{project}{LABEL_SEPARATOR}{session}")
        .chars()
        .take(ATTENTION_LABEL_MAX_CHARS)
        .collect()
}

pub(crate) fn attention_source(event: &CoreEvent) -> Option<(AttentionClass, &str)> {
    match event {
        CoreEvent::QuestionPending { session_id, .. } => {
            Some((AttentionClass::AgentQuestion, session_id.as_str()))
        }
        CoreEvent::TurnFailed { session_id, .. } => {
            Some((AttentionClass::AgentFailed, session_id.as_str()))
        }
        CoreEvent::TurnCompleted {
            session_id,
            stop_reason,
            ..
        } => Some((
            if stop_reason == "error" {
                AttentionClass::AgentFailed
            } else {
                AttentionClass::AgentStopped
            },
            session_id.as_str(),
        )),
        CoreEvent::SubagentCompleted { session_id, .. }
        | CoreEvent::SubagentFailed { session_id, .. } => {
            Some((AttentionClass::SubagentStopped, session_id.as_str()))
        }
        _ => None,
    }
}

async fn project_display_name(pool: Option<&sqlx::SqlitePool>, project_id: &str) -> Option<String> {
    let pool = pool?;
    let project_id = codegg_core::identity::ProjectId::parse(project_id).ok()?;
    codegg_core::project_storage::ProjectStorage::new(pool.clone())
        .get_project(&project_id)
        .await
        .ok()
        .flatten()
        .map(|record| record.display_name)
}

impl CoreDaemon {
    async fn attention_origin(&self, session_id: &str) -> (String, String) {
        let session = self.session_record(session_id).await;
        let session_present = session.is_some();
        let (project_id, project_display, session_title) = match session {
            Some(session) => {
                let project_display =
                    project_display_name(self.pool.as_ref(), &session.project_id).await;
                (session.project_id, project_display, Some(session.title))
            }
            None => (UNKNOWN_PROJECT_ID.to_string(), None, None),
        };
        let project_id_for_label = session_present.then_some(project_id.as_str());
        let label = compose_attention_label(
            project_display.as_deref(),
            project_id_for_label,
            session_title.as_deref(),
            session_id,
        );
        (project_id, label)
    }

    pub(crate) fn start_attention_forwarder(self: &Arc<Self>) {
        let daemon = Arc::clone(self);
        let mut rx = self.event_log.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(envelope) => {
                        let Some((class, session_id)) = attention_source(&envelope.payload) else {
                            continue;
                        };
                        if session_id.is_empty() {
                            continue;
                        }
                        let session_id = session_id.to_string();
                        let (project_id, label) = daemon.attention_origin(&session_id).await;
                        daemon
                            .event_log
                            .publish(
                                Some(session_id.clone()),
                                None,
                                CoreEvent::AttentionNotification {
                                    session_id,
                                    project_id,
                                    class,
                                    label,
                                },
                            )
                            .await;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::core::EventEnvelope;
    use std::time::Duration;

    fn completed(session_id: &str, stop_reason: &str) -> CoreEvent {
        CoreEvent::TurnCompleted {
            session_id: session_id.to_string(),
            turn_id: "turn-1".to_string(),
            stop_reason: stop_reason.to_string(),
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: None,
        }
    }

    fn failed(session_id: &str, message: &str) -> CoreEvent {
        CoreEvent::TurnFailed {
            session_id: session_id.to_string(),
            turn_id: Some("turn-1".to_string()),
            message: message.to_string(),
            category: None,
            usage: None,
        }
    }

    #[test]
    fn source_events_map_to_the_four_attention_classes() {
        let question = CoreEvent::QuestionPending {
            id: "q-1".into(),
            session_id: "s".into(),
            turn_id: None,
            questions: serde_json::json!([]),
        };
        assert_eq!(
            attention_source(&question).map(|(class, session)| (class, session.to_string())),
            Some((AttentionClass::AgentQuestion, "s".to_string()))
        );
        for reason in ["completed", "cancelled", "interrupted"] {
            assert_eq!(
                attention_source(&completed("s", reason))
                    .map(|(class, session)| (class, session.to_string())),
                Some((AttentionClass::AgentStopped, "s".to_string()))
            );
        }
        assert_eq!(
            attention_source(&completed("s", "error"))
                .map(|(class, session)| (class, session.to_string())),
            Some((AttentionClass::AgentFailed, "s".to_string()))
        );
        assert_eq!(
            attention_source(&failed("s", "provider error"))
                .map(|(class, session)| (class, session.to_string())),
            Some((AttentionClass::AgentFailed, "s".to_string()))
        );
        let subagent_completed = CoreEvent::SubagentCompleted {
            session_id: "s".into(),
            child_instance_id: String::new(),
            task_id: 1,
            agent: "explore".into(),
            result_summary: "done".into(),
        };
        let subagent_failed = CoreEvent::SubagentFailed {
            session_id: "s".into(),
            child_instance_id: String::new(),
            task_id: 1,
            agent: "explore".into(),
            error: "failed".into(),
        };
        for event in [subagent_completed, subagent_failed] {
            assert_eq!(
                attention_source(&event).map(|(class, session)| (class, session.to_string())),
                Some((AttentionClass::SubagentStopped, "s".to_string()))
            );
        }
        for event in [
            CoreEvent::TurnStarted {
                session_id: "s".into(),
                turn_id: "t".into(),
            },
            CoreEvent::TurnTextDelta {
                session_id: "s".into(),
                turn_id: "t".into(),
                delta: "x".into(),
            },
            CoreEvent::PermissionPending {
                id: "p".into(),
                session_id: "s".into(),
                turn_id: None,
                tool: "bash".into(),
                path: None,
            },
            CoreEvent::FileChanged {
                path: "a".into(),
                action: "Modified".into(),
                workspace_id: Some("w".into()),
            },
            CoreEvent::AttentionNotification {
                session_id: "s".into(),
                project_id: "p".into(),
                class: AttentionClass::AgentStopped,
                label: "Project / Session".into(),
            },
        ] {
            assert!(
                attention_source(&event).is_none(),
                "unexpected attention source: {event:?}"
            );
        }
    }

    #[test]
    fn attention_label_is_bounded_single_line_and_control_free() {
        let project = format!("  Alpha\nProject\u{0007}\t{}", "x".repeat(200));
        let title = format!("Session\r\nTitle\u{001b}{}", "y".repeat(200));
        let label = compose_attention_label(
            Some(&project),
            Some("project-alpha"),
            Some(&title),
            "session-alpha",
        );
        assert!(
            label.chars().count() <= ATTENTION_LABEL_MAX_CHARS,
            "{label:?}"
        );
        assert!(!label.chars().any(char::is_control), "{label:?}");
        assert!(!label.contains('\n'));
        assert_eq!(label.lines().count(), 1);
        assert!(label.starts_with("Alpha Project x"));
        assert!(label.contains(LABEL_SEPARATOR));
    }

    #[test]
    fn attention_label_falls_back_to_bounded_ids_and_unknown_project() {
        let long_project_id = format!("project-{}", "p".repeat(100));
        let expected_project: String = long_project_id
            .chars()
            .take(PROJECT_LABEL_MAX_CHARS)
            .collect();
        assert_eq!(
            compose_attention_label(
                None,
                Some(&long_project_id),
                Some("Untitled"),
                "session-abcdefghijk"
            ),
            format!("{expected_project} / session-")
        );
        assert_eq!(
            compose_attention_label(None, None, None, "session-123456789"),
            "Unknown project / session-"
        );
    }

    #[test]
    fn attention_payload_serializes_without_source_content_and_bounds_label() {
        let source = failed("session-beta", "PROVIDER_SECRET_MESSAGE");
        let (class, session_id) = attention_source(&source).expect("failure maps");
        let label = compose_attention_label(
            Some("Beta Project"),
            Some("project-beta"),
            Some("Beta Session"),
            session_id,
        );
        assert!(!label.contains("PROVIDER_SECRET_MESSAGE"));
        let notification = CoreEvent::AttentionNotification {
            session_id: session_id.to_string(),
            project_id: "project-beta".into(),
            class,
            label,
        };
        let encoded = serde_json::to_value(&notification).expect("event encodes");
        let object = encoded.as_object().expect("encoded event is an object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["class", "label", "project_id", "session_id", "type"]);
        let label = encoded["label"].as_str().expect("label is a string");
        assert!(label.chars().count() <= ATTENTION_LABEL_MAX_CHARS);
        assert!(!label.chars().any(char::is_control));
        assert!(!encoded.to_string().contains("PROVIDER_SECRET_MESSAGE"));
    }

    #[test]
    fn attention_event_is_registered_for_type_and_metadata() {
        let event = CoreEvent::AttentionNotification {
            session_id: "session-beta".into(),
            project_id: "project-beta".into(),
            class: AttentionClass::AgentStopped,
            label: "Beta Project / Beta Session".into(),
        };
        assert_eq!(
            crate::core::core_event_type(&event),
            "attention_notification"
        );
        assert_eq!(
            crate::core::core_event_metadata(&event),
            (Some("session-beta".to_string()), None)
        );
    }

    async fn in_memory_pool() -> sqlx::SqlitePool {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let url = format!(
            "file:attention_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let opts = SqliteConnectOptions::from_str(&url)
            .expect("valid sqlite options")
            .create_if_missing(true)
            .busy_timeout(std::time::Duration::from_secs(5))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .expect("connect in-memory sqlite");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate");
        pool
    }

    async fn seed_project_and_session(
        pool: &sqlx::SqlitePool,
        project_id: &str,
        display_name: &str,
        session_id: &str,
        title: &str,
    ) {
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT INTO project (id, worktree, sandboxes, time_created, time_updated) \
             VALUES (?, ?, '[]', ?, ?)",
        )
        .bind(project_id)
        .bind(format!("/tmp/{project_id}"))
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .expect("project row");
        sqlx::query(
            "INSERT INTO logical_project (id, display_name, lifecycle, time_created, time_updated) \
             VALUES (?, ?, 'active', ?, ?)",
        )
        .bind(project_id)
        .bind(display_name)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .expect("logical project row");
        sqlx::query(
            "INSERT INTO session (id, project_id, slug, directory, title, version, time_created, time_updated) \
             VALUES (?, ?, 'fixture', '/tmp/fixture', ?, '1', ?, ?)",
        )
        .bind(session_id)
        .bind(project_id)
        .bind(title)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .expect("session row");
    }

    async fn next_attention(
        rx: &mut tokio::sync::broadcast::Receiver<EventEnvelope<CoreEvent>>,
    ) -> (String, AttentionClass, String, String) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(envelope)) => {
                    if let CoreEvent::AttentionNotification {
                        session_id,
                        project_id,
                        class,
                        label,
                    } = &envelope.payload
                    {
                        let session_id = session_id.clone();
                        let project_id = project_id.clone();
                        let class = *class;
                        let label = label.clone();
                        assert_eq!(
                            envelope.session_id.as_deref(),
                            Some(session_id.as_str()),
                            "attention envelope must carry the origin session"
                        );
                        assert_eq!(envelope.turn_id, None);
                        return (session_id, class, project_id, label);
                    }
                }
                Ok(Err(error)) => panic!("attention receiver failed: {error}"),
                Err(_) => panic!("timed out waiting for attention notification"),
            }
        }
    }

    async fn assert_no_attention(
        rx: &mut tokio::sync::broadcast::Receiver<EventEnvelope<CoreEvent>>,
        duration: Duration,
    ) {
        let deadline = tokio::time::Instant::now() + duration;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, rx.recv()).await {
                Err(_) => break,
                Ok(Ok(envelope)) => assert!(
                    !matches!(&envelope.payload, CoreEvent::AttentionNotification { .. }),
                    "unexpected attention notification"
                ),
                Ok(Err(_)) => break,
            }
        }
    }

    #[tokio::test]
    async fn forwarder_emits_one_attention_per_source_to_every_subscriber() {
        let pool = in_memory_pool().await;
        seed_project_and_session(
            &pool,
            "project-beta",
            "Beta Project",
            "session-beta",
            "Beta Session",
        )
        .await;
        let daemon = Arc::new(CoreDaemon::new(Some(pool), None, None));
        let mut first = daemon.event_log.subscribe();
        let mut second = daemon.event_log.subscribe();
        daemon.start_attention_forwarder();

        daemon
            .event_log
            .publish(
                Some("session-beta".into()),
                None,
                CoreEvent::QuestionPending {
                    id: "q-1".into(),
                    session_id: "session-beta".into(),
                    turn_id: None,
                    questions: serde_json::json!([]),
                },
            )
            .await;

        let first_attention = next_attention(&mut first).await;
        let second_attention = next_attention(&mut second).await;
        let expected = (
            "session-beta".to_string(),
            AttentionClass::AgentQuestion,
            "project-beta".to_string(),
            "Beta Project / Beta Session".to_string(),
        );
        assert_eq!(first_attention, expected);
        assert_eq!(second_attention, expected);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(
            daemon.event_log.current_seq(),
            2,
            "one source event must emit exactly one attention event"
        );
        assert!(first.try_recv().is_err());
        assert!(second.try_recv().is_err());
    }

    #[tokio::test]
    async fn forwarder_ignores_unclassified_events() {
        let daemon = Arc::new(CoreDaemon::new(None, None, None));
        let mut rx = daemon.event_log.subscribe();
        daemon.start_attention_forwarder();
        daemon
            .event_log
            .publish(
                Some("session-alpha".into()),
                None,
                CoreEvent::TurnStarted {
                    session_id: "session-alpha".into(),
                    turn_id: "turn-1".into(),
                },
            )
            .await;
        daemon
            .event_log
            .publish(
                Some("session-alpha".into()),
                None,
                CoreEvent::TurnTextDelta {
                    session_id: "session-alpha".into(),
                    turn_id: "turn-1".into(),
                    delta: "hello".into(),
                },
            )
            .await;
        for _ in 0..2 {
            rx.recv().await.expect("source event reaches subscriber");
        }
        assert_no_attention(&mut rx, Duration::from_millis(150)).await;
        assert_eq!(daemon.event_log.current_seq(), 2);
    }

    #[tokio::test]
    async fn recovery_emits_one_failed_attention_and_a_restart_emits_none() {
        let pool = in_memory_pool().await;
        seed_project_and_session(
            &pool,
            "project-recovery",
            "Recovery Project",
            "session-recovery",
            "Recovery Session",
        )
        .await;
        sqlx::query(
            "INSERT INTO core_event_log (event_seq, session_id, turn_id, event_type, payload_json) \
             VALUES (0, 'session-recovery', 'turn-recovery', 'turn_started', '{}')",
        )
        .execute(&pool)
        .await
        .expect("interrupted turn row");

        let daemon = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
        let mut rx = daemon.event_log.subscribe();
        daemon
            .initialize_recovery_sequence()
            .await
            .expect("bootstrap sequence succeeds");
        let attention = next_attention(&mut rx).await;
        assert_eq!(
            attention,
            (
                "session-recovery".to_string(),
                AttentionClass::AgentFailed,
                "project-recovery".to_string(),
                "Recovery Project / Recovery Session".to_string(),
            )
        );
        assert_no_attention(&mut rx, Duration::from_millis(150)).await;

        let filter = crate::core::event_log::EventFilter {
            session_id: Some("session-recovery".into()),
            client_id: None,
            include_global: true,
        };
        let replayed = daemon.replay_from(0, &filter).await;
        assert!(
            replayed
                .iter()
                .any(|event| matches!(&event.payload, CoreEvent::TurnFailed { .. })),
            "recovery failure must remain replayable"
        );
        assert!(
            replayed
                .iter()
                .all(|event| !matches!(&event.payload, CoreEvent::AttentionNotification { .. })),
            "attention events must never be replayed"
        );
        let persisted_attention: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM core_event_log WHERE event_type = 'attention_notification'",
        )
        .fetch_one(&pool)
        .await
        .expect("count persisted attention");
        assert_eq!(persisted_attention, 0);

        let restarted = Arc::new(CoreDaemon::new(Some(pool.clone()), None, None));
        let mut restarted_rx = restarted.event_log.subscribe();
        restarted
            .initialize_recovery_sequence()
            .await
            .expect("restart bootstrap succeeds");
        assert_no_attention(&mut restarted_rx, Duration::from_millis(250)).await;
        assert_eq!(
            restarted.event_log.current_seq(),
            0,
            "a restart after terminal recovery must emit no attention"
        );
    }
}
