//! Persistent key/value preferences storage.
//!
//! Backed by the `user_preferences` SQLite table. Used for state that must
//! outlive config-file edits (e.g. the user's chosen theme and last-used
//! model). Kept intentionally tiny: two columns (`key`, `value`) plus an
//! `updated_at` epoch-millis timestamp for diagnostics.

use sqlx::SqlitePool;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::StorageError;

/// Storage key for the active theme id (kebab-case slug, e.g. `"cyber-red"`).
pub const KEY_THEME_ACTIVE: &str = "theme.active";

/// Storage key for the last-used model id (e.g. `"opencode_zen/big-pickle"`).
pub const KEY_MODEL_LAST_USED: &str = "model.last_used";

/// Storage key for the footer's segment selection: a comma-separated list of
/// segment ids, in the order the row paints them.
pub const KEY_STATUSLINE_SEGMENTS: &str = "statusline.segments";

/// Storage key for the Session panel's ordered section selection.
pub const KEY_SESSION_PANEL_SECTIONS: &str = "session_panel.sections";

/// The most ids a Session panel selection may name.
pub const MAX_SESSION_PANEL_SECTIONS: usize = 32;

/// The longest Session panel selection value the store will accept.
pub const MAX_SESSION_PANEL_VALUE_LEN: usize = 512;

/// The most ids a selection may name. The registry has more room than the row
/// has columns, so the cap is a bound on a hostile value, not on a real one.
pub const MAX_STATUSLINE_SEGMENTS: usize = 32;

/// The longest selection value the store will accept, so the preference stays
/// one line of text. A longer value is not a selection this build wrote.
pub const MAX_STATUSLINE_VALUE_LEN: usize = 512;

/// Parse a stored selection. Empty, malformed and duplicate ids are dropped.
/// `None` means the value exceeds the size cap; callers resolve it as no
/// preference. The frontend owns which ids it recognizes.
pub fn parse_statusline_segments(value: &str) -> Option<Vec<String>> {
    if value.len() > MAX_STATUSLINE_VALUE_LEN {
        return None;
    }
    let mut ids: Vec<String> = Vec::new();
    for raw in value.split(',') {
        let id = raw.trim();
        if id.is_empty() || !is_segment_id(id) {
            continue;
        }
        if ids.iter().any(|seen| seen == id) {
            continue;
        }
        if ids.len() == MAX_STATUSLINE_SEGMENTS {
            break;
        }
        ids.push(id.to_string());
    }
    Some(ids)
}

/// Parse the persisted Session panel section ids. Unknown ids are left to the
/// TUI registry to drop; this layer only enforces a bounded kebab-case list.
pub fn parse_session_panel_sections(value: &str) -> Option<Vec<String>> {
    if value.len() > MAX_SESSION_PANEL_VALUE_LEN {
        return None;
    }
    let mut ids: Vec<String> = Vec::new();
    for raw in value.split(',') {
        let id = raw.trim();
        if id.is_empty() || !is_segment_id(id) || ids.iter().any(|seen| seen == id) {
            continue;
        }
        if ids.len() == MAX_SESSION_PANEL_SECTIONS {
            break;
        }
        ids.push(id.to_string());
    }
    Some(ids)
}

/// A segment id is kebab-case: a leading lowercase letter, then lowercase
/// letters, digits and hyphens.
fn is_segment_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

/// Thin wrapper around the `user_preferences` table. Cheap to clone —
/// holds only a `SqlitePool`.
#[derive(Clone)]
pub struct UserPreferences {
    pool: SqlitePool,
}

impl UserPreferences {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Read a value by key. Returns `Ok(None)` when the key is absent.
    pub async fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT value FROM user_preferences WHERE key = ?1")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| StorageError::Database(e.to_string()))?;
        Ok(row.map(|(v,)| v))
    }

    /// Insert or update a value. `updated_at` is set to the current wall
    /// clock (epoch millis).
    pub async fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        let now = now_millis();
        sqlx::query(
            r#"
            INSERT INTO user_preferences (key, value, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(key)
        .bind(value)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|e| StorageError::Database(e.to_string()))?;
        Ok(())
    }

    /// Delete a key. Returns the number of rows affected (0 or 1).
    pub async fn delete(&self, key: &str) -> Result<u64, StorageError> {
        let res = sqlx::query("DELETE FROM user_preferences WHERE key = ?1")
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(|e| StorageError::Database(e.to_string()))?;
        Ok(res.rows_affected())
    }

    /// Returns the `updated_at` epoch-millis for `key`, or `None` if the
    /// key has never been set.
    pub async fn updated_at(&self, key: &str) -> Result<Option<i64>, StorageError> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT updated_at FROM user_preferences WHERE key = ?1")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| StorageError::Database(e.to_string()))?;
        Ok(row.map(|(v,)| v))
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::time::Duration;

    async fn temp_pool() -> SqlitePool {
        // In-memory SQLite is perfect for these unit tests.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(5))
            .connect("sqlite::memory:")
            .await
            .expect("connect to in-memory db");
        // Apply the same migration the app uses.
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate");
        pool
    }

    #[tokio::test(flavor = "current_thread")]
    async fn get_returns_none_for_missing_key() {
        let prefs = UserPreferences::new(temp_pool().await);
        let got = prefs.get(KEY_THEME_ACTIVE).await.unwrap();
        assert!(got.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn set_then_get_round_trips() {
        let prefs = UserPreferences::new(temp_pool().await);
        prefs.set(KEY_THEME_ACTIVE, "cyber-red").await.unwrap();
        let got = prefs.get(KEY_THEME_ACTIVE).await.unwrap();
        assert_eq!(got.as_deref(), Some("cyber-red"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn set_overwrites_existing_value() {
        let prefs = UserPreferences::new(temp_pool().await);
        prefs.set(KEY_THEME_ACTIVE, "midnight").await.unwrap();
        prefs.set(KEY_THEME_ACTIVE, "cyber-red").await.unwrap();
        let got = prefs.get(KEY_THEME_ACTIVE).await.unwrap();
        assert_eq!(got.as_deref(), Some("cyber-red"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn delete_removes_key() {
        let prefs = UserPreferences::new(temp_pool().await);
        prefs
            .set(KEY_MODEL_LAST_USED, "opencode_zen/big-pickle")
            .await
            .unwrap();
        let n = prefs.delete(KEY_MODEL_LAST_USED).await.unwrap();
        assert_eq!(n, 1);
        let got = prefs.get(KEY_MODEL_LAST_USED).await.unwrap();
        assert!(got.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn statusline_segments_round_trip_through_the_store() {
        let prefs = UserPreferences::new(temp_pool().await);
        prefs
            .set(KEY_STATUSLINE_SEGMENTS, "status,undo,project,agent")
            .await
            .unwrap();
        let stored = prefs.get(KEY_STATUSLINE_SEGMENTS).await.unwrap();
        assert_eq!(
            parse_statusline_segments(stored.as_deref().unwrap_or_default()),
            Some(vec![
                "status".to_string(),
                "undo".to_string(),
                "project".to_string(),
                "agent".to_string(),
            ]),
            "the value the row writes is the value the next launch reads"
        );
    }

    #[test]
    fn session_panel_sections_parser_keeps_order_and_drops_duplicates_and_malformed_ids() {
        assert_eq!(
            parse_session_panel_sections("vitals,unknown,todos,vitals,Status,../etc"),
            Some(vec![
                "vitals".to_string(),
                "unknown".to_string(),
                "todos".to_string(),
            ]),
            "the core parser bounds syntax; the TUI owns the known section vocabulary"
        );
    }

    #[test]
    fn session_panel_sections_parser_caps_count_and_rejects_overlong_values() {
        let many: Vec<String> = (0..MAX_SESSION_PANEL_SECTIONS + 8)
            .map(|index| format!("section-{index}"))
            .collect();
        let parsed = parse_session_panel_sections(&many.join(",")).expect("within byte bound");
        assert_eq!(parsed.len(), MAX_SESSION_PANEL_SECTIONS);

        let overlong = "vitals,".repeat(MAX_SESSION_PANEL_VALUE_LEN);
        assert!(overlong.len() > MAX_SESSION_PANEL_VALUE_LEN);
        assert_eq!(parse_session_panel_sections(&overlong), None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn session_panel_sections_round_trip_through_the_store() {
        let prefs = UserPreferences::new(temp_pool().await);
        prefs
            .set(KEY_SESSION_PANEL_SECTIONS, "vitals,todos,git")
            .await
            .unwrap();
        let stored = prefs.get(KEY_SESSION_PANEL_SECTIONS).await.unwrap();
        assert_eq!(
            parse_session_panel_sections(stored.as_deref().unwrap_or_default()),
            Some(vec![
                "vitals".to_string(),
                "todos".to_string(),
                "git".to_string(),
            ])
        );
    }

    #[test]
    fn an_absent_statusline_row_is_not_an_empty_value() {
        let absent: Option<String> = None;
        assert_eq!(absent.as_deref(), None);
        assert_eq!(
            parse_statusline_segments(""),
            Some(Vec::new()),
            "an empty value is a selection with nothing in it, which the caller resolves as pinned-only"
        );
    }

    #[test]
    fn an_over_long_value_is_rejected_whole() {
        let hostile = "agent,".repeat(120);
        assert!(
            hostile.len() > MAX_STATUSLINE_VALUE_LEN,
            "the fixture must actually exceed the bound"
        );
        assert_eq!(
            parse_statusline_segments(&hostile),
            None,
            "a value over the bound is refused as a whole, never truncated into a selection"
        );
    }

    #[test]
    fn a_duplicate_keeps_the_first() {
        assert_eq!(
            parse_statusline_segments("tasks,agent,tasks,agent"),
            Some(vec!["tasks".to_string(), "agent".to_string()]),
            "the first occurrence wins and the later ones are dropped"
        );
    }

    #[test]
    fn a_malformed_id_is_dropped_rather_than_sanitized() {
        let parsed = parse_statusline_segments("../etc,REASONING,agent,Status,9lives,-x,tasks");
        assert_eq!(
            parsed,
            Some(vec!["agent".to_string(), "tasks".to_string()]),
            "only kebab-case ids survive; nothing is lowercased or repaired into one"
        );
    }

    #[test]
    fn the_selection_is_capped_at_the_documented_count() {
        let many: Vec<String> = (0..MAX_STATUSLINE_SEGMENTS + 8)
            .map(|index| format!("id-{index}"))
            .collect();
        let parsed = parse_statusline_segments(&many.join(",")).expect("within the length bound");
        assert_eq!(
            parsed.len(),
            MAX_STATUSLINE_SEGMENTS,
            "a value may not name more ids than the bound allows"
        );
    }

    #[test]
    fn empty_entries_and_surrounding_space_are_ignored() {
        assert_eq!(
            parse_statusline_segments(" agent , , reasoning ,"),
            Some(vec!["agent".to_string(), "reasoning".to_string()]),
            "a hand-edited value with spaces and a trailing comma still reads"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn updated_at_advances_on_rewrite() {
        let prefs = UserPreferences::new(temp_pool().await);
        prefs.set(KEY_THEME_ACTIVE, "midnight").await.unwrap();
        let t1 = prefs.updated_at(KEY_THEME_ACTIVE).await.unwrap().unwrap();
        // Force a measurable gap.
        tokio::time::sleep(Duration::from_millis(5)).await;
        prefs.set(KEY_THEME_ACTIVE, "cyber-red").await.unwrap();
        let t2 = prefs.updated_at(KEY_THEME_ACTIVE).await.unwrap().unwrap();
        assert!(
            t2 >= t1,
            "updated_at should not go backwards ({} < {})",
            t2,
            t1
        );
    }
}
