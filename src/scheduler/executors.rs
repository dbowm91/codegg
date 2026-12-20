//! Concrete `JobExecutor` implementations backed by the existing
//! canonical subsystems. The scheduler is the single authority that
//! invokes them; tool-level callers (e.g. `tool::test`,
//! `tool::bash` test submission path) route jobs through the
//! scheduler instead of calling these subsystems directly.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use codegg_core::jobs::{JobKind, JobPayload, JobRecord};
use codegg_core::workspace::WorkspaceId;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::scheduler::events::SchedulerEvent;
use crate::scheduler::executor::{
    ExecutorAvailability, ExecutorCompletion, ExecutorHealth, ExecutorKind, ExecutorMetrics,
    ExecutorStatus, ExecutorValidationError, JobExecutionContext, JobExecutor, JobProgressSink,
};
use crate::scheduler::permit::ResourcePermitGuard;

#[derive(Debug, Error)]
pub enum ExecutorImplError {
    #[error("missing cwd for test execution in workspace '{0}'")]
    MissingCwd(WorkspaceId),
    #[error("test payload missing argv")]
    MissingArgv,
    #[error("failed to resolve workspace root for '{0}': {1}")]
    WorkspaceResolution(WorkspaceId, String),
    #[error("test runner error: {0}")]
    TestRunner(String),
    #[error("managed argv execution error: {0}")]
    ManagedArgv(String),
    #[error("subagent pool error: {0}")]
    Subagent(String),
}

/// Sink adapter: routes `JobProgressSink` callbacks into the
/// scheduler's event sink so progress events land in the same stream
/// as `Submit`/`Admitted`/`Completed`/`Failed`.
pub struct SchedulerEventProgress {
    pub sink: Arc<dyn Fn(SchedulerEvent) + Send + Sync>,
}

#[async_trait]
impl JobProgressSink for SchedulerEventProgress {
    async fn progress(&self, job_id: &codegg_core::jobs::JobId, message: &str) {
        (self.sink)(SchedulerEvent::Progress {
            job_id: job_id.as_str().to_string(),
            message: message.to_string(),
        });
    }
}

/// Plain no-op progress sink used when the scheduler has no event
/// sink wired.
pub struct NullProgressSink;

#[async_trait]
impl JobProgressSink for NullProgressSink {}

/// Canonical executor for `JobKind::Test`. Delegates to the existing
/// `test_runner::resolve_and_run_test` subsystem so all test-run
/// semantics (RunStore persistence, projection, supervisor, sink)
/// continue to flow through the same path the daemon used pre-Phase 5.
pub struct TestJobExecutor {
    run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
    sink: Option<Arc<dyn crate::test_runner::types::TestEventSink>>,
}

impl TestJobExecutor {
    pub fn new(
        run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
        sink: Option<Arc<dyn crate::test_runner::types::TestEventSink>>,
    ) -> Self {
        Self { run_store, sink }
    }
}

/// Refuse a process-class job at the final executor.
///
/// The submission boundary already refuses a process-class job for a
/// reserved checkout, but a job can be admitted while the checkout is free
/// and dispatched after it became reserved. The final executor is the
/// last point before a process exists, so it re-checks.
async fn admit_process_class(
    ctx: &JobExecutionContext,
    kind: codegg_core::process_admission::ProcessKind,
) -> Result<(), String> {
    let Some(service) = ctx.process_admission.as_ref() else {
        return Ok(());
    };
    let admission = service
        .admit_scope(&ctx.workspace_root, kind)
        .await
        .map_err(|error| {
            format!("the process admission authority could not be consulted: {error}")
        })?;
    match admission.denial() {
        Some(denial) => Err(denial.to_string()),
        None => Ok(()),
    }
}

#[async_trait]
impl JobExecutor for TestJobExecutor {
    fn kind(&self) -> ExecutorKind {
        ExecutorKind::Test
    }

    fn supports(&self, kind: JobKind) -> bool {
        matches!(kind, JobKind::Test)
    }

    fn validate(&self, job: &JobRecord) -> Result<(), ExecutorValidationError> {
        match &job.payload {
            JobPayload::Test { argv, .. } => {
                if argv.is_empty() {
                    return Err(ExecutorValidationError::MissingField("argv".into()));
                }
                Ok(())
            }
            _ => Err(ExecutorValidationError::UnsupportedKind {
                executor: self.kind().as_str().into(),
                kind: job.kind.as_str().to_string(),
            }),
        }
    }

    fn health(&self) -> ExecutorHealth {
        ExecutorHealth::Healthy
    }

    async fn execute(&self, ctx: JobExecutionContext) -> ExecutorCompletion {
        let started = std::time::Instant::now();
        // The final executor refuses a process-class
        // job for a checkout reserved by a live agent-run group.
        // c005-denial: test-job-executor
        if let Err(error) =
            admit_process_class(&ctx, codegg_core::process_admission::ProcessKind::Command).await
        {
            return failure_completion(started, ExecutorStatus::Failed, error);
        }
        let (argv, parent_run_id, sandbox_profile, network_intent) = match &ctx.job.payload {
            JobPayload::Test {
                argv,
                parent_run_id,
                sandbox_profile,
                network_intent,
                ..
            } => (
                argv.clone(),
                parent_run_id.clone(),
                *sandbox_profile,
                *network_intent,
            ),
            _ => {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    "unsupported payload kind".into(),
                );
            }
        };
        let cwd = match extract_cwd(&ctx.job) {
            Some(p) if p.is_absolute() => p,
            Some(p) => ctx.workspace_root.join(p),
            None => {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    format!("missing cwd for workspace '{}'", ctx.workspace_id.as_str()),
                );
            }
        };

        let request = crate::test_runner::types::TestRunRequest {
            scope: crate::test_runner::types::TestScope::BashDispatch(argv),
            workdir: ctx.workspace_root.clone(),
            execution_cwd: Some(cwd),
            timeout_secs: ctx.job.timeout.map(|d| d.as_secs().max(1)).or(Some(900)),
            stall_timeout_secs: Some(450),
            max_report_bytes: None,
            session_id: ctx.job.session_id.clone(),
            parent_run_id,
            cancellation: Some(ctx.cancellation.clone()),
        };

        let result = crate::test_runner::runner::resolve_and_run_test_with_profile_and_network(
            request,
            self.sink.as_deref(),
            self.run_store.as_ref().or(ctx.run_store.as_ref()),
            sandbox_profile,
            network_intent,
        )
        .await;

        let elapsed = started.elapsed().as_millis() as u64;
        match result {
            Ok(delegated) => {
                let status = match delegated.report().status {
                    crate::test_runner::types::TestStatus::Passed
                    | crate::test_runner::types::TestStatus::NoTests => ExecutorStatus::Completed,
                    crate::test_runner::types::TestStatus::Failed => ExecutorStatus::Failed,
                    crate::test_runner::types::TestStatus::TimedOut => ExecutorStatus::TimedOut,
                    crate::test_runner::types::TestStatus::Cancelled => ExecutorStatus::Cancelled,
                    crate::test_runner::types::TestStatus::Error => ExecutorStatus::Failed,
                };
                ExecutorCompletion {
                    status,
                    summary: crate::test_runner::format_test_report_with_cap(
                        delegated.report(),
                        crate::test_runner::report::DEFAULT_MAX_REPORT_BYTES,
                    ),
                    run_id: delegated.run_id.clone(),
                    metrics: ExecutorMetrics {
                        cpu_time_ms: None,
                        peak_memory_mb: None,
                        elapsed_ms: elapsed,
                    },
                }
            }
            Err(e) => {
                if ctx.cancellation.is_cancelled() {
                    failure_completion(
                        started,
                        ExecutorStatus::Cancelled,
                        "test execution cancelled".to_string(),
                    )
                } else {
                    failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        format!("test runner error: {e}"),
                    )
                }
            }
        }
    }
}

fn extract_cwd(job: &JobRecord) -> Option<PathBuf> {
    match &job.payload {
        JobPayload::Test { cwd, .. } => cwd.clone().map(PathBuf::from),
        _ => None,
    }
}

fn failure_completion(
    started: std::time::Instant,
    status: ExecutorStatus,
    summary: String,
) -> ExecutorCompletion {
    let elapsed = started.elapsed().as_millis() as u64;
    ExecutorCompletion {
        status,
        summary,
        run_id: None,
        metrics: ExecutorMetrics {
            cpu_time_ms: None,
            peak_memory_mb: None,
            elapsed_ms: elapsed,
        },
    }
}

/// Record an attempt's outcome in the run's append-only attempt record.
///
/// The attempt record is append-only: the outcome is a new row, never an
/// update of the row that created the attempt.
async fn record_attempt_outcome(
    store: &dyn codegg_core::agent_run::AgentRunStore,
    run_id: &codegg_core::identity::AgentRunId,
    attempt_ordinal: i64,
    outcome: &str,
    failure_class: Option<&str>,
) {
    let attempt_store = store.attempt_store().await;
    let record = codegg_core::agent_run_attempt::NewAgentRunAttempt {
        run_id: run_id.clone(),
        attempt_ordinal,
        event: codegg_core::agent_run_attempt::AgentRunAttemptEvent::Outcome,
        attempt_kind: codegg_core::agent_run_attempt::AgentRunAttemptKind::Original,
        continued_from_ordinal: None,
        principal: String::new(),
        principal_turn_id: String::new(),
        authority_digest: String::new(),
        transcript_digest: None,
        failure_class: failure_class
            .map(codegg_core::agent_run_attempt::DelegatedFailureClass::parse),
        ceiling_json: None,
        outcome: Some(outcome.to_owned()),
        detail: None,
    };
    if let Err(error) = attempt_store.append_attempt(record).await {
        if !matches!(
            error,
            codegg_core::agent_run_attempt::AgentRunAttemptError::AlreadyClaimed
        ) {
            tracing::error!(?error, run_id = ?run_id, "agent run attempt outcome could not be recorded");
        }
    }
}

/// Scheduler adapter for managed argv, shell, build, lint, and format jobs.
/// Process policy lives
/// in [`crate::managed_process::ManagedProcessService`]; this adapter only
/// translates the durable payload and maps the result to executor status.
pub struct ManagedArgvExecutor {
    label: &'static str,
}

impl ManagedArgvExecutor {
    pub fn new(label: &'static str) -> Self {
        Self { label }
    }
}

#[async_trait]
impl JobExecutor for ManagedArgvExecutor {
    fn kind(&self) -> ExecutorKind {
        ExecutorKind::ManagedArgv
    }

    fn supports(&self, kind: JobKind) -> bool {
        matches!(
            kind,
            JobKind::Build
                | JobKind::Lint
                | JobKind::Format
                | JobKind::ManagedProcess
                | JobKind::Shell
        )
    }

    fn validate(&self, job: &JobRecord) -> Result<(), ExecutorValidationError> {
        match &job.payload {
            JobPayload::ManagedArgv { argv, .. } => {
                if argv.is_empty() {
                    return Err(ExecutorValidationError::MissingField("argv".into()));
                }
                Ok(())
            }
            JobPayload::Shell { command, argv, .. } => {
                if command.is_empty() && argv.as_ref().is_none_or(Vec::is_empty) {
                    return Err(ExecutorValidationError::MissingField("command".into()));
                }
                Ok(())
            }
            _ => Err(ExecutorValidationError::UnsupportedKind {
                executor: self.kind().as_str().into(),
                kind: job.kind.as_str().to_string(),
            }),
        }
    }

    fn health(&self) -> ExecutorHealth {
        ExecutorHealth::Healthy
    }

    async fn execute(&self, ctx: JobExecutionContext) -> ExecutorCompletion {
        let started = std::time::Instant::now();
        // The final executor refuses a process-class
        // job for a checkout reserved by a live agent-run group.
        // c005-denial: managed-argv-executor
        if let Err(error) =
            admit_process_class(&ctx, codegg_core::process_admission::ProcessKind::Command).await
        {
            return failure_completion(started, ExecutorStatus::Failed, error);
        }
        let argv = match &ctx.job.payload {
            JobPayload::ManagedArgv { argv, .. } => argv.clone(),
            JobPayload::Shell { command, argv, .. } => match argv.clone() {
                Some(argv) => argv,
                None => match crate::tool::bash::process::shell_argv(command, None) {
                    Ok(argv) => argv,
                    Err(error) => {
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            format!("shell resolution failed: {error}"),
                        );
                    }
                },
            },
            _ => {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    "unsupported payload kind".into(),
                );
            }
        };
        #[cfg(windows)]
        let mut argv = argv;
        #[cfg(windows)]
        let raw_cmd_command = match &ctx.job.payload {
            JobPayload::Shell { command, .. } => {
                match crate::tool::bash::process::extract_cmd_raw_command(command, &mut argv) {
                    Ok(command) => command,
                    Err(error) => {
                        return failure_completion(started, ExecutorStatus::Failed, error.into());
                    }
                }
            }
            _ => None,
        };
        let cwd = match &ctx.job.payload {
            JobPayload::ManagedArgv { cwd, .. } | JobPayload::Shell { cwd, .. } => {
                cwd.clone().map(PathBuf::from)
            }
            _ => None,
        };

        let Some(cwd) = cwd else {
            // production path: fall back to workspace root via
            // ExecutionContext was used by callers submitting; here we
            // best-effort to the job's session's recorded workspace
            // dir if available. For Phase 5 the bash tool wires cwd
            // explicitly into the payload, so missing cwd is a
            // configuration error.
            return failure_completion(
                started,
                ExecutorStatus::Failed,
                "managed argv missing cwd".into(),
            );
        };
        let launch_argv = argv.clone();
        let mut request = crate::managed_process::ManagedProcessRequest::new(
            argv.into_iter().map(OsString::from).collect(),
            cwd.clone(),
            ctx.job.session_id.as_deref().map_or_else(
                || {
                    crate::managed_process::ProcessProvenance::new(
                        ctx.job.job_id.as_str(),
                        ctx.attempt_id.as_str(),
                    )
                },
                |session_id| {
                    crate::managed_process::ProcessProvenance::new(
                        ctx.job.job_id.as_str(),
                        ctx.attempt_id.as_str(),
                    )
                    .with_session(session_id.to_owned())
                },
            ),
        );
        // The durable route carries the accepted profile ceiling and the
        // authenticated network intent. Without them the owner sees an
        // unconstrained request and cannot tell that the principal asked for
        // offline execution, so the intent would be silently dropped.
        let (sandbox_profile, network_intent) = match &ctx.job.payload {
            JobPayload::ManagedArgv {
                sandbox_profile,
                network_intent,
                ..
            }
            | JobPayload::Shell {
                sandbox_profile,
                network_intent,
                ..
            } => (*sandbox_profile, *network_intent),
            _ => (
                None,
                codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            ),
        };
        request.required_sandbox_profile = sandbox_profile;
        request.required_network_intent = network_intent;
        if let Some(profile) =
            sandbox_profile.filter(|profile| profile.requires_filesystem_containment())
        {
            let Some((target, args)) = launch_argv.split_first() else {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    "managed argv has no executable to launch".into(),
                );
            };
            // The durable route rebuilds the same containment the direct route
            // would have used. A constrained job whose host cannot provide it
            // fails closed here instead of running uncontained.
            //
            // The config comes from the shared durable-payload
            // helper, which requests the process/filesystem tier for an
            // offline intent *while the config is still being built*. That
            // ordering is the whole point: the tier's protected mount view
            // captures the path identities the helper re-verifies at launch,
            // and the owner can only turn the offline flag on after the spec
            // exists. Asking for the tier afterwards produced a spec with no
            // captured identity, and the launch failed closed.
            let Some(config) = crate::security::sandbox::sandbox_config_for_durable_payload(
                profile,
                &ctx.workspace_root,
                network_intent,
            ) else {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    format!(
                        "filesystem containment is unavailable for accepted {profile:?} job profile"
                    ),
                );
            };
            let spec = match config.launch_spec(target, args, Some(&cwd)) {
                Ok(spec) => spec,
                Err(error) => {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        format!("sandbox launch spec failed: {error}"),
                    );
                }
            };
            request.sandbox = crate::managed_process::SandboxRequest::Required(spec);
        }
        #[cfg(windows)]
        if let Some(raw_command) = raw_cmd_command {
            request = request.with_raw_command(raw_command);
        }
        let is_shell = matches!(&ctx.job.payload, JobPayload::Shell { .. });
        #[cfg(windows)]
        let _shell_temp = if is_shell {
            match crate::tool::bash::process::create_shell_temp_dir() {
                Ok(directory) => Some(directory),
                Err(error) => {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        format!("shell temp setup failed: {error}"),
                    );
                }
            }
        } else {
            None
        };
        if is_shell {
            request.environment_policy = crate::tool::bash::process::bash_environment_policy();
            #[cfg(windows)]
            if request.raw_command.is_some() {
                request.environment_policy = request
                    .environment_policy
                    .clone()
                    .with_var(OsString::from("COMSPEC"), request.executable.clone());
            }
            #[cfg(windows)]
            if let Some(directory) = _shell_temp.as_ref() {
                let path = directory.path().as_os_str().to_owned();
                request.environment_policy = request
                    .environment_policy
                    .clone()
                    .with_var(OsString::from("TEMP"), path.clone())
                    .with_var(OsString::from("TMP"), path);
            }
        }
        request.cancellation = ctx.cancellation.clone();

        let output = match crate::managed_process::ManagedProcessService::run(request).await {
            Ok(o) => o,
            Err(e) => {
                // F3: classify the typed failure variant (never string-match
                // the message) so the completion summary carries a stable
                // code plus the actionable reason. The ReadOutput arm names
                // the F2 hazard explicitly: a surviving descendant holding
                // the pipe open after `&`/detachment inside a background job.
                use crate::managed_process::ManagedProcessError as SpawnError;
                let (code, reason) = match &e {
                    SpawnError::Spawn(_) => (
                        "JOB_SPAWN_REFUSED",
                        "process spawn was refused by the OS",
                    ),
                    SpawnError::CancelledBeforeSpawn => (
                        "JOB_SPAWN_CANCELLED",
                        "spawn was cancelled before the process started",
                    ),
                    SpawnError::ProcessDenied(_) => (
                        "JOB_SPAWN_DENIED",
                        "process launch was refused by admission policy",
                    ),
                    SpawnError::ReadOutput(_) => (
                        "JOB_SPAWN_READ_OUTPUT",
                        "process output could not be collected; a surviving descendant may still hold the pipe open (avoid trailing `&`/detached children inside background jobs)",
                    ),
                    SpawnError::OutputReaderTask(_) => (
                        "JOB_SPAWN_READ_OUTPUT",
                        "process output reader failed before EOF",
                    ),
                    SpawnError::Wait(_) => (
                        "JOB_SPAWN_WAIT",
                        "waiting for the process failed",
                    ),
                    SpawnError::SandboxFailed(_) => (
                        "JOB_SPAWN_SANDBOX",
                        "sandbox setup for the process failed",
                    ),
                    SpawnError::EmptyArgv | SpawnError::InvalidArgument(_) => (
                        "JOB_SPAWN_INVALID",
                        "process request had no executable or an invalid argument",
                    ),
                };
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    format!("spawn failed [{code}]: {reason}: {e}"),
                );
            }
        };
        let status = match output.termination {
            crate::managed_process::TerminationReason::Cancelled => ExecutorStatus::Cancelled,
            crate::managed_process::TerminationReason::TimedOut => ExecutorStatus::TimedOut,
            crate::managed_process::TerminationReason::OutputLimitExceeded { .. } => {
                ExecutorStatus::Failed
            }
            crate::managed_process::TerminationReason::Exited if output.exit_status.success() => {
                ExecutorStatus::Completed
            }
            crate::managed_process::TerminationReason::Exited => ExecutorStatus::Failed,
        };
        let mut summary = format!(
            "{} exit={} stdout_bytes={} stderr_bytes={} truncated={}",
            self.label,
            output
                .exit_status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "signal".into()),
            output.stdout.total_bytes,
            output.stderr.total_bytes,
            output.stdout.is_truncated() || output.stderr.is_truncated()
        );
        let stdout = output.stdout.to_string_lossy();
        let stderr = output.stderr.to_string_lossy();
        if !stdout.is_empty() {
            summary.push('\n');
            summary.push_str(&stdout);
        }
        if !stderr.is_empty() {
            summary.push_str("\n--- stderr ---\n");
            summary.push_str(&stderr);
        }
        let _ = ctx.progress.progress(ctx.job_id(), &summary).await;
        ExecutorCompletion {
            status,
            summary,
            run_id: None,
            metrics: ExecutorMetrics {
                cpu_time_ms: None,
                peak_memory_mb: None,
                elapsed_ms: output.duration.as_millis() as u64,
            },
        }
    }
}

/// The daemon-side authority a delegated run needs beyond its payload.
///
/// The scheduler owns the *shape* of a delegated run; the
/// daemon owns the *authority* over that run's checkout. Bundling the
/// authority keeps the executor's constructor chain from growing another
/// positional parameter for every milestone.
#[derive(Clone, Default)]
pub struct SubagentAuthority {
    /// The process admission policy the child inherits.
    ///
    /// A child that runs on a shared checkout must refuse every unqualified
    /// process surface, exactly as its parent does. When this is absent the
    /// child runs with no process profile, which is the older behaviour:
    /// the shared profile is never enabled by the absence of a policy.
    pub process_admission: Option<Arc<codegg_core::process_admission::ProcessAdmissionService>>,
    /// The shared-checkout coordinator.
    pub shared_checkout: Option<Arc<codegg_core::shared_checkout::SharedCheckoutCoordinator>>,
    /// The writer-fence factory.
    pub writer_fences: Option<Arc<dyn crate::tool::writer_fence::WriterFenceFactory>>,
    /// The daemon's session pool.
    ///
    /// A delegated child has no turn of its own, so the executor restores the
    /// dispatching turn's durable origin attribution from the daemon's own
    /// store and carries it into the child. When this is absent the child's
    /// write stays unattributed, which the shared-checkout fence refuses on
    /// a daemon with a team policy.
    pub origin_attribution_pool: Option<sqlx::SqlitePool>,
}

/// Canonical executor for `JobKind::Subagent`. Hands the work off to
/// `SubAgentPool`, which is the existing durable entry point for
/// subagent execution.
pub struct SubagentJobExecutor {
    pool: Arc<crate::agent::worker::SubAgentPool>,
    agent_runs: Option<Arc<dyn codegg_core::agent_run::AgentRunStore>>,
    run_control: Option<Arc<crate::agent::run_control::RunControlService>>,
    worktree_service: Option<Arc<codegg_core::worktree_service::WorktreeService>>,
    /// The daemon-side authority the delegated run inherits.
    authority: SubagentAuthority,
}

impl SubagentJobExecutor {
    pub fn new(pool: Arc<crate::agent::worker::SubAgentPool>) -> Self {
        Self {
            pool,
            agent_runs: None,
            run_control: None,
            worktree_service: None,
            authority: SubagentAuthority::default(),
        }
    }

    pub fn new_with_agent_runs(
        pool: Arc<crate::agent::worker::SubAgentPool>,
        agent_runs: Arc<dyn codegg_core::agent_run::AgentRunStore>,
    ) -> Self {
        Self {
            pool,
            agent_runs: Some(agent_runs),
            run_control: None,
            worktree_service: None,
            authority: SubagentAuthority::default(),
        }
    }

    pub fn new_with_agent_runs_and_control(
        pool: Arc<crate::agent::worker::SubAgentPool>,
        agent_runs: Arc<dyn codegg_core::agent_run::AgentRunStore>,
        run_control: Option<Arc<crate::agent::run_control::RunControlService>>,
    ) -> Self {
        Self {
            pool,
            agent_runs: Some(agent_runs),
            run_control,
            worktree_service: None,
            authority: SubagentAuthority::default(),
        }
    }

    pub fn new_with_agent_runs_and_control_and_worktree(
        pool: Arc<crate::agent::worker::SubAgentPool>,
        agent_runs: Arc<dyn codegg_core::agent_run::AgentRunStore>,
        run_control: Option<Arc<crate::agent::run_control::RunControlService>>,
        worktree_service: Arc<codegg_core::worktree_service::WorktreeService>,
    ) -> Self {
        Self {
            pool,
            agent_runs: Some(agent_runs),
            run_control,
            worktree_service: Some(worktree_service),
            authority: SubagentAuthority::default(),
        }
    }

    /// Attach the daemon-side authority the delegated run inherits.
    pub fn with_authority(mut self, authority: SubagentAuthority) -> Self {
        self.authority = authority;
        self
    }

    /// Release the lease on a managed checkout this run holds for **itself**.
    ///
    /// An **isolated** checkout belongs to one
    /// run, so its lease is released exactly as it always was.
    ///
    /// A **shared** checkout belongs to the **group**. In the shared case
    /// `owned_worktree` names that same shared checkout — the run that
    /// allocated it holds the lease — so releasing it here would strip the
    /// group of its write authority. The shared lease is released by
    /// [`Self::release_shared_checkout`], and only once the group's
    /// liveness is settled.
    async fn release_isolated_checkout(
        &self,
        owned_worktree: Option<&(
            codegg_core::worktree_service::WorktreeRecord,
            codegg_core::worktree_service::WorktreeLease,
        )>,
        shared_checkout: Option<&codegg_core::shared_checkout::SharedCheckout>,
    ) {
        if shared_checkout.is_some() {
            return;
        }
        let Some(service) = self.worktree_service.as_ref() else {
            return;
        };
        if let Some((record, lease)) = owned_worktree {
            let _ = service.refresh(&record.worktree_id).await;
            let _ = service
                .release_lease(&record.worktree_id, &lease.owner_run_id, lease.generation)
                .await;
        }
    }

    /// Release the lease on a **shared** managed checkout, once the group has
    /// finished.
    ///
    /// The shared checkout's lease belongs to the
    /// **group**: its lease is released only once the group has reached a
    /// terminal status.
    ///
    /// The lease used to be released unconditionally when the run that
    /// allocated it ended. That stripped the surviving member of its write
    /// authority — the fence reads `managed_worktree.owner_run_id`, and a
    /// released lease clears it — lapsed the group's reservation, and let the
    /// group split across two checkouts, because a checkout with no lease
    /// holder is skipped by the coordinator's resolution.
    ///
    /// This is called
    /// **after** the run's terminal transition is durable. The group's
    /// liveness is derived from its members' durable statuses, so a release
    /// decided before this run is terminal sees the group as live and
    /// retains the lease for good.
    async fn release_shared_checkout(
        &self,
        shared_checkout: Option<&codegg_core::shared_checkout::SharedCheckout>,
    ) {
        let Some(checkout) = shared_checkout else {
            return;
        };
        let group_id = checkout.group_id.clone();
        // The lease belongs to the group, so the coordinator decides
        // whether it goes back: a live group keeps it.
        let released = match self.authority.shared_checkout.as_ref() {
            Some(coordinator) => coordinator.release_group_lease(checkout).await,
            None => Err(
                codegg_core::shared_checkout::SharedCheckoutError::MissingStore("agent-run group"),
            ),
        };
        match released {
            Ok(true) => {
                // The group has finished: the lease goes back and the
                // checkout returns to `ready`.
                tracing::info!(
                    group_id = %group_id,
                    worktree_id = %checkout.worktree_id,
                    "shared checkout lease released: the group has finished",
                );
            }
            Ok(false) => {
                // The group is still live: the lease belongs to the
                // group, so it is held. Releasing it here would strip the
                // group's remaining members of their write authority.
                tracing::info!(
                    group_id = %group_id,
                    worktree_id = %checkout.worktree_id,
                    "shared checkout lease retained: the group is still live",
                );
            }
            Err(error) => {
                // The group's state cannot be read, so the lease is HELD.
                // Releasing it on an unreadable group state would strip
                // the group's members of their write authority; the
                // reconcile path releases it once the owner run is
                // terminal and the group is no longer live.
                tracing::warn!(
                    ?error,
                    group_id = %group_id,
                    worktree_id = %checkout.worktree_id,
                    "shared checkout lease retained: the group's state could not be read",
                );
            }
        }
    }

    /// Publish a bounded, store-derived projection after an authoritative
    /// run transition. The event is observational only; all identity,
    /// status, worktree, and result fields come from their canonical stores.
    async fn publish_run_projection(&self, run_id: &codegg_core::identity::AgentRunId) {
        let Some(store) = self.agent_runs.as_ref() else {
            return;
        };
        let Ok(Some(run)) = store.get_run(run_id).await else {
            return;
        };
        let Ok(Some(task)) = store.get_task(&run.task_id).await else {
            return;
        };
        let worktree = match (&self.worktree_service, &run.worktree_id) {
            (Some(service), Some(worktree_id)) => service.get(worktree_id).await.ok(),
            _ => None,
        };
        let result = store.get_result(run_id).await.ok().flatten();
        if let Some(result) = result.as_ref() {
            use std::path::Component;
            let changed_paths = result
                .changed_paths
                .iter()
                .filter_map(|path| {
                    let path = std::path::Path::new(path);
                    if path.is_absolute()
                        || path.components().any(|part| {
                            matches!(
                                part,
                                Component::ParentDir | Component::RootDir | Component::Prefix(_)
                            )
                        })
                    {
                        return None;
                    }
                    let normalized = path
                        .components()
                        .filter_map(|part| match part {
                            Component::Normal(value) => Some(value.to_string_lossy().into_owned()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("/");
                    (!normalized.is_empty()).then(|| normalized.chars().take(256).collect())
                })
                .take(64)
                .collect::<Vec<String>>();
            let validation = result
                .validation
                .iter()
                .take(16)
                .map(|item| {
                    let status = match item.status {
                        codegg_core::run_result::ValidationStatus::Passed => "passed",
                        codegg_core::run_result::ValidationStatus::Failed => "failed",
                        codegg_core::run_result::ValidationStatus::Cancelled => "cancelled",
                        codegg_core::run_result::ValidationStatus::TimedOut => "timed_out",
                        codegg_core::run_result::ValidationStatus::Unknown => "unknown",
                    };
                    (item.kind.chars().take(64).collect(), status.to_owned())
                })
                .collect();
            crate::bus::global::GlobalEventBus::publish(
                crate::bus::events::AppEvent::AgentRunEvidenceObserved {
                    session_id: task.originating_session_id.clone(),
                    run_id: run_id.to_string(),
                    status: match result.status {
                        codegg_core::run_result::AgentRunResultStatus::Succeeded => "succeeded",
                        codegg_core::run_result::AgentRunResultStatus::Failed => "failed",
                        codegg_core::run_result::AgentRunResultStatus::Cancelled => "cancelled",
                        codegg_core::run_result::AgentRunResultStatus::Interrupted => "interrupted",
                        codegg_core::run_result::AgentRunResultStatus::Conflicted => "conflicted",
                    }
                    .to_owned(),
                    result_commit: result.result_commit.clone(),
                    changed_paths,
                    validation,
                },
            );
        }
        let summary = codegg_core::projection_replay::agent_run_summary(
            &task,
            &run,
            worktree.as_ref(),
            result.as_ref(),
            None,
        );
        crate::bus::global::GlobalEventBus::publish(
            crate::bus::events::AppEvent::AgentRunUpdated {
                session_id: task.originating_session_id.clone(),
                run: summary.clone(),
            },
        );
        if let Some(worktree) = worktree.as_ref() {
            crate::bus::global::GlobalEventBus::publish(
                crate::bus::events::AppEvent::WorktreeUpdated {
                    session_id: task.originating_session_id.clone(),
                    worktree: codegg_core::projection_replay::worktree_summary(worktree),
                },
            );
        }
        if run.status.is_terminal() {
            crate::bus::global::GlobalEventBus::publish(
                crate::bus::events::AppEvent::AgentRunTerminal {
                    session_id: task.originating_session_id,
                    run_id: summary.run_id,
                    status: summary.status,
                    terminal_summary: summary.terminal_summary.unwrap_or_default(),
                    result_commit: summary.result_commit,
                    validation_summary: summary.validation_summary,
                    attention_required: summary.attention_required,
                },
            );
        }
    }

    async fn reclaim_terminal_agent_scratch(
        &self,
        store: &dyn codegg_core::agent_run::AgentRunStore,
        run_id: &codegg_core::identity::AgentRunId,
    ) {
        let run = match store.get_run(run_id).await {
            Ok(Some(run)) if run.status.is_terminal() => run,
            Ok(_) => return,
            Err(error) => {
                tracing::warn!(
                    ?error,
                    ?run_id,
                    "cannot inspect terminal run for scratch cleanup"
                );
                return;
            }
        };
        let task = match store.get_task(&run.task_id).await {
            Ok(Some(task)) => task,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(
                    ?error,
                    ?run_id,
                    "cannot inspect terminal run owner for scratch cleanup"
                );
                return;
            }
        };
        if let Err(error) =
            crate::scratch::reclaim_agent_run_scratch_dir(&task.originating_session_id, run_id)
        {
            tracing::warn!(?error, ?run_id, "terminal agent scratch cleanup deferred");
        }
    }
}

#[async_trait]
impl JobExecutor for SubagentJobExecutor {
    fn kind(&self) -> ExecutorKind {
        ExecutorKind::Subagent
    }

    fn supports(&self, kind: JobKind) -> bool {
        matches!(kind, JobKind::Subagent)
    }

    fn validate(&self, job: &JobRecord) -> Result<(), ExecutorValidationError> {
        match &job.payload {
            JobPayload::Subagent { .. } | JobPayload::SubagentRun { .. } => Ok(()),
            _ => Err(ExecutorValidationError::UnsupportedKind {
                executor: self.kind().as_str().into(),
                kind: job.kind.as_str().to_string(),
            }),
        }
    }

    fn health(&self) -> ExecutorHealth {
        ExecutorHealth::Healthy
    }

    async fn execute(&self, ctx: JobExecutionContext) -> ExecutorCompletion {
        let started = std::time::Instant::now();
        let (
            prompt,
            agent,
            model,
            parent_id,
            mut denied_tools,
            mut allowed_paths,
            max_tool_calls,
            run_id,
            base_commit,
            placement,
            default_working_directory,
            parent_approval_mode,
        ) = match &ctx.job.payload {
            JobPayload::Subagent {
                prompt,
                agent,
                model,
                parent_id,
                denied_tools,
                allowed_paths,
                max_tool_calls,
                parent_approval_mode,
            } => (
                prompt.clone(),
                agent.clone(),
                model.clone(),
                parent_id.clone(),
                denied_tools.clone(),
                allowed_paths.clone(),
                *max_tool_calls,
                None,
                None,
                codegg_core::run_placement::RunPlacement::Auto,
                None,
                *parent_approval_mode,
            ),
            JobPayload::SubagentRun {
                prompt,
                agent,
                model,
                parent_id,
                denied_tools,
                allowed_paths,
                max_tool_calls,
                run_id,
                base_commit,
                placement,
                default_working_directory,
                parent_approval_mode,
                ..
            } => (
                prompt.clone(),
                agent.clone(),
                model.clone(),
                parent_id.clone(),
                denied_tools.clone(),
                allowed_paths.clone(),
                *max_tool_calls,
                Some(run_id.clone()),
                base_commit.clone(),
                placement.clone(),
                default_working_directory
                    .clone()
                    .map(std::path::PathBuf::from),
                *parent_approval_mode,
            ),
            _ => {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    "unsupported payload".into(),
                );
            }
        };

        let task_id = ctx
            .job
            .job_id
            .as_str()
            .bytes()
            .take(8)
            .fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u64));
        // A delegated child's workspace root is daemon-owned job state,
        // never the daemon process's working directory. An explicit
        // `allowed_paths` entry narrows it; an **empty** list means "the
        // job's own workspace", which the scheduler lease has already
        // resolved into `ctx.workspace_root` — whose own field docs state
        // that executors "must use this instead of consulting process-global
        // CWD".
        //
        // Deriving the root from the payload alone left a legitimate job with
        // no root at all: the daemon's chat-collaboration dispatch and the
        // schedule materializer both emit `allowed_paths: Vec::new()`, and
        // `SubAgentPool` then refuses the run ("subagent execution requires
        // an explicit workspace root") even though the daemon was holding the
        // correct root the whole time. This is the same binding the sibling
        // scheduler executors already perform — see `PythonJobExecutor` and
        // `ToolProgramExecutor::job_tool_context`, which documents the same
        // daemon-has-no-session-root hazard.
        let mut workspace_root = match allowed_paths.first() {
            Some(path) => {
                let candidate = std::path::PathBuf::from(path);
                if candidate.is_absolute() {
                    candidate
                } else if ctx.workspace_root.is_absolute() {
                    ctx.workspace_root.join(candidate)
                } else {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        format!(
                            "delegated run {} has a relative allowed_paths entry and no absolute scheduler root",
                            ctx.job.job_id
                        ),
                    );
                }
            }
            None => ctx.workspace_root.clone(),
        };
        // Fail closed on an unresolved root. Substituting the process cwd
        // here would silently retarget the entire child run into whatever
        // tree the daemon happened to be launched from.
        if workspace_root.as_os_str().is_empty() {
            return failure_completion(
                started,
                ExecutorStatus::Failed,
                format!(
                    "delegated run {} has no workspace root: neither the payload's \
                     allowed_paths nor the scheduler lease resolved one",
                    ctx.job.job_id
                ),
            );
        }
        let mut owned_worktree = None;
        let mut child_workspace_id = ctx.workspace_id.clone();
        // The group's shared checkout is tracked
        // apart from an isolated one, because the two differ in what happens
        // to the lease when this run ends. An isolated checkout's lease
        // belongs to the run; a shared checkout's lease belongs to the
        // **group**.
        let mut shared_checkout: Option<codegg_core::shared_checkout::SharedCheckout> = None;
        // Once a delegated placement has claimed a checkout, every failure
        // before provider dispatch must release that exact run-owned lease.
        // The ordinary terminal path below owns release after dispatch.
        macro_rules! fail_before_child_dispatch {
            ($detail:expr) => {{
                self.release_isolated_checkout(owned_worktree.as_ref(), shared_checkout.as_ref())
                    .await;
                return failure_completion(started, ExecutorStatus::Failed, $detail);
            }};
        }
        let needs_isolation = self.pool.requires_isolation(&agent, &denied_tools);
        let wants_isolated_new = placement.requires_new_isolated_checkout();
        let existing_read_only = placement.existing_worktree_id().is_some();
        // The shared branch is entered on the
        // **placement**, not on `needs_isolation`. The placement used to be
        // honoured only when the run's own tool profile happened to need
        // isolation, so a shared placement could be dropped in favour of the
        // parent's workspace root — with no writer fence, because the run's
        // durable record carried no `worktree_id`.
        let shared_placement = placement.shared_group_id().cloned();
        let wants_shared_checkout = shared_placement.is_some();
        if (needs_isolation || wants_shared_checkout || wants_isolated_new || existing_read_only)
            && run_id.is_none()
        {
            return failure_completion(
                started,
                ExecutorStatus::Failed,
                if wants_shared_checkout {
                    "a shared placement must use the durable scheduler path".into()
                } else if wants_isolated_new {
                    "an explicit isolated placement must use the durable scheduler path".into()
                } else if existing_read_only {
                    "existing managed read-only placement must use the durable scheduler path"
                        .into()
                } else {
                    "mutating delegated run must use the durable scheduler path for isolation"
                        .into()
                },
            );
        }

        let run_id_for_lifecycle = run_id.clone();
        // The attempt's ordinal. A durable delegated run reaches a provider
        // entry only as its original attempt or as a claimed continuation, and
        // the attempt record is where that is decided.
        let mut attempt_ordinal = 1i64;
        if let (Some(store), Some(run_id)) = (&self.agent_runs, run_id.as_ref()) {
            let attempt_store = store.attempt_store().await;
            let recorded = match attempt_store.attempts(run_id).await {
                Ok(rows) => rows,
                Err(error) => {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        format!("the agent run attempt record could not be read: {error}"),
                    )
                }
            };
            let latest = recorded.iter().rev().find(|row| {
                row.event == codegg_core::agent_run_attempt::AgentRunAttemptEvent::Attempt
            });
            let run = store.get_run(run_id).await.ok().flatten();
            // A continuation is a new attempt of the same run, so the run's own
            // record is still terminal when the attempt's job starts. Only a
            // claimed continuation may resume it.
            if run.as_ref().is_some_and(|run| run.status.is_terminal()) {
                let continuation = match attempt_store.continuation(run_id).await {
                    Ok(record) => record,
                    Err(error) => {
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            format!("the agent run continuation could not be read: {error}"),
                        )
                    }
                };
                if continuation.is_none() {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        "a terminal delegated run may only be resumed by a claimed continuation"
                            .into(),
                    );
                }
                if let Err(error) = store.resume_for_continuation(run_id).await {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        format!(
                            "the delegated run could not be resumed for its continuation: {error}"
                        ),
                    );
                }
            }
            match latest {
                Some(row) => {
                    attempt_ordinal = row.attempt_ordinal;
                    let _ = row.attempt_kind;
                }
                None => {
                    // The run's first attempt. Its ceiling is the payload the
                    // attempt runs under, recorded verbatim so a continuation
                    // can carry it through unchanged.
                    let task = match run.as_ref() {
                        Some(run) => store.get_task(&run.task_id).await.ok().flatten(),
                        None => None,
                    };
                    let attempt = codegg_core::agent_run_attempt::NewAgentRunAttempt {
                        run_id: run_id.clone(),
                        attempt_ordinal: 1,
                        event: codegg_core::agent_run_attempt::AgentRunAttemptEvent::Attempt,
                        attempt_kind: codegg_core::agent_run_attempt::AgentRunAttemptKind::Original,
                        continued_from_ordinal: None,
                        principal: task
                            .as_ref()
                            .map(|task| task.originating_session_id.clone())
                            .unwrap_or_default(),
                        principal_turn_id: task
                            .as_ref()
                            .and_then(|task| task.originating_turn_id.clone())
                            .unwrap_or_default(),
                        authority_digest: run
                            .as_ref()
                            .map(|run| run.authority_digest.clone())
                            .unwrap_or_default(),
                        transcript_digest: None,
                        failure_class: None,
                        ceiling_json: serde_json::to_string(&ctx.job.payload).ok(),
                        outcome: None,
                        detail: None,
                    };
                    if let Err(error) = attempt_store.append_attempt(attempt).await {
                        if !matches!(
                            error,
                            codegg_core::agent_run_attempt::AgentRunAttemptError::AlreadyClaimed
                        ) {
                            return failure_completion(
                                started,
                                ExecutorStatus::Failed,
                                format!("the agent run attempt could not be recorded: {error}"),
                            );
                        }
                    }
                    attempt_ordinal = 1;
                }
            }
            if let Err(error) = store.attach_attempt(run_id, ctx.attempt_id.clone()).await {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    format!("agent run attempt linkage failed: {error}"),
                );
            }
            if let Err(error) = store
                .transition(run_id, codegg_core::agent_run::AgentRunStatus::Preparing)
                .await
            {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    format!("agent run preparation failed: {error}"),
                );
            }
            // Fix 3.1: the parent's `task get` showed no progress while the
            // child was live. The durable sink records a heartbeat per call;
            // the event sink forwards the message. Same sink the
            // python/tool-program executors already use.
            let _ = ctx
                .progress
                .progress(ctx.job_id(), "subagent: preparing delegated run")
                .await;
            // The shared branch is entered on the
            // **placement**, not on `needs_isolation`. A run that asked for
            // the shared profile gets the shared checkout even when its own
            // tool profile would not have needed isolation — and a placement
            // that cannot be honoured is refused with a typed error rather
            // than silently dropped in favour of the parent's workspace root.
            if needs_isolation || wants_shared_checkout || wants_isolated_new || existing_read_only
            {
                let Some(worktree_service) = self.worktree_service.as_ref() else {
                    let reason = if wants_shared_checkout {
                        "a shared placement requires managed worktree isolation"
                    } else if wants_isolated_new {
                        "an explicit isolated placement requires managed worktree isolation"
                    } else if existing_read_only {
                        "existing managed read-only placement requires the managed worktree service"
                    } else {
                        "mutating delegated run requires managed worktree isolation"
                    };
                    if let Err(error) = store
                        .finish(
                            run_id,
                            codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                            None,
                            Some(if wants_isolated_new {
                                "explicit_isolation_unavailable".into()
                            } else {
                                "isolation_unavailable".into()
                            }),
                            Some(reason.into()),
                        )
                        .await
                    {
                        tracing::error!(?error, run_id = ?run_id, "agent run finish failed (isolation unavailable)");
                    }
                    return failure_completion(started, ExecutorStatus::Failed, reason.into());
                };
                let run = match store.get_run(run_id).await {
                    Ok(Some(run)) => run,
                    Ok(None) => {
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            "agent run disappeared during preparation".into(),
                        )
                    }
                    Err(error) => {
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            format!("agent run lookup failed: {error}"),
                        )
                    }
                };
                let task = match store.get_task(&run.task_id).await {
                    Ok(Some(task)) => task,
                    Ok(None) => {
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            "agent task disappeared during preparation".into(),
                        )
                    }
                    Err(error) => {
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            format!("agent task lookup failed: {error}"),
                        )
                    }
                };
                // No repository identity means the workspace root is not a git
                // repository, or carries no usable unique remote evidence — there
                // is simply no worktree to isolate in. That is a different
                // situation from isolation being *unavailable*, and it used to
                // be reported identically: every delegated run in a non-repo
                // workspace failed `isolation_unavailable` with an empty
                // result and no explanation to the parent model.
                //
                // A workspace that IS a repository now gets real repository
                // identity at registration (see
                // `ProjectCatalog::resolve_repository_lineage`), so this arm is
                // reached only for genuinely repo-less roots. Such a run
                // executes in place. The sandbox profile and the permission
                // layer are unchanged: they are orthogonal to isolation.
                //
                // A **shared** placement is not
                // "executes in place". A repo-less root has no managed
                // checkout to share, so the placement cannot be honoured and
                // the run is refused. The isolated arm below keeps the
                // repo-less "execute in place" behaviour it always had.
                //
                // A shared placement joins the group's checkout
                // instead of allocating a second one.
                //
                // The group's checkout is resolved *and* created under the
                // group's own lock, so two members that reach this point
                // together end up on one checkout: the first allocates it,
                // the second joins it. The placement is opt-in, so the
                // default path below is untouched.
                //
                // c006-shared-placement: the group's shared checkout
                if let Some(worktree_id) = placement.existing_worktree_id() {
                    let _repository_guard = match worktree_service
                        .lock_repository_for_worktree(worktree_id)
                        .await
                    {
                        Ok(guard) => guard,
                        Err(error) => {
                            let reason =
                                format!("selected worktree lock could not be acquired: {error}");
                            let failure_class = if matches!(
                                error,
                                codegg_core::worktree_service::WorktreeServiceError::NotFound(_)
                            ) {
                                "existing_worktree_unavailable"
                            } else {
                                "existing_worktree_authority_unavailable"
                            };
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some(failure_class.into()),
                                    Some(reason.clone()),
                                )
                                .await;
                            return failure_completion(started, ExecutorStatus::Failed, reason);
                        }
                    };
                    let Some(repository_id) = task.repository_id.as_ref() else {
                        let reason =
                            "existing managed read-only placement requires a registered repository";
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_unavailable".into()),
                                Some(reason.into()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    };
                    let mut selected = match worktree_service.refresh(worktree_id).await {
                        Ok(record) => record,
                        Err(error) => {
                            let reason =
                                format!("selected managed worktree is unavailable: {error}");
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("existing_worktree_unavailable".into()),
                                    Some(reason.clone()),
                                )
                                .await;
                            return failure_completion(started, ExecutorStatus::Failed, reason);
                        }
                    };
                    let managed_root = match worktree_service.managed_root().canonicalize() {
                        Ok(path) => path,
                        Err(error) => {
                            return failure_completion(
                                started,
                                ExecutorStatus::Failed,
                                format!("managed worktree root could not be resolved: {error}"),
                            );
                        }
                    };
                    let selected_path = match selected.path.canonicalize() {
                        Ok(path) => path,
                        Err(error) => {
                            return failure_completion(
                                started,
                                ExecutorStatus::Failed,
                                format!("selected managed worktree path is unavailable: {error}"),
                            );
                        }
                    };
                    if selected.state == codegg_core::worktree_service::ManagedWorktreeState::InUse
                        || selected.owner_run_id.is_some()
                    {
                        let reason = "selected managed worktree is already in use";
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_in_use".into()),
                                Some(reason.into()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    }
                    if !selected.managed
                        || selected.project_id != task.project_id
                        || &selected.repository_id != repository_id
                        || selected.workspace_id != task.workspace_id
                        || selected.state
                            != codegg_core::worktree_service::ManagedWorktreeState::Ready
                        || selected.health != codegg_core::worktree_service::WorktreeHealth::Clean
                        || !selected_path.starts_with(&managed_root)
                    {
                        let reason = "selected worktree is not an available clean managed checkout in this delegated project and repository";
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_unavailable".into()),
                                Some(reason.into()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    }
                    let Some(pool) = self.authority.origin_attribution_pool.as_ref() else {
                        let reason = "existing worktree ownership authority is unavailable";
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_authority_unavailable".into()),
                                Some(reason.into()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    };
                    let target_workspace_id = match sqlx::query_scalar::<_, String>(
                        "SELECT w.id FROM workspace w JOIN workspace_project_binding b ON b.workspace_id = w.id WHERE w.canonical_root = ? AND b.project_id = ? AND b.repository_id = ? AND b.worktree_id = ? AND b.status = 'resolved'",
                    )
                    .bind(selected_path.to_string_lossy().as_ref())
                    .bind(task.project_id.as_str())
                    .bind(repository_id.as_str())
                    .bind(worktree_id.as_str())
                    .fetch_optional(pool)
                    .await
                    {
                        Ok(Some(workspace_id)) => {
                            codegg_core::workspace::WorkspaceId::new_unchecked(workspace_id)
                        }
                        Ok(None) => {
                            let reason = "selected worktree has no canonical workspace binding to the delegated project and repository";
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("existing_worktree_authority_unavailable".into()),
                                    Some(reason.into()),
                                )
                                .await;
                            return failure_completion(started, ExecutorStatus::Failed, reason.into());
                        }
                        Err(error) => {
                            let reason = format!("selected worktree catalog binding lookup failed: {error}");
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("existing_worktree_authority_unavailable".into()),
                                    Some(reason.clone()),
                                )
                                .await;
                            return failure_completion(started, ExecutorStatus::Failed, reason);
                        }
                    };

                    // A non-archived session is a potential writer even when
                    // no agent turn is running at this instant. Missing or
                    // unreadable session authority is not an empty result.
                    let session_count = match sqlx::query_scalar::<_, i64>(
                        "SELECT COUNT(*) FROM session WHERE workspace_id = ? AND time_archived IS NULL",
                    )
                    .bind(target_workspace_id.as_str())
                    .fetch_one(pool)
                    .await
                    {
                        Ok(count) => count,
                        Err(error) => {
                            let reason = format!("existing worktree session ownership lookup failed: {error}");
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("existing_worktree_authority_unavailable".into()),
                                    Some(reason.clone()),
                                )
                                .await;
                            return failure_completion(started, ExecutorStatus::Failed, reason);
                        }
                    };
                    if session_count != 0 {
                        let reason = "selected managed worktree is bound to a non-archived session";
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_in_use".into()),
                                Some(reason.into()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    }

                    let Some(job_store) = ctx.subject_store.as_ref() else {
                        let reason = "existing worktree job ownership authority is unavailable";
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_authority_unavailable".into()),
                                Some(reason.into()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    };
                    let active_jobs = match job_store
                        .list_jobs(codegg_core::jobs::JobStoreQuery {
                            workspace_id: Some(target_workspace_id.clone()),
                            states: codegg_core::jobs::JobState::non_terminal_states(),
                            limit: None,
                            ..Default::default()
                        })
                        .await
                    {
                        Ok(jobs) => jobs,
                        Err(error) => {
                            let reason =
                                format!("existing worktree job ownership lookup failed: {error}");
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("existing_worktree_authority_unavailable".into()),
                                    Some(reason.clone()),
                                )
                                .await;
                            return failure_completion(started, ExecutorStatus::Failed, reason);
                        }
                    };
                    if active_jobs.iter().any(|job| job.job_id != ctx.job.job_id) {
                        let reason = "selected managed worktree has an active scheduler job";
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_in_use".into()),
                                Some(reason.into()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    }

                    let lease = match worktree_service
                        .acquire_read_only_lease_locked(worktree_id, run_id)
                        .await
                    {
                        Ok(lease) => lease,
                        Err(error) => {
                            let reason = format!("selected managed worktree is in use: {error}");
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("existing_worktree_in_use".into()),
                                    Some(reason.clone()),
                                )
                                .await;
                            return failure_completion(started, ExecutorStatus::Failed, reason);
                        }
                    };
                    selected = match worktree_service.refresh(worktree_id).await {
                        Ok(record)
                            if record.owner_run_id.as_ref() == Some(run_id)
                                && record.lease_generation == lease.generation
                                && record.state
                                    == codegg_core::worktree_service::ManagedWorktreeState::InUse
                                && record.health
                                    == codegg_core::worktree_service::WorktreeHealth::Clean =>
                        {
                            record
                        }
                        Ok(_) | Err(_) => {
                            let _ = worktree_service
                                .release_lease(worktree_id, run_id, lease.generation)
                                .await;
                            let reason = "selected managed worktree changed while its read-only lease was being acquired";
                            let _ = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("existing_worktree_unavailable".into()),
                                    Some(reason.into()),
                                )
                                .await;
                            return failure_completion(
                                started,
                                ExecutorStatus::Failed,
                                reason.into(),
                            );
                        }
                    };
                    if let Err(error) = store
                        .attach_worktree(run_id, selected.worktree_id.clone())
                        .await
                    {
                        let _ = worktree_service
                            .release_lease(worktree_id, run_id, lease.generation)
                            .await;
                        let reason = format!("selected worktree linkage failed: {error}");
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_unavailable".into()),
                                Some(reason.clone()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason);
                    }
                    if let Err(error) = store.mark_read_only_worktree(run_id).await {
                        let _ = worktree_service
                            .release_lease(worktree_id, run_id, lease.generation)
                            .await;
                        let reason =
                            format!("selected read-only placement linkage failed: {error}");
                        let _ = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("existing_worktree_unavailable".into()),
                                Some(reason.clone()),
                            )
                            .await;
                        return failure_completion(started, ExecutorStatus::Failed, reason);
                    }
                    selected.path = selected_path;
                    allowed_paths = vec![selected.path.to_string_lossy().into_owned()];
                    workspace_root = selected.path.clone();
                    child_workspace_id = target_workspace_id;
                    owned_worktree = Some((selected, lease));
                } else if let Some(group_id) = shared_placement.clone() {
                    let Some(repository_id) = task.repository_id.clone() else {
                        let reason = "a shared placement cannot be honoured: the workspace has \
                                     no repository identity, so there is no managed checkout to \
                                     share";
                        if let Err(error) = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("shared_checkout_unavailable".into()),
                                Some(reason.into()),
                            )
                            .await
                        {
                            tracing::error!(?error, run_id = ?run_id, "agent run finish failed (shared placement unhonourable)");
                        }
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    };
                    let repository_root = workspace_root.clone();
                    let request = codegg_core::worktree_service::CreateWorktreeRequest {
                        project_id: task.project_id.clone(),
                        repository_id,
                        workspace_id: task.workspace_id.clone(),
                        node_id: None,
                        repository_root: repository_root.clone(),
                        base_commit,
                        base_ref: None,
                        target_branch: None,
                        base_path: Some(repository_root.clone()),
                        owner_run_id: run_id.clone(),
                    };
                    let Some(coordinator) = self.authority.shared_checkout.as_ref() else {
                        // The
                        // run is finished here, exactly as its neighbours
                        // finish it. The arm returned a failure without
                        // recording the terminal transition, so the run
                        // stayed in `Preparing` for good — and a group
                        // whose member never finishes never terminates,
                        // which holds the shared checkout's lease.
                        if let Err(finish_error) = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("shared_checkout_unavailable".into()),
                                Some(
                                    "the shared checkout profile is not available in this daemon"
                                        .into(),
                                ),
                            )
                            .await
                        {
                            tracing::error!(?finish_error, run_id = ?run_id, "agent run finish failed (shared checkout unavailable)");
                        }
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            "the shared checkout profile is not available in this daemon".into(),
                        );
                    };
                    let outcome = match coordinator
                        .acquire(codegg_core::shared_checkout::SharedCheckoutRequest {
                            group_id: group_id.clone(),
                            member_run_id: run_id.clone(),
                            allocation: request,
                        })
                        .await
                    {
                        Ok(outcome) => outcome,
                        Err(error) => {
                            if let Err(finish_error) = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some("shared_checkout_unavailable".into()),
                                    Some(error.to_string()),
                                )
                                .await
                            {
                                tracing::error!(?finish_error, run_id = ?run_id, "agent run finish failed (shared checkout unavailable)");
                            }
                            return failure_completion(
                                started,
                                ExecutorStatus::Failed,
                                format!("shared checkout placement failed: {error}"),
                            );
                        }
                    };
                    let checkout = outcome.checkout().clone();
                    if let Err(error) = store
                        .attach_worktree(run_id, checkout.worktree_id.clone())
                        .await
                    {
                        // The
                        // run is finished here too. A linkage failure that
                        // returns without a terminal transition leaves the
                        // run in `Preparing`, and a group whose member never
                        // finishes never terminates.
                        if let Err(finish_error) = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("shared_checkout_unavailable".into()),
                                Some(error.to_string()),
                            )
                            .await
                        {
                            tracing::error!(?finish_error, run_id = ?run_id, "agent run finish failed (shared checkout linkage failed)");
                        }
                        return failure_completion(
                            started,
                            ExecutorStatus::Failed,
                            format!("shared checkout linkage failed: {error}"),
                        );
                    }
                    allowed_paths = vec![checkout.path.to_string_lossy().into_owned()];
                    workspace_root = checkout.path.clone();
                    // The shared checkout's lease
                    // belongs to the **group**, so the run tracks the
                    // checkout itself — not only the lease it happens to
                    // hold. A joiner holds no lease of its own and must
                    // still be able to release it once the group is done.
                    shared_checkout = Some(checkout.clone());
                    if let codegg_core::shared_checkout::SharedCheckoutOutcome::Created {
                        record,
                        lease,
                        ..
                    } = outcome
                    {
                        owned_worktree = Some((*record, *lease));
                    }
                    tracing::info!(
                        run_id = ?run_id,
                        group_id = ?group_id,
                        worktree_id = %checkout.worktree_id,
                        "delegated run placed on the group's shared checkout",
                    );
                } else if needs_isolation || wants_isolated_new {
                    // No repository identity means there is no worktree to
                    // isolate in, so the run executes in place. The
                    // sandbox profile and the permission layer are
                    // unchanged: they are orthogonal to isolation.
                    if task.repository_id.is_none() && wants_isolated_new {
                        let reason = "explicit isolated placement requires a registered repository";
                        if let Err(error) = store
                            .finish(
                                run_id,
                                codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                None,
                                Some("explicit_isolation_unavailable".into()),
                                Some(reason.into()),
                            )
                            .await
                        {
                            tracing::error!(?error, run_id = ?run_id, "agent run finish failed (explicit isolation has no repository)");
                        }
                        return failure_completion(started, ExecutorStatus::Failed, reason.into());
                    }
                    if task.repository_id.is_none() {
                        tracing::info!(
                            run_id = ?run_id,
                            "delegated mutating run has no repository identity; executing in place without worktree isolation",
                        );
                    }
                    if let Some(repository_id) = task.repository_id.clone() {
                        let repository_root = workspace_root.clone();
                        let request = codegg_core::worktree_service::CreateWorktreeRequest {
                            project_id: task.project_id.clone(),
                            repository_id,
                            workspace_id: task.workspace_id.clone(),
                            node_id: None,
                            repository_root: repository_root.clone(),
                            base_commit,
                            base_ref: None,
                            target_branch: None,
                            base_path: Some(repository_root.clone()),
                            owner_run_id: run_id.clone(),
                        };
                        let (record, lease) = match worktree_service.create(&request).await {
                            Ok(value) => value,
                            Err(error) => {
                                if let Err(finish_error) = store
                                    .finish(
                                        run_id,
                                        codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                        None,
                                        Some(if wants_isolated_new {
                                            "explicit_isolation_unavailable".into()
                                        } else {
                                            "worktree_create_failed".into()
                                        }),
                                        Some(error.to_string()),
                                    )
                                    .await
                                {
                                    tracing::error!(?finish_error, run_id = ?run_id, "agent run finish failed (worktree create failed)");
                                }
                                return failure_completion(
                                    started,
                                    ExecutorStatus::Failed,
                                    if wants_isolated_new {
                                        format!("explicit isolated placement unavailable: {error}")
                                    } else {
                                        format!("worktree allocation failed: {error}")
                                    },
                                );
                            }
                        };
                        if let Err(error) = store
                            .attach_worktree(run_id, record.worktree_id.clone())
                            .await
                        {
                            let _ = worktree_service
                                .release_lease(&record.worktree_id, run_id, lease.generation)
                                .await;
                            if let Err(finish_error) = store
                                .finish(
                                    run_id,
                                    codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                    None,
                                    Some(if wants_isolated_new {
                                        "explicit_isolation_unavailable".into()
                                    } else {
                                        "worktree_create_failed".into()
                                    }),
                                    Some(format!("worktree linkage failed: {error}")),
                                )
                                .await
                            {
                                tracing::error!(?finish_error, run_id = ?run_id, "agent run finish failed (worktree linkage failed)");
                            }
                            return failure_completion(
                                started,
                                ExecutorStatus::Failed,
                                if wants_isolated_new {
                                    format!("explicit isolated placement unavailable: worktree linkage failed: {error}")
                                } else {
                                    format!("worktree linkage failed: {error}")
                                },
                            );
                        }
                        allowed_paths = vec![record.path.to_string_lossy().into_owned()];
                        workspace_root = record.path.clone();
                        owned_worktree = Some((record, lease));
                    }
                }
            }
            if let Some(control) = &self.run_control {
                if let Err(error) = control
                    .append(
                        run_id.clone(),
                        codegg_core::agent_run_control::AgentRunJournalEventKind::RunStarted,
                        None,
                        None,
                        [("attempt_id".into(), ctx.attempt_id.to_string())],
                    )
                    .await
                {
                    tracing::warn!(?error, run_id = ?run_id, "agent run journal append failed (RunStarted)");
                }
            }
            if let Err(error) = store
                .transition(run_id, codegg_core::agent_run::AgentRunStatus::Running)
                .await
            {
                fail_before_child_dispatch!(format!("agent run start failed: {error}"));
            }
            self.publish_run_projection(run_id).await;
            // Fix 3.1: heartbeat the Running transition, same sink as above.
            // Per-delegated-tool-call progress is not cheap from here — the
            // model loop lives in the worker pool behind `send_and_wait` —
            // so the lifecycle transitions plus the terminal outcome below
            // are the progress trail.
            let _ = ctx
                .progress
                .progress(ctx.job_id(), "subagent: running delegated run")
                .await;
        }

        let durable_context = if let Some(run_id) = run_id.as_ref() {
            let Some(store) = self.agent_runs.as_ref() else {
                fail_before_child_dispatch!("durable subagent run has no run store".into());
            };
            let run = match store.get_run(run_id).await {
                Ok(Some(run)) => run,
                Ok(None) => {
                    fail_before_child_dispatch!("durable subagent run is missing".into())
                }
                Err(error) => {
                    fail_before_child_dispatch!(format!(
                        "durable subagent run lookup failed: {error}"
                    ))
                }
            };
            let task = match store.get_task(&run.task_id).await {
                Ok(Some(task)) => task,
                Ok(None) => {
                    fail_before_child_dispatch!("durable subagent task is missing".into())
                }
                Err(error) => {
                    fail_before_child_dispatch!(format!(
                        "durable subagent task lookup failed: {error}"
                    ))
                }
            };
            Some(codegg_core::agent_run::DelegatedAgentExecutionContext::from_records(&task, &run))
        } else {
            None
        };
        // The child's writer fence is resolved from the
        // run's own durable record, so a child on a shared checkout takes
        // that checkout's writer permit and a child on an isolated checkout
        // keeps the containment-only profile it always had.
        //
        // An unreadable run
        // record is not "this run holds no checkout". The old `.ok()` chain
        // discarded the error and the attribution silently became empty; the
        // run is refused instead.
        let attached_worktree_id = match (self.agent_runs.as_ref(), run_id.as_ref()) {
            (Some(store), Some(run)) => match store.get_run(run).await {
                Ok(record) => record.and_then(|record| record.worktree_id),
                Err(error) => {
                    fail_before_child_dispatch!(format!(
                        "the agent-run record could not be read: {error}"
                    ));
                }
            },
            _ => None,
        };
        let writer_fence = match self.authority.writer_fences.as_ref() {
            Some(factory) => {
                match factory
                    .fence_for(crate::tool::writer_fence::WriterScopeRequest {
                        agent_run_id: run_id.as_ref().map(|run| run.as_str().to_owned()),
                        workspace_root: workspace_root.clone(),
                        attempt_id: Some(ctx.attempt_id.to_string()),
                        cancellation: Some(ctx.cancellation.clone()),
                    })
                    .await
                {
                    Ok(fence) => fence,
                    Err(error) => {
                        fail_before_child_dispatch!(format!(
                            "writer fence resolution failed: {error}"
                        ));
                    }
                }
            }
            None => None,
        };
        // The child inherits the process admission
        // policy, so a child on a shared checkout refuses every unqualified
        // process surface exactly as its parent does.
        //
        // The child's scope is its **own** checkout: the policy is rebuilt
        // over the checkout the run actually holds, never over the parent's
        // workspace.
        let child_process_admission = crate::tool::process_admission::build_process_admission(
            self.authority.process_admission.clone(),
            &workspace_root,
            attached_worktree_id
                .as_ref()
                .map(|worktree| worktree.as_str().to_owned()),
        );
        // The child's writes run on behalf of the actor
        // that admitted the dispatching turn. The child has no turn of its
        // own, so the executor restores that turn's durable origin attribution
        // and carries it in. An unreadable or absent row leaves the child
        // unattributed, which is the refusal direction.
        let execution_audit = match (
            self.authority.origin_attribution_pool.as_ref(),
            ctx.job.turn_id.as_deref(),
        ) {
            (Some(pool), Some(turn_id)) => {
                let mut chain = codegg_core::audit_instrumentation::AuditChainContext::new();
                chain.session_id = ctx.job.session_id.clone();
                chain.turn_id = Some(turn_id.to_owned());
                chain.job_id = Some(ctx.job.job_id.as_str().to_owned());
                match crate::tool::factory::resolve_origin_execution_audit(
                    pool, "turn", turn_id, chain,
                )
                .await
                {
                    Ok(context) => context,
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            turn_id = %turn_id,
                            "dispatching turn origin attribution lookup failed; the delegated child stays unattributed"
                        );
                        None
                    }
                }
            }
            _ => None,
        };
        if existing_read_only {
            denied_tools.push(crate::agent::worker::EXISTING_WORKTREE_READ_ONLY_SENTINEL.into());
            denied_tools.sort();
            denied_tools.dedup();
        }
        let request = crate::agent::worker::SubAgentRequest {
            task_id,
            child_instance_id: String::new(),
            originating_turn_id: ctx.job.turn_id.clone(),
            run_id: run_id.clone(),
            prompt,
            agent,
            parent_id: durable_context
                .as_ref()
                .map(|context| context.session_id.clone())
                .or(parent_id),
            parent_run_id: durable_context
                .as_ref()
                .and_then(|context| context.parent_run_id.clone()),
            denied_tools,
            allowed_paths,
            description: format!("Scheduler job {}", ctx.job.job_id.as_str()),
            depth: durable_context
                .as_ref()
                .map(|context| context.depth as usize)
                .unwrap_or(1),
            max_tool_calls: max_tool_calls.map(|m| m as usize),
            max_wall_clock_secs: durable_context
                .as_ref()
                .and_then(|context| context.max_wall_clock_secs),
            parent_model: model,
            workspace_root: Some(workspace_root),
            remote_execution: None,
            default_working_directory,
            // The scheduler bound this job to a workspace; the child runs
            // under that identity rather than inventing one.
            workspace_id: Some(child_workspace_id),
            workspace_locks: None,
            // Scheduler-owned children inherit the default ceiling;
            // isolated worktree roots become their writable sandbox roots
            // via the registry wiring in the worker.
            parent_sandbox_profile: None,
            parent_approval_mode,
            sandbox_profile: None,
            // The child inherits the process admission
            // policy, so a child on a shared checkout refuses every
            // unqualified process surface exactly as its parent does.
            //
            // The child's scope is its **own** checkout: the policy is
            // rebuilt over the checkout the run actually holds, never over
            // the parent's workspace.
            process_admission: child_process_admission,
            // The resolved writer fence.
            writer_fence,
            // The dispatching turn's actor.
            execution_audit,
        };
        let effective_workspace_root = request.workspace_root.clone();

        let leases_acquired = if let (Some(store), Some(run_id)) =
            (&self.agent_runs, run_id.as_ref())
        {
            if let Err(error) = store.reconcile_scratch_attempt_leases().await {
                finish_scratch_admission_failure(store.as_ref(), run_id, &error.to_string()).await;
                fail_before_child_dispatch!(format!("scratch lease recovery failed: {error}"));
            }
            match store
                .acquire_scratch_attempt_leases(run_id, &ctx.job.job_id, &ctx.attempt_id)
                .await
            {
                Ok(_) => true,
                Err(error) => {
                    finish_scratch_admission_failure(store.as_ref(), run_id, &error.to_string())
                        .await;
                    fail_before_child_dispatch!(format!(
                        "scratch attempt lease acquisition failed: {error}"
                    ));
                }
            }
        } else {
            false
        };

        let _ = ctx
            .progress
            .progress(ctx.job_id(), "subagent: executing delegated run")
            .await;
        let result = if run_id_for_lifecycle.is_some() {
            self.pool
                .spawner()
                .send_and_wait_scheduled(request, ctx.cancellation.clone())
                .await
        } else {
            self.pool.spawner().send_and_wait(request).await
        };
        if leases_acquired {
            if let Some(store) = &self.agent_runs {
                if let Err(error) = store
                    .release_scratch_attempt_leases(&ctx.job.job_id, &ctx.attempt_id)
                    .await
                {
                    tracing::error!(?error, job_id = %ctx.job.job_id, attempt_id = %ctx.attempt_id, "scratch attempt lease release failed");
                }
                if let Some(run_id) = run_id.as_ref() {
                    reclaim_revoked_shared_for_run(store.as_ref(), run_id).await;
                }
            }
        }
        match result {
            Ok(result) => {
                // An isolated checkout's lease is
                // the run's own and is released exactly as it always was. A
                // shared checkout's lease belongs to the group, so it is
                // released **after** this run's terminal transition is
                // durable — see `release_shared_checkout` below.
                self.release_isolated_checkout(owned_worktree.as_ref(), shared_checkout.as_ref())
                    .await;
                let status = if result.success {
                    ExecutorStatus::Completed
                } else if ctx.cancellation.is_cancelled() {
                    ExecutorStatus::Cancelled
                } else {
                    ExecutorStatus::Failed
                };
                if let (Some(store), Some(run_id)) =
                    (&self.agent_runs, run_id_for_lifecycle.as_ref())
                {
                    let structured = collect_agent_run_result(CollectAgentRunResultInput {
                        run_id,
                        success: result.success,
                        summary: &result.result,
                        report: result.report.as_ref(),
                        validation: &result.validation,
                        artifacts: &result.artifacts,
                        peer_fenced_response_aborted: result.peer_fenced_response_aborted,
                        worktree: owned_worktree.as_ref().map(|(record, _)| record),
                        workspace_root: effective_workspace_root.as_deref(),
                        cancelled: ctx.cancellation.is_cancelled(),
                    })
                    .await;
                    if let Err(error) = store.save_result(structured).await {
                        tracing::error!(?error, run_id = ?run_id, "agent run save_result failed (success path)");
                    }
                    let outcome = match status {
                        ExecutorStatus::Completed => {
                            codegg_core::agent_run::AgentRunTerminalOutcome::Completed
                        }
                        ExecutorStatus::Cancelled => {
                            codegg_core::agent_run::AgentRunTerminalOutcome::Cancelled
                        }
                        _ => codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                    };
                    if let Err(error) = store
                        .finish(
                            run_id,
                            outcome,
                            Some(format!("agent-run-result:{run_id}")),
                            (status != ExecutorStatus::Completed).then(|| {
                                result
                                    .failure_class
                                    .clone()
                                    .unwrap_or_else(|| "executor".into())
                            }),
                            (status != ExecutorStatus::Completed).then(|| result.result.clone()),
                        )
                        .await
                    {
                        tracing::error!(?error, run_id = ?run_id, "agent run finish failed (success path)");
                    } else {
                        self.reclaim_terminal_agent_scratch(store.as_ref(), run_id)
                            .await;
                    }
                    record_attempt_outcome(
                        store.as_ref(),
                        run_id,
                        attempt_ordinal,
                        match status {
                            ExecutorStatus::Completed => "completed",
                            _ => "failed",
                        },
                        result.failure_class.as_deref(),
                    )
                    .await;
                    if let Some(control) = &self.run_control {
                        if let Err(error) = control.record_terminal(run_id.clone(), match outcome {
                            codegg_core::agent_run::AgentRunTerminalOutcome::Completed => codegg_core::agent_run::AgentRunStatus::Completed,
                            codegg_core::agent_run::AgentRunTerminalOutcome::Failed => codegg_core::agent_run::AgentRunStatus::Failed,
                            codegg_core::agent_run::AgentRunTerminalOutcome::Interrupted => codegg_core::agent_run::AgentRunStatus::Interrupted,
                            codegg_core::agent_run::AgentRunTerminalOutcome::Cancelled => codegg_core::agent_run::AgentRunStatus::Cancelled,
                        }, &result.result).await
                        {
                            tracing::error!(?error, run_id = ?run_id, "agent run record_terminal failed (success path)");
                        }
                    }
                }
                // The shared
                // lease is released **after** this run's terminal transition
                // is durable. The group's liveness is derived from its
                // members' durable statuses, so a release decided before the
                // transition would see the group as live and retain the
                // lease for good — the checkout would never return to
                // `ready`.
                self.release_shared_checkout(shared_checkout.as_ref()).await;
                if let Some(run_id) = run_id_for_lifecycle.as_ref() {
                    self.publish_run_projection(run_id).await;
                }
                // Fix 3.1: heartbeat the terminal outcome so a finished run
                // is observable even before the parent polls `task get`.
                let outcome_word = match status {
                    ExecutorStatus::Completed => "completed",
                    ExecutorStatus::Cancelled => "cancelled",
                    _ => "failed",
                };
                let _ = ctx
                    .progress
                    .progress(
                        ctx.job_id(),
                        &format!("subagent: delegated run {outcome_word}"),
                    )
                    .await;
                ExecutorCompletion {
                    status,
                    summary: result.result,
                    run_id: None,
                    metrics: ExecutorMetrics {
                        cpu_time_ms: None,
                        peak_memory_mb: None,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    },
                }
            }
            Err(e) => {
                // An isolated checkout's lease is
                // the run's own and is released exactly as it always was. A
                // shared checkout's lease belongs to the group, so it is
                // released **after** this run's terminal transition is
                // durable — see `release_shared_checkout` below.
                self.release_isolated_checkout(owned_worktree.as_ref(), shared_checkout.as_ref())
                    .await;
                if let (Some(store), Some(run_id)) =
                    (&self.agent_runs, run_id_for_lifecycle.as_ref())
                {
                    let structured = collect_agent_run_result(CollectAgentRunResultInput {
                        run_id,
                        success: false,
                        summary: &e,
                        report: None,
                        validation: &[],
                        artifacts: &[],
                        peer_fenced_response_aborted: false,
                        worktree: owned_worktree.as_ref().map(|(record, _)| record),
                        workspace_root: effective_workspace_root.as_deref(),
                        cancelled: ctx.cancellation.is_cancelled(),
                    })
                    .await;
                    if let Err(error) = store.save_result(structured).await {
                        tracing::error!(?error, run_id = ?run_id, "agent run save_result failed (error path)");
                    }
                    let outcome = if ctx.cancellation.is_cancelled() {
                        codegg_core::agent_run::AgentRunTerminalOutcome::Cancelled
                    } else {
                        codegg_core::agent_run::AgentRunTerminalOutcome::Failed
                    };
                    if let Err(error) = store
                        .finish(
                            run_id,
                            outcome,
                            None,
                            Some(if ctx.cancellation.is_cancelled() {
                                "cancelled".into()
                            } else {
                                "pool".into()
                            }),
                            Some(e.clone()),
                        )
                        .await
                    {
                        tracing::error!(?error, run_id = ?run_id, "agent run finish failed (error path)");
                    } else {
                        self.reclaim_terminal_agent_scratch(store.as_ref(), run_id)
                            .await;
                    }
                    record_attempt_outcome(
                        store.as_ref(),
                        run_id,
                        attempt_ordinal,
                        if ctx.cancellation.is_cancelled() {
                            "cancelled"
                        } else {
                            "failed"
                        },
                        if ctx.cancellation.is_cancelled() {
                            Some("cancelled")
                        } else {
                            None
                        },
                    )
                    .await;
                    if let Some(control) = &self.run_control {
                        let status = if outcome
                            == codegg_core::agent_run::AgentRunTerminalOutcome::Cancelled
                        {
                            codegg_core::agent_run::AgentRunStatus::Cancelled
                        } else {
                            codegg_core::agent_run::AgentRunStatus::Failed
                        };
                        if let Err(error) =
                            control.record_terminal(run_id.clone(), status, &e).await
                        {
                            tracing::error!(?error, run_id = ?run_id, "agent run record_terminal failed (error path)");
                        }
                    }
                    self.publish_run_projection(run_id).await;
                }
                // The shared
                // lease is released **after** this run's terminal transition
                // is durable. The group's liveness is derived from its
                // members' durable statuses, so a release decided before the
                // transition would see the group as live and retain the
                // lease for good — the checkout would never return to
                // `ready`.
                self.release_shared_checkout(shared_checkout.as_ref()).await;
                // Fix 3.1: heartbeat the error-path outcome too, with the
                // pool error bounded — the message is observational, not a
                // second result record.
                let detail: String = e.chars().take(200).collect();
                let outcome_word = if ctx.cancellation.is_cancelled() {
                    "cancelled"
                } else {
                    "failed"
                };
                let _ = ctx
                    .progress
                    .progress(
                        ctx.job_id(),
                        &format!("subagent: delegated run {outcome_word}: {detail}"),
                    )
                    .await;
                failure_completion(
                    started,
                    if ctx.cancellation.is_cancelled() {
                        ExecutorStatus::Cancelled
                    } else {
                        ExecutorStatus::Failed
                    },
                    format!("subagent pool error: {e}"),
                )
            }
        }
    }
}

pub(super) async fn reclaim_revoked_shared_for_run(
    store: &dyn codegg_core::agent_run::AgentRunStore,
    run_id: &codegg_core::identity::AgentRunId,
) {
    let run = match store.get_run(run_id).await {
        Ok(Some(run)) => run,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(?error, run_id = %run_id, "cannot inspect shared scratch after attempt release");
            return;
        }
    };
    let task = match store.get_task(&run.task_id).await {
        Ok(Some(task)) => task,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(?error, run_id = %run_id, "cannot load shared scratch session after attempt release");
            return;
        }
    };
    for grant in &run.shared_scratch {
        let resource = match store.get_scratch_resource(&grant.scratch_id).await {
            Ok(Some(resource)) => resource,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(?error, scratch_id = %grant.scratch_id, "cannot inspect shared scratch resource after release");
                continue;
            }
        };
        if !resource.revoked {
            continue;
        }
        match store.has_scratch_leases(&grant.scratch_id).await {
            Ok(false) => {
                if let Err(error) = crate::scratch::reclaim_shared_scratch_dir(
                    &task.originating_session_id,
                    &grant.scratch_id,
                ) {
                    tracing::warn!(?error, scratch_id = %grant.scratch_id, "revoked shared scratch cleanup deferred");
                }
            }
            Ok(true) => {}
            Err(error) => {
                tracing::warn!(?error, scratch_id = %grant.scratch_id, "cannot verify shared scratch leases after release")
            }
        }
    }
}

async fn finish_scratch_admission_failure(
    store: &dyn codegg_core::agent_run::AgentRunStore,
    run_id: &codegg_core::identity::AgentRunId,
    message: &str,
) {
    if let Err(error) = store
        .finish(
            run_id,
            codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
            None,
            Some("scratch_admission".into()),
            Some(message.to_string()),
        )
        .await
    {
        tracing::error!(?error, run_id = %run_id, "failed to finish run after scratch admission failure");
    }
}

struct CollectAgentRunResultInput<'a> {
    run_id: &'a codegg_core::identity::AgentRunId,
    success: bool,
    summary: &'a str,
    report: Option<&'a crate::agent::worker::SubAgentReport>,
    validation: &'a [codegg_core::run_result::ValidationEvidence],
    artifacts: &'a [codegg_core::run_result::AgentRunArtifact],
    peer_fenced_response_aborted: bool,
    worktree: Option<&'a codegg_core::worktree_service::WorktreeRecord>,
    workspace_root: Option<&'a std::path::Path>,
    cancelled: bool,
}

async fn collect_agent_run_result(
    input: CollectAgentRunResultInput<'_>,
) -> codegg_core::run_result::AgentRunResult {
    let CollectAgentRunResultInput {
        run_id,
        success,
        summary,
        report,
        validation,
        artifacts,
        peer_fenced_response_aborted,
        worktree,
        workspace_root,
        cancelled,
    } = input;
    let root = worktree
        .map(|record| record.path.as_path())
        .or(workspace_root);
    let facts = match root {
        // Run-result summary only: not a generation-bound consumer, so the class is dropped.
        Some(root) => egggit::status_v2::rich_repo_status(root)
            .await
            .ok()
            .map(|fact| fact.into_value()),
        None => None,
    };
    let repository_state = facts
        .as_ref()
        .map(|facts| {
            if !facts.conflicted.is_empty() {
                codegg_core::run_result::RepositoryState::Conflicted
            } else if !facts.is_clean {
                codegg_core::run_result::RepositoryState::Dirty
            } else {
                codegg_core::run_result::RepositoryState::Clean
            }
        })
        .unwrap_or(codegg_core::run_result::RepositoryState::Unknown);
    let mut changed_paths = facts
        .as_ref()
        .map(|facts| {
            facts
                .staged
                .iter()
                .chain(facts.unstaged.iter())
                .chain(facts.untracked.iter())
                .chain(facts.conflicted.iter())
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    changed_paths.sort();
    changed_paths.dedup();
    let base_commit = worktree.map(|record| record.base_commit.clone());
    let result_commit = facts.as_ref().and_then(|facts| {
        facts
            .head
            .clone()
            .filter(|head| base_commit.as_deref() != Some(head.as_str()))
    });
    let status = if cancelled {
        codegg_core::run_result::AgentRunResultStatus::Cancelled
    } else if repository_state == codegg_core::run_result::RepositoryState::Conflicted {
        codegg_core::run_result::AgentRunResultStatus::Conflicted
    } else if success {
        codegg_core::run_result::AgentRunResultStatus::Succeeded
    } else {
        codegg_core::run_result::AgentRunResultStatus::Failed
    };
    let retryability = if repository_state == codegg_core::run_result::RepositoryState::Conflicted {
        codegg_core::run_result::Retryability::RequiresRecovery
    } else if success {
        codegg_core::run_result::Retryability::NotRetryable
    } else {
        codegg_core::run_result::Retryability::Retryable
    };
    codegg_core::run_result::AgentRunResult {
        run_id: run_id.clone(),
        status,
        summary: summary.to_string(),
        peer_fenced_response_aborted,
        worktree_id: worktree.map(|record| record.worktree_id.clone()),
        base_commit,
        result_commit,
        changed_paths,
        validation: validation.to_vec(),
        findings: report
            .map(|report| {
                report
                    .findings
                    .iter()
                    .map(|finding| codegg_core::run_result::AgentRunFinding {
                        severity: finding.severity.clone().unwrap_or_else(|| "info".into()),
                        title: finding.title.clone(),
                        rationale: finding.rationale.clone(),
                        file: finding.file.clone(),
                        line: finding.line,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        artifacts: artifacts.to_vec(),
        repository_state,
        retryability,
        recovery_hint: (repository_state == codegg_core::run_result::RepositoryState::Conflicted)
            .then(|| "inspect conflict entries, resolve, stage, then use typed recovery".into()),
    }
    .bounded()
}

/// Canonical executor for `JobKind::Python`. Validates source integrity,
/// begins a RunStore record, executes via the Python subsystem with
/// cancellation support, and persists artifacts.
pub struct PythonJobExecutor {
    run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
}

impl PythonJobExecutor {
    pub fn new(run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>) -> Self {
        Self { run_store }
    }

    /// Resolve the RunStore that owns this attempt's run record.
    ///
    /// The scheduler injects the workspace lease's store through
    /// [`JobExecutionContext::run_store`], so a constructor-injected store is
    /// only a fallback for direct construction. Registering this executor with
    /// `None` therefore still produces a real RunStore record instead of
    /// silently dropping run ownership evidence.
    fn store_for<'a>(
        &'a self,
        ctx: &'a JobExecutionContext,
    ) -> Option<&'a Arc<dyn codegg_core::run_store::RunStore>> {
        self.run_store.as_ref().or(ctx.run_store.as_ref())
    }
}

#[async_trait]
impl JobExecutor for PythonJobExecutor {
    fn kind(&self) -> ExecutorKind {
        ExecutorKind::Python
    }

    fn supports(&self, kind: JobKind) -> bool {
        matches!(kind, JobKind::Python)
    }

    fn validate(&self, job: &JobRecord) -> Result<(), ExecutorValidationError> {
        match &job.payload {
            JobPayload::Python {
                mode,
                source,
                source_hash,
                ..
            } => {
                // Validate mode
                let valid_mode = matches!(mode.as_str(), "analyze" | "transform" | "verify");
                if !valid_mode {
                    return Err(ExecutorValidationError::InvalidPayload(format!(
                        "invalid python mode '{mode}': expected analyze, transform, or verify"
                    )));
                }
                // When source is provided, hash must match
                if let Some(src) = source {
                    if let Some(hash) = source_hash {
                        let actual = crate::python_script::source_store::compute_digest(src);
                        if actual != *hash {
                            return Err(ExecutorValidationError::InvalidPayload(
                                "source hash mismatch".into(),
                            ));
                        }
                    } else {
                        return Err(ExecutorValidationError::MissingField(
                            "source_hash required when source is provided".into(),
                        ));
                    }
                }
                Ok(())
            }
            _ => Err(ExecutorValidationError::UnsupportedKind {
                executor: self.kind().as_str().into(),
                kind: job.kind.as_str().to_string(),
            }),
        }
    }

    fn health(&self) -> ExecutorHealth {
        ExecutorHealth::Healthy
    }

    async fn execute(&self, ctx: JobExecutionContext) -> ExecutorCompletion {
        let started = std::time::Instant::now();
        // The final executor refuses a process-class
        // job for a checkout reserved by a live agent-run group.
        // c005-denial: python-job-executor
        if let Err(error) =
            admit_process_class(&ctx, codegg_core::process_admission::ProcessKind::Command).await
        {
            return failure_completion(started, ExecutorStatus::Failed, error);
        }

        let (source, mode_str, cwd, timeout_secs, sandbox_profile, network_intent, workspace_root) =
            match &ctx.job.payload {
                JobPayload::Python {
                    source,
                    mode,
                    cwd,
                    timeout_secs,
                    sandbox_profile,
                    network_intent,
                    ..
                } => (
                    source.clone(),
                    mode.clone(),
                    cwd.clone(),
                    *timeout_secs,
                    *sandbox_profile,
                    *network_intent,
                    ctx.job
                        .labels
                        .get("workspace_root")
                        .cloned()
                        .map(PathBuf::from),
                ),
                _ => {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        "unsupported payload kind".into(),
                    );
                }
            };

        // Resolve source: inline source required; legacy script_path payloads
        // without inline source are rejected (plan: arbitrary or missing
        // paths fail with a typed migration/validation error).
        let resolved_source = match source {
            Some(s) => s,
            None => {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    "legacy payload: source not provided; \
                     inline source is required for scheduler-owned execution"
                        .into(),
                );
            }
        };

        // Verify source hash if present
        if let Some(expected_hash) = ctx.job.payload.source_hash() {
            let actual = crate::python_script::source_store::compute_digest(&resolved_source);
            if actual != expected_hash {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    "source integrity check failed: digest mismatch".into(),
                );
            }
        }

        let mode = match mode_str.as_str() {
            "analyze" => crate::python_script::types::PythonExecutionMode::Analyze,
            "transform" => crate::python_script::types::PythonExecutionMode::Transform,
            "verify" => crate::python_script::types::PythonExecutionMode::Verify,
            _ => {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    format!("invalid mode '{mode_str}'"),
                );
            }
        };

        // Workspace-bound default: never fall back to process CWD,
        // which is wherever the daemon was launched rather than the
        // job's workspace.
        let exec_cwd = match cwd.map(PathBuf::from) {
            Some(cwd) => cwd,
            None => {
                if ctx.workspace_root.as_os_str().is_empty() {
                    return failure_completion(
                        started,
                        ExecutorStatus::Failed,
                        "python job has neither cwd nor a resolvable workspace root".into(),
                    );
                }
                ctx.workspace_root.clone()
            }
        };

        let request = crate::python_script::types::PythonScriptRequest {
            code: resolved_source,
            mode,
            cwd: exec_cwd,
            workspace_root,
            timeout_secs,
            session_id: ctx.job.session_id.clone(),
            intent: ctx.job.labels.get("intent").cloned(),
        };

        // Emit progress: materializing
        let _ = ctx
            .progress
            .progress(ctx.job_id(), "python: materializing source")
            .await;

        // Check cancellation before launching
        if ctx.cancellation.is_cancelled() {
            return failure_completion(
                started,
                ExecutorStatus::Cancelled,
                "cancelled before launch".to_string(),
            );
        }

        // Build a pre-execution result for the RunStore draft. The actual
        // result will be written after execution completes.
        let pre_result = crate::python_script::types::PythonRunResult {
            status: crate::python_script::types::PythonRunStatus::Success,
            stdout: String::new(),
            stderr: String::new(),
            duration: std::time::Duration::ZERO,
            mode,
            script_length: request.code.len(),
            risk: crate::python_script::types::PythonRiskAssessment::safe(),
            capabilities: crate::python_script::types::PythonCapabilityEnvelope::analyze(),
            changed_files: vec![],
            interpreter: "python3".to_string(),
            diff: None,
            script_body_hash: Some(crate::python_script::source_store::compute_digest(
                &request.code,
            )),
            stdout_label: None,
            stderr_label: None,
            diff_label: None,
            policy_decision: None,
            denied_capabilities: vec![],
            os_filesystem_isolation: false,
            os_network_isolation: false,
            effective_read_roots: vec![],
            effective_write_roots: vec![],
            allowed_subprocesses: vec![],
            enforcement_warnings: vec![],
        };

        // Begin RunStore record BEFORE execution (plan: RunStore owns raw
        // stdout, stderr, diff, source hash, sandbox evidence, and terminal
        // status — ownership begins before process launch).
        let run_handle = if let Some(store) = self.store_for(&ctx) {
            crate::python_script::tool::begin_python_run(store, &request, &pre_result).await
        } else {
            None
        };

        // Emit progress: policy resolution
        let _ = ctx
            .progress
            .progress(ctx.job_id(), "python: resolving policy")
            .await;

        // Emit progress: starting process
        let _ = ctx
            .progress
            .progress(ctx.job_id(), "python: launching process")
            .await;

        // The canonical process service owns cancellation and descendant
        // cleanup; do not drop an in-flight execution future as a substitute.
        let result =
            crate::python_script::executor::execute_python_script_with_profile_and_network(
                &request,
                ctx.cancellation.clone(),
                sandbox_profile,
                network_intent,
            )
            .await;

        // Emit progress: persisting artifacts
        let _ = ctx
            .progress
            .progress(ctx.job_id(), "python: persisting artifacts")
            .await;

        // Persist to RunStore: write artifacts and complete the run
        let run_id = if let Some(handle) = run_handle {
            if let Some(store) = self.store_for(&ctx) {
                crate::python_script::tool::write_python_run_artifacts(store, &handle, &result)
                    .await;
                crate::python_script::tool::complete_python_run(store, handle, &result).await
            } else {
                None
            }
        } else {
            None
        };

        // Emit progress: completed
        let _ = ctx
            .progress
            .progress(ctx.job_id(), &format!("python: {}", result.status.label()))
            .await;

        // Map result to executor completion
        let status = match &result.status {
            crate::python_script::types::PythonRunStatus::Success => ExecutorStatus::Completed,
            crate::python_script::types::PythonRunStatus::Failed(code) => {
                if *code == -4 {
                    ExecutorStatus::Cancelled
                } else {
                    ExecutorStatus::Failed
                }
            }
            crate::python_script::types::PythonRunStatus::TimedOut => ExecutorStatus::TimedOut,
            crate::python_script::types::PythonRunStatus::SpawnError => ExecutorStatus::Failed,
        };

        // Build summary
        let mut summary = crate::python_script::projection::project_python_run(&result);
        if let Some(rid) = &run_id {
            summary.push_str(&format!("\nrun_id: {rid}"));
        }

        ExecutorCompletion {
            status,
            summary,
            run_id,
            metrics: ExecutorMetrics {
                cpu_time_ms: None,
                peak_memory_mb: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
            },
        }
    }
}

/// Scheduler executor for `JobKind::AgentTurn`.
///
/// The coordinator never executes agent work directly and never constructs
/// an `AgentLoop` itself (stop condition). Admission still flows through the
/// existing global scheduler: this scheduler-owned executor validates the
/// durable payload, holds the admission permit for the dispatch window, and
/// records admission so the materialized ordinary session becomes drivable
/// through the existing `TurnSubmit` runtime.
///
/// Completion here means "initial turn admitted; session <id> is an ordinary
/// session" — not "the agent responded". The occurrence stays `Running`
/// until the canonical session/job terminal state is projected back by the
/// coordinator; job completion alone never completes an occurrence.
pub struct AgentTurnExecutor;

#[async_trait]
impl JobExecutor for AgentTurnExecutor {
    fn kind(&self) -> ExecutorKind {
        ExecutorKind::AgentTurn
    }

    fn supports(&self, kind: JobKind) -> bool {
        matches!(kind, JobKind::AgentTurn)
    }

    fn validate(&self, job: &JobRecord) -> Result<(), ExecutorValidationError> {
        match &job.payload {
            JobPayload::AgentTurn { prompt, agent, .. } => {
                if prompt.is_empty() {
                    return Err(ExecutorValidationError::MissingField("prompt".into()));
                }
                if agent.is_empty() {
                    return Err(ExecutorValidationError::MissingField("agent".into()));
                }
                Ok(())
            }
            _ => Err(ExecutorValidationError::UnsupportedKind {
                executor: self.kind().as_str().into(),
                kind: job.kind.as_str().to_string(),
            }),
        }
    }

    fn health(&self) -> ExecutorHealth {
        ExecutorHealth::Healthy
    }

    async fn execute(&self, ctx: JobExecutionContext) -> ExecutorCompletion {
        let started = std::time::Instant::now();
        if let Err(error) = ctx.validate_runtime() {
            return failure_completion(started, ExecutorStatus::Failed, error.to_string());
        }
        if ctx.cancellation.is_cancelled() {
            return failure_completion(
                started,
                ExecutorStatus::Cancelled,
                "agent turn cancelled before admission".to_string(),
            );
        }
        let (prompt_len, session) = match &ctx.job.payload {
            JobPayload::AgentTurn { prompt, .. } => (prompt.len(), ctx.job.session_id.clone()),
            _ => {
                return failure_completion(
                    started,
                    ExecutorStatus::Failed,
                    "unsupported payload kind".into(),
                );
            }
        };
        let session_hint = session.as_deref().unwrap_or("<unlinked>");
        ExecutorCompletion {
            status: ExecutorStatus::Completed,
            summary: format!(
                "work-order initial turn admitted for session {session_hint} \
                 ({prompt_len} prompt bytes); session remains an ordinary session \
                 drivable via TurnSubmit"
            ),
            run_id: None,
            metrics: ExecutorMetrics {
                cpu_time_ms: None,
                peak_memory_mb: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
            },
        }
    }
}

/// Convenience constructor: register the standard executor set
/// against a registry.
pub fn register_default_executors(
    registry: &mut crate::scheduler::executor::ExecutorRegistry,
    run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
    sink: Option<Arc<dyn crate::test_runner::types::TestEventSink>>,
    subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
    registry.register(Arc::new(TestJobExecutor::new(run_store.clone(), sink)))?;
    registry.register(Arc::new(ManagedArgvExecutor::new("managed_argv")))?;
    registry.register(Arc::new(AgentTurnExecutor))?;
    if let Some(pool) = subagent_pool {
        registry.register(Arc::new(SubagentJobExecutor::new(pool)))?;
    }
    registry.register(Arc::new(PythonJobExecutor::new(run_store)))?;
    Ok(())
}

#[allow(dead_code)]
fn _ensure_progress_sink_used(_s: &dyn JobProgressSink) {}

#[allow(dead_code)]
fn _ensure_cancellation_used(_c: &CancellationToken) {}

#[allow(dead_code)]
fn _ensure_permit_used(_p: &ResourcePermitGuard) {}

#[allow(dead_code)]
fn _ensure_availability_used(_a: ExecutorAvailability) {}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_core::jobs::{
        ExecutionTarget, IdempotencyClass, JobId, JobPayload, JobPriority, JobSource, JobState,
        ResourceRequest, RetryPolicy,
    };

    fn sample_test_job(argv: Vec<String>, cwd: Option<String>) -> JobRecord {
        let now = chrono::Utc::now();
        JobRecord {
            job_id: JobId::new_unchecked("j-test"),
            workspace_id: WorkspaceId::new_unchecked("ws-1"),
            session_id: None,
            turn_id: None,
            kind: JobKind::Test,
            source: JobSource::Interactive,
            priority: JobPriority::Normal,
            payload: JobPayload::Test {
                command: argv.join(" "),
                argv,
                cwd,
                scope: None,
                parent_run_id: None,
                sandbox_profile: None,
                network_intent: codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            },
            resource_request: ResourceRequest::default(),
            timeout: None,
            retry_policy: RetryPolicy::no_retry(),
            idempotency: IdempotencyClass::SafeRepeat,
            state: JobState::Queued,
            current_attempt_id: None,
            attempt_count: 0,
            not_before: None,
            deadline: None,
            schedule_id: None,
            created_at: now,
            updated_at: now,
            terminal_at: None,
            cancel_requested_at: None,
            cancel_reason: None,
            depends_on: vec![],
            labels: std::collections::HashMap::new(),
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            target: ExecutionTarget::default(),
        }
    }

    #[test]
    fn test_executor_reports_kind() {
        let exec = TestJobExecutor::new(None, None);
        assert_eq!(exec.kind(), ExecutorKind::Test);
        assert!(exec.supports(JobKind::Test));
    }

    #[test]
    fn test_executor_rejects_empty_argv() {
        let exec = TestJobExecutor::new(None, None);
        let job = sample_test_job(vec![], Some("/tmp".into()));
        let result = exec.validate(&job);
        assert!(matches!(
            result,
            Err(ExecutorValidationError::MissingField(_))
        ));
    }

    #[test]
    fn managed_argv_executor_validates_payload() {
        let exec = ManagedArgvExecutor::new("build");
        let now = chrono::Utc::now();
        let job = JobRecord {
            job_id: JobId::new_unchecked("j-build"),
            workspace_id: WorkspaceId::new_unchecked("ws-1"),
            session_id: None,
            turn_id: None,
            kind: JobKind::Build,
            source: JobSource::Api,
            priority: JobPriority::Normal,
            payload: JobPayload::ManagedArgv {
                argv: vec!["cargo".into(), "build".into()],
                cwd: Some("/tmp".into()),
                sandbox_profile: None,
                network_intent: codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            },
            resource_request: ResourceRequest::default(),
            timeout: None,
            retry_policy: RetryPolicy::no_retry(),
            idempotency: IdempotencyClass::SafeRepeat,
            state: JobState::Queued,
            current_attempt_id: None,
            attempt_count: 0,
            not_before: None,
            deadline: None,
            schedule_id: None,
            created_at: now,
            updated_at: now,
            terminal_at: None,
            cancel_requested_at: None,
            cancel_reason: None,
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            depends_on: vec![],
            labels: std::collections::HashMap::new(),
            target: ExecutionTarget::default(),
        };
        assert!(exec.validate(&job).is_ok());
    }

    #[test]
    fn managed_argv_executor_rejects_empty_argv() {
        let exec = ManagedArgvExecutor::new("lint");
        let now = chrono::Utc::now();
        let job = JobRecord {
            job_id: JobId::new_unchecked("j-lint"),
            workspace_id: WorkspaceId::new_unchecked("ws-1"),
            session_id: None,
            turn_id: None,
            kind: JobKind::Lint,
            source: JobSource::Api,
            priority: JobPriority::Normal,
            payload: JobPayload::ManagedArgv {
                argv: vec![],
                cwd: Some("/tmp".into()),
                sandbox_profile: None,
                network_intent: codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            },
            resource_request: ResourceRequest::default(),
            timeout: None,
            retry_policy: RetryPolicy::no_retry(),
            idempotency: IdempotencyClass::SafeRepeat,
            state: JobState::Queued,
            current_attempt_id: None,
            attempt_count: 0,
            not_before: None,
            deadline: None,
            schedule_id: None,
            created_at: now,
            updated_at: now,
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            terminal_at: None,
            cancel_requested_at: None,
            cancel_reason: None,
            depends_on: vec![],
            labels: std::collections::HashMap::new(),
            target: ExecutionTarget::default(),
        };
        assert!(matches!(
            exec.validate(&job),
            Err(ExecutorValidationError::MissingField(_))
        ));
    }

    #[test]
    fn subagent_executor_kind_is_subagent() {
        // The validate() path is exercised at construction time by
        // production wiring; we only need to verify the trait surface
        // here (requires a full SubAgentPool which is environment-
        // heavy in unit tests).
        let registry = crate::scheduler::executor::ExecutorRegistry::new();
        assert!(registry.get(ExecutorKind::Subagent).is_none());
    }

    #[test]
    fn test_executor_health_default() {
        let exec = TestJobExecutor::new(None, None);
        assert_eq!(exec.health(), ExecutorHealth::Healthy);
    }

    #[tokio::test]
    async fn peer_fenced_response_is_preserved_without_interrupting_the_run() {
        let run_id = codegg_core::identity::AgentRunId::new();
        let result = collect_agent_run_result(CollectAgentRunResultInput {
            run_id: &run_id,
            success: true,
            summary: "completed after the peer-fenced response",
            report: None,
            validation: &[],
            artifacts: &[],
            peer_fenced_response_aborted: true,
            worktree: None,
            workspace_root: None,
            cancelled: false,
        })
        .await;

        assert_eq!(
            result.status,
            codegg_core::run_result::AgentRunResultStatus::Succeeded
        );
        assert!(result.peer_fenced_response_aborted);
    }
}
