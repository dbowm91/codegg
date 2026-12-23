//! Store implementations for session, todo, message, part, and permission.

use chrono::Utc;
use rand::RngCore;
use sqlx::{query_builder::QueryBuilder, SqlitePool};
use std::collections::HashMap;
use std::fmt::Display;
use uuid::Uuid;

use super::import::{validate_import_size, SessionImport};
use super::message;
use super::models::{
    CreateSession, PermissionEntry, Session, SessionAnalytics, SessionOrigin, TodoItem,
    TodoItemInput, UpdateSession, UsageRecord,
};
use super::row::{MessageRow, PartRow, SessionRow, TodoRow};
use super::{
    parse_json_field, MESSAGE_QUERY, PART_QUERY, SESSION_COLUMNS, SESSION_COLUMNS_QUALIFIED,
};
use crate::error::StorageError;
use crate::storage::immediate::begin_immediate;
use codegg_config::schema::SessionTemplate;

/// Row type returned by usage queries (id, session_id, provider, model,
/// input_tokens, output_tokens, cached_tokens, cost_usd, timestamp).
type UsageRow = (String, String, String, String, i64, i64, i64, f64, i64);
type TodoInsertValues = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
    i64,
    i64,
);

/// How many of the most recent messages a forked session inherits.
///
/// Bounded so a fork of a very long session cannot copy an unbounded
/// transcript. Truncation is from the oldest end: the fork keeps the recent
/// conversation it was branched from.
const FORK_MESSAGE_LIMIT: u32 = 5000;

pub fn escape_sql_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn listed_session(alias: &str) -> String {
    format!(
        "({alias}.origin <> 'action' \
         OR EXISTS (SELECT 1 FROM message WHERE message.session_id = {alias}.id) \
         OR EXISTS (SELECT 1 FROM user_prompt_queue_entry \
                    WHERE user_prompt_queue_entry.session_id = {alias}.id) \
         OR EXISTS (SELECT 1 FROM goal WHERE goal.session_id = {alias}.id) \
         OR EXISTS (SELECT 1 FROM session_share WHERE session_share.session_id = {alias}.id))"
    )
}

/// Archive causes persisted on the session row (ADR-0103 D3/D4).
///
/// `user` is the default for legacy rows and ordinary user archives;
/// `project_removal` identifies sessions hidden by removing a repository
/// from the repos panel, which a later repository re-add restores.
pub const ARCHIVE_CAUSE_USER: &str = "user";
pub const ARCHIVE_CAUSE_PROJECT_REMOVAL: &str = "project_removal";

pub fn normalize_archive_cause(cause: &str) -> &'static str {
    if cause == ARCHIVE_CAUSE_PROJECT_REMOVAL {
        ARCHIVE_CAUSE_PROJECT_REMOVAL
    } else {
        ARCHIVE_CAUSE_USER
    }
}

/// One ordered pin row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPinRecord {
    pub session_id: String,
    pub pin_order: i64,
    pub pinned_at: i64,
}

/// Result of toggling one session pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPinState {
    pub pinned: bool,
    pub pin_order: Option<i64>,
}

/// Choose the first unused incrementing fork title for a project.
///
/// The candidate is `<trimmed parent title> <n>` starting at `n = 1`, skipping
/// any title already used by a non-deleted session in the same project
/// (archived sessions included, ADR-0103 D5).
pub fn allocate_fork_title(parent_title: &str, existing_titles: &[String]) -> String {
    let base = parent_title.trim();
    let base = if base.is_empty() { "Session" } else { base };
    let mut n: u64 = 1;
    loop {
        let candidate = format!("{base} {n}");
        if !existing_titles.iter().any(|title| title == &candidate) {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

/// Remove one pin and compact the later pins inside an open transaction.
async fn remove_pin_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    session_id: &str,
) -> Result<(), StorageError> {
    let current: Option<i64> =
        sqlx::query_scalar("SELECT pin_order FROM session_pin WHERE session_id = ?")
            .bind(session_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_error)?;
    if let Some(order) = current {
        sqlx::query("DELETE FROM session_pin WHERE session_id = ?")
            .bind(session_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        sqlx::query("UPDATE session_pin SET pin_order = pin_order - 1 WHERE pin_order > ?")
            .bind(order)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
    }
    Ok(())
}

pub fn generate_slug(title: &Option<String>) -> String {
    title
        .as_ref()
        .map(|t| {
            t.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == ' ')
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join("-")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "untitled".to_string())
}

/// Default cap for unbounded session queries to avoid OOM on large catalogs.
/// Callers that need full scans (e.g. legacy imports) must paginate with
/// explicit `limit` + `offset` instead of relying on `None`.
pub const DEFAULT_SESSION_QUERY_LIMIT: i64 = 200;
/// Bound for per-session scans (children, events, tags) where a single
/// session/project is the scope.
pub const DEFAULT_PER_SESSION_LIMIT: i64 = 500;

/// Wrap a driver or codec failure as a database storage error.
fn db_error(error: impl Display) -> StorageError {
    StorageError::Database(error.to_string())
}

pub struct SessionStore {
    pool: SqlitePool,
}

impl SessionStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> SqlitePool {
        self.pool.clone()
    }

    pub async fn create(&self, input: CreateSession) -> Result<Session, StorageError> {
        self.create_with_origin(input, SessionOrigin::Explicit)
            .await
    }

    pub async fn create_with_origin(
        &self,
        input: CreateSession,
        origin: SessionOrigin,
    ) -> Result<Session, StorageError> {
        let id = Uuid::new_v4().to_string();
        self.create_with_id_and_origin(&id, input, origin).await
    }

    /// Create a session with a caller-supplied stable ID for compatibility
    /// imports. New interactive sessions should use [`Self::create`].
    pub async fn create_with_id(
        &self,
        id: &str,
        input: CreateSession,
    ) -> Result<Session, StorageError> {
        self.create_with_id_and_origin(id, input, SessionOrigin::Explicit)
            .await
    }

    pub async fn create_with_id_and_origin(
        &self,
        id: &str,
        input: CreateSession,
        origin: SessionOrigin,
    ) -> Result<Session, StorageError> {
        let slug = generate_slug(&input.title);
        let title = input.title.unwrap_or_else(|| "Untitled".to_string());
        let version = "1".to_string();
        let now = Utc::now().timestamp_millis();
        let tags = input.tags.unwrap_or_default();
        let tags_json = serde_json::to_string(&tags)
            .map_err(|e| StorageError::Database(format!("failed to serialize tags: {}", e)))?;

        // Ensure project exists before creating session (foreign key constraint)
        sqlx::query(
            r#"
            INSERT OR IGNORE INTO project (id, worktree, sandboxes, time_created, time_updated)
            VALUES (?, ?, '[]', ?, ?)
            "#,
        )
        .bind(&input.project_id)
        .bind(&input.directory)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        sqlx::query(
            r#"
            INSERT INTO session (
                id, project_id, workspace_id, parent_id, slug, directory,
                title, version, tags,
                provider_connection_id, provider_connection_revision,
                model_catalog_revision, selected_model_id,
                agent, model, origin,
                time_created, time_updated
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(id)
        .bind(&input.project_id)
        .bind(&input.workspace_id)
        .bind(&input.parent_id)
        .bind(&slug)
        .bind(&input.directory)
        .bind(&title)
        .bind(&version)
        .bind(&tags_json)
        .bind(input.provider_connection_id.as_deref())
        .bind(input.provider_connection_revision.map(|v| v as i64))
        .bind(input.model_catalog_revision.as_deref())
        .bind(input.selected_model_id.as_deref())
        .bind(input.agent.as_deref())
        .bind(input.model.as_deref())
        .bind(origin.as_str())
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(Session {
            id: id.to_string(),
            project_id: input.project_id,
            workspace_id: input.workspace_id,
            parent_id: input.parent_id,
            slug,
            directory: input.directory,
            title,
            version,
            tags,
            provider_connection_id: input.provider_connection_id,
            provider_connection_revision: input.provider_connection_revision,
            model_catalog_revision: input.model_catalog_revision,
            selected_model_id: input.selected_model_id,
            agent: input.agent,
            model: input.model,
            origin,
            time_created: now,
            time_updated: now,
            time_archived: None,
            share_url: None,
            summary_additions: None,
            summary_deletions: None,
            summary_files: None,
            summary_diffs: None,
            revert: None,
            permission: None,
            time_compacting: None,
            time_deleted: None,
        })
    }

    /// Atomically create a session and its canonical project/workspace
    /// binding. The compatibility `project_id`, `workspace_id`, and
    /// `directory` columns are written from the already-resolved context;
    /// none of them participates in resolving identity.
    pub async fn create_with_binding(
        &self,
        input: CreateSession,
        project_id: &crate::identity::ProjectId,
        workspace_id: &crate::workspace::WorkspaceId,
        source: &str,
        origin: SessionOrigin,
    ) -> Result<Session, StorageError> {
        if source.is_empty() || source.len() > 512 || source.chars().any(char::is_control) {
            return Err(StorageError::Database(
                "invalid session binding source".to_string(),
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;

        let binding: Option<(String, String)> = sqlx::query_as(
            "SELECT project_id, status FROM workspace_project_binding WHERE workspace_id = ?",
        )
        .bind(workspace_id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;

        match binding {
            Some((bound_project, status))
                if bound_project == project_id.as_str() && status == "resolved" => {}
            Some((_, status)) => {
                return Err(StorageError::Database(format!(
                    "workspace context is not resolved ({status})"
                )))
            }
            None => {
                return Err(StorageError::NotFound(format!(
                    "workspace {}",
                    workspace_id
                )))
            }
        }

        let id = Uuid::new_v4().to_string();
        let slug = generate_slug(&input.title);
        let title = input.title.unwrap_or_else(|| "Untitled".to_string());
        let version = "1".to_string();
        let now = Utc::now().timestamp_millis();
        let tags = input.tags.unwrap_or_default();
        let tags_json = serde_json::to_string(&tags)
            .map_err(|e| StorageError::Database(format!("failed to serialize tags: {e}")))?;

        sqlx::query(
            "INSERT OR IGNORE INTO project (id, worktree, sandboxes, time_created, time_updated) VALUES (?, ?, '[]', ?, ?)",
        )
        .bind(project_id.as_str())
        .bind(&input.directory)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            r#"INSERT INTO session (
                id, project_id, workspace_id, parent_id, slug, directory,
                title, version, tags, provider_connection_id,
                provider_connection_revision, model_catalog_revision,
                selected_model_id, agent, model, origin, time_created, time_updated
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id.as_str())
        .bind(workspace_id.as_str())
        .bind(&input.parent_id)
        .bind(&slug)
        .bind(&input.directory)
        .bind(&title)
        .bind(&version)
        .bind(&tags_json)
        .bind(input.provider_connection_id.as_deref())
        .bind(input.provider_connection_revision.map(|v| v as i64))
        .bind(input.model_catalog_revision.as_deref())
        .bind(input.selected_model_id.as_deref())
        .bind(input.agent.as_deref())
        .bind(input.model.as_deref())
        .bind(origin.as_str())
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            r#"INSERT INTO session_project_binding
               (session_id, project_id, workspace_id, status, source, revision,
                time_created, time_updated)
               VALUES (?, ?, ?, 'resolved', ?, 1, ?, ?)"#,
        )
        .bind(&id)
        .bind(project_id.as_str())
        .bind(workspace_id.as_str())
        .bind(source)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;

        Ok(Session {
            id,
            project_id: project_id.as_str().to_string(),
            workspace_id: Some(workspace_id.as_str().to_string()),
            parent_id: input.parent_id,
            slug,
            directory: input.directory,
            title,
            version,
            share_url: None,
            summary_additions: None,
            summary_deletions: None,
            summary_files: None,
            summary_diffs: None,
            revert: None,
            permission: None,
            tags,
            provider_connection_id: input.provider_connection_id,
            provider_connection_revision: input.provider_connection_revision,
            model_catalog_revision: input.model_catalog_revision,
            selected_model_id: input.selected_model_id,
            agent: input.agent,
            model: input.model,
            origin,
            time_created: now,
            time_updated: now,
            time_compacting: None,
            time_archived: None,
            time_deleted: None,
        })
    }

    pub async fn create_from_template(
        &self,
        template: &SessionTemplate,
        project_id: &str,
        directory: &str,
    ) -> Result<Session, StorageError> {
        let input = CreateSession {
            project_id: project_id.to_string(),
            directory: directory.to_string(),
            title: Some(template.name.clone()),
            parent_id: None,
            workspace_id: None,
            agent: template.agent.clone(),
            model: template.model.clone(),
            tags: template.tags.clone(),
            provider_connection_id: None,
            provider_connection_revision: None,
            model_catalog_revision: None,
            selected_model_id: None,
        };
        self.create(input).await
    }

    pub async fn get(&self, id: &str) -> Result<Option<Session>, StorageError> {
        sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT {} FROM session WHERE id = ? AND time_deleted IS NULL",
            SESSION_COLUMNS
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)
        .map(|row| row.map(|r| r.into()))
    }

    pub async fn list(&self, project_id: &str, limit: usize) -> Result<Vec<Session>, StorageError> {
        self.list_with_offset(project_id, limit, 0).await
    }

    /// List sessions through the canonical project binding rather than the
    /// historical path-valued `session.project_id` projection. A `Some`
    /// limit returns active sessions; `None` includes archived sessions.
    pub async fn list_by_canonical_project(
        &self,
        project_id: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Session>, StorageError> {
        let mut sql = format!(
            "SELECT {} FROM session s INNER JOIN session_project_binding b ON b.session_id = s.id WHERE b.project_id = ? AND b.status = 'resolved' AND s.time_deleted IS NULL AND {}",
            SESSION_COLUMNS_QUALIFIED,
            listed_session("s")
        );
        if limit.is_some() {
            sql.push_str(" AND s.time_archived IS NULL");
        }
        sql.push_str(" ORDER BY s.time_updated DESC");
        if limit.is_some() {
            sql.push_str(" LIMIT ?");
        }
        let query = sqlx::query_as::<_, SessionRow>(&sql).bind(project_id);
        let rows = if let Some(limit) = limit {
            query.bind(limit as i64).fetch_all(&self.pool).await
        } else {
            query.fetch_all(&self.pool).await
        }
        .map_err(db_error)?;
        Ok(rows.into_iter().map(|row| row.into()).collect())
    }

    pub async fn list_with_offset(
        &self,
        project_id: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Session>, StorageError> {
        sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT {} FROM session WHERE project_id = ? AND time_archived IS NULL AND time_deleted IS NULL AND {} ORDER BY time_updated DESC LIMIT ? OFFSET ?",
            SESSION_COLUMNS,
            listed_session("session")
        ))
        .bind(project_id)
        .bind(limit as i64)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn session_count(&self, project_id: &str) -> Result<usize, StorageError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM session WHERE project_id = ? AND time_archived IS NULL AND time_deleted IS NULL",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(count as usize)
    }

    pub async fn message_count(&self, session_id: &str) -> Result<usize, StorageError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM message WHERE session_id = ?")
            .bind(session_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(count as usize)
    }

    pub async fn message_counts(
        &self,
        session_ids: &[String],
    ) -> Result<HashMap<String, usize>, StorageError> {
        if session_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let placeholders: Vec<String> = session_ids.iter().map(|_| "?".to_string()).collect();
        let query = format!(
            "SELECT session_id, COUNT(*) as count FROM message WHERE session_id IN ({}) GROUP BY session_id",
            placeholders.join(", ")
        );
        let mut query_builder = sqlx::query_as::<_, (String, i64)>(&query);
        for id in session_ids {
            query_builder = query_builder.bind(id);
        }
        let rows: Vec<(String, i64)> = query_builder
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        let mut result = HashMap::new();
        for (session_id, count) in rows {
            result.insert(session_id, count as usize);
        }
        Ok(result)
    }

    pub async fn list_all(
        &self,
        project_id: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Session>, StorageError> {
        self.list_all_with_offset(project_id, limit, 0).await
    }

    /// List every non-deleted session in a catalog. This is intentionally
    /// separate from the project-scoped compatibility API and is used by
    /// bounded legacy database imports.
    pub async fn list_all_sessions(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<Session>, StorageError> {
        let capped = limit
            .map(|l| l as i64)
            .unwrap_or(DEFAULT_SESSION_QUERY_LIMIT);
        let sql = format!(
            "SELECT {} FROM session WHERE time_deleted IS NULL ORDER BY time_updated DESC LIMIT ?",
            SESSION_COLUMNS
        );
        let rows = sqlx::query_as::<_, SessionRow>(&sql)
            .bind(capped)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(rows.into_iter().map(|row| row.into()).collect())
    }

    pub async fn list_all_with_offset(
        &self,
        project_id: &str,
        limit: Option<usize>,
        offset: usize,
    ) -> Result<Vec<Session>, StorageError> {
        let capped = limit
            .map(|l| l as i64)
            .unwrap_or(DEFAULT_SESSION_QUERY_LIMIT);
        let sql = format!(
            "SELECT {} FROM session WHERE project_id = ? AND time_deleted IS NULL AND {} ORDER BY time_updated DESC LIMIT ? OFFSET ?",
            SESSION_COLUMNS,
            listed_session("session")
        );
        sqlx::query_as::<_, SessionRow>(&sql)
            .bind(project_id)
            .bind(capped)
            .bind(offset as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)
            .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn search(
        &self,
        project_id: &str,
        query: &str,
    ) -> Result<Vec<Session>, StorageError> {
        let escaped = escape_sql_like(query);
        let pattern = format!("%{}%", escaped);
        sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT {} FROM session WHERE project_id = ? AND (title LIKE ? OR slug LIKE ? OR directory LIKE ?) AND time_archived IS NULL AND time_deleted IS NULL AND {} ORDER BY time_updated DESC LIMIT ?",
            SESSION_COLUMNS,
            listed_session("session")
        ))
        .bind(project_id)
        .bind(&pattern)
        .bind(&pattern)
        .bind(&pattern)
        .bind(DEFAULT_SESSION_QUERY_LIMIT)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn search_all(
        &self,
        project_id: &str,
        query: &str,
    ) -> Result<Vec<Session>, StorageError> {
        let escaped = escape_sql_like(query);
        let pattern = format!("%{}%", escaped);
        sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT DISTINCT {} FROM session s LEFT JOIN message m ON s.id = m.session_id WHERE s.project_id = ? AND (s.title LIKE ? OR s.slug LIKE ? OR s.directory LIKE ? OR m.data LIKE ?) AND s.time_archived IS NULL AND s.time_deleted IS NULL AND {} ORDER BY s.time_updated DESC LIMIT ?",
            SESSION_COLUMNS_QUALIFIED,
            listed_session("s")
        ))
        .bind(project_id)
        .bind(&pattern)
        .bind(&pattern)
        .bind(&pattern)
        .bind(&pattern)
        .bind(DEFAULT_SESSION_QUERY_LIMIT)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn find_by_tag(
        &self,
        project_id: &str,
        tag: &str,
    ) -> Result<Vec<Session>, StorageError> {
        let escaped = escape_sql_like(tag);
        let pattern = format!("%\"{}%\"", escaped);
        sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT {} FROM session WHERE project_id = ? AND tags LIKE ? AND time_archived IS NULL AND time_deleted IS NULL AND {} ORDER BY time_updated DESC LIMIT ?",
            SESSION_COLUMNS,
            listed_session("session")
        ))
        .bind(project_id)
        .bind(&pattern)
        .bind(DEFAULT_SESSION_QUERY_LIMIT)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn all_tags(&self, project_id: &str) -> Result<Vec<String>, StorageError> {
        let sessions = sqlx::query_as::<_, SessionRow>(
            "SELECT id, tags FROM session WHERE project_id = ? AND tags IS NOT NULL AND time_archived IS NULL AND time_deleted IS NULL LIMIT 5000",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let mut tag_counts: HashMap<String, usize> = HashMap::new();
        for row in sessions {
            if let Some(tags_json) = row.tags {
                if let Ok(tags) = serde_json::from_str::<Vec<String>>(&tags_json) {
                    for t in tags {
                        *tag_counts.entry(t).or_insert(0) += 1;
                    }
                }
            }
        }
        let mut tags: Vec<_> = tag_counts.into_iter().collect();
        tags.sort_by_key(|b| std::cmp::Reverse(b.1));
        Ok(tags.into_iter().map(|(t, _)| t).collect())
    }

    pub async fn export_session(
        &self,
        session_id: &str,
    ) -> Result<serde_json::Value, StorageError> {
        let session = self
            .get(session_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("session {session_id}")))?;

        let messages = sqlx::query_as::<_, MessageRow>(
            r#"
            SELECT id, session_id, time_created, time_updated, data
            FROM message WHERE session_id = ?
            ORDER BY time_created ASC, id ASC
            "#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        let parts = sqlx::query_as::<_, PartRow>(
            r#"
            SELECT id, message_id, session_id, time_created, time_updated, data
            FROM part WHERE session_id = ?
            ORDER BY time_created ASC, id ASC
            "#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        let todos = sqlx::query_as::<_, TodoRow>(
            r#"
            SELECT session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position,
                   time_created, time_updated
            FROM todo WHERE session_id = ?
            ORDER BY position ASC
            "#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(serde_json::json!({
            "session": session,
            "messages": messages.iter().map(|m| {
                serde_json::json!({
                    "id": m.id,
                    "session_id": m.session_id,
                    "time_created": m.time_created,
                    "time_updated": m.time_updated,
                    "data": super::redact_for_export(parse_json_field(&m.data)),
                })
            }).collect::<Vec<_>>(),
            "parts": parts.iter().map(|p| {
                serde_json::json!({
                    "id": p.id,
                    "message_id": p.message_id,
                    "session_id": p.session_id,
                    "time_created": p.time_created,
                    "time_updated": p.time_updated,
                    "data": super::redact_for_export(parse_json_field(&p.data)),
                })
            }).collect::<Vec<_>>(),
            "todos": todos.iter().map(|t| {
                serde_json::json!({
                    "session_id": t.session_id,
                    "id": t.id,
                    "content": t.content,
                    "status": t.status,
                    "priority": t.priority,
                    "blocker": t.blocker,
                    "position": t.position,
                    "time_created": t.time_created,
                    "time_updated": t.time_updated,
                })
            }).collect::<Vec<_>>(),
        }))
    }

    pub async fn import_session(
        &self,
        data: serde_json::Value,
        new_project_id: Option<&str>,
    ) -> Result<Session, StorageError> {
        self.import_session_inner(data, new_project_id, None).await
    }

    /// Import a session and persist its canonical binding in the same
    /// transaction as the imported session and its contents.
    pub async fn import_session_with_binding(
        &self,
        data: serde_json::Value,
        new_project_id: Option<&str>,
        project_id: &crate::identity::ProjectId,
        workspace_id: &crate::workspace::WorkspaceId,
        source: &str,
    ) -> Result<Session, StorageError> {
        if source.is_empty() || source.len() > 512 || source.chars().any(char::is_control) {
            return Err(StorageError::Database(
                "invalid session binding source".to_string(),
            ));
        }
        self.import_session_inner(
            data,
            new_project_id,
            Some((project_id, workspace_id, source)),
        )
        .await
    }

    async fn import_session_inner(
        &self,
        data: serde_json::Value,
        new_project_id: Option<&str>,
        binding: Option<(
            &crate::identity::ProjectId,
            &crate::workspace::WorkspaceId,
            &str,
        )>,
    ) -> Result<Session, StorageError> {
        validate_import_size(&data)?;

        let import: SessionImport = serde::Deserialize::deserialize(data)
            .map_err(|e| StorageError::Import(format!("invalid import format: {}", e)))?;

        let id = Uuid::new_v4().to_string();
        let project_id = new_project_id
            .map(|s| s.to_string())
            .unwrap_or_else(|| import.session.project_id.unwrap_or_default());
        let title = import
            .session
            .title
            .unwrap_or_else(|| "Imported".to_string());
        let slug = generate_slug(&Some(title.clone()));
        let directory = import.session.directory.unwrap_or_default();
        let version = import.session.version.unwrap_or_else(|| "1".to_string());
        let now = chrono::Utc::now().timestamp_millis();

        let mut tx = self.pool.begin().await.map_err(db_error)?;

        sqlx::query(
            r#"
            INSERT INTO session (
                id, project_id, workspace_id, parent_id, slug, directory,
                title, version, time_created, time_updated
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&id)
        .bind(&project_id)
        .bind(&import.session.workspace_id)
        .bind::<Option<String>>(None)
        .bind(&slug)
        .bind(&directory)
        .bind(&title)
        .bind(&version)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;

        let mut id_map: HashMap<String, String> = HashMap::new();

        let msg_values: Vec<(String, String, i64, i64, String)> = import
            .messages
            .iter()
            .map(|msg| {
                let new_msg_id = Uuid::new_v4().to_string();
                if let Some(ref old_id) = msg.id {
                    id_map.insert(old_id.clone(), new_msg_id.clone());
                }
                let msg_data = serde_json::to_string(&msg.data).map_err(db_error)?;
                Ok::<_, StorageError>((
                    new_msg_id,
                    id.clone(),
                    msg.time_created.unwrap_or(now),
                    msg.time_updated.unwrap_or(now),
                    msg_data,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;

        if !msg_values.is_empty() {
            let mut msg_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT INTO message (id, session_id, time_created, time_updated, data) ",
            );
            msg_query.push_values(&msg_values, |mut b, val| {
                b.push_bind(&val.0)
                    .push_bind(&val.1)
                    .push_bind(val.2)
                    .push_bind(val.3)
                    .push_bind(&val.4);
            });
            msg_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        let part_values: Vec<(String, String, String, i64, i64, String)> = import
            .parts
            .iter()
            .map(|part| {
                let new_part_id = Uuid::new_v4().to_string();
                let old_msg_id = part.message_id.as_deref().unwrap_or_default();
                let new_msg_id = id_map
                    .get(old_msg_id)
                    .map(|s| s.as_str())
                    .unwrap_or(old_msg_id);
                let part_data = serde_json::to_string(&part.data).map_err(db_error)?;
                Ok::<_, StorageError>((
                    new_part_id,
                    new_msg_id.to_string(),
                    id.clone(),
                    part.time_created.unwrap_or(now),
                    part.time_updated.unwrap_or(now),
                    part_data,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;

        if !part_values.is_empty() {
            let mut part_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) ",
            );
            part_query.push_values(&part_values, |mut b, val| {
                b.push_bind(&val.0)
                    .push_bind(&val.1)
                    .push_bind(&val.2)
                    .push_bind(val.3)
                    .push_bind(val.4)
                    .push_bind(&val.5);
            });
            part_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        let todo_values: Vec<TodoInsertValues> = import
            .todos
            .iter()
            .enumerate()
            .map(|(i, todo)| {
                (
                    id.clone(),
                    todo.id.clone().unwrap_or_else(|| format!("legacy-{i}")),
                    todo.content.clone(),
                    todo.status.clone(),
                    todo.priority.clone(),
                    todo.blocker.clone(),
                    todo.plan_ref_json.clone(),
                    todo.plan_digest.clone(),
                    i as i64,
                    todo.time_created.unwrap_or(now),
                    todo.time_updated.unwrap_or(now),
                )
            })
            .collect();

        if !todo_values.is_empty() {
            let mut todo_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT INTO todo (session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position, time_created, time_updated) ",
            );
            todo_query.push_values(&todo_values, |mut b, val| {
                b.push_bind(&val.0)
                    .push_bind(&val.1)
                    .push_bind(&val.2)
                    .push_bind(&val.3)
                    .push_bind(&val.4)
                    .push_bind(&val.5)
                    .push_bind(&val.6)
                    .push_bind(&val.7)
                    .push_bind(val.8)
                    .push_bind(val.9)
                    .push_bind(val.10);
            });
            todo_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        if let Some((canonical_project_id, canonical_workspace_id, source)) = binding {
            let workspace_binding: Option<(String, String)> = sqlx::query_as(
                "SELECT project_id, status FROM workspace_project_binding WHERE workspace_id = ?",
            )
            .bind(canonical_workspace_id.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
            match workspace_binding {
                Some((bound_project, status))
                    if bound_project == canonical_project_id.as_str() && status == "resolved" => {}
                Some((_, status)) => {
                    return Err(StorageError::Database(format!(
                        "workspace context is not resolved ({status})"
                    )))
                }
                None => {
                    return Err(StorageError::NotFound(format!(
                        "workspace {}",
                        canonical_workspace_id
                    )))
                }
            }
            sqlx::query(
                r#"INSERT INTO session_project_binding
                   (session_id, project_id, workspace_id, status, source, revision,
                    time_created, time_updated)
                   VALUES (?, ?, ?, 'resolved', ?, 1, ?, ?)"#,
            )
            .bind(&id)
            .bind(canonical_project_id.as_str())
            .bind(canonical_workspace_id.as_str())
            .bind(source)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        }

        tx.commit().await.map_err(db_error)?;

        Ok(Session {
            id,
            project_id,
            workspace_id: import.session.workspace_id,
            parent_id: None,
            slug,
            directory,
            title,
            version,
            share_url: None,
            summary_additions: None,
            summary_deletions: None,
            summary_files: None,
            summary_diffs: None,
            revert: None,
            permission: None,
            tags: Vec::new(),
            provider_connection_id: None,
            provider_connection_revision: None,
            model_catalog_revision: None,
            selected_model_id: None,
            agent: None,
            model: None,
            origin: SessionOrigin::Explicit,
            time_created: now,
            time_updated: now,
            time_compacting: None,
            time_archived: None,
            time_deleted: None,
        })
    }

    pub async fn update(&self, id: &str, input: UpdateSession) -> Result<Session, StorageError> {
        let now = Utc::now().timestamp_millis();

        // Selection columns use a double-Option encoding so callers can
        // explicitly clear them: `None` = no change, `Some(None)` = clear,
        // `Some(Some(v))` = set.
        let conn_id = input
            .provider_connection_id
            .as_ref()
            .map(|inner| inner.as_deref());
        let conn_revision = input
            .provider_connection_revision
            .as_ref()
            .map(|inner| inner.map(|v| v as i64));
        let catalog_revision = input
            .model_catalog_revision
            .as_ref()
            .map(|inner| inner.as_deref());
        let model_id = input
            .selected_model_id
            .as_ref()
            .map(|inner| inner.as_deref());

        // A title change renames the session, so the derived slug moves
        // with it (auto-title and manual rename share this path).
        // `None` title = no change, hence no slug change either.
        let slug = input
            .title
            .as_ref()
            .map(|t| generate_slug(&Some(t.clone())));

        let result = sqlx::query_as::<_, SessionRow>(
            r#"
            UPDATE session SET
                time_updated = ?,
                title = COALESCE(?, title),
                slug = COALESCE(?, slug),
                share_url = COALESCE(?, share_url),
                summary_additions = COALESCE(?, summary_additions),
                summary_deletions = COALESCE(?, summary_deletions),
                summary_files = COALESCE(?, summary_files),
                summary_diffs = COALESCE(?, summary_diffs),
                revert = COALESCE(?, revert),
                permission = COALESCE(?, permission),
                tags = COALESCE(?, tags),
                time_compacting = COALESCE(?, time_compacting),
                time_archived = COALESCE(?, time_archived),
                provider_connection_id = COALESCE(?, provider_connection_id),
                provider_connection_revision = COALESCE(?, provider_connection_revision),
                model_catalog_revision = COALESCE(?, model_catalog_revision),
                selected_model_id = COALESCE(?, selected_model_id)
            WHERE id = ?
            RETURNING *
            "#,
        )
        .bind(now)
        .bind(&input.title)
        .bind(slug)
        .bind(&input.share_url)
        .bind(input.summary_additions)
        .bind(input.summary_deletions)
        .bind(input.summary_files)
        .bind(input.summary_diffs.as_ref().map(|v| v.to_string()))
        .bind(input.revert.as_ref().map(|v| v.to_string()))
        .bind(input.permission.as_ref().map(|v| v.to_string()))
        .bind(
            input
                .tags
                .as_ref()
                .and_then(|v| match serde_json::to_string(v) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        tracing::debug!(error = %e, "failed to serialize session tags; binding NULL");
                        None
                    }
                }),
        )
        .bind(input.time_compacting)
        .bind(input.time_archived)
        .bind(conn_id)
        .bind(conn_revision)
        .bind(catalog_revision)
        .bind(model_id)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(result.into())
    }

    pub async fn delete(&self, id: &str) -> Result<(), StorageError> {
        self.soft_delete(id).await?;
        Ok(())
    }

    pub async fn soft_delete(&self, id: &str) -> Result<Session, StorageError> {
        let now = Utc::now().timestamp_millis();
        let mut tx = self.pool.begin().await.map_err(db_error)?;

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET time_deleted = ?, time_updated = ? WHERE id = ? RETURNING *",
        )
        .bind(now)
        .bind(now)
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;

        // ADR-0103 D4: deleting a session permanently removes its pin and
        // compacts the later pins so the stack stays dense.
        remove_pin_in_tx(&mut tx, id).await?;
        tx.commit().await.map_err(db_error)?;

        Ok(result.into())
    }

    pub async fn restore(&self, id: &str) -> Result<Session, StorageError> {
        let now = Utc::now().timestamp_millis();

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET time_deleted = NULL, time_updated = ? WHERE id = ? RETURNING *",
        )
        .bind(now)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(result.into())
    }

    pub async fn list_deleted(&self, project_id: &str) -> Result<Vec<Session>, StorageError> {
        sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT {} FROM session WHERE project_id = ? AND time_deleted IS NOT NULL ORDER BY time_deleted DESC",
            SESSION_COLUMNS
        ))
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn set_tags(&self, id: &str, tags: Vec<String>) -> Result<Session, StorageError> {
        let tags_json = serde_json::to_string(&tags)
            .map_err(|e| StorageError::Database(format!("failed to serialize tags: {}", e)))?;
        let now = Utc::now().timestamp_millis();

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET time_updated = ?, tags = ? WHERE id = ? RETURNING *",
        )
        .bind(now)
        .bind(&tags_json)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(result.into())
    }

    /// Copy a session and its transcript into a new child session.
    ///
    /// The transcript is bounded to the most recent `FORK_MESSAGE_LIMIT`
    /// messages, kept in chronological order. A fork exists to branch from
    /// where the session is *now*, so the retained window must be the newest
    /// one: ordering ascending before the `LIMIT` silently keeps the oldest
    /// messages and drops the recent turn a fork was made to branch from.
    ///
    /// Move a session to a different workspace root.
    ///
    /// A fork launched into a new checkout must leave the parent's
    /// workspace behind. The *canonical* binding lives in
    /// `session_project_binding`; this updates the session row's own
    /// `project_id`, `workspace_id` and `directory` projection so the two
    /// agree.
    ///
    /// The project moves with the workspace: a fork inherits the parent's
    /// project when it is copied, and a launch that places the fork in
    /// another project's checkout must not leave the session row pointing
    /// at the parent's project while its canonical binding points at the
    /// launch's.
    ///
    /// A read-then-write path: the session is read to confirm it exists
    /// and to learn its previous workspace, and the decision is written
    /// on the strength of that read. The transaction is therefore
    /// immediate, not deferred — a deferred transaction takes no lock at
    /// `BEGIN`, and the first `UPDATE` would have to upgrade a shared
    /// read lock, which SQLite refuses without waiting.
    pub async fn rebind_workspace(
        &self,
        session_id: &str,
        project_id: &crate::identity::ProjectId,
        workspace_id: &crate::workspace::WorkspaceId,
        directory: &str,
    ) -> Result<(), StorageError> {
        if directory.is_empty() {
            return Err(StorageError::Database(
                "a session workspace rebind needs a directory".to_string(),
            ));
        }
        let mut tx = crate::storage::immediate::ImmediateWrite::begin(&self.pool)
            .await
            .map_err(db_error)?;
        let existing: Option<(String, String)> =
            sqlx::query_as("SELECT project_id, workspace_id FROM session WHERE id = ?")
                .bind(session_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(db_error)?;
        let Some((previous_project, previous_workspace)) = existing else {
            return Err(StorageError::NotFound(format!("session {session_id}")));
        };
        if previous_workspace == workspace_id.as_str() && previous_project == project_id.as_str() {
            tx.commit().await.map_err(db_error)?;
            return Ok(());
        }
        let now = Utc::now().timestamp_millis();
        sqlx::query(
            "UPDATE session SET project_id = ?, workspace_id = ?, directory = ?, time_updated = ? WHERE id = ?",
        )
        .bind(project_id.as_str())
        .bind(workspace_id.as_str())
        .bind(directory)
        .bind(now)
        .bind(session_id)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    /// Only parts belonging to a copied message are carried over. `part`
    /// references `message` by foreign key, so copying an orphan part would
    /// fail the constraint and lose the whole fork.
    pub async fn fork(&self, id: &str) -> Result<Session, StorageError> {
        let child_id = Uuid::new_v4().to_string();
        self.fork_as(id, &child_id).await
    }

    pub async fn ensure_delegated_child(
        &self,
        parent_id: &str,
        child_id: &str,
    ) -> Result<Session, StorageError> {
        if let Some(existing) = self.get(child_id).await? {
            if existing.parent_id.as_deref() != Some(parent_id) {
                return Err(StorageError::Conflict(format!(
                    "session {child_id} already exists and is not a child of {parent_id}"
                )));
            }
            return Ok(existing);
        }
        let parent = self
            .get(parent_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("session {parent_id}")))?;
        let input = CreateSession {
            project_id: parent.project_id.clone(),
            directory: parent.directory.clone(),
            title: Some(format!("{} (subagent)", parent.title)),
            parent_id: Some(parent_id.to_string()),
            workspace_id: parent.workspace_id.clone(),
            agent: None,
            model: None,
            tags: Some(parent.tags.clone()),
            provider_connection_id: None,
            provider_connection_revision: None,
            model_catalog_revision: None,
            selected_model_id: None,
        };
        match self
            .create_with_id_and_origin(child_id, input, SessionOrigin::Explicit)
            .await
        {
            Ok(session) => Ok(session),
            Err(StorageError::Conflict(_)) => {
                let existing = self.get(child_id).await?.ok_or_else(|| {
                    StorageError::Conflict(format!("session {child_id} disappeared while created"))
                })?;
                if existing.parent_id.as_deref() == Some(parent_id) {
                    Ok(existing)
                } else {
                    Err(StorageError::Conflict(format!(
                        "session {child_id} already exists and is not a child of {parent_id}"
                    )))
                }
            }
            Err(error) => Err(error),
        }
    }

    /// Fork a session under a caller-chosen child id, converging if that
    /// child already exists.
    ///
    /// A launch derives the child's id from the launch, so a retry
    /// — or a resume after a crash between the fork and the launch
    /// record's advance — finds the child the first attempt made instead
    /// of forking a second time. A child that already exists is returned
    /// as it is, provided it is a fork of the same parent; a child id
    /// that belongs to a *different* parent is a conflict, not a
    /// convergence.
    pub async fn fork_as(&self, id: &str, child_id: &str) -> Result<Session, StorageError> {
        if let Some(existing) = self.get(child_id).await? {
            if existing.parent_id.as_deref() != Some(id) {
                return Err(StorageError::Conflict(format!(
                    "session {child_id} already exists and is not a fork of {id}"
                )));
            }
            return Ok(existing);
        }

        let parent = self
            .get(id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("session {id}")))?;

        let child_id = child_id.to_string();
        let version = "1".to_string();
        let now = Utc::now().timestamp_millis();

        let mut tx = self.pool.begin().await.map_err(db_error)?;

        // Acquire the write lock before allocating a title so two concurrent
        // forks against the same project serialize and pick distinct names.
        sqlx::query("UPDATE session SET time_updated = time_updated WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;

        let existing_titles: Vec<String> = sqlx::query_scalar(
            "SELECT title FROM session WHERE project_id = ? AND time_deleted IS NULL",
        )
        .bind(&parent.project_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        let title = allocate_fork_title(&parent.title, &existing_titles);
        let slug = generate_slug(&Some(title.clone()));

        sqlx::query(
            r#"
            INSERT INTO session (
                id, project_id, workspace_id, parent_id, slug, directory,
                title, version, time_created, time_updated, tags
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&child_id)
        .bind(&parent.project_id)
        .bind(&parent.workspace_id)
        .bind(id)
        .bind(&slug)
        .bind(&parent.directory)
        .bind(&title)
        .bind(&version)
        .bind(now)
        .bind(now)
        .bind(serde_json::to_string(&parent.tags).unwrap_or_else(|_| "[]".to_string()))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;

        let msgs = sqlx::query_as::<_, MessageRow>(
            r#"
            SELECT id, session_id, time_created, time_updated, data FROM (
                SELECT id, session_id, time_created, time_updated, data
                FROM message WHERE session_id = ?
                ORDER BY time_created DESC, id DESC
                LIMIT ?
            )
            ORDER BY time_created ASC, id ASC
            "#,
        )
        .bind(id)
        .bind(i64::from(FORK_MESSAGE_LIMIT))
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;

        let mut id_map: HashMap<String, String> = HashMap::new();
        let mut msg_values: Vec<(String, String, i64, i64, String)> = Vec::new();

        for msg in &msgs {
            let new_msg_id = Uuid::new_v4().to_string();
            id_map.insert(msg.id.clone(), new_msg_id.clone());
            let redacted_data =
                serde_json::to_string(&super::redact_for_export(parse_json_field(&msg.data)))
                    .unwrap_or_else(|_| msg.data.clone());
            msg_values.push((
                new_msg_id,
                child_id.clone(),
                msg.time_created,
                msg.time_updated,
                redacted_data,
            ));
        }

        if !msg_values.is_empty() {
            let mut msg_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT INTO message (id, session_id, time_created, time_updated, data) ",
            );
            msg_query.push_values(&msg_values, |mut b, val| {
                b.push_bind(&val.0)
                    .push_bind(&val.1)
                    .push_bind(val.2)
                    .push_bind(val.3)
                    .push_bind(&val.4);
            });
            msg_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        let parts = sqlx::query_as::<_, PartRow>(
            r#"
            SELECT id, message_id, session_id, time_created, time_updated, data
            FROM part WHERE session_id = ?
            ORDER BY time_created ASC, id ASC
            "#,
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;

        let mut part_values: Vec<(String, String, String, i64, i64, String)> = Vec::new();
        for part in &parts {
            // A part whose message fell outside the retained window must not be
            // carried over: `part.message_id` is a foreign key.
            let Some(new_msg_id) = id_map.get(&part.message_id) else {
                continue;
            };
            let new_part_id = Uuid::new_v4().to_string();
            let redacted_data =
                serde_json::to_string(&super::redact_for_export(parse_json_field(&part.data)))
                    .unwrap_or_else(|_| part.data.clone());
            part_values.push((
                new_part_id,
                new_msg_id.clone(),
                child_id.clone(),
                part.time_created,
                part.time_updated,
                redacted_data,
            ));
        }

        if !part_values.is_empty() {
            let mut part_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) ",
            );
            part_query.push_values(&part_values, |mut b, val| {
                b.push_bind(&val.0)
                    .push_bind(&val.1)
                    .push_bind(&val.2)
                    .push_bind(val.3)
                    .push_bind(val.4)
                    .push_bind(&val.5);
            });
            part_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        let todos = sqlx::query_as::<_, TodoRow>(
            r#"
            SELECT session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position,
                   time_created, time_updated
            FROM todo WHERE session_id = ?
            ORDER BY position ASC
            "#,
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;

        let mut todo_values: Vec<TodoInsertValues> = Vec::new();
        for todo in &todos {
            todo_values.push((
                child_id.clone(),
                todo.id.clone(),
                todo.content.clone(),
                todo.status.clone(),
                todo.priority.clone(),
                todo.blocker.clone(),
                todo.plan_ref_json.clone(),
                todo.plan_digest.clone(),
                todo.position,
                todo.time_created,
                todo.time_updated,
            ));
        }

        if !todo_values.is_empty() {
            let mut todo_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT INTO todo (session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position, time_created, time_updated) ",
            );
            todo_query.push_values(&todo_values, |mut b, val| {
                b.push_bind(&val.0)
                    .push_bind(&val.1)
                    .push_bind(&val.2)
                    .push_bind(&val.3)
                    .push_bind(&val.4)
                    .push_bind(&val.5)
                    .push_bind(&val.6)
                    .push_bind(&val.7)
                    .push_bind(val.8)
                    .push_bind(val.9)
                    .push_bind(val.10);
            });
            todo_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        tx.commit().await.map_err(db_error)?;

        Ok(Session {
            id: child_id.clone(),
            project_id: parent.project_id,
            workspace_id: parent.workspace_id,
            parent_id: Some(id.to_string()),
            slug,
            directory: parent.directory,
            title,
            version,
            share_url: None,
            summary_additions: None,
            summary_deletions: None,
            summary_files: None,
            summary_diffs: None,
            revert: None,
            permission: None,
            tags: parent.tags,
            provider_connection_id: parent.provider_connection_id,
            provider_connection_revision: parent.provider_connection_revision,
            model_catalog_revision: parent.model_catalog_revision,
            selected_model_id: parent.selected_model_id,
            agent: parent.agent.clone(),
            model: parent.model.clone(),
            origin: SessionOrigin::Explicit,
            time_created: now,
            time_updated: now,
            time_compacting: None,
            time_archived: None,
            time_deleted: None,
        })
    }

    pub async fn archive(&self, id: &str) -> Result<Session, StorageError> {
        self.archive_with_cause(id, ARCHIVE_CAUSE_USER).await
    }

    /// Archive one session, recording why. A user archive and a
    /// project-removal archive are distinct so a later repository restore
    /// unarchives only the rows the removal hid.
    pub async fn archive_with_cause(&self, id: &str, cause: &str) -> Result<Session, StorageError> {
        let now = Utc::now().timestamp_millis();
        let cause = normalize_archive_cause(cause);

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET time_archived = ?, archive_cause = ?, time_updated = ? WHERE id = ? RETURNING *",
        )
        .bind(now)
        .bind(cause)
        .bind(now)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(result.into())
    }

    pub async fn unarchive(&self, id: &str) -> Result<Session, StorageError> {
        let now = Utc::now().timestamp_millis();

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET time_archived = NULL, archive_cause = 'user', time_updated = ? WHERE id = ? RETURNING *",
        )
        .bind(now)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(result.into())
    }

    /// Read the archive cause recorded for one session. Legacy rows default to
    /// `user`.
    pub async fn archive_cause(&self, id: &str) -> Result<Option<String>, StorageError> {
        sqlx::query_scalar("SELECT archive_cause FROM session WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)
    }

    /// Pin or unpin one session as a stack operation. Appending assigns the
    /// next dense order; unpinning compacts later pins only. The transaction
    /// serializes concurrent pin toggles.
    pub async fn toggle_pin(&self, id: &str) -> Result<SessionPinState, StorageError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM session WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
        if exists.is_none() {
            return Err(StorageError::NotFound(format!("session {id}")));
        }
        let current: Option<i64> =
            sqlx::query_scalar("SELECT pin_order FROM session_pin WHERE session_id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        let state = if let Some(order) = current {
            sqlx::query("DELETE FROM session_pin WHERE session_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            sqlx::query("UPDATE session_pin SET pin_order = pin_order - 1 WHERE pin_order > ?")
                .bind(order)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            SessionPinState {
                pinned: false,
                pin_order: None,
            }
        } else {
            let next: i64 =
                sqlx::query_scalar("SELECT COALESCE(MAX(pin_order), -1) + 1 FROM session_pin")
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db_error)?;
            sqlx::query(
                "INSERT INTO session_pin (session_id, pin_order, pinned_at) VALUES (?, ?, ?)",
            )
            .bind(id)
            .bind(next)
            .bind(Utc::now().timestamp_millis())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            SessionPinState {
                pinned: true,
                pin_order: Some(next),
            }
        };
        tx.commit().await.map_err(db_error)?;
        Ok(state)
    }

    /// All pin rows in stack order (including pins whose session is archived).
    pub async fn list_pins(&self) -> Result<Vec<SessionPinRecord>, StorageError> {
        sqlx::query_as::<_, (String, i64, i64)>(
            "SELECT session_id, pin_order, pinned_at FROM session_pin ORDER BY pin_order ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| {
            rows.into_iter()
                .map(|(session_id, pin_order, pinned_at)| SessionPinRecord {
                    session_id,
                    pin_order,
                    pinned_at,
                })
                .collect()
        })
    }

    pub async fn set_share_url(&self, id: &str, url: &str) -> Result<Session, StorageError> {
        let now = Utc::now().timestamp_millis();

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET share_url = ?, time_updated = ? WHERE id = ? RETURNING *",
        )
        .bind(url)
        .bind(now)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(result.into())
    }

    pub async fn children(&self, id: &str) -> Result<Vec<Session>, StorageError> {
        sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT {} FROM session WHERE parent_id = ? AND time_deleted IS NULL ORDER BY time_created ASC LIMIT ?",
            SESSION_COLUMNS
        ))
        .bind(id)
        .bind(DEFAULT_PER_SESSION_LIMIT)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn revert_to_message(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> Result<Session, StorageError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;

        let msgs = sqlx::query_as::<_, MessageRow>(
            r#"
            SELECT id, session_id, time_created, time_updated, data
            FROM message WHERE session_id = ?
            ORDER BY time_created ASC, id ASC
            "#,
        )
        .bind(session_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;

        let pivot = msgs
            .iter()
            .position(|m| m.id == message_id)
            .ok_or_else(|| {
                StorageError::NotFound(format!("message {message_id} in session {session_id}"))
            })?;

        let to_delete: Vec<&MessageRow> = msgs.iter().skip(pivot + 1).collect();
        let removed = to_delete.len();
        let msg_ids: Vec<String> = to_delete.iter().map(|m| m.id.clone()).collect();

        let mut saved_messages = Vec::new();

        if !msg_ids.is_empty() {
            let placeholders: Vec<String> = msg_ids.iter().map(|_| "?".to_string()).collect();
            let in_clause = placeholders.join(",");
            let all_parts_query = format!(
                "SELECT id, message_id, session_id, time_created, time_updated, data FROM part WHERE message_id IN ({}) ORDER BY time_created ASC, id ASC",
                in_clause
            );
            let mut query_builder = sqlx::query_as::<_, PartRow>(&all_parts_query);
            for id in &msg_ids {
                query_builder = query_builder.bind(id);
            }
            let all_parts = query_builder.fetch_all(&mut *tx).await.map_err(db_error)?;

            let mut parts_by_msg: std::collections::HashMap<String, Vec<PartRow>> =
                std::collections::HashMap::new();
            for part in all_parts {
                parts_by_msg
                    .entry(part.message_id.clone())
                    .or_default()
                    .push(part);
            }

            for msg_row in &to_delete {
                let parts = parts_by_msg.get(&msg_row.id);
                let saved_parts: Vec<serde_json::Value> = parts
                    .map(|parts| {
                        parts
                            .iter()
                            .map(|p| {
                                serde_json::json!({
                                    "id": p.id,
                                    "message_id": p.message_id,
                                    "time_created": p.time_created,
                                    "time_updated": p.time_updated,
                                    "data": parse_json_field(&p.data),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                saved_messages.push(serde_json::json!({
                    "id": msg_row.id,
                    "time_created": msg_row.time_created,
                    "time_updated": msg_row.time_updated,
                    "data": parse_json_field(&msg_row.data),
                    "parts": saved_parts,
                }));
            }

            let delete_parts_query =
                format!("DELETE FROM part WHERE message_id IN ({})", in_clause);
            let mut query_builder = sqlx::query(&delete_parts_query);
            for id in &msg_ids {
                query_builder = query_builder.bind(id);
            }
            query_builder.execute(&mut *tx).await.map_err(db_error)?;
        }

        if !to_delete.is_empty() {
            let delete_msg_query = format!(
                "DELETE FROM message WHERE id IN ({})",
                to_delete.iter().map(|_| "?").collect::<Vec<_>>().join(",")
            );
            let mut query_builder = sqlx::query(&delete_msg_query);
            for msg_row in &to_delete {
                query_builder = query_builder.bind(&msg_row.id);
            }
            query_builder.execute(&mut *tx).await.map_err(db_error)?;
        }

        let revert_info = serde_json::json!({
            "reverted_at": chrono::Utc::now().timestamp_millis(),
            "to_message": message_id,
            "removed_count": removed,
            "messages": saved_messages,
        });

        let now = Utc::now().timestamp_millis();
        let revert_json = serde_json::to_string(&revert_info).map_err(|e| {
            StorageError::Database(format!("failed to serialize revert info: {}", e))
        })?;
        sqlx::query(
            r#"
            UPDATE session SET
                time_updated = ?,
                revert = ?
            WHERE id = ?
            "#,
        )
        .bind(now)
        .bind(revert_json)
        .bind(session_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;

        tx.commit().await.map_err(db_error)?;

        self.get(session_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("session {session_id}")))
    }

    pub async fn generate_summary(
        &self,
        provider: &impl super::models::SessionSummaryProvider,
        session_id: &str,
    ) -> Result<Session, StorageError> {
        let convo = self.get_conversation_text(session_id).await?;
        let summary =
            provider
                .generate_summary(&convo)
                .await
                .map_err(|e| StorageError::LlmOperation {
                    operation: "generate_summary".to_string(),
                    message: e.to_string(),
                })?;

        let update = UpdateSession {
            title: None,
            share_url: None,
            summary_additions: None,
            summary_deletions: None,
            summary_files: None,
            summary_diffs: Some(serde_json::json!({ "text": summary })),
            revert: None,
            permission: None,
            tags: None,
            time_compacting: None,
            time_archived: None,
            provider_connection_id: None,
            provider_connection_revision: None,
            model_catalog_revision: None,
            selected_model_id: None,
        };

        self.update(session_id, update).await
    }

    pub async fn generate_title(
        &self,
        provider: &impl super::models::SessionSummaryProvider,
        session_id: &str,
    ) -> Result<Session, StorageError> {
        let convo = self.get_conversation_text(session_id).await?;
        let title =
            provider
                .generate_title(&convo)
                .await
                .map_err(|e| StorageError::LlmOperation {
                    operation: "generate_title".to_string(),
                    message: e.to_string(),
                })?;

        let update = UpdateSession {
            title: Some(title),
            share_url: None,
            summary_additions: None,
            summary_deletions: None,
            summary_files: None,
            summary_diffs: None,
            revert: None,
            permission: None,
            tags: None,
            time_compacting: None,
            time_archived: None,
            provider_connection_id: None,
            provider_connection_revision: None,
            model_catalog_revision: None,
            selected_model_id: None,
        };

        self.update(session_id, update).await
    }

    async fn get_conversation_text(&self, session_id: &str) -> Result<String, StorageError> {
        let msgs = sqlx::query_as::<_, MessageRow>(
            r#"
            SELECT id, session_id, time_created, time_updated, data
            FROM message WHERE session_id = ?
            ORDER BY time_created ASC, id ASC
            "#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        let mut result = String::new();
        for msg in &msgs {
            if let Ok(data) = serde_json::from_str::<message::MessageData>(&msg.data) {
                for part in &data.parts {
                    if let message::PartData::Text { text } = &part.data {
                        if !result.is_empty() {
                            result.push('\n');
                        }
                        result.push_str(text);
                    }
                }
            }
        }

        Ok(result)
    }

    pub async fn share_session(&self, session_id: &str) -> Result<Session, StorageError> {
        const DEFAULT_SHARE_DURATION_DAYS: i64 = 7;
        let share_duration_days = match std::env::var("CODEGG_SHARE_DURATION_DAYS") {
            Ok(s) => match s.parse() {
                Ok(v) => v,
                Err(e) => {
                    tracing::debug!(error = %e, "invalid CODEGG_SHARE_DURATION_DAYS; using default");
                    DEFAULT_SHARE_DURATION_DAYS
                }
            },
            Err(_) => DEFAULT_SHARE_DURATION_DAYS,
        };

        let now = Utc::now().timestamp_millis();
        let share_expires_at = now + (share_duration_days * 24 * 60 * 60 * 1000);

        let mut token_bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut token_bytes);
        let token = base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            token_bytes,
        );

        let share_id = uuid::Uuid::new_v4().to_string();
        let url = format!("codegg://share/{token}");

        let mut tx = self.pool.begin().await.map_err(db_error)?;

        sqlx::query(
            r#"
            INSERT INTO session_share (session_id, id, secret, url, share_expires_at, time_created, time_updated)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(session_id) DO UPDATE SET
                id = excluded.id,
                secret = excluded.secret,
                url = excluded.url,
                share_expires_at = excluded.share_expires_at,
                time_updated = excluded.time_updated
            "#,
        )
        .bind(session_id)
        .bind(&share_id)
        .bind(&token)
        .bind(&url)
        .bind(share_expires_at)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET share_url = ?, time_updated = ? WHERE id = ? RETURNING *",
        )
        .bind(&url)
        .bind(now)
        .bind(session_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;

        tx.commit().await.map_err(db_error)?;

        Ok(result.into())
    }

    pub async fn unshare_session(&self, session_id: &str) -> Result<Session, StorageError> {
        let now = Utc::now().timestamp_millis();

        let mut tx = self.pool.begin().await.map_err(db_error)?;

        let result = sqlx::query_as::<_, SessionRow>(
            "UPDATE session SET share_url = NULL, time_updated = ? WHERE id = ? RETURNING *",
        )
        .bind(now)
        .bind(session_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;

        sqlx::query("DELETE FROM session_share WHERE session_id = ?")
            .bind(session_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;

        tx.commit().await.map_err(db_error)?;

        Ok(result.into())
    }

    pub async fn unrevert_session(&self, session_id: &str) -> Result<Session, StorageError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;

        let session_row: Option<SessionRow> = sqlx::query_as::<_, SessionRow>(&format!(
            "SELECT {} FROM session WHERE id = ?",
            SESSION_COLUMNS
        ))
        .bind(session_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;

        let revert_info: Session = session_row
            .map(|r| r.into())
            .ok_or_else(|| StorageError::NotFound(format!("session {session_id}")))?;

        let prev = revert_info
            .revert
            .as_ref()
            .ok_or_else(|| StorageError::Database("no revert state to unrevert".to_string()))?;

        let prev_msgs = prev["messages"].as_array().ok_or_else(|| {
            StorageError::Database("invalid revert state: missing messages".to_string())
        })?;

        let now = Utc::now().timestamp_millis();

        let mut msgs: Vec<(String, String, i64, i64, String)> = Vec::new();
        let mut parts: Vec<(String, String, String, i64, i64, String)> = Vec::new();

        for msg_json in prev_msgs {
            let msg_id = msg_json["id"].as_str().unwrap_or_default().to_string();
            let data = &msg_json["data"];
            let created = msg_json["time_created"].as_i64().unwrap_or(now);
            let updated = msg_json["time_updated"].as_i64().unwrap_or(now);
            let data_str = serde_json::to_string(data).map_err(db_error)?;

            msgs.push((
                msg_id.clone(),
                session_id.to_string(),
                created,
                updated,
                data_str,
            ));

            if let Some(msg_parts) = msg_json["parts"].as_array() {
                for part_json in msg_parts {
                    let part_id = part_json["id"].as_str().unwrap_or_default().to_string();
                    let part_data = &part_json["data"];
                    let part_msg_id = part_json["message_id"]
                        .as_str()
                        .unwrap_or(&msg_id)
                        .to_string();
                    let p_created = part_json["time_created"].as_i64().unwrap_or(now);
                    let p_updated = part_json["time_updated"].as_i64().unwrap_or(now);
                    let part_data_str = serde_json::to_string(part_data).map_err(db_error)?;

                    parts.push((
                        part_id,
                        part_msg_id,
                        session_id.to_string(),
                        p_created,
                        p_updated,
                        part_data_str,
                    ));
                }
            }
        }

        if !msgs.is_empty() {
            let mut msg_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT OR IGNORE INTO message (id, session_id, time_created, time_updated, data) ",
            );
            msg_query.push_values(&msgs, |mut b, (id, sess_id, created, updated, data)| {
                b.push_bind(id)
                    .push_bind(sess_id)
                    .push_bind(created)
                    .push_bind(updated)
                    .push_bind(data);
            });
            msg_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        if !parts.is_empty() {
            let mut part_query: QueryBuilder<_> = QueryBuilder::new(
                "INSERT OR IGNORE INTO part (id, message_id, session_id, time_created, time_updated, data) ",
            );
            part_query.push_values(
                &parts,
                |mut b, (id, msg_id, sess_id, created, updated, data)| {
                    b.push_bind(id)
                        .push_bind(msg_id)
                        .push_bind(sess_id)
                        .push_bind(created)
                        .push_bind(updated)
                        .push_bind(data);
                },
            );
            part_query
                .build()
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }

        sqlx::query("UPDATE session SET time_updated = ?, revert = NULL WHERE id = ?")
            .bind(now)
            .bind(session_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;

        tx.commit().await.map_err(db_error)?;

        let mut session = revert_info;
        session.time_updated = now;
        session.revert = None;
        Ok(session)
    }

    pub async fn get_analytics(&self, project_id: &str) -> Result<SessionAnalytics, StorageError> {
        let total_sessions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM session WHERE project_id = ? AND time_archived IS NULL AND time_deleted IS NULL",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        let total_messages: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*) FROM message m
            JOIN session s ON m.session_id = s.id
            WHERE s.project_id = ? AND s.time_archived IS NULL AND s.time_deleted IS NULL
            "#,
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        let total_tools: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(*) FROM part p
            JOIN message m ON p.message_id = m.id
            JOIN session s ON m.session_id = s.id
            WHERE s.project_id = ? AND s.time_archived IS NULL AND s.time_deleted IS NULL
            AND p.part_type = 'tool_call'
            "#,
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        let avg_duration_ms: Option<i64> = sqlx::query_scalar(
            r#"
            SELECT AVG(time_updated - time_created) FROM session
            WHERE project_id = ? AND time_archived IS NULL AND time_deleted IS NULL
            "#,
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(SessionAnalytics {
            total_sessions: total_sessions as u64,
            total_messages: total_messages as u64,
            total_tool_calls: total_tools as u64,
            avg_session_duration_ms: avg_duration_ms.unwrap_or(0) as u64,
        })
    }
}

async fn insert_todo_items(
    connection: &mut sqlx::SqliteConnection,
    session_id: &str,
    items: &[TodoItemInput],
    existing: Option<&[TodoItem]>,
) -> Result<Vec<TodoItem>, StorageError> {
    let now = Utc::now().timestamp_millis();
    let rows: Vec<TodoInsertValues> = items
        .iter()
        .enumerate()
        .map(|(position, item)| {
            let id = item
                .id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let previous = existing.and_then(|rows| {
                rows.iter()
                    .find(|row| row.id.as_deref() == Some(id.as_str()))
            });
            let unchanged = previous.is_some_and(|previous| {
                previous.content == item.content
                    && previous.status == item.status
                    && previous.priority == item.priority
                    && previous.blocker == item.blocker
                    && previous.plan_ref_json == item.plan_ref_json
                    && previous.plan_digest == item.plan_digest
            });
            (
                session_id.to_string(),
                id,
                item.content.clone(),
                item.status.clone(),
                item.priority.clone(),
                item.blocker.clone(),
                item.plan_ref_json.clone(),
                item.plan_digest.clone(),
                position as i64,
                previous.map_or(now, |previous| previous.time_created),
                if unchanged {
                    previous.map_or(now, |previous| previous.time_updated)
                } else {
                    now
                },
            )
        })
        .collect();
    if !rows.is_empty() {
        let mut query: QueryBuilder<_> = QueryBuilder::new(
            "INSERT INTO todo (session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position, time_created, time_updated) ",
        );
        query.push_values(&rows, |mut builder, row| {
            builder
                .push_bind(&row.0)
                .push_bind(&row.1)
                .push_bind(&row.2)
                .push_bind(&row.3)
                .push_bind(&row.4)
                .push_bind(&row.5)
                .push_bind(&row.6)
                .push_bind(&row.7)
                .push_bind(row.8)
                .push_bind(row.9)
                .push_bind(row.10);
        });
        query
            .build()
            .execute(&mut *connection)
            .await
            .map_err(db_error)?;
    }
    Ok(rows
        .into_iter()
        .map(|row| TodoItem {
            session_id: row.0,
            id: Some(row.1),
            content: row.2,
            status: row.3,
            priority: row.4,
            blocker: row.5,
            plan_ref_json: row.6,
            plan_digest: row.7,
            position: row.8,
            time_created: row.9,
            time_updated: row.10,
        })
        .collect())
}

pub struct TodoStore {
    pool: SqlitePool,
}

impl TodoStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn list(&self, session_id: &str) -> Result<Vec<TodoItem>, StorageError> {
        sqlx::query_as::<_, TodoRow>(
            r#"
            SELECT session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position,
                   time_created, time_updated
            FROM todo WHERE session_id = ?
            ORDER BY position ASC
            "#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn set(
        &self,
        session_id: &str,
        items: Vec<TodoItemInput>,
    ) -> Result<Vec<TodoItem>, StorageError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("DELETE FROM todo WHERE session_id = ?")
            .bind(session_id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let stored = insert_todo_items(&mut tx, session_id, &items, None).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(stored)
    }

    /// Apply one model operation under an immediate transaction so concurrent
    /// read-then-write attempts serialize before observing the current list.
    pub async fn apply(
        &self,
        session_id: &str,
        operation: crate::task_state::TodoOperation,
        policy: &crate::model_profile::types::TaskStatePolicy,
    ) -> Result<Vec<TodoItem>, StorageError> {
        let mut tx = begin_immediate(&self.pool).await.map_err(db_error)?;
        let rows = sqlx::query_as::<_, TodoRow>(
            "SELECT session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position, time_created, time_updated FROM todo WHERE session_id = ? ORDER BY position ASC",
        )
        .bind(session_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(db_error)?;
        let current_models: Vec<TodoItem> = rows.into_iter().map(TodoItem::from).collect();
        let current: Vec<crate::task_state::TodoItem> = current_models
            .iter()
            .map(crate::task_state::TodoItem::from_session_model)
            .collect();
        let state = crate::task_state::TodoState {
            items: current,
            ..Default::default()
        };
        let candidate = state
            .candidate_for_operation(operation, policy)
            .map_err(|error| StorageError::Database(error.to_string()))?;
        let inputs: Vec<TodoItemInput> = candidate
            .iter()
            .map(|item| item.to_session_input(0))
            .collect();
        sqlx::query("DELETE FROM todo WHERE session_id = ?")
            .bind(session_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        let stored = insert_todo_items(&mut tx, session_id, &inputs, Some(&current_models)).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(stored)
    }

    pub async fn add(
        &self,
        session_id: &str,
        item: TodoItemInput,
    ) -> Result<TodoItem, StorageError> {
        let now = Utc::now().timestamp_millis();

        let mut tx = begin_immediate(&self.pool).await.map_err(db_error)?;
        let id = item
            .id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let position: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM todo WHERE session_id = ?",
        )
        .bind(session_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;

        sqlx::query(
            r#"
            INSERT INTO todo (session_id, id, content, status, priority, blocker, plan_ref_json, plan_digest, position, time_created, time_updated)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(session_id)
        .bind(&id)
        .bind(&item.content)
        .bind(&item.status)
        .bind(&item.priority)
        .bind(&item.blocker)
        .bind(&item.plan_ref_json)
        .bind(&item.plan_digest)
        .bind(position)
        .bind(now)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;

        tx.commit().await.map_err(db_error)?;

        Ok(TodoItem {
            session_id: session_id.to_string(),
            id: Some(id),
            content: item.content,
            status: item.status,
            priority: item.priority,
            blocker: item.blocker,
            plan_ref_json: item.plan_ref_json,
            plan_digest: item.plan_digest,
            position,
            time_created: now,
            time_updated: now,
        })
    }

    pub async fn update(
        &self,
        session_id: &str,
        position: i64,
        item: TodoItemInput,
    ) -> Result<Vec<TodoItem>, StorageError> {
        let now = Utc::now().timestamp_millis();

        sqlx::query(
            r#"
            UPDATE todo SET id = COALESCE(?, id), content = ?, status = ?, priority = ?, blocker = COALESCE(?, blocker), plan_ref_json = ?, plan_digest = ?, time_updated = ?
            WHERE session_id = ? AND position = ?
            "#,
        )
        .bind(item.id.as_deref())
        .bind(&item.content)
        .bind(&item.status)
        .bind(&item.priority)
        .bind(item.blocker.as_deref())
        .bind(&item.plan_ref_json)
        .bind(&item.plan_digest)
        .bind(now)
        .bind(session_id)
        .bind(position)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        self.list(session_id).await
    }

    pub async fn remove(
        &self,
        session_id: &str,
        position: i64,
    ) -> Result<Vec<TodoItem>, StorageError> {
        sqlx::query("DELETE FROM todo WHERE session_id = ? AND position = ?")
            .bind(session_id)
            .bind(position)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;

        self.list(session_id).await
    }

    pub async fn clear(&self, session_id: &str) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM todo WHERE session_id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;

        Ok(())
    }
}

pub struct MessageStore {
    pool: SqlitePool,
}

impl MessageStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn create(
        &self,
        session_id: &str,
        data: serde_json::Value,
    ) -> Result<message::Message, StorageError> {
        let id = Uuid::new_v4().to_string();
        self.create_with_id(&id, session_id, data).await
    }

    /// Create a message with a caller-supplied stable ID for compatibility
    /// imports. New messages should use [`Self::create`].
    pub async fn create_with_id(
        &self,
        id: &str,
        session_id: &str,
        data: serde_json::Value,
    ) -> Result<message::Message, StorageError> {
        let now = Utc::now().timestamp_millis();
        let data_str = serde_json::to_string(&data).map_err(db_error)?;

        sqlx::query(
            r#"
            INSERT INTO message (id, session_id, time_created, time_updated, data)
            VALUES (?, ?, ?, ?, ?)
            "#,
        )
        .bind(id)
        .bind(session_id)
        .bind(now)
        .bind(now)
        .bind(&data_str)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        let message_data: message::MessageData = serde_json::from_value(data).map_err(db_error)?;
        Ok(message::Message {
            id: id.to_string(),
            session_id: session_id.to_string(),
            time_created: now,
            time_updated: now,
            data: message_data,
        })
    }

    /// Append an ordered batch of messages to one session transcript.
    ///
    /// The canonical read order is `ORDER BY time_created ASC, id ASC`
    /// ([`MESSAGE_QUERY`]). Two separate `create` calls made in the same
    /// millisecond therefore fall through to an `id` tiebreak, and `create`
    /// mints random UUIDs — so the reader's message and its reply can come
    /// back swapped. This method assigns `time_created` as a strictly
    /// increasing sequence that starts after the session's current maximum,
    /// so read order reproduces write order regardless of clock resolution.
    ///
    /// The whole batch lands in one transaction: a partially written turn
    /// (a prompt with no reply, or a reply with no prompt) is worse than a
    /// missing turn, because the reader renders it as a truncated history.
    ///
    /// Returns `Ok(None)` when `session_id` has no `session` row. Subagent and
    /// other synthetic transcripts deliberately have no durable session, and
    /// `message.session_id` is a foreign key with `ON DELETE CASCADE`, so
    /// writing one would fail the constraint rather than create a transcript.
    ///
    /// An `id` already present is left untouched, so replaying a batch after a
    /// partially-observed write cannot duplicate history.
    pub async fn append_batch(
        &self,
        session_id: &str,
        entries: &[(String, serde_json::Value)],
    ) -> Result<Option<usize>, StorageError> {
        if entries.is_empty() {
            return Ok(None);
        }

        let mut tx = begin_immediate(&self.pool).await.map_err(db_error)?;

        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM session WHERE id = ?")
            .bind(session_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_error)?;
        if exists.is_none() {
            return Ok(None);
        }

        let last: Option<i64> =
            sqlx::query_scalar("SELECT MAX(time_created) FROM message WHERE session_id = ?")
                .bind(session_id)
                .fetch_one(&mut **tx)
                .await
                .map_err(db_error)?;

        let now = Utc::now().timestamp_millis();
        let base = now.max(last.unwrap_or(0).saturating_add(1));

        let mut written = 0usize;
        for (offset, (id, data)) in entries.iter().enumerate() {
            let data_str = serde_json::to_string(data).map_err(db_error)?;
            let time_created = base.saturating_add(offset as i64);
            let result = sqlx::query(
                r#"
                INSERT INTO message (id, session_id, time_created, time_updated, data)
                VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(id) DO NOTHING
                "#,
            )
            .bind(id)
            .bind(session_id)
            .bind(time_created)
            .bind(time_created)
            .bind(&data_str)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
            written += result.rows_affected() as usize;
        }

        tx.commit().await.map_err(db_error)?;
        Ok(Some(written))
    }

    pub async fn get(
        &self,
        session_id: &str,
        id: &str,
    ) -> Result<Option<message::Message>, StorageError> {
        sqlx::query_as::<_, MessageRow>(
            r#"
            SELECT id, session_id, time_created, time_updated, data
            FROM message WHERE session_id = ? AND id = ?
            "#,
        )
        .bind(session_id)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .map(|r| r.try_into())
        .transpose()
        .map_err(|e: StorageError| e)
    }

    pub async fn list(&self, session_id: &str) -> Result<Vec<message::Message>, StorageError> {
        sqlx::query_as::<_, MessageRow>(MESSAGE_QUERY)
            .bind(session_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?
            .into_iter()
            .map(|r| r.try_into())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e: StorageError| e)
    }

    pub async fn count(&self, session_id: &str) -> Result<usize, StorageError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM message WHERE session_id = ?")
            .bind(session_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(count as usize)
    }

    pub async fn update(
        &self,
        session_id: &str,
        id: &str,
        data: serde_json::Value,
    ) -> Result<message::Message, StorageError> {
        let now = Utc::now().timestamp_millis();
        let data_str = serde_json::to_string(&data).map_err(db_error)?;

        sqlx::query(
            "UPDATE message SET data = ?, time_updated = ? WHERE session_id = ? AND id = ?",
        )
        .bind(&data_str)
        .bind(now)
        .bind(session_id)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        self.get(session_id, id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("message {id}")))
    }

    pub async fn delete(&self, session_id: &str, id: &str) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM message WHERE session_id = ? AND id = ?")
            .bind(session_id)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;

        Ok(())
    }
}

pub struct PartStore {
    pool: SqlitePool,
}

impl PartStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn create(
        &self,
        message_id: &str,
        session_id: &str,
        data: serde_json::Value,
    ) -> Result<message::Part, StorageError> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let data_str = serde_json::to_string(&data).map_err(db_error)?;

        sqlx::query(
            r#"
            INSERT INTO part (id, message_id, session_id, time_created, time_updated, data)
            VALUES (?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&id)
        .bind(message_id)
        .bind(session_id)
        .bind(now)
        .bind(now)
        .bind(&data_str)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        self.get(&id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("session {id}")))
    }

    pub async fn get(&self, id: &str) -> Result<Option<message::Part>, StorageError> {
        sqlx::query_as::<_, PartRow>(
            r#"
            SELECT id, message_id, session_id, time_created, time_updated, data
            FROM part WHERE id = ?
            "#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)
        .map(|row| row.map(|r| r.into()))
    }

    pub async fn list_by_message(
        &self,
        message_id: &str,
    ) -> Result<Vec<message::Part>, StorageError> {
        sqlx::query_as::<_, PartRow>(
            r#"
            SELECT id, message_id, session_id, time_created, time_updated, data
            FROM part WHERE message_id = ?
            ORDER BY time_created ASC, id ASC
            "#,
        )
        .bind(message_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)
        .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn list_by_session(
        &self,
        session_id: &str,
    ) -> Result<Vec<message::Part>, StorageError> {
        sqlx::query_as::<_, PartRow>(PART_QUERY)
            .bind(session_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)
            .map(|rows| rows.into_iter().map(|r| r.into()).collect())
    }

    pub async fn update(
        &self,
        id: &str,
        data: serde_json::Value,
    ) -> Result<message::Part, StorageError> {
        let now = Utc::now().timestamp_millis();
        let data_str = serde_json::to_string(&data).map_err(db_error)?;

        sqlx::query("UPDATE part SET data = ?, time_updated = ? WHERE id = ?")
            .bind(&data_str)
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;

        self.get(id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("part {id}")))
    }

    pub async fn delete(&self, id: &str) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM part WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;

        Ok(())
    }
}

pub struct PermissionStore {
    pool: SqlitePool,
}

impl PermissionStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, project_id: &str) -> Result<Option<PermissionEntry>, StorageError> {
        sqlx::query_as::<_, super::row::PermissionRow>(
            r#"
            SELECT project_id, time_created, time_updated, data
            FROM permission WHERE project_id = ?
            "#,
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)
        .map(|row| row.map(|r| r.into()))
    }

    pub async fn upsert(
        &self,
        project_id: &str,
        data: serde_json::Value,
    ) -> Result<PermissionEntry, StorageError> {
        let now = Utc::now().timestamp_millis();
        let data_str = serde_json::to_string(&data).map_err(db_error)?;

        sqlx::query(
            r#"
            INSERT INTO permission (project_id, time_created, time_updated, data)
            VALUES (?, ?, ?, ?)
            ON CONFLICT(project_id) DO UPDATE SET
                data = excluded.data,
                time_updated = excluded.time_updated
            "#,
        )
        .bind(project_id)
        .bind(now)
        .bind(now)
        .bind(&data_str)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        self.get(project_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("permission for project {project_id}")))
    }

    pub async fn delete(&self, project_id: &str) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM permission WHERE project_id = ?")
            .bind(project_id)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;

        Ok(())
    }
}

pub struct UsageStore {
    pool: SqlitePool,
}

impl UsageStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, record: UsageRecord) -> Result<(), StorageError> {
        sqlx::query(
            r#"
            INSERT INTO usage (id, session_id, provider, model, input_tokens, output_tokens, cached_tokens, cost_usd, timestamp)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&record.id)
        .bind(&record.session_id)
        .bind(&record.provider)
        .bind(&record.model)
        .bind(record.input_tokens)
        .bind(record.output_tokens)
        .bind(record.cached_tokens)
        .bind(record.cost_usd)
        .bind(record.timestamp)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(())
    }

    pub async fn get_session_usage(
        &self,
        session_id: &str,
    ) -> Result<Vec<UsageRecord>, StorageError> {
        let rows: Vec<UsageRow> = sqlx::query_as(
            r#"
            SELECT id, session_id, provider, model, input_tokens, output_tokens, cached_tokens, cost_usd, timestamp
            FROM usage WHERE session_id = ?
            ORDER BY timestamp ASC
            "#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(rows
            .into_iter()
            .map(
                |(
                    id,
                    session_id,
                    provider,
                    model,
                    input_tokens,
                    output_tokens,
                    cached_tokens,
                    cost_usd,
                    timestamp,
                )| {
                    UsageRecord {
                        id,
                        session_id,
                        provider,
                        model,
                        input_tokens,
                        output_tokens,
                        cached_tokens,
                        cost_usd,
                        timestamp,
                    }
                },
            )
            .collect())
    }

    pub async fn get_all_usage(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<UsageRecord>, StorageError> {
        let rows: Vec<UsageRow> = if let Some(limit) = limit {
            sqlx::query_as(
                r#"
                SELECT id, session_id, provider, model, input_tokens, output_tokens, cached_tokens, cost_usd, timestamp
                FROM usage
                ORDER BY timestamp DESC
                LIMIT ?
                "#,
            )
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?
        } else {
            sqlx::query_as(
                r#"
                SELECT id, session_id, provider, model, input_tokens, output_tokens, cached_tokens, cost_usd, timestamp
                FROM usage
                ORDER BY timestamp DESC
                "#,
            )
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?
        };

        Ok(rows
            .into_iter()
            .map(
                |(
                    id,
                    session_id,
                    provider,
                    model,
                    input_tokens,
                    output_tokens,
                    cached_tokens,
                    cost_usd,
                    timestamp,
                )| {
                    UsageRecord {
                        id,
                        session_id,
                        provider,
                        model,
                        input_tokens,
                        output_tokens,
                        cached_tokens,
                        cost_usd,
                        timestamp,
                    }
                },
            )
            .collect())
    }

    pub async fn get_session_cost_summary(
        &self,
        session_id: &str,
    ) -> Result<(i64, i64, i64, f64), StorageError> {
        let row: Option<(i64, i64, i64, f64)> = sqlx::query_as(
            r#"
            SELECT COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(cached_tokens), 0), COALESCE(SUM(cost_usd), 0.0)
            FROM usage WHERE session_id = ?
            "#,
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(row.unwrap_or((0, 0, 0, 0.0)))
    }
}

pub struct EventStore {
    pool: SqlitePool,
}

impl EventStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Returns a clone of the underlying pool. Test-only escape hatch
    /// for fixtures that want to bind the same SQLite database to a
    /// second store instance (e.g. recovery-loop restart simulation).
    pub fn pool(&self) -> SqlitePool {
        self.pool.clone()
    }

    pub async fn append(&self, event: &super::events::SessionEvent) -> Result<(), StorageError> {
        let meta = event.meta();
        let event_type = event.event_type_tag();
        let payload_json = serde_json::to_string(event).map_err(db_error)?;
        let created_at = meta.created_at.to_rfc3339();

        sqlx::query(
            r#"
            INSERT INTO session_events (id, session_id, created_at, event_type, payload_json)
            VALUES (?, ?, ?, ?, ?)
            "#,
        )
        .bind(&meta.id)
        .bind(&meta.session_id)
        .bind(&created_at)
        .bind(event_type)
        .bind(&payload_json)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        Ok(())
    }

    /// Append a session event exactly once by its durable event identity.
    ///
    /// A retry with the same serialized event is accepted. Reusing an event
    /// ID for different content fails closed so an idempotency collision
    /// cannot silently replace a parent-session insertion.
    pub async fn append_idempotent(
        &self,
        event: &super::events::SessionEvent,
    ) -> Result<(), StorageError> {
        let meta = event.meta();
        let event_type = event.event_type_tag();
        let payload_json = serde_json::to_string(event).map_err(db_error)?;
        let created_at = meta.created_at.to_rfc3339();

        let result = sqlx::query(
            r#"
            INSERT INTO session_events (id, session_id, created_at, event_type, payload_json)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT(id) DO NOTHING
            "#,
        )
        .bind(&meta.id)
        .bind(&meta.session_id)
        .bind(&created_at)
        .bind(event_type)
        .bind(&payload_json)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        if result.rows_affected() == 1 {
            return Ok(());
        }

        let existing: Option<(String, String, String)> = sqlx::query_as(
            "SELECT session_id, event_type, payload_json FROM session_events WHERE id = ?",
        )
        .bind(&meta.id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        match existing {
            None => Err(StorageError::Database(format!(
                "session event disappeared after idempotent append: {}",
                meta.id
            ))),
            Some((session_id, stored_type, stored_payload)) => {
                if session_id != meta.session_id || stored_type != event_type {
                    return Err(StorageError::Database(format!(
                        "session event identity collision: {}",
                        meta.id
                    )));
                }
                if stored_payload == payload_json {
                    return Ok(());
                }
                // Tool Program notification and ContextCompacted events use
                // semantic equality for conflict reconciliation: the durable
                // identity is anchored to the event ID and content fields,
                // but `meta.created_at` is stamped on reconstruction and may
                // legitimately differ from the stored value. Full payload
                // comparison would treat that as a collision and break
                // restart recovery. Any other field change still fails
                // closed.
                if events_semantically_equal(event, &stored_payload, &meta.id)? {
                    return Ok(());
                }
                Err(StorageError::Database(format!(
                    "session event identity collision: {}",
                    meta.id
                )))
            }
        }
    }

    /// Transaction-aware idempotent event append.
    ///
    /// Shares serialization and collision semantics with
    /// [`Self::append_idempotent`] so continuation-checkpoint installation
    /// does not hand-maintain a second event-row encoding path. The caller
    /// owns the surrounding SQLite transaction and commits the checkpoint
    /// state change together with this event row.
    pub(crate) async fn append_in_tx(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        event: &super::events::SessionEvent,
    ) -> Result<(), StorageError> {
        let meta = event.meta();
        let event_type = event.event_type_tag();
        let payload_json = serde_json::to_string(event).map_err(db_error)?;
        let created_at = meta.created_at.to_rfc3339();

        let result = sqlx::query(
            r#"
            INSERT INTO session_events (id, session_id, created_at, event_type, payload_json)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT(id) DO NOTHING
            "#,
        )
        .bind(&meta.id)
        .bind(&meta.session_id)
        .bind(&created_at)
        .bind(event_type)
        .bind(&payload_json)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;

        if result.rows_affected() == 1 {
            return Ok(());
        }

        let existing: Option<(String, String, String)> = sqlx::query_as(
            "SELECT session_id, event_type, payload_json FROM session_events WHERE id = ?",
        )
        .bind(&meta.id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?;
        match existing {
            None => Err(StorageError::Database(format!(
                "session event disappeared after idempotent append: {}",
                meta.id
            ))),
            Some((session_id, stored_type, stored_payload)) => {
                if session_id != meta.session_id || stored_type != event_type {
                    return Err(StorageError::Database(format!(
                        "session event identity collision: {}",
                        meta.id
                    )));
                }
                if stored_payload == payload_json {
                    return Ok(());
                }
                if events_semantically_equal(event, &stored_payload, &meta.id)? {
                    return Ok(());
                }
                Err(StorageError::Database(format!(
                    "session event identity collision: {}",
                    meta.id
                )))
            }
        }
    }

    pub async fn list_for_session(
        &self,
        session_id: &str,
    ) -> Result<Vec<super::events::SessionEvent>, StorageError> {
        let rows: Vec<(String,)> = sqlx::query_as(
            r#"
            SELECT payload_json FROM session_events
            WHERE session_id = ?
            ORDER BY created_at ASC, id ASC
            LIMIT 5000
            "#,
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;

        rows.into_iter()
            .map(|(payload,)| {
                serde_json::from_str::<super::events::SessionEvent>(&payload).map_err(|e| {
                    StorageError::Database(format!("failed to deserialize event: {}", e))
                })
            })
            .collect()
    }

    /// Lightweight existence check used by Tool Program notification
    /// recovery to detect a parent-session event that was appended by
    /// an earlier process before the crash. Returns `false` for both
    /// "not present" and "query failed" so the recovery loop can fall
    /// back to the regular append path without surfacing transient
    /// storage errors as fatal.
    pub async fn has_event(&self, event_id: &str) -> Result<bool, StorageError> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT 1 FROM session_events WHERE id = ? LIMIT 1")
                .bind(event_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_error)?;
        Ok(row.is_some())
    }

    /// Load and semantically confirm an existing event by its expected
    /// identity. Returns a typed outcome instead of swallowing query
    /// failures as absence.
    ///
    /// Used by notification recovery to verify that a durable
    /// parent-session event is semantically consistent with the
    /// notification being recovered — not merely present.
    pub async fn confirm_existing(
        &self,
        expected: &super::events::SessionEvent,
    ) -> Result<ConfirmExistingEvent, StorageError> {
        let expected_meta = expected.meta();
        let row: Option<(String, String, String)> = sqlx::query_as(
            "SELECT session_id, event_type, payload_json FROM session_events WHERE id = ?",
        )
        .bind(&expected_meta.id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;

        let (stored_session_id, stored_type, stored_payload) = match row {
            Some(r) => r,
            None => return Ok(ConfirmExistingEvent::Absent),
        };

        if stored_session_id != expected_meta.session_id {
            return Err(StorageError::Database(format!(
                "session event identity collision: {}",
                expected_meta.id
            )));
        }
        if stored_type != expected.event_type_tag() {
            return Err(StorageError::Database(format!(
                "session event identity collision: {}",
                expected_meta.id
            )));
        }

        // Fast path: exact payload match.
        let expected_payload = serde_json::to_string(expected).map_err(db_error)?;
        if stored_payload == expected_payload {
            return Ok(ConfirmExistingEvent::SemanticMatch);
        }

        // Semantic path for ToolProgramNotification and
        // JobTerminalNotification: ignore created_at differences while
        // requiring all identity and content fields to match.
        match (
            expected,
            serde_json::from_str::<super::events::SessionEvent>(&stored_payload),
        ) {
            (
                super::events::SessionEvent::ToolProgramNotification(incoming),
                Ok(super::events::SessionEvent::ToolProgramNotification(stored)),
            ) => {
                if incoming.semantic_equals(&stored) {
                    Ok(ConfirmExistingEvent::SemanticMatch)
                } else {
                    Err(StorageError::Database(format!(
                        "session event semantic collision: {}",
                        expected_meta.id
                    )))
                }
            }
            (
                super::events::SessionEvent::JobTerminalNotification(incoming),
                Ok(super::events::SessionEvent::JobTerminalNotification(stored)),
            ) => {
                if incoming.semantic_equals(&stored) {
                    Ok(ConfirmExistingEvent::SemanticMatch)
                } else {
                    Err(StorageError::Database(format!(
                        "session event semantic collision: {}",
                        expected_meta.id
                    )))
                }
            }
            (other, Ok(_stored)) => {
                if serde_json::to_string(other)
                    .ok()
                    .as_deref()
                    .map(|p| p == stored_payload)
                    .unwrap_or(false)
                {
                    Ok(ConfirmExistingEvent::SemanticMatch)
                } else {
                    Err(StorageError::Database(format!(
                        "session event semantic collision: {}",
                        expected_meta.id
                    )))
                }
            }
            (_, Err(e)) => Err(StorageError::Database(format!(
                "session event identity collision: malformed stored payload for {}: {}",
                expected_meta.id, e
            ))),
        }
    }
}

/// Shared idempotency reconciliation for [`EventStore::append_idempotent`]
/// and [`EventStore::append_in_tx`].
///
/// Returns `Ok(true)` when the stored payload is semantically identical to
/// the incoming event ignoring only `meta.created_at` for the event kinds
/// that stamp it on reconstruction (`ToolProgramNotification`,
/// `JobTerminalNotification`, and `ContextCompacted`). All other field
/// differences fail closed via `Ok(false)`; a malformed stored payload is
/// a collision error.
fn events_semantically_equal(
    incoming: &super::events::SessionEvent,
    stored_payload: &str,
    event_id: &str,
) -> Result<bool, StorageError> {
    let stored: super::events::SessionEvent =
        serde_json::from_str(stored_payload).map_err(|e| {
            StorageError::Database(format!(
                "session event identity collision: malformed stored payload for {event_id}: {e}"
            ))
        })?;
    match (incoming, &stored) {
        (
            super::events::SessionEvent::ToolProgramNotification(a),
            super::events::SessionEvent::ToolProgramNotification(b),
        ) => Ok(a.semantic_equals(b)),
        (
            super::events::SessionEvent::JobTerminalNotification(a),
            super::events::SessionEvent::JobTerminalNotification(b),
        ) => Ok(a.semantic_equals(b)),
        (
            super::events::SessionEvent::ContextCompacted(a),
            super::events::SessionEvent::ContextCompacted(b),
        ) => Ok(a.semantic_equals(b)),
        _ => Ok(false),
    }
}

/// Result of [`EventStore::confirm_existing`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmExistingEvent {
    /// No event with this ID exists in the store.
    Absent,
    /// The stored event is semantically identical to the expected
    /// event. Timestamp-only differences are accepted for Tool
    /// Program notification events.
    SemanticMatch,
}

#[cfg(test)]
mod event_store_idempotency_tests {
    use super::*;
    use crate::session::events::{EventMeta, SessionEvent, ToolProgramNotificationEvent};
    use chrono::{TimeZone, Utc};

    async fn store() -> EventStore {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE session_events (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                created_at TEXT NOT NULL,
                event_type TEXT NOT NULL,
                payload_json TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        EventStore::new(pool)
    }

    fn notification(content: &str) -> SessionEvent {
        notification_with_timestamp(
            content,
            Utc.timestamp_millis_opt(1_700_000_000_000).unwrap(),
        )
    }

    fn notification_with_timestamp(
        content: &str,
        created_at: chrono::DateTime<Utc>,
    ) -> SessionEvent {
        SessionEvent::ToolProgramNotification(ToolProgramNotificationEvent {
            meta: EventMeta {
                id: "tp-event:inject-1".into(),
                session_id: "session-1".into(),
                created_at,
            },
            injection_key: "inject-1".into(),
            notification_id: "notification-1".into(),
            program_id: "program-1".into(),
            content: content.into(),
        })
    }

    fn notification_with_fields(
        id: &str,
        session_id: &str,
        injection_key: &str,
        notification_id: &str,
        program_id: &str,
        content: &str,
        created_at: chrono::DateTime<Utc>,
    ) -> SessionEvent {
        SessionEvent::ToolProgramNotification(ToolProgramNotificationEvent {
            meta: EventMeta {
                id: id.into(),
                session_id: session_id.into(),
                created_at,
            },
            injection_key: injection_key.into(),
            notification_id: notification_id.into(),
            program_id: program_id.into(),
            content: content.into(),
        })
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn durable_parent_append_is_idempotent_across_store_instances() {
        let first = store().await;
        let second = EventStore::new(first.pool.clone());
        let event = notification("completed");

        first.append_idempotent(&event).await.unwrap();
        second.append_idempotent(&event).await.unwrap();

        let events = first.list_for_session("session-1").await.unwrap();
        assert_eq!(events.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn durable_parent_append_rejects_identity_content_collision() {
        let store = store().await;
        store
            .append_idempotent(&notification("completed"))
            .await
            .unwrap();

        let error = store
            .append_idempotent(&notification("different content"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("identity collision"));
    }

    // ── Reconstructed notification event collision ──

    /// A reconstructed event with a different `created_at` but identical
    /// semantic fields must be accepted as the same logical event.
    /// This reproduces the later restart defect: process B reconstructs
    /// the notification event with a fresh timestamp after process A
    /// appended it but crashed before `mark_injected`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_with_timestamp_difference_is_accepted() {
        let store = store().await;
        let first = notification("completed");
        let second = notification_with_timestamp(
            "completed",
            Utc.timestamp_millis_opt(1_700_000_001_000).unwrap(),
        );

        store.append_idempotent(&first).await.unwrap();
        store.append_idempotent(&second).await.unwrap();

        let events = store.list_for_session("session-1").await.unwrap();
        assert_eq!(events.len(), 1, "exactly one event must persist");
    }

    /// The stored event must remain authoritative — the retry must not
    /// overwrite the original timestamp.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_preserves_stored_timestamp() {
        let store = store().await;
        let original_ts = Utc.timestamp_millis_opt(1_700_000_000_000).unwrap();
        let retry_ts = Utc.timestamp_millis_opt(1_700_000_001_000).unwrap();

        store
            .append_idempotent(&notification_with_timestamp("completed", original_ts))
            .await
            .unwrap();
        store
            .append_idempotent(&notification_with_timestamp("completed", retry_ts))
            .await
            .unwrap();

        let events = store.list_for_session("session-1").await.unwrap();
        assert_eq!(events.len(), 1);
        let stored = match &events[0] {
            SessionEvent::ToolProgramNotification(e) => e,
            _ => panic!("expected ToolProgramNotification event"),
        };
        assert_eq!(
            stored.meta.created_at, original_ts,
            "stored event must remain authoritative"
        );
    }

    // ── Negative cases: semantic field mismatches must fail closed ──

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_different_session_id_fails_closed() {
        let store = store().await;
        let original = notification("completed");
        let retry = notification_with_fields(
            "tp-event:inject-1",
            "session-DIFFERENT",
            "inject-1",
            "notification-1",
            "program-1",
            "completed",
            Utc.timestamp_millis_opt(1_700_000_001_000).unwrap(),
        );

        store.append_idempotent(&original).await.unwrap();
        let error = store.append_idempotent(&retry).await.unwrap_err();
        assert!(
            error.to_string().contains("collision"),
            "session-id mismatch must fail closed: {error}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_different_injection_key_fails_closed() {
        let store = store().await;
        let original = notification("completed");
        let retry = notification_with_fields(
            "tp-event:inject-1",
            "session-1",
            "inject-DIFFERENT",
            "notification-1",
            "program-1",
            "completed",
            Utc.timestamp_millis_opt(1_700_000_001_000).unwrap(),
        );

        store.append_idempotent(&original).await.unwrap();
        let error = store.append_idempotent(&retry).await.unwrap_err();
        assert!(
            error.to_string().contains("collision"),
            "injection-key mismatch must fail closed: {error}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_different_notification_id_fails_closed() {
        let store = store().await;
        let original = notification("completed");
        let retry = notification_with_fields(
            "tp-event:inject-1",
            "session-1",
            "inject-1",
            "notification-DIFFERENT",
            "program-1",
            "completed",
            Utc.timestamp_millis_opt(1_700_000_001_000).unwrap(),
        );

        store.append_idempotent(&original).await.unwrap();
        let error = store.append_idempotent(&retry).await.unwrap_err();
        assert!(
            error.to_string().contains("collision"),
            "notification-id mismatch must fail closed: {error}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_different_program_id_fails_closed() {
        let store = store().await;
        let original = notification("completed");
        let retry = notification_with_fields(
            "tp-event:inject-1",
            "session-1",
            "inject-1",
            "notification-1",
            "program-DIFFERENT",
            "completed",
            Utc.timestamp_millis_opt(1_700_000_001_000).unwrap(),
        );

        store.append_idempotent(&original).await.unwrap();
        let error = store.append_idempotent(&retry).await.unwrap_err();
        assert!(
            error.to_string().contains("collision"),
            "program-id mismatch must fail closed: {error}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_different_content_fails_closed() {
        let store = store().await;
        let original = notification("completed");
        let retry = notification_with_fields(
            "tp-event:inject-1",
            "session-1",
            "inject-1",
            "notification-1",
            "program-1",
            "DIFFERENT CONTENT",
            Utc.timestamp_millis_opt(1_700_000_001_000).unwrap(),
        );

        store.append_idempotent(&original).await.unwrap();
        let error = store.append_idempotent(&retry).await.unwrap_err();
        assert!(
            error.to_string().contains("collision"),
            "content mismatch must fail closed: {error}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_different_event_variant_fails_closed() {
        let store = store().await;
        let original = notification("completed");

        // Store a different event variant with the same event ID.
        let other = SessionEvent::AgentMessage(crate::session::events::AgentMessageEvent {
            meta: EventMeta {
                id: "tp-event:inject-1".into(),
                session_id: "session-1".into(),
                created_at: Utc.timestamp_millis_opt(1_700_000_001_000).unwrap(),
            },
            content: "completed".into(),
        });

        store.append_idempotent(&original).await.unwrap();
        let error = store.append_idempotent(&other).await.unwrap_err();
        assert!(
            error.to_string().contains("collision"),
            "event-variant mismatch must fail closed: {error}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn malformed_stored_payload_fails_closed() {
        let store = store().await;
        // Insert a row with a malformed payload directly.
        sqlx::query(
            "INSERT INTO session_events (id, session_id, created_at, event_type, payload_json) VALUES (?, ?, ?, ?, ?)",
        )
        .bind("tp-event:inject-1")
        .bind("session-1")
        .bind("2024-01-01T00:00:00Z")
        .bind("tool_program_notification")
        .bind("{not valid json")
        .execute(&store.pool)
        .await
        .unwrap();

        let error = store
            .append_idempotent(&notification("completed"))
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("collision") || error.to_string().contains("deserialize"),
            "malformed stored payload must fail closed: {error}"
        );
    }

    // ── Hardening: cross-process recovery via fresh EventStore ──

    /// Process A persists the parent-session event, then process B (a
    /// fresh `EventStore` over the same pool) reconstructs the event
    /// with a fresh `created_at`. Semantic equality must accept the
    /// second insert, the stored payload must remain authoritative,
    /// and exactly one row must persist.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_survives_independent_store_instance() {
        let first = store().await;
        let first_event = notification("completed");
        first.append_idempotent(&first_event).await.unwrap();

        let second = EventStore::new(first.pool().clone());
        let second_event = notification_with_timestamp(
            "completed",
            Utc.timestamp_millis_opt(1_700_000_999_999).unwrap(),
        );
        second.append_idempotent(&second_event).await.unwrap();

        let events = second.list_for_session("session-1").await.unwrap();
        assert_eq!(events.len(), 1, "exactly one event must persist");
        let stored = match &events[0] {
            SessionEvent::ToolProgramNotification(e) => e,
            _ => panic!("expected ToolProgramNotification event"),
        };
        assert_eq!(
            stored.meta.created_at,
            Utc.timestamp_millis_opt(1_700_000_000_000).unwrap(),
            "process A's timestamp remains authoritative"
        );
        assert_eq!(stored.content, "completed");
    }

    /// The same identity with truly different content must fail closed
    /// even when the rest of the semantic fields line up — protects
    /// against silent overwrite of a parent-session insertion.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconstructed_notification_content_swap_fails_closed_with_semantic_path() {
        let first = store().await;
        first
            .append_idempotent(&notification("completed"))
            .await
            .unwrap();

        let second = EventStore::new(first.pool().clone());
        let error = second
            .append_idempotent(&notification("DIFFERENT"))
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("collision"),
            "semantic collision must still fail closed: {error}"
        );
    }

    /// `has_event` is the recovery probe used by the agent loop. It
    /// must report presence for both stored variants and absence for
    /// unrelated IDs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn has_event_reflects_durable_inserts() {
        let store = store().await;
        assert!(!store.has_event("tp-event:inject-1").await.unwrap());
        store
            .append_idempotent(&notification("completed"))
            .await
            .unwrap();
        assert!(store.has_event("tp-event:inject-1").await.unwrap());
        assert!(!store.has_event("tp-event:other").await.unwrap());
    }
}

#[cfg(test)]
mod todo_store_tests {
    use super::TodoStore;
    use crate::model_profile::types::TaskStatePolicy;
    use crate::session::models::TodoItemInput;
    use crate::task_state::{TodoItem, TodoOperation, TodoPriority, TodoStatus};
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sqlx::SqlitePool;
    use std::time::Duration;
    use tempfile::TempDir;

    async fn fixture(max_connections: u32) -> (TempDir, SqlitePool, TodoStore) {
        let directory = tempfile::tempdir().expect("todo-store fixture directory");
        let path = directory.path().join("todo-store.db");
        let pool = SqlitePoolOptions::new()
            .max_connections(max_connections)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true)
                    .foreign_keys(true)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await
            .expect("open todo-store fixture");
        sqlx::query("CREATE TABLE session (id TEXT PRIMARY KEY)")
            .execute(&pool)
            .await
            .expect("create session parent table");
        sqlx::query(
            "CREATE TABLE todo (\
                session_id TEXT NOT NULL, id TEXT, content TEXT NOT NULL, status TEXT NOT NULL,\
                priority TEXT NOT NULL, blocker TEXT, plan_ref_json TEXT, plan_digest TEXT, position INTEGER NOT NULL,\
                time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL,\
                PRIMARY KEY (session_id, position),\
                FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE\
            )",
        )
        .execute(&pool)
        .await
        .expect("create todo table");
        for session_id in ["session-1", "session-2"] {
            sqlx::query("INSERT INTO session (id) VALUES (?)")
                .bind(session_id)
                .execute(&pool)
                .await
                .expect("seed session parent");
        }
        let store = TodoStore::new(pool.clone());
        (directory, pool, store)
    }

    fn todo(id: &str, content: &str, status: TodoStatus, blocker: Option<&str>) -> TodoItem {
        TodoItem {
            id: id.into(),
            content: content.into(),
            status,
            priority: TodoPriority::Medium,
            blocker: blocker.map(str::to_owned),
            plan_ref: None,
            plan_digest: None,
        }
    }

    fn input(item: TodoItem) -> TodoItemInput {
        item.to_session_input(0)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn persisted_ids_and_blockers_survive_reload_and_operations_are_atomic() {
        let (_directory, pool, store) = fixture(1).await;
        let policy = TaskStatePolicy::explicit_todo();
        let initial = [
            todo("stable-a", "first", TodoStatus::Pending, None),
            todo("stable-b", "blocked", TodoStatus::Blocked, Some("waiting")),
        ];
        store
            .set("session-1", initial.iter().cloned().map(input).collect())
            .await
            .unwrap();

        let reloaded = TodoStore::new(pool.clone())
            .list("session-1")
            .await
            .unwrap();
        assert_eq!(reloaded.len(), 2);
        assert_eq!(reloaded[0].id.as_deref(), Some("stable-a"));
        assert_eq!(reloaded[0].position, 0);
        assert_eq!(reloaded[1].id.as_deref(), Some("stable-b"));
        assert_eq!(reloaded[1].blocker.as_deref(), Some("waiting"));
        assert_eq!(reloaded[1].position, 1);
        assert!(TodoStore::new(pool.clone())
            .list("session-2")
            .await
            .unwrap()
            .is_empty());

        let added = store
            .apply(
                "session-1",
                TodoOperation::Add(todo("stable-c", "third", TodoStatus::Pending, None)),
                &policy,
            )
            .await
            .unwrap();
        assert_eq!(
            added
                .iter()
                .map(|item| item.id.as_deref().unwrap())
                .collect::<Vec<_>>(),
            vec!["stable-a", "stable-b", "stable-c"]
        );

        let updated = store
            .apply(
                "session-1",
                TodoOperation::Update {
                    id: "stable-b".into(),
                    content: Some("still blocked".into()),
                    status: None,
                    priority: Some(TodoPriority::High),
                    blocker: None,
                    plan_ref: None,
                },
                &policy,
            )
            .await
            .unwrap();
        assert_eq!(updated[0].content, "first");
        assert_eq!(updated[1].id.as_deref(), Some("stable-b"));
        assert_eq!(updated[1].content, "still blocked");
        assert_eq!(updated[1].blocker.as_deref(), Some("waiting"));
        assert_eq!(updated[1].priority, "high");

        let before_rejection = store.list("session-1").await.unwrap();
        let error = store
            .apply(
                "session-1",
                TodoOperation::Remove {
                    id: "missing".into(),
                },
                &policy,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("missing"));
        assert_eq!(
            serde_json::to_value(store.list("session-1").await.unwrap()).unwrap(),
            serde_json::to_value(before_rejection).unwrap()
        );

        let removed = store
            .apply(
                "session-1",
                TodoOperation::Remove {
                    id: "stable-a".into(),
                },
                &policy,
            )
            .await
            .unwrap();
        assert_eq!(removed.len(), 2);
        assert_eq!(removed[0].id.as_deref(), Some("stable-b"));
        assert_eq!(removed[0].blocker.as_deref(), Some("waiting"));
        assert_eq!(removed[1].id.as_deref(), Some("stable-c"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_apply_transactions_return_one_complete_replace_each() {
        let (_directory, pool, store) = fixture(4).await;
        let policy = TaskStatePolicy::explicit_todo();
        let left_store = TodoStore::new(pool.clone());
        let right_store = TodoStore::new(pool.clone());
        let left = TodoOperation::Replace(vec![todo(
            "left",
            "left outcome",
            TodoStatus::Pending,
            None,
        )]);
        let right = TodoOperation::Replace(vec![todo(
            "right",
            "right outcome",
            TodoStatus::Pending,
            None,
        )]);

        let (left_result, right_result) = tokio::join!(
            left_store.apply("session-1", left, &policy),
            right_store.apply("session-1", right, &policy),
        );
        let left_result = left_result.expect("first apply returns a defined result");
        let right_result = right_result.expect("second apply returns a defined result");
        let final_rows = serde_json::to_value(store.list("session-1").await.unwrap()).unwrap();
        assert!(
            final_rows == serde_json::to_value(left_result).unwrap()
                || final_rows == serde_json::to_value(right_result).unwrap(),
            "serialized replacement leaves one complete outcome, never a mixed list: {final_rows:?}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn plan_address_and_digest_survive_store_reload() {
        let (_directory, _pool, store) = fixture(1).await;
        let address = crate::plan_corpus::PlanAddress::new("plans/roadmap.md", "phase-one")
            .expect("valid plan address");
        let mut item = todo("linked", "Implement phase one", TodoStatus::Pending, None);
        item.plan_ref = Some(address.clone());
        item.plan_digest = Some("3f5a9c21".into());
        store
            .set("session-1", vec![input(item)])
            .await
            .expect("persist linked todo");

        let reloaded = store.list("session-1").await.expect("reload linked todo");
        assert_eq!(reloaded.len(), 1);
        assert_eq!(
            reloaded[0].plan_ref_json.as_deref(),
            Some(serde_json::to_string(&address).unwrap().as_str())
        );
        assert_eq!(reloaded[0].plan_digest.as_deref(), Some("3f5a9c21"));
        let domain = crate::task_state::TodoItem::from_session_model(&reloaded[0]);
        assert_eq!(domain.plan_ref, Some(address));
        assert_eq!(domain.plan_digest.as_deref(), Some("3f5a9c21"));
    }
}
