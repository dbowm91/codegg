//! Database row types and From conversions for session module.

use super::message;
use super::models::{PermissionEntry, Session, TodoItem};
use crate::error::StorageError;

#[derive(sqlx::FromRow)]
pub struct SessionRow {
    pub id: String,
    pub project_id: String,
    pub workspace_id: Option<String>,
    pub parent_id: Option<String>,
    pub slug: String,
    pub directory: String,
    pub title: String,
    pub version: String,
    pub share_url: Option<String>,
    pub summary_additions: Option<i64>,
    pub summary_deletions: Option<i64>,
    pub summary_files: Option<i64>,
    pub summary_diffs: Option<String>,
    pub revert: Option<String>,
    pub permission: Option<String>,
    pub tags: Option<String>,
    pub provider_connection_id: Option<String>,
    pub provider_connection_revision: Option<i64>,
    pub model_catalog_revision: Option<String>,
    pub selected_model_id: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    /// Durable `explicit` / `action` marker written at creation.
    pub origin: String,
    pub time_created: i64,
    pub time_updated: i64,
    pub time_compacting: Option<i64>,
    pub time_archived: Option<i64>,
    pub time_deleted: Option<i64>,
}

impl From<SessionRow> for Session {
    fn from(r: SessionRow) -> Self {
        let tags: Vec<String> = r
            .tags
            .and_then(|s| match serde_json::from_str(&s) {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::debug!(error = %e, "failed to parse session tags; using default");
                    None
                }
            })
            .unwrap_or_default();
        Self {
            id: r.id,
            project_id: r.project_id,
            workspace_id: r.workspace_id,
            parent_id: r.parent_id,
            slug: r.slug,
            directory: r.directory,
            title: r.title,
            version: r.version,
            share_url: r.share_url,
            summary_additions: r.summary_additions,
            summary_deletions: r.summary_deletions,
            summary_files: r.summary_files,
            summary_diffs: r
                .summary_diffs
                .and_then(|s| match serde_json::from_str(&s) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        tracing::debug!(error = %e, "failed to parse summary_diffs; skipping");
                        None
                    }
                }),
            revert: r.revert.and_then(|s| match serde_json::from_str(&s) {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::debug!(error = %e, "failed to parse revert; skipping");
                    None
                }
            }),
            permission: r.permission.and_then(|s| match serde_json::from_str(&s) {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::debug!(error = %e, "failed to parse permission; skipping");
                    None
                }
            }),
            tags,
            provider_connection_id: r.provider_connection_id,
            provider_connection_revision: r.provider_connection_revision.map(|v| v as u64),
            model_catalog_revision: r.model_catalog_revision,
            selected_model_id: r.selected_model_id,
            agent: r.agent,
            model: r.model,
            origin: super::models::SessionOrigin::from_stored(&r.origin),
            time_created: r.time_created,
            time_updated: r.time_updated,
            time_compacting: r.time_compacting,
            time_archived: r.time_archived,
            time_deleted: r.time_deleted,
        }
    }
}

#[derive(sqlx::FromRow)]
pub struct MessageRow {
    pub id: String,
    pub session_id: String,
    pub time_created: i64,
    pub time_updated: i64,
    pub data: String,
}

impl TryFrom<MessageRow> for message::Message {
    type Error = StorageError;

    fn try_from(r: MessageRow) -> Result<Self, Self::Error> {
        let data: message::MessageData =
            serde_json::from_str(&r.data).map_err(|e| StorageError::Database(e.to_string()))?;
        Ok(Self {
            id: r.id,
            session_id: r.session_id,
            time_created: r.time_created,
            time_updated: r.time_updated,
            data,
        })
    }
}

#[derive(sqlx::FromRow)]
pub struct PartRow {
    pub id: String,
    pub message_id: String,
    pub session_id: String,
    pub time_created: i64,
    pub time_updated: i64,
    pub data: String,
}

impl From<PartRow> for message::Part {
    fn from(r: PartRow) -> Self {
        Self {
            id: r.id,
            message_id: r.message_id,
            session_id: r.session_id,
            time_created: r.time_created,
            time_updated: r.time_updated,
            data: super::parse_json_field(&r.data),
        }
    }
}

#[derive(sqlx::FromRow)]
pub struct TodoRow {
    pub session_id: String,
    pub id: String,
    pub content: String,
    pub status: String,
    pub priority: String,
    pub blocker: Option<String>,
    pub plan_ref_json: Option<String>,
    pub plan_digest: Option<String>,
    pub position: i64,
    pub time_created: i64,
    pub time_updated: i64,
}

impl From<TodoRow> for TodoItem {
    fn from(r: TodoRow) -> Self {
        Self {
            session_id: r.session_id,
            id: Some(r.id),
            content: r.content,
            status: r.status,
            priority: r.priority,
            blocker: r.blocker,
            plan_ref_json: r.plan_ref_json,
            plan_digest: r.plan_digest,
            position: r.position,
            time_created: r.time_created,
            time_updated: r.time_updated,
        }
    }
}

#[derive(sqlx::FromRow)]
pub struct PermissionRow {
    pub project_id: String,
    pub time_created: i64,
    pub time_updated: i64,
    pub data: String,
}

impl From<PermissionRow> for PermissionEntry {
    fn from(r: PermissionRow) -> Self {
        Self {
            project_id: r.project_id,
            time_created: r.time_created,
            time_updated: r.time_updated,
            data: super::parse_json_field(&r.data),
        }
    }
}
