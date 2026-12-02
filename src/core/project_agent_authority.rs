//! The catalog project's agent directory as a distinct document authority.
//!
//! The project root can be a different checkout from the one the session runs
//! in, so workspace containment cannot reach it. Its scope is therefore
//! narrower than the workspace scope: a flat agent filename under a named
//! root, taken from the project's durable primary-checkout binding.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use codegg_protocol::document::DocumentScope;

static PROJECT_AGENT_GATES: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();

/// Return the gate for one project's agent root, shared by every mutation of
/// that root and never by another project's.
pub(crate) fn write_gate(project_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    let gates = PROJECT_AGENT_GATES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut gates = gates
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(
        gates
            .entry(project_id.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
    )
}

/// Validate a document path against the project-agent rule, before the shared
/// filesystem checks run.
pub(crate) fn validate(relative_path: &str) -> Result<String, String> {
    DocumentScope::ProjectAgent
        .validate_project_agent_filename(relative_path)
        .map_err(str::to_string)
}

/// Canonical project agent root, or an error when it does not exist. Opening is
/// a read, so it must not materialize the directory, and a missing project
/// binding is a refusal rather than a fallback to the session's workspace.
pub(crate) async fn existing_root(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> Result<PathBuf, String> {
    let root = configured_root(pool, project_id).await?;
    refuse_symlink_components(&root)?;
    let canonical = tokio::fs::canonicalize(&root)
        .await
        .map_err(|_| "the project agent directory does not exist yet".to_string())?;
    refuse_symlink_components(&root)?;
    Ok(canonical)
}

/// Canonical project agent root, creating only its two fixed directory levels.
/// The catalog checkout must already exist.
pub(crate) async fn ensure_root(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> Result<PathBuf, String> {
    let checkout = primary_checkout(pool, project_id).await?;
    let state_root = checkout.join(".codegg");
    let root = state_root.join("agents");
    create_directory(&state_root).await?;
    create_directory(&root).await?;
    refuse_symlink_components(&root)?;
    let canonical = tokio::fs::canonicalize(&root)
        .await
        .map_err(|error| format!("project agent directory: {error}"))?;
    refuse_symlink_components(&root)?;
    Ok(canonical)
}

async fn configured_root(pool: &sqlx::SqlitePool, project_id: &str) -> Result<PathBuf, String> {
    Ok(primary_checkout(pool, project_id)
        .await?
        .join(".codegg")
        .join("agents"))
}

async fn primary_checkout(pool: &sqlx::SqlitePool, project_id: &str) -> Result<PathBuf, String> {
    let checkout =
        codegg_core::project_agent_root::resolve_project_primary_checkout(pool, project_id)
            .await?
            .ok_or_else(|| "this project has no primary checkout recorded".to_string())?;
    crate::tool::util::check_path_for_symlinks(&checkout)
        .map_err(|error| format!("project primary checkout: {error}"))?;
    let canonical = tokio::fs::canonicalize(&checkout)
        .await
        .map_err(|error| format!("project primary checkout: {error}"))?;
    let metadata = tokio::fs::metadata(&canonical)
        .await
        .map_err(|error| format!("project primary checkout: {error}"))?;
    if !metadata.is_dir() {
        return Err("the project's primary checkout is not a directory".to_string());
    }
    Ok(canonical)
}

async fn create_directory(path: &Path) -> Result<(), String> {
    match tokio::fs::create_dir(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("project agent directory: {error}")),
    }
    let metadata = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|error| format!("project agent directory: {error}"))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "project agent directory is a symlink: {}",
            path.display()
        ));
    }
    if !metadata.is_dir() {
        return Err(format!(
            "project agent directory is not a directory: {}",
            path.display()
        ));
    }
    Ok(())
}

fn refuse_symlink_components(path: &Path) -> Result<(), String> {
    crate::tool::util::check_path_for_symlinks(path)
        .map_err(|error| format!("project agent directory: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::WorkspaceId;
    use crate::project_storage::ProjectStorage;
    use crate::session::schema;
    use crate::workspace::{WorkspaceRecord, WorkspaceTarget};
    use chrono::Utc;
    use sqlx::{sqlite::SqlitePoolOptions, SqlitePool};
    use tempfile::tempdir;

    async fn pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        schema::migrate(&pool).await.unwrap();
        pool
    }

    async fn project_checkout() -> (SqlitePool, tempfile::TempDir, String) {
        let pool = pool().await;
        let checkout = tempdir().unwrap();
        let now = Utc::now();
        let workspace = WorkspaceRecord {
            id: WorkspaceId::new(),
            target: WorkspaceTarget::Local,
            canonical_root: checkout.path().to_path_buf(),
            display_name: "Project agent test".to_owned(),
            created_at: now,
            last_opened_at: now,
            archived_at: None,
        };
        let evidence = crate::repository_lineage::classify_remote_urls([
            "https://example.test/project-agent-authority",
        ]);
        let binding = ProjectStorage::new(pool.clone())
            .reconcile_workspace(&workspace, &evidence, "project-agent-authority-test")
            .await
            .unwrap()
            .binding;
        (pool, checkout, binding.project_id.as_str().to_owned())
    }

    #[test]
    fn project_agent_gates_are_shared_only_within_a_project() {
        let first = write_gate("project-a");
        let same = write_gate("project-a");
        let other = write_gate("project-b");
        assert!(Arc::ptr_eq(&first, &same));
        assert!(!Arc::ptr_eq(&first, &other));
    }

    #[test]
    fn project_agent_filename_uses_the_protocol_rule() {
        assert_eq!(validate("reviewer.toml").as_deref(), Ok("reviewer.toml"));
        assert!(validate("nested/reviewer.toml").is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn existing_root_refuses_a_missing_directory_and_ensure_creates_it() {
        let (pool, _checkout, project_id) = project_checkout().await;
        let missing = existing_root(&pool, &project_id).await.unwrap_err();
        assert!(missing.contains("does not exist yet"));
        let root = ensure_root(&pool, &project_id).await.unwrap();
        assert!(root.is_dir());
        assert_eq!(
            root.file_name().and_then(|name| name.to_str()),
            Some("agents")
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn project_agent_root_refuses_a_symlink() {
        let (pool, checkout, project_id) = project_checkout().await;
        let state_root = checkout.path().join(".codegg");
        std::fs::create_dir(&state_root).unwrap();
        let target = tempdir().unwrap();
        std::os::unix::fs::symlink(target.path(), state_root.join("agents")).unwrap();
        assert!(existing_root(&pool, &project_id).await.is_err());
        assert!(ensure_root(&pool, &project_id).await.is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn project_agent_file_round_trips_through_shared_checked_helpers() {
        let stand_in = tempdir().unwrap();
        let root = stand_in.path().join("agents");
        std::fs::create_dir(&root).unwrap();
        let filename = validate("reviewer.toml").unwrap();
        let initial = "name = \"reviewer\"\n";
        let created =
            crate::lsp::mutation::checked_workspace_file_create(&root, &filename, initial).await;
        let digest = match created {
            crate::lsp::mutation::CheckedFileCreate::Created { new_hash } => new_hash,
            other => panic!("expected Created, got {other:?}"),
        };
        match crate::lsp::mutation::checked_workspace_text_write(
            &root,
            &filename,
            &digest,
            "name = \"reviewer\"\ndescription = \"updated\"\n",
        )
        .await
        .unwrap()
        {
            crate::lsp::mutation::CheckedTextWrite::Written { .. } => {}
            other => panic!("expected Written, got {other:?}"),
        }
        assert!(std::fs::read_to_string(root.join(&filename))
            .unwrap()
            .contains("updated"));
        assert_eq!(
            crate::lsp::mutation::checked_workspace_file_delete(&root, &filename).await,
            crate::lsp::mutation::CheckedFileDelete::Deleted
        );
        assert!(!root.join(filename).exists());
    }
}
