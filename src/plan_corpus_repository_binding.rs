//! Application ownership for one external planning corpus per project.
//!
//! The model-facing read tool receives only the resolved root. This module is
//! the sole owner of the durable binding row and deliberately exposes no
//! corpus write capability.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use codegg_core::storage::DaemonPaths;
use egggit::{process::GitExecutionPolicyOutcome, EgggitError};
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

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CorpusLifecycleError {
    #[error("staging unavailable; required Git capabilities: {capabilities:?}")]
    StagingUnavailable {
        capabilities: Vec<egggit::GitExecutionCapability>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorpusStatus {
    Available,
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorpusLifecycleStatus {
    Committed { head_commit: String },
    Dirty { reason: CorpusLifecycleError },
    Unavailable(String),
}

pub const CORPUS_REPOSITORY_UNAVAILABLE_REASON: &str =
    "The approved Git route pins `--work-tree`; `git init` rejects that combination, and CodeGG will not relax the pin, so the corpus repository must be created out of band.";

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

    /// Bind this project and report whether its corpus root is a repository.
    /// This only creates the directory layout; repository creation is out of band.
    pub async fn ensure_available(
        &self,
        pool: &SqlitePool,
    ) -> Result<CorpusStatus, PlanCorpusBindingError> {
        self.ensure_bound(pool).await?;
        self.repository_status().await
    }

    pub async fn repository_status(&self) -> Result<CorpusStatus, PlanCorpusBindingError> {
        check_repository(&self.root).await
    }

    /// Read one bounded, validated corpus section.
    pub fn read_section(
        &self,
        address: &codegg_core::plan_corpus::PlanAddress,
    ) -> Result<CorpusSection, CorpusReadError> {
        use std::io::Read as _;

        address.validate().map_err(|error| CorpusReadError {
            doc: address.doc.clone(),
            reason: error.to_string(),
        })?;
        let root = self.root.canonicalize().map_err(|error| CorpusReadError {
            doc: address.doc.clone(),
            reason: format!("corpus root unavailable: {error}"),
        })?;
        let mut path = root.clone();
        for component in Path::new(&address.doc).components() {
            let Component::Normal(component) = component else {
                return Err(CorpusReadError {
                    doc: address.doc.clone(),
                    reason: "document path is not normalized".into(),
                });
            };
            path.push(component);
            let metadata = std::fs::symlink_metadata(&path).map_err(|error| CorpusReadError {
                doc: address.doc.clone(),
                reason: format!("document unavailable: {error}"),
            })?;
            if metadata.file_type().is_symlink() {
                return Err(CorpusReadError {
                    doc: address.doc.clone(),
                    reason: "symlinks are not allowed in corpus document paths".into(),
                });
            }
        }
        let canonical = path.canonicalize().map_err(|error| CorpusReadError {
            doc: address.doc.clone(),
            reason: format!("document unavailable: {error}"),
        })?;
        if !canonical.starts_with(&root) {
            return Err(CorpusReadError {
                doc: address.doc.clone(),
                reason: "resolved document escapes the corpus root".into(),
            });
        }
        let metadata = std::fs::metadata(&canonical).map_err(|error| CorpusReadError {
            doc: address.doc.clone(),
            reason: format!("document unavailable: {error}"),
        })?;
        if !metadata.is_file() {
            return Err(CorpusReadError {
                doc: address.doc.clone(),
                reason: "document is not a regular file".into(),
            });
        }
        let mut file = std::fs::File::open(&canonical).map_err(|error| CorpusReadError {
            doc: address.doc.clone(),
            reason: format!("document unavailable: {error}"),
        })?;
        let mut bytes = Vec::with_capacity(
            metadata
                .len()
                .min(codegg_core::plan_corpus::MAX_CORPUS_DOC_BYTES as u64) as usize,
        );
        file.by_ref()
            .take((codegg_core::plan_corpus::MAX_CORPUS_DOC_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| CorpusReadError {
                doc: address.doc.clone(),
                reason: format!("document read failed: {error}"),
            })?;
        let document = String::from_utf8(bytes).map_err(|error| CorpusReadError {
            doc: address.doc.clone(),
            reason: format!("document is not UTF-8: {error}"),
        })?;
        let section =
            codegg_core::plan_corpus::resolve_section(&document, address).map_err(|error| {
                CorpusReadError {
                    doc: address.doc.clone(),
                    reason: error.to_string(),
                }
            })?;
        Ok(CorpusSection {
            address: address.clone(),
            section,
            absolute_path: canonical,
        })
    }

    pub async fn is_dirty(&self) -> Result<bool, CorpusReadError> {
        let argv = corpus_git_argv(&["status", "--porcelain", "--untracked-files=all"]);
        let output = run_corpus_git(&self.root, &argv)
            .await
            .map_err(|error| CorpusReadError {
                doc: String::new(),
                reason: error.to_string(),
            })?;
        let output = ensure_git_success(&argv, output).map_err(|reason| CorpusReadError {
            doc: String::new(),
            reason,
        })?;
        Ok(!output.stdout.is_empty())
    }

    /// Commit corpus changes once for a completed turn.
    pub async fn commit_if_dirty(
        &self,
        pool: &SqlitePool,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<CorpusLifecycleStatus>, PlanCorpusBindingError> {
        if let CorpusStatus::Unavailable(reason) = self.ensure_available(pool).await? {
            return Ok(Some(CorpusLifecycleStatus::Unavailable(reason)));
        }
        let status_argv = corpus_git_argv(&["status", "--porcelain", "--untracked-files=all"]);
        let status = run_corpus_git(&self.root, &status_argv)
            .await
            .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
        let status =
            ensure_git_success(&status_argv, status).map_err(PlanCorpusBindingError::Storage)?;
        if status.stdout.is_empty() {
            return Ok(None);
        }

        let stage_argv = corpus_git_argv(&["add", "--all"]);
        match run_corpus_git(&self.root, &stage_argv).await {
            Err(EgggitError::Policy(GitExecutionPolicyOutcome::BackendUnavailable {
                capabilities,
            })) => {
                return Ok(Some(CorpusLifecycleStatus::Dirty {
                    reason: CorpusLifecycleError::StagingUnavailable { capabilities },
                }));
            }
            Err(error) => return Err(PlanCorpusBindingError::Storage(error.to_string())),
            Ok(output) => {
                ensure_git_success(&stage_argv, output).map_err(PlanCorpusBindingError::Storage)?;
            }
        }

        let message = format!(
            "planning corpus session={} turn={}",
            commit_label(session_id),
            commit_label(turn_id)
        );
        let mut commit_argv = corpus_git_argv(&["commit", "--quiet", "-m"]);
        commit_argv.push(message);
        let commit = run_corpus_git(&self.root, &commit_argv)
            .await
            .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
        ensure_git_success(&commit_argv, commit).map_err(PlanCorpusBindingError::Storage)?;

        let head_argv = corpus_git_argv(&["rev-parse", "HEAD"]);
        let head = run_corpus_git(&self.root, &head_argv)
            .await
            .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
        let head = ensure_git_success(&head_argv, head).map_err(PlanCorpusBindingError::Storage)?;
        let head_commit = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        sqlx::query("UPDATE plan_corpus_binding SET head_commit = ?, updated_at = ? WHERE project_identity = ?")
            .bind(&head_commit)
            .bind(chrono::Utc::now().timestamp_millis())
            .bind(&self.project_identity)
            .execute(pool)
            .await
            .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
        Ok(Some(CorpusLifecycleStatus::Committed { head_commit }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusSection {
    pub address: codegg_core::plan_corpus::PlanAddress,
    pub section: codegg_core::plan_corpus::ResolvedSection,
    pub absolute_path: PathBuf,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("planning corpus section unavailable for {doc}: {reason}")]
pub struct CorpusReadError {
    pub doc: String,
    pub reason: String,
}

async fn check_repository(root: &Path) -> Result<CorpusStatus, PlanCorpusBindingError> {
    std::fs::create_dir_all(root)
        .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
    let canonical = root
        .canonicalize()
        .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
    if canonical != root {
        return Err(PlanCorpusBindingError::Storage(
            "managed corpus root resolves through a symlink".into(),
        ));
    }

    let top_argv = corpus_git_argv(&["rev-parse", "--show-toplevel"]);
    let output = run_corpus_git(root, &top_argv)
        .await
        .map_err(|error| PlanCorpusBindingError::Storage(error.to_string()))?;
    if !output.status.success() {
        return Ok(CorpusStatus::Unavailable(
            CORPUS_REPOSITORY_UNAVAILABLE_REASON.into(),
        ));
    }

    let top = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    if top.canonicalize().ok().as_deref() == Some(canonical.as_path()) {
        Ok(CorpusStatus::Available)
    } else {
        Ok(CorpusStatus::Unavailable(
            CORPUS_REPOSITORY_UNAVAILABLE_REASON.into(),
        ))
    }
}

fn corpus_git_argv(args: &[&str]) -> Vec<String> {
    std::iter::once("git")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect()
}

async fn run_corpus_git(
    cwd: &Path,
    argv: &[String],
) -> Result<egggit::process::GitCommandOutput, EgggitError> {
    if argv.first().map(String::as_str) != Some("git") {
        return Err(EgggitError::Policy(
            GitExecutionPolicyOutcome::InvalidRequest {
                reason: "expected complete corpus Git argv beginning with git".into(),
            },
        ));
    }
    egggit::process::run_with_timeout(&argv[1..], cwd, Duration::from_secs(30)).await
}

fn ensure_git_success(
    argv: &[String],
    output: egggit::process::GitCommandOutput,
) -> Result<egggit::process::GitCommandOutput, String> {
    if output.status.success() {
        return Ok(output);
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "Git planning corpus operation {:?} failed: {}",
        &argv[1..],
        detail.trim()
    ))
}

fn commit_label(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(100)
        .collect()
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
pub(crate) use crate::tool::bash::git_fixture;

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

    #[tokio::test(flavor = "current_thread")]
    async fn dirty_corpus_reports_staging_unavailable_without_failing_turn_or_spawning_add() {
        let base = tempfile::tempdir().expect("corpus base");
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
        let binding =
            PlanCorpusRepositoryBinding::resolve_with_base("project-lifecycle", base.path(), None)
                .expect("project binding");

        std::fs::create_dir_all(&binding.root).expect("corpus root");
        git_fixture::init_repo_with_marker(
            &binding.root,
            "fixture
",
        );
        assert_eq!(
            binding
                .ensure_available(&pool)
                .await
                .expect("existing repository"),
            CorpusStatus::Available
        );
        assert!(binding
            .commit_if_dirty(&pool, "session-clean", "turn-clean")
            .await
            .expect("clean turn is not an error")
            .is_none());

        let plan = binding.root.join("plan.md");
        let original = "# Plan\nchanged intent\n";
        std::fs::write(&plan, original).expect("write corpus document");
        let add_argv = corpus_git_argv(&["add", "--all"]);
        assert_eq!(
            egggit::process::classify_git_request(&add_argv),
            GitExecutionPolicyOutcome::RequiresContainedExecution {
                capabilities: vec![egggit::GitExecutionCapability::CleanSmudgeFilter],
            }
        );
        assert!(matches!(
            run_corpus_git(&binding.root, &add_argv).await,
            Err(EgggitError::Policy(
                GitExecutionPolicyOutcome::BackendUnavailable { capabilities }
            )) if capabilities == vec![egggit::GitExecutionCapability::CleanSmudgeFilter]
        ));

        let outcome = binding
            .commit_if_dirty(&pool, "session-17", "turn-42")
            .await
            .expect("staging refusal is a dirty degradation, not a turn failure");
        assert_eq!(
            outcome,
            Some(CorpusLifecycleStatus::Dirty {
                reason: CorpusLifecycleError::StagingUnavailable {
                    capabilities: vec![egggit::GitExecutionCapability::CleanSmudgeFilter],
                },
            })
        );
        assert_eq!(
            std::fs::read_to_string(&plan).expect("corpus content remains"),
            original
        );
        assert!(binding
            .is_dirty()
            .await
            .expect("working tree remains dirty"));
    }

    #[test]
    fn corpus_process_argvs_are_exact_and_have_no_config_or_repository_overrides() {
        let mut commit_argv = corpus_git_argv(&["commit", "--quiet", "-m"]);
        commit_argv.push("planning corpus session=s turn=t".into());
        let argvs = vec![
            corpus_git_argv(&["rev-parse", "--show-toplevel"]),
            corpus_git_argv(&["status", "--porcelain", "--untracked-files=all"]),
            corpus_git_argv(&["add", "--all"]),
            commit_argv,
            corpus_git_argv(&["rev-parse", "HEAD"]),
        ];
        let expected = vec![
            vec!["git", "rev-parse", "--show-toplevel"],
            vec!["git", "status", "--porcelain", "--untracked-files=all"],
            vec!["git", "add", "--all"],
            vec![
                "git",
                "commit",
                "--quiet",
                "-m",
                "planning corpus session=s turn=t",
            ],
            vec!["git", "rev-parse", "HEAD"],
        ];
        assert_eq!(
            argvs,
            expected
                .into_iter()
                .map(|argv| argv.into_iter().map(str::to_owned).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
        for argv in argvs {
            assert_eq!(argv.first().map(String::as_str), Some("git"));
            assert!(
                argv.iter().all(|argument| {
                    argument != "-c"
                        && !argument.starts_with("-c")
                        && argument != "-C"
                        && !argument.starts_with("-C")
                }),
                "unexpected Git configuration or repository selector in {argv:?}"
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn absent_and_non_repository_roots_are_typed_unavailable() {
        let base = tempfile::tempdir().expect("corpus base");
        let base_path = base.path().canonicalize().expect("canonical corpus base");
        let absent = base_path.join("absent-root");
        let existing = base_path.join("existing-non-repository");
        std::fs::create_dir_all(&existing).expect("existing non-repository root");

        for root in [absent, existing] {
            let status = check_repository(&root).await.expect("check root");
            assert_eq!(
                status,
                CorpusStatus::Unavailable(CORPUS_REPOSITORY_UNAVAILABLE_REASON.into())
            );
            assert!(root.is_dir(), "directory layout may be created");
            assert!(!root.join(".git").exists(), "no repository is initialized");
        }
    }

    #[test]
    fn unavailable_reason_retains_the_approved_git_route_explanation() {
        assert_eq!(
            CORPUS_REPOSITORY_UNAVAILABLE_REASON,
            "The approved Git route pins `--work-tree`; `git init` rejects that combination, and CodeGG will not relax the pin, so the corpus repository must be created out of band."
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn turn_end_without_a_repository_returns_typed_unavailable() {
        let base = tempfile::tempdir().expect("corpus base");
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
        let binding = PlanCorpusRepositoryBinding::resolve_with_base(
            "project-without-corpus-repo",
            base.path(),
            None,
        )
        .expect("project binding");

        let outcome = binding
            .commit_if_dirty(&pool, "session-1", "turn-1")
            .await
            .expect("repository unavailability does not fail turn-end processing");
        assert_eq!(
            outcome,
            Some(CorpusLifecycleStatus::Unavailable(
                CORPUS_REPOSITORY_UNAVAILABLE_REASON.into()
            ))
        );
        assert!(!binding.root.join(".git").exists());
    }
}
