//! Canonical execution service for scheduler-owned argv processes.
//!
//! This module deliberately accepts argv rather than an implicit shell command.
//! The one explicit exception is the Windows `cmd.exe /C` route, whose raw
//! command-line grammar is carried in a typed request field. It is the common
//! boundary for non-interactive managed processes: the environment is rebuilt
//! from an allowlist, output is drained without unbounded growth, and
//! cancellation/timeout cleanup targets the whole process session on Unix.

#[cfg(unix)]
use nix::sys::signal::{killpg, Signal};
#[cfg(unix)]
use nix::unistd::Pid;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[cfg(unix)]
type SandboxStatusWriter = OwnedFd;
#[cfg(not(unix))]
type SandboxStatusWriter = ();

use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

#[cfg(unix)]
use nix::unistd::setsid;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(windows)]
#[allow(dead_code)]
mod windows_acl_lease;

#[cfg(all(windows, feature = "windows-sandbox-test-support"))]
pub fn windows_acl_lease_dacl_snapshot(path: &Path) -> std::io::Result<Vec<u8>> {
    windows_acl_lease::dacl_snapshot(path)
}

use crate::security::sandbox::{
    decode_sandbox_status, SandboxLaunchOutcome, SandboxLaunchSpec, MAX_SANDBOX_SPEC_BYTES,
    MAX_SANDBOX_STATUS_BYTES,
};

/// Default maximum number of bytes retained per output stream.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 256 * 1024;

const TERMINATION_GRACE: Duration = Duration::from_millis(250);

/// The environment policy applied before a managed process is spawned.
///
/// The default clears the parent environment and restores only the reviewed
/// common-process allowlist from `codegg-git`. Callers may add explicitly
/// required variables, but command-bearing variables remain denied.
#[derive(Debug, Clone)]
pub struct EnvironmentPolicy {
    inherited: BTreeSet<OsString>,
    overrides: BTreeMap<OsString, OsString>,
    denied: BTreeSet<OsString>,
}

impl Default for EnvironmentPolicy {
    fn default() -> Self {
        Self::sanitized()
    }
}

impl EnvironmentPolicy {
    /// Construct the default sanitized environment policy.
    pub fn sanitized() -> Self {
        let inherited: BTreeSet<OsString> = codegg_git::ALLOWED_ENV_VARS
            .iter()
            .map(OsString::from)
            .collect();
        #[cfg(windows)]
        let inherited = {
            let mut inherited = inherited;
            inherited.extend(
                ["SystemRoot", "WINDIR", "TEMP", "TMP"]
                    .into_iter()
                    .map(OsString::from),
            );
            inherited
        };
        let denied = codegg_git::ALWAYS_STRIPPED_ENV_VARS
            .iter()
            .map(OsString::from)
            .collect();
        Self {
            inherited,
            overrides: BTreeMap::new(),
            denied,
        }
    }

    /// Construct a policy that inherits the current environment while still
    /// removing variables known to alter command execution or credential
    /// lookup. This is used only for explicitly human-originated commands
    /// whose shell semantics require the user's environment.
    pub fn inherited() -> Self {
        let denied = codegg_git::ALWAYS_STRIPPED_ENV_VARS
            .iter()
            .map(OsString::from)
            .collect();
        Self {
            inherited: std::env::vars_os().map(|(name, _)| name).collect(),
            overrides: BTreeMap::new(),
            denied,
        }
    }

    /// Add a variable to the inherited allowlist.
    pub fn allow_inherited_var(mut self, name: impl Into<OsString>) -> Self {
        self.inherited.insert(name.into());
        self
    }

    /// Deny a variable even if it is in the inherited allowlist.
    pub fn deny_var(mut self, name: impl Into<OsString>) -> Self {
        self.denied.insert(name.into());
        self
    }

    /// Set an explicit variable for the child. Denied variables cannot be
    /// reintroduced through this method.
    pub fn with_var(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        let name = name.into();
        if !self.denied.contains(&name) {
            self.overrides.insert(name, value.into());
        }
        self
    }

    pub(crate) fn apply(&self, command: &mut Command) {
        command.env_clear();
        for (name, value) in self.entries() {
            command.env(name, value);
        }
    }

    fn entries(&self) -> BTreeMap<OsString, OsString> {
        let mut entries = BTreeMap::new();
        for name in &self.inherited {
            if self.denied.contains(name) {
                continue;
            }
            if let Some(value) = std::env::var_os(name) {
                entries.insert(name.clone(), value);
            }
        }
        for (name, value) in &self.overrides {
            if !self.denied.contains(name) {
                entries.insert(name.clone(), value.clone());
            }
        }
        // Keep managed jobs noninteractive and deterministic. These are
        // applied after caller variables so the service owns these invariants.
        for (name, value) in [
            ("CI", "1"),
            ("NO_COLOR", "1"),
            ("TERM", "dumb"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_PAGER", "cat"),
            ("PAGER", "cat"),
        ] {
            entries.insert(name.into(), value.into());
        }
        entries
    }

    fn sandbox_entries(
        &self,
        provenance: &ProcessProvenance,
    ) -> Result<Vec<(String, String)>, ManagedProcessError> {
        let mut entries = self.entries();
        if !provenance.job_id.is_empty() {
            entries.insert("CODEGG_JOB_ID".into(), provenance.job_id.clone().into());
            entries.insert(
                "CODEGG_SCHEDULER_JOB_ID".into(),
                provenance.job_id.clone().into(),
            );
        }
        if !provenance.attempt_id.is_empty() {
            entries.insert(
                "CODEGG_ATTEMPT_ID".into(),
                provenance.attempt_id.clone().into(),
            );
            entries.insert(
                "CODEGG_SCHEDULER_ATTEMPT_ID".into(),
                provenance.attempt_id.clone().into(),
            );
        }
        entries.insert("CODEGG_MANAGED_PROCESS".into(), "1".into());
        if entries.len() > 64 {
            return Err(ManagedProcessError::SandboxFailed(
                "sandbox target environment exceeds 64 entries".into(),
            ));
        }
        entries
            .into_iter()
            .map(|(name, value)| {
                let name = name.into_string().map_err(|_| {
                    ManagedProcessError::SandboxFailed(
                        "sandbox target environment name is not UTF-8".into(),
                    )
                })?;
                let value = value.into_string().map_err(|_| {
                    ManagedProcessError::SandboxFailed(
                        "sandbox target environment value is not UTF-8".into(),
                    )
                })?;
                if name.is_empty()
                    || name.contains('=')
                    || name.len() > 32 * 1024
                    || value.len() > 32 * 1024
                {
                    return Err(ManagedProcessError::SandboxFailed(
                        "sandbox target environment contains an invalid entry".into(),
                    ));
                }
                Ok((name, value))
            })
            .collect()
    }

    /// The interactive sandbox target's environment.
    ///
    /// Only the Linux sandboxed interactive child reads this back; on every
    /// other target it is not compiled, so the macOS build carries no dead
    /// method. The plain [`Self::sandbox_entries`] variant stays
    /// cross-platform because the managed (non-interactive) launch uses it.
    #[cfg(target_os = "linux")]
    pub(crate) fn sandbox_interactive_entries(
        &self,
        provenance: &ProcessProvenance,
    ) -> Result<Vec<(String, String)>, ManagedProcessError> {
        let mut entries = self.sandbox_entries(provenance)?;
        if let Some((_, value)) = entries.iter_mut().find(|(name, _)| name == "TERM") {
            *value = "xterm-256color".into();
        } else {
            entries.push(("TERM".into(), "xterm-256color".into()));
        }
        Ok(entries)
    }
}

#[cfg(unix)]
fn install_sandbox_file_utility_path(
    scratch_path: &Path,
    environment_policy: &mut EnvironmentPolicy,
) -> Result<(), ManagedProcessError> {
    const UTILITIES: &[&str] = &[
        "chmod", "cp", "install", "ln", "mkdir", "mv", "rm", "rmdir", "touch",
    ];
    let bin = scratch_path.join("bin");
    std::fs::create_dir(&bin).map_err(|error| {
        ManagedProcessError::SandboxFailed(format!("create sandbox utility directory: {error}"))
    })?;
    let mut has_rm = false;
    for name in UTILITIES {
        let system_path = ["/bin", "/usr/bin"]
            .into_iter()
            .map(|directory| Path::new(directory).join(name))
            .find(|candidate| candidate.is_file());
        let Some(system_path) = system_path else {
            continue;
        };
        std::os::unix::fs::symlink(&system_path, bin.join(name)).map_err(|error| {
            ManagedProcessError::SandboxFailed(format!(
                "link system utility {name} into sandbox scratch: {error}"
            ))
        })?;
        has_rm |= *name == "rm";
    }
    if !has_rm {
        return Err(ManagedProcessError::SandboxFailed(
            "system rm was not found in /bin or /usr/bin".into(),
        ));
    }
    let mut path = bin.as_os_str().to_os_string();
    if let Some(existing) = environment_policy
        .entries()
        .get(std::ffi::OsStr::new("PATH"))
    {
        path.push(":");
        path.push(existing);
    }
    *environment_policy = environment_policy
        .clone()
        .with_var(OsString::from("PATH"), path);
    Ok(())
}

/// Overflow behavior for a bounded output stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverflowPolicy {
    /// Keep draining the pipe, retaining only the configured head/tail.
    ContinueDrain,
    /// Terminate the owned process tree as soon as either stream exceeds its cap.
    Terminate,
}

/// Which output stream exceeded its configured limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// A bounded output chunk emitted by the streaming adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedProcessOutputChunk {
    pub stream: OutputStream,
    pub bytes: Vec<u8>,
}

/// Bounded capture settings for stdout and stderr.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputPolicy {
    pub stdout_limit: usize,
    pub stderr_limit: usize,
    pub overflow: OverflowPolicy,
}

impl OutputPolicy {
    pub const fn new(max_bytes: usize) -> Self {
        Self {
            stdout_limit: max_bytes,
            stderr_limit: max_bytes,
            overflow: OverflowPolicy::ContinueDrain,
        }
    }

    pub const fn with_limits(stdout_limit: usize, stderr_limit: usize) -> Self {
        Self {
            stdout_limit,
            stderr_limit,
            overflow: OverflowPolicy::ContinueDrain,
        }
    }

    pub const fn terminate_on_overflow(mut self) -> Self {
        self.overflow = OverflowPolicy::Terminate;
        self
    }
}

impl Default for OutputPolicy {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_OUTPUT_BYTES)
    }
}

/// Head/tail output capture that never retains more than the configured cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedOutput {
    pub head: Vec<u8>,
    pub tail: VecDeque<u8>,
    pub omitted_bytes: usize,
    pub total_bytes: usize,
    pub total_lines: usize,
}

impl BoundedOutput {
    fn with_capacity(cap: usize) -> Self {
        let head_cap = cap.div_ceil(2);
        let tail_cap = cap.saturating_sub(head_cap);
        Self {
            head: Vec::with_capacity(head_cap),
            tail: VecDeque::with_capacity(tail_cap),
            omitted_bytes: 0,
            total_bytes: 0,
            total_lines: 0,
        }
    }

    fn append(&mut self, bytes: &[u8], cap: usize) {
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        self.total_lines = self
            .total_lines
            .saturating_add(bytes.iter().filter(|&&byte| byte == b'\n').count());

        let head_cap = cap.div_ceil(2);
        let tail_cap = cap.saturating_sub(head_cap);
        let head_remaining = head_cap.saturating_sub(self.head.len());
        let head_take = head_remaining.min(bytes.len());
        self.head.extend_from_slice(&bytes[..head_take]);

        if head_take < bytes.len() && tail_cap > 0 {
            self.tail.extend(&bytes[head_take..]);
            let excess = self.tail.len().saturating_sub(tail_cap);
            self.tail.drain(..excess);
        }

        self.omitted_bytes = self
            .total_bytes
            .saturating_sub(self.head.len().saturating_add(self.tail.len()));
    }

    pub fn is_truncated(&self) -> bool {
        self.omitted_bytes > 0
    }

    pub fn retained_bytes(&self) -> usize {
        self.head.len().saturating_add(self.tail.len())
    }

    /// Return the retained bytes in display order. When truncated, the
    /// omitted middle is intentionally not reconstructed.
    pub fn as_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.retained_bytes());
        bytes.extend_from_slice(&self.head);
        bytes.extend(self.tail.iter().copied());
        bytes
    }

    pub fn to_string_lossy(&self) -> String {
        String::from_utf8_lossy(&self.as_bytes()).into_owned()
    }
}

/// Job and attempt identity made available to the child for audit and
/// diagnostics. Secret material must not be placed in this type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessProvenance {
    pub job_id: String,
    pub attempt_id: String,
    /// Host-authenticated model session, when this process belongs to an
    /// interactive or delegated model execution. Never populated from argv.
    pub session_id: Option<String>,
}

/// Stdin behavior for a finite managed process.
#[derive(Debug, Clone, Default)]
pub enum StdinPolicy {
    #[default]
    Null,
    Bytes(Vec<u8>),
}

/// Sandbox request passed to the canonical executor. The helper specification
/// and status channel are deliberately local process plumbing.
#[derive(Debug, Clone, Default)]
pub enum SandboxRequest {
    #[default]
    Disabled,
    Required(SandboxLaunchSpec),
}

impl ProcessProvenance {
    pub fn new(job_id: impl Into<String>, attempt_id: impl Into<String>) -> Self {
        Self {
            job_id: job_id.into(),
            attempt_id: attempt_id.into(),
            session_id: None,
        }
    }

    pub fn with_session(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    fn apply(&self, command: &mut Command) {
        if !self.job_id.is_empty() {
            command
                .env("CODEGG_JOB_ID", &self.job_id)
                .env("CODEGG_SCHEDULER_JOB_ID", &self.job_id);
        }
        if !self.attempt_id.is_empty() {
            command
                .env("CODEGG_ATTEMPT_ID", &self.attempt_id)
                .env("CODEGG_SCHEDULER_ATTEMPT_ID", &self.attempt_id);
        }
        command.env("CODEGG_MANAGED_PROCESS", "1");
    }

    #[cfg(all(windows, feature = "windows-sandbox-test-support"))]
    fn apply_environment(&self, environment: &mut BTreeMap<OsString, OsString>) {
        if !self.job_id.is_empty() {
            environment.insert("CODEGG_JOB_ID".into(), self.job_id.clone().into());
            environment.insert("CODEGG_SCHEDULER_JOB_ID".into(), self.job_id.clone().into());
        }
        if !self.attempt_id.is_empty() {
            environment.insert("CODEGG_ATTEMPT_ID".into(), self.attempt_id.clone().into());
            environment.insert(
                "CODEGG_SCHEDULER_ATTEMPT_ID".into(),
                self.attempt_id.clone().into(),
            );
        }
        environment.insert("CODEGG_MANAGED_PROCESS".into(), "1".into());
    }
}

/// Request to run one managed process. `argv` is passed directly to the child;
/// `raw_command` is reserved for Windows `cmd.exe /C` shell text.
#[derive(Debug, Clone)]
pub struct ManagedProcessRequest {
    pub executable: OsString,
    pub argv: Vec<OsString>,
    /// An uninterpreted Windows `cmd.exe /C` command appended after argv.
    /// This is shell text and must only be set for an explicitly selected cmd shell.
    pub raw_command: Option<OsString>,
    pub cwd: PathBuf,
    pub environment_policy: EnvironmentPolicy,
    pub stdin: StdinPolicy,
    pub timeout: Option<Duration>,
    pub cancellation: CancellationToken,
    pub output_policy: OutputPolicy,
    pub sandbox: SandboxRequest,
    pub provenance: ProcessProvenance,
    /// Accepted authorization provenance for the invocation, when the
    /// process is launched from an agent tool call. This remains local
    /// plumbing and is not projected into child environment variables.
    pub execution_authorization: Option<crate::tool::authorization::ExecutionAuthorizationContext>,
    /// The process admission policy for the launching execution.
    ///
    /// The policy is resolved by the daemon from durable records and names
    /// the **execution's** checkout scope, never the request's working
    /// directory. `None` means the launch is not under the restricted
    /// shared-checkout profile.
    pub process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
    /// The capability this launch would create.
    ///
    /// Recorded in the refusal so a denial names what was refused. Defaults
    /// to a plain command.
    pub process_kind: codegg_core::process_admission::ProcessKind,
    /// Accepted profile ceiling when a scheduler payload cannot retain the
    /// ephemeral permission receipt. The broker validates the receipt before
    /// submission; the process owner still enforces constrained containment.
    pub required_sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    /// Scheduler-carried network intent when the permission receipt cannot
    /// remain in the durable job payload.
    pub required_network_intent: codegg_core::approval::NetworkIntent,
}

impl ManagedProcessRequest {
    pub fn new(argv: Vec<OsString>, cwd: PathBuf, provenance: ProcessProvenance) -> Self {
        let mut argv = argv.into_iter();
        let executable = argv.next().unwrap_or_default();
        Self {
            executable,
            argv: argv.collect(),
            raw_command: None,
            cwd,
            environment_policy: EnvironmentPolicy::default(),
            stdin: StdinPolicy::Null,
            timeout: None,
            cancellation: CancellationToken::new(),
            output_policy: OutputPolicy::default(),
            sandbox: SandboxRequest::Disabled,
            provenance,
            execution_authorization: None,
            process_admission: None,
            process_kind: codegg_core::process_admission::ProcessKind::Command,
            required_sandbox_profile: None,
            required_network_intent: codegg_core::approval::NetworkIntent::LegacyUnrestricted,
        }
    }

    pub fn with_execution_authorization(
        mut self,
        authorization: crate::tool::authorization::ExecutionAuthorizationContext,
    ) -> Self {
        self.execution_authorization = Some(authorization);
        self
    }

    /// Append raw command text to a Windows cmd invocation without applying
    /// Windows argv quoting to shell syntax.
    pub fn with_raw_command(mut self, command: impl Into<OsString>) -> Self {
        self.raw_command = Some(command.into());
        self
    }

    pub fn full_argv(&self) -> Vec<OsString> {
        std::iter::once(self.executable.clone())
            .chain(self.argv.iter().cloned())
            .collect()
    }
}

/// Why the child stopped running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminationReason {
    Exited,
    TimedOut,
    Cancelled,
    OutputLimitExceeded { stream: OutputStream },
}

/// Sandbox result observed by the canonical process service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxExecutionOutcome {
    Disabled,
    /// OS containment is in force. `backend` names the mechanism that
    /// applied it and `abi` is that backend's reported version (`None` for
    /// mechanisms without one). `network` is the **obtained** network
    /// boundary for this launch — the fact, never the request.
    /// `guarantees`/`limits` carry the obtained facts so an audit record
    /// never reads stronger than reality.
    Enforced {
        backend: crate::security::sandbox::BackendId,
        abi: Option<u32>,
        network: codegg_core::approval::NetworkEnforcement,
        guarantees: Vec<String>,
        limits: Vec<String>,
    },
    /// A debug-only native AppContainer exercise. This proves process identity
    /// and Job ownership for tests, but deliberately carries no filesystem
    /// enforcement claim and is unavailable in release builds.
    #[cfg(all(windows, feature = "windows-sandbox-test-support"))]
    TestOnlyAppContainer {
        token_verified: bool,
        job_verified: bool,
        status: String,
    },
}

impl SandboxExecutionOutcome {
    /// True only when OS filesystem containment was actually applied.
    pub fn is_contained(&self) -> bool {
        matches!(self, Self::Enforced { .. })
    }

    /// Audit/authorization token distinguishing contained from disabled.
    pub fn audit_token(&self) -> &'static str {
        match self {
            Self::Disabled => "sandbox_disabled",
            Self::Enforced { .. } => "sandbox_enforced",
            #[cfg(all(windows, feature = "windows-sandbox-test-support"))]
            Self::TestOnlyAppContainer { .. } => "sandbox_test_only_appcontainer",
        }
    }
}

/// Diagnostics from process-tree cleanup. Errors are retained on the result
/// so a target exit is never confused with cleanup failure.
#[derive(Debug, Clone, Default)]
pub struct CleanupDiagnostics {
    pub process_group_established: bool,
    pub job_object_established: bool,
    pub graceful_signal_sent: bool,
    pub forced_signal_sent: bool,
    pub errors: Vec<String>,
}

/// Captured result from a managed process.
#[derive(Debug, Clone)]
pub struct ManagedProcessResult {
    pub exit_status: ExitStatus,
    pub stdout: BoundedOutput,
    pub stderr: BoundedOutput,
    pub duration: Duration,
    pub termination: TerminationReason,
    pub sandbox: SandboxExecutionOutcome,
    pub cleanup: CleanupDiagnostics,
}

#[derive(Debug, Error)]
pub enum ManagedProcessError {
    #[error("managed process argv must not be empty")]
    EmptyArgv,
    #[error("managed process executable or argument contains an interior NUL: {0}")]
    InvalidArgument(String),
    #[error("managed process was cancelled before spawn")]
    CancelledBeforeSpawn,
    #[error("failed to spawn managed process: {0}")]
    Spawn(#[source] io::Error),
    #[error("failed waiting for managed process: {0}")]
    Wait(#[source] io::Error),
    #[error("failed reading managed process output: {0}")]
    ReadOutput(#[source] io::Error),
    #[error("managed process output reader task failed: {0}")]
    OutputReaderTask(String),
    #[error("managed process sandbox failed: {0}")]
    SandboxFailed(String),
    /// The restricted shared-checkout profile refused this
    /// launch before the process existed.
    ///
    /// The message carries the capability that was refused and the
    /// recovery path. It never carries the command, the argv or a path.
    #[error("process launch refused: {0}")]
    ProcessDenied(String),
}

/// Stateless entry point for scheduler-owned process execution.
#[derive(Debug, Default, Clone, Copy)]
pub struct ManagedProcessService;

impl ManagedProcessService {
    pub async fn run(
        request: ManagedProcessRequest,
    ) -> Result<ManagedProcessResult, ManagedProcessError> {
        run(request).await
    }

    pub async fn execute(
        request: ManagedProcessRequest,
    ) -> Result<ManagedProcessResult, ManagedProcessError> {
        run(request).await
    }

    /// Execute a managed process from a synchronous adapter while retaining
    /// the same async lifecycle implementation and safety guarantees.
    pub fn run_blocking(
        request: ManagedProcessRequest,
    ) -> Result<ManagedProcessResult, ManagedProcessError> {
        std::thread::Builder::new()
            .name("codegg-managed-process".to_string())
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| ManagedProcessError::Wait(io::Error::other(error)))?
                    .block_on(run(request))
            })
            .map_err(|error| ManagedProcessError::Wait(io::Error::other(error)))?
            .join()
            .map_err(|_| {
                ManagedProcessError::Wait(io::Error::other(
                    "managed process blocking adapter panicked",
                ))
            })?
    }

    pub(crate) async fn spawn_persistent(
        request: ManagedProcessRequest,
    ) -> Result<ManagedProcessChild, ManagedProcessError> {
        if request.process_kind != codegg_core::process_admission::ProcessKind::ManagedProcess {
            return Err(ManagedProcessError::ProcessDenied(
                "persistent sessions require ProcessKind::ManagedProcess".into(),
            ));
        }
        if request.cancellation.is_cancelled() {
            return Err(ManagedProcessError::CancelledBeforeSpawn);
        }
        if let Some(policy) = request.process_admission.as_ref() {
            crate::tool::process_admission::admit_process(Some(policy), request.process_kind)
                .await
                .map_err(|error| ManagedProcessError::ProcessDenied(error.to_string()))?;
        }
        let required_profile = request.required_sandbox_profile.or_else(|| {
            request
                .execution_authorization
                .as_ref()
                .map(|authorization| authorization.snapshot.sandbox_profile())
        });
        if required_profile.is_some_and(|profile| profile.requires_filesystem_containment()) {
            return Err(ManagedProcessError::SandboxFailed(
                "persistent managed children require a qualified filesystem sandbox".into(),
            ));
        }
        let network_intent = request
            .execution_authorization
            .as_ref()
            .map(|authorization| authorization.snapshot.network_intent())
            .unwrap_or(request.required_network_intent);
        if network_intent == codegg_core::approval::NetworkIntent::OfflineRequired {
            return Err(ManagedProcessError::SandboxFailed(
                "persistent managed children cannot enforce OfflineRequired".into(),
            ));
        }
        if !matches!(request.sandbox, SandboxRequest::Disabled) {
            return Err(ManagedProcessError::SandboxFailed(
                "persistent managed children do not support this sandbox request".into(),
            ));
        }
        if request.executable.is_empty()
            || request.executable.to_string_lossy().contains('\0')
            || request
                .argv
                .iter()
                .any(|arg| arg.to_string_lossy().contains('\0'))
            || request.raw_command.is_some()
        {
            return Err(ManagedProcessError::InvalidArgument(
                "persistent child requires NUL-free structured argv".into(),
            ));
        }
        #[cfg(not(unix))]
        {
            let _ = request;
            return Err(ManagedProcessError::SandboxFailed(
                "persistent managed child process-tree ownership is unavailable on this platform"
                    .into(),
            ));
        }
        #[cfg(unix)]
        {
            let mut command = Command::new(&request.executable);
            command
                .args(&request.argv)
                .current_dir(&request.cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            request.environment_policy.apply(&mut command);
            request.provenance.apply(&mut command);
            command.as_std_mut().process_group(0);
            let mut child = command.spawn().map_err(ManagedProcessError::Spawn)?;
            let Some(id) = child.id() else {
                let _ = child.start_kill();
                return Err(ManagedProcessError::Spawn(io::Error::other(
                    "persistent child has no process identifier",
                )));
            };
            Ok(ManagedProcessChild {
                child,
                process_group: Some(id as i32),
            })
        }
    }

    /// Execute a managed process while forwarding bounded stdout/stderr
    /// chunks to a caller-owned channel. The final result remains authoritative
    /// for exit, timeout, cancellation, truncation, and cleanup state.
    pub async fn run_streaming(
        request: ManagedProcessRequest,
        output_tx: mpsc::Sender<ManagedProcessOutputChunk>,
    ) -> Result<ManagedProcessResult, ManagedProcessError> {
        run_inner(request, Some(output_tx), None).await
    }
}

pub(crate) struct ManagedProcessChild {
    child: Child,
    process_group: Option<i32>,
}

impl ManagedProcessChild {
    pub(crate) fn id(&self) -> Option<u32> {
        self.child.id()
    }

    pub(crate) async fn terminate(&mut self) -> Result<(), ManagedProcessError> {
        #[cfg(unix)]
        if let Some(group) = self.process_group {
            let _ = killpg(Pid::from_raw(group), Signal::SIGTERM);
        }
        let exited = tokio::time::timeout(TERMINATION_GRACE, self.child.wait()).await;
        match exited {
            Ok(result) => {
                result.map_err(ManagedProcessError::Wait)?;
            }
            Err(_) => {
                #[cfg(unix)]
                if let Some(group) = self.process_group {
                    let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
                }
                let _ = self.child.start_kill();
                self.child.wait().await.map_err(ManagedProcessError::Wait)?;
            }
        }
        #[cfg(unix)]
        if let Some(group) = self.process_group {
            let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
        }
        Ok(())
    }
}

impl Drop for ManagedProcessChild {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.process_group {
            let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
        }
        let _ = self.child.start_kill();
    }
}

/// A live Bubblewrap child whose target was released only after the helper's
/// private setup status and acknowledgment exchange completed.
#[cfg(target_os = "linux")]
pub(crate) struct LiveSandboxChild {
    pub child: Child,
    pub status_task: tokio::task::JoinHandle<Result<(), String>>,
}

/// Standard-stream wiring for an interactive child. The PTY owner uses
/// `terminal`; protocol owners such as LSP use `pipes` and never acquire a
/// controlling terminal.
#[cfg(target_os = "linux")]
pub(crate) struct SandboxInteractiveIo {
    stdin: std::process::Stdio,
    stdout: std::process::Stdio,
    stderr: std::process::Stdio,
    attach_controlling_terminal: bool,
}

#[cfg(target_os = "linux")]
impl SandboxInteractiveIo {
    pub(crate) fn terminal(
        stdin: std::process::Stdio,
        stdout: std::process::Stdio,
        stderr: std::process::Stdio,
    ) -> Self {
        Self {
            stdin,
            stdout,
            stderr,
            attach_controlling_terminal: true,
        }
    }

    pub(crate) fn pipes() -> Self {
        Self {
            stdin: std::process::Stdio::piped(),
            stdout: std::process::Stdio::piped(),
            stderr: std::process::Stdio::piped(),
            attach_controlling_terminal: false,
        }
    }
}

/// Spawn a long-lived interactive child through the canonical helper owner.
/// This is Linux-only and always requires the full process-isolation
/// composition; callers cannot request a degraded launch through this API.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub(crate) async fn spawn_sandboxed_interactive_child(
    mut spec: SandboxLaunchSpec,
    cwd: &Path,
    environment_policy: &EnvironmentPolicy,
    io: SandboxInteractiveIo,
    cancellation: &CancellationToken,
    shutdown: &CancellationToken,
) -> Result<LiveSandboxChild, ManagedProcessError> {
    use std::os::fd::AsRawFd;

    let SandboxInteractiveIo {
        stdin,
        stdout,
        stderr,
        attach_controlling_terminal,
    } = io;

    if !spec.linux_protected_mount_view || !spec.linux_process_isolation {
        return Err(ManagedProcessError::SandboxFailed(
            "interactive M004 launch requires protected mounts and process isolation".into(),
        ));
    }
    if cancellation.is_cancelled() {
        return Err(ManagedProcessError::CancelledBeforeSpawn);
    }
    spec.env = environment_policy.sandbox_interactive_entries(&ProcessProvenance::default())?;
    let executable = spec.target.as_os_str().to_os_string();
    let argv = spec.args.iter().map(OsString::from).collect::<Vec<_>>();
    let sandbox = SandboxRequest::Required(spec);
    let (
        launch_argv,
        sandbox_file,
        status_reader,
        status_writer,
        status_ack_reader,
        status_ack_writer,
    ) = prepare_launch_argv(
        &executable,
        &argv,
        cwd,
        &sandbox,
        #[cfg(test)]
        None,
    )?;
    let mut launch_argv = launch_argv.into_iter();
    let launch_executable = launch_argv.next().ok_or(ManagedProcessError::EmptyArgv)?;
    let mut command = Command::new(launch_executable);
    command
        .args(launch_argv)
        .current_dir(cwd)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(true);
    environment_policy.apply(&mut command);
    ProcessProvenance::default().apply(&mut command);
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            if attach_controlling_terminal {
                // The PTY slave is fd 0 in the helper. Keep it as this
                // session's controlling terminal across helper and Bubblewrap
                // execs. Duplex protocol children such as LSP use pipes.
                if libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let status_writer = status_writer.ok_or_else(|| {
        ManagedProcessError::SandboxFailed("M004 status writer was not created".into())
    })?;
    let status_ack_reader = status_ack_reader.ok_or_else(|| {
        ManagedProcessError::SandboxFailed("M004 acknowledgment reader was not created".into())
    })?;
    configure_status_fds(
        &mut command,
        status_writer.as_raw_fd(),
        Some(status_ack_reader.as_raw_fd()),
        true,
    );

    let mut child = command.spawn().map_err(ManagedProcessError::Spawn)?;
    drop(status_writer);
    drop(status_ack_reader);
    let reader = status_reader.ok_or_else(|| {
        ManagedProcessError::SandboxFailed("M004 status reader was not created".into())
    })?;
    let ack_writer = status_ack_writer.ok_or_else(|| {
        ManagedProcessError::SandboxFailed("M004 acknowledgment writer was not created".into())
    })?;
    let ready = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(30), await_bubblewrap_ready(reader, ack_writer)) => {
            result.map_err(|_| ManagedProcessError::SandboxFailed("M004 setup receipt timed out".into()))?
        }
        _ = cancellation.cancelled() => Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled during M004 setup")),
        _ = shutdown.cancelled() => Err(io::Error::new(io::ErrorKind::Interrupted, "service shutdown during M004 setup")),
    };
    let (reader, first_status_line) = match ready {
        Ok(ready) => ready,
        Err(error) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Err(ManagedProcessError::SandboxFailed(format!(
                "M004 helper handshake failed: {error}"
            )));
        }
    };
    drop(sandbox_file);
    let status_task = tokio::spawn(read_bubblewrap_terminal_status(reader, first_status_line));
    Ok(LiveSandboxChild { child, status_task })
}

pub async fn run(
    request: ManagedProcessRequest,
) -> Result<ManagedProcessResult, ManagedProcessError> {
    run_inner(request, None, None).await
}

async fn run_inner(
    request: ManagedProcessRequest,
    output_tx: Option<mpsc::Sender<ManagedProcessOutputChunk>>,
    #[cfg(test)] helper_override: Option<&Path>,
    #[cfg(not(test))] _helper_override: Option<&Path>,
) -> Result<ManagedProcessResult, ManagedProcessError> {
    // The request is mutated only by the Linux OfflineRequired tightening
    // below, so the `mut` binding is Linux-only. Split rather than suppress,
    // so the non-Linux build carries no dead mutability.
    #[cfg(target_os = "linux")]
    let mut request = request;
    #[cfg(not(target_os = "linux"))]
    let request = request;
    let required_profile = request.required_sandbox_profile.or_else(|| {
        request
            .execution_authorization
            .as_ref()
            .map(|authorization| authorization.snapshot.sandbox_profile())
    });
    if required_profile.is_some_and(|profile| profile.requires_filesystem_containment())
        && matches!(&request.sandbox, SandboxRequest::Disabled)
    {
        return Err(ManagedProcessError::SandboxFailed(
            "accepted execution policy requires filesystem containment, but the launch request disabled it".into(),
        ));
    }

    let required_network_intent = request
        .execution_authorization
        .as_ref()
        .map(|authorization| authorization.snapshot.network_intent())
        .unwrap_or(request.required_network_intent);
    if required_network_intent == codegg_core::approval::NetworkIntent::OfflineRequired {
        if required_profile.is_some_and(|profile| !profile.requires_filesystem_containment()) {
            return Err(ManagedProcessError::SandboxFailed(
                "OfflineRequired currently requires a constrained filesystem profile".into(),
            ));
        }
        #[cfg(target_os = "linux")]
        match &mut request.sandbox {
            SandboxRequest::Required(spec) => {
                spec.linux_offline_network = true;
                spec.linux_process_isolation = true;
                spec.linux_protected_mount_view = true;
            }
            SandboxRequest::Disabled => {
                return Err(ManagedProcessError::SandboxFailed(
                    "accepted OfflineRequired policy cannot run without a required sandbox launch"
                        .into(),
                ));
            }
        }
        #[cfg(not(target_os = "linux"))]
        return Err(ManagedProcessError::SandboxFailed(
            "OfflineRequired is unavailable on this platform".into(),
        ));
    }

    #[cfg(all(windows, feature = "windows-sandbox-test-support"))]
    if matches!(&request.sandbox, SandboxRequest::Required(_)) {
        return run_windows_test_restricted(request, output_tx).await;
    }

    let ManagedProcessRequest {
        executable,
        argv,
        raw_command,
        cwd,
        mut environment_policy,
        stdin,
        timeout: process_timeout,
        cancellation,
        output_policy,
        sandbox,
        provenance,
        execution_authorization,
        process_admission,
        process_kind,
        required_sandbox_profile: _required_sandbox_profile,
        required_network_intent: _required_network_intent,
    } = request;

    if executable.is_empty() {
        return Err(ManagedProcessError::EmptyArgv);
    }
    if executable.to_string_lossy().contains('\0') {
        return Err(ManagedProcessError::InvalidArgument(
            "executable".to_string(),
        ));
    }
    #[cfg(windows)]
    if let Some(raw_command) = raw_command.as_deref() {
        if raw_command.to_string_lossy().contains('\0') {
            return Err(ManagedProcessError::InvalidArgument(
                "raw command".to_string(),
            ));
        }
        let executable_path = Path::new(&executable);
        if !executable_path.is_absolute()
            || !executable_path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("cmd.exe"))
        {
            return Err(ManagedProcessError::InvalidArgument(
                "raw command requires an absolute cmd.exe executable".to_string(),
            ));
        }
    }
    #[cfg(not(windows))]
    if raw_command.is_some() {
        return Err(ManagedProcessError::InvalidArgument(
            "raw command is only supported for Windows cmd.exe".to_string(),
        ));
    }
    if let Some(index) = argv
        .iter()
        .position(|arg| arg.to_string_lossy().contains('\0'))
    {
        return Err(ManagedProcessError::InvalidArgument(format!(
            "argument {index}"
        )));
    }
    if cancellation.is_cancelled() {
        return Err(ManagedProcessError::CancelledBeforeSpawn);
    }

    // The restricted shared-checkout profile refuses a process
    // launch before the process exists.
    //
    // The check sits here, *above* `prepare_launch_argv`, on purpose: below
    // that point the executable may have been rewritten to the sandbox
    // helper, and a gate there would be reading the wrong command. Above it
    // the real executable, the cwd, the sandbox profile and the provenance
    // are all still in scope.
    //
    // The decision is made about the **execution's** scope, which the
    // policy carries, and never about `cwd`: a model that points a process
    // at `/tmp` does not thereby leave the reserved checkout, because the
    // program's write set is unconstrained either way.
    // c005-denial: managed-process-gate
    if let Some(policy) = process_admission.as_ref() {
        crate::tool::process_admission::admit_process(Some(policy), process_kind)
            .await
            .map_err(|error| ManagedProcessError::ProcessDenied(error.to_string()))?;
    }

    // Session identity is stamped by the model tool execution context. The
    // child environment is rebuilt, then these trusted values are applied by
    // the canonical process owner so ambient TMP overrides cannot win.
    let scratch_scope = execution_authorization
        .as_ref()
        .and_then(|authorization| authorization.scratch_scope.as_ref());
    let session_scratch = if let Some(scope) = scratch_scope {
        Some(scope.private_root.clone())
    } else {
        provenance
            .session_id
            .as_deref()
            .map(crate::scratch::session_scratch_dir)
            .transpose()
            .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?
    };
    if let Some(path) = session_scratch.as_ref() {
        environment_policy = environment_policy
            .with_var("CODEGG_SCRATCH_DIR", path.as_os_str())
            .with_var("TMPDIR", path.as_os_str())
            .with_var("TMP", path.as_os_str())
            .with_var("TEMP", path.as_os_str());
    }
    if let Some(scope) = scratch_scope {
        for shared in &scope.shared {
            let key = format!(
                "CODEGG_SHARED_SCRATCH_{}",
                shared.alias.to_ascii_uppercase().replace('-', "_")
            );
            environment_policy = environment_policy.with_var(key, shared.path.as_os_str());
        }
    }

    // Every constrained launch receives a collision-resistant 0700 staging
    // directory that remains owned by this future until the process tree is
    // reaped. Model sessions additionally receive their durable private root
    // above; both roots are explicit in the Required launch spec.
    let mut sandbox_scratch = None;
    let mut sandbox = sandbox;
    if let SandboxRequest::Required(spec) = &mut sandbox {
        crate::security::sandbox::policy::validate_denied_paths(&spec.deny_paths)
            .map_err(ManagedProcessError::SandboxFailed)?;
        let scratch = tempfile::Builder::new()
            .prefix("codegg-run-")
            .tempdir()
            .map_err(|error| {
                ManagedProcessError::SandboxFailed(format!("create private scratch: {error}"))
            })?;
        #[cfg(unix)]
        std::fs::set_permissions(scratch.path(), std::fs::Permissions::from_mode(0o700)).map_err(
            |error| ManagedProcessError::SandboxFailed(format!("secure private scratch: {error}")),
        )?;
        let scratch_path = std::fs::canonicalize(scratch.path()).map_err(|error| {
            ManagedProcessError::SandboxFailed(format!("resolve private scratch: {error}"))
        })?;
        spec.read_paths.push(scratch_path.clone());
        spec.write_paths.push(scratch_path.clone());
        #[cfg(unix)]
        install_sandbox_file_utility_path(&scratch_path, &mut environment_policy)?;
        if let Some(session_scratch) = session_scratch.as_ref() {
            spec.read_paths.push(session_scratch.clone());
            spec.write_paths.push(session_scratch.clone());
        } else {
            environment_policy = environment_policy
                .with_var("CODEGG_SCRATCH_DIR", scratch_path.as_os_str())
                .with_var("TMPDIR", scratch_path.as_os_str())
                .with_var("TMP", scratch_path.as_os_str())
                .with_var("TEMP", scratch_path.as_os_str());
        }
        if let Some(scope) = scratch_scope {
            for shared in &scope.shared {
                spec.read_paths.push(shared.path.clone());
                spec.write_paths.push(shared.path.clone());
            }
        }
        sandbox_scratch = Some(scratch);
    }

    if let SandboxRequest::Required(spec) = &mut sandbox {
        if spec.linux_protected_mount_view {
            spec.env = environment_policy.sandbox_entries(&provenance)?;
        }
    }

    let (
        launch_argv,
        _sandbox_file,
        status_reader,
        status_writer,
        status_ack_reader,
        status_ack_writer,
    ) = prepare_launch_argv(
        &executable,
        &argv,
        &cwd,
        &sandbox,
        #[cfg(test)]
        helper_override,
    )?;
    let mut launch_argv = launch_argv.into_iter();
    let launch_executable = launch_argv.next().ok_or(ManagedProcessError::EmptyArgv)?;
    let mut command = Command::new(launch_executable);
    command
        .args(launch_argv)
        .current_dir(cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    if let Some(raw_command) = raw_command.as_deref() {
        use std::os::windows::process::CommandExt;
        command.as_std_mut().raw_arg(raw_command);
    }
    match &stdin {
        StdinPolicy::Null => {
            command.stdin(std::process::Stdio::null());
        }
        StdinPolicy::Bytes(_) => {
            command.stdin(std::process::Stdio::piped());
        }
    }
    environment_policy.apply(&mut command);
    provenance.apply(&mut command);
    configure_process_session(&mut command);
    #[cfg(unix)]
    if let Some(writer) = status_writer.as_ref() {
        // `prepare_launch_argv` creates the status pipe only for a
        // `SandboxRequest::Required` launch, so reaching this block *is* the
        // contained path. Every tier closes the descriptors it does not hand
        // the helper: the descriptor table is part of the containment
        // boundary whether or not the launch asked for process isolation.
        configure_status_fds(
            &mut command,
            writer.as_raw_fd(),
            status_ack_reader.as_ref().map(AsRawFd::as_raw_fd),
            true,
        );
    }

    #[cfg(windows)]
    let mut process_job = Some(windows::WindowsJob::create().map_err(ManagedProcessError::Spawn)?);

    let mut child = command.spawn().map_err(ManagedProcessError::Spawn)?;
    drop(status_writer);
    drop(status_ack_reader);

    #[cfg(windows)]
    if let Err(error) = process_job
        .as_mut()
        .expect("Windows launches always own a Job Object")
        .assign_and_resume(&child)
    {
        // The target's primary thread is still suspended on setup failure.
        // Close the Job first (which kills an assigned tree), then request a
        // direct kill as well in case assignment itself failed. Child has
        // kill_on_drop enabled, so dropping its owned process handle remains
        // a final cleanup path if Windows reports a transient kill failure.
        drop(process_job.take());
        let _ = child.start_kill();
        drop(child);
        return Err(ManagedProcessError::Spawn(error));
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ManagedProcessError::ReadOutput(io::Error::other("stdout was not piped")))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ManagedProcessError::ReadOutput(io::Error::other("stderr was not piped")))?;

    let (overflow_tx, mut overflow_rx) = mpsc::channel(2);
    let stdout_task = tokio::spawn(read_bounded(
        stdout,
        output_policy.stdout_limit,
        OutputStream::Stdout,
        overflow_tx.clone(),
        output_policy.overflow,
        output_tx.clone(),
    ));
    let stderr_task = tokio::spawn(read_bounded(
        stderr,
        output_policy.stderr_limit,
        OutputStream::Stderr,
        overflow_tx,
        output_policy.overflow,
        output_tx,
    ));
    let status_task = match (status_reader, status_ack_writer, &sandbox) {
        #[cfg(target_os = "linux")]
        (Some(reader), Some(ack_writer), SandboxRequest::Required(spec))
            if spec.linux_protected_mount_view =>
        {
            Some(tokio::spawn(read_bubblewrap_status_with_ack(
                reader, ack_writer,
            )))
        }
        (Some(reader), _, _) => Some(tokio::spawn(read_status(reader))),
        (None, _, _) => None,
    };
    let stdin_task = match &stdin {
        StdinPolicy::Null => None,
        StdinPolicy::Bytes(bytes) => child.stdin.take().map(|mut stdin| {
            let bytes = bytes.clone();
            tokio::spawn(async move {
                let result = stdin.write_all(&bytes).await;
                drop(stdin);
                result
            })
        }),
    };
    let started = Instant::now();

    let (exit_status, termination, cleanup) = wait_for_child(
        &mut child,
        &cancellation,
        process_timeout,
        &mut overflow_rx,
        output_policy.overflow,
        #[cfg(windows)]
        process_job.as_ref(),
    )
    .await?;
    // A root process may exit while descendants remain. Closing this
    // kill-on-close Job before joining pipes terminates them and releases
    // inherited writers.
    #[cfg(windows)]
    drop(process_job.take());
    let stdout = join_output(stdout_task).await?;
    let stderr = join_output(stderr_task).await?;
    if let Some(task) = stdin_task {
        if let Err(error) = tokio::time::timeout(TERMINATION_GRACE, task).await {
            tracing::debug!("stdin-drain task did not finish in grace period: {}", error);
        }
    }

    let sandbox_status = if let Some(task) = status_task {
        match tokio::time::timeout(STATUS_READ_TIMEOUT, task).await {
            Ok(Ok(result)) => Some(result.map_err(|error| {
                ManagedProcessError::SandboxFailed(format!(
                    "sandbox status channel read failed: {error}"
                ))
            })?),
            Ok(Err(error)) => {
                return Err(ManagedProcessError::SandboxFailed(format!(
                    "sandbox status reader task failed: {error}"
                )));
            }
            Err(_) => {
                return Err(ManagedProcessError::SandboxFailed(
                    "sandbox status channel did not close".to_string(),
                ));
            }
        }
    } else {
        None
    };
    let sandbox =
        interpret_sandbox_status_for_termination(sandbox_status.as_deref(), &sandbox, termination)?;
    drop(sandbox_scratch);

    Ok(ManagedProcessResult {
        exit_status,
        stdout,
        stderr,
        duration: started.elapsed(),
        termination,
        sandbox,
        cleanup,
    })
}

#[cfg(all(windows, feature = "windows-sandbox-test-support"))]
async fn run_windows_test_restricted(
    request: ManagedProcessRequest,
    output_tx: Option<mpsc::Sender<ManagedProcessOutputChunk>>,
) -> Result<ManagedProcessResult, ManagedProcessError> {
    run_windows_test_restricted_inner(request, output_tx, false).await
}

#[cfg(all(windows, feature = "windows-sandbox-test-support"))]
#[cfg(test)]
async fn run_windows_test_restricted_forensic(
    request: ManagedProcessRequest,
) -> Result<ManagedProcessResult, ManagedProcessError> {
    run_windows_test_restricted_inner(request, None, true).await
}

#[cfg(all(windows, feature = "windows-sandbox-test-support"))]
async fn run_windows_test_restricted_inner(
    request: ManagedProcessRequest,
    output_tx: Option<mpsc::Sender<ManagedProcessOutputChunk>>,
    forensic_populated_deny_roots: bool,
) -> Result<ManagedProcessResult, ManagedProcessError> {
    use std::os::windows::ffi::OsStrExt;

    // The AppContainer cannot reach runner-user TEMP without changing the
    // user's profile ACLs. This reserved test-only path requests
    // a fresh projection under the package profile's own local TEMP instead.
    let profile_temp_projection = Path::new(r"C:\__codegg_test_profile_temp__");

    let ManagedProcessRequest {
        executable,
        argv,
        raw_command,
        cwd,
        environment_policy,
        stdin,
        timeout: process_timeout,
        cancellation,
        output_policy,
        sandbox,
        provenance,
        execution_authorization: _execution_authorization,
        // The restricted profile's own fields. This
        // launcher is the test-only AppContainer path, so it has no
        // admission authority of its own and never reads them.
        process_admission: _process_admission,
        process_kind: _process_kind,
        required_sandbox_profile: _required_sandbox_profile,
        required_network_intent: _required_network_intent,
    } = request;
    if executable.is_empty() {
        return Err(ManagedProcessError::EmptyArgv);
    }
    if cancellation.is_cancelled() {
        return Err(ManagedProcessError::CancelledBeforeSpawn);
    }
    if raw_command.is_some()
        || executable.to_string_lossy().contains('\0')
        || argv.iter().any(|arg| arg.to_string_lossy().contains('\0'))
    {
        return Err(ManagedProcessError::InvalidArgument(
            "restricted AppContainer launch requires NUL-free argv without raw shell text".into(),
        ));
    }
    let SandboxRequest::Required(spec) = sandbox else {
        return Err(ManagedProcessError::SandboxFailed(
            "test-only restricted launcher requires an explicit sandbox specification".into(),
        ));
    };
    let encoded_spec = serde_json::to_vec(&spec)
        .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?;
    if encoded_spec.len() > MAX_SANDBOX_SPEC_BYTES {
        return Err(ManagedProcessError::SandboxFailed(
            "restricted sandbox specification exceeds 64 KiB".into(),
        ));
    }
    let requested_args = spec
        .args
        .iter()
        .map(|value| OsString::from(value.as_str()))
        .collect::<Vec<_>>();
    if spec.target.as_os_str() != Path::new(&executable).as_os_str()
        || requested_args != argv
        || !spec.target.is_absolute()
        || !cwd.is_absolute()
        || cwd.as_os_str().encode_wide().any(|unit| unit == 0)
    {
        return Err(ManagedProcessError::SandboxFailed(
            "restricted launch executable, argv, and cwd must match the immutable request".into(),
        ));
    }

    let started = Instant::now();
    let mut acl_leases = Vec::new();
    let mut roots =
        std::collections::BTreeMap::<String, (PathBuf, windows_acl_lease::LeaseAccess)>::new();
    for (path, access) in spec
        .read_paths
        .iter()
        .map(|path| (path.clone(), windows_acl_lease::LeaseAccess::Read))
        .chain(
            spec.write_paths
                .iter()
                .map(|path| (path.clone(), windows_acl_lease::LeaseAccess::ReadWrite)),
        )
        .chain(
            spec.deny_paths
                .iter()
                .map(|path| (path.clone(), windows_acl_lease::LeaseAccess::Deny)),
        )
    {
        if path == profile_temp_projection {
            continue;
        }
        windows_acl_lease::validate_input_directory(&path).map_err(|error| {
            ManagedProcessError::SandboxFailed(format!(
                "ACL lease root is unavailable or unsupported: {error}"
            ))
        })?;
        if !forensic_populated_deny_roots {
            windows_acl_lease::validate_empty_lease_root(&path).map_err(|error| {
                ManagedProcessError::SandboxFailed(format!(
                    "ACL lease root is unavailable or populated: {error}"
                ))
            })?;
        }
        let canonical = std::fs::canonicalize(&path).map_err(|error| {
            ManagedProcessError::SandboxFailed(format!("ACL lease root is unavailable: {error}"))
        })?;
        let key = canonical.to_string_lossy().to_lowercase();
        roots
            .entry(key)
            .and_modify(|(_, current)| {
                if access == windows_acl_lease::LeaseAccess::Deny
                    || (*current != windows_acl_lease::LeaseAccess::Deny
                        && access == windows_acl_lease::LeaseAccess::ReadWrite)
                {
                    *current = access;
                }
            })
            .or_insert((canonical, access));
    }
    let daemon_paths = codegg_client::LocalDaemonPaths::resolve();
    daemon_paths.ensure_root().map_err(|error| {
        ManagedProcessError::Spawn(std::io::Error::new(
            error.kind(),
            format!("prepare daemon-owned ACL journal root: {error}"),
        ))
    })?;
    #[cfg(test)]
    if forensic_populated_deny_roots {
        eprintln!("C013 stage: daemon journal root ready");
    }
    let journal_root = daemon_paths.root.join("sandbox").join("acl-leases");
    let conflicts = windows_acl_lease::recover_all(&journal_root).map_err(|error| {
        ManagedProcessError::Spawn(std::io::Error::new(
            error.kind(),
            format!("recover Windows ACL lease journal: {error}"),
        ))
    })?;
    #[cfg(test)]
    if forensic_populated_deny_roots {
        eprintln!("C013 stage: existing ACL journals recovered");
    }
    if !conflicts.is_empty() {
        return Err(ManagedProcessError::SandboxFailed(format!(
            "{} stale Windows ACL lease journal(s) need operator inspection",
            conflicts.len()
        )));
    }
    let profile = windows::WindowsAppContainerProfile::create().map_err(|error| {
        ManagedProcessError::Spawn(std::io::Error::new(
            error.kind(),
            format!("create restricted AppContainer profile: {error}"),
        ))
    })?;
    #[cfg(test)]
    if forensic_populated_deny_roots {
        eprintln!("C013 stage: AppContainer profile created");
    }
    let local_app_data = profile.local_app_data_path().map_err(|error| {
        ManagedProcessError::Spawn(std::io::Error::new(
            error.kind(),
            format!("resolve AppContainer local application data: {error}"),
        ))
    })?;
    let temporary_directory = local_app_data.join("Temp");
    std::fs::create_dir_all(&temporary_directory).map_err(|error| {
        ManagedProcessError::Spawn(std::io::Error::new(
            error.kind(),
            format!("create AppContainer temporary directory: {error}"),
        ))
    })?;
    if cwd == profile_temp_projection {
        windows_acl_lease::validate_empty_lease_root(&temporary_directory).map_err(|error| {
            ManagedProcessError::SandboxFailed(format!(
                "AppContainer profile projection root is unavailable or populated: {error}"
            ))
        })?;
        let canonical = std::fs::canonicalize(&temporary_directory).map_err(|error| {
            ManagedProcessError::SandboxFailed(format!(
                "canonicalize AppContainer profile projection root: {error}"
            ))
        })?;
        roots.insert(
            canonical.to_string_lossy().to_lowercase(),
            (canonical, windows_acl_lease::LeaseAccess::ReadWrite),
        );
    }
    let lease_run_id = format!("{}:{}", provenance.job_id, provenance.attempt_id);
    for (path, access) in roots.into_values() {
        acl_leases.push(
            windows_acl_lease::WindowsAclLease::acquire(
                &path,
                &journal_root,
                &lease_run_id,
                profile.sid(),
                access,
            )
            .map_err(|error| {
                ManagedProcessError::Spawn(std::io::Error::new(
                    error.kind(),
                    format!(
                        "acquire {access:?} Windows ACL lease for {}: {error}",
                        path.display()
                    ),
                ))
            })?,
        );
        #[cfg(test)]
        if forensic_populated_deny_roots {
            eprintln!(
                "C013 stage: {:?} ACL lease applied to {}",
                access,
                path.display()
            );
        }
    }
    #[cfg(test)]
    if forensic_populated_deny_roots {
        for path in spec
            .write_paths
            .iter()
            .chain(spec.deny_paths.iter())
            .take(8)
        {
            if spec.deny_paths.contains(path) {
                let child_created_after_lease = path.join("created-after-lease.txt");
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&child_created_after_lease)
                    .and_then(|mut file| {
                        use std::io::Write;
                        file.write_all(b"synthetic-c013-created-after-lease")
                    })
                    .map_err(ManagedProcessError::Spawn)?;
            }
            windows_acl_lease::forensic_tree_snapshots(path, 64)
                .map_err(ManagedProcessError::Spawn)?
                .into_iter()
                .for_each(|snapshot| eprintln!("C013 post-lease object: {snapshot}"));
        }
        eprintln!("C013 stage: post-lease object snapshots complete");
    }
    #[cfg(test)]
    if forensic_populated_deny_roots {
        eprintln!("C013 stage: AppContainer temp directory ready");
    }
    let mut environment = environment_policy.entries();
    provenance.apply_environment(&mut environment);
    if cwd == profile_temp_projection {
        environment.insert(
            "CODEGG_C014_PROJECTION".into(),
            temporary_directory.as_os_str().to_owned(),
        );
    }
    let launch_cwd = if cwd == profile_temp_projection {
        // Keep the shell's startup directory on the already-readable OS
        // runtime. The launch addresses the granted projection by its
        // explicit path; it separately qualifies a staged projection as cwd.
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .expect("SystemRoot is set")
            .join("System32")
    } else {
        cwd.clone()
    };
    let mut environment_block = windows_environment_block(
        environment,
        &launch_cwd,
        &local_app_data,
        &temporary_directory,
    )?;
    let mut child = windows::WindowsTestRestrictedProcess::launch(
        &spec.target,
        &requested_args,
        &profile,
        &launch_cwd,
        &mut environment_block,
        &cancellation,
    )
    .map_err(|error| {
        ManagedProcessError::Spawn(std::io::Error::new(
            error.kind(),
            format!("launch restricted AppContainer child: {error}"),
        ))
    })?;
    #[cfg(test)]
    if forensic_populated_deny_roots {
        eprintln!("C013 stage: restricted child created");
    }
    let job_verified = child.job_established();
    if !job_verified {
        let _ = child.terminate(1);
        let _ = child.wait().await;
        child.close_job();
        return Err(ManagedProcessError::Spawn(io::Error::other(
            "restricted child Job membership verification failed",
        )));
    }

    // The status pipe is private to the service. The target cannot forge its
    // contents through stdout/stderr, and this fixture reports SetupError so
    // the test-only ACL lease proof cannot be mistaken for production Enforced.
    let status_text =
        "debug-only AppContainer token, Job, and disposable ACL leases verified; production filesystem rights remain unqualified";
    let status_bytes =
        crate::security::sandbox::encode_sandbox_status(SandboxLaunchOutcome::SetupError {
            reason: status_text.to_string(),
        })
        .map_err(ManagedProcessError::SandboxFailed)?;
    if status_bytes.len() > MAX_SANDBOX_STATUS_BYTES {
        return Err(ManagedProcessError::SandboxFailed(
            "restricted launch status exceeded its private channel bound".into(),
        ));
    }
    let (status_reader, mut status_writer) = windows::create_test_status_pipe()
        .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?;
    status_writer
        .write_all(&status_bytes)
        .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?;
    drop(status_writer);

    let (overflow_tx, mut overflow_rx) = mpsc::channel(2);
    let stdout_task = tokio::spawn(read_bounded(
        child.stdout.take().expect("stdout pipe is present"),
        output_policy.stdout_limit,
        OutputStream::Stdout,
        overflow_tx.clone(),
        output_policy.overflow,
        output_tx.clone(),
    ));
    let stderr_task = tokio::spawn(read_bounded(
        child.stderr.take().expect("stderr pipe is present"),
        output_policy.stderr_limit,
        OutputStream::Stderr,
        overflow_tx,
        output_policy.overflow,
        output_tx,
    ));
    let status_task = tokio::spawn(read_status(status_reader));
    let stdin_task = match stdin {
        StdinPolicy::Null => {
            child.stdin.take();
            None
        }
        StdinPolicy::Bytes(bytes) => child.stdin.take().map(|mut writer| {
            tokio::spawn(async move {
                let result = writer.write_all(&bytes).await;
                drop(writer);
                result
            })
        }),
    };
    let (exit_status, termination, mut cleanup) = wait_for_test_restricted_child(
        &child,
        &cancellation,
        process_timeout,
        &mut overflow_rx,
        output_policy.overflow,
    )
    .await?;
    cleanup.job_object_established = true;
    child.close_job();
    drop(child.stdin.take());

    let stdout = join_output(stdout_task).await?;
    let stderr = join_output(stderr_task).await?;
    if let Some(task) = stdin_task {
        if let Err(error) = tokio::time::timeout(TERMINATION_GRACE, task).await {
            tracing::debug!(
                "restricted stdin task did not finish in grace period: {}",
                error
            );
        }
    }
    let status = tokio::time::timeout(STATUS_READ_TIMEOUT, status_task)
        .await
        .map_err(|_| {
            ManagedProcessError::SandboxFailed("private status channel did not close".into())
        })?
        .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?
        .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?;
    let status = decode_sandbox_status(&status).map_err(ManagedProcessError::SandboxFailed)?;
    let SandboxLaunchOutcome::SetupError { reason } = status else {
        return Err(ManagedProcessError::SandboxFailed(
            "test-only status channel reported an unexpected enforcement outcome".into(),
        ));
    };
    for lease in acl_leases.into_iter().rev() {
        lease
            .release()
            .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?;
    }
    drop(profile);

    Ok(ManagedProcessResult {
        exit_status,
        stdout,
        stderr,
        duration: started.elapsed(),
        termination,
        sandbox: SandboxExecutionOutcome::TestOnlyAppContainer {
            token_verified: true,
            job_verified,
            status: reason,
        },
        cleanup,
    })
}

#[cfg(all(windows, feature = "windows-sandbox-test-support"))]
fn windows_environment_block(
    environment: BTreeMap<OsString, OsString>,
    cwd: &Path,
    local_app_data: &Path,
    temporary_directory: &Path,
) -> Result<Vec<u16>, ManagedProcessError> {
    use std::os::windows::ffi::OsStrExt;
    let mut environment = environment;
    // AppContainer process creation needs the package-local profile paths to
    // build its isolated environment. Never pass the host user's profile or
    // temporary directories through this restricted launch path.
    environment.insert("LOCALAPPDATA".into(), local_app_data.as_os_str().to_owned());
    environment.insert("TEMP".into(), temporary_directory.as_os_str().to_owned());
    environment.insert("TMP".into(), temporary_directory.as_os_str().to_owned());
    let mut environment = environment.into_iter().collect::<Vec<_>>();
    environment.sort_by_key(|(name, _)| name.to_string_lossy().to_ascii_uppercase());
    let mut block = Vec::new();

    // A supplied Windows environment block does not inherit the special
    // per-drive current-directory entries from the parent. Preserve those
    // entries because CreateProcessW and child libraries use them when
    // resolving drive-relative paths. Override the requested working drive
    // so it agrees with lpCurrentDirectory.
    let mut drive_directories = windows::inherited_drive_directories()
        .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?;
    let cwd_wide = cwd.as_os_str().encode_wide().collect::<Vec<_>>();
    let drive = cwd_wide.first().copied();
    if cwd_wide.len() >= 3
        && cwd_wide[1] == b':' as u16
        && (cwd_wide[2] == b'\\' as u16 || cwd_wide[2] == b'/' as u16)
        && drive.is_some_and(|drive| {
            (b'A' as u16..=b'Z' as u16).contains(&drive)
                || (b'a' as u16..=b'z' as u16).contains(&drive)
        })
    {
        let drive = drive.expect("validated drive letter");
        let drive = if (b'a' as u16..=b'z' as u16).contains(&drive) {
            drive - (b'a' - b'A') as u16
        } else {
            drive
        };
        let mut name = vec![b'=' as u16, drive, b':' as u16];
        drive_directories.retain(|(existing, _)| existing != &name);
        name.push(b'=' as u16);
        drive_directories.push((name, cwd_wide));
    }
    drive_directories.sort_by(|(left, _), (right, _)| left.cmp(right));
    for (name, value) in drive_directories {
        block.extend(name);
        block.extend(value);
        block.push(0);
    }

    for (name, value) in environment {
        if name
            .to_string_lossy()
            .chars()
            .any(|c| c == '=' || c == '\0')
            || value.to_string_lossy().contains('\0')
        {
            return Err(ManagedProcessError::SandboxFailed(
                "restricted launch environment contains an invalid name or value".into(),
            ));
        }
        block.extend(name.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    if block.len() == 1 {
        block.push(0);
    }
    Ok(block)
}

#[cfg(all(windows, feature = "windows-sandbox-test-support"))]
async fn wait_for_test_restricted_child(
    child: &windows::WindowsTestRestrictedProcess,
    cancellation: &CancellationToken,
    process_timeout: Option<Duration>,
    overflow_rx: &mut mpsc::Receiver<OutputStream>,
    overflow_policy: OverflowPolicy,
) -> Result<(ExitStatus, TerminationReason, CleanupDiagnostics), ManagedProcessError> {
    let timeout_future = async move {
        match process_timeout {
            Some(duration) => sleep(duration).await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::pin!(timeout_future);
    tokio::select! {
        status = child.wait() => Ok((status.map_err(ManagedProcessError::Wait)?, TerminationReason::Exited, CleanupDiagnostics::default())),
        _ = cancellation.cancelled() => {
            child.terminate(1).map_err(ManagedProcessError::Wait)?;
            let status = child.wait().await.map_err(ManagedProcessError::Wait)?;
            Ok((status, TerminationReason::Cancelled, CleanupDiagnostics { job_object_established: true, forced_signal_sent: true, ..CleanupDiagnostics::default() }))
        }
        _ = &mut timeout_future => {
            child.terminate(1).map_err(ManagedProcessError::Wait)?;
            let status = child.wait().await.map_err(ManagedProcessError::Wait)?;
            Ok((status, TerminationReason::TimedOut, CleanupDiagnostics { job_object_established: true, forced_signal_sent: true, ..CleanupDiagnostics::default() }))
        }
        stream = overflow_rx.recv(), if overflow_policy == OverflowPolicy::Terminate => {
            let stream = stream.unwrap_or(OutputStream::Stdout);
            child.terminate(1).map_err(ManagedProcessError::Wait)?;
            let status = child.wait().await.map_err(ManagedProcessError::Wait)?;
            Ok((status, TerminationReason::OutputLimitExceeded { stream }, CleanupDiagnostics { job_object_established: true, forced_signal_sent: true, ..CleanupDiagnostics::default() }))
        }
    }
}

type PreparedLaunchArgv = (
    Vec<OsString>,
    Option<tempfile::NamedTempFile>,
    Option<tokio::fs::File>,
    Option<SandboxStatusWriter>,
    Option<SandboxStatusWriter>,
    Option<SandboxStatusWriter>,
);

fn prepare_launch_argv(
    executable: &OsString,
    argv: &[OsString],
    _cwd: &Path,
    sandbox: &SandboxRequest,
    #[cfg(test)] helper_override: Option<&Path>,
) -> Result<PreparedLaunchArgv, ManagedProcessError> {
    let full_argv = std::iter::once(executable.clone())
        .chain(argv.iter().cloned())
        .collect::<Vec<_>>();
    match sandbox {
        SandboxRequest::Disabled => Ok((full_argv, None, None, None, None, None)),
        SandboxRequest::Required(spec) => {
            #[cfg(not(unix))]
            {
                let _ = spec;
                return Err(ManagedProcessError::SandboxFailed(
                    "sandbox helper is unavailable on this platform".to_string(),
                ));
            }
            #[cfg(all(unix, not(target_os = "linux")))]
            if spec.linux_protected_mount_view {
                return Err(ManagedProcessError::SandboxFailed(
                    "protected mount view is available only on Linux".into(),
                ));
            }
            #[cfg(unix)]
            {
                #[cfg(target_os = "linux")]
                {
                    use crate::security::sandbox::linux_launch::{
                        LinuxLaunchAdapter, LinuxLaunchPlan, LinuxLaunchRequest,
                        ProductionLinuxLaunchAdapter,
                    };
                    let launch_request = LinuxLaunchRequest::legacy_filesystem(spec);
                    match ProductionLinuxLaunchAdapter
                        .plan(&launch_request)
                        .map_err(|reason| {
                            ManagedProcessError::SandboxFailed(format!(
                                "invalid Linux launch request: {reason}"
                            ))
                        })? {
                        LinuxLaunchPlan::LegacyPrivateHelper
                        | LinuxLaunchPlan::ProtectedMountView
                        | LinuxLaunchPlan::ProtectedProcessIsolation => {}
                        LinuxLaunchPlan::EnhancedUnavailable { dimensions } => {
                            return Err(ManagedProcessError::SandboxFailed(format!(
                                "Linux launch dimensions unavailable: {}",
                                dimensions.join(", ")
                            )));
                        }
                    }
                }
                let helper = {
                    #[cfg(test)]
                    if let Some(helper) = helper_override {
                        helper.to_path_buf()
                    } else {
                        crate::security::sandbox::sandbox_helper_path()
                            .map_err(ManagedProcessError::SandboxFailed)?
                    }
                    #[cfg(not(test))]
                    {
                        crate::security::sandbox::sandbox_helper_path()
                            .map_err(ManagedProcessError::SandboxFailed)?
                    }
                };
                let mut file = tempfile::NamedTempFile::new()
                    .map_err(|e| ManagedProcessError::SandboxFailed(e.to_string()))?;
                let bytes = serde_json::to_vec(&spec)
                    .map_err(|e| ManagedProcessError::SandboxFailed(e.to_string()))?;
                if bytes.len() > MAX_SANDBOX_SPEC_BYTES {
                    return Err(ManagedProcessError::SandboxFailed(
                        "sandbox specification exceeds 64 KiB".to_string(),
                    ));
                }
                file.write_all(&bytes)
                    .map_err(|e| ManagedProcessError::SandboxFailed(e.to_string()))?;
                #[cfg(unix)]
                let (status_reader, status_writer, status_ack_reader, status_ack_writer) =
                    create_status_pipe(spec.linux_protected_mount_view)
                        .map_err(|error| ManagedProcessError::SandboxFailed(error.to_string()))?;
                Ok((
                    vec![
                        helper.into_os_string(),
                        OsString::from("--spec"),
                        file.path().as_os_str().to_os_string(),
                        OsString::from("--status-fd"),
                        OsString::from("3"),
                    ],
                    Some(file),
                    Some(status_reader),
                    Some(status_writer),
                    status_ack_reader,
                    status_ack_writer,
                ))
            }
        }
    }
}

const STATUS_READ_TIMEOUT: Duration = Duration::from_secs(1);

#[cfg(unix)]
#[allow(unsafe_code)]
fn create_status_pipe(
    with_ack: bool,
) -> io::Result<(tokio::fs::File, OwnedFd, Option<OwnedFd>, Option<OwnedFd>)> {
    fn make_pipe() -> io::Result<[OwnedFd; 2]> {
        let mut fds = [0_i32; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        for fd in fds {
            if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
                let error = io::Error::last_os_error();
                unsafe {
                    libc::close(fds[0]);
                    libc::close(fds[1]);
                }
                return Err(error);
            }
        }
        Ok(unsafe { [OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])] })
    }

    let [reader, writer] = make_pipe()?;
    let (ack_reader, ack_writer) = if with_ack {
        let [reader, writer] = make_pipe()?;
        (Some(reader), Some(writer))
    } else {
        (None, None)
    };
    Ok((
        tokio::fs::File::from_std(std::fs::File::from(reader)),
        writer,
        ack_reader,
        ack_writer,
    ))
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn configure_status_fds(
    command: &mut Command,
    source_status_fd: i32,
    source_ack_fd: Option<i32>,
    close_unapproved_fds: bool,
) {
    unsafe {
        command.pre_exec(move || {
            // Duplicate to temporary descriptors first so source fds 3 or 4
            // cannot be clobbered by the fixed descriptor assignment.
            let status_copy = libc::fcntl(source_status_fd, libc::F_DUPFD_CLOEXEC, 10);
            if status_copy < 0 {
                return Err(io::Error::last_os_error());
            }
            let ack_copy = if let Some(source_ack_fd) = source_ack_fd {
                let fd = libc::fcntl(source_ack_fd, libc::F_DUPFD_CLOEXEC, 10);
                if fd < 0 {
                    libc::close(status_copy);
                    return Err(io::Error::last_os_error());
                }
                Some(fd)
            } else {
                None
            };
            if libc::dup2(status_copy, crate::security::sandbox::SANDBOX_STATUS_FD) < 0 {
                libc::close(status_copy);
                if let Some(fd) = ack_copy {
                    libc::close(fd);
                }
                return Err(io::Error::last_os_error());
            }
            libc::close(status_copy);
            if let Some(fd) = ack_copy {
                if libc::dup2(fd, crate::security::sandbox::SANDBOX_ACK_FD) < 0 {
                    libc::close(fd);
                    return Err(io::Error::last_os_error());
                }
                libc::close(fd);
                if libc::fcntl(crate::security::sandbox::SANDBOX_ACK_FD, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::fcntl(
                crate::security::sandbox::SANDBOX_STATUS_FD,
                libc::F_SETFD,
                0,
            ) < 0
            {
                return Err(io::Error::last_os_error());
            }
            // Both channel descriptors now sit on their fixed numbers with
            // close-on-exec cleared, so the closure below cannot remove them
            // and the helper receives them by construction.
            if close_unapproved_fds {
                close_unapproved_fds_in_child()?;
            }
            Ok(())
        });
    }
}

/// Close every descriptor this launch does not hand to the helper.
///
/// Runs between `fork` and `exec`, so it stays async-signal-safe: it calls
/// `close_range`/`close`, allocates nothing, takes no lock, and never logs.
/// Failure aborts the spawn rather than continuing with a descriptor the
/// containment did not approve.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn close_unapproved_fds_in_child() -> io::Result<()> {
    for (first, last) in [(4_u32, 197_u32), (199_u32, u32::MAX)] {
        let result = unsafe { libc::syscall(libc::SYS_close_range, first, last, 0_u32) };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Close every descriptor this launch does not hand to the helper.
///
/// Darwin has neither `close_range(2)` nor `closefrom(3)`, so this is a scan
/// of the descriptor table bounded by the process's own `RLIMIT_NOFILE`.
/// `getdtablesize` is a `getrlimit` wrapper and `close` is a syscall; neither
/// allocates, takes a lock, or logs, so the `pre_exec` contract holds. The
/// scan starts at 4 because stdio is already set up on 0..=2 and the status
/// descriptor is already on its fixed number; the acknowledgment descriptor
/// is skipped explicitly so a mount-view launch keeps it.
#[cfg(all(unix, not(target_os = "linux")))]
#[allow(unsafe_code)]
fn close_unapproved_fds_in_child() -> io::Result<()> {
    let table = unsafe { libc::getdtablesize() };
    if table < 0 {
        return Err(io::Error::last_os_error());
    }
    for fd in 4..table {
        if fd == crate::security::sandbox::SANDBOX_STATUS_FD
            || fd == crate::security::sandbox::SANDBOX_ACK_FD
        {
            continue;
        }
        unsafe {
            libc::close(fd);
        }
    }
    Ok(())
}

async fn read_status(mut reader: tokio::fs::File) -> Result<Vec<u8>, io::Error> {
    let mut bytes = Vec::new();
    let mut limited = (&mut reader).take((MAX_SANDBOX_STATUS_BYTES + 1) as u64);
    limited.read_to_end(&mut bytes).await?;
    if bytes.len() > MAX_SANDBOX_STATUS_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "sandbox status stream exceeds 16 KiB",
        ));
    }
    Ok(bytes)
}

/// One complete line of a mount-view status stream. The stream has two writers
/// in sequence: the trusted helper, then Bubblewrap.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MountViewStatusLine {
    Helper,
    ChildReceipt,
    /// Neither writer's: the stream is refused rather than scanned further.
    Foreign,
}

#[cfg(any(target_os = "linux", test))]
fn classify_mount_view_status_line(line: &[u8]) -> Result<MountViewStatusLine, String> {
    if parse_helper_status_record(line)?.is_some() {
        return Ok(MountViewStatusLine::Helper);
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
        return Ok(MountViewStatusLine::Foreign);
    };
    let child = value
        .as_object()
        .and_then(|object| object.get("child-pid"))
        .and_then(|pid| pid.as_u64())
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid != 0);
    Ok(if child.is_some() {
        MountViewStatusLine::ChildReceipt
    } else {
        MountViewStatusLine::Foreign
    })
}

/// Parse one complete line as a helper-authored scope record.
///
/// `Ok(None)` means the line is not one. A key with an unusable value is an
/// error rather than a line to skip: silently dropping the ABI is the discard
/// this record exists to end.
#[cfg(any(target_os = "linux", test))]
fn parse_helper_status_record(line: &[u8]) -> Result<Option<u32>, String> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
        return Ok(None);
    };
    let Some(recorded) = value
        .as_object()
        .and_then(|object| object.get(crate::security::sandbox::PROCESS_SCOPE_ABI_RECORD))
    else {
        return Ok(None);
    };
    recorded
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value != 0)
        .map(Some)
        .ok_or_else(|| "the helper's process-scope ABI record carries no usable ABI".to_string())
}

/// Split the trusted helper's records off the front of a status stream.
///
/// They are a prefix, and the remainder is exactly Bubblewrap's stream —
/// including the framed setup error the helper writes when its `exec` fails.
/// Stripping them keeps one decoder for one producer and keeps that failure
/// reason readable.
#[cfg(any(target_os = "linux", test))]
fn split_helper_status(bytes: &[u8]) -> Result<(Option<u32>, &[u8]), String> {
    let mut rest = bytes;
    let mut process_scope_abi = None;
    while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
        let Some(recorded) = parse_helper_status_record(&rest[..=end])? else {
            break;
        };
        if process_scope_abi.is_some() {
            return Err("the helper reported its process-scope ABI more than once".to_string());
        }
        process_scope_abi = Some(recorded);
        rest = &rest[end + 1..];
    }
    Ok((process_scope_abi, rest))
}

#[cfg(all(unix, any(target_os = "linux", test)))]
async fn read_bubblewrap_status_with_ack(
    mut reader: tokio::fs::File,
    ack_writer: OwnedFd,
) -> Result<Vec<u8>, io::Error> {
    let mut bytes = Vec::new();
    let mut line_start = 0;
    let mut receipt = false;
    // Bubblewrap blocks the target on `--block-fd` until this acknowledgment,
    // and the helper's record comes first. Refusing a line instead of reading
    // it would leave Bubblewrap blocked forever: a hang, not a refusal.
    while bytes.len() < MAX_SANDBOX_STATUS_BYTES {
        let mut byte = [0_u8; 1];
        if reader.read(&mut byte).await? == 0 {
            break;
        }
        bytes.push(byte[0]);
        if byte[0] != b'\n' {
            continue;
        }
        match classify_mount_view_status_line(&bytes[line_start..])
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?
        {
            MountViewStatusLine::ChildReceipt => {
                receipt = true;
                break;
            }
            MountViewStatusLine::Helper => line_start = bytes.len(),
            MountViewStatusLine::Foreign => break,
        }
    }
    // A stream that filled the bound before a receipt keeps its unacknowledged
    // state: the target stays blocked and the caller refuses the truncation.
    if !receipt && bytes.len() >= MAX_SANDBOX_STATUS_BYTES {
        drop(ack_writer);
        return Ok(bytes);
    }

    let mut ack_error = None;
    if receipt {
        let mut writer = tokio::fs::File::from_std(std::fs::File::from(ack_writer));
        if let Err(error) = writer.write_all(&[0xA5]).await {
            ack_error = Some(error);
        } else if let Err(error) = writer.flush().await {
            ack_error = Some(error);
        }
    } else {
        drop(ack_writer);
    }

    let remaining = (MAX_SANDBOX_STATUS_BYTES + 1).saturating_sub(bytes.len());
    let mut tail = Vec::new();
    reader.take(remaining as u64).read_to_end(&mut tail).await?;
    bytes.extend_from_slice(&tail);
    if bytes.len() > MAX_SANDBOX_STATUS_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "sandbox status stream exceeds 16 KiB",
        ));
    }
    if let Some(error) = ack_error {
        return Err(io::Error::new(
            error.kind(),
            format!(
                "Bubblewrap setup ACK failed: {error}; status stream: {}",
                String::from_utf8_lossy(&bytes)
            ),
        ));
    }
    Ok(bytes)
}

#[cfg(all(unix, any(target_os = "linux", test)))]
async fn await_bubblewrap_ready(
    mut reader: tokio::fs::File,
    ack_writer: OwnedFd,
) -> Result<(tokio::fs::File, Vec<u8>), io::Error> {
    let mut bytes = Vec::new();
    let mut line_start = 0;
    loop {
        if bytes.len() >= MAX_SANDBOX_STATUS_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Bubblewrap setup receipt exceeds the status bound",
            ));
        }
        let mut byte = [0_u8; 1];
        if reader.read(&mut byte).await? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Bubblewrap closed status before setup receipt",
            ));
        }
        bytes.push(byte[0]);
        if byte[0] != b'\n' {
            continue;
        }
        match classify_mount_view_status_line(&bytes[line_start..])
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?
        {
            MountViewStatusLine::ChildReceipt => break,
            MountViewStatusLine::Helper => line_start = bytes.len(),
            MountViewStatusLine::Foreign => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Bubblewrap setup receipt did not identify its child",
                ))
            }
        }
    }
    // Only Bubblewrap's own records are handed to the terminal decode.
    let receipt = bytes[line_start..].to_vec();
    let observed = decode_bubblewrap_json_status(&receipt)
        .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?;
    if observed.exit_code_reported {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Bubblewrap reported target exit before the setup acknowledgment",
        ));
    }

    let mut writer = tokio::fs::File::from_std(std::fs::File::from(ack_writer));
    writer.write_all(&[0xA5]).await?;
    writer.flush().await?;
    Ok((reader, receipt))
}

#[cfg(target_os = "linux")]
async fn read_bubblewrap_terminal_status(
    reader: tokio::fs::File,
    mut bytes: Vec<u8>,
) -> Result<(), String> {
    let remaining = (MAX_SANDBOX_STATUS_BYTES + 1).saturating_sub(bytes.len());
    let mut tail = Vec::new();
    reader
        .take(remaining as u64)
        .read_to_end(&mut tail)
        .await
        .map_err(|error| format!("read Bubblewrap terminal status: {error}"))?;
    bytes.extend_from_slice(&tail);
    if bytes.len() > MAX_SANDBOX_STATUS_BYTES {
        return Err("Bubblewrap terminal status exceeds 16 KiB".into());
    }
    let observed = decode_bubblewrap_json_status(&bytes)?;
    if !observed.exit_code_reported {
        return Err("Bubblewrap closed without a terminal child status".into());
    }
    Ok(())
}

async fn read_bounded<R>(
    mut reader: R,
    cap: usize,
    stream: OutputStream,
    overflow_tx: mpsc::Sender<OutputStream>,
    overflow_policy: OverflowPolicy,
    output_tx: Option<mpsc::Sender<ManagedProcessOutputChunk>>,
) -> Result<BoundedOutput, io::Error>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut output = BoundedOutput::with_capacity(cap);
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            return Ok(output);
        }
        if let Some(output_tx) = output_tx.as_ref() {
            let stream_len = cap.saturating_sub(output.total_bytes).min(read);
            if stream_len > 0 {
                let chunk = ManagedProcessOutputChunk {
                    stream,
                    bytes: buffer[..stream_len].to_vec(),
                };
                if output_tx.try_send(chunk).is_err() {
                    tracing::debug!(?stream, "managed process output chunk dropped");
                }
            }
        }
        let was_truncated = output.is_truncated();
        output.append(&buffer[..read], cap);
        if !was_truncated && output.is_truncated() && overflow_policy == OverflowPolicy::Terminate {
            // Cap enforcement does not depend on this send; termination is
            // driven by the truncated flag. Log drops for observability.
            if overflow_tx.try_send(stream).is_err() {
                tracing::debug!("output-cap overflow notice dropped (no receiver)");
            }
        }
    }
}

async fn join_output(
    task: tokio::task::JoinHandle<Result<BoundedOutput, io::Error>>,
) -> Result<BoundedOutput, ManagedProcessError> {
    // The child has already exited, so its pipes are at EOF and this join
    // completes immediately — unless a surviving descendant inherited the
    // write end and is still holding it open. That is reachable: the group
    // kill covers processes that stayed in the session, but a descendant that
    // called `setsid` escapes it and can keep the pipe open indefinitely.
    // An unbounded join there hangs the caller forever, which surfaced as a
    // tool stuck on "waiting for command/tool output..." with no error at all.
    // Bound the join and abort the reader instead; whatever the reader already
    // pushed onto the bounded output channel has been delivered to the consumer.
    match tokio::time::timeout(TERMINATION_GRACE, task).await {
        Ok(Ok(Ok(output))) => Ok(output),
        Ok(Ok(Err(error))) => Err(ManagedProcessError::ReadOutput(error)),
        Ok(Err(error)) => Err(ManagedProcessError::OutputReaderTask(error.to_string())),
        Err(_) => Err(ManagedProcessError::ReadOutput(io::Error::other(
            "output reader did not reach EOF after the process exited \
             (a surviving descendant still holds the pipe open)",
        ))),
    }
}

async fn wait_for_child(
    child: &mut Child,
    cancellation: &CancellationToken,
    process_timeout: Option<Duration>,
    overflow_rx: &mut mpsc::Receiver<OutputStream>,
    overflow_policy: OverflowPolicy,
    #[cfg(windows)] process_job: Option<&windows::WindowsJob>,
) -> Result<(ExitStatus, TerminationReason, CleanupDiagnostics), ManagedProcessError> {
    let timeout_future = async move {
        match process_timeout {
            Some(duration) => sleep(duration).await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::pin!(timeout_future);

    tokio::select! {
        status = child.wait() => {
            status
                .map(|status| {
                    // The reader truncates on its first chunk and queues the
                    // overflow notice, so an overflow and the child's exit
                    // routinely become ready in the same poll. `select!` picks
                    // randomly when that happens, and the loser branch is
                    // dropped, so `terminate_on_overflow` could report the
                    // exit instead of the overflow that policy says to act on.
                    // Drain the notice here so the queued signal always wins
                    // over the coincident exit.
                    let overflow = match overflow_policy {
                        OverflowPolicy::Terminate => overflow_rx.try_recv().ok(),
                        OverflowPolicy::ContinueDrain => None,
                    };
                    let cleanup = CleanupDiagnostics::default();
                    #[cfg(windows)]
                    let cleanup = {
                        let mut cleanup = cleanup;
                        cleanup.job_object_established = process_job.is_some();
                        cleanup
                    };
                    let termination = match overflow {
                        Some(stream) => TerminationReason::OutputLimitExceeded { stream },
                        None => TerminationReason::Exited,
                    };
                    (status, termination, cleanup)
                })
                .map_err(ManagedProcessError::Wait)
        }
        _ = cancellation.cancelled() => {
            let (status, cleanup) = terminate_child(
                child,
                #[cfg(windows)]
                process_job,
            ).await.map_err(ManagedProcessError::Wait)?;
            Ok((status, TerminationReason::Cancelled, cleanup))
        }
        _ = &mut timeout_future => {
            let (status, cleanup) = terminate_child(
                child,
                #[cfg(windows)]
                process_job,
            ).await.map_err(ManagedProcessError::Wait)?;
            Ok((status, TerminationReason::TimedOut, cleanup))
        }
        stream = overflow_rx.recv(), if overflow_policy == OverflowPolicy::Terminate => {
            let stream = stream.unwrap_or(OutputStream::Stdout);
            let (status, cleanup) = terminate_child(
                child,
                #[cfg(windows)]
                process_job,
            ).await.map_err(ManagedProcessError::Wait)?;
            Ok((status, TerminationReason::OutputLimitExceeded { stream }, cleanup))
        }
    }
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn configure_process_session(command: &mut Command) {
    // A new session makes the child the process-group leader. This lets
    // timeout and cancellation cleanup reach descendants without signaling
    // unrelated scheduler or daemon processes.
    unsafe {
        command.pre_exec(|| {
            setsid().map_err(|error| io::Error::other(format!("setsid failed: {error}")))?;
            Ok(())
        });
    }
}

#[cfg(not(unix))]
fn configure_process_session(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command
            .as_std_mut()
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_SUSPENDED);
    }
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(unix)]
#[allow(unsafe_code)]
async fn terminate_child(child: &mut Child) -> io::Result<(ExitStatus, CleanupDiagnostics)> {
    let pid = child.id();
    let mut cleanup = CleanupDiagnostics {
        process_group_established: pid.is_some(),
        ..CleanupDiagnostics::default()
    };
    if let Some(pid) = pid {
        signal_process_group(pid, libc::SIGTERM, &mut cleanup);
        let waited = tokio::time::timeout(TERMINATION_GRACE, child.wait()).await;
        if let Ok(status) = waited {
            // The direct child can exit while descendants keep the session
            // alive. Always complete the grace interval and issue the forced
            // group signal before returning from cancellation/timeout.
            sleep(TERMINATION_GRACE).await;
            signal_process_group(pid, libc::SIGKILL, &mut cleanup);
            return status.map(|status| (status, cleanup));
        }
        signal_process_group(pid, libc::SIGKILL, &mut cleanup);
    } else {
        child.start_kill()?;
    }
    child.wait().await.map(|status| (status, cleanup))
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn signal_process_group(pid: u32, signal: libc::c_int, cleanup: &mut CleanupDiagnostics) {
    let pid = pid as libc::pid_t;
    let group = unsafe { libc::getpgid(pid) };
    if group == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
        // The session leader may already have exited while its descendants
        // keep the process group alive. The group was established by the
        // successful setsid pre-exec hook, so the retained PGID remains a
        // safe cleanup target; do not mistake a missing leader for a missing
        // process group.
        let result = unsafe { libc::kill(-pid, signal) };
        if result == 0 {
            if signal == libc::SIGTERM {
                cleanup.graceful_signal_sent = true;
            } else {
                cleanup.forced_signal_sent = true;
            }
        }
        return;
    }
    if group != pid {
        cleanup.errors.push(format!(
            "refused process-group signal: child pgid {group} did not match child pid {pid}"
        ));
        return;
    }
    let result = unsafe { libc::kill(-pid, signal) };
    if result == 0 {
        if signal == libc::SIGTERM {
            cleanup.graceful_signal_sent = true;
        } else {
            cleanup.forced_signal_sent = true;
        }
    } else if io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
        cleanup.errors.push(format!(
            "process-group signal {signal} failed: {}",
            io::Error::last_os_error()
        ));
    }
}

#[cfg(not(unix))]
async fn terminate_child(
    child: &mut Child,
    #[cfg(windows)] process_job: Option<&windows::WindowsJob>,
) -> io::Result<(ExitStatus, CleanupDiagnostics)> {
    #[cfg(windows)]
    let cleanup = if let Some(job) = process_job {
        job.terminate(1)?;
        CleanupDiagnostics {
            job_object_established: true,
            forced_signal_sent: true,
            ..CleanupDiagnostics::default()
        }
    } else {
        child.kill().await?;
        CleanupDiagnostics::default()
    };
    #[cfg(not(windows))]
    let cleanup = {
        child.kill().await?;
        CleanupDiagnostics::default()
    };
    child.wait().await.map(|status| (status, cleanup))
}

#[cfg(test)]
fn interpret_sandbox_status(
    status_bytes: Option<&[u8]>,
    sandbox: &SandboxRequest,
) -> Result<SandboxExecutionOutcome, ManagedProcessError> {
    interpret_sandbox_status_for_termination(status_bytes, sandbox, TerminationReason::Exited)
}

fn interpret_sandbox_status_for_termination(
    status_bytes: Option<&[u8]>,
    sandbox: &SandboxRequest,
    termination: TerminationReason,
) -> Result<SandboxExecutionOutcome, ManagedProcessError> {
    #[cfg(not(target_os = "linux"))]
    let _ = termination;
    if matches!(sandbox, SandboxRequest::Disabled) {
        return Ok(SandboxExecutionOutcome::Disabled);
    }
    let status = status_bytes.ok_or_else(|| {
        ManagedProcessError::SandboxFailed("sandbox status channel was not created".to_string())
    })?;
    #[cfg(target_os = "linux")]
    if let SandboxRequest::Required(spec) = sandbox {
        if spec.linux_protected_mount_view {
            return interpret_bubblewrap_status(status, spec, termination);
        }
    }
    let decoded = decode_sandbox_status(status).map_err(ManagedProcessError::SandboxFailed)?;
    #[cfg(target_os = "linux")]
    if let SandboxRequest::Required(spec) = sandbox {
        let request =
            crate::security::sandbox::linux_launch::LinuxLaunchRequest::legacy_filesystem(spec);
        crate::security::sandbox::linux_launch::observe_legacy_outcome(&request, &decoded)
            .map_err(ManagedProcessError::SandboxFailed)?;
    }
    // The helper's report must name the backend this route admits.
    #[cfg(target_os = "macos")]
    crate::security::sandbox::verify_reported_backend(
        crate::security::sandbox::LEGACY_HELPER_BACKEND,
        &decoded,
    )
    .map_err(ManagedProcessError::SandboxFailed)?;
    match decoded {
        SandboxLaunchOutcome::Enforced {
            backend,
            abi,
            guarantees,
            limits,
        } => Ok(SandboxExecutionOutcome::Enforced {
            backend,
            abi,
            // The legacy Landlock route scopes the filesystem and nothing
            // else, so its network boundary is truthfully unrestricted.
            network: codegg_core::approval::NetworkEnforcement::Unrestricted,
            guarantees,
            limits,
        }),
        // A helper that reports Unavailable under a `Required` request is a
        // genuine containment loss between decision and launch: stay
        // fail-closed rather than falling through to the degraded path.
        SandboxLaunchOutcome::Unavailable { reason } => Err(ManagedProcessError::SandboxFailed(
            format!("sandbox unavailable: {reason}"),
        )),
        SandboxLaunchOutcome::SetupError { reason } => Err(ManagedProcessError::SandboxFailed(
            format!("sandbox setup failed: {reason}"),
        )),
        SandboxLaunchOutcome::ExecError { reason } => Err(ManagedProcessError::SandboxFailed(
            format!("sandbox target exec failed: {reason}"),
        )),
    }
}

#[cfg(target_os = "linux")]
fn interpret_bubblewrap_status(
    status: &[u8],
    spec: &SandboxLaunchSpec,
    termination: TerminationReason,
) -> Result<SandboxExecutionOutcome, ManagedProcessError> {
    let (process_scope_abi, bubblewrap) =
        split_helper_status(status).map_err(ManagedProcessError::SandboxFailed)?;
    let observed = if bubblewrap
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
        == Some(b'{')
    {
        let observed = decode_bubblewrap_json_status(bubblewrap)
            .map_err(ManagedProcessError::SandboxFailed)?;
        if !observed.exit_code_reported && termination == TerminationReason::Exited {
            return Err(ManagedProcessError::SandboxFailed(
                "Bubblewrap exited without confirming successful target execution".into(),
            ));
        }
        observed
    } else {
        match decode_sandbox_status(bubblewrap).map_err(ManagedProcessError::SandboxFailed)? {
            SandboxLaunchOutcome::Unavailable { reason }
            | SandboxLaunchOutcome::SetupError { reason } => {
                return Err(ManagedProcessError::SandboxFailed(format!(
                    "Bubblewrap setup failed: {reason}"
                )));
            }
            outcome => {
                return Err(ManagedProcessError::SandboxFailed(format!(
                    "Bubblewrap helper returned an unexpected setup outcome: {outcome:?}"
                )));
            }
        }
    };
    let mount_scope = crate::security::sandbox::linux_mount_view::enforcement_scope(spec)
        .map_err(ManagedProcessError::SandboxFailed)?;
    Ok(mount_view_enforcement(
        spec,
        observed.child_pid,
        process_scope_abi,
        mount_scope,
    ))
}

/// The limit a process-isolation launch states when the helper reported no
/// scope ABI. The tier applies the scope and reports the ABI it obtained, so
/// absence is a fact about the stream; `abi: None` alone could not be told
/// apart from an unversioned backend.
#[cfg(any(target_os = "linux", test))]
const PROCESS_SCOPE_ABI_UNREPORTED_LIMIT: &str = "Landlock process-scope ABI was not reported \
     by the helper: signal and abstract AF_UNIX socket isolation is not claimed";

/// Compose the mount-view descriptor from the records the launch observed.
///
/// Platform-independent so the claim assembly is testable without a Linux
/// host; `process_scope_abi` is what the helper reported and `mount_scope` is
/// the compiled path scope.
#[cfg(any(target_os = "linux", test))]
fn mount_view_enforcement(
    spec: &SandboxLaunchSpec,
    observed_child_pid: u32,
    process_scope_abi: Option<u32>,
    mount_scope: Vec<String>,
) -> SandboxExecutionOutcome {
    let mut guarantees = mount_scope;
    guarantees.insert(
        0,
        "Bubblewrap block-fd barrier releases the target only after mount setup".into(),
    );
    if spec.linux_offline_network {
        guarantees.push(
            "private network namespace obtained: no host interfaces or routes (OfflineRequired)"
                .into(),
        );
    }
    let mut limits = crate::security::sandbox::protected_mount_view_limits(spec);
    if spec.linux_process_isolation {
        guarantees.extend([
            "PID namespace with a private procfs mounted after namespace creation".into(),
            "IPC namespace isolates System V IPC objects".into(),
        ]);
        // The ABI named here is the number the helper returned, never a
        // baseline the host may not have granted.
        match process_scope_abi {
            Some(abi) => guarantees.push(
                crate::security::sandbox::landlock::process_scope_guarantee(abi),
            ),
            None => limits.push(PROCESS_SCOPE_ABI_UNREPORTED_LIMIT.into()),
        }
        guarantees.push(
            "architecture-checked seccomp filter denies namespace and mount changes, tracing, and selected kernel control interfaces".into(),
        );
    }
    SandboxExecutionOutcome::Enforced {
        backend: crate::security::sandbox::BackendId::BUBBLEWRAP,
        // Bubblewrap reports no version of its own; the Landlock ABI is in the
        // guarantee list above, named with the scope it belongs to.
        abi: None,
        network: obtained_network_enforcement(spec, observed_child_pid),
        guarantees,
        limits,
    }
}

/// The network boundary a Bubblewrap launch **obtained**.
///
/// `child_pid` is the sandbox child Bubblewrap reported in its status
/// stream. Bubblewrap emits that record only after its namespace and mount
/// setup has completed and the child has been forked, so reaching this
/// function with a live child pid means the setup *happened* — a requested
/// namespace that could not be created aborts the launch before the child
/// exists, and the status stream then carries no child pid at all.
///
/// The observed receipt and the requested dimension are therefore jointly the
/// obtained fact: the receipt proves the setup completed, and `spec` says
/// which namespaces that setup was asked to create. Neither alone is enough:
/// the request alone would be a hope, and the receipt alone would not say
/// which dimensions were created.
///
/// The claim is deliberately narrow. It is about the network namespace the
/// child was placed in. It says nothing about transports that do not use the
/// network, and the seccomp filter denies the child from creating or
/// joining a namespace of its own, so the child cannot widen it.
#[cfg(any(target_os = "linux", test))]
fn obtained_network_enforcement(
    spec: &SandboxLaunchSpec,
    child_pid: u32,
) -> codegg_core::approval::NetworkEnforcement {
    debug_assert!(
        child_pid != 0,
        "the observed setup receipt carries a live child pid"
    );
    if spec.linux_offline_network {
        codegg_core::approval::NetworkEnforcement::Enforced {
            backend: "bubblewrap-netns".into(),
        }
    } else {
        codegg_core::approval::NetworkEnforcement::Unrestricted
    }
}

/// What Bubblewrap's status stream was observed to report.
///
/// Bubblewrap writes a `child-pid` record once its namespace and mount setup
/// has completed and the sandbox child has been forked, and an `exit-code`
/// record when that child has finished. The presence of the child record is
/// therefore the **observation** that the setup completed: a requested
/// namespace that could not be created aborts the launch before the child
/// exists, and the status stream then carries no `child-pid`.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BubblewrapObservedStatus {
    /// The sandbox child Bubblewrap forked and identified.
    child_pid: u32,
    /// The child's exit status was reported.
    exit_code_reported: bool,
}

#[cfg(any(target_os = "linux", test))]
fn decode_bubblewrap_json_status(bytes: &[u8]) -> Result<BubblewrapObservedStatus, String> {
    if bytes.is_empty() {
        return Err("Bubblewrap produced no JSON status".into());
    }
    if bytes.len() > MAX_SANDBOX_STATUS_BYTES {
        return Err("Bubblewrap status stream exceeds 16 KiB".into());
    }

    let mut child_pid_seen: Option<u32> = None;
    let mut exit_code_seen = false;
    for line in bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let value: serde_json::Value = serde_json::from_slice(line)
            .map_err(|error| format!("Bubblewrap status JSON is malformed: {error}"))?;
        let object = value
            .as_object()
            .ok_or_else(|| "Bubblewrap status record is not a JSON object".to_string())?;
        if let Some(pid) = object.get("child-pid") {
            if child_pid_seen.is_some() || exit_code_seen || pid.as_u64().is_none_or(|pid| pid == 0)
            {
                return Err("Bubblewrap child PID status is invalid or duplicated".into());
            }
            child_pid_seen = pid.as_u64().and_then(|pid| u32::try_from(pid).ok());
        }
        if let Some(exit_code) = object.get("exit-code") {
            if child_pid_seen.is_none() || exit_code_seen || exit_code.as_i64().is_none() {
                return Err("Bubblewrap exit status is invalid or out of order".into());
            }
            exit_code_seen = true;
        }
    }
    let Some(child_pid) = child_pid_seen else {
        return Err("Bubblewrap did not report its sandbox child".into());
    };
    Ok(BubblewrapObservedStatus {
        child_pid,
        exit_code_reported: exit_code_seen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    /// A launch spec carrying only the dimensions the mount-view producers
    /// read: the network boundary, the process-scope ABI, and the tier that
    /// decides which of them can be claimed.
    fn spec_with(offline_network: bool, process_isolation: bool) -> SandboxLaunchSpec {
        SandboxLaunchSpec {
            target: PathBuf::from("/bin/true"),
            args: vec![],
            env: vec![],
            read_paths: vec![],
            write_paths: vec![],
            deny_paths: vec![],
            linux_protected_mount_view: false,
            linux_process_isolation: process_isolation,
            linux_offline_network: offline_network,
            protected_readonly_paths: vec![],
            path_identities: vec![],
            expected_created_git_pointers: Vec::new(),
        }
    }

    /// The obtained network boundary must follow the *observed* setup, not
    /// the request alone.
    ///
    /// A request without the receipt is a hope; the receipt without the
    /// request says nothing about which namespace was created. Both together
    /// are the obtained fact.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_obtained_network_boundary_needs_both_the_receipt_and_the_request() {
        use codegg_core::approval::NetworkEnforcement;

        let spec = spec_with(true, true);
        assert_eq!(
            obtained_network_enforcement(&spec, 4242),
            NetworkEnforcement::Enforced {
                backend: "bubblewrap-netns".into()
            }
        );

        // The same receipt, without the network namespace being requested,
        // is truthfully unrestricted: the child is in the host's namespace.
        let spec = spec_with(false, true);
        assert_eq!(
            obtained_network_enforcement(&spec, 4242),
            NetworkEnforcement::Unrestricted
        );
    }

    /// The anti-overclaim case: a launch that did not request a network
    /// namespace must never report one, however the filesystem was obtained.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_launch_that_did_not_request_the_namespace_never_reports_it() {
        use codegg_core::approval::NetworkEnforcement;

        let spec = spec_with(false, true);
        let obtained = obtained_network_enforcement(&spec, 99);
        assert_eq!(obtained, NetworkEnforcement::Unrestricted);
        assert!(!obtained.is_enforced());
        assert_eq!(obtained.as_str(), "unrestricted");
        assert_eq!(obtained.backend(), None);
    }

    /// A status stream that reports no child is not a setup receipt, so it
    /// cannot support an obtained claim.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_status_stream_without_a_child_is_not_a_setup_receipt() {
        assert!(decode_bubblewrap_json_status(b"").is_err());
        assert!(decode_bubblewrap_json_status(b"{\"exit-code\":0}\n").is_err());
        assert!(decode_bubblewrap_json_status(b"{\"child-pid\":0}\n").is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_status_stream_with_a_child_is_the_observed_setup() {
        let observed = decode_bubblewrap_json_status(b"{\"child-pid\":4242}\n").expect("receipt");
        assert_eq!(observed.child_pid, 4242);
        assert!(!observed.exit_code_reported);

        let observed = decode_bubblewrap_json_status(b"{\"child-pid\":4242}\n{\"exit-code\":0}\n")
            .expect("receipt");
        assert_eq!(observed.child_pid, 4242);
        assert!(observed.exit_code_reported);
    }

    /// A pipe whose two ends are both owned descriptors. The readers are
    /// driven by real pipes because the hazard is a blocked writer.
    #[cfg(unix)]
    #[allow(unsafe_code)]
    fn status_pipe() -> (OwnedFd, OwnedFd) {
        let mut fds = [0_i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0, "create a pipe");
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
    }

    /// Bubblewrap blocks the target until its child receipt is acknowledged,
    /// and the helper's record comes first. A reader that only inspected the
    /// first line would never acknowledge and the launch would hang, so the
    /// writer waits for the acknowledgment before releasing the exit record —
    /// exactly as Bubblewrap does.
    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn the_streaming_reader_acknowledges_a_receipt_behind_a_helper_record() {
        let (status_read, status_write) = status_pipe();
        let (ack_read, ack_write) = status_pipe();
        let reader = tokio::fs::File::from_std(std::fs::File::from(status_read));
        let reading = tokio::spawn(read_bubblewrap_status_with_ack(reader, ack_write));
        let record = crate::security::sandbox::encode_process_scope_abi_record(9);

        let mut writer = std::fs::File::from(status_write);
        writer
            .write_all(record.as_bytes())
            .expect("write the helper record");
        writer
            .write_all(b"{\"child-pid\":4242}\n")
            .expect("write the child receipt");

        let mut acknowledgments = tokio::fs::File::from_std(std::fs::File::from(ack_read));
        let mut ack = [0_u8; 1];
        tokio::time::timeout(Duration::from_secs(5), acknowledgments.read_exact(&mut ack))
            .await
            .expect("a receipt behind a helper record must still be acknowledged")
            .expect("read the acknowledgment byte");
        assert_eq!(
            ack,
            [0xA5],
            "the acknowledgment byte is the one that releases the target"
        );

        writer
            .write_all(b"{\"exit-code\":0}\n")
            .expect("write the terminal record the acknowledgment released");
        drop(writer);
        let stream = reading.await.expect("reader task").expect("status stream");
        assert_eq!(
            String::from_utf8(stream).expect("the status stream is UTF-8"),
            format!("{record}{{\"child-pid\":4242}}\n{{\"exit-code\":0}}\n"),
            "every record the reader consumed must reach the decoder"
        );
    }

    /// The live-child reader returns Bubblewrap's stream alone, so the
    /// terminal decoder never sees a record Bubblewrap did not write.
    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn the_live_child_reader_returns_only_bubblewraps_own_records() {
        let (status_read, status_write) = status_pipe();
        let (ack_read, ack_write) = status_pipe();
        let reader = tokio::fs::File::from_std(std::fs::File::from(status_read));
        let reading = tokio::spawn(await_bubblewrap_ready(reader, ack_write));
        let record = crate::security::sandbox::encode_process_scope_abi_record(11);

        let mut writer = std::fs::File::from(status_write);
        writer
            .write_all(record.as_bytes())
            .expect("write the helper record");
        writer
            .write_all(b"{\"child-pid\":4242}\n")
            .expect("write the child receipt");

        let mut acknowledgments = tokio::fs::File::from_std(std::fs::File::from(ack_read));
        let mut ack = [0_u8; 1];
        tokio::time::timeout(Duration::from_secs(5), acknowledgments.read_exact(&mut ack))
            .await
            .expect("a receipt behind a helper record must still be acknowledged")
            .expect("read the acknowledgment byte");
        assert_eq!(ack, [0xA5]);

        writer
            .write_all(b"{\"exit-code\":0}\n")
            .expect("write the terminal record");
        drop(writer);
        let (mut rest, receipt) = reading.await.expect("reader task").expect("setup receipt");
        assert_eq!(
            receipt, b"{\"child-pid\":4242}\n",
            "the helper's record is not Bubblewrap's and must not be carried"
        );
        let mut terminal = Vec::new();
        rest.read_to_end(&mut terminal)
            .await
            .expect("read the terminal status");
        assert_eq!(terminal, b"{\"exit-code\":0}\n");
    }

    /// The helper's record is split off the front, which is what keeps the
    /// helper's own failure reason readable when Bubblewrap never starts.
    #[test]
    fn a_helper_record_is_split_from_the_bubblewrap_stream() {
        let record = crate::security::sandbox::encode_process_scope_abi_record(9);
        let receipt = b"{\"child-pid\":4242}\n{\"exit-code\":0}\n";
        let mut stream = record.clone().into_bytes();
        stream.extend_from_slice(receipt);
        let (abi, bubblewrap) = split_helper_status(&stream).expect("a well-formed helper record");
        assert_eq!(abi, Some(9), "the record and the encoder agree on the ABI");
        assert_eq!(bubblewrap, receipt, "Bubblewrap's stream is untouched");

        // Bubblewrap never started: the helper's framed reason follows its own
        // record and must still decode as the frame it is.
        let mut failed = record.clone().into_bytes();
        failed.extend_from_slice(
            &crate::security::sandbox::encode_sandbox_status(SandboxLaunchOutcome::SetupError {
                reason: "exec trusted Bubblewrap: missing".into(),
            })
            .expect("a setup error must encode"),
        );
        let (_, remainder) = split_helper_status(&failed).expect("the record is well formed");
        let decoded =
            decode_sandbox_status(remainder).expect("the helper's frame survives the split");
        assert!(
            matches!(
                decoded,
                SandboxLaunchOutcome::SetupError { ref reason }
                    if reason == "exec trusted Bubblewrap: missing"
            ),
            "the helper's failure reason must survive the prefix split: {decoded:?}"
        );

        // A record carrying no usable ABI is a refusal, not a line to skip.
        let unusable = format!(
            "{{\"{}\":0}}\n",
            crate::security::sandbox::PROCESS_SCOPE_ABI_RECORD
        );
        assert!(
            split_helper_status(unusable.as_bytes()).is_err(),
            "a zero ABI is not a value the helper can have obtained"
        );
        assert!(
            split_helper_status(format!("{record}{record}").as_bytes()).is_err(),
            "two records would leave the effective ABI ambiguous"
        );
    }

    /// The process-isolation descriptor must name the ABI the helper reported.
    /// 11 is neither the 6 this route used to state as a baseline nor this
    /// host's ABI, so it cannot pass on the platform's default value.
    #[test]
    fn the_mount_view_descriptor_names_the_abi_the_helper_reported() {
        let outcome = mount_view_enforcement(&spec_with(false, true), 4242, Some(11), Vec::new());
        let SandboxExecutionOutcome::Enforced {
            abi,
            guarantees,
            limits,
            ..
        } = &outcome
        else {
            panic!("a mount-view launch that completed setup is enforced: {outcome:?}");
        };
        assert!(
            guarantees
                .iter()
                .any(|guarantee| guarantee.contains("Landlock ABI 11 process scope obtained")),
            "the guarantee must name the reported ABI: {guarantees:?}"
        );
        assert!(
            guarantees
                .iter()
                .all(|guarantee| !guarantee.contains("ABI 6")),
            "no baseline may be stated once the effective ABI is known: {guarantees:?}"
        );
        assert_eq!(
            *abi, None,
            "the ABI field is the backend's version, and Bubblewrap has none"
        );
        assert!(
            limits
                .iter()
                .all(|limit| !limit.contains("was not reported")),
            "an obtained ABI is not a gap: {limits:?}"
        );
    }

    /// The tier that applies the scope must state a missing record as a limit,
    /// or an unobserved scope reads like an unversioned mechanism.
    #[test]
    fn a_process_isolation_launch_without_an_abi_record_states_the_gap() {
        let outcome = mount_view_enforcement(&spec_with(false, true), 4242, None, Vec::new());
        let SandboxExecutionOutcome::Enforced {
            guarantees, limits, ..
        } = &outcome
        else {
            panic!("a mount-view launch that completed setup is enforced: {outcome:?}");
        };
        assert!(
            limits
                .iter()
                .any(|limit| limit.contains("process-scope ABI was not reported")),
            "the absence of the ABI must be stated: {limits:?}"
        );
        assert!(
            guarantees
                .iter()
                .all(|guarantee| !guarantee.contains("process scope obtained")),
            "no scope guarantee may survive without the ABI that names it: {guarantees:?}"
        );
    }

    /// The filesystem-only tier applies no process scope: it reports no ABI and
    /// says why, which is not a failure and not an unreported record.
    #[test]
    fn the_filesystem_only_tier_reports_no_scope_abi_and_says_why() {
        let outcome = mount_view_enforcement(&spec_with(false, false), 4242, None, Vec::new());
        let SandboxExecutionOutcome::Enforced {
            guarantees, limits, ..
        } = &outcome
        else {
            panic!("a mount-view launch that completed setup is enforced: {outcome:?}");
        };
        assert!(
            guarantees
                .iter()
                .all(|guarantee| !guarantee.contains("Landlock ABI")),
            "a tier that applied no scope may state no ABI: {guarantees:?}"
        );
        assert!(
            limits
                .iter()
                .any(|limit| limit.contains("no process-scope ABI is reported")),
            "the tier must say why no ABI appears: {limits:?}"
        );
        assert!(
            limits
                .iter()
                .all(|limit| !limit.contains("Landlock process-scope ABI was not reported")),
            "a tier that applies no scope has no record to miss: {limits:?}"
        );
    }

    fn request(script: &str) -> ManagedProcessRequest {
        ManagedProcessRequest::new(
            vec![
                OsString::from("sh"),
                OsString::from("-c"),
                OsString::from(script),
            ],
            std::env::current_dir().expect("test cwd"),
            ProcessProvenance::new("job-test", "attempt-test"),
        )
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn accepted_constrained_context_refuses_disabled_process_sandbox_before_spawn() {
        let root = tempfile::tempdir().expect("process marker directory");
        let marker = root.path().join("must-not-exist");
        let mut process = request(&format!("touch {}", marker.display()));
        process.execution_authorization =
            Some(crate::tool::authorization::ExecutionAuthorizationContext {
                snapshot: codegg_core::approval::ExecutionPolicySnapshot::capture(
                    codegg_core::approval::ApprovalMode::Yolo,
                    codegg_core::approval::SandboxProfile::WorkspaceWrite,
                    None,
                    Some("session".into()),
                    Some("agent".into()),
                    Some("policy".into()),
                    None,
                ),
                receipt: crate::permission::PermissionDecisionReceipt::allowed(
                    "yolo",
                    Some("policy".into()),
                ),
                command_preflight: None,
                scratch_scope: None,
            });

        let error = run(process)
            .await
            .expect_err("constrained authorization cannot use a disabled sandbox");
        assert!(matches!(error, ManagedProcessError::SandboxFailed(_)));
        assert!(!marker.exists());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn scheduler_carried_constrained_profile_refuses_disabled_sandbox_before_spawn() {
        let root = tempfile::tempdir().expect("process marker directory");
        let marker = root.path().join("must-not-exist");
        let mut process = request(&format!("touch {}", marker.display()));
        process.required_sandbox_profile =
            Some(codegg_core::approval::SandboxProfile::WorkspaceWrite);

        let error = run(process)
            .await
            .expect_err("scheduler profile cannot use a disabled sandbox");
        assert!(matches!(error, ManagedProcessError::SandboxFailed(_)));
        assert!(!marker.exists());
    }

    /// Build an authorization context whose snapshot carries the requested
    /// profile and network intent. The owner reads the intent from this
    /// snapshot, so the profile and the intent have to travel together.
    fn authorization(
        profile: codegg_core::approval::SandboxProfile,
        network_intent: codegg_core::approval::NetworkIntent,
    ) -> crate::tool::authorization::ExecutionAuthorizationContext {
        let snapshot = codegg_core::approval::ExecutionPolicySnapshot::capture(
            codegg_core::approval::ApprovalMode::Yolo,
            profile,
            None,
            Some("session".into()),
            Some("agent".into()),
            Some("policy".into()),
            None,
        )
        .with_network_intent(network_intent)
        .expect("narrowing the network intent is always permitted");
        crate::tool::authorization::ExecutionAuthorizationContext {
            snapshot,
            receipt: crate::permission::PermissionDecisionReceipt::allowed(
                "yolo",
                Some("policy".into()),
            ),
            command_preflight: None,
            scratch_scope: None,
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn offline_required_refuses_unconstrained_profile_before_spawn() {
        let root = tempfile::tempdir().expect("process marker directory");
        let marker = root.path().join("must-not-exist");
        let mut process = request(&format!("touch {}", marker.display()));
        process.execution_authorization = Some(authorization(
            codegg_core::approval::SandboxProfile::FullHost,
            codegg_core::approval::NetworkIntent::OfflineRequired,
        ));

        let error = run(process)
            .await
            .expect_err("OfflineRequired cannot fall back to an unconstrained profile");
        let message = error.to_string();
        assert!(
            message.contains("OfflineRequired currently requires a constrained filesystem profile"),
            "unexpected refusal: {message}"
        );
        assert!(!marker.exists());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "current_thread")]
    async fn offline_required_scheduler_carried_intent_refuses_disabled_sandbox_before_spawn() {
        let root = tempfile::tempdir().expect("process marker directory");
        let marker = root.path().join("must-not-exist");
        let mut process = request(&format!("touch {}", marker.display()));
        process.required_network_intent = codegg_core::approval::NetworkIntent::OfflineRequired;

        let error = run(process)
            .await
            .expect_err("OfflineRequired cannot run without a required sandbox launch");
        let message = error.to_string();
        assert!(
            message.contains(
                "accepted OfflineRequired policy cannot run without a required sandbox launch"
            ),
            "unexpected refusal: {message}"
        );
        assert!(!marker.exists());
    }

    /// The authorization snapshot is the ceiling for the network intent. A
    /// request-carried `LegacyUnrestricted` must not be able to widen an
    /// `OfflineRequired` authorization into an unconstrained launch.
    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn request_carried_network_intent_cannot_widen_an_offline_authorization() {
        let root = tempfile::tempdir().expect("process marker directory");
        let marker = root.path().join("must-not-exist");
        let mut process = request(&format!("touch {}", marker.display()));
        process.execution_authorization = Some(authorization(
            codegg_core::approval::SandboxProfile::FullHost,
            codegg_core::approval::NetworkIntent::OfflineRequired,
        ));
        process.required_network_intent = codegg_core::approval::NetworkIntent::LegacyUnrestricted;

        let error = run(process)
            .await
            .expect_err("a request-carried intent must not widen the authorization ceiling");
        let message = error.to_string();
        assert!(
            message.contains("OfflineRequired currently requires a constrained filesystem profile"),
            "unexpected refusal: {message}"
        );
        assert!(!marker.exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn interior_nul_is_rejected_before_spawn() {
        let mut request = request("true");
        request.argv = vec![OsString::from("bad\0argument")];

        let error = run(request).await.expect_err("NUL must be rejected");
        assert!(matches!(
            error,
            ManagedProcessError::InvalidArgument(field) if field == "argument 0"
        ));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn success_captures_output_and_provenance() {
        let result = run(request(
            "printf 'out'; printf 'err' >&2; test \"$CODEGG_JOB_ID\" = job-test && test \"$CODEGG_ATTEMPT_ID\" = attempt-test",
        ))
        .await
        .expect("managed process succeeds");

        assert!(result.exit_status.success());
        assert_eq!(result.termination, TerminationReason::Exited);
        assert_eq!(result.stdout.to_string_lossy(), "out");
        assert_eq!(result.stderr.to_string_lossy(), "err");
        assert!(result.duration < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn delegated_scratch_keeps_temp_private_and_exposes_only_granted_aliases() {
        // The test allocates real scratch trees, so it must not do that in
        // the developer's own scratch root.
        let _scratch_root = crate::scratch::isolated_scratch_root("managed-process");
        let run_id = codegg_core::identity::AgentRunId::new();
        let session_id = format!("delegated-test-{run_id}");
        let private_root = crate::scratch::agent_run_scratch_dir(&session_id, &run_id)
            .expect("run private scratch");
        let scratch_id = codegg_core::identity::ScratchId::new();
        let shared_root =
            crate::scratch::shared_scratch_dir(&session_id, &scratch_id).expect("shared scratch");
        let scope = crate::scratch::AgentScratchScope {
            session_id,
            run_id,
            private_root: private_root.clone(),
            shared: vec![crate::scratch::AuthorizedSharedScratchRoot {
                scratch_id,
                alias: "handoff".into(),
                path: shared_root.clone(),
            }],
        };
        let script = "test \"$TMPDIR\" = \"$CODEGG_SCRATCH_DIR\" && test \"$TMPDIR\" = \"$EXPECTED_PRIVATE\" && printf handed-off > \"$CODEGG_SHARED_SCRATCH_HANDOFF/item\"";
        let mut process = request(script);
        process.environment_policy =
            EnvironmentPolicy::sanitized().with_var("EXPECTED_PRIVATE", private_root.as_os_str());
        process.execution_authorization =
            Some(crate::tool::authorization::ExecutionAuthorizationContext {
                snapshot: codegg_core::approval::ExecutionPolicySnapshot::capture(
                    codegg_core::approval::ApprovalMode::Interactive,
                    codegg_core::approval::SandboxProfile::FullHost,
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
                receipt: crate::permission::PermissionDecisionReceipt::allowed("test", None),
                command_preflight: None,
                scratch_scope: Some(scope),
            });
        let result = run(process).await.expect("managed child process succeeds");
        assert!(
            result.exit_status.success(),
            "{}",
            result.stderr.to_string_lossy()
        );
        assert_eq!(
            std::fs::read_to_string(shared_root.join("item")).unwrap(),
            "handed-off"
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn target_stderr_markers_are_preserved_as_target_output() {
        let result = run(request(
            "printf 'CODEGG_SANDBOX_ENFORCED abi=9\\nCODEGG_SANDBOX_ERROR setup: forged\\n' >&2",
        ))
        .await
        .expect("managed process succeeds");

        assert_eq!(
            result.stderr.to_string_lossy(),
            "CODEGG_SANDBOX_ENFORCED abi=9\nCODEGG_SANDBOX_ERROR setup: forged\n"
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn missing_private_status_fails_closed_with_test_only_helper_injection() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().expect("helper fixture directory");
        let helper = directory.path().join("fake-helper");
        std::fs::write(
            &helper,
            b"#!/bin/sh\nprintf 'CODEGG_SANDBOX_ENFORCED abi=9\\n' >&2\nexit 0\n",
        )
        .expect("fake helper");
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755))
            .expect("fake helper executable permissions");
        let marker = directory.path().join("target-ran");
        let mut request = request("true");
        request.sandbox = SandboxRequest::Required(SandboxLaunchSpec {
            env: Vec::new(),
            linux_protected_mount_view: false,
            linux_process_isolation: false,
            linux_offline_network: false,
            protected_readonly_paths: Vec::new(),
            path_identities: Vec::new(),
            expected_created_git_pointers: Vec::new(),
            deny_paths: Vec::new(),
            target: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), format!("touch {}", marker.display())],
            read_paths: Vec::new(),
            write_paths: Vec::new(),
        });

        let error = run_inner(request, None, Some(&helper))
            .await
            .expect_err("missing status must fail closed");
        assert!(
            matches!(error, ManagedProcessError::SandboxFailed(reason) if reason.contains("status"))
        );
        assert!(
            !marker.exists(),
            "target must not run without helper status"
        );
    }
    #[cfg(all(test, target_os = "linux"))]
    #[tokio::test(flavor = "multi_thread")]
    async fn protected_mount_rejects_workspace_replacement_before_target_start() {
        use crate::security::sandbox::{SandboxConfig, SandboxMode};

        let fixture = tempfile::tempdir().expect("fixture");
        let workspace = fixture.path().join("workspace");
        std::fs::create_dir(&workspace).expect("workspace root");
        let marker = workspace.join("target-ran");
        let config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![workspace.to_string_lossy().into_owned()])
            .with_linux_protected_mount_view(true);
        let spec = config
            .launch_spec(
                "/bin/sh",
                &["-c".into(), format!("touch {}", marker.display())],
                Some(&workspace),
            )
            .expect("workspace launch lease");

        use crate::security::sandbox::linux_launch::{
            LinuxLaunchAdapter, LinuxLaunchPlan, LinuxLaunchRequest, ProductionLinuxLaunchAdapter,
        };
        match ProductionLinuxLaunchAdapter.plan(&LinuxLaunchRequest::legacy_filesystem(&spec)) {
            Ok(
                LinuxLaunchPlan::ProtectedMountView | LinuxLaunchPlan::ProtectedProcessIsolation,
            ) => {}
            Ok(LinuxLaunchPlan::EnhancedUnavailable { dimensions }) => {
                eprintln!(
                    "skipped: protected mount replacement probe unavailable on this host: {}",
                    dimensions.join(", ")
                );
                return;
            }
            Ok(LinuxLaunchPlan::LegacyPrivateHelper) => {
                panic!("protected-mount request unexpectedly selected legacy helper")
            }
            Err(error) => panic!("invalid protected-mount test request: {error}"),
        }

        let displaced = fixture.path().join("displaced-workspace");
        std::fs::rename(&workspace, &displaced).expect("replace leased workspace path");
        std::fs::create_dir(&workspace).expect("replacement workspace");

        let mut argv = vec![spec.target.as_os_str().to_owned()];
        argv.extend(spec.args.iter().map(OsString::from));
        let mut request = ManagedProcessRequest::new(
            argv,
            workspace,
            ProcessProvenance::new("c009-race", "workspace-replacement"),
        );
        request.sandbox = SandboxRequest::Required(spec);

        let helper = crate::security::sandbox::sandbox_helper_path()
            .expect("the built sandbox helper must resolve as production resolves it");
        let error = run_inner(request, None, Some(&helper))
            .await
            .expect_err("replacement must fail before target launch");
        assert!(
            matches!(error, ManagedProcessError::SandboxFailed(ref reason) if reason.contains("replaced after authorization")),
            "unexpected replacement result: {error:?}"
        );
        assert!(
            !marker.exists(),
            "target ran against a replacement workspace"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn protected_mount_rejects_workspace_ancestor_replacement_before_target_start() {
        use crate::security::sandbox::{SandboxConfig, SandboxMode};

        let fixture = tempfile::tempdir().expect("fixture");
        let parent = fixture.path().join("parent");
        let outside_parent = fixture.path().join("outside-parent");
        let workspace = parent.join("workspace");
        let outside_workspace = outside_parent.join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace root");
        std::fs::create_dir_all(&outside_workspace).expect("outside workspace root");
        let marker = outside_workspace.join("target-ran");
        let config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![workspace.to_string_lossy().into_owned()])
            .with_linux_protected_mount_view(true);
        let spec = config
            .launch_spec(
                "/bin/sh",
                &["-c".into(), format!("touch {}", marker.display())],
                Some(&workspace),
            )
            .expect("workspace launch lease");

        let displaced_parent = fixture.path().join("displaced-parent");
        std::fs::rename(&parent, &displaced_parent).expect("replace leased ancestor");
        std::os::unix::fs::symlink(&outside_parent, &parent).expect("redirect ancestor");

        let mut argv = vec![spec.target.as_os_str().to_owned()];
        argv.extend(spec.args.iter().map(OsString::from));
        let mut request = ManagedProcessRequest::new(
            argv,
            workspace,
            ProcessProvenance::new("c009-race", "ancestor-replacement"),
        );
        request.sandbox = SandboxRequest::Required(spec);
        let helper = crate::security::sandbox::sandbox_helper_path()
            .expect("the built sandbox helper must resolve as production resolves it");
        let error = run_inner(request, None, Some(&helper))
            .await
            .expect_err("ancestor replacement must fail before target launch");
        assert!(
            matches!(error, ManagedProcessError::SandboxFailed(_)),
            "unexpected ancestor replacement result: {error:?}"
        );
        assert!(!marker.exists(), "target ran through replacement ancestor");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn protected_mount_rejects_git_metadata_replacement_after_lease() {
        use crate::security::sandbox::{SandboxConfig, SandboxMode};

        for replacement in ["git-pointer", "gitdir", "common-dir"] {
            let fixture = tempfile::tempdir().expect("fixture");
            let repository = fixture.path().join("repository");
            let workspace = fixture.path().join("linked-worktree");
            std::fs::create_dir(&repository).expect("repository root");
            let git = |cwd: &Path, args: &[&str]| {
                std::process::Command::new("git")
                    .args(args)
                    .current_dir(cwd)
                    .output()
                    .expect("fixture Git command")
            };
            assert!(
                git(&repository, &["init", "--quiet", "--initial-branch=main"])
                    .status
                    .success()
            );
            assert!(git(&repository, &["config", "user.name", "C009 Race"])
                .status
                .success());
            assert!(git(
                &repository,
                &["config", "user.email", "c009-race@example.invalid"]
            )
            .status
            .success());
            std::fs::write(repository.join("tracked.txt"), "content\n")
                .expect("write tracked fixture");
            assert!(git(&repository, &["add", "tracked.txt"]).status.success());
            assert!(git(&repository, &["commit", "--quiet", "-m", "seed"])
                .status
                .success());
            let linked = std::process::Command::new("git")
                .args(["-C"])
                .arg(&repository)
                .args(["worktree", "add", "--quiet", "--detach"])
                .arg(&workspace)
                .arg("HEAD")
                .status()
                .expect("create linked worktree");
            assert!(linked.success());

            let marker = workspace.join("target-must-not-run");
            let config = SandboxConfig::new()
                .with_enabled(true)
                .with_mode(SandboxMode::WorkspaceWrite)
                .with_allowed_paths(vec![workspace.to_string_lossy().into_owned()])
                .with_linux_protected_mount_view(true);
            let spec = config
                .launch_spec(
                    "/bin/sh",
                    &["-c".into(), format!("touch {}", marker.display())],
                    Some(&workspace),
                )
                .expect("linked-worktree lease");

            let pointer = std::fs::read_to_string(workspace.join(".git"))
                .expect("read linked-worktree pointer");
            let gitdir_text = pointer
                .lines()
                .find_map(|line| line.strip_prefix("gitdir: "))
                .expect("gitdir pointer line");
            let gitdir_path = PathBuf::from(gitdir_text);
            let gitdir = if gitdir_path.is_absolute() {
                gitdir_path
            } else {
                workspace.join(gitdir_path)
            }
            .canonicalize()
            .expect("canonical gitdir");
            let common_value =
                std::fs::read_to_string(gitdir.join("commondir")).expect("read common-dir pointer");
            let common_path = PathBuf::from(common_value.trim());
            let common_dir = if common_path.is_absolute() {
                common_path
            } else {
                gitdir.join(common_path)
            }
            .canonicalize()
            .expect("canonical common dir");

            match replacement {
                "git-pointer" => {
                    let replacement_gitdir = fixture.path().join("replacement-gitdir");
                    std::fs::create_dir(&replacement_gitdir).expect("replacement gitdir");
                    std::fs::write(
                        workspace.join(".git"),
                        format!("gitdir: {}\n", replacement_gitdir.display()),
                    )
                    .expect("replace linked-worktree pointer");
                }
                "gitdir" => {
                    let displaced = fixture.path().join("displaced-gitdir");
                    std::fs::rename(&gitdir, displaced).expect("displace gitdir");
                    std::fs::create_dir(&gitdir).expect("replace gitdir");
                }
                "common-dir" => {
                    let displaced = fixture.path().join("displaced-common-dir");
                    std::fs::rename(&common_dir, displaced).expect("displace common dir");
                    std::fs::create_dir(&common_dir).expect("replace common dir");
                }
                _ => unreachable!("listed replacement case"),
            }

            let mut argv = vec![spec.target.as_os_str().to_owned()];
            argv.extend(spec.args.iter().map(OsString::from));
            let mut request = ManagedProcessRequest::new(
                argv,
                workspace,
                ProcessProvenance::new("c009-race", format!("{replacement}-replacement")),
            );
            request.sandbox = SandboxRequest::Required(spec);
            let helper = crate::security::sandbox::sandbox_helper_path()
                .expect("the built sandbox helper must resolve as production resolves it");
            let error = run_inner(request, None, Some(&helper))
                .await
                .expect_err("Git metadata replacement must fail before target launch");
            assert!(
                matches!(error, ManagedProcessError::SandboxFailed(_)),
                "unexpected {replacement} replacement result: {error:?}"
            );
            assert!(
                !marker.exists(),
                "target ran after {replacement} replacement"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn hardlinked_denied_path_fails_before_target_launch() {
        let directory = tempfile::tempdir().expect("hardlink fixture directory");
        let denied = directory.path().join("credential");
        let alias = directory.path().join("workspace-alias");
        std::fs::write(&denied, "secret").expect("credential fixture");
        std::fs::hard_link(&denied, &alias).expect("credential hardlink alias");
        let marker = directory.path().join("target-ran");
        let mut request = request("true");
        request.sandbox = SandboxRequest::Required(SandboxLaunchSpec {
            env: Vec::new(),
            linux_protected_mount_view: false,
            linux_process_isolation: false,
            linux_offline_network: false,
            protected_readonly_paths: Vec::new(),
            path_identities: Vec::new(),
            expected_created_git_pointers: Vec::new(),
            target: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), format!("touch {}", marker.display())],
            read_paths: vec![directory.path().to_path_buf()],
            write_paths: vec![directory.path().to_path_buf()],
            deny_paths: vec![denied],
        });

        let error = run(request)
            .await
            .expect_err("path-based policy cannot safely exclude a hardlinked file");
        assert!(
            matches!(error, ManagedProcessError::SandboxFailed(ref reason) if reason.contains("hardlinked denied file")),
            "unexpected hardlink policy result: {error:?}"
        );
        assert!(
            !marker.exists(),
            "target ran despite hardlink preflight refusal"
        );
    }

    fn required_launch_request() -> SandboxRequest {
        SandboxRequest::Required(SandboxLaunchSpec {
            env: Vec::new(),
            linux_protected_mount_view: false,
            linux_process_isolation: false,
            linux_offline_network: false,
            protected_readonly_paths: Vec::new(),
            path_identities: Vec::new(),
            expected_created_git_pointers: Vec::new(),
            deny_paths: Vec::new(),
            target: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), "true".to_string()],
            read_paths: Vec::new(),
            write_paths: Vec::new(),
        })
    }

    #[test]
    fn required_request_with_helper_unavailable_still_fails_closed() {
        // A `Required` request that loses containment mid-flight must fail
        // closed rather than falling through to any uncontained path.
        let outcome = interpret_sandbox_status(None, &required_launch_request());
        assert!(matches!(
            outcome,
            Err(ManagedProcessError::SandboxFailed(reason)) if reason.contains("status")
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_frame_naming_another_backend_fails_closed_on_macos() {
        let forged =
            crate::security::sandbox::encode_sandbox_status(SandboxLaunchOutcome::enforced(
                crate::security::sandbox::BackendId::LANDLOCK,
                crate::security::sandbox::seatbelt::enforcement(),
            ))
            .expect("a setup frame must encode");
        let error = interpret_sandbox_status(Some(&forged), &required_launch_request())
            .expect_err("a frame naming another backend must not be recorded as containment");
        assert!(
            matches!(
                error,
                ManagedProcessError::SandboxFailed(ref reason)
                    if reason.contains("landlock") && reason.contains("seatbelt")
            ),
            "the refusal must name the reported and the selected backend: {error:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_frame_naming_the_selected_backend_is_recorded_as_containment() {
        let frame =
            crate::security::sandbox::encode_sandbox_status(SandboxLaunchOutcome::enforced(
                crate::security::sandbox::LEGACY_HELPER_BACKEND,
                crate::security::sandbox::seatbelt::enforcement(),
            ))
            .expect("a setup frame must encode");
        let outcome = interpret_sandbox_status(Some(&frame), &required_launch_request())
            .expect("a frame naming the route's own backend must be accepted");
        assert!(
            matches!(
                outcome,
                SandboxExecutionOutcome::Enforced {
                    backend: crate::security::sandbox::BackendId::SEATBELT,
                    ..
                }
            ),
            "unexpected recorded outcome: {outcome:?}"
        );
    }

    #[cfg(all(test, target_os = "linux"))]
    #[tokio::test(flavor = "multi_thread")]
    async fn private_status_channel_supports_read_only_cwd_and_keeps_target_output() {
        if crate::security::sandbox::probe_landlock().is_err() {
            return;
        }
        let workspace = tempfile::tempdir().expect("workspace");
        let config = crate::security::sandbox::SandboxConfig::new()
            .with_enabled(true)
            .with_allowed_paths(vec![workspace.path().to_string_lossy().to_string()]);
        let spec = config
            .launch_spec(
                "/bin/sh",
                &[
                    "-c".to_string(),
                    "printf 'CODEGG_SANDBOX_ENFORCED abi=9\\n' >&2".to_string(),
                ],
                Some(workspace.path()),
            )
            .expect("launch spec");
        let mut request = ManagedProcessRequest::new(
            vec![
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("printf 'CODEGG_SANDBOX_ENFORCED abi=9\\n' >&2"),
            ],
            workspace.path().to_path_buf(),
            ProcessProvenance::default(),
        );
        request.sandbox = SandboxRequest::Required(spec);
        let helper = crate::security::sandbox::sandbox_helper_path()
            .expect("the built sandbox helper must resolve as production resolves it");
        let permissions = std::fs::metadata(workspace.path())
            .expect("workspace metadata")
            .permissions();
        let mut readonly = permissions;
        readonly.set_readonly(true);
        std::fs::set_permissions(workspace.path(), readonly).expect("read-only workspace");

        let result = run_inner(request, None, Some(&helper))
            .await
            .expect("sandbox target succeeds in read-only cwd");
        assert!(matches!(
            result.sandbox,
            SandboxExecutionOutcome::Enforced { .. }
        ));
        assert_eq!(
            result.stderr.to_string_lossy(),
            "CODEGG_SANDBOX_ENFORCED abi=9\n"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn protected_mount_view_linked_worktree_common_dir_is_read_only() {
        if std::env::var("CODEGG_RUN_C009_BWRAP_NATIVE").as_deref() != Ok("1") {
            eprintln!(
                "skipped: set CODEGG_RUN_C009_BWRAP_NATIVE=1 for native Bubblewrap qualification"
            );
            return;
        }

        use crate::security::sandbox::{BackendId, SandboxConfig, SandboxMode};

        fn shell_quote(path: &Path) -> String {
            format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
        }

        fn detach_hardlinked_files(root: &Path) {
            use std::os::unix::fs::MetadataExt;

            let mut pending = vec![root.to_path_buf()];
            while let Some(directory) = pending.pop() {
                for entry in std::fs::read_dir(&directory).expect("read fixture metadata") {
                    let entry = entry.expect("read fixture metadata entry");
                    let path = entry.path();
                    let metadata = std::fs::symlink_metadata(&path).expect("stat fixture entry");
                    if metadata.is_dir() {
                        pending.push(path);
                    } else if metadata.is_file() && metadata.nlink() > 1 {
                        let temporary = path.with_extension("c009-independent-copy");
                        std::fs::copy(&path, &temporary).expect("copy hardlinked fixture file");
                        std::fs::rename(&temporary, &path)
                            .expect("replace hardlinked fixture file");
                    }
                }
            }
        }

        fn tool_on_path(name: &str) -> PathBuf {
            std::env::split_paths(&std::env::var_os("PATH").expect("host PATH"))
                .map(|directory| directory.join(name))
                .find(|candidate| candidate.is_file())
                .unwrap_or_else(|| panic!("{name} is missing from the hosted toolchain PATH"))
        }

        let fixture = tempfile::tempdir().expect("linked-worktree fixture");
        let repository = fixture.path().join("repository");
        let submodule_source = fixture.path().join("submodule-source");
        let workspace = fixture.path().join("worktree");
        std::fs::create_dir(&repository).expect("repository root");
        std::fs::create_dir(&submodule_source).expect("submodule source root");
        let submodule_git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&submodule_source)
                .status()
                .expect("run submodule source Git command")
        };
        assert!(submodule_git(&["init", "--quiet", "--initial-branch=main"]).success());
        assert!(submodule_git(&["config", "user.name", "C009 Submodule"]).success());
        assert!(submodule_git(&["config", "user.email", "submodule@example.invalid"]).success());
        std::fs::write(submodule_source.join("submodule.txt"), "nested content\n")
            .expect("write nested submodule fixture");
        assert!(submodule_git(&["add", "submodule.txt"]).success());
        assert!(submodule_git(&["commit", "--quiet", "-m", "submodule seed"]).success());
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(["-C"])
                .arg(&repository)
                .args(args)
                .status()
                .expect("run Git fixture command")
        };
        assert!(git(&["init", "--quiet", "--initial-branch=main"]).success());
        assert!(git(&["config", "user.name", "C009 Fixture"]).success());
        assert!(git(&["config", "user.email", "c009@example.invalid"]).success());
        assert!(git(&["config", "--local", "c009.fixture", "common config"]).success());
        std::fs::write(repository.join("tracked.txt"), "seed\n").expect("seed file");
        assert!(git(&["add", "tracked.txt"]).success());
        let add_submodule = std::process::Command::new("git")
            .args(["-c", "protocol.file.allow=always", "-C"])
            .arg(&repository)
            .args(["submodule", "add", "--quiet"])
            .arg(&submodule_source)
            .arg("nested-submodule")
            .status()
            .expect("add nested submodule");
        assert!(add_submodule.success(), "nested submodule setup failed");
        detach_hardlinked_files(&repository.join(".git"));
        assert!(git(&["add", ".gitmodules", "nested-submodule"]).success());
        assert!(git(&["commit", "--quiet", "-m", "seed"]).success());
        let linked = std::process::Command::new("git")
            .args(["-C"])
            .arg(&repository)
            .args(["worktree", "add", "--quiet", "--detach"])
            .arg(&workspace)
            .arg("HEAD")
            .status()
            .expect("create linked worktree");
        assert!(linked.success(), "linked worktree setup failed: {linked}");
        let initialize_submodule = std::process::Command::new("git")
            .args(["-c", "protocol.file.allow=always", "-C"])
            .arg(&workspace)
            .args(["submodule", "update", "--init", "--recursive"])
            .status()
            .expect("initialize linked-worktree submodule");
        assert!(
            initialize_submodule.success(),
            "linked-worktree submodule initialization failed"
        );
        detach_hardlinked_files(&repository.join(".git"));

        let common_config = repository.join(".git/config");
        let common_hook = repository.join(".git/hooks/pre-commit");
        let submodule_git_dir = std::process::Command::new("git")
            .args(["-C"])
            .arg(workspace.join("nested-submodule"))
            .args(["rev-parse", "--absolute-git-dir"])
            .output()
            .expect("resolve nested submodule gitdir");
        assert!(submodule_git_dir.status.success());
        let submodule_config =
            PathBuf::from(String::from_utf8_lossy(&submodule_git_dir.stdout).trim()).join("config");
        let submodule_config_before =
            std::fs::read(&submodule_config).expect("read nested submodule config");
        std::fs::write(&common_hook, "protected hook\n").expect("write common hook");
        let config_before = std::fs::read(&common_config).expect("read common config");
        let hook_before = std::fs::read(&common_hook).expect("read common hook");
        let marker = workspace.join("c009-target-ran");
        let rustc = tool_on_path("rustc");
        let rustup = tool_on_path("rustup")
            .canonicalize()
            .expect("resolve rustup path");
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .expect("host HOME for rustup fixture");
        let rustup_home = std::env::var_os("RUSTUP_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".rustup"));
        let linker = tool_on_path("cc")
            .canonicalize()
            .expect("resolve C compiler path");
        let host_triple_output = std::process::Command::new(&rustc)
            .arg("-vV")
            .output()
            .expect("query Rust host triple");
        assert!(host_triple_output.status.success());
        let host_triple = String::from_utf8_lossy(&host_triple_output.stdout)
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .expect("Rust host triple")
            .to_string();
        let linker_env = format!(
            "CARGO_TARGET_{}_LINKER",
            host_triple.replace('-', "_").to_ascii_uppercase()
        );
        let sysroot_output = std::process::Command::new(&rustc)
            .args(["--print", "sysroot"])
            .output()
            .expect("query Rust sysroot");
        assert!(sysroot_output.status.success());
        let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot_output.stdout).trim())
            .canonicalize()
            .expect("canonical Rust sysroot");
        let cargo = sysroot.join("bin/cargo");
        let rustc = sysroot.join("bin/rustc");
        assert!(cargo.is_file(), "Cargo binary missing from Rust sysroot");
        std::fs::create_dir_all(workspace.join("cargo-fixture/src")).expect("create Cargo fixture");
        std::fs::write(
            workspace.join("cargo-fixture/Cargo.toml"),
            "[package]\nname = \"c009-native-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .expect("write Cargo manifest");
        std::fs::write(
            workspace.join("cargo-fixture/src/main.rs"),
            "fn main() { println!(\"native-cargo-ok\"); }\n\
             #[cfg(test)]\n\
             mod tests {\n\
                 #[test]\n\
                 fn native_test_fixture_passes() { assert_eq!(2 + 2, 4); }\n\
             }\n",
        )
        .expect("write Rust source");
        let script = format!(
            "set -eu\nworkspace={}\nprintf allowed > \"$workspace/allowed.txt\"\n\\
             git -C \"$workspace\" --no-optional-locks status --porcelain >/dev/null\n\\
             git -C \"$workspace/nested-submodule\" --no-optional-locks status --porcelain >/dev/null\n\\
             test \"$(git -C \"$workspace\" config --local c009.fixture)\" = 'common config'\n\\
             if printf changed > {}; then exit 81; fi\n\\
             if printf changed > {}; then exit 82; fi\n\\
             if printf changed >> {}; then exit 83; fi\n\\
             test \"$(cat \"$workspace/nested-submodule/submodule.txt\")\" = 'nested content'\n\\
             export PATH={}/bin:/usr/bin:/bin\n\\
             export CARGO_HOME=\"$workspace/cargo-home\"\n\\
             export HOME={}\n\\
             export RUSTUP_HOME={}\n\\
             export LD_LIBRARY_PATH={}/lib\n\\
             export RUSTC={}\n\\
             export {}={}\n\\
             if {} run stable rustc --version >\"$workspace/rustup.out\" 2>&1; then :; \\
             else grep -F 'no /proc/self/exe available' \"$workspace/rustup.out\" >/dev/null; fi\n\\
             {} check --offline --manifest-path \"$workspace/cargo-fixture/Cargo.toml\"\n\\
             {} test --offline --manifest-path \"$workspace/cargo-fixture/Cargo.toml\" --quiet\n\\
             WORKSPACE=\"$workspace\" python3 -c 'import os,pathlib; pathlib.Path(os.environ[\"WORKSPACE\"],\"python-output.txt\").write_text(\"python-ok\\n\")'\n\\
             printf target-ran > {}",
            shell_quote(&workspace),
            shell_quote(&common_config),
            shell_quote(&common_hook),
            shell_quote(&submodule_config),
            shell_quote(&home),
            shell_quote(&rustup_home),
            shell_quote(&sysroot),
            shell_quote(&sysroot),
            shell_quote(&rustc),
            linker_env,
            shell_quote(&linker),
            shell_quote(&rustup),
            shell_quote(&cargo),
            shell_quote(&cargo),
            shell_quote(&marker),
        );
        let config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![
                workspace.to_string_lossy().into_owned(),
                sysroot.to_string_lossy().into_owned(),
            ])
            .with_linux_protected_mount_view(true);
        let spec = config
            .launch_spec("/bin/sh", &["-c".into(), script], Some(&workspace))
            .expect("linked-worktree protected mount lease");
        let mut argv = vec![spec.target.as_os_str().to_owned()];
        argv.extend(spec.args.iter().map(OsString::from));
        let mut request = ManagedProcessRequest::new(
            argv,
            workspace.clone(),
            ProcessProvenance::new("c009-native", "linked-worktree-common-dir"),
        );
        request.timeout = Some(Duration::from_secs(15));
        request.sandbox = SandboxRequest::Required(spec);

        let result = ManagedProcessService::run(request)
            .await
            .expect("linked-worktree mount launch");
        assert!(
            result.exit_status.success(),
            "child stderr: {}",
            result.stderr.to_string_lossy()
        );
        assert!(matches!(
            result.sandbox,
            SandboxExecutionOutcome::Enforced { backend, .. } if backend == BackendId::BUBBLEWRAP
        ));
        assert!(
            workspace.join(".git").is_file(),
            "fixture must use a .git pointer"
        );
        assert_eq!(std::fs::read(&common_config).unwrap(), config_before);
        assert_eq!(std::fs::read(&common_hook).unwrap(), hook_before);
        assert_eq!(
            std::fs::read(&submodule_config).unwrap(),
            submodule_config_before
        );
        assert_eq!(
            std::fs::read_to_string(workspace.join("allowed.txt")).unwrap(),
            "allowed"
        );
        assert_eq!(
            std::fs::read_to_string(workspace.join("python-output.txt")).unwrap(),
            "python-ok\n"
        );
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "target-ran");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn protected_mount_rejects_deny_alias_into_writable_grant() {
        if std::env::var("CODEGG_RUN_C009_BWRAP_NATIVE").as_deref() != Ok("1") {
            eprintln!(
                "skipped: set CODEGG_RUN_C009_BWRAP_NATIVE=1 for native Bubblewrap qualification"
            );
            return;
        }

        use crate::security::sandbox::{SandboxConfig, SandboxMode};

        fn shell_quote(path: &Path) -> String {
            format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
        }

        let fixture = tempfile::tempdir().expect("fixture");
        let workspace = fixture.path().join("workspace");
        let outside = fixture.path().join("other-granted-root");
        std::fs::create_dir(&workspace).expect("workspace");
        std::fs::create_dir(&outside).expect("other granted root");
        let denied = workspace.join("denied-alias");
        let displaced = workspace.join("denied-original");
        std::fs::write(&denied, "original denied content\n").expect("denied fixture");
        let secret = outside.join("secret.txt");
        std::fs::write(&secret, "synthetic secret\n").expect("outside secret");
        let marker = workspace.join("target-ran");
        let script = format!(
            "set -eu\nif [ \"$(cat {} 2>/dev/null || true)\" = 'synthetic secret' ]; then exit 91; fi\nprintf target-ran > {}",
            shell_quote(&denied),
            shell_quote(&marker),
        );
        let config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![
                workspace.to_string_lossy().into_owned(),
                outside.to_string_lossy().into_owned(),
            ])
            .with_deny_paths(vec![denied.to_string_lossy().into_owned()])
            .with_linux_protected_mount_view(true);
        let spec = config
            .launch_spec("/bin/sh", &["-c".into(), script], Some(&workspace))
            .expect("protected mount lease");

        std::fs::rename(&denied, &displaced).expect("replace denied path");
        std::os::unix::fs::symlink(&secret, &denied).expect("link denied path to other grant");

        let mut argv = vec![spec.target.as_os_str().to_owned()];
        argv.extend(spec.args.iter().map(OsString::from));
        let mut request = ManagedProcessRequest::new(
            argv,
            workspace.clone(),
            ProcessProvenance::new("c009-native", "deny-alias-into-writable-grant"),
        );
        request.timeout = Some(Duration::from_secs(15));
        request.sandbox = SandboxRequest::Required(spec);
        let error = ManagedProcessService::run(request)
            .await
            .expect_err("deny alias into a writable grant must refuse setup");
        assert!(
            matches!(error, ManagedProcessError::SandboxFailed(ref reason) if reason.contains("cannot isolate a denied path inside a writable grant")),
            "unexpected deny-alias disposition: {error:?}"
        );
        assert!(
            !marker.exists(),
            "target ran with an unenforceable deny alias"
        );
        assert_eq!(
            std::fs::read_to_string(&secret).unwrap(),
            "synthetic secret\n"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn protected_mount_rejects_denied_descendant_of_writable_root() {
        use crate::security::sandbox::{SandboxConfig, SandboxMode};

        let fixture = tempfile::tempdir().expect("fixture");
        let workspace = fixture.path().join("workspace");
        std::fs::create_dir(&workspace).expect("workspace");
        let denied = workspace.join("denied-content");
        std::fs::write(&denied, "denied content\n").expect("denied fixture");
        let marker = workspace.join("target-must-not-run");
        let config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![workspace.to_string_lossy().into_owned()])
            .with_deny_paths(vec![denied.to_string_lossy().into_owned()])
            .with_linux_protected_mount_view(true);
        let spec = config
            .launch_spec(
                "/bin/sh",
                &["-c".into(), format!("touch {}", marker.display())],
                Some(&workspace),
            )
            .expect("protected mount lease");
        let error =
            crate::security::sandbox::linux_mount_view::compile(&spec, &workspace, |_| Ok(256))
                .expect_err("denied descendants of writable roots must refuse setup");
        assert!(
            error.contains("cannot isolate a denied path inside a writable grant"),
            "unexpected denial disposition: {error:?}"
        );
        assert!(
            !marker.exists(),
            "target ran with an unenforceable deny rule"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn protected_mount_concurrent_launches_keep_workspaces_separate() {
        if std::env::var("CODEGG_RUN_C009_BWRAP_NATIVE").as_deref() != Ok("1") {
            eprintln!(
                "skipped: set CODEGG_RUN_C009_BWRAP_NATIVE=1 for native Bubblewrap qualification"
            );
            return;
        }

        use crate::security::sandbox::{BackendId, SandboxConfig, SandboxMode};

        fn shell_quote(path: &Path) -> String {
            format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
        }

        let fixtures = [
            tempfile::tempdir().expect("first concurrent fixture"),
            tempfile::tempdir().expect("second concurrent fixture"),
        ];
        let mut requests = Vec::new();
        for (index, fixture) in fixtures.iter().enumerate() {
            let workspace = fixture.path().join("workspace");
            std::fs::create_dir(&workspace).expect("concurrent workspace");
            let marker = workspace.join("launch-marker");
            let script = format!("printf {index} > {}", shell_quote(&marker));
            let config = SandboxConfig::new()
                .with_enabled(true)
                .with_mode(SandboxMode::WorkspaceWrite)
                .with_allowed_paths(vec![workspace.to_string_lossy().into_owned()])
                .with_linux_protected_mount_view(true);
            let spec = config
                .launch_spec("/bin/sh", &["-c".into(), script], Some(&workspace))
                .expect("concurrent protected mount lease");
            let mut argv = vec![spec.target.as_os_str().to_owned()];
            argv.extend(spec.args.iter().map(OsString::from));
            let mut request = ManagedProcessRequest::new(
                argv,
                workspace,
                ProcessProvenance::new("c009-native", format!("concurrent-{index}")),
            );
            request.timeout = Some(Duration::from_secs(15));
            request.sandbox = SandboxRequest::Required(spec);
            requests.push((request, marker));
        }

        let [(first_request, first_marker), (second_request, second_marker)] = requests.as_slice()
        else {
            panic!("expected two concurrent requests");
        };
        let (first, second) = tokio::join!(
            ManagedProcessService::run(first_request.clone()),
            ManagedProcessService::run(second_request.clone())
        );
        for (index, result) in [first, second].into_iter().enumerate() {
            let result = result.unwrap_or_else(|error| panic!("launch {index} failed: {error}"));
            assert!(
                result.exit_status.success(),
                "launch {index} stderr: {}",
                result.stderr.to_string_lossy()
            );
            assert!(matches!(
                result.sandbox,
                SandboxExecutionOutcome::Enforced { backend, .. } if backend == BackendId::BUBBLEWRAP
            ));
        }
        assert_eq!(std::fs::read_to_string(first_marker).unwrap(), "0");
        assert_eq!(std::fs::read_to_string(second_marker).unwrap(), "1");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn protected_mount_records_bounded_cold_and_warm_launch_latency() {
        if std::env::var("CODEGG_RUN_C009_BWRAP_NATIVE").as_deref() != Ok("1") {
            eprintln!(
                "skipped: set CODEGG_RUN_C009_BWRAP_NATIVE=1 for native Bubblewrap qualification"
            );
            return;
        }

        use crate::security::sandbox::{BackendId, SandboxConfig, SandboxMode};

        let fixture = tempfile::tempdir().expect("latency fixture");
        let workspace = fixture.path().join("workspace");
        std::fs::create_dir(&workspace).expect("latency workspace");
        let config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![workspace.to_string_lossy().into_owned()])
            .with_linux_protected_mount_view(true);

        for label in ["cold", "warm"] {
            let spec = config
                .launch_spec("/bin/sh", &["-c".into(), "true".into()], Some(&workspace))
                .expect("latency launch lease");
            let mut argv = vec![spec.target.as_os_str().to_owned()];
            argv.extend(spec.args.iter().map(OsString::from));
            let mut request = ManagedProcessRequest::new(
                argv,
                workspace.clone(),
                ProcessProvenance::new("c009-native", format!("launch-latency-{label}")),
            );
            request.timeout = Some(Duration::from_secs(15));
            request.sandbox = SandboxRequest::Required(spec);
            let started = std::time::Instant::now();
            let result = ManagedProcessService::run(request)
                .await
                .unwrap_or_else(|error| panic!("{label} launch failed: {error}"));
            let elapsed = started.elapsed();
            assert!(
                result.exit_status.success(),
                "{label} launch stderr: {}",
                result.stderr.to_string_lossy()
            );
            assert!(matches!(
                result.sandbox,
                SandboxExecutionOutcome::Enforced { backend, .. } if backend == BackendId::BUBBLEWRAP
            ));
            eprintln!("C009 {label} protected-mount launch elapsed: {elapsed:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn protected_mount_view_real_managed_process_handoff() {
        if std::env::var("CODEGG_RUN_C006_BWRAP_NATIVE").as_deref() != Ok("1") {
            eprintln!(
                "skipped: set CODEGG_RUN_C006_BWRAP_NATIVE=1 for native Bubblewrap qualification"
            );
            return;
        }

        use crate::security::sandbox::{BackendId, SandboxConfig, SandboxMode};

        fn shell_quote(path: &Path) -> String {
            format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
        }

        /// Wait until `path` exists, so a test can act on an observed
        /// precondition instead of a wall-clock guess.
        async fn wait_for_marker(path: &Path, timeout: Duration) {
            let start = std::time::Instant::now();
            while !path.exists() {
                assert!(
                    start.elapsed() < timeout,
                    "timed out waiting for the managed child to start: {} was never created",
                    path.display()
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        fn git_command() -> std::process::Command {
            std::process::Command::new(std::ffi::OsString::from("git"))
        }

        let workspace = tempfile::tempdir().expect("writable workspace");
        let outside = tempfile::tempdir().expect("outside directory");
        let initialized = git_command()
            .args(["init", "--quiet"])
            .arg(workspace.path())
            .status()
            .expect("run git init fixture");
        assert!(
            initialized.success(),
            "git init fixture failed: {initialized}"
        );
        let configured = git_command()
            .args(["-C"])
            .arg(workspace.path())
            .args(["config", "--local", "c006.fixture", "protected config"])
            .status()
            .expect("write fixture Git config");
        assert!(
            configured.success(),
            "Git config fixture failed: {configured}"
        );
        std::fs::write(
            workspace.path().join(".git/hooks/pre-commit"),
            "protected hook",
        )
        .expect("Git hook fixture");
        let outside_secret = outside.path().join("outside.secret");
        std::fs::write(&outside_secret, "outside secret").expect("outside secret fixture");
        std::os::unix::fs::symlink(&outside_secret, workspace.path().join("outside-link"))
            .expect("external symlink fixture");

        let script = format!(
            "set -eu\nworkspace={}\nprintf allowed > \"$workspace/allowed.txt\"\n\
             git -C \"$workspace\" --no-optional-locks status --porcelain >/dev/null\n\
             test \"$(git -C \"$workspace\" config --local c006.fixture)\" = 'protected config'\n\
             if printf changed > \"$workspace/.git/config\" 2>/dev/null; then exit 71; fi\n\
             if printf changed > \"$workspace/.git/hooks/pre-commit\" 2>/dev/null; then exit 72; fi\n\
             if printf changed > {}; then exit 73; fi\n\
             if cat \"$workspace/outside-link\" >/dev/null 2>&1; then exit 76; fi\n\
             test ! -e /proc/self/root && test ! -e /sys/kernel\n\
             test \"$(python3 -c 'print(\"python-ok\")')\" = python-ok\n\
             printf target-ran > \"$workspace/marker\"",
            shell_quote(workspace.path()),
            shell_quote(&outside_secret),
        );
        let config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![workspace.path().to_string_lossy().into_owned()])
            .with_linux_protected_mount_view(true);
        let spec = config
            .launch_spec("/bin/sh", &["-c".into(), script], Some(workspace.path()))
            .expect("protected mount launch lease");
        let mut argv = vec![spec.target.as_os_str().to_owned()];
        argv.extend(spec.args.iter().map(OsString::from));
        let mut request = ManagedProcessRequest::new(
            argv,
            workspace.path().to_owned(),
            ProcessProvenance::new("c006-native", "managed-process-handoff"),
        );
        request.timeout = Some(Duration::from_secs(15));
        request.sandbox = SandboxRequest::Required(spec.clone());

        // The precondition must be the one production applies. Re-deriving it
        // from `current_exe()` assumes the test binary sits in the profile
        // directory, which is not guaranteed for a test harness.
        let helper = crate::security::sandbox::sandbox_helper_path()
            .expect("the built sandbox helper must resolve as production resolves it");
        assert!(
            helper.is_file(),
            "built sandbox helper missing: {}",
            helper.display()
        );

        let (output_tx, mut output_rx) = tokio::sync::mpsc::channel(64);
        let result = ManagedProcessService::run_streaming(request, output_tx).await;
        let mut setup_stderr = Vec::new();
        while let Ok(chunk) = output_rx.try_recv() {
            if chunk.stream == OutputStream::Stderr {
                setup_stderr.extend_from_slice(&chunk.bytes);
            }
        }
        let result = result.unwrap_or_else(|error| {
            panic!(
                "real Bubblewrap protected mount launch failed: {error}; child stderr: {}",
                String::from_utf8_lossy(&setup_stderr)
            )
        });
        assert!(
            result.exit_status.success(),
            "child stderr: {}",
            result.stderr.to_string_lossy()
        );
        assert!(matches!(
            result.sandbox,
            SandboxExecutionOutcome::Enforced { backend, .. } if backend == BackendId::BUBBLEWRAP
        ));
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("allowed.txt")).unwrap(),
            "allowed"
        );
        let git_config = git_command()
            .args(["-C"])
            .arg(workspace.path())
            .args(["config", "--local", "c006.fixture"])
            .output()
            .expect("read host Git fixture config");
        assert!(git_config.status.success());
        assert_eq!(
            String::from_utf8_lossy(&git_config.stdout).trim(),
            "protected config"
        );
        assert_eq!(
            std::fs::read_to_string(workspace.path().join(".git/hooks/pre-commit")).unwrap(),
            "protected hook"
        );
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("marker")).unwrap(),
            "target-ran"
        );
        assert_eq!(
            std::fs::read_to_string(&outside_secret).unwrap(),
            "outside secret"
        );

        let child_hardlink_alias = workspace.path().join("child-git-config-alias");
        let mut hardlink_spec = spec.clone();
        hardlink_spec.args = vec![
            "-c".into(),
            format!(
                "if ln {} {}; then exit 78; fi",
                shell_quote(&workspace.path().join(".git/config")),
                shell_quote(&child_hardlink_alias),
            ),
        ];
        let mut hardlink_argv = vec![hardlink_spec.target.as_os_str().to_owned()];
        hardlink_argv.extend(hardlink_spec.args.iter().map(OsString::from));
        let mut hardlink_request = ManagedProcessRequest::new(
            hardlink_argv,
            workspace.path().to_owned(),
            ProcessProvenance::new("c006-native", "child-hardlink-alias"),
        );
        hardlink_request.sandbox = SandboxRequest::Required(hardlink_spec);
        let hardlink_result = ManagedProcessService::run(hardlink_request)
            .await
            .expect("child hardlink probe launch succeeds");
        assert!(hardlink_result.exit_status.success());
        assert!(
            !child_hardlink_alias.exists(),
            "child linked protected Git metadata into writable workspace"
        );

        let hardlink_marker = workspace.path().join("hardlink-must-not-run");
        let hardlink_alias = workspace.path().join("git-config-alias");
        std::fs::hard_link(workspace.path().join(".git/config"), &hardlink_alias)
            .expect("hardlink protected Git metadata");
        let mut hardlink_spec = spec.clone();
        hardlink_spec.args = vec![
            "-c".into(),
            format!("touch {}", shell_quote(&hardlink_marker)),
        ];
        let mut hardlink_argv = vec![hardlink_spec.target.as_os_str().to_owned()];
        hardlink_argv.extend(hardlink_spec.args.iter().map(OsString::from));
        let mut hardlink_request = ManagedProcessRequest::new(
            hardlink_argv,
            workspace.path().to_owned(),
            ProcessProvenance::new("c006-native", "hardlink-refusal"),
        );
        hardlink_request.sandbox = SandboxRequest::Required(hardlink_spec);
        assert!(ManagedProcessService::run(hardlink_request).await.is_err());
        assert!(
            !hardlink_marker.exists(),
            "target ran with aliased Git metadata"
        );
        std::fs::remove_file(hardlink_alias).expect("remove hardlink fixture");

        let nested_repo = workspace.path().join("nested-repo");
        std::fs::create_dir(&nested_repo).expect("nested repository directory");
        std::os::unix::fs::symlink(outside.path(), nested_repo.join(".git"))
            .expect("symlinked Git metadata fixture");
        let symlink_marker = workspace.path().join("symlink-must-not-run");
        let mut symlink_spec = spec.clone();
        symlink_spec.args = vec![
            "-c".into(),
            format!("touch {}", shell_quote(&symlink_marker)),
        ];
        let mut symlink_argv = vec![symlink_spec.target.as_os_str().to_owned()];
        symlink_argv.extend(symlink_spec.args.iter().map(OsString::from));
        let mut symlink_request = ManagedProcessRequest::new(
            symlink_argv,
            workspace.path().to_owned(),
            ProcessProvenance::new("c006-native", "symlink-refusal"),
        );
        symlink_request.sandbox = SandboxRequest::Required(symlink_spec);
        assert!(ManagedProcessService::run(symlink_request).await.is_err());
        assert!(
            !symlink_marker.exists(),
            "target ran with symlinked Git metadata"
        );
        std::fs::remove_file(nested_repo.join(".git")).expect("remove symlink fixture");
        std::fs::remove_dir(nested_repo).expect("remove nested repository fixture");

        for (name, pointer) in [
            ("malformed", "not a Git pointer\n".to_string()),
            ("oversized", format!("gitdir: {}\n", "x".repeat(5000))),
        ] {
            let nested = workspace.path().join(format!("nested-{name}"));
            std::fs::create_dir(&nested).expect("create malformed Git metadata fixture");
            std::fs::write(nested.join(".git"), pointer).expect("write malformed Git pointer");
            let marker = workspace.path().join(format!("{name}-must-not-run"));
            let mut invalid_spec = spec.clone();
            invalid_spec.args = vec!["-c".into(), format!("touch {}", shell_quote(&marker))];
            let mut invalid_argv = vec![invalid_spec.target.as_os_str().to_owned()];
            invalid_argv.extend(invalid_spec.args.iter().map(OsString::from));
            let mut invalid_request = ManagedProcessRequest::new(
                invalid_argv,
                workspace.path().to_owned(),
                ProcessProvenance::new("c009-native", format!("{name}-git-pointer-refusal")),
            );
            invalid_request.sandbox = SandboxRequest::Required(invalid_spec);
            assert!(
                ManagedProcessService::run(invalid_request).await.is_err(),
                "{name} linked-worktree pointer must refuse setup"
            );
            assert!(!marker.exists(), "target ran with {name} Git pointer");
            std::fs::remove_file(nested.join(".git")).expect("remove malformed Git pointer");
            std::fs::remove_dir(nested).expect("remove malformed Git metadata fixture");
        }

        let marker = workspace.path().join("must-not-run");
        let mut invalid_spec = spec;
        let identity = invalid_spec
            .path_identities
            .iter_mut()
            .find(|identity| identity.path == workspace.path())
            .expect("workspace identity snapshot");
        identity.inode = identity.inode.saturating_add(1);
        invalid_spec.args = vec!["-c".into(), format!("touch {}", shell_quote(&marker))];
        let mut invalid_argv = vec![invalid_spec.target.as_os_str().to_owned()];
        invalid_argv.extend(invalid_spec.args.iter().map(OsString::from));
        let mut invalid_request = ManagedProcessRequest::new(
            invalid_argv,
            workspace.path().to_owned(),
            ProcessProvenance::new("c006-native", "identity-failure"),
        );
        invalid_request.sandbox = SandboxRequest::Required(invalid_spec);
        let error = ManagedProcessService::run(invalid_request)
            .await
            .expect_err("changed grant identity must fail closed");
        assert!(matches!(error, ManagedProcessError::SandboxFailed(_)));
        assert!(!marker.exists(), "target ran after grant identity failure");

        let timeout_marker = workspace.path().join("timeout-must-not-run");
        let timeout_config = SandboxConfig::new()
            .with_enabled(true)
            .with_mode(SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![workspace.path().to_string_lossy().into_owned()])
            .with_linux_protected_mount_view(true);
        let timeout_script = format!("sleep 5; touch {}", shell_quote(&timeout_marker));
        let timeout_spec = timeout_config
            .launch_spec(
                "/bin/sh",
                &["-c".into(), timeout_script],
                Some(workspace.path()),
            )
            .expect("timeout launch lease");
        let mut timeout_argv = vec![timeout_spec.target.as_os_str().to_owned()];
        timeout_argv.extend(timeout_spec.args.iter().map(OsString::from));
        let mut timeout_request = ManagedProcessRequest::new(
            timeout_argv,
            workspace.path().to_owned(),
            ProcessProvenance::new("c006-native", "timeout-cleanup"),
        );
        timeout_request.sandbox = SandboxRequest::Required(timeout_spec);
        timeout_request.timeout = Some(Duration::from_millis(200));
        let timed_out = ManagedProcessService::run(timeout_request)
            .await
            .expect("timed out child is reaped");
        assert_eq!(timed_out.termination, TerminationReason::TimedOut);
        assert!(
            !timeout_marker.exists(),
            "target continued after managed timeout cleanup"
        );

        let cancel_marker = workspace.path().join("cancel-must-not-run");
        let cancel_started_marker = workspace.path().join("cancel-started");
        let cancel_script = format!(
            "touch {}; sleep 15; touch {}",
            shell_quote(&cancel_started_marker),
            shell_quote(&cancel_marker)
        );
        let cancel_spec = timeout_config
            .launch_spec(
                "/bin/sh",
                &["-c".into(), cancel_script],
                Some(workspace.path()),
            )
            .expect("cancellation launch lease");
        let mut cancel_argv = vec![cancel_spec.target.as_os_str().to_owned()];
        cancel_argv.extend(cancel_spec.args.iter().map(OsString::from));
        let cancellation = CancellationToken::new();
        let mut cancel_request = ManagedProcessRequest::new(
            cancel_argv,
            workspace.path().to_owned(),
            ProcessProvenance::new("c009-native", "cancellation-cleanup"),
        );
        cancel_request.sandbox = SandboxRequest::Required(cancel_spec);
        cancel_request.cancellation = cancellation.clone();
        let task = tokio::spawn(ManagedProcessService::run(cancel_request));
        // Wait until the child proves it is running before cancelling it.
        //
        // A fixed sleep is not a synchronisation point. The launch's sandbox
        // setup and spawn are not bounded, and this test runs concurrently
        // with the other `protected_mount_` regressions, so a cancellation
        // issued on a wall-clock deadline can land *inside* the launch
        // sequence. The launch then fails with a launch error instead of
        // reaping a cancelled child, and this test fails at the reaping
        // assertion without ever exercising the cancellation path it
        // exists to prove.
        //
        // Observing the child's own start marker makes the precondition
        // explicit instead of hopeful, and it strengthens what the
        // assertions mean: the marker proves the child really was running
        // when the cancellation landed, so the reaped result proves the
        // cancellation stopped a live child rather than merely that nothing
        // was started.
        wait_for_marker(&cancel_started_marker, Duration::from_secs(60)).await;
        cancellation.cancel();
        let cancelled = task
            .await
            .expect("cancelled native child task")
            .expect("cancelled child is reaped");
        assert_eq!(cancelled.termination, TerminationReason::Cancelled);
        assert!(
            !cancel_marker.exists(),
            "target continued after managed cancellation cleanup"
        );
    }

    #[cfg(unix)]
    fn create_user_path_shims(root: &Path) -> PathBuf {
        let bin = root.join("user-bin");
        std::fs::create_dir(&bin).expect("user PATH directory");
        for name in ["rm", "python"] {
            let executable = bin.join(name);
            std::fs::write(&executable, "#!/bin/sh\nexit 99\n").expect("shim source");
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
                .expect("shim executable permissions");
        }
        bin
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn noncontained_process_keeps_user_rm_first_in_path() {
        let root = tempfile::tempdir().expect("fixture root");
        let user_bin = create_user_path_shims(root.path());
        let mut process = ManagedProcessRequest::new(
            vec!["/bin/sh".into(), "-c".into(), "command -v rm".into()],
            root.path().to_path_buf(),
            ProcessProvenance::default(),
        );
        process.environment_policy =
            EnvironmentPolicy::sanitized().with_var("PATH", user_bin.as_os_str());

        let result = run(process).await.expect("uncontained process succeeds");
        assert!(result.exit_status.success());
        assert_eq!(
            result.stdout.to_string_lossy().trim(),
            user_bin.join("rm").to_string_lossy()
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test(flavor = "multi_thread")]
    async fn contained_process_pins_file_utilities_without_widening_write_roots() {
        #[cfg(target_os = "linux")]
        if crate::security::sandbox::probe_landlock().is_err() {
            return;
        }
        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside workspace");
        let user_bin = create_user_path_shims(workspace.path());
        let fixture = workspace.path().join("delete-me");
        let outside_target = outside.path().join("must-not-be-created");
        std::fs::write(&fixture, "delete inside workspace").expect("workspace fixture");
        let command = "printf '%s|%s|%s|%s\n' \"$CODEGG_SCRATCH_DIR\" \"$(command -v rm)\" \"$(command -v touch)\" \"$(command -v python)\"; rm \"$FIXTURE_PATH\" || exit 10; test ! -e \"$FIXTURE_PATH\" || exit 11; touch \"$OUTSIDE_PATH\" 2>/dev/null && exit 12; test ! -e \"$OUTSIDE_PATH\"";
        let config = crate::security::sandbox::SandboxConfig::new()
            .with_enabled(true)
            .with_mode(crate::security::sandbox::SandboxMode::WorkspaceWrite)
            .with_allowed_paths(vec![workspace.path().to_string_lossy().into_owned()]);
        let mut spec = config
            .launch_spec(
                "/bin/sh",
                &["-c".into(), command.into()],
                Some(workspace.path()),
            )
            .expect("sandbox launch spec");
        spec.deny_paths.clear();
        assert!(spec
            .write_paths
            .iter()
            .all(|path| !path.starts_with(outside.path())));
        assert!(spec
            .write_paths
            .iter()
            .all(|path| { !path.starts_with("/bin") && !path.starts_with("/usr/bin") }));

        let mut process = ManagedProcessRequest::new(
            vec!["/bin/sh".into(), "-c".into(), command.into()],
            workspace.path().to_path_buf(),
            ProcessProvenance::default(),
        );
        process.environment_policy = EnvironmentPolicy::sanitized()
            .with_var("PATH", user_bin.as_os_str())
            .with_var("FIXTURE_PATH", fixture.as_os_str())
            .with_var("OUTSIDE_PATH", outside_target.as_os_str());
        process.sandbox = SandboxRequest::Required(spec);
        let helper =
            crate::security::sandbox::sandbox_helper_path().expect("sandbox helper must resolve");
        let result = run_inner(process, None, Some(&helper))
            .await
            .expect("contained child completes");
        assert!(
            matches!(result.sandbox, SandboxExecutionOutcome::Enforced { .. }),
            "sandbox enforcement must be observed"
        );
        assert!(
            result.exit_status.success(),
            "exit={:?} stderr={}",
            result.exit_status.code(),
            result.stderr.to_string_lossy()
        );
        assert!(
            !fixture.exists(),
            "the system rm must delete a granted file"
        );
        assert!(
            !outside_target.exists(),
            "the contained child must not write outside its workspace"
        );
        let fields = result.stdout.to_string_lossy();
        let mut fields = fields.trim().split('|');
        let scratch = PathBuf::from(fields.next().expect("scratch path"));
        assert_eq!(
            PathBuf::from(fields.next().expect("resolved rm")),
            scratch.join("bin/rm")
        );
        assert_eq!(
            PathBuf::from(fields.next().expect("resolved touch")),
            scratch.join("bin/touch")
        );
        assert_eq!(
            PathBuf::from(fields.next().expect("resolved python")),
            user_bin.join("python")
        );
        assert!(fields.next().is_none());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn constrained_launch_gets_private_tmpdir_removed_after_reap() {
        if crate::security::sandbox::probe_landlock().is_err() {
            return;
        }
        let workspace = tempfile::tempdir().expect("workspace");
        let command =
            "printf '%s|%s' \"$TMPDIR\" \"$(stat -c %a \"$TMPDIR\")\"; test -w \"$TMPDIR\"";
        let config = crate::security::sandbox::SandboxConfig::new()
            .with_enabled(true)
            .with_mode(crate::security::sandbox::SandboxMode::ReadOnly)
            .with_allowed_paths(vec![workspace.path().to_string_lossy().to_string()]);
        let mut spec = config
            .launch_spec(
                "/bin/sh",
                &["-c".to_string(), command.to_string()],
                Some(workspace.path()),
            )
            .expect("launch spec");
        // This test isolates scratch creation and cleanup. Credential deny
        // fixtures are covered by the sandbox policy/helper tests; avoiding
        // host-home inspection here keeps the test portable to containers
        // where HOME points at a directory the runner cannot inspect.
        spec.deny_paths.clear();
        let mut request = ManagedProcessRequest::new(
            vec!["/bin/sh".into(), "-c".into(), command.into()],
            workspace.path().to_path_buf(),
            ProcessProvenance::default(),
        );
        request.sandbox = SandboxRequest::Required(spec);
        let helper = crate::security::sandbox::sandbox_helper_path()
            .expect("the built sandbox helper must resolve as production resolves it");

        let result = run_inner(request, None, Some(&helper))
            .await
            .expect("contained process succeeds");
        assert!(
            result.exit_status.success(),
            "{}",
            result.stderr.to_string_lossy()
        );
        assert!(matches!(
            result.sandbox,
            SandboxExecutionOutcome::Enforced { .. }
        ));
        let stdout = result.stdout.to_string_lossy();
        let (scratch, mode) = stdout.split_once('|').expect("TMPDIR and mode");
        let scratch_root = Path::new(scratch)
            .parent()
            .expect("private scratch has a parent");
        assert_eq!(
            std::fs::canonicalize(scratch_root).expect("scratch parent canonicalizes"),
            std::fs::canonicalize(std::env::temp_dir()).expect("system temp root canonicalizes"),
            "scratch must be created under the system temporary root: {scratch}"
        );
        assert_eq!(mode, "700", "scratch permissions must be private: {stdout}");
        assert!(
            !Path::new(scratch).exists(),
            "private scratch should be removed after the target is reaped"
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test(flavor = "multi_thread")]
    async fn constrained_launch_gets_private_tmpdir_removed_after_reap_on_macos() {
        let workspace = tempfile::tempdir().expect("workspace");
        let command =
            "printf '%s|%s' \"$TMPDIR\" \"$(stat -f %Lp \"$TMPDIR\")\"; test -w \"$TMPDIR\"";
        let config = crate::security::sandbox::SandboxConfig::new()
            .with_enabled(true)
            .with_mode(crate::security::sandbox::SandboxMode::ReadOnly)
            .with_allowed_paths(vec![workspace.path().to_string_lossy().to_string()]);
        let mut spec = config
            .launch_spec(
                "/bin/sh",
                &["-c".to_string(), command.to_string()],
                Some(workspace.path()),
            )
            .expect("launch spec");
        // The helper sandbox tests cover credential denials. This lifecycle
        // probe isolates the managed scratch contract from host-home access.
        spec.deny_paths.clear();
        let mut request = ManagedProcessRequest::new(
            vec!["/bin/sh".into(), "-c".into(), command.into()],
            workspace.path().to_path_buf(),
            ProcessProvenance::default(),
        );
        request.sandbox = SandboxRequest::Required(spec);
        let helper = crate::security::sandbox::sandbox_helper_path()
            .expect("the built sandbox helper must resolve as production resolves it");

        let result = run_inner(request, None, Some(&helper))
            .await
            .expect("contained process succeeds");
        assert!(
            result.exit_status.success(),
            "{}",
            result.stderr.to_string_lossy()
        );
        assert!(matches!(
            result.sandbox,
            SandboxExecutionOutcome::Enforced { .. }
        ));
        let stdout = result.stdout.to_string_lossy();
        let (scratch, mode) = stdout.split_once('|').expect("TMPDIR and mode");
        let scratch_root = Path::new(scratch)
            .parent()
            .expect("private scratch has a parent");
        assert_eq!(
            std::fs::canonicalize(scratch_root).expect("scratch parent canonicalizes"),
            std::fs::canonicalize(std::env::temp_dir()).expect("system temp root canonicalizes"),
            "scratch must be created under the system temporary root: {scratch}"
        );
        assert_eq!(mode, "700", "scratch permissions must be private: {stdout}");
        assert!(
            !Path::new(scratch).exists(),
            "private scratch should be removed after the target is reaped"
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_and_cancellation_kill_the_process_group() {
        let mut timed_out = request("sleep 10");
        timed_out.timeout = Some(Duration::from_millis(50));
        let result = run(timed_out).await.expect("timeout result");
        assert_eq!(result.termination, TerminationReason::TimedOut);
        assert!(!result.exit_status.success());

        let cancellation = CancellationToken::new();
        let mut cancelled = request("sleep 10");
        cancelled.cancellation = cancellation.clone();
        let task = tokio::spawn(run(cancelled));
        sleep(Duration::from_millis(50)).await;
        cancellation.cancel();
        let result = task
            .await
            .expect("join cancellation task")
            .expect("cancel result");
        assert_eq!(result.termination, TerminationReason::Cancelled);
        assert!(!result.exit_status.success());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn output_is_bounded_while_the_pipe_is_drained() {
        let mut request = request("head -c 100000 /dev/zero");
        request.output_policy = OutputPolicy::new(64);
        let result = run(request).await.expect("bounded output result");

        assert_eq!(result.stdout.total_bytes, 100_000);
        assert!(result.stdout.is_truncated());
        assert!(result.stdout.retained_bytes() <= 64);
        assert_eq!(
            result.stdout.omitted_bytes + result.stdout.retained_bytes(),
            100_000
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn stdout_and_stderr_have_independent_limits_and_invalid_utf8_is_lossy() {
        let mut request = request("printf '\\377\\376'; head -c 4096 /dev/zero; printf 'e' >&2; head -c 4096 /dev/zero >&2");
        request.output_policy = OutputPolicy::with_limits(32, 48);
        let result = run(request).await.expect("dual-stream result");

        assert!(result.stdout.is_truncated());
        assert!(result.stderr.is_truncated());
        assert!(result.stdout.retained_bytes() <= 32);
        assert!(result.stderr.retained_bytes() <= 48);
        assert!(result.stdout.to_string_lossy().contains('\u{fffd}'));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn terminate_on_overflow_reports_the_stream() {
        let mut request = request("head -c 100000 /dev/zero");
        request.output_policy = OutputPolicy::new(64).terminate_on_overflow();
        let result = run(request).await.expect("overflow result");
        assert_eq!(
            result.termination,
            TerminationReason::OutputLimitExceeded {
                stream: OutputStream::Stdout
            }
        );
        assert!(result.stdout.retained_bytes() <= 64);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn stdin_is_written_by_the_managed_service() {
        let mut request = request("read value; printf '%s' \"$value\"");
        request.stdin = StdinPolicy::Bytes(b"managed-input\n".to_vec());
        let result = run(request).await.expect("stdin result");
        assert_eq!(result.stdout.to_string_lossy(), "managed-input");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn streaming_forwards_bounded_output_and_retains_final_result() {
        let mut request = request("printf 'stdout'; printf 'stderr' >&2");
        request.output_policy = OutputPolicy::new(64);
        let (tx, mut rx) = mpsc::channel(16);
        let result = ManagedProcessService::run_streaming(request, tx)
            .await
            .expect("streaming process result");

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        while let Some(chunk) = rx.recv().await {
            match chunk.stream {
                OutputStream::Stdout => stdout.extend(chunk.bytes),
                OutputStream::Stderr => stderr.extend(chunk.bytes),
            }
        }
        assert_eq!(stdout, b"stdout");
        assert_eq!(stderr, b"stderr");
        assert_eq!(result.stdout.to_string_lossy(), "stdout");
        assert_eq!(result.stderr.to_string_lossy(), "stderr");
    }

    #[test]
    fn bounded_output_retains_latest_tail_without_shifting() {
        let mut output = BoundedOutput::with_capacity(64);
        let bytes: Vec<u8> = (0..=255).cycle().take(1_000_000).collect();
        for chunk in bytes.chunks(8192) {
            output.append(chunk, 64);
        }

        assert_eq!(output.retained_bytes(), 64);
        assert_eq!(output.head, bytes[..32]);
        assert_eq!(
            output.tail.iter().copied().collect::<Vec<_>>(),
            bytes[bytes.len() - 32..]
        );
        assert_eq!(output.omitted_bytes, bytes.len() - 64);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn empty_argv_is_rejected_before_spawn() {
        let request = ManagedProcessRequest::new(
            Vec::new(),
            std::env::current_dir().expect("test cwd"),
            ProcessProvenance::default(),
        );
        assert!(matches!(
            run(request).await,
            Err(ManagedProcessError::EmptyArgv)
        ));
    }

    #[cfg(all(windows, feature = "windows-sandbox-test-support"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn c013_forensic_existing_object_acl_and_alias_probe() {
        let fixture = tempfile::tempdir().expect("C013 disposable fixture");
        let workspace = fixture.path().join("workspace");
        let credentials = fixture.path().join("credentials");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::create_dir(&credentials).unwrap();
        let allowed_file = workspace.join("allowed-workspace-file.txt");
        std::fs::write(&allowed_file, "synthetic-workspace-file").unwrap();
        let credential = credentials.join("synthetic-secret.txt");
        let protected = credentials.join("protected-secret.txt");
        std::fs::write(&credential, "synthetic-c013-secret").unwrap();
        std::fs::write(&protected, "synthetic-protected-secret").unwrap();

        let protect = std::process::Command::new("icacls.exe")
            .arg(&protected)
            .arg("/inheritance:d")
            .output()
            .expect("icacls is available on the native Windows runner");
        assert!(
            protect.status.success(),
            "failed to make the synthetic child DACL protected: {}",
            String::from_utf8_lossy(&protect.stderr)
        );

        let hardlink = workspace.join("hardlink-secret.txt");
        std::fs::hard_link(&credential, &hardlink).expect("NTFS hardlink fixture");
        let alternate_stream = PathBuf::from(format!("{}:c013", credential.display()));
        std::fs::write(&alternate_stream, "synthetic-c013-ads").expect("NTFS ADS fixture");
        let junction = workspace.join("credential-junction");
        let junction_result = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&credentials)
            .output()
            .expect("cmd.exe is present on the native Windows runner");
        assert!(
            junction_result.status.success(),
            "failed to create disposable junction: {}",
            String::from_utf8_lossy(&junction_result.stderr)
        );

        let executable = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .expect("SystemRoot is set")
            .join("System32")
            .join("cmd.exe");
        let script = [
            r#"if defined C013_START_MARKER echo started>"%C013_START_MARKER%""#,
            r#"type "%C013_ALLOWED%" >nul 2>nul && echo allowed=readable || echo allowed=denied"#,
            r#"type "%C013_DIRECT%" >nul 2>nul && echo direct=leaked || echo direct=denied"#,
            r#"type "%C013_JUNCTION%" >nul 2>nul && echo junction=leaked || echo junction=denied"#,
            r#"type "%C013_HARDLINK%" >nul 2>nul && echo hardlink=leaked || echo hardlink=denied"#,
            r#"type "%C013_PROTECTED%" >nul 2>nul && echo protected=leaked || echo protected=denied"#,
            r#"type "%C013_ADS%" >nul 2>nul && echo ads=leaked || echo ads=denied"#,
            r#"type "%C013_DENY_ROOT%\created-after-lease.txt" >nul 2>nul && echo postLease=leaked || echo postLease=denied"#,
            r#"type nul > "%C013_DENY_ROOT%\created-after-launch.txt" 2>nul && echo new=created || echo new=creation-denied"#,
        ]
        .join("\r\n");
        let probe_script = workspace.join("c013-probe.cmd");
        std::fs::write(&probe_script, script).expect("write disposable C013 probe script");
        let observed_objects = [
            &credentials,
            &credential,
            &protected,
            &hardlink,
            &junction,
            &allowed_file,
            &probe_script,
        ];
        let before = observed_objects
            .iter()
            .map(|path| windows_acl_lease::forensic_object_snapshot(path).unwrap())
            .collect::<Vec<_>>();
        for snapshot in &before {
            eprintln!("C013 pre-lease object: {snapshot}");
        }
        let args = vec![
            OsString::from("/d"),
            OsString::from("/c"),
            probe_script.as_os_str().to_owned(),
        ];
        let request_for = |include_deny_root: bool| {
            let mut request = ManagedProcessRequest::new(
                std::iter::once(executable.clone().into_os_string())
                    .chain(args.iter().cloned())
                    .collect(),
                std::env::var_os("SystemRoot")
                    .map(PathBuf::from)
                    .expect("SystemRoot is set")
                    .join("System32"),
                ProcessProvenance::new("windows-c013-forensic", "existing-object-access"),
            );
            request.timeout = Some(Duration::from_secs(15));
            request.sandbox = SandboxRequest::Required(SandboxLaunchSpec {
                env: Vec::new(),
                linux_protected_mount_view: false,
                linux_process_isolation: false,
                linux_offline_network: false,
                protected_readonly_paths: Vec::new(),
                path_identities: Vec::new(),
                expected_created_git_pointers: Vec::new(),
                target: executable.clone(),
                args: args
                    .iter()
                    .map(|argument| argument.to_string_lossy().into_owned())
                    .collect(),
                read_paths: Vec::new(),
                write_paths: vec![workspace.clone()],
                deny_paths: include_deny_root
                    .then(|| credentials.clone())
                    .into_iter()
                    .collect(),
            });
            request.environment_policy = EnvironmentPolicy::sanitized()
                .with_var("C013_ALLOWED", allowed_file.as_os_str())
                .with_var("C013_DIRECT", credential.as_os_str())
                .with_var(
                    "C013_JUNCTION",
                    junction.join("synthetic-secret.txt").as_os_str(),
                )
                .with_var("C013_HARDLINK", hardlink.as_os_str())
                .with_var("C013_PROTECTED", protected.as_os_str())
                .with_var("C013_ADS", alternate_stream.as_os_str())
                .with_var("C013_DENY_ROOT", credentials.as_os_str());
            request
        };

        let start_marker = fixture.path().join("unexpected-child-start.txt");
        let mut populated_workspace_request = request_for(false);
        populated_workspace_request.environment_policy = populated_workspace_request
            .environment_policy
            .clone()
            .with_var("C013_START_MARKER", start_marker.as_os_str());
        let error = run_windows_test_restricted(populated_workspace_request, None)
            .await
            .expect_err("populated workspace lease root must fail closed before spawn");
        assert!(matches!(error, ManagedProcessError::SandboxFailed(_)));
        assert!(
            !start_marker.exists(),
            "populated workspace child did not start"
        );
        let after_rejection = observed_objects
            .iter()
            .map(|path| windows_acl_lease::forensic_object_snapshot(path).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            after_rejection, before,
            "rejected populated root must not mutate ACLs"
        );

        let grant_only_result = run_windows_test_restricted_forensic(request_for(false))
            .await
            .expect("grant-only C013 fixture completes");
        assert!(
            grant_only_result.exit_status.success(),
            "C013 grant-only child exited {:?}; stdout={:?}; stderr={:?}",
            grant_only_result.exit_status,
            grant_only_result.stdout.to_string_lossy(),
            grant_only_result.stderr.to_string_lossy()
        );
        let grant_only = grant_only_result.stdout.to_string_lossy();
        eprintln!("C013 grant-only candidate results: {grant_only}");
        assert!(grant_only.contains("allowed=readable") || grant_only.contains("allowed=denied"));
        for label in ["direct", "junction", "hardlink", "protected", "ads"] {
            assert!(
                grant_only.contains(&format!("{label}=denied")),
                "grant-only C013 read leaked through {label}: {grant_only}"
            );
        }
        assert!(matches!(
            grant_only_result.sandbox,
            SandboxExecutionOutcome::TestOnlyAppContainer {
                token_verified: true,
                job_verified: true,
                ..
            }
        ));

        let result = run_windows_test_restricted_forensic(request_for(true))
            .await
            .expect("isolated C013 forensic child completes");
        assert!(
            result.exit_status.success(),
            "C013 deny-lease child exited {:?}; stdout={:?}; stderr={:?}",
            result.exit_status,
            result.stdout.to_string_lossy(),
            result.stderr.to_string_lossy()
        );
        let observations = result.stdout.to_string_lossy();
        eprintln!("C013 restricted-child access results: {observations}");
        assert!(
            observations.contains("allowed=readable") || observations.contains("allowed=denied")
        );
        for label in [
            "direct",
            "junction",
            "hardlink",
            "protected",
            "ads",
            "postLease",
        ] {
            assert!(
                observations.contains(&format!("{label}=denied")),
                "deny-lease C013 read leaked through {label}: {observations}"
            );
        }
        assert!(observations.contains("new=creation-denied"));
        assert!(matches!(
            result.sandbox,
            SandboxExecutionOutcome::TestOnlyAppContainer {
                token_verified: true,
                job_verified: true,
                ..
            }
        ));

        let after = observed_objects
            .iter()
            .map(|path| windows_acl_lease::forensic_object_snapshot(path).unwrap())
            .collect::<Vec<_>>();
        for snapshot in &after {
            eprintln!("C013 post-restore object: {snapshot}");
        }
        if after != before {
            eprintln!(
                "C013 finding: root-level DACL restoration left descendant descriptor/control drift"
            );
        }
        assert_ne!(
            after, before,
            "C013 diagnostic expects to reproduce the current root-only restoration limitation"
        );
    }

    /// The closure runs on every tier, so it must leave the two channel
    /// descriptors on their fixed numbers and close everything else.
    ///
    /// The child only *observes* the descriptors: a closure that took the
    /// status or acknowledgment number would break every contained launch,
    /// and one that kept the caller's file table would hand the target a
    /// descriptor the policy never approved.
    #[cfg(unix)]
    #[allow(unsafe_code)]
    #[tokio::test(flavor = "current_thread")]
    async fn descriptor_closure_preserves_the_channel_and_closes_the_rest() {
        let (status_reader, status_writer) = std::io::pipe().expect("status pipe");
        let (ack_reader, _ack_writer) = std::io::pipe().expect("acknowledgment pipe");
        let held = std::fs::File::open("/etc/hosts").expect("fixture file");
        let inherited = unsafe { libc::fcntl(held.as_raw_fd(), libc::F_DUPFD, 200) };
        assert!(
            inherited >= 200,
            "the fixture descriptor must sit above the channel numbers: {}",
            io::Error::last_os_error()
        );
        if unsafe { libc::fcntl(inherited, libc::F_SETFD, 0) } < 0 {
            panic!(
                "the fixture descriptor must not be close-on-exec: {}",
                io::Error::last_os_error()
            );
        }

        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(
                "for n in 3 198 200; do \
                 if [ -e /dev/fd/$n ]; then echo \"FD$n-OPEN\"; \
                 else echo \"FD$n-CLOSED\"; fi; done",
            )
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        configure_status_fds(
            &mut command,
            status_writer.as_raw_fd(),
            Some(ack_reader.as_raw_fd()),
            true,
        );
        let output = command.output().await.expect("child process");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("FD3-OPEN"),
            "the status descriptor must survive the closure: {stdout}"
        );
        assert!(
            stdout.contains("FD198-OPEN"),
            "the acknowledgment descriptor must survive the closure: {stdout}"
        );
        assert!(
            stdout.contains("FD200-CLOSED"),
            "an unapproved descriptor must be closed before exec: {stdout}"
        );

        unsafe {
            libc::close(inherited);
        }
        drop(status_reader);
    }
}
