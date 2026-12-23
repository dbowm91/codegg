//! Writes are limited to checkout, scratch, and shared `<common-gitdir>/worktrees/`.
//! Hooks remain untrusted; OS containment enforces the grant. See `architecture/git.md`.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use codegg_core::worktree_service::{
    ContainedWorktreeCreator, ContainedWorktreeOutcome, ContainedWorktreeRequest,
    WorktreeServiceError,
};

use crate::git_mutations::GitMutationExecutor;
use crate::git_mutations_ops as git_ops;
use crate::managed_process::{
    EnvironmentPolicy, ManagedProcessRequest, ManagedProcessService, ProcessProvenance,
    SandboxExecutionOutcome, SandboxRequest,
};
use crate::security::sandbox::{SandboxConfig, SandboxMode};

/// Daemon-resolved Git executable; the child cannot choose another.
pub fn resolve_git_binary() -> Option<PathBuf> {
    crate::git_publication::resolve_git_binary()
}

/// Daemon-owned scratch root; the mount view refuses unexpected `.git` entries in write roots.
pub fn default_worktree_scratch_root() -> PathBuf {
    crate::git_publication::default_publication_scratch_root()
        .parent()
        .map(|root| root.join("git-worktree"))
        .unwrap_or_else(|| PathBuf::from("git-worktree"))
}

/// Enforcement tiers add host-specific controls to the same path grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorktreeLaunchTiers {
    pub offline_network: bool,
    pub process_isolation: bool,
}

impl WorktreeLaunchTiers {
    pub const PRODUCTION: Self = Self {
        offline_network: true,
        process_isolation: true,
    };

    /// Filesystem-only grant: Linux mount view or macOS Seatbelt.
    pub const FILESYSTEM_ONLY: Self = Self {
        offline_network: false,
        process_isolation: false,
    };

    /// Return host-supported tiers; unsupported Linux-only requests are refused before spawn.
    pub fn for_host() -> Self {
        #[cfg(target_os = "linux")]
        {
            Self::PRODUCTION
        }
        #[cfg(not(target_os = "linux"))]
        {
            Self::FILESYSTEM_ONLY
        }
    }
}

/// Resolved inputs and write grant for one contained worktree (`architecture/git.md`).
#[derive(Clone, Debug)]
pub struct WorktreeChildPaths {
    pub git_binary: PathBuf,
    pub gitdir: PathBuf,
    pub repository_root: PathBuf,
    pub checkout: PathBuf,
    pub scratch: PathBuf,
    /// Shared admin root containing every linked worktree's admin directory.
    pub administration_root: PathBuf,
    pub administration_dir: PathBuf,
    pub branch: String,
    pub base_commit: String,
}

/// Create the worktree detached, then attach the pre-existing branch; attached add rewrites `refs`, outside the grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeChildStep {
    Create,
    AttachBranch,
}

pub struct ContainedGitWorktreeCreator {
    git_binary: PathBuf,
    scratch_root: PathBuf,
}

impl ContainedGitWorktreeCreator {
    pub fn new(git_binary: PathBuf, scratch_root: PathBuf) -> Self {
        Self {
            git_binary,
            scratch_root,
        }
    }

    pub fn git_binary(&self) -> &Path {
        &self.git_binary
    }

    pub fn scratch_root(&self) -> &Path {
        &self.scratch_root
    }
}

/// Composed launch inputs, kept separate so the grant can be inspected without host enforcement.
pub struct WorktreeChildLaunch {
    pub argv: Vec<std::ffi::OsString>,
    pub cwd: PathBuf,
    pub environment: EnvironmentPolicy,
    pub spec: crate::security::sandbox::SandboxLaunchSpec,
}

/// Compose one step using the fixed grant from `architecture/git.md`.
pub fn compose_worktree_child_launch(
    paths: &WorktreeChildPaths,
    step: WorktreeChildStep,
    tiers: WorktreeLaunchTiers,
) -> Result<WorktreeChildLaunch, WorktreeServiceError> {
    let spec = build_worktree_grant(paths, step, tiers)?;
    let argv = std::iter::once(paths.git_binary.as_os_str().to_owned())
        .chain(spec.args.iter().map(std::ffi::OsString::from))
        .collect();
    Ok(WorktreeChildLaunch {
        argv,
        cwd: paths.gitdir.clone(),
        environment: worktree_child_environment(&paths.scratch),
        spec,
    })
}

/// Exclude system/global Git config and pin repository `core.hooksPath` on argv, preventing host hooks and filters.
pub fn worktree_child_environment(scratch: &Path) -> EnvironmentPolicy {
    EnvironmentPolicy::sanitized()
        .with_var("GIT_CONFIG_NOSYSTEM", "1")
        .with_var("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_var("GIT_ATTR_NOSYSTEM", "1")
        .with_var("GIT_TERMINAL_PROMPT", "0")
        .with_var("LC_ALL", "C")
        .with_var("TMPDIR", scratch.display().to_string())
}

#[async_trait]
impl ContainedWorktreeCreator for ContainedGitWorktreeCreator {
    async fn create(
        &self,
        request: &ContainedWorktreeRequest,
    ) -> Result<ContainedWorktreeOutcome, WorktreeServiceError> {
        let branch = request.branch.trim();
        if branch.is_empty() {
            return Err(WorktreeServiceError::InvalidInput(
                "the contained worktree creation has no branch to attach to".into(),
            ));
        }
        if request.base_commit.trim().is_empty() {
            return Err(WorktreeServiceError::InvalidInput(
                "the contained worktree creation has no base commit".into(),
            ));
        }

        // The daemon creates the branch first; the child attaches without writing refs.
        let executor = GitMutationExecutor::new();
        let created = git_ops::branch_create(
            &executor,
            &request.repository_root,
            branch,
            Some(request.base_commit.as_str()),
            false,
        )
        .await
        .map_err(|error| {
            WorktreeServiceError::Git(format!(
                "the worktree branch '{branch}' could not be created: {error}"
            ))
        })?;
        if !created.success {
            return Err(WorktreeServiceError::Git(format!(
                "the worktree branch '{branch}' could not be created: {}",
                created.stderr.trim()
            )));
        }

        let gitdir = canonical(&request.repository_gitdir)?;
        let scratch = prepare_scratch_root(&self.scratch_root)?;
        // Resolve missing grant leaves through existing parents to preserve symlink checks.
        let checkout = canonical_pending(&request.worktree_path)?;
        let administration_root = canonical_pending(&gitdir.join("worktrees"))?;

        // Create the shared administration root before declaring it in the grant.
        std::fs::create_dir_all(&administration_root).map_err(|error| {
            WorktreeServiceError::Git(format!(
                "the worktree administration directory could not be prepared: {error}"
            ))
        })?;
        let administration_root = canonical(&administration_root)?;
        let administration_dir = administration_root.join(
            checkout
                .file_name()
                .ok_or_else(|| {
                    WorktreeServiceError::InvalidInput(
                        "the worktree path has no directory name".into(),
                    )
                })?
                .to_string_lossy()
                .to_string(),
        );

        // Git needs an empty checkout; `create_dir` rejects existing leaves and symlinks.
        std::fs::create_dir(&checkout).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                WorktreeServiceError::Collision(checkout.display().to_string())
            } else {
                WorktreeServiceError::Storage(format!(
                    "the worktree checkout directory could not be prepared: {error}"
                ))
            }
        })?;
        let checkout = canonical(&checkout)?;
        if std::fs::read_dir(&checkout)
            .map_err(|error| {
                WorktreeServiceError::Storage(format!(
                    "the worktree checkout directory could not be inspected: {error}"
                ))
            })?
            .next()
            .is_some()
        {
            return Err(WorktreeServiceError::Collision(
                checkout.display().to_string(),
            ));
        }

        let paths = WorktreeChildPaths {
            git_binary: self.git_binary.clone(),
            gitdir: gitdir.clone(),
            repository_root: request.repository_root.clone(),
            checkout: checkout.clone(),
            scratch: scratch.clone(),
            administration_root: administration_root.clone(),
            administration_dir: administration_dir.clone(),
            branch: branch.to_string(),
            base_commit: request.base_commit.clone(),
        };

        let tiers = WorktreeLaunchTiers::for_host();
        let result = run_worktree_child_step(
            &paths,
            WorktreeChildStep::Create,
            branch,
            request.timeout,
            tiers,
        )
        .await?;
        let (backend, abi, network_enforced, guarantees) = match &result.sandbox {
            SandboxExecutionOutcome::Enforced {
                backend,
                abi,
                network,
                guarantees,
                ..
            } => (
                backend.to_string(),
                *abi,
                matches!(
                    network,
                    codegg_core::approval::NetworkEnforcement::Enforced { .. }
                ),
                guarantees.clone(),
            ),
            _ => {
                return Err(WorktreeServiceError::Git(
                    "the worktree child returned without obtained enforcement".into(),
                ))
            }
        };
        // Assert obtained roots, not requested roots.
        for required in [&checkout, &scratch, &administration_root] {
            if !obtained_write_root_is_present(&guarantees, required) {
                return Err(WorktreeServiceError::Git(format!(
                    "the worktree child did not obtain write access to {}",
                    required.display()
                )));
            }
        }
        // Assert network isolation only when requested; macOS cannot obtain it.
        if tiers.offline_network && !network_enforced {
            return Err(WorktreeServiceError::Git(
                "the worktree child did not obtain the offline network boundary".into(),
            ));
        }
        if !result.exit_status.success() {
            return Err(WorktreeServiceError::Git(format!(
                "git worktree add exited with {}: {}",
                result.exit_status.code().unwrap_or(-1),
                String::from_utf8_lossy(&result.stderr.head).trim()
            )));
        }
        verify_pointer(&checkout, &administration_dir)?;

        // Attach the pre-created branch by updating the new worktree's `HEAD` only.
        let attach = run_worktree_child_step(
            &paths,
            WorktreeChildStep::AttachBranch,
            branch,
            request.timeout,
            tiers,
        )
        .await?;
        if !attach.exit_status.success() {
            return Err(WorktreeServiceError::Git(format!(
                "git symbolic-ref exited with {}: {}",
                attach.exit_status.code().unwrap_or(-1),
                String::from_utf8_lossy(&attach.stderr.head).trim()
            )));
        }
        let attach_guarantees = match &attach.sandbox {
            SandboxExecutionOutcome::Enforced { guarantees, .. } => guarantees.clone(),
            _ => {
                return Err(WorktreeServiceError::Git(
                    "the worktree attach returned without obtained enforcement".into(),
                ))
            }
        };
        if !obtained_write_root_is_present(&attach_guarantees, &administration_root) {
            return Err(WorktreeServiceError::Git(format!(
                "the worktree attach did not obtain write access to {}",
                administration_root.display()
            )));
        }

        Ok(ContainedWorktreeOutcome {
            administration_dir,
            backend,
            abi,
            network_enforced,
        })
    }
}

/// Check exact whole-path membership in obtained writable roots, not requested configuration (`architecture/git.md`).
pub fn obtained_write_root_is_present(guarantees: &[String], required: &Path) -> bool {
    obtained_write_roots(guarantees)
        .iter()
        .any(|root| root.as_path() == required)
}

/// Split the mount view's comma-joined roots; a comma in a path fails closed.
fn obtained_write_roots(guarantees: &[String]) -> Vec<PathBuf> {
    guarantees
        .iter()
        .find_map(|entry| entry.strip_prefix("writable grant roots: "))
        .map(|joined| {
            joined
                .split(',')
                .map(str::trim)
                .filter(|element| !element.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Launch through the managed-process owner with containment required; no uncontained fallback.
async fn run_worktree_child_step(
    paths: &WorktreeChildPaths,
    step: WorktreeChildStep,
    branch: &str,
    timeout: std::time::Duration,
    tiers: WorktreeLaunchTiers,
) -> Result<crate::managed_process::ManagedProcessResult, WorktreeServiceError> {
    // Choose the tier once so request and obtained-scope assertion agree.
    let launch = compose_worktree_child_launch(paths, step, tiers)?;
    let mut managed = ManagedProcessRequest::new(
        launch.argv,
        launch.cwd,
        ProcessProvenance::new("contained-git-worktree", branch),
    );
    managed.timeout = Some(timeout);
    managed.environment_policy = launch.environment;
    managed.sandbox = SandboxRequest::Required(launch.spec);
    ManagedProcessService::run(managed).await.map_err(|error| {
        WorktreeServiceError::Git(format!("the worktree child failed to run: {error}"))
    })
}

/// Require the checkout's `.git` to be the authorized pointer file, not a child-controlled nested repository.
fn verify_pointer(checkout: &Path, administration_dir: &Path) -> Result<(), WorktreeServiceError> {
    let pointer_path = checkout.join(".git");
    let metadata = std::fs::symlink_metadata(&pointer_path).map_err(|error| {
        WorktreeServiceError::Git(format!(
            "the created worktree has no '.git' pointer: {error}"
        ))
    })?;
    if !metadata.is_file() {
        return Err(WorktreeServiceError::Git(
            "the created worktree's '.git' is not a pointer file".into(),
        ));
    }
    let pointer = std::fs::read_to_string(&pointer_path).map_err(|error| {
        WorktreeServiceError::Git(format!(
            "the created worktree's '.git' pointer could not be read: {error}"
        ))
    })?;
    let named = pointer
        .lines()
        .find_map(|line| line.strip_prefix("gitdir: "))
        .map(str::trim)
        .ok_or_else(|| {
            WorktreeServiceError::Git(
                "the created worktree's '.git' is not a linked-worktree pointer".into(),
            )
        })?;
    let named = PathBuf::from(named);
    let named = if named.is_absolute() {
        named
    } else {
        checkout.join(named)
    };
    let named = named.canonicalize().map_err(|error| {
        WorktreeServiceError::Git(format!(
            "the created worktree's administration directory could not be resolved: {error}"
        ))
    })?;
    let expected = administration_dir.canonicalize().map_err(|error| {
        WorktreeServiceError::Git(format!(
            "the expected administration directory could not be resolved: {error}"
        ))
    })?;
    if named != expected {
        return Err(WorktreeServiceError::Git(format!(
            "the created worktree's '.git' names {} instead of the expected administration directory",
            named.display()
        )));
    }
    Ok(())
}

/// The launch description the contained child runs with.
///
/// Building the description is separated from launching it so the **grant**
/// can be asserted on a host that cannot obtain the tiers: the
/// composition is identical whether or not this machine can enforce it.
/// What differs between hosts is whether the launch obtains the enforcement,
/// and that is read from the launch's own result.
///
/// The grant is exactly the writable set in `architecture/git.md`: the child may write the new
/// checkout, the daemon scratch, and the **shared** administration root —
/// `<common-gitdir>/worktrees/`, the parent of every linked worktree's own
/// administration directory. Every other path under the repository's Git
/// directory — `refs`, `objects`, `index`, `config`, `hooks`,
/// `packed-refs` — is read-only to it.
pub fn build_worktree_grant(
    paths: &WorktreeChildPaths,
    step: WorktreeChildStep,
    tiers: WorktreeLaunchTiers,
) -> Result<crate::security::sandbox::SandboxLaunchSpec, WorktreeServiceError> {
    let args = worktree_child_args(paths, step);
    // Create writes checkout plus admin state; attach writes only admin to preserve the exact mount grant.
    let (write_roots, expects_pointer) = match step {
        WorktreeChildStep::Create => (
            vec![
                paths.checkout.clone(),
                paths.scratch.clone(),
                paths.administration_root.clone(),
            ],
            true,
        ),
        WorktreeChildStep::AttachBranch => (
            vec![paths.scratch.clone(), paths.administration_root.clone()],
            false,
        ),
    };
    let mut config = SandboxConfig::new()
        .with_enabled(true)
        .with_mode(SandboxMode::WorkspaceWrite)
        .with_allowed_paths(
            write_roots
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
        )
        // Keep the Git directory read-only except for the shared admin root.
        .with_read_only_paths(vec![paths.gitdir.display().to_string()]);
    if expects_pointer {
        // The child creates a `.git` pointer, not repository metadata.
        config = config.with_expected_created_git_pointers(vec![paths
            .checkout
            .join(".git")
            .display()
            .to_string()]);
    }
    if tiers.offline_network {
        config = config.with_linux_offline_network(true);
    } else if tiers.process_isolation {
        config = config.with_linux_process_isolation(true);
    } else {
        // Linux uses the mount view; macOS enforces the same roots with Seatbelt.
        #[cfg(target_os = "linux")]
        {
            config = config.with_linux_protected_mount_view(true);
        }
    }
    let spec = config
        .launch_spec(&paths.git_binary, &args, Some(&paths.gitdir))
        .map_err(|error| {
            WorktreeServiceError::Git(format!(
                "the worktree child could not be contained: {error}"
            ))
        })?;
    assert_grant(&spec, paths, &write_roots, expects_pointer, tiers)?;
    Ok(spec)
}

/// Pin `core.hooksPath` on argv to block repository hooks; Git command-scope env overrides are denied (`architecture/git.md`).
pub const WORKTREE_CHILD_HOOKS_PATH_PIN: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];

/// Daemon-fixed argv; the hooks-path global option precedes each subcommand.
fn worktree_child_args(paths: &WorktreeChildPaths, step: WorktreeChildStep) -> Vec<String> {
    let mut args: Vec<String> = WORKTREE_CHILD_HOOKS_PATH_PIN
        .iter()
        .copied()
        .map(str::to_string)
        .collect();
    args.extend(match step {
        WorktreeChildStep::Create => vec![
            format!("--git-dir={}", paths.gitdir.display()),
            "worktree".to_string(),
            "add".to_string(),
            "--detach".to_string(),
            paths.checkout.display().to_string(),
            paths.base_commit.clone(),
        ],
        WorktreeChildStep::AttachBranch => vec![
            format!("--git-dir={}", paths.administration_dir.display()),
            "symbolic-ref".to_string(),
            "HEAD".to_string(),
            format!("refs/heads/{}", paths.branch),
        ],
    });
    args
}

/// The grant documented in `architecture/git.md`, asserted against the launch
/// description the child will actually run with.
///
/// The child may write exactly three things: the new checkout, the daemon
/// scratch, and the **shared** administration root —
/// `<common-gitdir>/worktrees/`, the parent of every linked worktree's own
/// administration directory. Every other path under the repository's Git
/// directory is read-only to it.
///
/// This is checked against the **built** description rather than against the
/// configuration that was requested, because a request is a hope and the
/// description is what the child runs with.
fn assert_grant(
    spec: &crate::security::sandbox::SandboxLaunchSpec,
    paths: &WorktreeChildPaths,
    expected_writes: &[PathBuf],
    expects_pointer: bool,
    tiers: WorktreeLaunchTiers,
) -> Result<(), WorktreeServiceError> {
    let fail = |reason: &str| WorktreeServiceError::Git(reason.to_string());
    let gitdir = &paths.gitdir;
    let checkout = &paths.checkout;
    let administration_root = &paths.administration_root;

    let writes = &spec.write_paths;
    for required in expected_writes {
        if !writes.iter().any(|write| write == required) {
            return Err(fail(&format!(
                "the worktree child was not granted write access to {}",
                required.display()
            )));
        }
    }
    // Device nodes are writable but hold no persistent state, so they are outside the grant.
    let devices = device_write_allowances();
    let granted = writes
        .iter()
        .filter(|write| !devices.contains(write))
        .collect::<Vec<_>>();
    if granted.len() != expected_writes.len() {
        return Err(fail(&format!(
            "the worktree child was granted {} writable roots, expected exactly {}",
            granted.len(),
            expected_writes.len()
        )));
    }
    if writes.iter().any(|write| write == gitdir) {
        return Err(fail(
            "the repository's Git directory was granted to the worktree child as writable",
        ));
    }
    // Only the shared admin root is writable; the child cannot create branches.
    for write in writes {
        if write.starts_with(gitdir) && write != administration_root {
            return Err(fail(&format!(
                "the worktree child was granted write access to {} inside the repository's Git directory",
                write.display()
            )));
        }
    }
    // The source worktree stays read-only; Git objects, refs, and index remain readable.
    if writes.contains(&paths.repository_root) {
        return Err(fail(
            "the source working tree was granted to the worktree child as writable",
        ));
    }
    if !spec.read_paths.iter().any(|read| read == gitdir) {
        return Err(fail(
            "the repository's Git directory was not granted to the worktree child as readable",
        ));
    }
    // Only checkout creation receives the `.git` pointer exemption.
    let expected_pointer = checkout.join(".git");
    if expects_pointer {
        if spec.expected_created_git_pointers.len() != 1
            || spec.expected_created_git_pointers[0] != expected_pointer
        {
            return Err(fail(
                "the worktree child's expected Git pointer is not the checkout's own '.git'",
            ));
        }
    } else if !spec.expected_created_git_pointers.is_empty() {
        return Err(fail(
            "the worktree child was granted a Git pointer exemption it does not need",
        ));
    }
    if tiers.process_isolation && !spec.linux_process_isolation {
        return Err(fail(
            "the worktree child was not launched with the M004 process/IPC tier",
        ));
    }
    if tiers.offline_network && !spec.linux_offline_network {
        return Err(fail(
            "the worktree child was not launched with the M005 offline network",
        ));
    }
    if tiers.process_isolation && !spec.linux_protected_mount_view {
        return Err(fail(
            "the worktree child was not launched with the protected mount view",
        ));
    }
    // Filesystem-only tier carries no Linux-only flags, which the helper cannot enforce elsewhere.
    if !cfg!(target_os = "linux")
        && !tiers.process_isolation
        && !tiers.offline_network
        && (spec.linux_process_isolation
            || spec.linux_offline_network
            || spec.linux_protected_mount_view)
    {
        return Err(fail(
            "the worktree child was launched with a Linux-only enforcement flag on a platform that cannot enforce it",
        ));
    }
    Ok(())
}

fn device_write_allowances() -> Vec<PathBuf> {
    crate::security::sandbox::policy::device_write_allowances()
        .into_iter()
        .filter(|path| path.exists())
        .filter_map(|path| path.canonicalize().ok())
        .collect()
}

fn canonical(path: &Path) -> Result<PathBuf, WorktreeServiceError> {
    path.canonicalize().map_err(|error| {
        WorktreeServiceError::Git(format!(
            "the worktree path {} could not be resolved: {error}",
            path.display()
        ))
    })
}

/// Resolve a missing leaf through its nearest existing ancestor, preserving symlink checks.
fn canonical_pending(path: &Path) -> Result<PathBuf, WorktreeServiceError> {
    let mut pending: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        match current.canonicalize() {
            Ok(resolved) => {
                let mut resolved = resolved;
                for part in pending.iter().rev() {
                    resolved.push(part);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(name) = current.file_name() else {
                    return Err(unresolved(path, &error));
                };
                let Some(parent) = current.parent() else {
                    return Err(unresolved(path, &error));
                };
                pending.push(name.to_os_string());
                current = parent.to_path_buf();
            }
            Err(error) => return Err(unresolved(path, &error)),
        }
    }
}

fn unresolved(path: &Path, error: &std::io::Error) -> WorktreeServiceError {
    WorktreeServiceError::Git(format!(
        "the worktree path {} could not be resolved: {error}",
        path.display()
    ))
}

/// Prepare a private scratch root with explicit owner-only permissions, independent of umask.
fn prepare_scratch_root(root: &Path) -> Result<PathBuf, WorktreeServiceError> {
    std::fs::create_dir_all(root).map_err(|error| {
        WorktreeServiceError::Storage(format!(
            "the worktree scratch root could not be prepared: {error}"
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(root)
            .map_err(|error| {
                WorktreeServiceError::Storage(format!(
                    "the worktree scratch root could not be inspected: {error}"
                ))
            })?
            .permissions();
        permissions.set_mode(0o700);
        std::fs::set_permissions(root, permissions).map_err(|error| {
            WorktreeServiceError::Storage(format!(
                "the worktree scratch root could not be made private: {error}"
            ))
        })?;
    }
    canonical(root)
}
