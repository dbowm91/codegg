use sqlx::{Connection, SqlitePool};

use crate::error::StorageError;

pub async fn migrate(pool: &SqlitePool) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS migration_version (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            version INTEGER NOT NULL DEFAULT 0
        )
        "#,
    )
    .execute(pool)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    let current_version: i64 = sqlx::query_scalar(
        "SELECT COALESCE((SELECT version FROM migration_version WHERE id = 1), 0)",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    if current_version < 1 {
        migrate_and_record(pool, 1).await?;
    }
    if current_version < 2 {
        migrate_and_record(pool, 2).await?;
    }
    if current_version < 3 {
        migrate_and_record(pool, 3).await?;
    }
    if current_version < 4 {
        migrate_and_record(pool, 4).await?;
    }
    if current_version < 5 {
        migrate_and_record(pool, 5).await?;
    }
    if current_version < 6 {
        migrate_and_record(pool, 6).await?;
    }
    if current_version < 7 {
        migrate_and_record(pool, 7).await?;
    }
    if current_version < 8 {
        migrate_and_record(pool, 8).await?;
    }
    if current_version < 9 {
        migrate_and_record(pool, 9).await?;
    }
    if current_version < 10 {
        migrate_and_record(pool, 10).await?;
    }
    if current_version < 11 {
        migrate_and_record(pool, 11).await?;
    }
    if current_version < 12 {
        migrate_and_record(pool, 12).await?;
    }
    if current_version < 13 {
        migrate_and_record(pool, 13).await?;
    }
    if current_version < 14 {
        migrate_and_record(pool, 14).await?;
    }
    if current_version < 15 {
        migrate_and_record(pool, 15).await?;
    }
    if current_version < 16 {
        migrate_and_record(pool, 16).await?;
    }
    if current_version < 17 {
        migrate_and_record(pool, 17).await?;
    }
    if current_version < 18 {
        migrate_and_record(pool, 18).await?;
    }
    if current_version < 19 {
        migrate_and_record(pool, 19).await?;
    }
    if current_version < 20 {
        migrate_and_record(pool, 20).await?;
    }
    if current_version < 21 {
        migrate_and_record(pool, 21).await?;
    }
    if current_version < 22 {
        migrate_and_record(pool, 22).await?;
    }
    if current_version < 23 {
        migrate_and_record(pool, 23).await?;
    }
    if current_version < 24 {
        migrate_and_record(pool, 24).await?;
    }
    if current_version < 25 {
        migrate_and_record(pool, 25).await?;
    }
    if current_version < 26 {
        migrate_and_record(pool, 26).await?;
    }
    if current_version < 27 {
        migrate_and_record(pool, 27).await?;
    }
    if current_version < 28 {
        migrate_and_record(pool, 28).await?;
    }
    if current_version < 29 {
        migrate_and_record(pool, 29).await?;
    }
    if current_version < 30 {
        migrate_and_record(pool, 30).await?;
    }
    if current_version < 31 {
        migrate_and_record(pool, 31).await?;
    }
    if current_version < 32 {
        migrate_and_record(pool, 32).await?;
    }
    if current_version < 33 {
        migrate_and_record(pool, 33).await?;
    }
    if current_version < 34 {
        migrate_and_record(pool, 34).await?;
    }
    if current_version < 35 {
        migrate_and_record(pool, 35).await?;
    }
    if current_version < 36 {
        migrate_and_record(pool, 36).await?;
    }
    if current_version < 37 {
        migrate_and_record(pool, 37).await?;
    }
    if current_version < 38 {
        migrate_and_record(pool, 38).await?;
    }
    if current_version < 39 {
        migrate_and_record(pool, 39).await?;
    }
    if current_version < 40 {
        migrate_and_record(pool, 40).await?;
    }
    if current_version < 41 {
        migrate_and_record(pool, 41).await?;
    }
    if current_version < 42 {
        migrate_and_record(pool, 42).await?;
    }
    if current_version < 43 {
        migrate_and_record(pool, 43).await?;
    }
    if current_version < 44 {
        migrate_and_record(pool, 44).await?;
    }
    if current_version < 45 {
        migrate_and_record(pool, 45).await?;
    }
    if current_version < 46 {
        migrate_and_record(pool, 46).await?;
    }
    if current_version < 47 {
        migrate_and_record(pool, 47).await?;
    }
    if current_version < 48 {
        migrate_and_record(pool, 48).await?;
    }
    if current_version < 49 {
        migrate_and_record(pool, 49).await?;
    }
    if current_version < 50 {
        migrate_and_record(pool, 50).await?;
    }
    if current_version < 51 {
        migrate_and_record(pool, 51).await?;
    }
    if current_version < 52 {
        migrate_and_record(pool, 52).await?;
    }
    if current_version < 53 {
        migrate_and_record(pool, 53).await?;
    }
    if current_version < 54 {
        migrate_and_record(pool, 54).await?;
    }
    if current_version < 55 {
        migrate_and_record(pool, 55).await?;
    }
    if current_version < 56 {
        migrate_and_record(pool, 56).await?;
    }
    if current_version < 57 {
        migrate_and_record(pool, 57).await?;
    }
    if current_version < 58 {
        migrate_and_record(pool, 58).await?;
    }
    if current_version < 59 {
        migrate_and_record(pool, 59).await?;
    }
    if current_version < 60 {
        migrate_and_record(pool, 60).await?;
    }
    if current_version < 61 {
        migrate_and_record(pool, 61).await?;
    }
    if current_version < 62 {
        migrate_and_record(pool, 62).await?;
    }
    if current_version < 63 {
        migrate_and_record(pool, 63).await?;
    }
    if current_version < 64 {
        migrate_and_record(pool, 64).await?;
    }
    if current_version < 65 {
        migrate_and_record(pool, 65).await?;
    }
    if current_version < 66 {
        migrate_and_record(pool, 66).await?;
    }
    if current_version < 67 {
        migrate_and_record(pool, 67).await?;
    }
    if current_version < 68 {
        migrate_and_record(pool, 68).await?;
    }
    if current_version < 69 {
        migrate_and_record(pool, 69).await?;
    }
    if current_version < 70 {
        migrate_and_record(pool, 70).await?;
    }
    if current_version < 71 {
        migrate_and_record(pool, 71).await?;
    }
    if current_version < 72 {
        migrate_and_record(pool, 72).await?;
    }
    if current_version < 73 {
        migrate_and_record(pool, 73).await?;
    }
    if current_version < 74 {
        migrate_and_record(pool, 74).await?;
    }
    if current_version < 75 {
        migrate_and_record(pool, 75).await?;
    }
    if current_version < 76 {
        migrate_and_record(pool, 76).await?;
    }
    if current_version < 77 {
        migrate_and_record(pool, 77).await?;
    }
    if current_version < 78 {
        migrate_and_record(pool, 78).await?;
    }
    if current_version < 79 {
        migrate_and_record(pool, 79).await?;
    }
    if current_version < 80 {
        migrate_and_record(pool, 80).await?;
    }
    if current_version < 81 {
        migrate_and_record(pool, 81).await?;
    }
    if current_version < 82 {
        migrate_and_record(pool, 82).await?;
    }
    if current_version < 83 {
        migrate_and_record(pool, 83).await?;
    }
    if current_version < 84 {
        migrate_and_record(pool, 84).await?;
    }
    if current_version < 85 {
        migrate_and_record(pool, 85).await?;
    }
    if current_version < 86 {
        migrate_and_record(pool, 86).await?;
    }
    if current_version < 87 {
        migrate_and_record(pool, 87).await?;
    }
    // The provider-reasoning-control branch's reasoning-selection column was
    // v84 on that branch and is v88 here: `main` had already published v84.
    if current_version < 88 {
        migrate_and_record(pool, 88).await?;
    }
    if current_version < 89 {
        migrate_and_record(pool, 89).await?;
    }
    if current_version < 90 {
        migrate_and_record(pool, 90).await?;
    }
    if current_version < 91 {
        migrate_and_record(pool, 91).await?;
    }
    if current_version < 92 {
        migrate_and_record(pool, 92).await?;
    }
    if current_version < 93 {
        migrate_and_record(pool, 93).await?;
    }
    // The durable skill-promotion record. It is
    // keyed on the canonical workspace, so the daemon is the only writer.
    if current_version < 94 {
        migrate_and_record(pool, 94).await?;
    }
    if current_version < 95 {
        migrate_and_record(pool, 95).await?;
    }
    if current_version < 96 {
        migrate_and_record(pool, 96).await?;
    }
    if current_version < 97 {
        migrate_and_record(pool, 97).await?;
    }
    if current_version < 98 {
        migrate_and_record(pool, 98).await?;
    }
    if current_version < 99 {
        migrate_and_record(pool, 99).await?;
    }
    if current_version < 100 {
        migrate_and_record(pool, 100).await?;
    }
    if current_version < 101 {
        migrate_and_record(pool, 101).await?;
    }
    if current_version < 102 {
        migrate_and_record(pool, 102).await?;
    }
    if current_version < 103 {
        migrate_and_record(pool, 103).await?;
    }
    if current_version < 104 {
        migrate_and_record(pool, 104).await?;
    }
    if current_version < 105 {
        migrate_and_record(pool, 105).await?;
    }
    if current_version < 106 {
        migrate_and_record(pool, 106).await?;
    }
    if current_version < 107 {
        migrate_and_record(pool, 107).await?;
    }

    Ok(())
}

async fn migrate_and_record(pool: &SqlitePool, version: i64) -> Result<(), StorageError> {
    if version == 96 {
        return migrate_v96_and_record(pool).await;
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    let result = async {
        match version {
            1 => migrate_v1(&mut tx).await?,
            2 => migrate_v2(&mut tx).await?,
            3 => migrate_v3(&mut tx).await?,
            4 => migrate_v4(&mut tx).await?,
            5 => migrate_v5(&mut tx).await?,
            6 => migrate_v6(&mut tx).await?,
            7 => migrate_v7(&mut tx).await?,
            8 => migrate_v8(&mut tx).await?,
            9 => migrate_v9(&mut tx).await?,
            10 => migrate_v10(&mut tx).await?,
            11 => migrate_v11(&mut tx).await?,
            12 => migrate_v12(&mut tx).await?,
            13 => migrate_v13(&mut tx).await?,
            14 => migrate_v14(&mut tx).await?,
            15 => migrate_v15(&mut tx).await?,
            16 => migrate_v16(&mut tx).await?,
            17 => migrate_v17(&mut tx).await?,
            18 => migrate_v18(&mut tx).await?,
            19 => migrate_v19(&mut tx).await?,
            20 => migrate_v20(&mut tx).await?,
            21 => migrate_v21(&mut tx).await?,
            22 => migrate_v22(&mut tx).await?,
            23 => migrate_v23(&mut tx).await?,
            24 => migrate_v24(&mut tx).await?,
            25 => migrate_v25(&mut tx).await?,
            26 => migrate_v26(&mut tx).await?,
            27 => migrate_v27(&mut tx).await?,
            28 => migrate_v28(&mut tx).await?,
            29 => migrate_v29(&mut tx).await?,
            30 => migrate_v30(&mut tx).await?,
            31 => migrate_v31(&mut tx).await?,
            32 => migrate_v32(&mut tx).await?,
            33 => migrate_v33(&mut tx).await?,
            34 => migrate_v34(&mut tx).await?,
            35 => migrate_v35(&mut tx).await?,
            36 => migrate_v36(&mut tx).await?,
            37 => migrate_v37(&mut tx).await?,
            38 => migrate_v38(&mut tx).await?,
            39 => migrate_v39(&mut tx).await?,
            40 => migrate_v40(&mut tx).await?,
            41 => migrate_v41(&mut tx).await?,
            42 => migrate_v42(&mut tx).await?,
            43 => migrate_v43(&mut tx).await?,
            44 => migrate_v44(&mut tx).await?,
            45 => migrate_v45(&mut tx).await?,
            46 => migrate_v46(&mut tx).await?,
            47 => migrate_v47(&mut tx).await?,
            48 => migrate_v48(&mut tx).await?,
            49 => migrate_v49(&mut tx).await?,
            50 => migrate_v50(&mut tx).await?,
            51 => migrate_v51(&mut tx).await?,
            52 => migrate_v52(&mut tx).await?,
            53 => migrate_v53(&mut tx).await?,
            54 => migrate_v54(&mut tx).await?,
            55 => migrate_v55(&mut tx).await?,
            56 => migrate_v56(&mut tx).await?,
            57 => migrate_v57(&mut tx).await?,
            58 => migrate_v58(&mut tx).await?,
            59 => migrate_v59(&mut tx).await?,
            60 => migrate_v60(&mut tx).await?,
            61 => migrate_v61(&mut tx).await?,
            62 => migrate_v62(&mut tx).await?,
            63 => migrate_v63(&mut tx).await?,
            64 => migrate_v64(&mut tx).await?,
            65 => migrate_v65(&mut tx).await?,
            66 => migrate_v66(&mut tx).await?,
            67 => migrate_v67(&mut tx).await?,
            68 => migrate_v68(&mut tx).await?,
            69 => migrate_v69(&mut tx).await?,
            70 => migrate_v70(&mut tx).await?,
            71 => migrate_v71(&mut tx).await?,
            72 => migrate_v72(&mut tx).await?,
            73 => migrate_v73(&mut tx).await?,
            74 => migrate_v74(&mut tx).await?,
            75 => migrate_v75(&mut tx).await?,
            76 => migrate_v76(&mut tx).await?,
            77 => migrate_v77(&mut tx).await?,
            78 => migrate_v78(&mut tx).await?,
            79 => migrate_v79(&mut tx).await?,
            80 => migrate_v80(&mut tx).await?,
            81 => migrate_v81(&mut tx).await?,
            82 => migrate_v82(&mut tx).await?,
            83 => migrate_v83(&mut tx).await?,
            84 => migrate_v84(&mut tx).await?,
            85 => migrate_v85(&mut tx).await?,
            86 => migrate_v86(&mut tx).await?,
            87 => migrate_v87(&mut tx).await?,
            88 => migrate_v88(&mut tx).await?,
            89 => migrate_v89(&mut tx).await?,
            90 => migrate_v90(&mut tx).await?,
            91 => migrate_v91(&mut tx).await?,
            92 => migrate_v92(&mut tx).await?,
            93 => migrate_v93(&mut tx).await?,
            94 => migrate_v94(&mut tx).await?,
            95 => migrate_v95(&mut tx).await?,
            96 => migrate_v96(&mut tx).await?,
            97 => migrate_v97(&mut tx).await?,
            98 => migrate_v98(&mut tx).await?,
            99 => migrate_v99(&mut tx).await?,
            100 => migrate_v100(&mut tx).await?,
            101 => migrate_v101(&mut tx).await?,
            102 => migrate_v102(&mut tx).await?,
            103 => migrate_v103(&mut tx).await?,
            104 => migrate_v104(&mut tx).await?,
            105 => migrate_v105(&mut tx).await?,
            106 => migrate_v106(&mut tx).await?,
            107 => migrate_v107(&mut tx).await?,
            _ => {
                return Err(StorageError::Migration(format!(
                    "unknown migration version {}",
                    version
                )))
            }
        }
        sqlx::query(
            "INSERT INTO migration_version (id, version) VALUES (1, ?) \
             ON CONFLICT(id) DO UPDATE SET version = excluded.version",
        )
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
        Ok::<(), StorageError>(())
    }
    .await;

    match result {
        Ok(()) => {
            tx.commit()
                .await
                .map_err(|e| StorageError::Migration(e.to_string()))?;
            Ok(())
        }
        Err(e) => {
            // `tx` rolls back on drop; no explicit ROLLBACK needed.
            Err(e)
        }
    }
}

async fn migrate_v96_and_record(pool: &SqlitePool) -> Result<(), StorageError> {
    let mut connection = pool
        .acquire()
        .await
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *connection)
        .await
        .map_err(|error| StorageError::Migration(error.to_string()))?;

    let migration_result = async {
        let mut tx = connection
            .begin()
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
        let result = async {
            migrate_v96(&mut tx).await?;
            sqlx::query(
                "INSERT INTO migration_version (id, version) VALUES (1, 96) \
                 ON CONFLICT(id) DO UPDATE SET version = excluded.version",
            )
            .execute(&mut *tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
            Ok::<(), StorageError>(())
        }
        .await;

        match result {
            Ok(()) => tx
                .commit()
                .await
                .map_err(|error| StorageError::Migration(error.to_string())),
            Err(error) => {
                drop(tx);
                Err(error)
            }
        }
    }
    .await;

    let restore_result = sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&mut *connection)
        .await
        .map(|_| ())
        .map_err(|error| StorageError::Migration(error.to_string()));

    match migration_result {
        Err(error) => Err(error),
        Ok(()) => restore_result,
    }
}

/// Session-relative working-directory overrides (ADR-0055 Option A).
async fn migrate_v91(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS session_working_directory (
            session_id TEXT PRIMARY KEY,
            relative_path TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK (revision >= 1),
            updated_at_ms INTEGER NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )"#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Marks exclusive delegated inspection leases so all daemon writer and
/// process-admission gates can refuse effects until the exact lease releases.
async fn migrate_v92(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS worktree_read_only_lease (
            worktree_id TEXT NOT NULL,
            generation INTEGER NOT NULL CHECK (generation > 0),
            PRIMARY KEY (worktree_id, generation),
            FOREIGN KEY (worktree_id, generation)
                REFERENCES worktree_lease(worktree_id, generation) ON DELETE CASCADE
        )"#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Persists whether a delegated run used the existing managed read-only
/// placement so replayed projections keep the operator-visible distinction.
async fn migrate_v93(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE agent_run ADD COLUMN read_only_worktree INTEGER NOT NULL DEFAULT 0"
            .to_string(),
    )
    .await
}

/// The daemon's durable skill-promotion record.
///
/// The namespace is the canonical `WorkspaceId`, so the human's request and
/// the daemon tool's proposal resolve to the same record. The payload is
/// bounded and digested: it is the workflow's own serialized state, and this
/// table does not interpret it.
async fn migrate_v94(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS skill_promotion (
            id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            kind TEXT NOT NULL CHECK (kind IN ('request', 'proposal')),
            payload TEXT NOT NULL,
            payload_bytes INTEGER NOT NULL CHECK (payload_bytes >= 0 AND payload_bytes <= 262144),
            payload_sha256 TEXT NOT NULL,
            status TEXT NOT NULL,
            revision INTEGER NOT NULL,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER,
            PRIMARY KEY (workspace_id, kind, id)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_skill_promotion_workspace \
         ON skill_promotion(workspace_id, kind, created_at_ms)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Todo identity and blocker data are additive. The columns are nullable because
/// SQLite cannot add a NOT NULL column without a default; the migration backfills
/// every existing row and all writers enforce non-null IDs.
async fn migrate_v97(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    // Both columns are nullable at the schema level: SQLite cannot add a NOT NULL
    // column without a default, and the writer enforces non-null. The ALTERs use
    // the idempotent helper because this repository's migration tests replay the
    // chain from a rewound marker; a bare ALTER would fail on "duplicate column".
    add_column_ignore_duplicate(&mut *tx, "ALTER TABLE todo ADD COLUMN id TEXT".to_string())
        .await?;
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE todo ADD COLUMN blocker TEXT".to_string(),
    )
    .await?;
    sqlx::query("UPDATE todo SET id = 'legacy-' || position WHERE id IS NULL")
        .execute(&mut **tx)
        .await
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    sqlx::query("CREATE UNIQUE INDEX IF NOT EXISTS idx_todo_session_id ON todo(session_id, id)")
        .execute(&mut **tx)
        .await
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    Ok(())
}

/// Planning-corpus identity only; the corpus document content remains on disk.
async fn migrate_v98(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS plan_corpus_binding (
            project_identity TEXT PRIMARY KEY,
            corpus_root TEXT NOT NULL UNIQUE,
            repository_identity TEXT NOT NULL,
            head_commit TEXT,
            last_observed_digest TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE todo ADD COLUMN plan_ref_json TEXT".to_string(),
    )
    .await?;
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE todo ADD COLUMN plan_digest TEXT".to_string(),
    )
    .await?;
    Ok(())
}

async fn migrate_v99(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE workstream_claim ADD COLUMN note TEXT".to_string(),
    )
    .await?;
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE workstream_claim ADD COLUMN instruction_ref_json TEXT".to_string(),
    )
    .await?;
    Ok(())
}

async fn migrate_v100(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS worktree_preference (
            project_id TEXT NOT NULL,
            worktree_id TEXT NOT NULL,
            key        TEXT NOT NULL,
            value      TEXT NOT NULL,
            revision   INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            PRIMARY KEY (project_id, worktree_id, key)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    Ok(())
}

async fn migrate_v101(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS user_snippets (
            id TEXT PRIMARY KEY,
            description TEXT NOT NULL,
            command TEXT NOT NULL,
            tag TEXT NOT NULL,
            output TEXT NOT NULL,
            folders TEXT NOT NULL,
            favorite INTEGER NOT NULL CHECK (favorite IN (0, 1)),
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            device_id TEXT NOT NULL,
            deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
            origin_library TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK (revision > 0),
            request_id TEXT
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS user_snippets_request_id_unique ON user_snippets (request_id)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    Ok(())
}

async fn migrate_v102(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS project_agent_trust (
            canonical_root TEXT PRIMARY KEY,
            state TEXT NOT NULL CHECK (state IN ('unanswered', 'allowed', 'denied')),
            git_common_dir TEXT,
            decided_at INTEGER,
            updated_at INTEGER NOT NULL
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_project_agent_trust_git_common_dir ON project_agent_trust(git_common_dir)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    Ok(())
}

async fn migrate_v103(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        tx,
        "ALTER TABLE session ADD COLUMN origin TEXT NOT NULL DEFAULT 'explicit'".to_string(),
    )
    .await
}

async fn migrate_v104(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        tx,
        "ALTER TABLE turn_admission_receipt ADD COLUMN retry_payload_json TEXT".to_string(),
    )
    .await
}

async fn migrate_v105(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::approval::MODEL_FAVORITE_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
    }
    Ok(())
}

/// Repositories-panel organization (ADR-0103): session archive cause and the
/// ordered pin stack. Legacy archived sessions default to the `user` cause so a
/// project-removal restore can never unarchive them by accident.
async fn migrate_v106(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        tx,
        "ALTER TABLE session ADD COLUMN archive_cause TEXT NOT NULL DEFAULT 'user'".to_string(),
    )
    .await?;
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS session_pin (
            session_id TEXT PRIMARY KEY,
            pin_order INTEGER NOT NULL,
            pinned_at INTEGER NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_session_pin_order ON session_pin(pin_order)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    Ok(())
}

/// Durable remote SSH hosts (ADR-0105, R003): a stable id keyed by the
/// normalized endpoint, a tombstone timestamp, and only a password-presence
/// flag. No secret material is stored in SQLite.
async fn migrate_v107(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS remote_host (
            id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            host TEXT NOT NULL,
            port INTEGER NOT NULL,
            user_name TEXT,
            config_source TEXT NOT NULL DEFAULT 'codegg'
                CHECK (config_source IN ('codegg', 'system')),
            identity_kind TEXT
                CHECK (identity_kind IS NULL OR identity_kind IN ('file', 'agent_socket')),
            identity_path TEXT,
            node_binary TEXT,
            has_password INTEGER NOT NULL DEFAULT 0,
            endpoint_key TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            deleted_at INTEGER,
            CHECK (
                (identity_kind IS NULL AND identity_path IS NULL) OR
                (identity_kind IS NOT NULL AND identity_path IS NOT NULL)
            )
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_remote_host_endpoint ON remote_host(endpoint_key)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_remote_host_deleted_at ON remote_host(deleted_at)")
        .execute(&mut **tx)
        .await
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    Ok(())
}

/// Remote workspace targets are text-only; the local uniqueness constraint is
/// replaced with a target-qualified key. Foreign keys are disabled only on the
/// dedicated migration connection while the parent table is rebuilt; the
/// surrounding migration transaction preserves rollback atomicity.
async fn migrate_v96(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE workspace_v96 (
            id TEXT PRIMARY KEY,
            target_kind TEXT NOT NULL DEFAULT 'local' CHECK (target_kind IN ('local', 'ssh')),
            host_ref TEXT NOT NULL DEFAULT '',
            canonical_root TEXT NOT NULL,
            display_name TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_last_opened INTEGER NOT NULL,
            time_archived INTEGER,
            CHECK (
                (target_kind = 'local' AND host_ref = '') OR
                (target_kind = 'ssh' AND host_ref <> '')
            )
        )
        "#,
        r#"
        INSERT INTO workspace_v96 (
            id, target_kind, host_ref, canonical_root, display_name,
            time_created, time_last_opened, time_archived
        )
        SELECT id, 'local', '', canonical_root, display_name,
               time_created, time_last_opened, time_archived
        FROM workspace
        "#,
        "DROP TABLE workspace",
        "ALTER TABLE workspace_v96 RENAME TO workspace",
        "CREATE UNIQUE INDEX idx_workspace_target_root_unique ON workspace(target_kind, host_ref, canonical_root)",
        "CREATE INDEX idx_workspace_archived ON workspace(time_archived)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
    }
    Ok(())
}

async fn migrate_v95(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS turn_request_ledger (
            id TEXT NOT NULL PRIMARY KEY,
            session_id TEXT NOT NULL,
            turn_index INTEGER NOT NULL CHECK (turn_index >= 0),
            attempt_index INTEGER NOT NULL CHECK (attempt_index >= 0),
            attempt_id TEXT NOT NULL,
            model TEXT NOT NULL,
            effort TEXT,
            system_digest TEXT NOT NULL,
            tools_digest TEXT NOT NULL,
            message_digest TEXT NOT NULL,
            message_count INTEGER NOT NULL CHECK (message_count >= 0),
            section_digests TEXT,
            outcome TEXT NOT NULL CHECK (outcome IN ('streaming', 'ok', 'failed', 'cancelled')),
            body TEXT,
            created_at_ms INTEGER NOT NULL,
            UNIQUE (session_id, turn_index, attempt_index)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_turn_request_ledger_session_turn \
         ON turn_request_ledger(session_id, turn_index, attempt_index)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Attempt-scoped execution subject provenance. NULL is intentionally retained
/// for historical rows; migrations never infer identity from the current tree.
async fn migrate_v67(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE job_attempt ADD COLUMN source_subject_json TEXT".to_string(),
    )
    .await
}

/// Durable Tool Program terminal notifications and delivery claims.
async fn migrate_v34(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS tool_program_notification (
            notification_id TEXT PRIMARY KEY,
            program_id TEXT NOT NULL,
            job_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            agent_id TEXT,
            turn_id TEXT,
            state TEXT NOT NULL,
            record_json TEXT NOT NULL,
            claim_owner TEXT,
            claim_lease_until INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            delivered_at INTEGER,
            injection_key TEXT NOT NULL,
            UNIQUE(program_id, notification_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_tool_program_notification_session ON tool_program_notification(session_id, state, created_at)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_notification_program ON tool_program_notification(program_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Apply an additive `ALTER TABLE ... ADD COLUMN`, tolerating the
/// benign duplicate-column error left by a prior migration while
/// propagating genuine failures (disk full, corruption, ...) so the
/// schema is never marked complete with a missing column.
async fn add_column_ignore_duplicate(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    statement: String,
) -> Result<(), StorageError> {
    match sqlx::query(&statement).execute(&mut **tx).await {
        Ok(_) => Ok(()),
        Err(sqlx::Error::Database(db_err)) => {
            if db_err.message().contains("duplicate column name") {
                Ok(())
            } else {
                Err(StorageError::Migration(db_err.message().to_string()))
            }
        }
        Err(e) => Err(StorageError::Migration(e.to_string())),
    }
}

/// Tool Program domain: source/IR references, capability manifests,
/// checkpoints, call ledger, and results.
async fn migrate_v33(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS tool_program (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            session_id TEXT,
            turn_id TEXT,
            language TEXT NOT NULL,
            state TEXT NOT NULL,
            source_json TEXT NOT NULL,
            ir_json TEXT,
            manifest_json TEXT NOT NULL,
            checkpoint_json TEXT,
            result_json TEXT,
            job_id TEXT,
            submission_key TEXT NOT NULL UNIQUE,
            labels_json TEXT NOT NULL DEFAULT '{}',
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_terminal INTEGER
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS tool_program_call (
            id TEXT PRIMARY KEY,
            program_id TEXT NOT NULL,
            sequence INTEGER NOT NULL,
            tool_name TEXT NOT NULL,
            tool_contract_hash TEXT NOT NULL,
            normalized_input_hash TEXT NOT NULL,
            state TEXT NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,
            child_job_id TEXT,
            child_run_id TEXT,
            result_artifacts_json TEXT NOT NULL DEFAULT '[]',
            result_projection TEXT,
            failure_class TEXT,
            error_message TEXT,
            replay_disposition TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_terminal INTEGER,
            UNIQUE(program_id, sequence),
            FOREIGN KEY(program_id) REFERENCES tool_program(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_tool_program_workspace ON tool_program(workspace_id)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_session ON tool_program(session_id)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_state ON tool_program(state)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_job ON tool_program(job_id)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_updated ON tool_program(time_updated)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_call_program ON tool_program_call(program_id, sequence)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_call_state ON tool_program_call(state)",
        "CREATE INDEX IF NOT EXISTS idx_tool_program_call_tool ON tool_program_call(tool_name)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

async fn migrate_v1(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS project (
            id TEXT PRIMARY KEY,
            worktree TEXT NOT NULL,
            vcs TEXT,
            name TEXT,
            icon_url TEXT,
            icon_color TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_initialized INTEGER,
            sandboxes TEXT NOT NULL
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS session (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            workspace_id TEXT,
            parent_id TEXT,
            slug TEXT NOT NULL,
            directory TEXT NOT NULL,
            title TEXT NOT NULL,
            version TEXT NOT NULL,
            share_url TEXT,
            summary_additions INTEGER,
            summary_deletions INTEGER,
            summary_files INTEGER,
            summary_diffs TEXT,
            revert TEXT,
            permission TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_compacting INTEGER,
            time_archived INTEGER,
            FOREIGN KEY (project_id) REFERENCES project(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS message (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS part (
            id TEXT PRIMARY KEY,
            message_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL,
            FOREIGN KEY (message_id) REFERENCES message(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS todo (
            session_id TEXT NOT NULL,
            content TEXT NOT NULL,
            status TEXT NOT NULL,
            priority TEXT NOT NULL,
            position INTEGER NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            PRIMARY KEY (session_id, position),
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS permission (
            project_id TEXT PRIMARY KEY,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL,
            FOREIGN KEY (project_id) REFERENCES project(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS session_share (
            session_id TEXT PRIMARY KEY,
            id TEXT NOT NULL,
            secret TEXT NOT NULL,
            url TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS session_project_idx ON session(project_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS session_workspace_idx ON session(workspace_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS session_parent_idx ON session(parent_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS todo_session_idx ON todo(session_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS message_session_time_created_id_idx ON message(session_id, time_created, id)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS part_message_id_id_idx ON part(message_id, id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS part_session_idx ON part(session_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v2(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query("CREATE INDEX IF NOT EXISTS session_title_idx ON session(title)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS session_slug_idx ON session(slug)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v3(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS cached_models (
            id TEXT NOT NULL,
            provider TEXT NOT NULL,
            name TEXT NOT NULL,
            context_window INTEGER,
            max_output_tokens INTEGER,
            supports_tools INTEGER NOT NULL DEFAULT 1,
            supports_vision INTEGER NOT NULL DEFAULT 0,
            fetched_at INTEGER NOT NULL,
            PRIMARY KEY (id, provider)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS cached_models_provider_idx ON cached_models(provider)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v4(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query("CREATE INDEX IF NOT EXISTS session_time_updated_idx ON session(time_updated)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v5(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query("ALTER TABLE session_share ADD COLUMN share_expires_at INTEGER")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v6(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS permission_time_idx ON permission(time_created, time_updated)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS session_project_archived_idx ON session(project_id, time_archived)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v7(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query("ALTER TABLE session ADD COLUMN tags TEXT")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS session_tags_idx ON session(tags)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v8(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        "ALTER TABLE part ADD COLUMN part_type TEXT GENERATED ALWAYS AS (json_extract(data, '$.type')) STORED",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS part_type_idx ON part(part_type)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v9(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS task (
            id INTEGER PRIMARY KEY,
            parent_id TEXT,
            session_id TEXT NOT NULL,
            description TEXT NOT NULL,
            prompt TEXT NOT NULL,
            agent TEXT NOT NULL,
            status TEXT NOT NULL,
            result TEXT,
            denied_tools TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS task_session_idx ON task(session_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS task_parent_idx ON task(parent_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v10(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS checkpoints (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            state TEXT NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS checkpoint_session_idx ON checkpoints(session_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v11(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_session_directory ON session(directory)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v12(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query("ALTER TABLE session ADD COLUMN time_deleted INTEGER DEFAULT NULL")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v13(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS snapshot (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            label TEXT,
            data TEXT NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS snapshot_session_idx ON snapshot(session_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v14(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query("ALTER TABLE task ADD COLUMN allowed_paths TEXT")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v15(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS usage (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            input_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL,
            cached_tokens INTEGER NOT NULL DEFAULT 0,
            cost_usd REAL NOT NULL,
            timestamp INTEGER NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS usage_session_idx ON usage(session_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v16(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS goal (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            title TEXT NOT NULL,
            objective TEXT NOT NULL,
            status TEXT NOT NULL,

            plan_path TEXT,
            checkpoint_path TEXT,

            current_phase TEXT,
            progress_summary TEXT NOT NULL DEFAULT '',
            next_action TEXT,
            completion_criteria TEXT NOT NULL DEFAULT '[]',
            open_questions TEXT NOT NULL DEFAULT '[]',

            budget TEXT NOT NULL DEFAULT '{}',
            usage TEXT NOT NULL DEFAULT '{}',

            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            started_at INTEGER,
            completed_at INTEGER,

            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS goal_session_status_idx ON goal(session_id, status)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS goal_project_status_idx ON goal(project_id, status)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v17(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS session_events (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            event_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_session_events_session_created ON session_events(session_id, created_at)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v18(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS research_run (
            run_id TEXT PRIMARY KEY,
            question TEXT NOT NULL,
            mode TEXT NOT NULL,
            depth TEXT NOT NULL,
            status TEXT NOT NULL,
            started_at TEXT NOT NULL,
            finished_at TEXT,
            artifact_dir TEXT NOT NULL,
            error TEXT,
            sources_count INTEGER NOT NULL DEFAULT 0,
            evidence_count INTEGER NOT NULL DEFAULT 0,
            claims_count INTEGER NOT NULL DEFAULT 0,
            contradictions_count INTEGER NOT NULL DEFAULT 0,
            project_root TEXT NOT NULL DEFAULT ''
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_research_run_status ON research_run(status)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_research_run_started ON research_run(started_at)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_research_run_project ON research_run(project_root)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v19(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    // Generic key/value preferences for things that must outlive config
    // changes and survive a config file reset. Currently used for the
    // active theme id and the last-used model id.
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS user_preferences (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v20(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS core_event_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            event_seq INTEGER NOT NULL,
            session_id TEXT,
            turn_id TEXT,
            event_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE(event_seq)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_core_event_log_session ON core_event_log(session_id)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_core_event_log_seq ON core_event_log(event_seq)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

async fn migrate_v21(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS notification_history (
            id TEXT PRIMARY KEY,
            session_id TEXT,
            turn_id TEXT,
            kind TEXT NOT NULL,
            priority TEXT NOT NULL,
            message TEXT NOT NULL,
            created_at TEXT NOT NULL
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_notification_history_session ON notification_history(session_id)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_notification_history_kind ON notification_history(kind)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

/// Phase 2 of the single-daemon plan: introduce a typed `workspace` table
/// and backfill the previously-NULL `session.workspace_id` column.
///
/// Migration strategy:
/// 1. Create the `workspace` table (id PK, canonical_root UNIQUE,
///    display_name, time_created, time_last_opened, time_archived).
/// 2. Backfill one workspace per distinct, *canonicalizable* `directory`
///    referenced by at least one session. Sessions whose directory does
///    not resolve to a real directory are left unbound; their
///    `workspace_id` remains NULL and the daemon must reject turn
///    submission until an explicit workspace command rebinds them.
/// 3. Add the `idx_session_workspace_repair` index for cheap lookup of
///    unbound sessions.
///
/// We deliberately use only `directory` (filesystem path) and not
/// `project_id`: the latter is a stable string identity, while `directory`
/// carries the filesystem intent. Legacy compatibility fields stay in
/// place; new code reads `workspace_id`.
async fn migrate_v22(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workspace (
            id TEXT PRIMARY KEY,
            canonical_root TEXT NOT NULL UNIQUE,
            display_name TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_last_opened INTEGER NOT NULL,
            time_archived INTEGER
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_workspace_archived ON workspace(time_archived)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_session_workspace_repair ON session(workspace_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

/// Phase 4 of the single-daemon plan: introduce durable jobs, attempts,
/// dependencies, schedules, and schedule occurrences. This migration
/// creates the full set of tables required by [`crate::jobs`].
async fn migrate_v23(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS job (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            session_id TEXT,
            turn_id TEXT,
            kind TEXT NOT NULL,
            source_json TEXT NOT NULL,
            priority TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            resource_json TEXT NOT NULL,
            retry_json TEXT NOT NULL,
            idempotency TEXT NOT NULL,
            state TEXT NOT NULL,
            current_attempt_id TEXT,
            attempt_count INTEGER NOT NULL DEFAULT 0,
            not_before INTEGER,
            deadline INTEGER,
            schedule_id TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_terminal INTEGER,
            cancel_requested_at INTEGER,
            cancel_reason TEXT,
            labels_json TEXT NOT NULL DEFAULT '{}',
            parent_job_id TEXT,
            parent_attempt_id TEXT,
            parent_call_id TEXT
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    // Add parent lineage columns to existing databases.
    for col in &["parent_job_id", "parent_attempt_id", "parent_call_id"] {
        add_column_ignore_duplicate(&mut *tx, format!("ALTER TABLE job ADD COLUMN {} TEXT", col))
            .await?;
    }

    // Add indexes for lineage queries (parent job, parent attempt,
    // parent call, and active descendant queries).
    for idx in &[
        "CREATE INDEX IF NOT EXISTS idx_job_parent_job ON job(parent_job_id)",
        "CREATE INDEX IF NOT EXISTS idx_job_parent_attempt ON job(parent_attempt_id)",
        "CREATE INDEX IF NOT EXISTS idx_job_parent_call ON job(parent_call_id)",
    ] {
        if let Err(error) = sqlx::query(idx).execute(&mut **tx).await {
            tracing::warn!(index = %idx, %error, "failed to create lineage index");
        }
    }

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS job_attempt (
            id TEXT PRIMARY KEY,
            job_id TEXT NOT NULL,
            sequence INTEGER NOT NULL,
            state TEXT NOT NULL,
            daemon_generation TEXT NOT NULL,
            executor TEXT,
            run_id TEXT,
            heartbeat_at INTEGER,
            time_started INTEGER,
            time_completed INTEGER,
            error_json TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            UNIQUE(job_id, sequence)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS job_dependency (
            id TEXT PRIMARY KEY,
            job_id TEXT NOT NULL,
            depends_on_job_id TEXT NOT NULL,
            condition TEXT NOT NULL DEFAULT 'completed',
            UNIQUE(job_id, depends_on_job_id)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS schedule (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            session_id TEXT,
            kind_json TEXT NOT NULL,
            job_template_json TEXT NOT NULL,
            state TEXT NOT NULL,
            overlap_policy TEXT NOT NULL,
            missed_run_policy_json TEXT NOT NULL,
            next_run_at INTEGER,
            last_occurrence_at INTEGER,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            labels_json TEXT NOT NULL DEFAULT '{}'
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS schedule_occurrence (
            schedule_id TEXT NOT NULL,
            scheduled_for INTEGER NOT NULL,
            job_id TEXT,
            status TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            PRIMARY KEY(schedule_id, scheduled_for)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    // Queue-scan indexes
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_state ON job(state)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_priority ON job(priority)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_workspace ON job(workspace_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_session ON job(session_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_schedule ON job(schedule_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_not_before ON job(not_before)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_time_updated ON job(time_updated DESC)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    // Attempt indexes
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_attempt_job ON job_attempt(job_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_attempt_state ON job_attempt(state)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_job_attempt_generation ON job_attempt(daemon_generation)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    // Dependency indexes
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_job_dependency_depends ON job_dependency(depends_on_job_id)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    // Schedule indexes
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_schedule_workspace ON schedule(workspace_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_schedule_state ON schedule(state)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_schedule_next_run ON schedule(next_run_at)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

/// Durable daemon-owned provider connection metadata. Secret material is
/// deliberately absent; the three binding columns contain only opaque
/// references and account/provider locators.
async fn migrate_v24(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS provider_connections (
            id TEXT PRIMARY KEY,
            provider_kind TEXT NOT NULL,
            display_name TEXT NOT NULL,
            endpoint TEXT NOT NULL,
            tls_policy TEXT NOT NULL,
            scope_kind TEXT NOT NULL CHECK (scope_kind IN ('personal', 'project', 'deployment')),
            scope_ref TEXT NOT NULL,
            secret_ref TEXT NOT NULL DEFAULT '',
            secret_provider_ref TEXT NOT NULL DEFAULT '',
            secret_account_ref TEXT NOT NULL DEFAULT '',
            state TEXT NOT NULL CHECK (state IN ('active', 'disabled', 'credential_missing')),
            revision INTEGER NOT NULL CHECK (revision > 0),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            UNIQUE (
                scope_kind,
                scope_ref,
                provider_kind,
                endpoint,
                tls_policy,
                secret_provider_ref,
                secret_account_ref
            ),
            CHECK (
                (secret_ref = '' AND secret_provider_ref = '' AND secret_account_ref = '')
                OR
                (secret_ref <> '' AND secret_provider_ref <> '' AND secret_account_ref <> '')
            )
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_provider_connections_scope \
         ON provider_connections(scope_kind, scope_ref)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_provider_connections_state \
         ON provider_connections(state)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_provider_connections_updated \
         ON provider_connections(time_updated DESC)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

/// Domain Identity Milestone 002: additive canonical project/repository
/// authority. The historical `project` table and string-backed session
/// fields intentionally remain untouched compatibility projections.
async fn migrate_v25(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS logical_project (
            id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            lifecycle TEXT NOT NULL CHECK (lifecycle IN ('active', 'archived')),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS repository (
            id TEXT PRIMARY KEY,
            vcs_kind TEXT NOT NULL,
            lineage_key TEXT,
            remote_identity TEXT,
            common_directory TEXT,
            default_branch TEXT,
            head TEXT,
            provenance TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('resolved', 'unresolved', 'ambiguous', 'stale_locator', 'rebind_required')),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            UNIQUE(vcs_kind, lineage_key)
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS project_repository (
            project_id TEXT NOT NULL,
            repository_id TEXT NOT NULL,
            relation_kind TEXT NOT NULL CHECK (relation_kind IN ('primary')),
            time_created INTEGER NOT NULL,
            revision INTEGER NOT NULL CHECK (revision > 0),
            PRIMARY KEY(project_id, repository_id),
            FOREIGN KEY(project_id) REFERENCES logical_project(id) ON DELETE CASCADE,
            FOREIGN KEY(repository_id) REFERENCES repository(id) ON DELETE CASCADE
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS workspace_project_binding (
            workspace_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            repository_id TEXT,
            worktree_id TEXT,
            node_id TEXT,
            locator TEXT,
            status TEXT NOT NULL CHECK (status IN ('resolved', 'unresolved', 'ambiguous', 'stale_locator', 'rebind_required')),
            source TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK (revision > 0),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            FOREIGN KEY(workspace_id) REFERENCES workspace(id) ON DELETE CASCADE,
            FOREIGN KEY(project_id) REFERENCES logical_project(id) ON DELETE RESTRICT,
            FOREIGN KEY(repository_id) REFERENCES repository(id) ON DELETE RESTRICT
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS session_project_binding (
            session_id TEXT PRIMARY KEY,
            project_id TEXT,
            workspace_id TEXT,
            status TEXT NOT NULL CHECK (status IN ('resolved', 'unresolved', 'ambiguous', 'stale_locator', 'rebind_required')),
            source TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK (revision > 0),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            FOREIGN KEY(session_id) REFERENCES session(id) ON DELETE CASCADE,
            FOREIGN KEY(project_id) REFERENCES logical_project(id) ON DELETE RESTRICT,
            FOREIGN KEY(workspace_id) REFERENCES workspace(id) ON DELETE RESTRICT
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS identity_diagnostic (
            id TEXT PRIMARY KEY,
            workspace_id TEXT,
            session_id TEXT,
            project_id TEXT,
            code TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('resolved', 'unresolved', 'ambiguous', 'stale_locator', 'rebind_required')),
            message TEXT NOT NULL,
            source TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            FOREIGN KEY(workspace_id) REFERENCES workspace(id) ON DELETE CASCADE,
            FOREIGN KEY(session_id) REFERENCES session(id) ON DELETE CASCADE,
            FOREIGN KEY(project_id) REFERENCES logical_project(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_logical_project_lifecycle ON logical_project(lifecycle)",
        "CREATE INDEX IF NOT EXISTS idx_logical_project_updated ON logical_project(time_updated DESC)",
        "CREATE INDEX IF NOT EXISTS idx_repository_lineage ON repository(vcs_kind, lineage_key)",
        "CREATE INDEX IF NOT EXISTS idx_repository_status ON repository(status)",
        "CREATE INDEX IF NOT EXISTS idx_project_repository_repository ON project_repository(repository_id)",
        "CREATE INDEX IF NOT EXISTS idx_workspace_project_binding_project ON workspace_project_binding(project_id)",
        "CREATE INDEX IF NOT EXISTS idx_workspace_project_binding_repository ON workspace_project_binding(repository_id)",
        "CREATE INDEX IF NOT EXISTS idx_workspace_project_binding_status ON workspace_project_binding(status)",
        "CREATE INDEX IF NOT EXISTS idx_session_project_binding_project ON session_project_binding(project_id)",
        "CREATE INDEX IF NOT EXISTS idx_session_project_binding_workspace ON session_project_binding(workspace_id)",
        "CREATE INDEX IF NOT EXISTS idx_session_project_binding_status ON session_project_binding(status)",
        "CREATE INDEX IF NOT EXISTS idx_identity_diagnostic_workspace ON identity_diagnostic(workspace_id, time_updated DESC)",
        "CREATE INDEX IF NOT EXISTS idx_identity_diagnostic_session ON identity_diagnostic(session_id, time_updated DESC)",
        "CREATE INDEX IF NOT EXISTS idx_identity_diagnostic_status ON identity_diagnostic(status, time_updated DESC)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }

    Ok(())
}

/// Provider Connections Milestone 2: crash-recoverable provisioning state
/// and bounded health/model catalog metadata. No credential material is
/// stored in these tables.
async fn migrate_v26(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS provider_provisioning (
            operation_id TEXT PRIMARY KEY,
            connection_id TEXT NOT NULL,
            idempotency_key TEXT NOT NULL,
            provider_kind TEXT NOT NULL,
            display_name TEXT NOT NULL,
            endpoint TEXT NOT NULL,
            tls_policy TEXT NOT NULL,
            scope_kind TEXT NOT NULL,
            scope_ref TEXT NOT NULL,
            secret_ref TEXT NOT NULL,
            secret_provider_ref TEXT NOT NULL,
            secret_account_ref TEXT NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('staged', 'probing', 'committed', 'failed', 'cancelled')),
            failure_code TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            UNIQUE(idempotency_key)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_provider_provisioning_state ON provider_provisioning(state, time_updated DESC)",
        "CREATE INDEX IF NOT EXISTS idx_provider_provisioning_connection ON provider_provisioning(connection_id)",
        r#"
        CREATE TABLE IF NOT EXISTS provider_connection_health (
            connection_id TEXT PRIMARY KEY,
            revision INTEGER NOT NULL CHECK (revision > 0),
            status TEXT NOT NULL CHECK (status IN ('healthy', 'unhealthy')),
            reason_code TEXT,
            duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
            checked_at INTEGER NOT NULL,
            catalog_revision TEXT
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_provider_connection_health_status ON provider_connection_health(status, checked_at DESC)",
        r#"
        CREATE TABLE IF NOT EXISTS provider_connection_models (
            connection_id TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK (revision > 0),
            model_id TEXT NOT NULL,
            model_name TEXT NOT NULL,
            context_window INTEGER NOT NULL CHECK (context_window >= 0),
            max_output_tokens INTEGER,
            supports_tools INTEGER NOT NULL CHECK (supports_tools IN (0, 1)),
            supports_vision INTEGER NOT NULL CHECK (supports_vision IN (0, 1)),
            PRIMARY KEY(connection_id, revision, model_id),
            FOREIGN KEY(connection_id) REFERENCES provider_connections(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_provider_connection_models_lookup ON provider_connection_models(connection_id, revision, model_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Provider Connections Milestone 3: additive session selection fields.
/// The legacy `agent`/`model` strings are now persisted alongside the
/// authoritative connection ID + revision + model catalog revision + model
/// ID. All columns are nullable; existing rows migrate unchanged and the
/// legacy compatibility adapter resolves them lazily on read.
async fn migrate_v27(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        "ALTER TABLE session ADD COLUMN provider_connection_id TEXT",
        "ALTER TABLE session ADD COLUMN provider_connection_revision INTEGER",
        "ALTER TABLE session ADD COLUMN model_catalog_revision TEXT",
        "ALTER TABLE session ADD COLUMN selected_model_id TEXT",
        "ALTER TABLE session ADD COLUMN agent TEXT",
        "ALTER TABLE session ADD COLUMN model TEXT",
        "CREATE INDEX IF NOT EXISTS idx_session_provider_connection ON session(provider_connection_id)",
        "CREATE INDEX IF NOT EXISTS idx_session_selected_model ON session(selected_model_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Project Catalog Milestone 1: catalog-specific tables, archive timestamp,
/// description/tags/registration-source columns on logical_project, and the
/// legacy catalog association marker table. All tables and columns are
/// additive and idempotent across restart.
async fn migrate_v28(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        "ALTER TABLE logical_project ADD COLUMN archived_at INTEGER",
        "ALTER TABLE logical_project ADD COLUMN description TEXT",
        "ALTER TABLE logical_project ADD COLUMN tags TEXT",
        "ALTER TABLE logical_project ADD COLUMN registration_source TEXT NOT NULL DEFAULT 'unknown'",
        "ALTER TABLE logical_project ADD COLUMN time_last_opened INTEGER",
        r#"
        CREATE TABLE IF NOT EXISTS project_locator (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            locator_kind TEXT NOT NULL CHECK (locator_kind IN ('local','ssh','linked_node')),
            workspace_id TEXT,
            canonical_root TEXT,
            ssh_host TEXT,
            ssh_port INTEGER,
            ssh_user TEXT,
            ssh_path TEXT,
            ssh_label TEXT,
            linked_node_id TEXT,
            linked_node_alias TEXT,
            linked_node_path_hint TEXT,
            display_summary TEXT NOT NULL,
            source TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            FOREIGN KEY(project_id) REFERENCES logical_project(id) ON DELETE CASCADE,
            FOREIGN KEY(workspace_id) REFERENCES workspace(id) ON DELETE CASCADE
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS project_health (
            project_id TEXT PRIMARY KEY,
            status TEXT NOT NULL CHECK (status IN ('unknown','available','unavailable','unsupported','stale','error')),
            error_code TEXT,
            error_message TEXT,
            source TEXT NOT NULL,
            time_evaluated INTEGER NOT NULL,
            notes TEXT,
            FOREIGN KEY(project_id) REFERENCES logical_project(id) ON DELETE CASCADE
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS legacy_catalog_association_marker (
            source TEXT PRIMARY KEY,
            completed_at INTEGER NOT NULL,
            projects_associated INTEGER NOT NULL,
            diagnostics_recorded INTEGER NOT NULL
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_project_locator_project ON project_locator(project_id)",
        "CREATE INDEX IF NOT EXISTS idx_project_locator_kind ON project_locator(locator_kind)",
        "CREATE INDEX IF NOT EXISTS idx_project_health_status ON project_health(status)",
    ] {
        if statement.starts_with("ALTER TABLE") {
            if let Err(e) = sqlx::query(statement).execute(&mut **tx).await {
                let msg = e.to_string();
                if !msg.contains("duplicate column name") {
                    return Err(StorageError::Migration(msg));
                }
            }
        } else {
            sqlx::query(statement)
                .execute(&mut **tx)
                .await
                .map_err(|e| StorageError::Migration(e.to_string()))?;
        }
    }

    Ok(())
}

/// Project Catalog Milestone 2: bounded discovery roots, scan generations,
/// and metadata-only observations. The tables are additive and retain catalog
/// authority when a root becomes unavailable or a scan is cancelled.
async fn migrate_v29(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS discovery_root (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            canonical_root TEXT NOT NULL,
            mode TEXT NOT NULL CHECK (mode IN ('git', 'directory', 'mixed')),
            enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
            revision INTEGER NOT NULL CHECK (revision > 0),
            max_depth INTEGER NOT NULL CHECK (max_depth >= 0 AND max_depth <= 64),
            max_entries INTEGER NOT NULL CHECK (max_entries > 0 AND max_entries <= 1000000),
            max_candidates INTEGER NOT NULL CHECK (max_candidates > 0 AND max_candidates <= 100000),
            max_duration_ms INTEGER NOT NULL CHECK (max_duration_ms > 0 AND max_duration_ms <= 3600000),
            stat_concurrency INTEGER NOT NULL CHECK (stat_concurrency > 0 AND stat_concurrency <= 256),
            git_probe_concurrency INTEGER NOT NULL CHECK (git_probe_concurrency > 0 AND git_probe_concurrency <= 64),
            include_hidden INTEGER NOT NULL CHECK (include_hidden IN (0, 1)),
            follow_symlinks INTEGER NOT NULL CHECK (follow_symlinks IN (0, 1)),
            ignore_names_json TEXT NOT NULL DEFAULT '[]',
            directory_markers_json TEXT NOT NULL DEFAULT '[]',
            direct_child_only INTEGER NOT NULL CHECK (direct_child_only IN (0, 1)),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS discovery_scan (
            id TEXT PRIMARY KEY,
            root_id TEXT NOT NULL,
            generation INTEGER NOT NULL CHECK (generation > 0),
            status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'completed', 'cancelled', 'failed', 'truncated', 'interrupted')),
            visited_entries INTEGER NOT NULL CHECK (visited_entries >= 0),
            ignored_entries INTEGER NOT NULL CHECK (ignored_entries >= 0),
            candidate_count INTEGER NOT NULL CHECK (candidate_count >= 0),
            reconciled_count INTEGER NOT NULL CHECK (reconciled_count >= 0),
            ambiguous_count INTEGER NOT NULL CHECK (ambiguous_count >= 0),
            unavailable_count INTEGER NOT NULL CHECK (unavailable_count >= 0),
            error_count INTEGER NOT NULL CHECK (error_count >= 0),
            duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
            truncated INTEGER NOT NULL CHECK (truncated IN (0, 1)),
            diagnostics_json TEXT NOT NULL DEFAULT '[]',
            started_at INTEGER NOT NULL,
            completed_at INTEGER,
            FOREIGN KEY(root_id) REFERENCES discovery_root(id) ON DELETE CASCADE,
            UNIQUE(root_id, generation)
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS discovery_observation (
            id TEXT PRIMARY KEY,
            root_id TEXT NOT NULL,
            scan_id TEXT NOT NULL,
            generation INTEGER NOT NULL CHECK (generation > 0),
            canonical_locator TEXT NOT NULL,
            relative_path TEXT NOT NULL,
            candidate_kind TEXT NOT NULL CHECK (candidate_kind IN ('git_repository', 'directory')),
            lineage_key TEXT,
            project_id TEXT,
            workspace_id TEXT,
            status TEXT NOT NULL CHECK (status IN ('present', 'moved', 'missing', 'ambiguous', 'inaccessible', 'ignored', 'stale')),
            outcome TEXT NOT NULL,
            diagnostic TEXT,
            time_observed INTEGER NOT NULL,
            FOREIGN KEY(root_id) REFERENCES discovery_root(id) ON DELETE CASCADE,
            FOREIGN KEY(scan_id) REFERENCES discovery_scan(id) ON DELETE CASCADE,
            FOREIGN KEY(project_id) REFERENCES logical_project(id) ON DELETE SET NULL,
            FOREIGN KEY(workspace_id) REFERENCES workspace(id) ON DELETE SET NULL
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_discovery_root_path ON discovery_root(canonical_root)",
        "CREATE INDEX IF NOT EXISTS idx_discovery_scan_root_generation ON discovery_scan(root_id, generation DESC)",
        "CREATE INDEX IF NOT EXISTS idx_discovery_scan_status ON discovery_scan(status, started_at DESC)",
        "CREATE INDEX IF NOT EXISTS idx_discovery_observation_root_generation ON discovery_observation(root_id, generation DESC)",
        "CREATE INDEX IF NOT EXISTS idx_discovery_observation_project ON discovery_observation(project_id, status)",
        "CREATE INDEX IF NOT EXISTS idx_discovery_observation_workspace ON discovery_observation(workspace_id, status)",
        "CREATE INDEX IF NOT EXISTS idx_discovery_observation_status ON discovery_observation(status, time_observed DESC)",
        "CREATE INDEX IF NOT EXISTS idx_discovery_observation_lineage ON discovery_observation(lineage_key)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Runtime Assets Milestone 3: bounded publication metadata. Snapshot bodies
/// remain reconstructible from an explicit workspace context; this table only
/// preserves the last successful generation, fingerprint, and diagnostics
/// needed for restart/operator continuity.
async fn migrate_v30(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS runtime_asset_refresh (
            project_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            generation INTEGER NOT NULL CHECK (generation >= 0),
            fingerprint TEXT,
            last_success_at INTEGER,
            diagnostics_json TEXT NOT NULL DEFAULT '[]',
            time_updated INTEGER NOT NULL,
            PRIMARY KEY (project_id, workspace_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_runtime_asset_refresh_updated ON runtime_asset_refresh(time_updated DESC)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Provider Connections Milestone 5: additive lifecycle, reference,
/// tombstone, and audit metadata. The historical provider_connections.state
/// CHECK constraint remains a compatibility projection; extended lifecycle
/// states are authoritative in provider_connection_lifecycle.
async fn migrate_v31(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS provider_connection_lifecycle (
            connection_id TEXT PRIMARY KEY,
            state TEXT NOT NULL CHECK (state IN ('active','disabled','credential_missing','provisioning_rotating','tombstoned','error','stale')),
            revision INTEGER NOT NULL CHECK (revision > 0),
            time_updated INTEGER NOT NULL,
            FOREIGN KEY(connection_id) REFERENCES provider_connections(id) ON DELETE CASCADE
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS provider_connection_references (
            connection_id TEXT NOT NULL,
            reference_kind TEXT NOT NULL CHECK (reference_kind IN ('selected_session','provisioning_operation','active_runtime')),
            reference_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY(connection_id, reference_kind, reference_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_provider_connection_references_connection ON provider_connection_references(connection_id, reference_kind)",
        r#"
        CREATE TABLE IF NOT EXISTS provider_connection_tombstones (
            connection_id TEXT PRIMARY KEY,
            tombstoned_at INTEGER NOT NULL,
            tombstoned_by_actor TEXT NOT NULL,
            last_known_revision INTEGER NOT NULL,
            last_known_catalog_revision TEXT,
            last_known_endpoint_authority TEXT NOT NULL,
            FOREIGN KEY(connection_id) REFERENCES provider_connections(id) ON DELETE CASCADE
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS provider_connection_audit_events (
            event_id TEXT PRIMARY KEY,
            connection_id TEXT NOT NULL,
            action TEXT NOT NULL,
            actor_seam TEXT NOT NULL,
            old_revision INTEGER,
            new_revision INTEGER,
            endpoint_authority TEXT,
            outcome TEXT NOT NULL,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            time_created INTEGER NOT NULL,
            FOREIGN KEY(connection_id) REFERENCES provider_connections(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_provider_connection_audit_connection ON provider_connection_audit_events(connection_id, time_created DESC)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Add typed lineage columns for Tool Program child job
/// correlation (parent_program_id, parent_instruction_sequence,
/// relation_kind). These columns are additive and nullable; existing
/// rows are unaffected.
async fn migrate_v35(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for col in &[
        "parent_program_id",
        "parent_instruction_sequence",
        "relation_kind",
    ] {
        add_column_ignore_duplicate(&mut *tx, format!("ALTER TABLE job ADD COLUMN {} TEXT", col))
            .await?;
    }
    let _ =
        sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_parent_program ON job(parent_program_id)")
            .execute(&mut **tx)
            .await;
    Ok(())
}

/// Persist the optional per-job execution timeout for durable jobs.
async fn migrate_v36(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE job ADD COLUMN timeout_ms INTEGER".to_string(),
    )
    .await
}

/// Durable delegated-agent ownership. These tables intentionally remain
/// separate from the legacy numeric `task` table: old rows do not contain
/// enough provenance to be safely promoted to AgentTask/AgentRun records.
async fn migrate_v37(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_task (
            task_id TEXT PRIMARY KEY,
            root_task_id TEXT NOT NULL,
            parent_task_id TEXT,
            session_id TEXT NOT NULL,
            turn_id TEXT,
            project_id TEXT NOT NULL,
            repository_id TEXT,
            workspace_id TEXT NOT NULL,
            requested_agent TEXT NOT NULL,
            delegation_key TEXT NOT NULL UNIQUE,
            description TEXT NOT NULL,
            status TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS agent_run (
            run_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL UNIQUE,
            root_run_id TEXT NOT NULL,
            parent_run_id TEXT,
            workspace_id TEXT NOT NULL,
            worktree_id TEXT,
            node_id TEXT,
            job_id TEXT,
            attempt_id TEXT,
            agent_name TEXT NOT NULL,
            agent_digest TEXT,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            authority_digest TEXT NOT NULL,
            budget_json TEXT NOT NULL,
            status TEXT NOT NULL,
            terminal TEXT,
            result_ref TEXT,
            failure_class TEXT,
            failure_message TEXT,
            cancellation_requested INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            started_at INTEGER,
            finished_at INTEGER,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY(task_id) REFERENCES agent_task(task_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_task_session ON agent_task(session_id, created_at)",
        "CREATE INDEX IF NOT EXISTS idx_agent_task_root ON agent_task(root_task_id, created_at)",
        "CREATE INDEX IF NOT EXISTS idx_agent_task_parent ON agent_task(parent_task_id)",
        "CREATE INDEX IF NOT EXISTS idx_agent_task_workspace_status ON agent_task(workspace_id, status)",
        "CREATE INDEX IF NOT EXISTS idx_agent_run_root ON agent_run(root_run_id, created_at)",
        "CREATE INDEX IF NOT EXISTS idx_agent_run_job ON agent_run(job_id)",
        "CREATE INDEX IF NOT EXISTS idx_agent_run_attempt ON agent_run(attempt_id)",
        "CREATE INDEX IF NOT EXISTS idx_agent_run_status ON agent_run(status, updated_at)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Ordered delegated-run control mailbox and bounded stable journal.
async fn migrate_v38(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_mailbox (
            message_id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL,
            sender_run_id TEXT,
            kind TEXT NOT NULL CHECK(kind IN ('message','interrupt','cancel')),
            payload TEXT NOT NULL,
            sequence INTEGER NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('queued','delivered','acknowledged','superseded')),
            idempotency_key TEXT NOT NULL,
            causation_id TEXT,
            created_at INTEGER NOT NULL,
            delivered_at INTEGER,
            acknowledged_at INTEGER,
            FOREIGN KEY(run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE,
            UNIQUE(run_id, sequence),
            UNIQUE(run_id, idempotency_key),
            CHECK(length(payload) <= 8192)
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_journal (
            event_id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL,
            sequence INTEGER NOT NULL,
            kind TEXT NOT NULL,
            causation_id TEXT,
            correlation_id TEXT,
            metadata_json TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            FOREIGN KEY(run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE,
            UNIQUE(run_id, sequence),
            CHECK(length(metadata_json) <= 4096)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_run_mailbox_pending ON agent_run_mailbox(run_id, state, sequence)",
        "CREATE INDEX IF NOT EXISTS idx_agent_run_mailbox_created ON agent_run_mailbox(run_id, created_at)",
        "CREATE INDEX IF NOT EXISTS idx_agent_run_journal_recent ON agent_run_journal(run_id, sequence)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable CodeGG-managed worktree records and lease history. Manual
/// Git worktrees are intentionally not backfilled: without an authoritative
/// owner and repository relation, claiming them would make cleanup unsafe.
async fn migrate_v39(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS managed_worktree (
            worktree_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            repository_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            node_id TEXT,
            repository_root TEXT NOT NULL,
            path TEXT NOT NULL,
            branch TEXT,
            base_commit TEXT NOT NULL,
            managed INTEGER NOT NULL DEFAULT 1 CHECK (managed IN (0, 1)),
            state TEXT NOT NULL CHECK (state IN ('reserved','preparing','ready','in_use','releasing','archived','orphaned','removed')),
            health TEXT NOT NULL CHECK (health IN ('clean','dirty','conflicted','missing','git_error','unknown')),
            lease_generation INTEGER NOT NULL DEFAULT 0 CHECK (lease_generation >= 0),
            owner_run_id TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            UNIQUE(repository_id, path)
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS worktree_lease (
            worktree_id TEXT NOT NULL,
            owner_run_id TEXT NOT NULL,
            generation INTEGER NOT NULL CHECK (generation > 0),
            acquired_at INTEGER NOT NULL,
            renewed_at INTEGER NOT NULL,
            released_at INTEGER,
            PRIMARY KEY(worktree_id, generation),
            FOREIGN KEY(worktree_id) REFERENCES managed_worktree(worktree_id) ON DELETE CASCADE
        )
        "#,
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_worktree_active_lease ON worktree_lease(worktree_id) WHERE released_at IS NULL",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_managed_worktree_active_path ON managed_worktree(repository_id, path) WHERE state <> 'removed'",
        "CREATE INDEX IF NOT EXISTS idx_managed_worktree_workspace ON managed_worktree(workspace_id, state)",
        "CREATE INDEX IF NOT EXISTS idx_managed_worktree_repository ON managed_worktree(repository_id, state)",
        "CREATE INDEX IF NOT EXISTS idx_managed_worktree_owner ON managed_worktree(owner_run_id)",
        "CREATE INDEX IF NOT EXISTS idx_worktree_lease_owner ON worktree_lease(owner_run_id, released_at)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable structured results are separate from the bounded legacy
/// result reference on `agent_run`, so callers can retrieve machine-derived
/// repository facts without treating transcript text as authority.
async fn migrate_v40(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_result (
            run_id TEXT PRIMARY KEY,
            result_json TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            CHECK(length(result_json) <= 32768),
            FOREIGN KEY(run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_run_result_updated ON agent_run_result(updated_at)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable bounded run-group membership and join state.
async fn migrate_v41(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_group (
            group_id TEXT PRIMARY KEY,
            root_run_id TEXT NOT NULL,
            owner_run_id TEXT NOT NULL,
            join_policy TEXT NOT NULL CHECK (join_policy IN ('all','any_successful','first_completed','detached')),
            cancel_remaining INTEGER NOT NULL DEFAULT 0 CHECK (cancel_remaining IN (0,1)),
            status TEXT NOT NULL CHECK (status IN ('pending','running','completed','failed','cancelled')),
            created_at INTEGER NOT NULL,
            completed_at INTEGER,
            winner_run_id TEXT,
            idempotency_key TEXT NOT NULL UNIQUE,
            notification_claimed INTEGER NOT NULL DEFAULT 0 CHECK (notification_claimed IN (0,1))
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_group_member (
            group_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL CHECK (ordinal >= 0 AND ordinal < 16),
            run_id TEXT NOT NULL,
            PRIMARY KEY (group_id, ordinal),
            UNIQUE (group_id, run_id),
            FOREIGN KEY (group_id) REFERENCES agent_run_group(group_id) ON DELETE CASCADE,
            FOREIGN KEY (run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_run_group_owner ON agent_run_group(owner_run_id, created_at)",
        "CREATE INDEX IF NOT EXISTS idx_agent_run_group_member_run ON agent_run_group_member(run_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Make delegated execution depth durable and authoritative.
async fn migrate_v42(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(&mut *tx,
        "ALTER TABLE agent_run ADD COLUMN depth INTEGER NOT NULL DEFAULT 1 CHECK (depth >= 1 AND depth <= 64)".to_string(),
    )
    .await
}

/// Persist whether a group is owned by a root turn or a durable run.
async fn migrate_v43(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        "ALTER TABLE agent_run_group ADD COLUMN owner_kind TEXT NOT NULL DEFAULT 'run'",
        "ALTER TABLE agent_run_group ADD COLUMN owner_session_id TEXT",
        "ALTER TABLE agent_run_group ADD COLUMN owner_turn_id TEXT",
    ] {
        add_column_ignore_duplicate(&mut *tx, statement.to_string()).await?;
    }
    Ok(())
}

/// Retain a bounded immutable request fingerprint beside the canonical
/// call/delegation identity so incompatible idempotent replays fail closed.
async fn migrate_v44(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE agent_task ADD COLUMN request_fingerprint TEXT NOT NULL DEFAULT ''"
            .to_string(),
    )
    .await
}

/// Add a durable monotonic goal revision used to reject stale
/// host-verification proposals after progress, pause, cancel, or replacement.
async fn migrate_v45(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE goal ADD COLUMN revision INTEGER NOT NULL DEFAULT 0".to_string(),
    )
    .await
}

/// Durable checked undo/reapply audit log.
async fn migrate_v48(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    // H11: hot query patterns — ORDER BY time_updated DESC (project-scoped
    // listing/search) and per-session event/part scans. The single-column
    // variants already exist (v4/v32/v1); this adds the composite used by
    // list/search paths and re-asserts the others idempotently.
    for statement in [
        "CREATE INDEX IF NOT EXISTS idx_session_project_updated ON session(project_id, time_updated DESC)",
        "CREATE INDEX IF NOT EXISTS idx_session_events_session_created ON session_events(session_id, created_at)",
        "CREATE INDEX IF NOT EXISTS part_session_idx ON part(session_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable bounded convergence specifications and
/// cycle references. Execution remains owned by AgentRun/group/scheduler
/// services; these tables contain coordination state only.
async fn migrate_v49(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_convergence (
            id TEXT PRIMARY KEY,
            owner_kind TEXT NOT NULL CHECK(owner_kind IN ('turn', 'run')),
            owner_session_id TEXT,
            owner_turn_id TEXT,
            owner_run_id TEXT,
            objective TEXT NOT NULL,
            criteria_json TEXT NOT NULL,
            objective_digest TEXT NOT NULL,
            criteria_digest TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('pending', 'producing', 'verifying', 'awaiting_decision', 'repairing', 'replanning', 'completed', 'failed', 'cancelled', 'exhausted')),
            current_cycle INTEGER NOT NULL CHECK(current_cycle >= 0 AND current_cycle <= 4),
            max_cycles INTEGER NOT NULL CHECK(max_cycles > 0 AND max_cycles <= 4),
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            terminal_at INTEGER,
            revision INTEGER NOT NULL CHECK(revision >= 0),
            idempotency_key TEXT NOT NULL UNIQUE,
            request_fingerprint TEXT NOT NULL,
            CHECK ((owner_kind = 'turn' AND owner_session_id IS NOT NULL AND owner_turn_id IS NOT NULL AND owner_run_id IS NULL)
                OR (owner_kind = 'run' AND owner_session_id IS NULL AND owner_turn_id IS NULL AND owner_run_id IS NOT NULL))
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS agent_convergence_cycle (
            convergence_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL CHECK(ordinal >= 0 AND ordinal <= 3),
            producer_group_id TEXT,
            producer_run_ids_json TEXT NOT NULL DEFAULT '[]',
            verifier_run_id TEXT,
            verdict_json TEXT,
            decision TEXT CHECK(decision IN ('accept', 'repair', 'replan', 'stop', 'escalate')),
            source_base_commit TEXT,
            result_commit TEXT,
            created_at INTEGER NOT NULL,
            completed_at INTEGER,
            PRIMARY KEY(convergence_id, ordinal),
            FOREIGN KEY(convergence_id) REFERENCES agent_convergence(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_convergence_owner_turn ON agent_convergence(owner_kind, owner_session_id, owner_turn_id)",
        "CREATE INDEX IF NOT EXISTS idx_agent_convergence_owner_run ON agent_convergence(owner_kind, owner_run_id)",
        "CREATE INDEX IF NOT EXISTS idx_agent_convergence_status_updated ON agent_convergence(status, updated_at)",
        "CREATE INDEX IF NOT EXISTS idx_agent_convergence_cycle_verifier ON agent_convergence_cycle(verifier_run_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable canonical principal and
/// project-membership domain. The tables store identity metadata only; no
/// credential secret, token, or key material belongs here. Membership rows are
/// never physically deleted so a stale writer cannot silently restore revoked
/// authority; revocation is a revision-bumped state transition.
async fn migrate_v51(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS principal (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL CHECK (kind IN ('human','service_account','node','local_owner')),
            display_name TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('active','disabled')),
            revision INTEGER NOT NULL CHECK (revision > 0),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS project_membership (
            project_id TEXT NOT NULL,
            principal_id TEXT NOT NULL,
            role TEXT NOT NULL CHECK (role IN ('viewer','contributor','maintainer','owner')),
            state TEXT NOT NULL CHECK (state IN ('active','suspended','revoked')),
            revision INTEGER NOT NULL CHECK (revision > 0),
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            PRIMARY KEY (project_id, principal_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_principal_kind ON principal(kind)",
        "CREATE INDEX IF NOT EXISTS idx_principal_status ON principal(status)",
        "CREATE INDEX IF NOT EXISTS idx_project_membership_principal ON project_membership(principal_id)",
        "CREATE INDEX IF NOT EXISTS idx_project_membership_state ON project_membership(state)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable personal-token records.
///
/// Stores SHA-256 digests, owner, expiry, and revocation — never plaintext.
/// Revocation is monotonic (`revoked_at` is set once via `COALESCE`) and
/// restart-safe. Personal tokens authenticate distinct team principals on
/// network transports; the legacy global bearer remains a bootstrap-only
/// seam owned outside this table.
async fn migrate_v52(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS personal_auth_token (
            token_id TEXT PRIMARY KEY,
            principal_id TEXT NOT NULL,
            token_digest TEXT NOT NULL,
            token_prefix TEXT NOT NULL,
            label TEXT NOT NULL,
            auth_method TEXT NOT NULL CHECK (auth_method IN ('personal_token')),
            transport_class TEXT NOT NULL CHECK (transport_class IN ('authenticated_remote')),
            time_created INTEGER NOT NULL,
            expires_at INTEGER,
            revoked_at INTEGER
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_personal_auth_token_principal ON personal_auth_token(principal_id)",
        "CREATE INDEX IF NOT EXISTS idx_personal_auth_token_revoked ON personal_auth_token(revoked_at)",
        "CREATE INDEX IF NOT EXISTS idx_personal_auth_token_expires ON personal_auth_token(expires_at)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable originating-principal
/// attribution.
///
/// One row per attributed scope `(scope_kind, scope_id)` naming the
/// transport-bound origin principal plus the captured authorization
/// decision context. The first write wins (immutable origin); older
/// records are attributed explicitly through the `legacy-local`
/// provenance marker, never by fabricating a team identity.
async fn migrate_v53(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS origin_attribution (
            scope_kind TEXT NOT NULL CHECK (scope_kind IN ('session','turn','run','job','worktree','provider')),
            scope_id TEXT NOT NULL,
            origin_principal TEXT NOT NULL,
            origin_kind TEXT NOT NULL,
            auth_method TEXT NOT NULL,
            transport_class TEXT NOT NULL,
            policy TEXT NOT NULL,
            membership_revision INTEGER,
            decision_id TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            attribution_json TEXT NOT NULL,
            PRIMARY KEY (scope_kind, scope_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_origin_attribution_principal ON origin_attribution(origin_principal)",
        "CREATE INDEX IF NOT EXISTS idx_origin_attribution_decision ON origin_attribution(decision_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Append-only structural audit
/// record/store with content-retention separation.
///
/// `audit_event` rows are append-only: the coordinator assigns `seq` via
/// `AUTOINCREMENT` (restart-safe through `sqlite_sequence`) and `event_id`
/// is `UNIQUE` for idempotent retransmission. There is no `UPDATE` or
/// `DELETE` path for structural rows. Optional content bodies live in the
/// separate `audit_body` table with their own expiry and may be deleted
/// without touching the structural record or its digests.
async fn migrate_v54(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS audit_event (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            event_id TEXT NOT NULL UNIQUE,
            action TEXT NOT NULL,
            visibility TEXT NOT NULL CHECK (visibility IN ('project','session_participants','actor_only','administrators')),
            actor_principal TEXT NOT NULL,
            actor_kind TEXT NOT NULL,
            auth_method TEXT NOT NULL,
            transport_class TEXT NOT NULL,
            policy TEXT NOT NULL,
            decision_id TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            causation_parent TEXT,
            project_id TEXT,
            session_id TEXT,
            turn_id TEXT,
            run_id TEXT,
            job_id TEXT,
            worktree_id TEXT,
            provider_connection_id TEXT,
            metadata_json TEXT NOT NULL,
            metadata_digest TEXT NOT NULL,
            content_digest TEXT,
            body_ref TEXT,
            body_expires_at INTEGER,
            time_created INTEGER NOT NULL
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_audit_event_project_seq ON audit_event(project_id, seq)",
        "CREATE INDEX IF NOT EXISTS idx_audit_event_actor ON audit_event(actor_principal, seq)",
        "CREATE INDEX IF NOT EXISTS idx_audit_event_action ON audit_event(action, seq)",
        "CREATE INDEX IF NOT EXISTS idx_audit_event_decision ON audit_event(decision_id)",
        r#"
        CREATE TABLE IF NOT EXISTS audit_body (
            body_ref TEXT PRIMARY KEY,
            event_id TEXT NOT NULL,
            content_digest TEXT NOT NULL,
            body BLOB NOT NULL,
            byte_length INTEGER NOT NULL,
            expires_at INTEGER,
            time_created INTEGER NOT NULL
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_audit_body_event ON audit_body(event_id)",
        "CREATE INDEX IF NOT EXISTS idx_audit_body_expires ON audit_body(expires_at)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Durable project channels, messages with
/// append-only revision history, per-principal read markers, and client
/// idempotency keys.
///
/// `chat_message` rows are the live retention window (oldest pruned
/// first); `chat_revision` rows survive pruning so edit/redact history
/// remains append-only. Composing leases stay ephemeral in memory and
/// have no table. Additive `IF NOT EXISTS`, safe on existing databases.
async fn migrate_v55(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::collaboration::CHAT_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Durable structured chat-action projections.
///
/// `chat_action` rows are reference/status projections only; the job
/// is canonical durable state in the scheduler/job stores. The
/// `(channel_id, idempotency_key)` unique index is the retry backstop
/// so duplicate submissions converge without a second job. Additive
/// `IF NOT EXISTS`, safe on existing databases.
async fn migrate_v56(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::collaboration::CHAT_ACTION_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Durable continuation-checkpoint candidates.
///
/// A dedicated additive table rather than the historical `checkpoints`
/// table (a different full-session snapshot contract) or the user-facing
/// goal Markdown journal. Rows move `prepared -> installed | aborted`;
/// only `installed` rows are resume authority. The install path commits
/// the status change together with the durable `ContextCompacted` event
/// in one transaction, so restart never observes one without the other.
async fn migrate_v57(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS continuation_checkpoint (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            sequence INTEGER NOT NULL CHECK (sequence > 0),
            previous_installed_id TEXT,
            schema_version INTEGER NOT NULL CHECK (schema_version > 0),
            status TEXT NOT NULL CHECK (status IN ('prepared', 'installed', 'aborted')),
            payload_digest TEXT NOT NULL,
            payload_json TEXT NOT NULL CHECK (length(payload_json) <= 131072),
            abort_reason TEXT CHECK (abort_reason IS NULL OR length(abort_reason) <= 1024),
            created_at INTEGER NOT NULL,
            installed_at INTEGER,
            aborted_at INTEGER,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE,
            UNIQUE(session_id, sequence)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_continuation_checkpoint_latest ON \
         continuation_checkpoint(session_id, status, sequence DESC)",
        "CREATE INDEX IF NOT EXISTS idx_continuation_checkpoint_session_id ON \
         continuation_checkpoint(session_id, id)",
        "CREATE INDEX IF NOT EXISTS idx_continuation_checkpoint_lineage ON \
         continuation_checkpoint(session_id, sequence)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Daemon-owned principal-scoped runtime
/// preferences for approval mode, sandbox profile, and (reserved) last
/// provider/model identity.
///
/// Additive `IF NOT EXISTS`, safe on existing databases. Pre-preference
/// databases open cleanly with no rows; readers fall back to
/// `Interactive`/`WorkspaceWrite`. No secrets are stored here.
async fn migrate_v58(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::approval::RUNTIME_PREFERENCE_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Durable revisioned WorkPlan/WorkItem foundation.
///
/// Additive `IF NOT EXISTS`, safe on existing databases. Pre-WorkPlan
/// databases open cleanly with no rows; readers treat absence as
/// legacy/current behavior with no active plan. No Goal/Todo/session rows
/// are backfilled. No model-visible behavior changes.
async fn migrate_v59(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::work_plan::WORK_PLAN_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Durable WorkOrder/Occurrence/SequenceLane
/// foundation.
///
/// Additive `IF NOT EXISTS`, safe on existing databases. Pre-WorkOrder
/// databases gain empty tables; readers treat absence as no waiting
/// work. No `schedule` row is backfilled into work orders and no session
/// row is created. No execution behavior changes.
async fn migrate_v60(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::work_order::WORK_ORDER_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Admit the `work_order` origin-attribution
/// scope.
///
/// The v53 `origin_attribution` table pins its scope kinds in a SQL
/// `CHECK` that predates work orders, so the store rebuilds the table
/// with the extended kind set. Every existing row is copied verbatim
/// (same columns, same primary key); fresh databases receive the new
/// shape directly. The Rust-side scope allow-list already admits
/// `work_order`; this migration aligns the durable backstop so creator
/// origin capture on work-order creation persists instead of failing
/// closed.
async fn migrate_v61(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    const NEW_SCHEMA: &str = r#"
        CREATE TABLE IF NOT EXISTS origin_attribution_new (
            scope_kind TEXT NOT NULL CHECK (scope_kind IN ('session','turn','run','job','worktree','provider','work_order')),
            scope_id TEXT NOT NULL,
            origin_principal TEXT NOT NULL,
            origin_kind TEXT NOT NULL,
            auth_method TEXT NOT NULL,
            transport_class TEXT NOT NULL,
            policy TEXT NOT NULL,
            membership_revision INTEGER,
            decision_id TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            attribution_json TEXT NOT NULL,
            PRIMARY KEY (scope_kind, scope_id)
        )
        "#;
    sqlx::query(NEW_SCHEMA)
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    let legacy_exists: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'origin_attribution'",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    if legacy_exists.0 > 0 {
        for statement in [
            "INSERT OR IGNORE INTO origin_attribution_new \
             (scope_kind, scope_id, origin_principal, origin_kind, auth_method, transport_class, \
              policy, membership_revision, decision_id, correlation_id, time_created, \
              attribution_json) \
             SELECT scope_kind, scope_id, origin_principal, origin_kind, auth_method, \
              transport_class, policy, membership_revision, decision_id, correlation_id, \
              time_created, attribution_json FROM origin_attribution",
            "DROP TABLE origin_attribution",
            "ALTER TABLE origin_attribution_new RENAME TO origin_attribution",
        ] {
            sqlx::query(statement)
                .execute(&mut **tx)
                .await
                .map_err(|e| StorageError::Migration(e.to_string()))?;
        }
    } else {
        sqlx::query("ALTER TABLE origin_attribution_new RENAME TO origin_attribution")
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    for statement in [
        "CREATE INDEX IF NOT EXISTS idx_origin_attribution_principal ON origin_attribution(origin_principal)",
        "CREATE INDEX IF NOT EXISTS idx_origin_attribution_decision ON origin_attribution(decision_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Task-composer model preference scope.
///
/// Adds nullable `last_task_provider_connection_id`/`last_task_model_id`
/// columns to `runtime_preferences`. Additive and restart-safe: existing
/// rows keep their ordinary session preference, approval mode, and
/// sandbox profile; the new columns default to `NULL` ("no Task
/// preference"). Bounds are enforced in Rust
/// (`validate_identity_field` on write, `sanitize_identity` on read).
async fn migrate_v62(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::approval::RUNTIME_PREFERENCE_TASK_MODEL_MIGRATION_STATEMENTS {
        add_column_ignore_duplicate(&mut *tx, (*statement).to_string()).await?;
    }
    Ok(())
}
/// External task-trigger capability.
///
/// Adds verifier-only `task_trigger` credentials plus the
/// `task_trigger_receipt` idempotency ledger. Additive and
/// restart-safe: existing work orders, occurrences, and lanes are
/// untouched; fresh databases receive the shape directly through the
/// shared `TASK_TRIGGER_SCHEMA_STATEMENTS`. No trigger plaintext is
/// ever a column; only the SHA-256 verifier persists.
async fn migrate_v63(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::work_order::TASK_TRIGGER_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Revisioned project/channel chat
/// access policy (ADR-0006).
///
/// Additive `IF NOT EXISTS`, safe on existing databases. Pre-policy
/// databases gain empty tables; readers treat absence as role
/// defaults (Viewer denied, Contributor+ allowed, channels inherit
/// project policy). No chat rows are backfilled and no role grants
/// change.
async fn migrate_v64(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::collaboration::CHAT_POLICY_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Turn-scoped shared-session
/// controller lease (ADR-0007).
///
/// Additive `IF NOT EXISTS`, safe on existing databases. Pre-lease
/// databases gain empty tables; readers treat absence as "no
/// controller" and control fails closed until an explicit takeover.
/// No turn rows are backfilled: existing active turns encountered
/// during upgrade derive controller identity only from trustworthy
/// stored origin attribution, otherwise recovery takeover is required.
async fn migrate_v65(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::session_control::SESSION_CONTROL_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Eggwork fixed-target finite-job executor:
/// durable execution target on `job` and remote execution provenance
/// on `job_attempt`. Additive columns only; existing rows default to
/// `Local` (`target_kind = 'local'`, `target_node_id = NULL`).
async fn migrate_v66(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        "ALTER TABLE job ADD COLUMN target_kind TEXT NOT NULL DEFAULT 'local'",
        "ALTER TABLE job ADD COLUMN target_node_id TEXT",
        "ALTER TABLE job_attempt ADD COLUMN remote_handle_json TEXT",
    ] {
        add_column_ignore_duplicate(&mut *tx, statement.to_string()).await?;
    }
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_job_target_node ON job(target_node_id)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Eggplan repository Plan binding: durable mirror identity,
/// reconciliation state, the per-item id map, and the host-authored
/// work-order binding request. Purely additive tables — no historical
/// plan, work order, job, or item row is modified, and no row is
/// backfilled. Absent rows mean "unbound", which is exactly the
/// older behavior.
async fn migrate_v68(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::work_plan::WORK_PLAN_REPOSITORY_BINDING_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Provider connection qualification axis.
///
/// Catalog reachability (`status`) and credential verification are separate
/// facts. Historically `status = 'healthy'` was written whenever a catalog
/// probe succeeded, which asserted both reachability *and* that a credential
/// had been accepted — false for every provider whose `models()` returns a
/// local/static array, for best-effort compatible discovery that falls back
/// instead of proving auth, and for publicly readable `/models` endpoints.
///
/// `credential_status` makes the second axis explicit and durable. The
/// default is `'unverified'`, which is the conservative mapping for every
/// pre-existing row: nothing in the v68 schema recorded authenticated
/// evidence, so no historical row can be honestly promoted to `'verified'`.
/// The CHECK constraint values are the persisted contract shared with
/// `codegg_providers::qualification::CredentialVerification::code()`.
async fn migrate_v69(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE provider_connection_health ADD COLUMN credential_status TEXT NOT NULL \
         DEFAULT 'unverified' CHECK (credential_status IN \
         ('verified', 'unverified', 'authentication_failed', 'no_credential_required'))"
            .to_string(),
    )
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_provider_connection_health_credential ON \
         provider_connection_health(credential_status, checked_at DESC)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// `cached_models` originally declared `id TEXT PRIMARY KEY`, but the
/// table stores a **cross-provider** catalog: the same model id is
/// legitimately advertised by several providers at once (`gpt-*` on
/// OpenAI/Azure/OpenRouter, `claude-*` on Anthropic/Bedrock, `gemini-*`
/// on Google/Vertex). A whole-batch insert therefore aborted on
/// `UNIQUE constraint failed: cached_models.id`, and because the writer
/// clears the table first, the cache was left permanently empty — every
/// discovery refresh then re-hit the network.
async fn migrate_v70(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS cached_models_v70 (
            id TEXT NOT NULL,
            provider TEXT NOT NULL,
            name TEXT NOT NULL,
            context_window INTEGER,
            max_output_tokens INTEGER,
            supports_tools INTEGER NOT NULL DEFAULT 1,
            supports_vision INTEGER NOT NULL DEFAULT 0,
            fetched_at INTEGER NOT NULL,
            PRIMARY KEY (id, provider)
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    // Carry forward whatever the old single-key table managed to hold.
    // `SELECT DISTINCT` keeps the rebuild safe even if the old table was
    // written by an older build that tolerated duplicates.
    sqlx::query(
        "INSERT OR IGNORE INTO cached_models_v70 \
         (id, provider, name, context_window, max_output_tokens, \
          supports_tools, supports_vision, fetched_at) \
         SELECT DISTINCT id, provider, name, context_window, \
                max_output_tokens, supports_tools, supports_vision, fetched_at \
         FROM cached_models",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("DROP TABLE IF EXISTS cached_models")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("ALTER TABLE cached_models_v70 RENAME TO cached_models")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    sqlx::query("CREATE INDEX IF NOT EXISTS cached_models_provider_idx ON cached_models(provider)")
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;

    Ok(())
}

/// Durable, bounded ownership for redacted shell
/// projections explicitly staged for one session and authenticated principal.
async fn migrate_v71(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS human_shell_promotion (
            id TEXT PRIMARY KEY,
            source_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            principal_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            projection TEXT NOT NULL,
            projection_bytes INTEGER NOT NULL CHECK (projection_bytes >= 0 AND projection_bytes <= 32768),
            projection_sha256 TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('pending', 'consumed', 'expired')),
            created_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER NOT NULL,
            consumed_turn_id TEXT,
            consumed_at_ms INTEGER,
            CHECK (
                (status = 'pending' AND consumed_turn_id IS NULL AND consumed_at_ms IS NULL)
                OR (status = 'consumed' AND consumed_turn_id IS NOT NULL AND consumed_at_ms IS NOT NULL)
                OR status = 'expired'
            ),
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_human_shell_promotion_pending \
         ON human_shell_promotion(session_id, principal_id, status, expires_at_ms)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Durable generic job background subscriptions
/// and terminal notifications.
///
/// Two additive tables, mirroring the Tool Program `tool_program_notification`
/// shape without mutating its IDs or rows:
///
/// - `job_background_subscription`: one row per explicitly subscribed
///   background job, written after durable job acceptance and before the
///   `JobHandle` is returned. Foreground or historic jobs never gain rows
///   here, so they can never retroactively create action items.
/// - `job_notification`: one row per logical terminal (`notice_id = job_id`),
///   with CAS claim/ack state, bounded payload, and durable injection key.
///
/// No historical job row is backfilled: absent subscription means "not a
/// background job", which is exactly the older behavior.
async fn migrate_v73(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS job_background_subscription (
            job_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            turn_id TEXT,
            invocation_key TEXT NOT NULL,
            kind TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            record_json TEXT NOT NULL
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_job_background_subscription_session ON job_background_subscription(session_id, created_at)",
        r#"
        CREATE TABLE IF NOT EXISTS job_notification (
            notice_id TEXT PRIMARY KEY,
            job_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            turn_id TEXT,
            kind TEXT NOT NULL,
            status TEXT NOT NULL,
            summary TEXT NOT NULL,
            run_id TEXT,
            payload_digest TEXT NOT NULL,
            state TEXT NOT NULL,
            record_json TEXT NOT NULL,
            claim_owner TEXT,
            claim_lease_until INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            delivered_at INTEGER,
            injection_key TEXT NOT NULL,
            injected_event_id TEXT,
            UNIQUE(job_id, notice_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_job_notification_session ON job_notification(session_id, state, created_at)",
        "CREATE INDEX IF NOT EXISTS idx_job_notification_job ON job_notification(job_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable single-use continuation leases.
///
/// One row per terminal notice that opted into `resume_owner` at submit
/// time (`lease_id = notice_id = job_id`). The lease binds immutable
/// session/owner/principal/workspace/turn ancestry, the authorized
/// continuation mode, expiry, and a single-wake budget. Delivery consumes
/// the lease exactly once via CAS; expiry/cancel/revocation suppresses it.
/// No inference is ever spent by the lease row itself — consumption only
/// authorizes one bounded continuation at the next safe, user-authorized
/// turn boundary. No historical row is backfilled: absent lease means
/// `notify_only`, the conservative default.
async fn migrate_v74(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS job_continuation_lease (
            lease_id TEXT PRIMARY KEY,
            notice_id TEXT NOT NULL,
            job_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            turn_id TEXT,
            owner_principal TEXT,
            workspace_id TEXT,
            authorized_mode TEXT NOT NULL CHECK (authorized_mode IN ('resume_owner')),
            status TEXT NOT NULL CHECK (status IN ('pending', 'consumed', 'expired', 'suppressed')),
            expiry_ms INTEGER NOT NULL,
            max_wakes INTEGER NOT NULL CHECK (max_wakes >= 1 AND max_wakes <= 8),
            wakes_used INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            record_json TEXT NOT NULL,
            UNIQUE(notice_id, lease_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_job_continuation_lease_session ON job_continuation_lease(session_id, status, expiry_ms)",
        "CREATE INDEX IF NOT EXISTS idx_job_continuation_lease_job ON job_continuation_lease(job_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable GitHub Actions watch records.
///
/// One row per explicitly created watch (`watch_id` stable per accepted
/// invocation). The row carries the frozen immutable target, observation
/// scheduling state (`next_check_at`, backoff, ETag, attempt budget,
/// expiry), owner lineage, and the terminal result. No historical row is
/// backfilled: absent row means "no watch". The terminal CI result is
/// delivered once through the job-notification table (kind
/// `ci_watch`); the watch row itself never carries model-visible content.
async fn migrate_v75(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS ci_watch (
            watch_id TEXT PRIMARY KEY,
            provider TEXT NOT NULL,
            owner TEXT NOT NULL,
            repo TEXT NOT NULL,
            run_id INTEGER,
            commit_sha TEXT,
            check_selector TEXT,
            session_id TEXT NOT NULL,
            turn_id TEXT,
            invocation_key TEXT NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('pending', 'observing', 'completed_success', 'completed_failure', 'cancelled', 'expired', 'needs_attention')),
            conclusion TEXT,
            conclusion_detail TEXT,
            last_etag TEXT,
            next_check_at INTEGER NOT NULL,
            attempt_count INTEGER NOT NULL DEFAULT 0,
            attempt_budget INTEGER NOT NULL,
            expiry_ms INTEGER NOT NULL,
            owner_principal TEXT,
            workspace_id TEXT,
            credential_ref TEXT NOT NULL,
            api_base_url TEXT NOT NULL,
            last_observed_sha TEXT,
            last_run_status TEXT,
            final_url TEXT,
            failure_summary TEXT,
            on_complete TEXT NOT NULL DEFAULT 'notify_only',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            record_json TEXT NOT NULL,
            UNIQUE(provider, owner, repo, run_id, commit_sha, check_selector, session_id, invocation_key)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_ci_watch_session ON ci_watch(session_id, state, next_check_at)",
        "CREATE INDEX IF NOT EXISTS idx_ci_watch_due ON ci_watch(state, next_check_at)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Persisted cross-service observation
/// lease for `ci_watch`.
///
/// Three additive columns, no backfill beyond safe defaults:
///
/// - `claim_owner` — opaque daemon/service identity holding the current
///   observation lease (NULL when unclaimed).
/// - `claim_until` — wall-clock expiry (ms) of that lease (NULL when
///   unclaimed). Expired claims are recoverable by any live service.
/// - `generation` — monotonically increasing claim epoch. Each successful
///   CAS claim bumps it; a slow old holder whose generation no longer
///   matches the durable row must fail its stale final update instead of
///   overwriting a newer terminal state.
///
/// Existing rows keep `NULL, NULL, 0` (unclaimed, generation zero), which
/// is exactly the older behavior. `record_json` continues to carry the
/// full snapshot; the new columns are the cross-service CAS authority.
async fn migrate_v76(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        "ALTER TABLE ci_watch ADD COLUMN claim_owner TEXT",
        "ALTER TABLE ci_watch ADD COLUMN claim_until INTEGER",
        "ALTER TABLE ci_watch ADD COLUMN generation INTEGER NOT NULL DEFAULT 0",
    ] {
        add_column_ignore_duplicate(&mut *tx, statement.to_string()).await?;
    }
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_ci_watch_claim ON ci_watch(state, next_check_at, claim_until)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Explicit idle-continuation grants
/// and exactly-once dispatch intents.
///
/// Two additive tables, no backfill (absent grant = no autonomous resume):
///
/// - `continuation_grant`: one row per host-trusted user/task approval that
///   authorizes at most one bounded owner turn for one background wait
///   (`notice_job_id` = background `job_id` or `ciwatch:<watch_id>`). Binds
///   principal, session, workspace, originating task/turn, allowed model/
///   connection, budgets, expiry, and max continuations (default 1). Legacy
///   `resume_owner` leases without a grant row never auto-resume.
/// - `idle_continuation`: one row per `(notice_id, grant_id)` dispatch
///   (`intent_id` stable). `Pending -> Claimed -> TurnAccepted -> Started ->
///   Completed`, plus `Suppressed/Expired/NeedsAttention`. First-write-wins;
///   a crash after provider submission becomes `needs_attention` (no blind
///   replay). Exactly-once logical admission; external provider execution is
///   at-most-once per intent, never claimed as exactly-once.
async fn migrate_v77(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS continuation_grant (
            grant_id TEXT PRIMARY KEY,
            notice_job_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            owner_principal TEXT,
            workspace_id TEXT,
            origin_turn_id TEXT,
            allowed_model TEXT,
            allowed_connection TEXT,
            max_continuations INTEGER NOT NULL DEFAULT 1 CHECK (max_continuations >= 1 AND max_continuations <= 4),
            used_continuations INTEGER NOT NULL DEFAULT 0,
            max_tokens INTEGER,
            max_tool_calls INTEGER,
            max_duration_ms INTEGER,
            status TEXT NOT NULL DEFAULT 'approved' CHECK (status IN ('pending', 'approved', 'revoked', 'consumed', 'expired')),
            expiry_ms INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            record_json TEXT NOT NULL
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_continuation_grant_job ON continuation_grant(notice_job_id, status, expiry_ms)",
        "CREATE INDEX IF NOT EXISTS idx_continuation_grant_session ON continuation_grant(session_id, status, expiry_ms)",
        r#"
        CREATE TABLE IF NOT EXISTS idle_continuation (
            intent_id TEXT PRIMARY KEY,
            notice_id TEXT NOT NULL,
            grant_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('pending', 'eligible', 'claimed', 'turn_accepted', 'started', 'completed', 'suppressed', 'expired', 'needs_attention')),
            turn_id TEXT,
            cause TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            record_json TEXT NOT NULL,
            UNIQUE(notice_id, grant_id)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_idle_continuation_notice ON idle_continuation(notice_id, state)",
        "CREATE INDEX IF NOT EXISTS idx_idle_continuation_session ON idle_continuation(session_id, state)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}
/// Admit the `continuation_grant`
/// origin-attribution scope.
///
/// Same rebuild pattern as v61 (`work_order`): the v53
/// `origin_attribution` table pins its scope kinds in a SQL `CHECK`, so
/// the store rebuilds the table with the extended kind set. Every
/// existing row is copied verbatim (same columns, same primary key);
/// fresh databases receive the new shape directly. The Rust-side scope
/// allow-list already admits `continuation_grant`; this migration aligns
/// the durable backstop so host-grant origin capture persists instead of
/// failing closed (a grant without stored origin stays non-autonomous).
async fn migrate_v78(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    const NEW_SCHEMA: &str = r#"
        CREATE TABLE IF NOT EXISTS origin_attribution_new (
            scope_kind TEXT NOT NULL CHECK (scope_kind IN ('session','turn','run','job','worktree','provider','work_order','continuation_grant')),
            scope_id TEXT NOT NULL,
            origin_principal TEXT NOT NULL,
            origin_kind TEXT NOT NULL,
            auth_method TEXT NOT NULL,
            transport_class TEXT NOT NULL,
            policy TEXT NOT NULL,
            membership_revision INTEGER,
            decision_id TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            time_created INTEGER NOT NULL,
            attribution_json TEXT NOT NULL,
            PRIMARY KEY (scope_kind, scope_id)
        )
        "#;
    sqlx::query(NEW_SCHEMA)
        .execute(&mut **tx)
        .await
        .map_err(|e| StorageError::Migration(e.to_string()))?;
    let legacy_exists: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'origin_attribution'",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    if legacy_exists.0 > 0 {
        for statement in [
            "INSERT OR IGNORE INTO origin_attribution_new \
             (scope_kind, scope_id, origin_principal, origin_kind, auth_method, transport_class, \
              policy, membership_revision, decision_id, correlation_id, time_created, \
              attribution_json) \
             SELECT scope_kind, scope_id, origin_principal, origin_kind, auth_method, \
              transport_class, policy, membership_revision, decision_id, correlation_id, \
              time_created, attribution_json FROM origin_attribution",
            "DROP TABLE origin_attribution",
            "ALTER TABLE origin_attribution_new RENAME TO origin_attribution",
        ] {
            sqlx::query(statement)
                .execute(&mut **tx)
                .await
                .map_err(|e| StorageError::Migration(e.to_string()))?;
        }
    } else {
        sqlx::query("ALTER TABLE origin_attribution_new RENAME TO origin_attribution")
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    for statement in [
        "CREATE INDEX IF NOT EXISTS idx_origin_attribution_principal ON origin_attribution(origin_principal)",
        "CREATE INDEX IF NOT EXISTS idx_origin_attribution_decision ON origin_attribution(decision_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable responsibility claims and
/// bounded dependency edges. These records describe intent only; they do not
/// grant filesystem, Git, scheduler, or sandbox authority.
async fn migrate_v79(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS workstream_claim (
            claim_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            claim_kind TEXT NOT NULL CHECK (claim_kind IN ('task','path','interface')),
            target TEXT NOT NULL CHECK (length(target) BETWEEN 1 AND 256),
            state TEXT NOT NULL CHECK (state IN ('offered','claimed','released','blocked','completed')),
            owner_kind TEXT NOT NULL CHECK (owner_kind IN ('principal','run')),
            owner_id TEXT NOT NULL CHECK (length(owner_id) BETWEEN 1 AND 128),
            version INTEGER NOT NULL CHECK (version >= 1),
            lease_generation INTEGER NOT NULL CHECK (lease_generation >= 1),
            lease_expires_at INTEGER,
            idempotency_key TEXT NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 128),
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY (group_id) REFERENCES agent_run_group(group_id) ON DELETE CASCADE,
            UNIQUE (group_id, idempotency_key)
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_workstream_claim_group_state ON workstream_claim(group_id, state, updated_at)",
        "CREATE INDEX IF NOT EXISTS idx_workstream_claim_owner ON workstream_claim(owner_kind, owner_id, state)",
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_workstream_claim_active_target
        ON workstream_claim(group_id, claim_kind, target)
        WHERE state IN ('offered','claimed','blocked')
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS workstream_claim_dependency (
            claim_id TEXT NOT NULL,
            prerequisite_claim_id TEXT,
            prerequisite_run_id TEXT,
            created_at INTEGER NOT NULL,
            CHECK ((prerequisite_claim_id IS NOT NULL) != (prerequisite_run_id IS NOT NULL)),
            PRIMARY KEY (claim_id, prerequisite_claim_id, prerequisite_run_id),
            FOREIGN KEY (claim_id) REFERENCES workstream_claim(claim_id) ON DELETE CASCADE,
            FOREIGN KEY (prerequisite_claim_id) REFERENCES workstream_claim(claim_id) ON DELETE CASCADE,
            FOREIGN KEY (prerequisite_run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_workstream_claim_dependency_prerequisite ON workstream_claim_dependency(prerequisite_claim_id, prerequisite_run_id)",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_workstream_claim_dependency_claim ON workstream_claim_dependency(claim_id, prerequisite_claim_id) WHERE prerequisite_claim_id IS NOT NULL",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_workstream_claim_dependency_run ON workstream_claim_dependency(claim_id, prerequisite_run_id) WHERE prerequisite_run_id IS NOT NULL",
        r#"
        CREATE TABLE IF NOT EXISTS workstream_claim_event (
            event_id TEXT PRIMARY KEY,
            claim_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            actor_kind TEXT NOT NULL CHECK (actor_kind IN ('principal','run')),
            actor_id TEXT NOT NULL CHECK (length(actor_id) BETWEEN 1 AND 128),
            action TEXT NOT NULL CHECK (action IN ('claimed','renewed','released','blocked','unblocked','completed','handed_off','offer_accepted','handoff_requested','expired','dependency_added')),
            version INTEGER NOT NULL CHECK (version >= 1),
            lease_generation INTEGER NOT NULL CHECK (lease_generation >= 1),
            created_at INTEGER NOT NULL,
            FOREIGN KEY (claim_id) REFERENCES workstream_claim(claim_id) ON DELETE CASCADE,
            FOREIGN KEY (group_id) REFERENCES agent_run_group(group_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_workstream_claim_event_group ON workstream_claim_event(group_id, created_at, event_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
    }
    Ok(())
}

/// Durable, bounded, expiring user prompt queue entries (ADR-0035).
///
/// Additive only. The status `CHECK` enumerates all five values, which was
/// deliberate while three of them had no producer: SQLite cannot `ALTER` a
/// `CHECK`, so enumerating them up front avoided a create-copy-drop-rename
/// rebuild of a durable user table later. Every one has a producer now —
/// `delivering` on claim, `delivered` on a recorded turn, `failed` on a
/// recorded refusal — so this constraint admits no unreachable value. A
/// `CHECK` value is a validation constraint, not a code path; it cannot
/// execute wrongly.
///
/// `run_at_ms` is deliberately absent here: it is added as a nullable column
/// through `ALTER TABLE … ADD COLUMN`, which SQLite performs in place with no
/// rebuild.
async fn migrate_v80(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS user_prompt_queue_entry (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
            text TEXT NOT NULL,
            text_bytes INTEGER NOT NULL CHECK (text_bytes >= 0 AND text_bytes <= 65536),
            status TEXT NOT NULL CHECK (
                status IN ('pending', 'delivering', 'delivered', 'failed', 'expired')
            ),
            failure_reason TEXT,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            expires_at_ms INTEGER NOT NULL,
            delivered_turn_id TEXT,
            delivered_at_ms INTEGER,
            UNIQUE (session_id, ordinal),
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_user_prompt_queue_entry_session \
         ON user_prompt_queue_entry(session_id, status, ordinal)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// M002b (ADR-0037, Option B): the durable session-scoped queue-owner binding.
///
/// Additive only, and it carries **nothing but** the owner row. v80 is closed
/// and is never edited; ADR-0037's Compatibility section moved this binding out
/// of v80 precisely so the shipped queue migration stayed untouched.
///
/// The owner row is the authority for queue mutation while the session is
/// **idle** — the case the turn-scoped controller lease structurally cannot
/// express, because that row exists only while a turn runs. It is deliberately a
/// second identity concept sitting beside the turn controller lease; see
/// `architecture/core.md` for which question each one answers.
///
/// `revision` is the concurrency fence for ownership transfer, mirroring
/// `session_turn_controller.revision`: a transfer carries `expected_revision`
/// and exactly one of two concurrent transfers wins. `revision >= 0` is a
/// validation constraint, so it cannot execute wrongly.
///
/// `ON DELETE CASCADE` removes the authorization with the session, so a deleted
/// session cannot leave a dangling mutator behind.
async fn migrate_v81(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS user_prompt_queue_owner (
            session_id TEXT PRIMARY KEY,
            owner_principal TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK (revision >= 0),
            adopted_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// The optional due time for delayed queue delivery (ADR-0039).
///
/// This is the column v80's own comment reserved for this milestone, added
/// through the in-place `ALTER TABLE … ADD COLUMN` that comment specified. v80
/// and v81 are closed and are never edited.
///
/// **No `CHECK`, because none is needed.** A nullable column with no sentinel
/// admits every value the writer can produce, so there is no invalid state to
/// constrain. This matters structurally: v80's `status` CHECK cannot be altered
/// at all by SQLite without a table rebuild, so a design that had wanted a
/// "scheduled" status could not have got one additively.
///
/// **`NULL` means "no due time", not a sentinel.** A pre-v82 row reads back as
/// an ordinary immediate entry rather than as epoch 0, which is what lets the
/// eligibility predicate stay a single `(run_at_ms IS NULL OR run_at_ms <= ?)`
/// with no third case to special-case.
///
/// The partial index backs only the *cross-session* advance sweep
/// (`earliest_due_now` / `sessions_with_due_entries`), which is the one query
/// that cannot be answered by v80's existing `(session_id, status, ordinal)`
/// index. It is partial on purpose: its rows are exactly the scheduled pending
/// entries, bounded per session by `USER_PROMPT_QUEUE_MAX_PENDING`, so a queue
/// that never schedules anything pays nothing for it. The per-session claim
/// still filters due-ness through v80's index, scanning at most one queue's
/// worth of pending rows.
async fn migrate_v82(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    add_column_ignore_duplicate(
        &mut *tx,
        "ALTER TABLE user_prompt_queue_entry ADD COLUMN run_at_ms INTEGER".to_string(),
    )
    .await?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_user_prompt_queue_entry_due \
         ON user_prompt_queue_entry(run_at_ms, session_id) \
         WHERE status = 'pending' AND run_at_ms IS NOT NULL",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Durable parent-owned resources, immutable
/// child grant snapshots, and scheduler attempt leases.
async fn migrate_v83(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    let has_agent_run_table: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'agent_run')",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| StorageError::Migration(error.to_string()))?;
    if has_agent_run_table {
        let has_shared_scratch_column: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agent_run') WHERE name = 'shared_scratch_json')",
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(|error| StorageError::Migration(error.to_string()))?;
        if !has_shared_scratch_column {
            sqlx::query(
                "ALTER TABLE agent_run ADD COLUMN shared_scratch_json TEXT NOT NULL DEFAULT '[]'",
            )
            .execute(&mut **tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
        }
    }
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_scratch_resource (
            scratch_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            owner_key TEXT NOT NULL,
            owner_run_id TEXT,
            alias TEXT NOT NULL CHECK (length(alias) BETWEEN 1 AND 32),
            idempotency_key TEXT NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 512),
            revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0,1)),
            created_at INTEGER NOT NULL,
            UNIQUE (session_id, owner_key, idempotency_key),
            UNIQUE (session_id, owner_key, alias COLLATE NOCASE),
            FOREIGN KEY (owner_run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_scratch_resource_owner ON agent_scratch_resource(session_id, owner_key, revoked)",
        r#"
        CREATE TABLE IF NOT EXISTS agent_scratch_attempt_lease (
            scratch_id TEXT NOT NULL,
            resource_kind TEXT NOT NULL CHECK (resource_kind IN ('private_run','shared')),
            run_id TEXT NOT NULL,
            job_id TEXT NOT NULL,
            attempt_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (scratch_id, job_id, attempt_id),
            FOREIGN KEY (run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_scratch_attempt_lease_attempt ON agent_scratch_attempt_lease(job_id, attempt_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
    }
    Ok(())
}

/// The durable checkout writer permit.
///
/// One row per managed worktree — the checkout is the unit of serialization, so
/// the permit is keyed by the checkout, not by the writer. A writer that wants
/// to write takes this row's token; a writer that does not hold it does not
/// write.
///
/// The row is deliberately a **single** row per checkout rather than a table of
/// leases: there is exactly one writer token per checkout, so there is exactly
/// one place where "who may write right now" is decided. A separate lease table
/// would make that question answerable in more than one place.
///
/// `revision` is the monotonic compare-and-swap counter, `owner_token` is the
/// non-duplicable possession token, and `lease_generation` fences the row to
/// the worktree lease generation it was granted under. Together they defeat a
/// stale actor acting on a row it has not re-read — the ABA case.
///
/// `state` is a closed enum: `available`, `held`, `releasing`, `quarantined`.
/// `quarantined` is terminal until an operator releases it; a lease deadline
/// never frees a permit.
///
/// The writer permit migration is **v86**: v84 (the additive network-intent
/// preference) and v85 (the private index publication journal) were published
/// first, so this one yields the lower numbers — the same rule the ADR
/// renumbering follows. No published database changes meaning: v86 is additive
/// and runs after every earlier version.
async fn migrate_v86(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS writer_permit (
            worktree_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            repository_id TEXT,
            workspace_id TEXT NOT NULL,
            lease_generation INTEGER NOT NULL DEFAULT 1 CHECK (lease_generation >= 1),
            group_id TEXT,
            state TEXT NOT NULL CHECK (state IN ('available','held','releasing','quarantined')),
            owner_principal_id TEXT,
            owner_agent_run_id TEXT,
            owner_group_id TEXT,
            owner_attempt_id TEXT CHECK (owner_attempt_id IS NULL OR length(owner_attempt_id) <= 128),
            owner_token TEXT CHECK (owner_token IS NULL OR length(owner_token) <= 64),
            operation TEXT CHECK (operation IS NULL OR length(operation) <= 64),
            revision INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0),
            idempotency_key TEXT CHECK (idempotency_key IS NULL OR length(idempotency_key) BETWEEN 1 AND 128),
            request_fingerprint TEXT CHECK (request_fingerprint IS NULL OR length(request_fingerprint) <= 1024),
            lease_expires_at_ms INTEGER,
            quarantine_reason TEXT,
            quarantine_detail TEXT CHECK (quarantine_detail IS NULL OR length(quarantine_detail) <= 512),
            quarantined_at_ms INTEGER,
            acquired_at_ms INTEGER,
            updated_at_ms INTEGER NOT NULL DEFAULT 0,
            CHECK (
                (owner_principal_id IS NULL AND owner_token IS NULL)
                OR (owner_principal_id IS NOT NULL AND owner_token IS NOT NULL)
            )
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_writer_permit_state ON writer_permit(state)",
        "CREATE INDEX IF NOT EXISTS idx_writer_permit_project ON writer_permit(project_id, state)",
        "CREATE INDEX IF NOT EXISTS idx_writer_permit_group ON writer_permit(group_id)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
    }
    Ok(())
}

/// The durable session-launch saga.
///
/// A launch spans two resources that cannot share one transaction — a Git
/// worktree on the filesystem and a session row in SQLite. This table is
/// what makes the launch *recoverable*: it records that a request was
/// accepted, which checkout and session it produced, and how far it got.
///
/// `stage` is a closed enum. `needs_attention` is terminal until an
/// operator resolves it; a launch never silently re-enters a stage.
async fn migrate_v87(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS session_launch (
            launch_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            intent TEXT NOT NULL CHECK (intent IN ('new','fork')),
            placement TEXT NOT NULL,
            parent_session_id TEXT,
            idempotency_key TEXT NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 128),
            request_fingerprint TEXT NOT NULL CHECK (length(request_fingerprint) BETWEEN 1 AND 1024),
            stage TEXT NOT NULL CHECK (stage IN (
                'accepted','checkout_reserved','checkout_ready',
                'session_created','bound','completed','needs_attention'
            )),
            worktree_id TEXT,
            session_id TEXT,
            workspace_id TEXT,
            attention_code TEXT CHECK (attention_code IS NULL OR length(attention_code) <= 128),
            created_at_ms INTEGER NOT NULL DEFAULT 0,
            updated_at_ms INTEGER NOT NULL DEFAULT 0
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_session_launch_project ON session_launch(project_id, created_at_ms)",
        "CREATE INDEX IF NOT EXISTS idx_session_launch_stage ON session_launch(stage)",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_session_launch_idempotency ON session_launch(project_id, idempotency_key)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|error| StorageError::Migration(error.to_string()))?;
    }
    Ok(())
}

/// The daemon-owned, principal-scoped
/// extended-thinking selection.
///
/// This migration was **v84** on the provider-reasoning-control branch and is
/// **v88** in the merged tree. `main` had already published v84 (the additive
/// network-intent preference), v85 (the private index publication journal), v86
/// (the durable checkout writer permit) and v87, so the branch yields the lower
/// numbers to `main` — the same rule the ADR renumbering follows. No published
/// database changes meaning: v88 is additive and runs after every version `main`
/// can produce.
async fn migrate_v88(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    // The column needs its table. The schema constant's create-if-absent
    // statement is a no-op on a real database (the table was created by
    // `migrate_v58`) and creates the table on a database that never had
    // one, so the `ALTER TABLE` below always has a target.
    for statement in crate::approval::RUNTIME_PREFERENCE_SCHEMA_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    for statement in crate::approval::RUNTIME_PREFERENCE_REASONING_MIGRATION_STATEMENTS {
        add_column_ignore_duplicate(&mut *tx, (*statement).to_string()).await?;
    }
    Ok(())
}

/// ADR-0051 option B: the durable delegated-run transcript. Append-only and
/// ordinal-stable; the second table carries the per-run aggregate, so the
/// bound check and the ordinal assignment stay O(1) per append.
async fn migrate_v89(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_transcript (
            run_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            role TEXT NOT NULL CHECK (role IN ('orchestrator','internal')),
            kind TEXT NOT NULL CHECK (kind IN (
                'model_message','tool_call','tool_result','terminal_note'
            )),
            redacted_body TEXT NOT NULL,
            byte_len INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (run_id, ordinal),
            FOREIGN KEY (run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_run_transcript_run \
         ON agent_run_transcript(run_id, ordinal)",
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_transcript_state (
            run_id TEXT PRIMARY KEY,
            next_ordinal INTEGER NOT NULL,
            total_bytes INTEGER NOT NULL,
            truncated INTEGER NOT NULL,
            FOREIGN KEY (run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// The delegated run's append-only attempt record and its
/// continuation authorization, whose unique key is the exactly-once swap.
async fn migrate_v90(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_attempt (
            run_id TEXT NOT NULL,
            attempt_ordinal INTEGER NOT NULL,
            event TEXT NOT NULL CHECK (event IN ('attempt','outcome','attention')),
            attempt_kind TEXT NOT NULL CHECK (attempt_kind IN ('original','continuation')),
            continued_from_ordinal INTEGER,
            principal TEXT NOT NULL,
            principal_turn_id TEXT NOT NULL,
            authority_digest TEXT NOT NULL,
            transcript_digest TEXT,
            failure_class TEXT,
            ceiling_json TEXT,
            outcome TEXT,
            detail TEXT,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (run_id, attempt_ordinal, event),
            FOREIGN KEY (run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_agent_run_attempt_run \
         ON agent_run_attempt(run_id, attempt_ordinal)",
        r#"
        CREATE TABLE IF NOT EXISTS agent_run_continuation (
            run_id TEXT PRIMARY KEY,
            attempt_ordinal INTEGER NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('claimed','dispatched','needs_attention')),
            principal TEXT NOT NULL,
            principal_turn_id TEXT NOT NULL,
            authority_digest TEXT NOT NULL,
            transcript_digest TEXT,
            failure_class TEXT NOT NULL,
            detail TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY (run_id) REFERENCES agent_run(run_id) ON DELETE CASCADE
        )
        "#,
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Idempotent durable turn-admission receipts.
async fn migrate_v72(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS turn_admission_receipt (
            submission_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            principal_id TEXT NOT NULL,
            turn_id TEXT NOT NULL UNIQUE,
            request_sha256 TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('accepted', 'completed', 'failed', 'interrupted')),
            accepted_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_turn_admission_receipt_session \
         ON turn_admission_receipt(session_id, principal_id, accepted_at_ms)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

/// Hot-path lookup indexes: `job_attempt.run_id` backs the
/// `JobAttempt.run_id → RunStore` linkage query and `schedule_occurrence`
/// status scans filter by status. Additive `IF NOT EXISTS`, safe on
/// existing databases.
async fn migrate_v50(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        "CREATE INDEX IF NOT EXISTS idx_job_attempt_run_id ON job_attempt(run_id)",
        "CREATE INDEX IF NOT EXISTS idx_schedule_occurrence_status ON schedule_occurrence(status)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

async fn migrate_v47(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS edit_restore_operation (
            id TEXT PRIMARY KEY,
            checkpoint_id TEXT NOT NULL,
            workspace_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            turn_id TEXT,
            direction TEXT NOT NULL CHECK(direction IN ('undo','reapply')),
            result TEXT NOT NULL,
            conflict_paths TEXT NOT NULL DEFAULT '[]',
            applied_paths TEXT NOT NULL DEFAULT '[]',
            failed_paths TEXT NOT NULL DEFAULT '[]',
            error_message TEXT,
            created_at INTEGER NOT NULL,
            FOREIGN KEY (checkpoint_id) REFERENCES edit_checkpoint(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_edit_restore_operation_workspace ON edit_restore_operation(workspace_id)",
        "CREATE INDEX IF NOT EXISTS idx_edit_restore_operation_session ON edit_restore_operation(session_id, created_at DESC)",
        "CREATE INDEX IF NOT EXISTS idx_edit_restore_operation_checkpoint ON edit_restore_operation(checkpoint_id)",
        "CREATE INDEX IF NOT EXISTS idx_edit_restore_operation_created ON edit_restore_operation(created_at DESC)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Durable edit checkpoints for mutation attribution.
async fn migrate_v46(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS edit_checkpoint (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            turn_id TEXT,
            batch_seq INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            data TEXT NOT NULL,
            FOREIGN KEY (session_id) REFERENCES session(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_edit_checkpoint_workspace ON edit_checkpoint(workspace_id)",
        "CREATE INDEX IF NOT EXISTS idx_edit_checkpoint_session ON edit_checkpoint(session_id, created_at DESC)",
        "CREATE INDEX IF NOT EXISTS idx_edit_checkpoint_turn ON edit_checkpoint(turn_id)",
        "CREATE INDEX IF NOT EXISTS idx_edit_checkpoint_created ON edit_checkpoint(created_at DESC)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Session Projections Milestone 2: durable projection stream,
/// event, and checkpoint tables for scoped subscriptions and replay.
async fn migrate_v32(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in [
        r#"
        CREATE TABLE IF NOT EXISTS projection_stream (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL CHECK(kind IN ('session','project')),
            project_id TEXT NOT NULL,
            workspace_id TEXT,
            session_id TEXT,
            binding_revision INTEGER NOT NULL DEFAULT 1,
            projection_version INTEGER NOT NULL,
            next_seq INTEGER NOT NULL,
            retention_floor_seq INTEGER NOT NULL,
            high_water_seq INTEGER NOT NULL,
            latest_checkpoint_seq INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            lifecycle TEXT NOT NULL DEFAULT 'active' CHECK(lifecycle IN ('active','invalidated','rebound')),
            UNIQUE(kind, project_id, session_id, lifecycle)
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS projection_event (
            stream_id TEXT NOT NULL,
            event_seq INTEGER NOT NULL,
            projection_version INTEGER NOT NULL,
            timestamp_ms INTEGER NOT NULL,
            session_id TEXT,
            turn_id TEXT,
            event_kind TEXT NOT NULL,
            visibility_class TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            payload_bytes INTEGER NOT NULL,
            source_core_seq INTEGER,
            created_at INTEGER NOT NULL,
            PRIMARY KEY(stream_id, event_seq),
            FOREIGN KEY(stream_id) REFERENCES projection_stream(id) ON DELETE CASCADE
        )
        "#,
        r#"
        CREATE TABLE IF NOT EXISTS projection_checkpoint (
            stream_id TEXT NOT NULL,
            checkpoint_seq INTEGER NOT NULL,
            projection_version INTEGER NOT NULL,
            snapshot_json TEXT NOT NULL,
            snapshot_bytes INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY(stream_id, checkpoint_seq),
            FOREIGN KEY(stream_id) REFERENCES projection_stream(id) ON DELETE CASCADE
        )
        "#,
        "CREATE INDEX IF NOT EXISTS idx_projection_event_stream_seq ON projection_event(stream_id, event_seq)",
        "CREATE INDEX IF NOT EXISTS idx_projection_event_created ON projection_event(created_at)",
        "CREATE INDEX IF NOT EXISTS idx_projection_checkpoint_stream ON projection_checkpoint(stream_id, checkpoint_seq DESC)",
    ] {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|e| StorageError::Migration(e.to_string()))?;
    }
    Ok(())
}

/// Persist the principal's explicit network
/// intent. Missing values resolve to the legacy unrestricted behavior.
async fn migrate_v84(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    for statement in crate::approval::RUNTIME_PREFERENCE_NETWORK_INTENT_MIGRATION_STATEMENTS {
        add_column_ignore_duplicate(&mut *tx, (*statement).to_string()).await?;
    }
    Ok(())
}

/// The durable journal for private Git index publication.
///
/// Additive only — one table and one index. No existing table is altered and
/// no stored data is rewritten.
async fn migrate_v85(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), StorageError> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS git_index_publication (
            id TEXT PRIMARY KEY NOT NULL,
            workspace_root TEXT NOT NULL,
            gitdir_path TEXT NOT NULL,
            gitdir_dev TEXT NOT NULL,
            gitdir_ino TEXT NOT NULL,
            private_index_path TEXT NOT NULL,
            expected_index_fingerprint TEXT NOT NULL,
            published_index_fingerprint TEXT NOT NULL,
            staged_paths TEXT NOT NULL,
            state TEXT NOT NULL CHECK (
                state IN ('prepared', 'publishing', 'committed', 'aborted', 'ambiguous')
            ),
            detail TEXT,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL
        )
        "#,
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_git_index_publication_state \
         ON git_index_publication(state, created_at_ms)",
    )
    .execute(&mut **tx)
    .await
    .map_err(|e| StorageError::Migration(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod storage_catalog;

#[cfg(test)]
mod migration_upgrade_tests {
    use super::{migrate, migrate_and_record};
    use crate::storage::STORAGE_LAYOUT_VERSION;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sqlx::SqlitePool;
    use std::path::Path;

    async fn open_pool(path: &Path) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true),
            )
            .await
            .expect("open migration fixture database")
    }

    async fn open_pool_with_foreign_keys(path: &Path) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .expect("open foreign-key-enabled migration fixture database")
    }

    async fn apply_through_v95(pool: &SqlitePool) {
        sqlx::query(
            "CREATE TABLE migration_version (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(pool)
        .await
        .expect("create migration marker");
        for version in 1..=95 {
            migrate_and_record(pool, version)
                .await
                .unwrap_or_else(|error| panic!("apply migration v{}: {}", version, error));
        }
    }

    async fn apply_through_v102(pool: &SqlitePool) {
        sqlx::query(
            "CREATE TABLE migration_version (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(pool)
        .await
        .expect("create migration marker");
        for version in 1..=102 {
            migrate_and_record(pool, version)
                .await
                .unwrap_or_else(|error| panic!("apply migration v{version}: {error}"));
        }
    }

    #[tokio::test]
    async fn v103_defaults_an_existing_empty_session_to_explicit() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("v103-legacy-empty-session.db");
        let pool = open_pool(&path).await;
        apply_through_v102(&pool).await;

        sqlx::query(
            "INSERT INTO project (id, worktree, sandboxes, time_created, time_updated) \
             VALUES ('project-legacy', '/tmp/legacy', '[]', 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("insert legacy project");
        sqlx::query(
            "INSERT INTO session (id, project_id, slug, directory, title, version, time_created, time_updated) \
             VALUES ('session-legacy', 'project-legacy', 'untitled', '/tmp/legacy', 'Untitled', '1', 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("insert legacy empty session");

        migrate(&pool).await.expect("migrate to the latest schema");

        let origin: String =
            sqlx::query_scalar("SELECT origin FROM session WHERE id = 'session-legacy'")
                .fetch_one(&pool)
                .await
                .expect("read the defaulted origin");
        assert_eq!(
            origin, "explicit",
            "the migration default must be explicit, or every existing empty session vanishes"
        );

        let sessions = crate::session::SessionStore::new(pool.clone());
        let listed = sessions.list("project-legacy", 10).await.expect("list");
        assert_eq!(
            listed.len(),
            1,
            "an empty session written before the migration must still be listed"
        );
        assert_eq!(listed[0].origin, crate::session::SessionOrigin::Explicit);
    }

    async fn apply_through_v77(pool: &SqlitePool, with_origin: bool) {
        sqlx::query(
            "CREATE TABLE migration_version (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(pool)
        .await
        .expect("create migration marker");
        for version in 1..=72 {
            migrate_and_record(pool, version)
                .await
                .unwrap_or_else(|error| panic!("apply migration v{version}: {error}"));
        }
        let version: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(pool)
            .await
            .expect("read v72 marker");
        assert_eq!(version, 72, "fixture is an actual v72 schema");
        if with_origin {
            sqlx::query(
                "INSERT INTO origin_attribution \
                 (scope_kind, scope_id, origin_principal, origin_kind, auth_method, \
                  transport_class, policy, membership_revision, decision_id, correlation_id, \
                  time_created, attribution_json) \
                 VALUES ('session', 'legacy-session', 'principal-1', 'local', 'test', \
                         'local', 'allow', NULL, 'decision-1', 'correlation-1', 1, '{}')",
            )
            .execute(pool)
            .await
            .expect("seed pre-v78 origin row");
        }
        for version in 73..=77 {
            migrate_and_record(pool, version)
                .await
                .unwrap_or_else(|error| panic!("apply migration v{version}: {error}"));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn v72_to_latest_upgrade_survives_restart_and_rolls_back_failed_v78() {
        let directory = tempfile::tempdir().expect("migration fixture directory");
        let success_path = directory.path().join("v72-success.db");
        let pool = open_pool(&success_path).await;
        apply_through_v77(&pool, true).await;

        // Each migration is its own transaction. Closing at committed v77
        // simulates an interrupted startup immediately before the v78 rebuild.
        pool.close().await;
        let pool = open_pool(&success_path).await;
        let before_resume: i64 =
            sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
                .fetch_one(&pool)
                .await
                .expect("read interrupted marker");
        assert_eq!(before_resume, 77);
        migrate(&pool).await.expect("resume v77 database to latest");

        let upgraded: i64 =
            sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
                .fetch_one(&pool)
                .await
                .expect("read upgraded marker");
        assert_eq!(upgraded, STORAGE_LAYOUT_VERSION as i64);
        let preserved: (String, String) = sqlx::query_as(
            "SELECT scope_kind, scope_id FROM origin_attribution WHERE scope_id = 'legacy-session'",
        )
        .fetch_one(&pool)
        .await
        .expect("read preserved pre-v78 attribution");
        assert_eq!(
            preserved,
            ("session".to_string(), "legacy-session".to_string())
        );
        sqlx::query(
            "INSERT INTO origin_attribution \
             (scope_kind, scope_id, origin_principal, origin_kind, auth_method, \
              transport_class, policy, membership_revision, decision_id, correlation_id, \
              time_created, attribution_json) \
             VALUES ('continuation_grant', 'grant-1', 'principal-1', 'user', 'local', \
                     'local', 'allow', NULL, 'decision-2', 'correlation-2', 2, '{}')",
        )
        .execute(&pool)
        .await
        .expect("v78 scope check admits continuation-grant attribution");
        let count_before_rerun: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM origin_attribution")
            .fetch_one(&pool)
            .await
            .expect("count attribution rows");
        migrate(&pool).await.expect("second startup is idempotent");
        let count_after_rerun: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM origin_attribution")
            .fetch_one(&pool)
            .await
            .expect("recount attribution rows");
        assert_eq!(count_after_rerun, count_before_rerun);
        pool.close().await;

        let rollback_path = directory.path().join("v77-rollback.db");
        let pool = open_pool(&rollback_path).await;
        apply_through_v77(&pool, false).await;
        sqlx::query("DROP TABLE origin_attribution")
            .execute(&pool)
            .await
            .expect("prepare malformed legacy table");
        sqlx::query(
            "CREATE TABLE origin_attribution (scope_kind TEXT NOT NULL, scope_id TEXT NOT NULL, PRIMARY KEY(scope_kind, scope_id))",
        )
        .execute(&pool)
        .await
        .expect("create malformed source missing attribution_json");

        assert!(
            migrate(&pool).await.is_err(),
            "malformed v77 fails v78 closed"
        );
        let rolled_back_version: i64 =
            sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
                .fetch_one(&pool)
                .await
                .expect("read marker after failed migration");
        assert_eq!(rolled_back_version, 77, "v78 marker is in its transaction");
        let transient_table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'origin_attribution_new'",
        )
        .fetch_one(&pool)
        .await
        .expect("check rolled-back rebuild table");
        assert_eq!(transient_table, 0, "failed v78 leaves no partial rebuild");

        pool.close().await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn v98_populated_workstream_claim_gains_nullable_p002_fields() {
        let directory = tempfile::tempdir().expect("claim migration fixture directory");
        let path = directory.path().join("v98-populated.db");
        let pool = open_pool(&path).await;
        sqlx::query(
            "CREATE TABLE migration_version (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(&pool)
        .await
        .expect("create migration marker");
        for version in 1..=98 {
            migrate_and_record(&pool, version)
                .await
                .unwrap_or_else(|error| panic!("apply migration v{version}: {error}"));
        }
        sqlx::query(
            "INSERT INTO agent_run_group              (group_id, root_run_id, owner_run_id, join_policy, cancel_remaining, status,               created_at, idempotency_key, owner_kind)              VALUES ('group-a', 'run-a', 'run-a', 'all', 0, 'running', 1, 'legacy-group-key', 'run')",
        )
        .execute(&pool)
        .await
        .expect("seed the claim's group row");
        sqlx::query(
            "INSERT INTO workstream_claim              (claim_id, project_id, workspace_id, group_id, claim_kind, target, state,               owner_kind, owner_id, version, lease_generation, lease_expires_at, idempotency_key, created_at, updated_at)              VALUES ('legacy-claim', 'project-a', 'workspace-a', 'group-a', 'path',                      'src/legacy.rs', 'claimed', 'run', 'run-a', 1, 1, NULL, 'legacy-key', 10, 10)",
        )
        .execute(&pool)
        .await
        .expect("seed a populated v98 claim row");

        migrate(&pool)
            .await
            .expect("apply v99 to a populated claim store");
        let (target, version): (String, i64) = sqlx::query_as(
            "SELECT target, version FROM workstream_claim WHERE claim_id='legacy-claim'",
        )
        .fetch_one(&pool)
        .await
        .expect("read preserved claim");
        assert_eq!(target, "src/legacy.rs");
        assert_eq!(version, 1);
        let (note, instruction): (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT note, instruction_ref_json FROM workstream_claim WHERE claim_id='legacy-claim'",
        )
        .fetch_one(&pool)
        .await
        .expect("read additive claim fields");
        assert_eq!(note, None, "existing claim note defaults to null");
        assert_eq!(
            instruction, None,
            "existing instruction reference defaults to null"
        );
        let marker: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id=1")
            .fetch_one(&pool)
            .await
            .expect("read upgraded marker");
        assert_eq!(marker, STORAGE_LAYOUT_VERSION as i64);

        pool.close().await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn v94_database_gains_the_request_ledger_and_reapplies_idempotently() {
        let directory = tempfile::tempdir().expect("ledger migration fixture directory");
        let path = directory.path().join("v94.db");
        let pool = open_pool(&path).await;
        sqlx::query(
            "CREATE TABLE migration_version (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(&pool)
        .await
        .expect("create migration marker");
        for version in 1..=94 {
            migrate_and_record(&pool, version)
                .await
                .unwrap_or_else(|error| panic!("apply migration v{version}: {error}"));
        }
        let before: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'turn_request_ledger'",
        )
        .fetch_one(&pool)
        .await
        .expect("count pre-v95 ledger table");
        assert_eq!(before, 0, "a v94 store has no request ledger table");

        migrate(&pool).await.expect("apply v95");
        let after: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'turn_request_ledger'",
        )
        .fetch_one(&pool)
        .await
        .expect("count post-v95 ledger table");
        assert_eq!(after, 1, "v95 creates the ledger table");
        let index: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' \
             AND name = 'idx_turn_request_ledger_session_turn'",
        )
        .fetch_one(&pool)
        .await
        .expect("count post-v95 ledger index");
        assert_eq!(index, 1, "v95 creates the per-session read index");
        let corpus_bindings: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'plan_corpus_binding'",
        )
        .fetch_one(&pool)
        .await
        .expect("count v98 corpus binding table");
        assert_eq!(corpus_bindings, 1, "v98 creates the corpus binding table");
        let todo_plan_columns: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('todo') WHERE name IN ('plan_ref_json', 'plan_digest')",
        )
        .fetch_one(&pool)
        .await
        .expect("count v98 todo plan fields");
        assert_eq!(todo_plan_columns, 2, "v98 adds both optional plan fields");
        let version: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("read the upgraded marker");
        assert_eq!(version, STORAGE_LAYOUT_VERSION as i64);
        assert_eq!(
            version, STORAGE_LAYOUT_VERSION as i64,
            "the layout marker tracks the highest migration"
        );

        migrate(&pool).await.expect("second startup is idempotent");
        let reapplied: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'turn_request_ledger'",
        )
        .fetch_one(&pool)
        .await
        .expect("recount the ledger table");
        assert_eq!(reapplied, 1, "the re-run creates no second table");

        pool.close().await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn v95_workspace_rebuild_preserves_rows_foreign_keys_indexes_and_target_uniqueness() {
        use sqlx::Row;

        let directory = tempfile::tempdir().expect("workspace migration fixture directory");
        let path = directory.path().join("v95-populated.db");
        let pool = open_pool_with_foreign_keys(&path).await;
        apply_through_v95(&pool).await;
        for (id, root, name, archived) in [
            ("local-a", "/work/a", "A", None),
            ("local-b", "/work/b", "B", Some(123_i64)),
        ] {
            sqlx::query(
                "INSERT INTO workspace (id, canonical_root, display_name, time_created, time_last_opened, time_archived) VALUES (?, ?, ?, 10, 20, ?)",
            )
            .bind(id)
            .bind(root)
            .bind(name)
            .bind(archived)
            .execute(&pool)
            .await
            .expect("seed v95 workspace row");
        }
        sqlx::query(
            "CREATE TABLE workspace_v96_fk_probe (id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE)",
        )
        .execute(&pool)
        .await
        .expect("create populated foreign-key probe");
        sqlx::query(
            "INSERT INTO workspace_v96_fk_probe (id, workspace_id) VALUES ('probe-1', 'local-a')",
        )
        .execute(&pool)
        .await
        .expect("seed foreign-key probe row");

        let before: Vec<(String, String, String, i64, i64, Option<i64>)> = sqlx::query_as(
            "SELECT id, canonical_root, display_name, time_created, time_last_opened, time_archived FROM workspace ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .expect("capture populated v95 workspace rows");
        assert_eq!(before.len(), 2, "fixture is populated before migration");
        let foreign_keys_before: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(foreign_keys_before, 1);

        migrate(&pool)
            .await
            .expect("upgrade populated v95 database");

        let after: Vec<(String, String, String, i64, i64, Option<i64>)> = sqlx::query_as(
            "SELECT id, canonical_root, display_name, time_created, time_last_opened, time_archived FROM workspace ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .expect("read migrated workspace rows");
        assert_eq!(
            after, before,
            "ids, local roots, names and timestamps are preserved"
        );
        let marker: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(marker, STORAGE_LAYOUT_VERSION as i64);
        let probe: String = sqlx::query_scalar(
            "SELECT workspace_id FROM workspace_v96_fk_probe WHERE id = 'probe-1'",
        )
        .fetch_one(&pool)
        .await
        .expect("preserve referencing row");
        assert_eq!(probe, "local-a");
        let fk_rows = sqlx::query("PRAGMA foreign_key_list(workspace_v96_fk_probe)")
            .fetch_all(&pool)
            .await
            .expect("read preserved foreign key");
        assert_eq!(fk_rows.len(), 1);
        assert_eq!(fk_rows[0].get::<String, _>("table"), "workspace");
        assert!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&pool)
                .await
                .unwrap()
                .is_empty(),
            "the rebuilt database has no foreign-key violations"
        );
        let foreign_keys_after: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(foreign_keys_after, 1);

        let indexes: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'workspace' ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert!(indexes.iter().any(|name| name == "idx_workspace_archived"));
        assert!(indexes
            .iter()
            .any(|name| name == "idx_workspace_target_root_unique"));

        let duplicate_local = sqlx::query(
            "INSERT INTO workspace (id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened) VALUES ('local-duplicate', 'local', '', '/work/a', 'dup', 30, 30)",
        )
        .execute(&pool)
        .await;
        assert!(
            duplicate_local.is_err(),
            "local root uniqueness remains enforced"
        );
        sqlx::query(
            "INSERT INTO workspace (id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened) VALUES ('remote-a', 'ssh', 'host-a', '/srv/project', 'remote-a', 30, 30)",
        )
        .execute(&pool)
        .await
        .expect("first remote target inserts");
        let duplicate_remote = sqlx::query(
            "INSERT INTO workspace (id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened) VALUES ('remote-a-duplicate', 'ssh', 'host-a', '/srv/project', 'duplicate', 30, 30)",
        )
        .execute(&pool)
        .await;
        assert!(duplicate_remote.is_err(), "same host/root target is unique");
        sqlx::query(
            "INSERT INTO workspace (id, target_kind, host_ref, canonical_root, display_name, time_created, time_last_opened) VALUES ('remote-b', 'ssh', 'host-b', '/srv/project', 'remote-b', 30, 30)",
        )
        .execute(&pool)
        .await
        .expect("different hosts may use the same remote root");
        pool.close().await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn failed_v96_workspace_rebuild_rolls_back_and_restores_foreign_keys() {
        use sqlx::Row;

        let directory = tempfile::tempdir().expect("workspace rollback fixture directory");
        let path = directory.path().join("v95-rollback.db");
        let pool = open_pool_with_foreign_keys(&path).await;
        apply_through_v95(&pool).await;
        sqlx::query(
            "INSERT INTO workspace (id, canonical_root, display_name, time_created, time_last_opened) VALUES ('local-kept', '/work/kept', 'kept', 10, 20)",
        )
        .execute(&pool)
        .await
        .expect("seed v95 row");
        sqlx::query("CREATE TABLE workspace_v96 (collision INTEGER)")
            .execute(&pool)
            .await
            .expect("force the first v96 DDL statement to fail");

        assert!(migrate(&pool).await.is_err(), "v96 must fail closed");
        let marker: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(marker, 95, "failed migration leaves the v95 marker");
        let root: String =
            sqlx::query_scalar("SELECT canonical_root FROM workspace WHERE id = 'local-kept'")
                .fetch_one(&pool)
                .await
                .expect("original workspace row remains intact");
        assert_eq!(root, "/work/kept");
        let columns = sqlx::query("PRAGMA table_info(workspace)")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert!(columns
            .iter()
            .all(|row| row.get::<String, _>("name") != "target_kind"));
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(foreign_keys, 1, "foreign-key enforcement is restored");
        pool.close().await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn populated_v96_todos_receive_deterministic_identity_and_blocker_columns() {
        use sqlx::Row;

        let directory = tempfile::tempdir().expect("todo migration fixture directory");
        let path = directory.path().join("v96-todos.db");
        let pool = open_pool(&path).await;
        apply_through_v95(&pool).await;
        migrate_and_record(&pool, 96)
            .await
            .expect("apply remote-workspace v96 before todo migration");
        sqlx::query(
            "INSERT INTO project (id, worktree, time_created, time_updated, sandboxes)              VALUES ('legacy-project', '/legacy', 10, 10, '[]')",
        )
        .execute(&pool)
        .await
        .expect("seed legacy todo project");
        sqlx::query(
            "INSERT INTO session (id, project_id, slug, directory, title, version, time_created, time_updated)              VALUES ('legacy-session', 'legacy-project', 'legacy', '/legacy', 'legacy', '1', 10, 10)",
        )
        .execute(&pool)
        .await
        .expect("seed legacy todo session");
        for (content, position) in [("first legacy item", 0_i64), ("second legacy item", 1_i64)] {
            sqlx::query(
                "INSERT INTO todo (session_id, content, status, priority, position, time_created, time_updated) VALUES (?, ?, 'pending', 'medium', ?, 10, 20)",
            )
            .bind("legacy-session")
            .bind(content)
            .bind(position)
            .execute(&pool)
            .await
            .expect("seed pre-identity todo row");
        }

        migrate(&pool)
            .await
            .expect("upgrade populated v96 database");
        let rows = sqlx::query(
            "SELECT id, blocker, position FROM todo WHERE session_id = ? ORDER BY position",
        )
        .bind("legacy-session")
        .fetch_all(&pool)
        .await
        .expect("read backfilled todo rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get::<String, _>("id"), "legacy-0");
        assert_eq!(rows[0].get::<Option<String>, _>("blocker"), None);
        assert_eq!(rows[1].get::<String, _>("id"), "legacy-1");
        assert_eq!(rows[1].get::<Option<String>, _>("blocker"), None);

        let unique_index: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_todo_session_id'",
        )
        .fetch_optional(&pool)
        .await
        .expect("query todo identity index");
        assert_eq!(unique_index.as_deref(), Some("idx_todo_session_id"));
        let duplicate_identity = sqlx::query(
            "INSERT INTO todo (session_id, id, content, status, priority, position, time_created, time_updated) VALUES ('legacy-session', 'legacy-0', 'duplicate', 'pending', 'medium', 2, 30, 30)",
        )
        .execute(&pool)
        .await;
        assert!(
            duplicate_identity.is_err(),
            "the migrated identity index is unique"
        );

        migrate(&pool)
            .await
            .expect("a second migration pass is a no-op");
        let marker: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("read final schema marker");
        assert_eq!(marker, STORAGE_LAYOUT_VERSION as i64);
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM todo WHERE session_id = 'legacy-session'")
                .fetch_one(&pool)
                .await
                .expect("count migrated rows after second run");
        assert_eq!(count, 2);
        pool.close().await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn v100_snippet_store_migrates_and_reopens_with_all_fields() {
        use crate::storage::snippets::{SnippetStore, SnippetUpsert};

        let directory = tempfile::tempdir().expect("snippet migration fixture directory");
        let path = directory.path().join("v100-snippets.db");
        let pool = open_pool(&path).await;
        sqlx::query(
            "CREATE TABLE migration_version (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(&pool)
        .await
        .expect("create migration marker");
        for version in 1..=100 {
            migrate_and_record(&pool, version)
                .await
                .unwrap_or_else(|error| panic!("apply migration v{version}: {error}"));
        }
        let marker: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("read pre-snippet marker");
        assert_eq!(marker, 100);
        pool.close().await;

        let pool = open_pool(&path).await;
        migrate(&pool)
            .await
            .expect("upgrade the reopened v100 database");
        let snippet_tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('user_snippets', 'user_snippet_totals') ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .expect("list snippet tables after migration");
        assert_eq!(snippet_tables, ["user_snippets"]);
        let mut input = SnippetUpsert::new("compile", "echo <name=default>\n");
        input.id = Some("legacy-id-verbatim".to_string());
        input.tag = vec!["build".to_string(), "rust".to_string()];
        input.output = "output is data".to_string();
        input.folders = vec!["src".to_string()];
        input.favorite = true;
        let store = SnippetStore::new(pool.clone());
        let created = store
            .upsert(input, None)
            .await
            .expect("write migrated store");
        assert_eq!(created.id, "legacy-id-verbatim");
        assert_eq!(created.description, "compile");
        assert_eq!(created.command, "echo <name=default>\n");
        assert_eq!(created.tag, ["build", "rust"]);
        assert_eq!(created.output, "output is data");
        assert_eq!(created.folders, ["src"]);
        assert!(created.favorite);
        assert!(created.created_at > 0);
        assert_eq!(created.updated_at, created.created_at);
        assert_eq!(created.device_id, "");
        assert!(!created.deleted);
        assert_eq!(created.origin_library, "");
        assert_eq!(created.revision, 1);
        drop(store);
        pool.close().await;

        let pool = open_pool(&path).await;
        migrate(&pool)
            .await
            .expect("reopening a v101 store is idempotent");
        let reopened = SnippetStore::new(pool.clone())
            .list()
            .await
            .expect("read snippet after restart");
        assert_eq!(reopened, [created]);
        let marker: i64 = sqlx::query_scalar("SELECT version FROM migration_version WHERE id = 1")
            .fetch_one(&pool)
            .await
            .expect("read reopened marker");
        assert_eq!(marker, STORAGE_LAYOUT_VERSION as i64);
        pool.close().await;
    }
}
