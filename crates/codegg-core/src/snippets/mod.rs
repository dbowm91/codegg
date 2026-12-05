pub mod interop;

use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::{FromRow, SqliteConnection, SqlitePool};
use thiserror::Error;
use uuid::Uuid;

use crate::storage::begin_immediate;

pub const MAX_DESCRIPTION_BYTES: usize = 256;
pub const MAX_COMMAND_BYTES: usize = 16 * 1024;
pub const MAX_TAGS: usize = 64;
pub const MAX_TAG_BYTES: usize = 32;
pub const MAX_SNIPPETS: usize = 1000;
pub const MAX_TOTAL_COMMAND_BYTES: usize = 4 * 1024 * 1024;

const SELECT_SNIPPET: &str = "SELECT id, description, command, tag, output, folders, favorite, created_at, updated_at, device_id, deleted, origin_library, revision FROM user_snippets";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub id: String,
    pub description: String,
    pub command: String,
    pub tag: Vec<String>,
    pub output: String,
    pub folders: Vec<String>,
    pub favorite: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub device_id: String,
    pub deleted: bool,
    pub origin_library: String,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetUpsert {
    pub id: Option<String>,
    pub description: String,
    pub command: String,
    pub tag: Vec<String>,
    pub output: String,
    pub folders: Vec<String>,
    pub favorite: bool,
    pub request_id: Option<String>,
}

impl SnippetUpsert {
    pub fn new(description: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            id: None,
            description: description.into(),
            command: command.into(),
            tag: Vec::new(),
            output: String::new(),
            folders: Vec::new(),
            favorite: false,
            request_id: None,
        }
    }
}

/// One record an import stores verbatim. Every field is the library file's,
/// not this process's, so an imported id, timestamp and tombstone survive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetImport {
    pub id: String,
    pub description: String,
    pub command: String,
    pub tag: Vec<String>,
    pub output: String,
    pub folders: Vec<String>,
    pub favorite: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub device_id: String,
    pub deleted: bool,
    pub origin_library: String,
}

/// What writing one imported record did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportedRecord {
    /// The store held no record with this id.
    Inserted(Snippet),
    /// The store already held this exact record; nothing changed.
    Skipped(Snippet),
}

/// Why one imported record was refused. A refusal here refuses that record,
/// never its siblings and never the rest of the file.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ImportWriteError {
    #[error(
        "snippet id {id:?} already exists here with a different body; an import never overwrites a record"
    )]
    Conflict { id: String },
    #[error("snippet id {id:?} is already deleted here; an import never resurrects a tombstone")]
    Tombstone { id: String },
    #[error("{0}")]
    Capacity(SnippetError),
    #[error("{0}")]
    Store(SnippetError),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SnippetError {
    #[error("snippet description must be non-empty and no longer than {max_bytes} bytes")]
    DescriptionBound { max_bytes: usize },
    #[error("snippet command must be 1..={max_bytes} bytes and contain no NUL")]
    CommandBound { max_bytes: usize },
    #[error("snippet tag count exceeds the maximum of {max_tags}")]
    TagCountBound { max_tags: usize },
    #[error("snippet tag must be non-empty and no longer than {max_bytes} bytes")]
    TagBound { max_bytes: usize },
    #[error("snippet record count would exceed the maximum of {max_records}")]
    RecordCountBound { max_records: usize },
    #[error("snippet command bytes would exceed the total limit of {max_bytes}")]
    TotalCommandBytesBound { max_bytes: usize },
    #[error("snippet revision conflict for {id:?}: expected {expected:?}, current {current:?}")]
    RevisionConflict {
        id: String,
        expected: Option<u64>,
        current: Option<u64>,
    },
    #[error("a new snippet cannot carry an expected revision")]
    CreateWithRevision,
    #[error("snippet request id conflicts with an existing create")]
    RequestIdConflict,
    #[error("snippet revision is outside SQLite's signed 64-bit range")]
    RevisionOutOfRange,
    #[error("snippet revision cannot be incremented further")]
    RevisionExhausted,
    #[error("snippet {id:?} was not found")]
    NotFound { id: String },
    #[error("snippet {id:?} is already deleted")]
    AlreadyDeleted { id: String },
    #[error("snippet title {description:?} matches {ids:?}")]
    AmbiguousDescription {
        description: String,
        ids: Vec<String>,
    },
    #[error("snippet record is corrupt: {0}")]
    CorruptRecord(String),
    #[error("snippet database error: {0}")]
    Database(String),
    #[error("snippet encoding error: {0}")]
    Encoding(String),
}

#[derive(Clone)]
pub struct SnippetStore {
    pool: SqlitePool,
}

impl SnippetStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn list(&self) -> Result<Vec<Snippet>, SnippetError> {
        let query = format!("{SELECT_SNIPPET} WHERE deleted = 0 ORDER BY id");
        let rows = sqlx::query_as::<_, StoredSnippet>(&query)
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.into_iter().map(Snippet::try_from).collect()
    }

    pub async fn unique_by_description(
        &self,
        description: &str,
    ) -> Result<Option<Snippet>, SnippetError> {
        let query = format!("{SELECT_SNIPPET} WHERE deleted = 0 AND description = ? ORDER BY id");
        let rows = sqlx::query_as::<_, StoredSnippet>(&query)
            .bind(description.trim())
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        match rows.len() {
            0 => Ok(None),
            1 => rows.into_iter().next().map(Snippet::try_from).transpose(),
            _ => Err(SnippetError::AmbiguousDescription {
                description: description.trim().to_string(),
                ids: rows.into_iter().map(|row| row.id).collect(),
            }),
        }
    }

    pub async fn upsert(
        &self,
        input: SnippetUpsert,
        expected_revision: Option<u64>,
    ) -> Result<Snippet, SnippetError> {
        let is_create = input.id.is_none();
        let mut tx = begin_immediate(&self.pool).await.map_err(database_error)?;
        if is_create {
            if let Some(request_id) = input.request_id.as_deref() {
                // The first committed create owns its request id; retries return that row unchanged.
                if let Some(existing) =
                    find_by_request_id_in_transaction(&mut tx, request_id).await?
                {
                    tx.commit().await.map_err(database_error)?;
                    return Ok(existing);
                }
            }
        }

        let description = input.description.trim().to_string();
        validate_input(&description, &input.command, &input.tag)?;
        let expected_revision_db = encode_revision(expected_revision)?;
        if is_create && expected_revision.is_some() {
            return Err(SnippetError::CreateWithRevision);
        }

        let id = input.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let tag = serde_json::to_string(&input.tag)
            .map_err(|error| SnippetError::Encoding(error.to_string()))?;
        let folders = serde_json::to_string(&input.folders)
            .map_err(|error| SnippetError::Encoding(error.to_string()))?;
        let favorite = if input.favorite { 1_i64 } else { 0_i64 };
        let stored_request_id = if is_create {
            input.request_id.as_deref()
        } else {
            None
        };
        let now = now_seconds();

        let current = find_in_transaction(&mut tx, &id).await?;
        if let Some(existing) = current.as_ref() {
            if existing.deleted {
                return Err(SnippetError::AlreadyDeleted { id });
            }
            if expected_revision != Some(existing.revision) {
                return Err(revision_conflict(
                    &id,
                    expected_revision,
                    Some(existing.revision),
                ));
            }
        } else if expected_revision.is_some() {
            return Err(revision_conflict(&id, expected_revision, None));
        }

        // The immediate transaction serializes this read with every writer, so
        // both caps derive from authoritative live rows without a second table
        // that could drift from the records.
        let totals = read_live_totals(&mut tx).await?;
        let total_records = if current.is_none() {
            totals.total_records.saturating_add(1)
        } else {
            totals.total_records
        };
        if total_records > MAX_SNIPPETS as i64 {
            return Err(SnippetError::RecordCountBound {
                max_records: MAX_SNIPPETS,
            });
        }
        let previous_command_bytes = current
            .as_ref()
            .map(|snippet| snippet.command.len() as i64)
            .unwrap_or(0);
        let total_command_bytes = totals
            .total_command_bytes
            .saturating_sub(previous_command_bytes)
            .saturating_add(input.command.len() as i64);
        if total_command_bytes > MAX_TOTAL_COMMAND_BYTES as i64 {
            return Err(SnippetError::TotalCommandBytesBound {
                max_bytes: MAX_TOTAL_COMMAND_BYTES,
            });
        }

        match current.as_ref() {
            Some(existing) => {
                let revision = next_revision(existing.revision)?;
                let result = sqlx::query(
                    "UPDATE user_snippets SET description = ?, command = ?, tag = ?, output = ?, folders = ?, favorite = ?, updated_at = ?, revision = ? WHERE id = ? AND revision = ? AND deleted = 0",
                )
                .bind(&description)
                .bind(&input.command)
                .bind(&tag)
                .bind(&input.output)
                .bind(&folders)
                .bind(favorite)
                .bind(now)
                .bind(i64::try_from(revision).map_err(|_| SnippetError::RevisionOutOfRange)?)
                .bind(&id)
                .bind(expected_revision_db.ok_or_else(|| {
                    revision_conflict(&id, expected_revision, Some(existing.revision))
                })?)
                .execute(&mut **tx)
                .await
                .map_err(database_error)?;
                if result.rows_affected() != 1 {
                    return Err(revision_conflict(&id, expected_revision, None));
                }
            }
            None => {
                sqlx::query(
                    "INSERT INTO user_snippets (id, description, command, tag, output, folders, favorite, created_at, updated_at, device_id, deleted, origin_library, revision, request_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, '', 0, '', 1, ?)",
                )
                .bind(&id)
                .bind(&description)
                .bind(&input.command)
                .bind(&tag)
                .bind(&input.output)
                .bind(&folders)
                .bind(favorite)
                .bind(now)
                .bind(now)
                .bind(stored_request_id)
                .execute(&mut **tx)
                .await
                .map_err(database_error)?;
            }
        }
        let snippet = find_in_transaction(&mut tx, &id)
            .await?
            .ok_or_else(|| SnippetError::NotFound { id: id.clone() })?;
        tx.commit().await.map_err(database_error)?;
        Ok(snippet)
    }

    pub async fn delete(&self, id: &str, expected_revision: u64) -> Result<Snippet, SnippetError> {
        let expected_revision_db =
            encode_revision(Some(expected_revision))?.ok_or(SnippetError::RevisionOutOfRange)?;
        let mut tx = begin_immediate(&self.pool).await.map_err(database_error)?;
        let current = find_in_transaction(&mut tx, id)
            .await?
            .ok_or_else(|| SnippetError::NotFound { id: id.to_string() })?;
        if current.deleted {
            return Err(SnippetError::AlreadyDeleted { id: id.to_string() });
        }
        if current.revision != expected_revision {
            return Err(revision_conflict(
                id,
                Some(expected_revision),
                Some(current.revision),
            ));
        }
        let revision = next_revision(current.revision)?;
        let result = sqlx::query(
            "UPDATE user_snippets SET deleted = 1, updated_at = ?, revision = ? WHERE id = ? AND revision = ? AND deleted = 0",
        )
        .bind(now_seconds())
        .bind(i64::try_from(revision).map_err(|_| SnippetError::RevisionOutOfRange)?)
        .bind(id)
        .bind(expected_revision_db)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
        if result.rows_affected() != 1 {
            return Err(revision_conflict(id, Some(expected_revision), None));
        }
        let snippet = find_in_transaction(&mut tx, id)
            .await?
            .ok_or_else(|| SnippetError::NotFound { id: id.to_string() })?;
        tx.commit().await.map_err(database_error)?;
        Ok(snippet)
    }

    /// Every record, tombstones included. An export carries identity, so a
    /// deleted record is written as the tombstone it is.
    pub async fn list_all(&self) -> Result<Vec<Snippet>, SnippetError> {
        let query = format!("{SELECT_SNIPPET} ORDER BY id");
        let rows = sqlx::query_as::<_, StoredSnippet>(&query)
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        rows.into_iter().map(Snippet::try_from).collect()
    }

    /// Write one imported record with every field the file carried. The id is
    /// never re-keyed: an identical record is skipped, a different body under
    /// the same id and a tombstone are refused.
    pub async fn import_record(
        &self,
        input: SnippetImport,
    ) -> Result<ImportedRecord, ImportWriteError> {
        let mut tx = begin_immediate(&self.pool)
            .await
            .map_err(|error| ImportWriteError::Store(database_error(error)))?;
        let current = find_in_transaction(&mut tx, &input.id)
            .await
            .map_err(ImportWriteError::Store)?;
        if let Some(existing) = current {
            // Re-importing the same tombstone is idempotent; turning one live
            // is a resurrection this writer refuses.
            if existing.deleted && !input.deleted {
                return Err(ImportWriteError::Tombstone { id: input.id });
            }
            let identical = existing.deleted == input.deleted
                && existing.description == input.description
                && existing.command == input.command
                && existing.tag == input.tag
                && existing.output == input.output
                && existing.folders == input.folders
                && existing.favorite == input.favorite
                && existing.created_at == input.created_at
                && existing.updated_at == input.updated_at
                && existing.device_id == input.device_id;
            if !identical {
                return Err(ImportWriteError::Conflict { id: input.id });
            }
            tx.commit()
                .await
                .map_err(|error| ImportWriteError::Store(database_error(error)))?;
            return Ok(ImportedRecord::Skipped(existing));
        }
        let totals = read_live_totals(&mut tx)
            .await
            .map_err(ImportWriteError::Store)?;
        // A tombstone reserves identity without consuming live capacity.
        if !input.deleted {
            if totals.total_records.saturating_add(1) > MAX_SNIPPETS as i64 {
                return Err(ImportWriteError::Capacity(SnippetError::RecordCountBound {
                    max_records: MAX_SNIPPETS,
                }));
            }
            let total_command_bytes = totals
                .total_command_bytes
                .saturating_add(input.command.len() as i64);
            if total_command_bytes > MAX_TOTAL_COMMAND_BYTES as i64 {
                return Err(ImportWriteError::Capacity(
                    SnippetError::TotalCommandBytesBound {
                        max_bytes: MAX_TOTAL_COMMAND_BYTES,
                    },
                ));
            }
        }
        let tag = serde_json::to_string(&input.tag)
            .map_err(|error| ImportWriteError::Store(SnippetError::Encoding(error.to_string())))?;
        let folders = serde_json::to_string(&input.folders)
            .map_err(|error| ImportWriteError::Store(SnippetError::Encoding(error.to_string())))?;
        sqlx::query(
            "INSERT INTO user_snippets (id, description, command, tag, output, folders, favorite, created_at, updated_at, device_id, deleted, origin_library, revision, request_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, NULL)",
        )
        .bind(&input.id)
        .bind(&input.description)
        .bind(&input.command)
        .bind(&tag)
        .bind(&input.output)
        .bind(&folders)
        .bind(if input.favorite { 1_i64 } else { 0_i64 })
        .bind(input.created_at)
        .bind(input.updated_at)
        .bind(&input.device_id)
        .bind(if input.deleted { 1_i64 } else { 0_i64 })
        .bind(&input.origin_library)
        .execute(&mut **tx)
        .await
        .map_err(|error| ImportWriteError::Store(database_error(error)))?;
        let snippet = find_in_transaction(&mut tx, &input.id)
            .await
            .map_err(ImportWriteError::Store)?
            .ok_or_else(|| {
                ImportWriteError::Store(SnippetError::NotFound {
                    id: input.id.clone(),
                })
            })?;
        tx.commit()
            .await
            .map_err(|error| ImportWriteError::Store(database_error(error)))?;
        Ok(ImportedRecord::Inserted(snippet))
    }
}

#[derive(FromRow)]
struct StoredSnippet {
    id: String,
    description: String,
    command: String,
    tag: String,
    output: String,
    folders: String,
    favorite: i64,
    created_at: i64,
    updated_at: i64,
    device_id: String,
    deleted: i64,
    origin_library: String,
    revision: i64,
}

impl TryFrom<StoredSnippet> for Snippet {
    type Error = SnippetError;

    fn try_from(row: StoredSnippet) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            description: row.description,
            command: row.command,
            tag: decode_list(row.tag, "tag")?,
            output: row.output,
            folders: decode_list(row.folders, "folders")?,
            favorite: row.favorite == 1,
            created_at: row.created_at,
            updated_at: row.updated_at,
            device_id: row.device_id,
            deleted: row.deleted == 1,
            origin_library: row.origin_library,
            revision: u64::try_from(row.revision)
                .map_err(|_| SnippetError::CorruptRecord("revision is negative".to_string()))?,
        })
    }
}

struct SnippetTotals {
    total_records: i64,
    total_command_bytes: i64,
}

async fn find_in_transaction(
    connection: &mut SqliteConnection,
    id: &str,
) -> Result<Option<Snippet>, SnippetError> {
    let query = format!("{SELECT_SNIPPET} WHERE id = ?");
    sqlx::query_as::<_, StoredSnippet>(&query)
        .bind(id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(database_error)?
        .map(Snippet::try_from)
        .transpose()
}

async fn read_live_totals(
    connection: &mut SqliteConnection,
) -> Result<SnippetTotals, SnippetError> {
    let (total_records, total_command_bytes): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(length(CAST(command AS BLOB))), 0) FROM user_snippets WHERE deleted = 0",
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database_error)?;
    Ok(SnippetTotals {
        total_records,
        total_command_bytes,
    })
}

async fn find_by_request_id_in_transaction(
    connection: &mut SqliteConnection,
    request_id: &str,
) -> Result<Option<Snippet>, SnippetError> {
    let query = format!("{SELECT_SNIPPET} WHERE request_id = ?");
    let row = sqlx::query_as::<_, StoredSnippet>(&query)
        .bind(request_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(database_error)?;
    row.map(Snippet::try_from).transpose()
}

fn validate_input(description: &str, command: &str, tags: &[String]) -> Result<(), SnippetError> {
    if description.is_empty() || description.len() > MAX_DESCRIPTION_BYTES {
        return Err(SnippetError::DescriptionBound {
            max_bytes: MAX_DESCRIPTION_BYTES,
        });
    }
    if command.is_empty() || command.len() > MAX_COMMAND_BYTES || command.contains('\0') {
        return Err(SnippetError::CommandBound {
            max_bytes: MAX_COMMAND_BYTES,
        });
    }
    if tags.len() > MAX_TAGS {
        return Err(SnippetError::TagCountBound { max_tags: MAX_TAGS });
    }
    if tags
        .iter()
        .any(|tag| tag.is_empty() || tag.len() > MAX_TAG_BYTES)
    {
        return Err(SnippetError::TagBound {
            max_bytes: MAX_TAG_BYTES,
        });
    }
    Ok(())
}

fn encode_revision(revision: Option<u64>) -> Result<Option<i64>, SnippetError> {
    revision
        .map(|value| i64::try_from(value).map_err(|_| SnippetError::RevisionOutOfRange))
        .transpose()
}

fn next_revision(revision: u64) -> Result<u64, SnippetError> {
    revision
        .checked_add(1)
        .ok_or(SnippetError::RevisionExhausted)
}

fn revision_conflict(id: &str, expected: Option<u64>, current: Option<u64>) -> SnippetError {
    SnippetError::RevisionConflict {
        id: id.to_string(),
        expected,
        current,
    }
}

fn decode_list(value: String, field: &str) -> Result<Vec<String>, SnippetError> {
    serde_json::from_str(&value)
        .map_err(|error| SnippetError::CorruptRecord(format!("invalid {field} JSON: {error}")))
}

fn database_error(error: sqlx::Error) -> SnippetError {
    if let sqlx::Error::Database(database_error) = &error {
        if database_error.is_unique_violation()
            && database_error
                .message()
                .contains("user_snippets.request_id")
        {
            return SnippetError::RequestIdConflict;
        }
    }
    SnippetError::Database(error.to_string())
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    async fn isolated_pool() -> SqlitePool {
        let name = format!("snippets_{}", Uuid::new_v4().simple());
        let options =
            SqliteConnectOptions::from_str(&format!("file:{name}?mode=memory&cache=shared"))
                .expect("valid in-memory sqlite options")
                .create_if_missing(true)
                .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect isolated snippets database");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrations run inside the isolated pool helper");
        pool
    }

    fn input(description: &str, command: &str) -> SnippetUpsert {
        SnippetUpsert::new(description, command)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippets_round_trip_all_fields_and_preserve_literal_command_data() {
        let store = SnippetStore::new(isolated_pool().await);
        let mut write = input(" compile ", "echo <name=default>\n");
        write.id = Some("legacy-id-verbatim".to_string());
        write.tag = vec!["build".to_string(), "rust".to_string()];
        write.output = "output is data".to_string();
        write.folders = vec!["src".to_string()];
        write.favorite = true;
        let record = store.upsert(write, None).await.expect("create imported id");
        assert_eq!(record.id, "legacy-id-verbatim");
        assert_eq!(record.description, "compile");
        assert_eq!(record.command, "echo <name=default>\n");
        assert_eq!(record.tag, ["build", "rust"]);
        assert_eq!(record.output, "output is data");
        assert_eq!(record.folders, ["src"]);
        assert!(record.favorite);
        assert!(record.created_at > 0);
        assert_eq!(record.updated_at, record.created_at);
        assert_eq!(record.device_id, "");
        assert!(!record.deleted);
        assert_eq!(record.origin_library, "");
        assert_eq!(record.revision, 1);
        assert_eq!(store.list().await.expect("list snippets"), [record]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippet_create_replay_returns_the_same_row_once() {
        let store = SnippetStore::new(isolated_pool().await);
        let mut first_input = input("compile", "echo first");
        first_input.request_id = Some("request-r".to_string());
        let first = store
            .upsert(first_input, None)
            .await
            .expect("create first row");
        let mut retry_input = input("compile", "echo first");
        retry_input.request_id = Some("request-r".to_string());
        let retry = store
            .upsert(retry_input, None)
            .await
            .expect("replay create");
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM user_snippets WHERE request_id = 'request-r'")
                .fetch_one(&store.pool)
                .await
                .expect("count rows for request id");
        assert_eq!(retry, first);
        assert_eq!(count, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippet_create_replay_with_different_body_keeps_first_row() {
        let store = SnippetStore::new(isolated_pool().await);
        let mut first_input = input("first title", "echo first");
        first_input.request_id = Some("first-body-request".to_string());
        let first = store
            .upsert(first_input, None)
            .await
            .expect("create first row");
        let mut retry_input = input("replacement title", "echo replacement");
        retry_input.request_id = Some("first-body-request".to_string());
        let retry = store
            .upsert(retry_input, None)
            .await
            .expect("replay create with a changed body");
        assert_eq!(retry, first);
        assert_eq!(retry.description, "first title");
        assert_eq!(retry.command, "echo first");
        assert_eq!(retry.revision, first.revision);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippet_creates_with_different_request_ids_make_two_rows() {
        let store = SnippetStore::new(isolated_pool().await);
        let mut first_input = input("first", "echo first");
        first_input.request_id = Some("request-one".to_string());
        let first = store
            .upsert(first_input, None)
            .await
            .expect("create first row");
        let mut second_input = input("second", "echo second");
        second_input.request_id = Some("request-two".to_string());
        let second = store
            .upsert(second_input, None)
            .await
            .expect("create second row");
        assert_ne!(first.id, second.id);
        assert_eq!(store.list().await.expect("list rows").len(), 2);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippet_update_leaves_request_id_null() {
        let store = SnippetStore::new(isolated_pool().await);
        let mut inserted = input("legacy", "echo before");
        inserted.id = Some("legacy-id".to_string());
        inserted.request_id = Some("not-for-explicit-id".to_string());
        let first = store
            .upsert(inserted, None)
            .await
            .expect("insert an explicit legacy id");
        let mut update = input("legacy", "echo after");
        update.id = Some(first.id.clone());
        update.request_id = Some("update-request".to_string());
        let updated = store
            .upsert(update, Some(first.revision))
            .await
            .expect("update current revision");
        let stored_request_id: Option<String> =
            sqlx::query_scalar("SELECT request_id FROM user_snippets WHERE id = ?")
                .bind(&updated.id)
                .fetch_one(&store.pool)
                .await
                .expect("read nullable request id");
        assert_eq!(updated.revision, first.revision + 1);
        assert_eq!(stored_request_id, None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippet_update_does_not_claim_create_request_id() {
        let store = SnippetStore::new(isolated_pool().await);
        let mut create = input("original", "echo original");
        create.request_id = Some("create-request".to_string());
        let first = store
            .upsert(create, None)
            .await
            .expect("create original row");
        let mut update = input("edited", "echo edited");
        update.id = Some(first.id.clone());
        update.request_id = Some("update-request".to_string());
        let updated = store
            .upsert(update, Some(first.revision))
            .await
            .expect("update original row");
        let mut replay = input("ignored", "echo ignored");
        replay.request_id = Some("create-request".to_string());
        let replayed = store
            .upsert(replay, None)
            .await
            .expect("original create request still resolves to its row");
        assert_eq!(replayed, updated);
        assert_eq!(store.list().await.expect("one row after replay").len(), 1);
        let mut new_create = input("new", "echo new");
        new_create.request_id = Some("update-request".to_string());
        let new_row = store
            .upsert(new_create, None)
            .await
            .expect("an update request id was not recorded as a create");
        assert_ne!(new_row.id, updated.id);
        assert_eq!(
            store.list().await.expect("two rows after new create").len(),
            2
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippet_request_id_unique_index_returns_typed_refusal() {
        let store = SnippetStore::new(isolated_pool().await);
        let unique: i64 = sqlx::query_scalar(
            "SELECT \"unique\" FROM pragma_index_list('user_snippets') WHERE name = 'user_snippets_request_id_unique'",
        )
        .fetch_one(&store.pool)
        .await
        .expect("find unique request id index");
        assert_eq!(unique, 1);
        let mut first_input = input("first", "echo first");
        first_input.request_id = Some("duplicate-request".to_string());
        store
            .upsert(first_input, None)
            .await
            .expect("create indexed request id");
        let duplicate = sqlx::query(
            "INSERT INTO user_snippets (id, description, command, tag, output, folders, favorite, created_at, updated_at, device_id, deleted, origin_library, revision, request_id) VALUES ('duplicate-row', 'second', 'echo second', '[]', '', '[]', 0, 1, 1, '', 0, '', 1, 'duplicate-request')",
        )
        .execute(&store.pool)
        .await
        .expect_err("unique request id index rejects a duplicate");
        assert_eq!(database_error(duplicate), SnippetError::RequestIdConflict);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippets_tombstone_keeps_identity_and_recreation_gets_a_new_uuid() {
        let store = SnippetStore::new(isolated_pool().await);
        let created = store
            .upsert(input("first", "body"), None)
            .await
            .expect("create snippet");
        assert_eq!(Uuid::parse_str(&created.id).unwrap().get_version_num(), 4);
        let deleted = store
            .delete(&created.id, created.revision)
            .await
            .expect("tombstone snippet");
        assert!(deleted.deleted);
        assert_eq!(deleted.id, created.id);
        assert_eq!(deleted.revision, created.revision + 1);
        assert!(store.list().await.expect("list live snippets").is_empty());
        let kept_id: String = sqlx::query_scalar("SELECT id FROM user_snippets WHERE id = ?")
            .bind(&created.id)
            .fetch_one(&store.pool)
            .await
            .expect("tombstone row remains");
        assert_eq!(kept_id, created.id);
        let recreated = store
            .upsert(input("first", "body"), None)
            .await
            .expect("recreate with a new identity");
        assert_ne!(recreated.id, created.id);
        assert_eq!(
            store.list().await.expect("list recreated snippet"),
            [recreated]
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippets_compare_and_set_refuses_stale_upsert_and_delete() {
        let store = SnippetStore::new(isolated_pool().await);
        let mut create = input("title", "one");
        create.id = Some("stable-id".to_string());
        let first = store.upsert(create, None).await.expect("create snippet");
        let mut edit = input("title", "two");
        edit.id = Some(first.id.clone());
        let second = store
            .upsert(edit, Some(first.revision))
            .await
            .expect("update current revision");
        assert_eq!(second.revision, first.revision + 1);
        let mut stale = input("title", "stale");
        stale.id = Some(first.id.clone());
        assert!(matches!(
            store.upsert(stale, Some(first.revision)).await,
            Err(SnippetError::RevisionConflict {
                current: Some(2),
                ..
            })
        ));
        assert!(matches!(
            store.delete(&first.id, first.revision).await,
            Err(SnippetError::RevisionConflict {
                current: Some(2),
                ..
            })
        ));
        store
            .delete(&first.id, second.revision)
            .await
            .expect("delete current revision");
        assert!(matches!(
            store.delete(&first.id, second.revision + 1).await,
            Err(SnippetError::AlreadyDeleted { .. })
        ));
        assert!(matches!(
            store.delete("absent", 1).await,
            Err(SnippetError::NotFound { .. })
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippets_duplicate_descriptions_refuse_title_only_resolution() {
        let store = SnippetStore::new(isolated_pool().await);
        for id in ["id-b", "id-a"] {
            let mut write = input("same title", "body");
            write.id = Some(id.to_string());
            store
                .upsert(write, None)
                .await
                .expect("create duplicate label");
        }
        assert!(matches!(
            store.unique_by_description("same title").await,
            Err(SnippetError::AmbiguousDescription { ids, .. }) if ids == ["id-a", "id-b"]
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippets_bounds_are_typed_refusals_without_truncation() {
        let store = SnippetStore::new(isolated_pool().await);
        assert!(matches!(
            store.upsert(input(" ", "body"), None).await,
            Err(SnippetError::DescriptionBound {
                max_bytes: MAX_DESCRIPTION_BYTES
            })
        ));
        assert!(matches!(
            store
                .upsert(input(&"d".repeat(MAX_DESCRIPTION_BYTES + 1), "body"), None)
                .await,
            Err(SnippetError::DescriptionBound {
                max_bytes: MAX_DESCRIPTION_BYTES
            })
        ));
        assert!(matches!(
            store.upsert(input("title", ""), None).await,
            Err(SnippetError::CommandBound {
                max_bytes: MAX_COMMAND_BYTES
            })
        ));
        assert!(matches!(
            store
                .upsert(input("title", &"x".repeat(MAX_COMMAND_BYTES + 1)), None)
                .await,
            Err(SnippetError::CommandBound {
                max_bytes: MAX_COMMAND_BYTES
            })
        ));
        assert!(matches!(
            store.upsert(input("title", "has\0nul"), None).await,
            Err(SnippetError::CommandBound {
                max_bytes: MAX_COMMAND_BYTES
            })
        ));
        let mut too_many_tags = input("title", "body");
        too_many_tags.tag = vec!["tag".to_string(); MAX_TAGS + 1];
        assert!(matches!(
            store.upsert(too_many_tags, None).await,
            Err(SnippetError::TagCountBound { max_tags: MAX_TAGS })
        ));
        for invalid_tag in [String::new(), "t".repeat(MAX_TAG_BYTES + 1)] {
            let mut write = input("title", "body");
            write.tag = vec![invalid_tag];
            assert!(matches!(
                store.upsert(write, None).await,
                Err(SnippetError::TagBound {
                    max_bytes: MAX_TAG_BYTES
                })
            ));
        }
        assert!(store.list().await.expect("list after refusals").is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippets_total_record_bound_uses_live_rows_and_tombstones_release_capacity() {
        let store = SnippetStore::new(isolated_pool().await);
        for index in 0..MAX_SNIPPETS {
            let mut write = input("title", "x");
            write.id = Some(format!("record-{index}"));
            store
                .upsert(write, None)
                .await
                .expect("create bounded record");
        }
        assert!(matches!(
            store.upsert(input("extra", "x"), None).await,
            Err(SnippetError::RecordCountBound {
                max_records: MAX_SNIPPETS
            })
        ));
        store
            .delete("record-0", 1)
            .await
            .expect("tombstone releases live-record capacity");
        store
            .upsert(input("replacement", "x"), None)
            .await
            .expect("a tombstone does not consume the live-record cap");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn snippets_total_command_bytes_bound_uses_utf8_bytes_and_live_rows() {
        let store = SnippetStore::new(isolated_pool().await);
        let command = "🦀".repeat(MAX_COMMAND_BYTES / "🦀".len());
        assert_eq!(command.len(), MAX_COMMAND_BYTES);
        for index in 0..(MAX_TOTAL_COMMAND_BYTES / MAX_COMMAND_BYTES) {
            let mut write = input("title", &command);
            write.id = Some(format!("record-{index}"));
            store
                .upsert(write, None)
                .await
                .expect("fill command-byte bound with multibyte UTF-8");
        }
        assert!(matches!(
            store.upsert(input("extra", "x"), None).await,
            Err(SnippetError::TotalCommandBytesBound {
                max_bytes: MAX_TOTAL_COMMAND_BYTES
            })
        ));
        store
            .delete("record-0", 1)
            .await
            .expect("tombstone releases live command-byte capacity");
        store
            .upsert(input("replacement", &command), None)
            .await
            .expect("a tombstone does not consume the live command-byte cap");
    }
}
