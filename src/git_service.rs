//! Typed Git execution; reads use `egggit`, with subprocess fallback for mutations.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use codegg_git::{render_argv, GitOperation};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use crate::git_consistency::{
    admit_generation_bound, live_read_capability, GitConsistencyRefusal, GitReadConsistency,
    GitReadFact,
};
use crate::git_mutations::GitEnvPolicy;
use crate::git_network_policy::redact_url_credentials_in_text;
#[cfg(all(feature = "linux-git-test-support", target_os = "linux"))]
use crate::managed_process::{
    EnvironmentPolicy, ManagedProcessError, ManagedProcessRequest, ManagedProcessResult,
    ManagedProcessService, ProcessProvenance, SandboxExecutionOutcome, SandboxRequest,
};
#[cfg(all(feature = "linux-git-test-support", target_os = "linux"))]
use crate::security::sandbox::{SandboxConfig, SandboxMode};

#[cfg(test)]
fn git_test_policy_diagnostic(root: &Path) -> String {
    let git_dir = root.join(".git");
    let object_dir = git_dir.join("objects");
    let object_entries = std::fs::read_dir(&object_dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|error| vec![format!("<read error: {error}>")]);
    let disk_probe = std::process::Command::new("df")
        .args(["-h"])
        .arg(root)
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_else(|error| format!("<spawn error: {error}>"));
    format!(
        "root={}; .git={:?}; objects={:?}; alternates={:?}; entries={object_entries:?}; disk={disk_probe}",
        root.display(),
        std::fs::symlink_metadata(&git_dir),
        std::fs::symlink_metadata(&object_dir),
        std::fs::symlink_metadata(object_dir.join("info/alternates")),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitExecutionResult {
    pub operation: String,
    pub payload: Option<GitPayload>,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub repository_root: String,
    pub success: bool,
    pub projection_hints: ProjectionHints,
    /// Consistency class under which the read was obtained.
    pub consistency: GitReadConsistency,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GitPayload {
    Status(RepoStatusPayload),
    DiffSummary(DiffSummaryPayload),
    DiffText(String),
    DiffResult(DiffResultPayload),
    Show(ShowPayload),
    ChangedFiles(Vec<ChangedFilePayload>),
    Log(Vec<CommitInfoPayload>),
    Branches(Vec<BranchPayload>),
    Tags(Vec<String>),
    Remotes(Vec<RemotePayload>),
    Worktrees(Vec<WorktreePayload>),
    Stashes(Vec<StashPayload>),
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoStatusPayload {
    pub branch: String,
    pub is_dirty: bool,
    pub commit_hash: Option<String>,
    pub stash_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffSummaryPayload {
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
    pub files: Vec<ChangedFilePayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangedFilePayload {
    pub path: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffResultPayload {
    pub files: Vec<DiffFilePayload>,
    pub total_insertions: usize,
    pub total_deletions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffFilePayload {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: String,
    pub is_binary: bool,
    pub additions: usize,
    pub deletions: usize,
    pub hunks: Vec<DiffHunkPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffHunkPayload {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShowPayload {
    /// Commit hash.
    pub hash: String,
    pub author: String,
    pub date: String,
    /// Commit message.
    pub message: String,
    pub files: Vec<ChangedFilePayload>,
    pub patch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitInfoPayload {
    /// Commit hash.
    pub hash: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchPayload {
    /// Branch name.
    pub name: String,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemotePayload {
    pub name: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreePayload {
    pub path: String,
    /// Branch name.
    pub branch: String,
    pub is_current: bool,
    pub is_detached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StashPayload {
    pub ref_name: String,
    pub branch: Option<String>,
    /// Commit message.
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectionHints {
    pub projector: Option<String>,
    pub truncatable: bool,
    pub estimated_size: usize,
}

#[derive(Clone)]
pub struct GitExecutionService {
    timeout: Duration,
}

impl GitExecutionService {
    pub fn new() -> Self {
        Self {
            timeout: Duration::from_secs(30),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Execute a typed operation with structured read results when available.
    pub async fn execute(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        if !repository_root.exists() {
            return Err(GitServiceError::Repository(format!(
                "repository root does not exist: {}",
                repository_root.display()
            )));
        }

        match egggit::classify_git_request(&render_argv(operation)) {
            egggit::GitExecutionPolicyOutcome::AllowedTrustedNonExecutable => {}
            egggit::GitExecutionPolicyOutcome::RequiresContainedExecution { capabilities } => {
                return Err(GitServiceError::Policy(
                    egggit::GitExecutionPolicyOutcome::BackendUnavailable { capabilities },
                ));
            }
            outcome => return Err(GitServiceError::Policy(outcome)),
        }

        match operation {
            GitOperation::Status { short } => self.execute_status(*short, repository_root).await,
            GitOperation::Diff { .. } => self.execute_diff(operation, repository_root).await,
            GitOperation::DiffStaged { .. } => self.execute_diff(operation, repository_root).await,
            GitOperation::Log { .. } => self.execute_log(operation, repository_root).await,
            GitOperation::Blame { path } => {
                self.execute_blame(path.as_str(), repository_root).await
            }
            GitOperation::ChangedFiles { .. } => {
                self.execute_changed_files(operation, repository_root).await
            }
            GitOperation::BranchList { .. } => {
                self.execute_branches(operation, repository_root).await
            }
            GitOperation::TagList => self.execute_tags(repository_root).await,
            GitOperation::RemoteList | GitOperation::RemoteGetUrl { .. } => {
                self.execute_remotes(operation, repository_root).await
            }
            GitOperation::WorktreeList => self.execute_worktrees(repository_root).await,
            GitOperation::StashList => self.execute_stash_list(repository_root).await,
            GitOperation::Show { rev } => self.execute_show(rev.as_str(), repository_root).await,
            _ => self.execute_raw(operation, repository_root).await,
        }
    }

    /// Test-only live-ODB pilot; missing process/IPC or offline-network enforcement fails closed.
    /// It reports `LiveMutable` because external writers may mutate the original object database.
    #[cfg(all(feature = "linux-git-test-support", target_os = "linux"))]
    pub async fn execute_contained_live_read_test_only(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
        git_binary: &Path,
        provenance_label: &str,
        measure_child_resources: bool,
    ) -> Result<GitReadFact<ManagedProcessResult>, GitServiceError> {
        if !matches!(
            operation,
            GitOperation::Status { .. }
                | GitOperation::Diff { .. }
                | GitOperation::DiffStaged { .. }
                | GitOperation::Log { .. }
                | GitOperation::Show { .. }
                | GitOperation::ChangedFiles { .. }
                | GitOperation::BranchList { .. }
                | GitOperation::WorktreeList
        ) {
            return Err(GitServiceError::Policy(
                egggit::GitExecutionPolicyOutcome::InvalidRequest {
                    reason: "operation is outside the test-only contained-read allowlist".into(),
                },
            ));
        }

        let root = repository_root
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        let gitdir = root
            .join(".git")
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        let object_dir = gitdir
            .join("objects")
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        if !gitdir.starts_with(&root)
            || !object_dir.starts_with(&gitdir)
            || !gitdir.is_dir()
            || !object_dir.is_dir()
        {
            return Err(GitServiceError::Repository(
                "test-only live Git view requires an ordinary in-root gitdir and object directory"
                    .into(),
            ));
        }
        if std::fs::symlink_metadata(object_dir.join("info/alternates")).is_ok() {
            return Err(GitServiceError::Repository(
                "test-only live Git view refuses repositories with alternates".into(),
            ));
        }

        let git_binary = git_binary
            .canonicalize()
            .map_err(|error| GitServiceError::Execution(error.to_string()))?;
        let argv = render_argv(operation);
        let (target, args) = if measure_child_resources {
            let time = Path::new("/usr/bin/time")
                .canonicalize()
                .map_err(|error| GitServiceError::Execution(error.to_string()))?;
            let mut args = vec![
                "-f".to_owned(),
                "CODEGG_TIME\\t%U\\t%S\\t%M".to_owned(),
                "--".to_owned(),
                git_binary.display().to_string(),
            ];
            args.extend(argv.iter().skip(1).cloned());
            (time, args)
        } else {
            (git_binary, argv.iter().skip(1).cloned().collect::<Vec<_>>())
        };
        let spec = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_linux_offline_network(true)
            .launch_spec(&target, &args, Some(&root))
            .map_err(|error| GitServiceError::Execution(error.to_string()))?;
        if !spec.linux_process_isolation
            || !spec.linux_offline_network
            || !spec.protected_readonly_paths.contains(&gitdir)
            || !spec
                .protected_readonly_paths
                .iter()
                .any(|protected| object_dir.starts_with(protected))
            || !spec
                .path_identities
                .iter()
                .any(|identity| identity.path == gitdir)
        {
            return Err(GitServiceError::Execution(
                "test-only live Git launch lacks protected metadata, identity, M004, or M005"
                    .into(),
            ));
        }

        let command = std::iter::once(spec.target.as_os_str().to_owned())
            .chain(spec.args.iter().map(std::ffi::OsString::from))
            .collect();
        let mut request = ManagedProcessRequest::new(
            command,
            root.clone(),
            ProcessProvenance::new("linux-trusted-git-c002-test-only", provenance_label),
        );
        request.timeout = Some(self.timeout);
        request.environment_policy = EnvironmentPolicy::sanitized()
            .with_var("GIT_CONFIG_NOSYSTEM", "1")
            .with_var("GIT_CONFIG_GLOBAL", "/dev/null")
            .with_var("GIT_TERMINAL_PROMPT", "0")
            .with_var("HOME", "/tmp/codegg-empty-home")
            .with_var("LC_ALL", "C");
        request.sandbox = SandboxRequest::Required(spec);
        let result = ManagedProcessService::run(request)
            .await
            .map_err(|error: ManagedProcessError| GitServiceError::Execution(error.to_string()))?;
        if !matches!(result.sandbox, SandboxExecutionOutcome::Enforced { .. }) {
            return Err(GitServiceError::Execution(
                "test-only live Git launch returned without obtained enforcement".into(),
            ));
        }
        // The original object database may change concurrently, so report `LiveMutable`.
        Ok(GitReadFact::new(result, GitReadConsistency::LiveMutable))
    }

    /// Test-only private-index `git add` through the managed-process owner.
    #[cfg(all(feature = "linux-git-test-support", target_os = "linux"))]
    pub async fn execute_private_git_add_staging_test_only(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
        operation_scratch: &Path,
        private_gitdir: &Path,
        git_binary: &Path,
        provenance_label: &str,
    ) -> Result<ManagedProcessResult, GitServiceError> {
        let GitOperation::Add { paths } = operation else {
            return Err(GitServiceError::Policy(
                egggit::GitExecutionPolicyOutcome::InvalidRequest {
                    reason: "C004 test-only staging accepts only typed Git Add operations".into(),
                },
            ));
        };
        if paths.is_empty()
            || paths.iter().any(|path| {
                let path = Path::new(path.as_str());
                path.is_absolute()
                    || path.components().any(|component| {
                        matches!(
                            component,
                            std::path::Component::ParentDir | std::path::Component::Prefix(_)
                        )
                    })
            })
        {
            return Err(GitServiceError::Policy(
                egggit::GitExecutionPolicyOutcome::InvalidRequest {
                    reason: "C004 staging requires non-empty workspace-relative paths".into(),
                },
            ));
        }

        let root = repository_root
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        let scratch = operation_scratch
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        let private_gitdir = private_gitdir
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        let source_gitdir = root
            .join(".git")
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        let source_odb = source_gitdir
            .join("objects")
            .canonicalize()
            .map_err(|error| GitServiceError::Repository(error.to_string()))?;
        if !private_gitdir.starts_with(&scratch)
            || !private_gitdir.is_dir()
            || !source_gitdir.starts_with(&root)
            || !source_odb.starts_with(&source_gitdir)
            || !source_odb.is_dir()
        {
            return Err(GitServiceError::Repository(
                "C004 staging requires private scratch metadata and an ordinary in-root source ODB"
                    .into(),
            ));
        }

        let git_binary = git_binary
            .canonicalize()
            .map_err(|error| GitServiceError::Execution(error.to_string()))?;
        let mut args = vec![
            format!("--git-dir={}", private_gitdir.display()),
            format!("--work-tree={}", root.display()),
            "-c".into(),
            "core.hooksPath=/dev/null".into(),
            "-c".into(),
            "core.fsmonitor=false".into(),
            "add".into(),
            "--".into(),
        ];
        args.extend(paths.iter().map(|path| path.as_str().to_owned()));
        let spec = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![
                root.to_string_lossy().into_owned(),
                scratch.to_string_lossy().into_owned(),
            ])
            .with_linux_offline_network(true)
            .launch_spec(&git_binary, &args, Some(&root))
            .map_err(|error| GitServiceError::Execution(error.to_string()))?;
        if !spec.linux_process_isolation
            || !spec.linux_offline_network
            || !spec.protected_readonly_paths.contains(&source_gitdir)
            || !spec
                .protected_readonly_paths
                .iter()
                .any(|protected| source_odb.starts_with(protected))
            || !spec
                .path_identities
                .iter()
                .any(|identity| identity.path == source_gitdir)
        {
            return Err(GitServiceError::Execution(
                "C004 staging lacks protected source metadata, captured identity, M004, or M005"
                    .into(),
            ));
        }

        let command = std::iter::once(spec.target.as_os_str().to_owned())
            .chain(spec.args.iter().map(std::ffi::OsString::from))
            .collect();
        let mut request = ManagedProcessRequest::new(
            command,
            root,
            ProcessProvenance::new("linux-trusted-git-c004-test-only", provenance_label),
        );
        request.timeout = Some(self.timeout);
        request.environment_policy = EnvironmentPolicy::sanitized()
            .with_var("GIT_CONFIG_NOSYSTEM", "1")
            .with_var("GIT_CONFIG_GLOBAL", "/dev/null")
            .with_var("GIT_TERMINAL_PROMPT", "0")
            .with_var("HOME", "/tmp/codegg-empty-home")
            .with_var("LC_ALL", "C");
        request.sandbox = SandboxRequest::Required(spec);
        let result = ManagedProcessService::run(request)
            .await
            .map_err(|error: ManagedProcessError| GitServiceError::Execution(error.to_string()))?;
        if !matches!(result.sandbox, SandboxExecutionOutcome::Enforced { .. }) {
            return Err(GitServiceError::Execution(
                "C004 staging returned without obtained M004/M005 enforcement".into(),
            ));
        }
        Ok(result)
    }

    async fn execute_status(
        &self,
        short: bool,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(&GitOperation::Status { short });
        let op_label = "status".to_string();

        // Bound the whole multi-command read by the service timeout; egggit also bounds each child.
        let structured =
            tokio::time::timeout(self.timeout, egggit::status::repo_status(repository_root)).await;
        // Structured and raw reads use separate object views; the result takes the weaker class.
        let (repo_status, structured_class) = match structured {
            Ok(Ok(fact)) => {
                let status = fact.value();
                (
                    Some(RepoStatusPayload {
                        branch: status.branch.clone(),
                        is_dirty: status.is_dirty,
                        commit_hash: status.commit_hash.clone(),
                        stash_count: status.stash_count,
                    }),
                    Some(fact.class()),
                )
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, "failed to parse structured git status");
                (None, None)
            }
            Err(_) => {
                tracing::warn!(
                    timeout_s = self.timeout.as_secs(),
                    "structured git status exceeded the service timeout"
                );
                (None, None)
            }
        };

        let (raw, raw_class) = self.run_git_raw(&argv, repository_root).await?;
        let consistency = match structured_class {
            Some(class) => class.weaker(raw_class),
            None => raw_class,
        };
        let payload = repo_status
            .map(GitPayload::Status)
            .unwrap_or(GitPayload::None);

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(payload),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-status".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_diff(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(operation);
        let op_label = operation.subcommand_name().to_string();

        let (base_ref, is_stat, is_name_only) = match operation {
            GitOperation::Diff {
                base_ref,
                stat,
                name_only,
                ..
            } => (base_ref.as_ref().map(|r| r.as_str()), *stat, *name_only),
            GitOperation::DiffStaged {
                stat, name_only, ..
            } => (None, *stat, *name_only),
            _ => (None, false, false),
        };

        let (diff_summary, structured_class) = if !is_stat && !is_name_only {
            match tokio::time::timeout(
                self.timeout,
                egggit::diff::diff_summary(repository_root, base_ref),
            )
            .await
            {
                Ok(Ok(fact)) => {
                    let summary = fact.value();
                    (
                        Some(DiffSummaryPayload {
                            files_changed: summary.files_changed,
                            insertions: summary.insertions,
                            deletions: summary.deletions,
                            files: summary
                                .files
                                .iter()
                                .map(|f| ChangedFilePayload {
                                    path: f.path.clone(),
                                    kind: f.kind.as_str().to_string(),
                                })
                                .collect(),
                        }),
                        Some(fact.class()),
                    )
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "failed to parse structured git diff summary");
                    (None, None)
                }
                Err(_) => {
                    tracing::warn!(
                        timeout_s = self.timeout.as_secs(),
                        "structured git diff summary exceeded the service timeout"
                    );
                    (None, None)
                }
            }
        } else {
            (None, None)
        };

        let (raw, raw_class) = self.run_git_raw(&argv, repository_root).await?;
        // The composite diff takes the weaker class of its separate structured and raw reads.
        let composite_class = match structured_class {
            Some(class) => class.weaker(raw_class),
            None => raw_class,
        };

        let payload = if !is_stat && !is_name_only {
            if let Some(summary) = diff_summary {
                if raw.stdout.contains("diff --git ") {
                    match parse_diff_output(&raw.stdout) {
                        Ok(diff_result) => Some(GitPayload::DiffResult(diff_result)),
                        Err(_) => Some(GitPayload::DiffSummary(summary)),
                    }
                } else {
                    Some(GitPayload::DiffSummary(summary))
                }
            } else {
                Some(GitPayload::DiffText(raw.stdout.clone()))
            }
        } else {
            Some(GitPayload::DiffText(raw.stdout.clone()))
        };

        // A diff requires one generation; missing generation or unqualified live reads are refused.
        let admitted = admit_generation_bound(
            GitReadFact::new(payload, composite_class),
            live_read_capability(),
        )?;
        let consistency = admitted.class();
        let payload = admitted.into_value();

        Ok(GitExecutionResult {
            operation: op_label,
            payload,
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-diff".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_show(
        &self,
        rev: &str,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(&GitOperation::Show {
            rev: codegg_git::ref_name::RevisionExpr::new(rev)
                .map_err(|e| GitServiceError::Repository(e.to_string()))?,
        });
        let op_label = "show".to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        let payload = if raw.exit_code == 0 {
            Some(GitPayload::Show(parse_show_output(rev, &raw.stdout)))
        } else {
            None
        };

        Ok(GitExecutionResult {
            operation: op_label,
            payload,
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-diff".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_log(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(operation);
        let op_label = "log".to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        // Parse log output into structured entries
        let commits = parse_log_output(&raw.stdout);

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(GitPayload::Log(commits)),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-log".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_blame(
        &self,
        path: &str,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(&GitOperation::Blame {
            path: codegg_git::path::RepoPath::new(
                &codegg_git::path::RepoRoot::new(repository_root.to_str().unwrap_or("."))
                    .map_err(|e| GitServiceError::Repository(e.to_string()))?,
                path,
            )
            .map_err(|e| GitServiceError::Repository(e.to_string()))?,
        });
        let op_label = "blame".to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        Ok(GitExecutionResult {
            operation: op_label,
            payload: None,
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: None,
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_changed_files(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(operation);
        let op_label = "changed-files".to_string();

        let (changed, structured_class) =
            match egggit::diff::changed_files(repository_root, None).await {
                Ok(fact) => {
                    let files = fact.value();
                    (
                        Some(
                            files
                                .iter()
                                .map(|f| ChangedFilePayload {
                                    path: f.path.clone(),
                                    kind: f.kind.as_str().to_string(),
                                })
                                .collect::<Vec<_>>(),
                        ),
                        Some(fact.class()),
                    )
                }
                Err(error) => {
                    #[cfg(test)]
                    eprintln!(
                        "structured changed-files extraction failed: {error:?}; {}",
                        git_test_policy_diagnostic(repository_root)
                    );
                    tracing::warn!(%error, "failed to parse structured changed files");
                    (None, None)
                }
            };

        let (raw, raw_class) = self.run_git_raw(&argv, repository_root).await?;
        let consistency = match structured_class {
            Some(class) => class.weaker(raw_class),
            None => raw_class,
        };

        let payload = changed
            .map(GitPayload::ChangedFiles)
            .unwrap_or(GitPayload::None);

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(payload),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-status".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_branches(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(operation);
        let op_label = "branch".to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        // Parse branch output: lines starting with "* " are current
        let branches = raw
            .stdout
            .lines()
            .filter(|l| !l.is_empty())
            .map(|line| {
                let current = line.starts_with("* ");
                let name = if current {
                    line[2..].to_string()
                } else {
                    line.to_string()
                };
                BranchPayload { name, current }
            })
            .collect();

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(GitPayload::Branches(branches)),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-status".to_string()),
                truncatable: false,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_tags(
        &self,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(&GitOperation::TagList);
        let op_label = "tag".to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        let tags: Vec<String> = raw
            .stdout
            .lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(GitPayload::Tags(tags)),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-status".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_remotes(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(operation);
        let op_label = "remote".to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        // For RemoteList, parse names; for RemoteGetUrl, it's a single URL
        let payload = match operation {
            GitOperation::RemoteList => {
                let remotes: Vec<RemotePayload> = raw
                    .stdout
                    .lines()
                    .filter(|l| !l.is_empty())
                    .map(|name| RemotePayload {
                        name: name.to_string(),
                        url: None,
                    })
                    .collect();
                GitPayload::Remotes(remotes)
            }
            GitOperation::RemoteGetUrl { remote } => {
                // Defense-in-depth: the raw URL was already passed
                // through `redact_url_credentials_in_text` in
                // `run_git_raw`, but the trim() here is a final safety
                // pass before the value reaches `format_structured_result`
                // and the model context.
                let url = raw.stdout.trim().to_string();
                let safe_url = crate::git_network_policy::redact_url_credentials(&url);
                GitPayload::Remotes(vec![RemotePayload {
                    name: remote.as_str().to_string(),
                    url: Some(safe_url),
                }])
            }
            _ => GitPayload::None,
        };

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(payload),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-status".to_string()),
                truncatable: false,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_worktrees(
        &self,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(&GitOperation::WorktreeList);
        let op_label = "worktree".to_string();

        let (worktrees, structured_class) =
            match egggit::worktree::list_worktrees(repository_root).await {
                Ok(fact) => {
                    let list = fact.value();
                    (
                        Some(
                            list.iter()
                                .map(|w| WorktreePayload {
                                    path: w.path.clone(),
                                    branch: w.branch.clone(),
                                    is_current: w.is_current,
                                    is_detached: w.is_detached,
                                })
                                .collect::<Vec<_>>(),
                        ),
                        Some(fact.class()),
                    )
                }
                Err(error) => {
                    tracing::warn!(%error, "failed to parse structured worktrees");
                    (None, None)
                }
            };

        let (raw, raw_class) = self.run_git_raw(&argv, repository_root).await?;
        let consistency = match structured_class {
            Some(class) => class.weaker(raw_class),
            None => raw_class,
        };

        let payload = worktrees
            .map(GitPayload::Worktrees)
            .unwrap_or(GitPayload::None);

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(payload),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-status".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    async fn execute_stash_list(
        &self,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(&GitOperation::StashList);
        let op_label = "stash".to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        // Parse stash output: "stash@{0}: On branch: message"
        let stashes: Vec<StashPayload> = raw
            .stdout
            .lines()
            .filter(|l| l.starts_with("stash@"))
            .enumerate()
            .map(|(i, line)| {
                let ref_name = format!("stash@{{{i}}}");
                // Try to extract the branch and message after ": "
                let rest = line.split_once(": ").map(|(_, r)| r).unwrap_or("");
                let branch = rest
                    .split_once(": ")
                    .map(|(before, _)| before)
                    .unwrap_or(rest)
                    .strip_prefix("On ")
                    .map(|b| b.to_string());
                let message = rest.split_once(": ").map(|(_, r)| r.to_string());
                StashPayload {
                    ref_name,
                    branch,
                    message,
                }
            })
            .collect();

        Ok(GitExecutionResult {
            operation: op_label,
            payload: Some(GitPayload::Stashes(stashes)),
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: Some("git-status".to_string()),
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    // ── Raw subprocess fallback ─────────────────────────────────────

    async fn execute_raw(
        &self,
        operation: &GitOperation,
        repository_root: &Path,
    ) -> Result<GitExecutionResult, GitServiceError> {
        let argv = render_argv(operation);
        let op_label = operation.subcommand_name().to_string();

        let (raw, consistency) = self.run_git_raw(&argv, repository_root).await?;

        Ok(GitExecutionResult {
            operation: op_label,
            payload: None,
            stdout: raw.stdout.clone(),
            stderr: raw.stderr,
            exit_code: raw.exit_code,
            repository_root: repository_root.display().to_string(),
            success: raw.exit_code == 0,
            projection_hints: ProjectionHints {
                projector: None,
                truncatable: true,
                estimated_size: raw.stdout.len(),
            },
            consistency,
        })
    }

    // ── Internal helpers ────────────────────────────────────────────

    /// Run a git command and capture stdout/stderr as raw strings, together
    /// with the consistency class the read was obtained under.
    async fn run_git_raw(
        &self,
        argv: &[String],
        repository_root: &Path,
    ) -> Result<(RawGitOutput, GitReadConsistency), GitServiceError> {
        if argv.is_empty() {
            return Err(GitServiceError::Execution("empty argv".to_string()));
        }

        let root = repository_root.to_path_buf();
        let argv_owned = argv.to_vec();
        let timeout = self.timeout;
        let env = GitEnvPolicy::default();

        let output = tokio::time::timeout(timeout, async {
            let mut cmd = match env.apply(&argv_owned, &root) {
                Ok(command) => command,
                Err(error) => {
                    #[cfg(test)]
                    {
                        eprintln!(
                            "Git policy rejected argv={argv_owned:?}: {error:?}; {}",
                            git_test_policy_diagnostic(&root)
                        );
                    }
                    return Err(GitServiceError::Policy(error));
                }
            };
            // Read the class before the child runs: it records the
            // consistency of the object bytes this very read observes.
            let consistency = cmd.read_consistency();
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|e| GitServiceError::Execution(format!("failed to spawn git: {e}")))?;
            let mut stdout = child
                .stdout
                .take()
                .ok_or_else(|| GitServiceError::Execution("missing git stdout pipe".into()))?;
            let mut stderr = child
                .stderr
                .take()
                .ok_or_else(|| GitServiceError::Execution("missing git stderr pipe".into()))?;
            // Read in parallel with a hard byte cap so adversarial repos
            // (huge `git log -p`, binary blobs) cannot OOM the daemon.
            // We read one extra byte to detect truncation.
            let stdout_cap = MAX_GIT_OUTPUT_BYTES + 1;
            let stderr_cap = MAX_GIT_OUTPUT_BYTES + 1;
            let (stdout_bytes, stderr_bytes, status) = tokio::join!(
                read_bounded(&mut stdout, stdout_cap),
                read_bounded(&mut stderr, stderr_cap),
                child.wait()
            );
            let status = status
                .map_err(|e| GitServiceError::Execution(format!("failed to wait on git: {e}")))?;
            let stdout_bytes = stdout_bytes.map_err(|e| {
                GitServiceError::Execution(format!("failed to read git stdout: {e}"))
            })?;
            let stderr_bytes = stderr_bytes.map_err(|e| {
                GitServiceError::Execution(format!("failed to read git stderr: {e}"))
            })?;
            Ok::<_, GitServiceError>((status, stdout_bytes, stderr_bytes, consistency))
        })
        .await
        .map_err(|_| {
            GitServiceError::Timeout(format!(
                "git command timed out after {}s: {}",
                timeout.as_secs(),
                argv.join(" ")
            ))
        })?
        .map_err(|e| GitServiceError::Execution(format!("failed to run git: {e}")))?;

        let (status, stdout_bytes, stderr_bytes, consistency) = output;

        Ok((
            RawGitOutput {
                // Defense-in-depth: redact any URL-embedded credentials from
                // git-emitted bytes before they reach Tool output, payload
                // parsers, projection, or RunStore. The corresponding argv
                // boundary in `codegg-git::render_argv` keeps the raw URL only
                // long enough to invoke the child process.
                stdout: redact_url_credentials_in_text(&String::from_utf8_lossy(&stdout_bytes)),
                stderr: redact_url_credentials_in_text(&String::from_utf8_lossy(&stderr_bytes)),
                exit_code: status.code().unwrap_or(-1),
            },
            consistency,
        ))
    }
}

/// Hard cap on bytes captured from a single git subprocess stream.
/// Adversarial repos can otherwise OOM the daemon on huge `git log -p`
/// or binary-blob listings.
const MAX_GIT_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// Read up to `limit + 1` bytes from `reader` so callers can detect
/// truncation without over-allocating.
async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(limit.min(8 * 1024));
    let mut chunk = vec![0u8; 8 * 1024];
    loop {
        if buf.len() >= limit {
            break;
        }
        let remaining = limit - buf.len();
        let to_read = remaining.min(chunk.len());
        let n = reader.read(&mut chunk[..to_read]).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(buf)
}

impl Default for GitExecutionService {
    fn default() -> Self {
        Self::new()
    }
}

/// Raw captured output from a git subprocess.
pub(crate) struct RawGitOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

// ── Output parsing helpers ───────────────────────────────────────

/// Parse `git log` output (one-line format) into structured commit entries.
fn parse_log_output(stdout: &str) -> Vec<CommitInfoPayload> {
    stdout
        .lines()
        .filter(|l| !l.is_empty())
        .filter_map(|line| {
            // Format: "abc1234 commit message here"
            let mut parts = line.splitn(2, ' ');
            let hash = parts.next()?.to_string();
            let message = parts.next().unwrap_or("").to_string();
            Some(CommitInfoPayload { hash, message })
        })
        .collect()
}

/// Parse unified diff output into a structured [`DiffResultPayload`].
fn parse_diff_output(stdout: &str) -> Result<DiffResultPayload, DiffParseError> {
    let mut files: Vec<DiffFilePayload> = Vec::new();
    let mut total_insertions: usize = 0;
    let mut total_deletions: usize = 0;

    let lines: Vec<&str> = stdout.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];

        if line.starts_with("diff --git ") {
            // Parse "diff --git a/path b/path"
            let path = parse_diff_header_path(line);
            let mut file = DiffFilePayload {
                path: path.clone(),
                old_path: None,
                kind: "modified".to_string(),
                is_binary: false,
                additions: 0,
                deletions: 0,
                hunks: Vec::new(),
            };

            i += 1;
            let mut is_binary = false;

            // Scan ahead for file metadata before hunks
            while i < lines.len() {
                let l = lines[i];
                if l.starts_with("@@ ") {
                    break;
                } else if let Some(rest) = l.strip_prefix("new file mode ") {
                    file.kind = "added".to_string();
                    let _ = rest;
                } else if let Some(rest) = l.strip_prefix("deleted file mode ") {
                    file.kind = "deleted".to_string();
                    let _ = rest;
                } else if let Some(rest) = l.strip_prefix("rename from ") {
                    file.old_path = Some(rest.to_string());
                    file.kind = "renamed".to_string();
                } else if let Some(rest) = l.strip_prefix("rename to ") {
                    file.path = rest.to_string();
                } else if let Some(rest) = l.strip_prefix("copy from ") {
                    file.old_path = Some(rest.to_string());
                    file.kind = "copied".to_string();
                } else if let Some(rest) = l.strip_prefix("copy to ") {
                    file.path = rest.to_string();
                } else if l.starts_with("Binary files ") && l.ends_with(" differ") {
                    file.is_binary = true;
                    is_binary = true;
                }
                i += 1;
            }

            if is_binary {
                files.push(file);
            } else {
                // Parse hunks
                while i < lines.len() {
                    let l = lines[i];
                    if l.starts_with("diff --git ") {
                        break;
                    }
                    if let Some(hunk) = parse_hunk_header(l) {
                        i += 1;
                        let mut hunk_lines = Vec::new();
                        while i < lines.len() {
                            let cl = lines[i];
                            if cl.starts_with("@@ ") || cl.starts_with("diff --git ") {
                                break;
                            }
                            if let Some(first) = cl.chars().next() {
                                match first {
                                    '+' => file.additions += 1,
                                    '-' => file.deletions += 1,
                                    _ => {}
                                }
                            }
                            hunk_lines.push(cl.to_string());
                            i += 1;
                        }
                        file.hunks.push(DiffHunkPayload {
                            old_start: hunk.0,
                            old_lines: hunk.1,
                            new_start: hunk.2,
                            new_lines: hunk.3,
                            lines: hunk_lines,
                        });
                        continue;
                    }
                    i += 1;
                }

                total_insertions += file.additions;
                total_deletions += file.deletions;
                files.push(file);
            }
        } else {
            i += 1;
        }
    }

    if files.is_empty() {
        return Err(DiffParseError::NoFilesFound);
    }

    Ok(DiffResultPayload {
        files,
        total_insertions,
        total_deletions,
    })
}

/// Parse the file path from a `diff --git a/path b/path` header.
fn parse_diff_header_path(line: &str) -> String {
    // "diff --git a/path b/path" → "path"
    let rest = &line["diff --git a/".len()..];
    if let Some(end) = rest.find(" b/") {
        rest[..end].to_string()
    } else {
        rest.to_string()
    }
}

/// Parse a `@@` hunk header line, returning (old_start, old_lines, new_start, new_lines).
fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    if !line.starts_with("@@ ") {
        return None;
    }
    let rest = &line[3..];
    let at_idx = rest.find(" @@")?;
    let range_part = &rest[..at_idx];
    let (old_range, new_range) = range_part.split_once(' ')?;

    let parse_range = |s: &str| -> Option<(u32, u32)> {
        let s = s
            .strip_prefix('-')
            .or_else(|| s.strip_prefix('+'))
            .unwrap_or(s);
        match s.split_once(',') {
            Some((start_str, count_str)) => {
                let start: u32 = start_str.parse().ok()?;
                let count: u32 = count_str.parse().ok()?;
                Some((start, count))
            }
            None => {
                let start: u32 = s.parse().ok()?;
                Some((start, 1))
            }
        }
    };

    let (old_start, old_lines) = parse_range(old_range)?;
    let (new_start, new_lines) = parse_range(new_range)?;
    Some((old_start, old_lines, new_start, new_lines))
}

/// Parse `git show` output into a structured [`ShowPayload`].
fn parse_show_output(_rev: &str, stdout: &str) -> ShowPayload {
    let mut hash = String::new();
    let mut author = String::new();
    let mut date = String::new();
    let mut message = String::new();
    let mut files: Vec<ChangedFilePayload> = Vec::new();
    let mut patch = String::new();
    let mut in_patch = false;

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("commit ") {
            if hash.is_empty() {
                hash = rest.trim().to_string();
            }
        } else if let Some(rest) = line.strip_prefix("Author: ") {
            author = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("AuthorDate: ") {
            date = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("CommitDate: ") {
            if date.is_empty() {
                date = rest.trim().to_string();
            }
        } else if line.starts_with("    ") && message.is_empty() {
            message = line.trim().to_string();
        } else if line.starts_with("diff --git ") {
            in_patch = true;
            patch.push_str(line);
            patch.push('\n');
        } else if in_patch {
            patch.push_str(line);
            patch.push('\n');
        } else if let Some(rest) = line.strip_prefix(" delete mode ") {
            let path = rest.trim().to_string();
            if !path.is_empty() {
                files.push(ChangedFilePayload {
                    path,
                    kind: "deleted".to_string(),
                });
            }
        } else if let Some(rest) = line.strip_prefix(" create mode ") {
            let path = rest.trim().to_string();
            if !path.is_empty() {
                files.push(ChangedFilePayload {
                    path,
                    kind: "added".to_string(),
                });
            }
        }
    }

    ShowPayload {
        hash,
        author,
        date,
        message,
        files,
        patch,
    }
}

/// Error type for diff parsing.
#[derive(Debug, thiserror::Error)]
pub enum DiffParseError {
    #[error("no files found in diff output")]
    NoFilesFound,
}

// ── Error type ───────────────────────────────────────────────────

#[derive(Debug, thiserror::Error)]
pub enum GitServiceError {
    #[error("git execution policy outcome: {0}")]
    Policy(egggit::GitExecutionPolicyOutcome),
    #[error("git service error: {0}")]
    Execution(String),
    #[error("repository error: {0}")]
    Repository(String),
    #[error("timeout: {0}")]
    Timeout(String),
    /// A read was refused for a generation-bound consumer.
    ///
    /// The refusal is typed rather than a string so a caller can tell "the
    /// read was live and the caller held no live-read capability" from "the
    /// read never observed an object generation".
    #[error("git read consistency refusal: {0}")]
    Consistency(#[source] GitConsistencyRefusal),
}

// ── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_git::path::RepoRoot;
    use std::process::Command as StdCommand;
    use tempfile::TempDir;

    fn init_repo(dir: &Path) {
        std::env::set_var("CODEGG_GIT_TEST_DIAGNOSTICS", "1");
        StdCommand::new("git")
            .args(["init", "--initial-branch=main"])
            .current_dir(dir)
            .output()
            .unwrap();
        StdCommand::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(dir)
            .output()
            .unwrap();
        StdCommand::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(dir)
            .output()
            .unwrap();
    }

    fn commit_file(dir: &Path, name: &str, content: &str) {
        std::fs::write(dir.join(name), content).unwrap();
        StdCommand::new("git")
            .args(["add", name])
            .current_dir(dir)
            .output()
            .unwrap();
        StdCommand::new("git")
            .args(["commit", "-m", &format!("add {name}")])
            .current_dir(dir)
            .output()
            .unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_status_returns_structured_payload() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "hello");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::Status { short: false }, dir.path())
            .await
            .unwrap();

        assert!(result.success);
        assert_eq!(result.exit_code, 0);
        assert!(result.payload.is_some());
        match result.payload.unwrap() {
            GitPayload::Status(status) => {
                assert_eq!(status.branch, "main");
                assert!(!status.is_dirty);
            }
            other => panic!("expected Status payload, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_diff_returns_structured_result() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "hello");
        std::fs::write(dir.path().join("a.txt"), "hello world").unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Diff {
                    staged: false,
                    stat: false,
                    name_only: false,
                    base_ref: None,
                    paths: vec![],
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::DiffResult(diff) => {
                assert_eq!(diff.files.len(), 1);
                assert_eq!(diff.files[0].path, "a.txt");
                assert_eq!(diff.files[0].kind, "modified");
                assert!(diff.files[0].additions > 0 || diff.files[0].deletions > 0);
                assert!(diff.total_insertions > 0 || diff.total_deletions > 0);
            }
            GitPayload::DiffSummary(summary) => {
                // Fallback: egggit summary still works
                assert_eq!(summary.files_changed, 1);
            }
            other => panic!("expected DiffResult or DiffSummary, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_show_returns_metadata() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "hello world");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Show {
                    rev: codegg_git::ref_name::RevisionExpr::new("HEAD").unwrap(),
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        assert_eq!(result.exit_code, 0);
        match result.payload.unwrap() {
            GitPayload::Show(show) => {
                assert!(!show.hash.is_empty());
                assert!(show.author.contains("Test") || show.author.contains("test"));
                assert!(!show.message.is_empty());
            }
            other => panic!("expected Show, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn diff_rename_detection_preserves_paths_in_structured_or_raw_payload() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "old.txt", "content");
        StdCommand::new("git")
            .args(["mv", "old.txt", "new.txt"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        StdCommand::new("git")
            .args(["commit", "-m", "rename file"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Diff {
                    staged: false,
                    stat: false,
                    name_only: false,
                    base_ref: Some(codegg_git::ref_name::RevisionExpr::new("HEAD~1").unwrap()),
                    paths: vec![],
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::DiffResult(diff) => {
                assert_eq!(diff.files.len(), 1);
                let file = &diff.files[0];
                assert_eq!(file.kind, "renamed");
                assert!(
                    file.old_path.is_some(),
                    "old_path should be set for renames"
                );
            }
            GitPayload::DiffText(text) => {
                // Git versions and repository configuration can leave the
                // structured summary unavailable. Preserve the truthful raw
                // fallback contract while pinning both rename paths.
                assert!(text.contains("rename from old.txt"), "got: {text}");
                assert!(text.contains("rename to new.txt"), "got: {text}");
            }
            other => panic!("expected DiffResult, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_log_returns_commits() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "first");
        commit_file(dir.path(), "b.txt", "second");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Log {
                    oneline: true,
                    max_count: Some(2),
                    paths: vec![],
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Log(commits) => {
                assert_eq!(commits.len(), 2);
                assert!(!commits[0].hash.is_empty());
            }
            other => panic!("expected Log payload, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_branches_lists_branches() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "content");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::BranchList {
                    remotes: false,
                    all: false,
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Branches(branches) => {
                assert!(!branches.is_empty());
                assert!(branches.iter().any(|b| b.current && b.name == "main"));
            }
            other => panic!("expected Branches, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_tags_lists_tags() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "content");
        StdCommand::new("git")
            .args(["tag", "v1.0"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::TagList, dir.path())
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Tags(tags) => {
                assert!(tags.contains(&"v1.0".to_string()));
            }
            other => panic!("expected Tags, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_worktrees_lists_worktrees() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "content");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::WorktreeList, dir.path())
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Worktrees(worktrees) => {
                assert!(!worktrees.is_empty());
                assert!(worktrees.iter().any(|w| w.is_current));
            }
            other => panic!("expected Worktrees, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_stash_list_parses_stashes() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "first");
        std::fs::write(dir.path().join("a.txt"), "modified").unwrap();
        StdCommand::new("git")
            .args(["stash", "push", "-m", "wip"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::StashList, dir.path())
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Stashes(stashes) => {
                assert!(!stashes.is_empty());
                assert_eq!(stashes[0].ref_name, "stash@{0}");
            }
            other => panic!("expected Stashes, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_add_returns_typed_containment_requirement() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        let marker = dir.path().join("clean-filter-ran");
        let filter = dir.path().join("clean-filter.sh");
        std::fs::write(
            &filter,
            format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = std::fs::metadata(&filter).unwrap().permissions();
            permissions.set_mode(0o700);
            std::fs::set_permissions(&filter, permissions).unwrap();
        }
        StdCommand::new("git")
            .args(["config", "filter.codegg-test.clean"])
            .arg(&filter)
            .current_dir(dir.path())
            .status()
            .unwrap();
        std::fs::write(
            dir.path().join(".gitattributes"),
            "*.txt filter=codegg-test\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("new.txt"), "new file").unwrap();

        let root = RepoRoot::new(dir.path().to_str().unwrap()).unwrap();
        let path = codegg_git::path::RepoPath::new(&root, "new.txt").unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::Add { paths: vec![path] }, dir.path())
            .await;

        assert!(matches!(
            result,
            Err(GitServiceError::Policy(
                egggit::GitExecutionPolicyOutcome::BackendUnavailable { .. }
            ))
        ));
        assert!(
            !marker.exists(),
            "typed contained-backend outcome must not fall through to raw git add"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_nonexistent_repo_errors() {
        let dir = TempDir::new().unwrap();
        let fake = dir.path().join("nonexistent");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::Status { short: false }, &fake)
            .await;

        assert!(result.is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_git_failure_returns_nonzero_exit() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());

        // git log on empty repo with --all might fail or succeed depending on version.
        // Use a guaranteed failure: git show with nonexistent ref.
        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Show {
                    rev: codegg_git::ref_name::RevisionExpr::new("nonexistent-ref-xyz").unwrap(),
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(!result.success);
        assert_ne!(result.exit_code, 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn with_timeout_configures_timeout() {
        let svc = GitExecutionService::new().with_timeout(Duration::from_secs(5));
        assert_eq!(svc.timeout, Duration::from_secs(5));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn changed_files_returns_payload() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "first");
        std::fs::write(dir.path().join("a.txt"), "modified").unwrap();
        std::fs::write(dir.path().join("b.txt"), "new").unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::ChangedFiles { base_ref: None }, dir.path())
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::ChangedFiles(files) => {
                assert!(!files.is_empty());
            }
            other => panic!("expected ChangedFiles, got {:?}", other),
        }
    }

    #[test]
    fn projection_hints_default() {
        let hints = ProjectionHints::default();
        assert!(hints.projector.is_none());
        assert!(!hints.truncatable);
        assert_eq!(hints.estimated_size, 0);
    }

    #[test]
    fn parse_log_output_extracts_commits() {
        let output = "abc1234 first commit\ndef5678 second commit\n";
        let commits = parse_log_output(output);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].hash, "abc1234");
        assert_eq!(commits[0].message, "first commit");
        assert_eq!(commits[1].hash, "def5678");
    }

    #[test]
    fn parse_log_output_handles_empty() {
        let commits = parse_log_output("");
        assert!(commits.is_empty());
    }

    #[test]
    fn service_error_display() {
        let err = GitServiceError::Execution("test".into());
        assert!(err.to_string().contains("test"));

        let err = GitServiceError::Repository("path".into());
        assert!(err.to_string().contains("path"));

        let err = GitServiceError::Timeout("30s".into());
        assert!(err.to_string().contains("30s"));
    }

    // ── Edge-case fixtures ────────────────────────────────────────

    #[tokio::test(flavor = "current_thread")]
    async fn detached_head_status() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "first");
        commit_file(dir.path(), "b.txt", "second");

        // Get the first commit hash and detach HEAD
        let output = StdCommand::new("git")
            .args(["rev-parse", "HEAD~1"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let hash = String::from_utf8_lossy(&output.stdout).trim().to_string();

        StdCommand::new("git")
            .args(["checkout", &hash])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::Status { short: false }, dir.path())
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Status(status) => {
                // Detached HEAD shows as hash, not branch name
                assert!(!status.branch.is_empty());
                assert!(!status.is_dirty);
            }
            other => panic!("expected Status, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn diff_binary_file() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());

        // Create a binary file (with null bytes)
        let binary_content: Vec<u8> = vec![0x00, 0x01, 0x02, 0xFF, 0xFE, 0xFD];
        std::fs::write(dir.path().join("binary.bin"), &binary_content).unwrap();
        StdCommand::new("git")
            .args(["add", "binary.bin"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        StdCommand::new("git")
            .args(["commit", "-m", "add binary"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        // Modify the binary file
        let new_content: Vec<u8> = vec![0x00, 0x01, 0x02, 0x03, 0xFF, 0xFE, 0xFD, 0xFC];
        std::fs::write(dir.path().join("binary.bin"), &new_content).unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Diff {
                    staged: false,
                    stat: false,
                    name_only: false,
                    base_ref: None,
                    paths: vec![],
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        // Binary diffs produce DiffResult or DiffText depending on git version
        match result.payload.unwrap() {
            GitPayload::DiffResult(diff_result) => {
                assert_eq!(diff_result.files.len(), 1);
                assert!(diff_result.files[0].is_binary);
            }
            GitPayload::DiffText(text) => {
                // Some git versions output raw text for binary diffs
                assert!(text.contains("Binary") || text.contains("bin"));
            }
            other => panic!("expected DiffResult or DiffText, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn status_unborn_repo() {
        let dir = TempDir::new().unwrap();
        // Init but don't commit anything
        StdCommand::new("git")
            .args(["init", "--initial-branch=main"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(&GitOperation::Status { short: false }, dir.path())
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Status(status) => {
                assert_eq!(status.branch, "main");
                assert!(!status.is_dirty);
            }
            other => panic!("expected Status, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn diff_renamed_file() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "old_name.txt", "content");

        // Rename the file
        StdCommand::new("git")
            .args(["mv", "old_name.txt", "new_name.txt"])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Diff {
                    staged: true,
                    stat: false,
                    name_only: false,
                    base_ref: None,
                    paths: vec![],
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::DiffResult(diff_result) => {
                assert_eq!(diff_result.files.len(), 1);
                let file = &diff_result.files[0];
                assert_eq!(file.kind, "renamed");
                assert!(file.old_path.is_some());
            }
            GitPayload::DiffText(text) => {
                // Raw diff should contain rename indicators
                assert!(text.contains("rename") || text.contains("old_name"));
            }
            other => panic!("expected DiffResult or DiffText, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn show_commit_metadata() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "hello world");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Show {
                    rev: codegg_git::ref_name::RevisionExpr::new("HEAD").unwrap(),
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Show(show) => {
                assert!(!show.hash.is_empty());
                assert!(show.author.contains("Test") || show.author.contains("test"));
                assert!(show.message.contains("add a.txt"));
            }
            other => panic!("expected Show, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn log_oneline_format() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "first");
        commit_file(dir.path(), "b.txt", "second");

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Log {
                    oneline: true,
                    max_count: Some(2),
                    paths: vec![],
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Log(commits) => {
                assert_eq!(commits.len(), 2);
                // Each commit should have a hash and message
                for c in &commits {
                    assert!(!c.hash.is_empty());
                    assert!(!c.message.is_empty());
                }
            }
            other => panic!("expected Log, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn branch_list_with_detached_head() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "first");
        commit_file(dir.path(), "b.txt", "second");

        // Detach HEAD
        let output = StdCommand::new("git")
            .args(["rev-parse", "HEAD~1"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let hash = String::from_utf8_lossy(&output.stdout).trim().to_string();
        StdCommand::new("git")
            .args(["checkout", &hash])
            .current_dir(dir.path())
            .output()
            .unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::BranchList {
                    remotes: false,
                    all: false,
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        match result.payload.unwrap() {
            GitPayload::Branches(branches) => {
                // Should still list branches, but none marked as current
                // (detached HEAD means no branch is checked out)
                assert!(!branches.is_empty());
            }
            other => panic!("expected Branches, got {:?}", other),
        }
    }

    // ── Read-consistency contract ──────────────────────────────────────

    #[tokio::test(flavor = "current_thread")]
    async fn an_ordinary_diff_carries_a_generation_consistent_class() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "hello");
        std::fs::write(dir.path().join("a.txt"), "hello world").unwrap();

        let svc = GitExecutionService::new();
        let result = svc
            .execute(
                &GitOperation::Diff {
                    staged: false,
                    stat: false,
                    name_only: false,
                    base_ref: None,
                    paths: vec![],
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        assert!(
            result.consistency.is_generation_consistent(),
            "an ordinary snapshot diff must not claim a live or generation-free class: {}",
            result.consistency.as_str()
        );
        assert!(!result.consistency.is_live());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_read_that_consulted_no_object_generation_says_so() {
        let dir = TempDir::new().unwrap();
        init_repo(dir.path());
        commit_file(dir.path(), "a.txt", "content");

        let svc = GitExecutionService::new();
        // A branch listing reads no commit, tree or blob, so it observed no
        // object generation at all and must not claim one.
        let result = svc
            .execute(
                &GitOperation::BranchList {
                    remotes: false,
                    all: false,
                },
                dir.path(),
            )
            .await
            .unwrap();

        assert!(result.success);
        assert_eq!(
            result.consistency,
            GitReadConsistency::NoObjectGeneration,
            "a read that consulted no object store must report that class"
        );
    }

    #[test]
    fn the_fence_refuses_a_live_read_without_the_capability() {
        let fact = GitReadFact::new("payload", GitReadConsistency::LiveMutable);
        let error = admit_generation_bound(fact, live_read_capability())
            .expect_err("a live read must be refused without the capability");
        let GitServiceError::Consistency(refusal) = error else {
            panic!("expected a typed consistency refusal");
        };
        assert_eq!(refusal.as_str(), "live_class_without_capability");
        assert_eq!(
            refusal,
            GitConsistencyRefusal::LiveClassWithoutCapability {
                class: GitReadConsistency::LiveMutable
            }
        );
    }

    #[test]
    fn the_fence_refuses_a_read_without_an_object_generation() {
        let fact = GitReadFact::new("payload", GitReadConsistency::NoObjectGeneration);
        let error = admit_generation_bound(fact, live_read_capability())
            .expect_err("a read with no generation must be refused");
        let GitServiceError::Consistency(refusal) = error else {
            panic!("expected a typed consistency refusal");
        };
        assert_eq!(refusal.as_str(), "no_object_generation");
    }

    #[cfg(feature = "linux-git-test-support")]
    #[test]
    fn the_fence_admits_a_live_read_when_the_capability_is_held() {
        let capability = crate::git_consistency::mint_test_only_live_read_capability();
        let fact = GitReadFact::new("payload", GitReadConsistency::LiveMutable);
        let admitted = admit_generation_bound(fact, Some(&capability))
            .expect("a live read is admissible to a holder of the capability");
        assert_eq!(admitted.class(), GitReadConsistency::LiveMutable);
        assert_eq!(admitted.value(), &"payload");
    }

    #[cfg(not(feature = "linux-git-test-support"))]
    #[test]
    fn the_live_read_capability_is_unobtainable_without_the_test_only_feature() {
        // The capability's only constructor is compiled out of `egggit`
        // unless its test-only feature is enabled, so this build cannot admit
        // a live-class read at all: the admission path exists, but it is
        // unreachable without the reviewed test-only route.
        assert!(live_read_capability().is_none());
        let fact = GitReadFact::new("payload", GitReadConsistency::LiveMutable);
        assert!(admit_generation_bound(fact, live_read_capability()).is_err());
    }
}
