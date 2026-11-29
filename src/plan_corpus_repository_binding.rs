//! Application ownership for one external planning corpus per project.
//!
//! The model-facing read tool receives only the resolved root. This module is
//! the sole owner of the durable binding row and deliberately exposes no
//! corpus write capability.

use std::path::{Component, Path, PathBuf};

use codegg_core::storage::DaemonPaths;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use thiserror::Error;

const OVERRIDE_ENV: &str = "CODEGG_PLANNING_CORPUS_ROOT";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanCorpusRepositoryBinding {
    pub project_identity: String,
    pub root: PathBuf,
    pub repository_identity: String,
}

#[derive(Debug, Error)]
pub enum PlanCorpusBindingError {
    #[error("missing or invalid project identity")]
    InvalidProjectIdentity,
    #[error("planning corpus base path must be absolute and normalized: {0}")]
    InvalidBasePath(PathBuf),
    #[error("planning corpus root overlaps the workspace: {0}")]
    WorkspaceOverlap(PathBuf),
    #[error("planning corpus identity is already bound to a different root")]
    BindingConflict,
    #[error("planning corpus binding storage failed: {0}")]
    Storage(String),
}

impl PlanCorpusRepositoryBinding {
    /// Resolve the per-project corpus root. CODEGG_PLANNING_CORPUS_ROOT is
    /// an optional external base-directory override; project-specific hashed
    /// children are always appended so projects cannot share a root.
    pub fn resolve(
        project_identity: &str,
        workspace_root: Option<&Path>,
    ) -> Result<Self, PlanCorpusBindingError> {
        let base = std::env::var_os(OVERRIDE_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| DaemonPaths::default_data_root().join("planning-corpora"));
        Self::resolve_with_base(project_identity, &base, workspace_root)
    }

    pub fn resolve_with_base(
        project_identity: &str,
        base: &Path,
        workspace_root: Option<&Path>,
    ) -> Result<Self, PlanCorpusBindingError> {
        if project_identity.trim().is_empty() || project_identity.len() > 512 {
            return Err(PlanCorpusBindingError::InvalidProjectIdentity);
        }
        let base = normalize_external_base(base)?;
        let key = project_key(project_identity);
        let root = base.join(&key);
        if let Some(workspace_root) = workspace_root {
            let workspace = workspace_root
                .canonicalize()
                .unwrap_or_else(|_| workspace_root.to_path_buf());
            if root.starts_with(&workspace) || workspace.starts_with(&root) {
                return Err(PlanCorpusBindingError::WorkspaceOverlap(root));
            }
        }
        Ok(Self {
            project_identity: project_identity.to_owned(),
            root,
            repository_identity: format!("planning-corpus:{key}"),
        })
    }

    /// Persist the stable project/root/repository tuple. The single upsert is
    /// atomic: an existing identity cannot be silently moved, and the UNIQUE
    /// root constraint prevents two projects from sharing one directory.
    pub async fn ensure_bound(&self, pool: &SqlitePool) -> Result<(), PlanCorpusBindingError> {
        let now = chrono::Utc::now().timestamp_millis();
        let root = self.root.to_string_lossy().into_owned();
        let result = sqlx::query(
            "INSERT INTO plan_corpus_binding (project_identity, corpus_root, repository_identity, head_commit, last_observed_digest, created_at, updated_at) VALUES (?, ?, ?, NULL, NULL, ?, ?) ON CONFLICT(project_identity) DO UPDATE SET updated_at = excluded.updated_at WHERE plan_corpus_binding.corpus_root = excluded.corpus_root AND plan_corpus_binding.repository_identity = excluded.repository_identity",
        )
        .bind(&self.project_identity)
        .bind(&root)
        .bind(&self.repository_identity)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
        if result.rows_affected() == 0 {
            return Err(PlanCorpusBindingError::BindingConflict);
        }
        Ok(())
    }
}

fn project_key(identity: &str) -> String {
    let digest = Sha256::digest(identity.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn normalize_external_base(base: &Path) -> Result<PathBuf, PlanCorpusBindingError> {
    if !base.is_absolute()
        || base
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err(PlanCorpusBindingError::InvalidBasePath(base.to_path_buf()));
    }

    let mut existing = base;
    let mut suffix = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(PlanCorpusBindingError::InvalidBasePath(base.to_path_buf()));
        };
        suffix.push(name.to_os_string());
        existing = existing
            .parent()
            .ok_or_else(|| PlanCorpusBindingError::InvalidBasePath(base.to_path_buf()))?;
    }
    let mut normalized = existing
        .canonicalize()
        .map_err(|_| PlanCorpusBindingError::InvalidBasePath(base.to_path_buf()))?;
    for component in suffix.iter().rev() {
        normalized.push(component);
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_roots_are_stable_and_isolated() {
        let base = tempfile::tempdir().expect("base");
        let a = PlanCorpusRepositoryBinding::resolve_with_base("project-a", base.path(), None)
            .expect("project a root");
        let again = PlanCorpusRepositoryBinding::resolve_with_base("project-a", base.path(), None)
            .expect("repeat root");
        let b = PlanCorpusRepositoryBinding::resolve_with_base("project-b", base.path(), None)
            .expect("project b root");

        assert_eq!(a.root, again.root);
        assert_eq!(a.repository_identity, again.repository_identity);
        assert_ne!(a.root, b.root);
        assert_ne!(a.repository_identity, b.repository_identity);
        assert!(a.root.is_absolute());
    }

    #[test]
    fn configured_external_base_is_honoured_and_workspace_overlap_refused() {
        let root = tempfile::tempdir().expect("configured root");
        let workspace = root.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let external = root.path().join("external-corpora");
        std::fs::create_dir_all(&external).expect("external base");
        let canonical_external = external.canonicalize().expect("canonical external base");
        let resolved = PlanCorpusRepositoryBinding::resolve_with_base(
            "project-a",
            &external,
            Some(&workspace),
        )
        .expect("external override");
        assert!(resolved.root.starts_with(&canonical_external));

        let inside_workspace = workspace.join("corpora");
        let rejected = PlanCorpusRepositoryBinding::resolve_with_base(
            "project-a",
            &inside_workspace,
            Some(&workspace),
        );
        assert!(matches!(
            rejected,
            Err(PlanCorpusBindingError::WorkspaceOverlap(_))
        ));
    }

    #[test]
    fn relative_or_parented_override_is_refused() {
        let relative = Path::new("relative-corpora");
        assert!(matches!(
            normalize_external_base(relative),
            Err(PlanCorpusBindingError::InvalidBasePath(_))
        ));
        let parented = Path::new("/tmp/corpora/../outside");
        assert!(matches!(
            normalize_external_base(parented),
            Err(PlanCorpusBindingError::InvalidBasePath(_))
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn binding_upsert_is_stable_and_project_isolated() {
        let base = tempfile::tempdir().expect("base");
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory database");
        sqlx::query(
            "CREATE TABLE plan_corpus_binding (project_identity TEXT PRIMARY KEY, corpus_root TEXT NOT NULL UNIQUE, repository_identity TEXT NOT NULL, head_commit TEXT, last_observed_digest TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL)",
        )
        .execute(&pool)
        .await
        .expect("binding table fixture");

        let a = PlanCorpusRepositoryBinding::resolve_with_base("project-a", base.path(), None)
            .expect("project a");
        let b = PlanCorpusRepositoryBinding::resolve_with_base("project-b", base.path(), None)
            .expect("project b");
        a.ensure_bound(&pool).await.expect("first binding");
        a.ensure_bound(&pool).await.expect("idempotent binding");
        b.ensure_bound(&pool).await.expect("isolated binding");

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM plan_corpus_binding")
            .fetch_one(&pool)
            .await
            .expect("binding count");
        assert_eq!(count, 2, "each project has one durable binding");

        let moved = PlanCorpusRepositoryBinding::resolve_with_base(
            "project-a",
            &base.path().join("different-base"),
            None,
        )
        .expect("moved candidate");
        assert!(matches!(
            moved.ensure_bound(&pool).await,
            Err(PlanCorpusBindingError::BindingConflict)
        ));
    }
}
