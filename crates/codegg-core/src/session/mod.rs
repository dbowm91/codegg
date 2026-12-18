//! Session management and persistence.

pub mod checkpoint;
pub mod continuation;
pub mod events;
pub mod human_shell_promotion;
pub mod legacy_resolution;
pub mod message;
pub mod qualified_model;
pub mod request_ledger;
pub mod schema;
pub mod selection_catalog;
pub mod skill_promotion;
pub mod state;
pub mod status;
pub mod user_prompt_queue;
pub mod working_directory;

pub mod import;
pub mod models;
pub mod row;
pub mod store;

use serde_json;
use tracing::warn;

pub use checkpoint::{compute_checksum, create_working_file, verify_file, CheckpointStore};
pub use continuation::{
    compute_payload_digest, continuation_event_id, ContinuationCheckpoint,
    ContinuationCheckpointPayload, ContinuationCheckpointStatus, ContinuationCheckpointStore,
    CONTINUATION_CHECKPOINT_MAX_DIAGNOSTIC_CHARS, CONTINUATION_CHECKPOINT_MAX_ID_LEN,
    CONTINUATION_CHECKPOINT_MAX_PAYLOAD_BYTES, CONTINUATION_CHECKPOINT_SCHEMA_VERSION,
    CONTINUATION_EVENT_ID_PREFIX, CONTINUATION_EVENT_MAX_ITEMS, CONTINUATION_EVENT_MAX_ITEM_CHARS,
};
pub use events::{
    AgentPlan, AgentPlanItem, ContextCompactedEvent, EventMeta, FileChangeKind, PlanItemStatus,
    SessionEvent, ToolRisk,
};
pub use human_shell_promotion::{
    HumanShellPromotionError, HumanShellPromotionRecord, HumanShellPromotionStatus,
    HumanShellPromotionStore, NewHumanShellPromotion, StageHumanShellPromotionOutcome,
    HUMAN_SHELL_PROMOTION_MAX_BYTES, HUMAN_SHELL_PROMOTION_MAX_PENDING,
    HUMAN_SHELL_PROMOTION_MAX_RETAINED_PER_SESSION, HUMAN_SHELL_PROMOTION_TTL_MS,
};
pub use models::{
    CreateSession, LegacyResolution, PermissionEntry, Session, SessionAnalytics, SessionOrigin,
    SessionSummaryProvider, TodoItem, TodoItemInput, UpdateSession, UsageRecord,
};
pub use request_ledger::{
    is_missing_table, RequestLedgerError, RequestLedgerHealth, TurnRequestAttempt,
    TurnRequestLedgerStore, TurnRequestOutcome, TurnRequestRecord,
    MAX_REQUEST_LEDGER_ROWS_PER_SESSION, REQUEST_LEDGER_MAX_BODY_BYTES,
};
pub use row::{MessageRow, PartRow, PermissionRow, SessionRow, TodoRow};
pub use skill_promotion::{
    SkillPromotionError, SkillPromotionKind, SkillPromotionRecord, SkillPromotionStore,
    SKILL_PROMOTION_MAX_PAYLOAD_BYTES, SKILL_PROMOTION_MAX_RECORDS_PER_WORKSPACE,
};
pub use state::TuiSessionState;
pub use store::{
    allocate_fork_title, escape_sql_like, generate_slug, normalize_archive_cause,
    ConfirmExistingEvent, EventStore, MessageStore, PartStore, PermissionStore, SessionPinRecord,
    SessionPinState, SessionStore, TodoStore, UsageStore, ARCHIVE_CAUSE_PROJECT_REMOVAL,
    ARCHIVE_CAUSE_USER,
};
pub use user_prompt_queue::{
    UserPromptQueueDeliveryClaim, UserPromptQueueDeliveryResolution, UserPromptQueueEntryRecord,
    UserPromptQueueError, UserPromptQueueLiveEntry, UserPromptQueueOwnerRecord,
    UserPromptQueueOwnership, UserPromptQueueStatus, UserPromptQueueStore,
    USER_PROMPT_QUEUE_MAX_ENTRY_BYTES, USER_PROMPT_QUEUE_MAX_PENDING,
    USER_PROMPT_QUEUE_MAX_RECONCILE, USER_PROMPT_QUEUE_MAX_RETAINED_PER_SESSION,
    USER_PROMPT_QUEUE_RENUMBER_BAND_OFFSET, USER_PROMPT_QUEUE_TTL_MS,
};
pub use working_directory::{
    SessionWorkingDirectory, SessionWorkingDirectoryError, SessionWorkingDirectoryStore,
};

const SESSION_COLUMNS: &str = r#"id, project_id, workspace_id, parent_id, slug, directory,
    title, version, share_url, summary_additions, summary_deletions,
    summary_files, summary_diffs, revert, permission, tags,
    provider_connection_id, provider_connection_revision, model_catalog_revision,
    selected_model_id, agent, model, origin,
    time_created, time_updated, time_compacting, time_archived, time_deleted"#;

const SESSION_COLUMNS_QUALIFIED: &str = r#"s.id, s.project_id, s.workspace_id, s.parent_id, s.slug, s.directory,
    s.title, s.version, s.share_url, s.summary_additions, s.summary_deletions,
    s.summary_files, s.summary_diffs, s.revert, s.permission, s.tags,
    s.provider_connection_id, s.provider_connection_revision, s.model_catalog_revision,
    s.selected_model_id, s.agent, s.model, s.origin,
    s.time_created, s.time_updated, s.time_compacting, s.time_archived, s.time_deleted"#;

const MESSAGE_QUERY: &str = r#"SELECT id, session_id, time_created, time_updated, data
    FROM message WHERE session_id = ?
    ORDER BY time_created ASC, id ASC"#;

const PART_QUERY: &str = r#"SELECT id, message_id, session_id, time_created, time_updated, data
    FROM part WHERE session_id = ?
    ORDER BY time_created ASC, id ASC"#;

pub(crate) fn parse_json_field(raw: &str) -> serde_json::Value {
    match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            let preview = if raw.len() > 100 {
                format!(
                    "{}...",
                    codegg_protocol::projection::limits::clip_str(raw, 100)
                )
            } else {
                raw.to_string()
            };
            warn!(
                "failed to parse JSON field (input preview: {}): {}",
                preview, e
            );
            serde_json::Value::Null
        }
    }
}

pub use import::redact_for_export;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_invalid_json_with_unicode_preview_does_not_panic() {
        let raw = format!("{}é", "x".repeat(99));

        assert_eq!(parse_json_field(&raw), serde_json::Value::Null);
    }
}
