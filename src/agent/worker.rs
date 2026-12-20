use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::{mpsc, oneshot, Mutex as TokioMutex, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::agent::r#loop::AgentLoop;
use crate::agent::Agent;
use crate::bus::events::AppEvent;
use crate::bus::global::GlobalEventBus;
use crate::config::schema::Config;
use crate::permission::PermissionChecker;
use crate::provider::ProviderRegistry;
use crate::session::SessionStore;
use crate::tool::task::TaskStore;
use crate::tool::ToolRegistry;
use codegg_core::agent_run_transcript::{
    AgentRunTranscriptStore, SqliteAgentRunTranscriptStore, TranscriptKind, TranscriptRole,
};

pub(crate) const EXISTING_WORKTREE_READ_ONLY_SENTINEL: &str =
    "__codegg_existing_worktree_read_only";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubAgentFinding {
    pub severity: Option<String>,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub title: String,
    pub rationale: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubAgentReport {
    pub summary: String,
    pub files_examined: Vec<String>,
    pub commands_run: Vec<String>,
    pub findings: Vec<SubAgentFinding>,
    pub next_steps: Vec<String>,
    pub confidence: Option<String>,
}

impl SubAgentReport {
    pub fn to_compact_text(&self) -> String {
        let mut lines = vec![self.summary.clone()];
        if !self.files_examined.is_empty() {
            lines.push(format!("Files: {}", self.files_examined.join(", ")));
        }
        if !self.commands_run.is_empty() {
            lines.push(format!("Commands: {}", self.commands_run.join(", ")));
        }
        if !self.findings.is_empty() {
            for f in &self.findings {
                let loc = f
                    .file
                    .as_ref()
                    .map(|file| {
                        format!(
                            " ({}{})",
                            file,
                            f.line.map(|l| format!(":{}", l)).unwrap_or_default()
                        )
                    })
                    .unwrap_or_default();
                lines.push(format!(
                    "[{}] {}{}: {}",
                    f.severity.as_deref().unwrap_or("info"),
                    f.title,
                    loc,
                    f.rationale
                ));
            }
        }
        if !self.next_steps.is_empty() {
            lines.push(format!("Next: {}", self.next_steps.join("; ")));
        }
        if let Some(ref conf) = self.confidence {
            lines.push(format!("Confidence: {}", conf));
        }
        lines.join("\n")
    }
}

/// The provenance of a delegated run's attempt.
///
/// A durable delegated run reaches a provider entry only as the run's
/// original attempt or as a claimed continuation of a terminal failure. The
/// provenance is resolved from the run's attempt record, so a dispatch that
/// carries neither cannot be told apart from an authorized attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelegatedAttemptProvenance {
    /// The run's first attempt.
    Original,
    /// A claimed continuation: a new attempt of the same run, seeded from the
    /// run's recorded transcript.
    Continuation,
}

#[derive(Debug, Clone)]
pub struct SubAgentRequest {
    pub task_id: u64,
    /// Stable identity for this dispatch generation, independent of the
    /// legacy numeric task id and durable AgentRun identity.
    pub child_instance_id: String,
    /// Immutable parent-turn lineage when this dispatch has a controlling turn.
    pub originating_turn_id: Option<String>,
    /// Durable identity of the run being executed, when scheduler-owned.
    pub run_id: Option<codegg_core::identity::AgentRunId>,
    pub prompt: String,
    pub agent: String,
    pub parent_id: Option<String>,
    pub parent_run_id: Option<codegg_core::identity::AgentRunId>,
    pub denied_tools: Vec<String>,
    pub allowed_paths: Vec<String>,
    pub description: String,
    pub depth: usize,
    pub max_tool_calls: Option<usize>,
    /// Durable per-attempt wall-clock budget. The configured child ceiling
    /// still wins when it is smaller.
    pub max_wall_clock_secs: Option<u64>,
    pub parent_model: Option<String>,
    pub workspace_root: Option<PathBuf>,
    /// Remote execution binding when this child descends from a remote
    /// workspace turn. A remote child carries no local workspace root and
    /// builds a remote proxy tool registry; it never falls back to local.
    pub remote_execution:
        Option<std::sync::Arc<crate::core::remote_execution::RemoteExecutionBinding>>,
    /// Relative directory captured from the parent turn. It is resolved
    /// beneath this child's workspace root, including an isolated checkout.
    pub default_working_directory: Option<PathBuf>,
    /// The daemon-owned workspace identity this child runs under.
    ///
    /// A tool call is authorized against a workspace identity and a path
    /// policy; a child that carries neither has every tool refused with
    /// "verified tool authority is missing workspace identity". The
    /// scheduler binds the workspace the job was admitted for, so the child
    /// inherits it rather than inventing one.
    pub workspace_id: Option<codegg_core::workspace::WorkspaceId>,
    /// Shared with the owning turn when the child runs in the same workspace.
    pub workspace_locks: Option<Arc<codegg_core::workspace_services::WorkspaceLockTable>>,
    /// Parent turn sandbox ceiling (`None` = older default
    /// `WorkspaceWrite`). The child effective profile is narrowed against
    /// this and can never broaden it.
    pub parent_sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    /// Explicitly requested child profile (`None` = inherit parent).
    /// A request for `FullHost` under a constrained parent fails closed.
    pub sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    /// Dispatching turn's approval mode; `None` preserves the Interactive default.
    pub parent_approval_mode: Option<codegg_core::approval::ApprovalMode>,
    /// The parent's process admission policy.
    ///
    /// A nested subagent **inherits the narrow profile**: it can never be
    /// handed a wider authority than the execution that delegated to it.
    /// The child builds its own scope over its own workspace root, but the
    /// authority it consults is the same one.
    pub process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
    /// The writer fence for this child's checkout.
    ///
    /// The daemon resolves it from the child's own durable run record, so a
    /// child placed on a shared checkout takes that checkout's writer permit
    /// while a child on an isolated checkout keeps the containment-only
    /// profile it always had. When it is absent the child falls back to
    /// containment over its workspace root.
    pub writer_fence: Option<crate::tool::writer_fence::SharedWriterFence>,
    /// The dispatching turn's transport-bound actor,
    /// carried so the child's own writes are attributed to it.
    ///
    /// A delegated child has no daemon-owned turn of its own, so it cannot
    /// resolve an actor from a turn-scope attribution. The dispatch site
    /// carries the dispatching turn's already-admitted attribution in
    /// instead. `None` means the dispatching turn bound no actor — an
    /// in-process run, or a turn that was never admitted through the
    /// daemon — and the child's write then stays unattributed, which the
    /// shared-checkout fence refuses on a daemon with a team policy.
    pub execution_audit: Option<codegg_core::audit_instrumentation::TrustedExecutionAuditContext>,
}

fn resolve_child_approval_mode(
    parent: codegg_core::approval::ApprovalMode,
    requested: Option<codegg_core::approval::ApprovalMode>,
) -> codegg_core::approval::ApprovalMode {
    let effective = requested.unwrap_or(parent);
    if codegg_core::approval::child_mode_allowed(parent, effective) {
        effective
    } else {
        parent
    }
}

fn resolve_subagent_wall_clock_timeout_secs(
    requested_secs: Option<u64>,
    configured_secs: Option<u64>,
) -> Result<Option<u64>, String> {
    let floor = crate::config::schema::MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS;
    for (label, value) in [
        ("per-spawn", requested_secs),
        ("configured", configured_secs),
    ] {
        if let Some(seconds) = value {
            if seconds < floor {
                return Err(format!(
                    "subagent {label} wall-clock timeout must be at least {floor} seconds"
                ));
            }
        }
    }
    Ok(requested_secs.or(configured_secs))
}

const SUBAGENT_TIMEOUT_CANCELLATION_GRACE: tokio::time::Duration =
    tokio::time::Duration::from_secs(5);

async fn run_subagent_execution<T, F>(
    timeout_secs: Option<u64>,
    cancellation: &tokio::sync::watch::Sender<bool>,
    execution: F,
) -> Result<T, Box<dyn std::error::Error + Send + Sync>>
where
    F: std::future::Future<Output = Result<T, Box<dyn std::error::Error + Send + Sync>>>,
{
    match timeout_secs {
        Some(seconds) => {
            run_with_subagent_wall_clock_timeout(
                tokio::time::Duration::from_secs(seconds),
                cancellation,
                execution,
            )
            .await
        }
        None => execution.await,
    }
}

async fn run_with_subagent_wall_clock_timeout<T, F>(
    timeout: tokio::time::Duration,
    cancellation: &tokio::sync::watch::Sender<bool>,
    execution: F,
) -> Result<T, Box<dyn std::error::Error + Send + Sync>>
where
    F: std::future::Future<Output = Result<T, Box<dyn std::error::Error + Send + Sync>>>,
{
    tokio::pin!(execution);
    match tokio::time::timeout(timeout, &mut execution).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(error),
        Err(_) => {
            // Ask the child loop to stop its current provider/tool work before
            // dropping its future. Tool execution receives the same watch
            // signal, so scheduler-backed work can observe cancellation too.
            let _ = cancellation.send(true);
            let _ = tokio::time::timeout(SUBAGENT_TIMEOUT_CANCELLATION_GRACE, &mut execution).await;
            Err(Box::new(codegg_core::error::AppError::Tool(
                codegg_core::error::ToolError::Timeout(
                    "subagent wall-clock timeout exceeded".into(),
                ),
            )))
        }
    }
}

#[cfg(test)]
mod subagent_wall_clock_tests {
    use super::*;

    #[test]
    fn explicit_timeout_is_optional_and_never_clamped_to_parent_budget() {
        assert_eq!(
            resolve_subagent_wall_clock_timeout_secs(None, None),
            Ok(None)
        );
        assert_eq!(
            resolve_subagent_wall_clock_timeout_secs(Some(1800), Some(3600)),
            Ok(Some(1800))
        );
        assert_eq!(
            resolve_subagent_wall_clock_timeout_secs(None, Some(3600)),
            Ok(Some(3600))
        );
        assert!(resolve_subagent_wall_clock_timeout_secs(Some(600), None)
            .expect_err("a short explicit timeout is refused")
            .contains("at least 1200"));
        assert!(resolve_subagent_wall_clock_timeout_secs(Some(0), None).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn no_wall_clock_completes_past_the_old_six_hundred_second_default() {
        let (cancel_tx, _cancel_rx) = tokio::sync::watch::channel(false);
        let started = tokio::time::Instant::now();
        let result = run_subagent_execution(None, &cancel_tx, async {
            tokio::time::sleep(tokio::time::Duration::from_secs(601)).await;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>("finished")
        })
        .await
        .expect("no wall-clock timeout is installed");
        assert_eq!(result, "finished");
        assert!(started.elapsed() >= tokio::time::Duration::from_secs(601));
    }

    #[tokio::test]
    async fn timeout_signals_cancellation_and_returns_a_typed_timeout() {
        let (cancel_tx, mut cancel_rx) = tokio::sync::watch::channel(false);
        let execution = async move {
            let _ = cancel_rx.changed().await;
            Err::<(), Box<dyn std::error::Error + Send + Sync>>(Box::new(std::io::Error::other(
                "child observed cancellation",
            )))
        };

        let error = run_with_subagent_wall_clock_timeout(
            tokio::time::Duration::from_millis(1),
            &cancel_tx,
            execution,
        )
        .await
        .expect_err("the child must remain a timeout failure after cancellation");

        assert!(error
            .to_string()
            .contains("subagent wall-clock timeout exceeded"));
        assert!(*cancel_tx.borrow(), "timeout must signal the child loop");
        assert_eq!(
            classify_delegated_failure(error.as_ref()),
            Some("deadline_exceeded")
        );
    }
}

#[cfg(test)]
mod child_approval_mode_tests {
    use super::resolve_child_approval_mode;
    use codegg_core::approval::ApprovalMode;

    #[test]
    fn child_inherits_parent_mode_and_never_broadens() {
        assert_eq!(
            resolve_child_approval_mode(ApprovalMode::Yolo, None),
            ApprovalMode::Yolo,
            "a delegated child of a YOLO parent inherits YOLO within its narrowed sandbox"
        );
        assert_eq!(
            resolve_child_approval_mode(ApprovalMode::Interactive, None),
            ApprovalMode::Interactive,
            "a legacy request with no captured parent mode stays Interactive"
        );
        assert_eq!(
            resolve_child_approval_mode(ApprovalMode::Automatic, None),
            ApprovalMode::Automatic
        );
        assert_eq!(
            resolve_child_approval_mode(ApprovalMode::Interactive, Some(ApprovalMode::Yolo)),
            ApprovalMode::Interactive,
            "a requested child mode broader than the parent is refused to the parent mode"
        );
        assert_eq!(
            resolve_child_approval_mode(ApprovalMode::Yolo, Some(ApprovalMode::Interactive)),
            ApprovalMode::Interactive,
            "a narrower requested child mode is allowed"
        );
    }
}

/// Stable, typed compatibility lineage for the pre-durable AgentRun path.
/// These identifiers are deliberately separate from display/session IDs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentLineageId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DelegationId(pub String);

#[derive(Debug, Clone)]
pub struct AgentLineageContext {
    pub root_id: AgentLineageId,
    pub parent_id: Option<AgentLineageId>,
    pub delegation_id: DelegationId,
    pub depth: usize,
    pub cancellation: CancellationToken,
}

impl AgentLineageContext {
    pub fn for_request(request: &SubAgentRequest, cancellation: CancellationToken) -> Self {
        let root = request
            .parent_id
            .clone()
            .unwrap_or_else(|| format!("task-root-{}", request.task_id));
        Self {
            root_id: AgentLineageId(root.clone()),
            parent_id: request.parent_id.clone().map(AgentLineageId),
            delegation_id: DelegationId(delegation_key(request)),
            depth: request.depth,
            cancellation,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SubAgentResult {
    pub task_id: u64,
    pub success: bool,
    pub result: String,
    pub report: Option<SubAgentReport>,
    pub validation: Vec<codegg_core::run_result::ValidationEvidence>,
    pub artifacts: Vec<codegg_core::run_result::AgentRunArtifact>,
    pub peer_fenced_response_aborted: bool,
    /// The classified failure class, when the run failed with a recognised
    /// one. It is what the continuability decision is made against.
    pub failure_class: Option<String>,
}

impl SubAgentResult {
    pub fn success(task_id: u64, result: String) -> Self {
        Self {
            task_id,
            success: true,
            result,
            report: None,
            validation: Vec::new(),
            artifacts: Vec::new(),
            peer_fenced_response_aborted: false,
            failure_class: None,
        }
    }

    pub fn success_with_report(task_id: u64, result: String, report: SubAgentReport) -> Self {
        Self {
            task_id,
            success: true,
            result,
            report: Some(report),
            validation: Vec::new(),
            artifacts: Vec::new(),
            peer_fenced_response_aborted: false,
            failure_class: None,
        }
    }

    pub fn failure(task_id: u64, error: String) -> Self {
        Self {
            task_id,
            success: false,
            result: error,
            report: None,
            validation: Vec::new(),
            artifacts: Vec::new(),
            peer_fenced_response_aborted: false,
            failure_class: None,
        }
    }

    /// A failure with the class its terminal error named.
    pub fn failure_with_class(task_id: u64, error: String, failure_class: Option<String>) -> Self {
        Self {
            task_id,
            success: false,
            result: error,
            report: None,
            validation: Vec::new(),
            artifacts: Vec::new(),
            peer_fenced_response_aborted: false,
            failure_class,
        }
    }
}

struct WorkerRequest {
    request: SubAgentRequest,
    response_tx: oneshot::Sender<SubAgentResult>,
    lease: Option<DescendantAdmissionLease>,
    lineage_token: CancellationToken,
    scheduler_cancel: CancellationToken,
    scheduled: bool,
}

#[derive(Default)]
struct AdmissionState {
    active: usize,
    accepted_tasks: HashSet<u64>,
    delegation_keys: HashMap<String, u64>,
    direct_child_counts: HashMap<String, usize>,
    total_child_tool_calls: usize,
}

struct AdmissionRegistry {
    state: Mutex<AdmissionState>,
    max_active: usize,
    max_direct_children: usize,
    max_total_child_tool_calls: usize,
}

struct DescendantAdmissionLease {
    registry: Arc<AdmissionRegistry>,
    active: bool,
}

impl Drop for DescendantAdmissionLease {
    fn drop(&mut self) {
        if self.active {
            let mut state = self
                .registry
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.active = state.active.saturating_sub(1);
            self.active = false;
        }
    }
}

impl AdmissionRegistry {
    fn admit(
        self: &Arc<Self>,
        request: &SubAgentRequest,
        tool_calls: usize,
    ) -> Result<DescendantAdmissionLease, String> {
        let key = delegation_key(request);
        let parent = request.parent_id.as_deref().unwrap_or("<root>").to_string();
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.active >= self.max_active {
            return Err("subagent active-descendant limit exceeded".into());
        }
        if let Some(existing) = state.delegation_keys.get(&key) {
            if *existing != request.task_id {
                return Err(format!(
                    "duplicate delegation identity already accepted as task {existing}"
                ));
            }
        }
        if state.accepted_tasks.contains(&request.task_id) {
            return Err(format!("duplicate task identity {}", request.task_id));
        }
        if self.max_direct_children != usize::MAX
            && state.direct_child_counts.get(&parent).copied().unwrap_or(0)
                >= self.max_direct_children
        {
            return Err("subagent direct-child limit exceeded".into());
        }
        if state.total_child_tool_calls.saturating_add(tool_calls) > self.max_total_child_tool_calls
        {
            return Err("subagent total child tool-call budget exceeded".into());
        }
        state.active += 1;
        state.accepted_tasks.insert(request.task_id);
        state.delegation_keys.insert(key, request.task_id);
        *state.direct_child_counts.entry(parent).or_default() += 1;
        state.total_child_tool_calls = state.total_child_tool_calls.saturating_add(tool_calls);
        Ok(DescendantAdmissionLease {
            registry: Arc::clone(self),
            active: true,
        })
    }

    fn active_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active
    }
}

pub struct SubAgentPool {
    max_concurrent: usize,
    max_depth: usize,
    task_store: Arc<TokioMutex<TaskStore>>,
    workers: Arc<TokioMutex<Vec<tokio::task::JoinHandle<()>>>>,
    request_tx: mpsc::Sender<WorkerRequest>,
    agents: Arc<Vec<Agent>>,
    provider_registry: Arc<ProviderRegistry>,
    config: Arc<Config>,
    session_store: Arc<SessionStore>,
    cancel_token: CancellationToken,
    active_handles: Arc<TokioMutex<Vec<tokio::task::JoinHandle<()>>>>,
    pool: Option<SqlitePool>,
    max_direct_children: usize,
    max_active_descendants: usize,
    max_total_child_tool_calls: usize,
    admission: Arc<AdmissionRegistry>,
    lineage_tokens: Arc<TokioMutex<HashMap<String, CancellationToken>>>,
    durable_submission: Arc<TokioMutex<Option<Arc<crate::scheduler::JobSubmissionService>>>>,
    durable_agent_runs: Arc<TokioMutex<Option<Arc<dyn codegg_core::agent_run::AgentRunStore>>>>,
    durable_run_control: Arc<TokioMutex<Option<Arc<crate::agent::run_control::RunControlService>>>>,
    durable_run_groups:
        Arc<TokioMutex<Option<Arc<codegg_core::agent_run_group::AgentRunGroupService>>>>,
    /// Active-scoped display names for delegated runs.
    ///
    /// Shared across every clone of the pool so a name is unique
    /// among *all* live subagents, not merely among those one worker
    /// happens to own. Held on the pool because the pool is the one
    /// thing both the spawn site and the completion paths can reach.
    name_registry: Arc<crate::agent::subagent_names::SubagentNameRegistry>,
    /// The post-commit publisher a delegated child uses to announce
    /// that its run's committed transcript advanced.
    ///
    /// It is installed **after** the pool is built, by the daemon that owns
    /// it: the publisher reaches the daemon's event log, which does not
    /// exist when the pool is constructed. A pool with no publisher
    /// installed records transcripts exactly as it did before, and the
    /// durable store stays the only truth.
    ///
    /// Holding it on the pool is what makes the injection explicit: the
    /// child obtains the publisher from the runtime it was dispatched
    /// through, not from a process-wide registry.
    transcript_publisher:
        Arc<Mutex<Option<Arc<dyn crate::agent::transcript_publisher::TranscriptAdvancePublisher>>>>,
}

impl SubAgentPool {
    pub async fn new(
        config: &Config,
        agents: Vec<Agent>,
        provider_registry: ProviderRegistry,
        session_store: Arc<SessionStore>,
        pool: Option<SqlitePool>,
    ) -> Self {
        let max_concurrent = config
            .subagent
            .as_ref()
            .and_then(|s| s.max_concurrent)
            .unwrap_or(5);
        let max_depth = config
            .subagent
            .as_ref()
            .and_then(|s| s.max_depth)
            .unwrap_or(3);
        let subagent_config = config.subagent.as_ref();
        let max_direct_children = subagent_config
            .and_then(|s| s.max_direct_children)
            .unwrap_or(usize::MAX);
        let max_active_descendants = subagent_config
            .and_then(|s| s.max_active_descendants)
            .unwrap_or(usize::MAX);
        let max_total_child_tool_calls = subagent_config
            .and_then(|s| s.max_total_child_tool_calls)
            .unwrap_or(usize::MAX);
        let (request_tx, request_rx) = mpsc::channel(max_concurrent * 2);
        let task_store = Arc::new(TokioMutex::new(TaskStore::new()));
        if let Some(ref p) = pool {
            task_store.lock().await.set_pool(p.clone());
        }
        let workers = Arc::new(TokioMutex::new(Vec::new()));
        let cancel_token = CancellationToken::new();
        let active_handles = Arc::new(TokioMutex::new(Vec::new()));

        let pool_inst = Self {
            max_concurrent,
            max_depth,
            task_store,
            workers,
            request_tx,
            agents: Arc::new(agents),
            provider_registry: Arc::new(provider_registry),
            config: Arc::new(config.clone()),
            session_store,
            cancel_token,
            active_handles,
            pool,
            max_direct_children,
            max_active_descendants,
            max_total_child_tool_calls,
            admission: Arc::new(AdmissionRegistry {
                state: Mutex::new(AdmissionState::default()),
                max_active: max_active_descendants,
                max_direct_children,
                max_total_child_tool_calls,
            }),
            lineage_tokens: Arc::new(TokioMutex::new(HashMap::new())),
            durable_submission: Arc::new(TokioMutex::new(None)),
            durable_agent_runs: Arc::new(TokioMutex::new(None)),
            durable_run_control: Arc::new(TokioMutex::new(None)),
            durable_run_groups: Arc::new(TokioMutex::new(None)),
            name_registry: Arc::new(crate::agent::subagent_names::SubagentNameRegistry::new()),
            transcript_publisher: Arc::new(Mutex::new(None)),
        };

        let pool_clone = pool_inst.clone();
        pool_clone.start_worker_loop(request_rx);

        pool_inst
    }

    pub async fn new_with_store(
        config: &Config,
        task_store: Arc<TokioMutex<TaskStore>>,
        agents: Vec<Agent>,
        provider_registry: ProviderRegistry,
        session_store: Arc<SessionStore>,
        pool: Option<SqlitePool>,
    ) -> Self {
        let max_concurrent = config
            .subagent
            .as_ref()
            .and_then(|s| s.max_concurrent)
            .unwrap_or(5);
        let max_depth = config
            .subagent
            .as_ref()
            .and_then(|s| s.max_depth)
            .unwrap_or(3);
        let subagent_config = config.subagent.as_ref();
        let max_direct_children = subagent_config
            .and_then(|s| s.max_direct_children)
            .unwrap_or(usize::MAX);
        let max_active_descendants = subagent_config
            .and_then(|s| s.max_active_descendants)
            .unwrap_or(usize::MAX);
        let max_total_child_tool_calls = subagent_config
            .and_then(|s| s.max_total_child_tool_calls)
            .unwrap_or(usize::MAX);
        let (request_tx, request_rx) = mpsc::channel(max_concurrent * 2);
        let workers = Arc::new(TokioMutex::new(Vec::new()));
        let cancel_token = CancellationToken::new();
        let active_handles = Arc::new(TokioMutex::new(Vec::new()));
        if let Some(ref p) = pool {
            task_store.lock().await.set_pool(p.clone());
        }

        let pool_inst = Self {
            max_concurrent,
            max_depth,
            task_store,
            workers,
            request_tx,
            agents: Arc::new(agents),
            provider_registry: Arc::new(provider_registry),
            config: Arc::new(config.clone()),
            session_store,
            cancel_token,
            active_handles,
            pool,
            max_direct_children,
            max_active_descendants,
            max_total_child_tool_calls,
            admission: Arc::new(AdmissionRegistry {
                state: Mutex::new(AdmissionState::default()),
                max_active: max_active_descendants,
                max_direct_children,
                max_total_child_tool_calls,
            }),
            lineage_tokens: Arc::new(TokioMutex::new(HashMap::new())),
            durable_submission: Arc::new(TokioMutex::new(None)),
            durable_agent_runs: Arc::new(TokioMutex::new(None)),
            durable_run_control: Arc::new(TokioMutex::new(None)),
            durable_run_groups: Arc::new(TokioMutex::new(None)),
            name_registry: Arc::new(crate::agent::subagent_names::SubagentNameRegistry::new()),
            transcript_publisher: Arc::new(Mutex::new(None)),
        };

        let pool_clone = pool_inst.clone();
        pool_clone.start_worker_loop(request_rx);

        pool_inst
    }

    fn start_worker_loop(&self, mut request_rx: mpsc::Receiver<WorkerRequest>) {
        let cancel_token = self.cancel_token.clone();
        let task_store = Arc::clone(&self.task_store);
        let max_concurrent = self.max_concurrent;
        let agents = Arc::clone(&self.agents);
        let provider_registry = Arc::clone(&self.provider_registry);
        let config = Arc::clone(&self.config);
        let session_store = Arc::clone(&self.session_store);
        let workers = Arc::clone(&self.workers);
        let active_handles = Arc::clone(&self.active_handles);
        let db_pool = self.pool.clone();
        let subagent_pool = Arc::new(self.clone());

        let handle = tokio::spawn(async move {
            let sem = Arc::new(Semaphore::new(max_concurrent));
            let mut cleanup_interval = tokio::time::interval(tokio::time::Duration::from_secs(30));
            cleanup_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    biased;
                    _ = cancel_token.cancelled() => {
                        tracing::info!("Worker loop received cancellation signal");
                        break;
                    }
                    _ = cleanup_interval.tick() => {
                        let mut handles = active_handles.lock().await;
                        handles.retain(|h| !h.is_finished());
                    }
                    Some(WorkerRequest { request, response_tx, lease, lineage_token, scheduler_cancel, scheduled }) = request_rx.recv() => {
                        if cancel_token.is_cancelled() {
                            drop(lease);
                            if response_tx
                                .send(SubAgentResult::failure(
                                    request.task_id,
                                    "pool shutting down".to_string(),
                                ))
                                .is_err()
                            {
                                tracing::debug!(task_id = request.task_id, "subagent result receiver closed");
                            }
                            continue;
                        }

                        let sem = Arc::clone(&sem);
                        let task_store = Arc::clone(&task_store);
                        let agents = Arc::clone(&agents);
                        let provider_registry = Arc::clone(&provider_registry);
                        let config = Arc::clone(&config);
                        let session_store = Arc::clone(&session_store);
                        let cancel_token = cancel_token.clone();
                        let db_pool = db_pool.clone();
                        let subagent_pool = Arc::clone(&subagent_pool);

                        let handle = tokio::spawn(async move {
                            let _lease = lease;

                            // Wait for semaphore permit, but also check for cancellation
                            let permit = if scheduled {
                                // Scheduler admission already owns the machine
                                // capacity for this execution. Waiting on the
                                // pool semaphore here would create a second
                                // daemon capacity queue.
                                None
                            } else { Some(tokio::select! {
                                biased;
                                _ = cancel_token.cancelled() => {
                                    if response_tx
                                        .send(SubAgentResult::failure(
                                            request.task_id,
                                            "pool shutting down".to_string(),
                                        ))
                                        .is_err()
                                    {
                                        tracing::debug!(task_id = request.task_id, "subagent result receiver closed");
                                    }
                                    return;
                                }
                                _ = lineage_token.cancelled() => {
                                    if response_tx
                                        .send(SubAgentResult::failure(
                                            request.task_id,
                                            "Task cancelled".to_string(),
                                        ))
                                        .is_err()
                                    {
                                        tracing::debug!(task_id = request.task_id, "subagent result receiver closed");
                                    }
                                    return;
                                }
                                result = sem.acquire() => {
                                    match result {
                                        Ok(p) => p,
                                        Err(e) => {
                                            tracing::error!("Failed to acquire semaphore: {}", e);
                                            if response_tx
                                                .send(SubAgentResult::failure(
                                                    request.task_id,
                                                    format!("Worker semaphore error: {}", e),
                                                ))
                                                .is_err()
                                            {
                                                tracing::debug!(task_id = request.task_id, "subagent result receiver closed");
                                            }
                                            return;
                                        }
                                    }
                                }
                            }) };

                            let task_id = request.task_id;
                            let result = run_subagent_task_with_cancel(
                                request,
                                task_store,
                                agents,
                                provider_registry,
                                config,
                                session_store,
                                cancel_token,
                                lineage_token,
                                scheduler_cancel,
                                db_pool,
                                subagent_pool,
                                scheduled,
                            ).await;

                            if response_tx.send(result).is_err() {
                                tracing::debug!(task_id, "subagent result receiver closed");
                            }
                            drop(permit);
                        });

                        // Push handle immediately after spawn to avoid race with shutdown
                        active_handles.lock().await.push(handle);
                    }
                    else => break,
                }
            }
        });

        let workers = workers.clone();
        tokio::spawn(async move {
            workers.lock().await.push(handle);
        });
    }

    pub fn spawnable_agent_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .agents
            .iter()
            .filter(|agent| agent.resolved_axes().1)
            .map(|agent| agent.name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn spawner(&self) -> SubAgentSpawner {
        SubAgentSpawner { pool: self.clone() }
    }

    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    pub fn active_count(&self) -> usize {
        self.admission.active_count()
    }

    /// Resolve the isolation policy from effective capability inputs before
    /// the child loop is constructed. Unknown/custom agents are conservative:
    /// an undeclared mutating tool is still potentially mutating and therefore
    /// requires a managed worktree.
    ///
    /// Every tool in this list must be one an agent can actually mutate
    /// through. A read-only agent has to deny *all* of them or it is
    /// classified as mutating: `git` was the gap that made `explore`, `plan`,
    /// and `research` demand isolation even though they deny every other
    /// mutating tool, and `lsp_preview_apply` mutates the buffer but was not
    /// listed at all. Keep this list and the `[agent.permissions]` blocks in
    /// `assets/agents/` in agreement.
    pub fn requires_isolation(&self, agent_name: &str, denied_tools: &[String]) -> bool {
        let Some(agent) = self.agents.iter().find(|agent| agent.name == agent_name) else {
            return true;
        };
        [
            "write",
            "edit",
            "apply_patch",
            "replace",
            "terminal",
            "bash",
            "git",
            "commit",
            "lsp_preview_apply",
        ]
        .into_iter()
        .any(|tool| {
            // `git_read_only` is inspection, not mutation: an agent that may
            // only run read-only git commands has not been granted the ability
            // to change the repository, so it must not be pushed back into
            // isolation for merely reading one. Without this the declaration
            // would reintroduce the very bug that made `explore` demand a
            // worktree — the same failure mode `git = "deny"` was added to fix.
            if tool == "git" && agent.git_read_only {
                return false;
            }
            // A `verify` agent's `bash` is bounded by the read-only command
            // classifier and it holds no writer, so it cannot change the checkout --
            // the same reasoning as the `git_read_only` exemption above, one level up.
            // `terminal` stays in scope: no classifier bounds it.
            if tool == "bash" && agent.capability == crate::agent::AgentCapability::Verify {
                return false;
            }
            !denied_tools.iter().any(|denied| denied == tool)
                && !agent
                    .permissions
                    .get(tool)
                    .is_some_and(|level| level.eq_ignore_ascii_case("deny"))
        })
    }

    pub fn task_store(&self) -> Arc<TokioMutex<TaskStore>> {
        self.task_store.clone()
    }

    /// Install the daemon-owned delegation boundary after scheduler
    /// construction. Standalone pools leave this unset and retain their
    /// explicit compatibility behavior.
    pub fn configure_durable_delegation(
        &self,
        submission: Arc<crate::scheduler::JobSubmissionService>,
        agent_runs: Arc<dyn codegg_core::agent_run::AgentRunStore>,
        run_control: Arc<crate::agent::run_control::RunControlService>,
        run_groups: Arc<codegg_core::agent_run_group::AgentRunGroupService>,
    ) {
        if let Ok(mut slot) = self.durable_submission.try_lock() {
            *slot = Some(submission);
        }
        if let Ok(mut slot) = self.durable_agent_runs.try_lock() {
            *slot = Some(agent_runs);
        }
        if let Ok(mut slot) = self.durable_run_control.try_lock() {
            *slot = Some(run_control);
        }
        if let Ok(mut slot) = self.durable_run_groups.try_lock() {
            *slot = Some(run_groups);
        }
    }

    /// Install the post-commit publisher a delegated child uses to announce
    /// that its run's committed transcript advanced.
    ///
    /// The daemon that owns this pool installs it once the daemon's event
    /// log exists. A pool with no publisher installed records transcripts
    /// exactly as it does with no publisher installed.
    pub fn set_transcript_publisher(
        &self,
        publisher: Arc<dyn crate::agent::transcript_publisher::TranscriptAdvancePublisher>,
    ) {
        let mut slot = self
            .transcript_publisher
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(publisher);
    }

    /// The installed post-commit publisher, when the pool has one.
    pub fn transcript_publisher(
        &self,
    ) -> Option<Arc<dyn crate::agent::transcript_publisher::TranscriptAdvancePublisher>> {
        self.transcript_publisher
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Cancel one root lineage without affecting unrelated roots.
    pub async fn cancel_lineage(&self, root_id: &str) -> bool {
        self.lineage_tokens
            .lock()
            .await
            .get(root_id)
            .map(|token| token.cancel())
            .is_some()
    }

    pub async fn shutdown(&self) {
        tracing::info!("SubAgentPool initiating shutdown");
        self.cancel_token.cancel();

        // Wait briefly for cooperative cancellation to finish
        let mut attempts = 0;
        while self.admission.active_count() > 0 && attempts < 10 {
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
            attempts += 1;
        }

        // Abort only as a fallback if tasks haven't completed
        let mut active_handles = self.active_handles.lock().await;
        let remaining_count = active_handles.len();
        if remaining_count > 0 {
            tracing::warn!(
                "Aborting {} remaining active handles after waiting",
                remaining_count
            );
            for handle in active_handles.drain(..) {
                handle.abort();
            }
        }
        drop(active_handles);

        // Wait for worker loop to finish
        let workers = std::mem::take(&mut *self.workers.lock().await);
        for handle in workers {
            if let Err(error) = handle.await {
                tracing::warn!(error = %error, "subagent worker loop exited unexpectedly");
            }
        }

        // Wait for aborted tasks to complete (active_count to reach 0)
        let mut attempts = 0;
        while self.admission.active_count() > 0 && attempts < 10 {
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
            attempts += 1;
        }

        let final_count = self.admission.active_count();
        tracing::info!(
            "SubAgentPool shutdown complete, final active count: {}",
            final_count
        );
    }
}

impl Clone for SubAgentPool {
    fn clone(&self) -> Self {
        Self {
            max_concurrent: self.max_concurrent,
            max_depth: self.max_depth,
            task_store: Arc::clone(&self.task_store),
            workers: Arc::clone(&self.workers),
            request_tx: self.request_tx.clone(),
            agents: Arc::clone(&self.agents),
            provider_registry: Arc::clone(&self.provider_registry),
            config: Arc::clone(&self.config),
            session_store: Arc::clone(&self.session_store),
            cancel_token: self.cancel_token.clone(),
            active_handles: Arc::clone(&self.active_handles),
            pool: self.pool.clone(),
            max_direct_children: self.max_direct_children,
            max_active_descendants: self.max_active_descendants,
            max_total_child_tool_calls: self.max_total_child_tool_calls,
            admission: Arc::clone(&self.admission),
            lineage_tokens: Arc::clone(&self.lineage_tokens),
            durable_submission: Arc::clone(&self.durable_submission),
            durable_agent_runs: Arc::clone(&self.durable_agent_runs),
            durable_run_control: Arc::clone(&self.durable_run_control),
            durable_run_groups: Arc::clone(&self.durable_run_groups),
            // Shared, not re-created: a fresh registry per clone would let
            // two workers hand out the same name simultaneously.
            name_registry: Arc::clone(&self.name_registry),
            transcript_publisher: Arc::clone(&self.transcript_publisher),
        }
    }
}

#[derive(Clone)]
pub struct SubAgentSpawner {
    pool: SubAgentPool,
}

impl SubAgentSpawner {
    async fn handle_response(
        task_id: u64,
        result: Result<SubAgentResult, tokio::sync::oneshot::error::RecvError>,
        task_store: Arc<TokioMutex<TaskStore>>,
    ) {
        match result {
            Ok(result) => {
                let display_result = if let Some(ref report) = result.report {
                    report.to_compact_text()
                } else {
                    result.result.clone()
                };
                if result.success {
                    task_store
                        .lock()
                        .await
                        .set_result(task_id, display_result)
                        .await;
                } else if result.result == "Task cancelled" {
                    // Cancelled during shutdown - set Interrupted status
                    task_store
                        .lock()
                        .await
                        .set_interrupted(task_id, result.result.clone())
                        .await;
                } else if result.result == "pool shutting down" {
                    // Pool shutting down before task started
                    task_store
                        .lock()
                        .await
                        .set_interrupted(task_id, result.result.clone())
                        .await;
                } else {
                    task_store
                        .lock()
                        .await
                        .set_failed(task_id, result.result.clone())
                        .await;
                }
            }
            Err(e) => {
                task_store
                    .lock()
                    .await
                    .set_interrupted(
                        task_id,
                        format!("Task cancelled (worker interrupted: {})", e),
                    )
                    .await;
            }
        }
    }

    async fn enqueue_request(
        &self,
        request: SubAgentRequest,
    ) -> Result<oneshot::Receiver<SubAgentResult>, String> {
        self.enqueue_request_with_mode(request, CancellationToken::new(), false)
            .await
    }

    async fn enqueue_request_with_mode(
        &self,
        mut request: SubAgentRequest,
        scheduler_cancel: CancellationToken,
        scheduled: bool,
    ) -> Result<oneshot::Receiver<SubAgentResult>, String> {
        if request.child_instance_id.is_empty() {
            request.child_instance_id = uuid::Uuid::new_v4().to_string();
        }
        if self.pool.config.subagent.as_ref().and_then(|s| s.enabled) == Some(false) {
            return Err("subagent delegation is disabled".to_string());
        }
        if request.depth >= self.pool.max_depth {
            return Err(format!(
                "subagent max depth {} exceeded (request depth: {})",
                self.pool.max_depth, request.depth
            ));
        }

        let cfg = self.pool.config.subagent.as_ref();
        if let Some(allowed) = cfg.and_then(|s| s.allowed_agents.as_ref()) {
            if !allowed.is_empty() && !allowed.iter().any(|name| name == &request.agent) {
                return Err(format!(
                    "subagent target '{}' is not allowed",
                    request.agent
                ));
            }
        }
        if cfg
            .and_then(|s| s.denied_agents.as_ref())
            .is_some_and(|denied| denied.iter().any(|name| name == &request.agent))
        {
            return Err(format!("subagent target '{}' is denied", request.agent));
        }

        request.max_wall_clock_secs = resolve_subagent_wall_clock_timeout_secs(
            request.max_wall_clock_secs,
            cfg.and_then(|settings| settings.wall_clock_timeout_secs),
        )?;
        let reserved_tool_calls = cfg
            .and_then(|settings| settings.max_total_child_tool_calls)
            .map(|budget| request.max_tool_calls.unwrap_or(budget))
            .unwrap_or(0);
        let lease = self.pool.admission.admit(&request, reserved_tool_calls)?;
        let root = request
            .parent_id
            .clone()
            .unwrap_or_else(|| format!("task-root-{}", request.task_id));
        let lineage_token = {
            let mut tokens = self.pool.lineage_tokens.lock().await;
            tokens
                .entry(root)
                .or_insert_with(CancellationToken::new)
                .clone()
        };

        let (response_tx, response_rx) = oneshot::channel();
        let worker_request = WorkerRequest {
            request,
            response_tx,
            lease: Some(lease),
            lineage_token,
            scheduler_cancel,
            scheduled,
        };

        if let Err(error) = self.pool.request_tx.send(worker_request).await {
            return Err(format!("failed to queue request: {}", error));
        }

        Ok(response_rx)
    }

    pub async fn send(&self, request: SubAgentRequest) -> Result<(), String> {
        let task_id = request.task_id;
        let response_rx = self.enqueue_request(request).await?;
        let task_store = Arc::clone(&self.pool.task_store);

        tokio::spawn(async move {
            Self::handle_response(task_id, response_rx.await, task_store).await;
        });

        Ok(())
    }

    pub async fn send_async(&self, request: SubAgentRequest) -> Result<(), String> {
        self.send(request).await
    }

    pub async fn send_async_with_notice(
        &self,
        request: SubAgentRequest,
        notifications: Arc<crate::scheduler::job_notifications::JobNotificationService>,
        notice_job_id: codegg_core::jobs::JobId,
        session_id: String,
        turn_id: Option<String>,
    ) -> Result<(), String> {
        let task_id = request.task_id;
        let response_rx = self.enqueue_request(request).await?;
        let task_store = Arc::clone(&self.pool.task_store);

        tokio::spawn(async move {
            let response = response_rx.await;
            let (status, summary) = match &response {
                Ok(result) if result.success => {
                    let summary = if let Some(ref report) = result.report {
                        report.to_compact_text()
                    } else {
                        result.result.clone()
                    };
                    ("completed", summary)
                }
                Ok(result)
                    if result.result == "Task cancelled"
                        || result.result == "pool shutting down" =>
                {
                    ("cancelled", result.result.clone())
                }
                Ok(result) => {
                    let timed_out = result.failure_class.as_deref() == Some("deadline_exceeded")
                        || result.result.contains("wall-clock timeout");
                    (
                        if timed_out { "timed_out" } else { "failed" },
                        result.result.clone(),
                    )
                }
                Err(error) => (
                    "cancelled",
                    format!("Task cancelled (worker interrupted: {error})"),
                ),
            };
            Self::handle_response(task_id, response, task_store).await;
            if let Err(error) = notifications
                .record_terminal_for_watch(
                    notice_job_id.as_str(),
                    crate::scheduler::job_notifications::DELEGATED_JOB_KIND,
                    &session_id,
                    turn_id.as_deref(),
                    status,
                    &summary,
                    None,
                )
                .await
            {
                tracing::warn!(task_id, %error, "legacy subagent terminal notice was not recorded");
            }
        });

        Ok(())
    }

    /// Enqueue a request and wait for the worker result. Scheduler-owned
    /// callers use this form so their durable attempt and admission permit
    /// remain active until the subagent actually finishes.
    pub async fn send_and_wait(&self, request: SubAgentRequest) -> Result<SubAgentResult, String> {
        self.send_and_wait_with_mode(request, CancellationToken::new(), false)
            .await
    }

    /// Scheduler-owned execution path. Semantic descendant limits remain
    /// enforced by the pool, while machine-capacity admission is owned by
    /// the scheduler and therefore does not acquire the pool semaphore.
    pub async fn send_and_wait_scheduled(
        &self,
        request: SubAgentRequest,
        scheduler_cancel: CancellationToken,
    ) -> Result<SubAgentResult, String> {
        self.send_and_wait_with_mode(request, scheduler_cancel, true)
            .await
    }

    /// Enqueue an ordinary pool child and cancel its worker when the owning
    /// specialized coordinator is cancelled. These evidence children remain
    /// subject to the pool semaphore and descendant limits.
    pub async fn send_and_wait_cancellable(
        &self,
        request: SubAgentRequest,
        cancellation: CancellationToken,
    ) -> Result<SubAgentResult, String> {
        let task_id = request.task_id;
        let response_rx = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err("Task cancelled".into()),
            response = self.enqueue_request_with_mode(request, cancellation.clone(), false) => response?,
        };
        let mut response_rx = response_rx;
        let response = tokio::select! {
            biased;
            response = &mut response_rx => response,
            _ = cancellation.cancelled() => {
                match tokio::time::timeout(
                    SUBAGENT_TIMEOUT_CANCELLATION_GRACE,
                    &mut response_rx,
                )
                .await
                {
                    Ok(response) => response,
                    Err(_) => return Err("cancelled while waiting for subagent".into()),
                }
            }
        };
        let result = response.map_err(|error| format!("worker response error: {error}"))?;
        Self::handle_response(
            task_id,
            Ok(result.clone()),
            Arc::clone(&self.pool.task_store),
        )
        .await;
        Ok(result)
    }

    async fn send_and_wait_with_mode(
        &self,
        request: SubAgentRequest,
        scheduler_cancel: CancellationToken,
        scheduled: bool,
    ) -> Result<SubAgentResult, String> {
        let task_id = request.task_id;
        let response = self
            .enqueue_request_with_mode(request, scheduler_cancel, scheduled)
            .await?
            .await;
        let result = response.map_err(|e| format!("worker response error: {e}"))?;
        Self::handle_response(
            task_id,
            Ok(result.clone()),
            Arc::clone(&self.pool.task_store),
        )
        .await;
        Ok(result)
    }
}

/// The delegated transcript store for one run. The transcript is keyed by the
/// durable `AgentRunId`, so the legacy, non-durable delegated path has none.
fn delegated_transcript_store(
    pool: Option<&SqlitePool>,
    run_id: Option<&codegg_core::identity::AgentRunId>,
) -> Option<Arc<dyn AgentRunTranscriptStore>> {
    match (pool, run_id) {
        (Some(pool), Some(_)) => Some(Arc::new(SqliteAgentRunTranscriptStore::new(pool.clone()))),
        _ => None,
    }
}

/// Append one row to the delegated transcript. A write failure never fails
/// the delegated work: the run still completes and records its result.
async fn capture_transcript(
    store: Option<&Arc<dyn AgentRunTranscriptStore>>,
    run_id: Option<&codegg_core::identity::AgentRunId>,
    role: TranscriptRole,
    kind: TranscriptKind,
    body: &str,
) {
    let (Some(store), Some(run_id)) = (store, run_id) else {
        return;
    };
    if let Err(error) = store.append(run_id, role, kind, body).await {
        tracing::warn!(
            target: "codegg::agent::worker",
            error = %error,
            run_id = %run_id,
            kind = kind.as_str(),
            "delegated transcript write failed; the delegated run is unaffected"
        );
    }
}

/// The attempt store a durable delegated run's provenance is read from.
fn delegated_attempt_store(
    pool: Option<&SqlitePool>,
) -> Option<Arc<dyn codegg_core::agent_run_attempt::AgentRunAttemptStore>> {
    pool.map(|pool| {
        Arc::new(codegg_core::agent_run_attempt::SqliteAgentRunAttemptStore::new(pool.clone()))
            as Arc<dyn codegg_core::agent_run_attempt::AgentRunAttemptStore>
    })
}

/// The provenance of a delegated run's attempt, read from the run's attempt
/// record.
///
/// A durable delegated run reaches a provider entry only as the run's original
/// attempt or as a claimed continuation. The attempt record is where that is
/// decided, so a run with no attempt record has no authorized attempt.
async fn delegated_attempt_provenance(
    store: Option<&Arc<dyn codegg_core::agent_run_attempt::AgentRunAttemptStore>>,
    run_id: Option<&codegg_core::identity::AgentRunId>,
) -> Result<Option<DelegatedAttemptProvenance>, String> {
    let (Some(store), Some(run_id)) = (store, run_id) else {
        return Ok(None);
    };
    let rows = store.attempts(run_id).await.map_err(|error| {
        format!("the delegated run's attempt record could not be read: {error}")
    })?;
    let latest = rows
        .iter()
        .rev()
        .find(|row| row.event == codegg_core::agent_run_attempt::AgentRunAttemptEvent::Attempt)
        .ok_or_else(|| {
            "the delegated run has no attempt record, so it may not reach a provider entry"
                .to_string()
        })?;
    Ok(Some(match latest.attempt_kind {
        codegg_core::agent_run_attempt::AgentRunAttemptKind::Original => {
            DelegatedAttemptProvenance::Original
        }
        codegg_core::agent_run_attempt::AgentRunAttemptKind::Continuation => {
            DelegatedAttemptProvenance::Continuation
        }
    }))
}

/// Read back the recorded transcript and re-verify its redaction.
///
/// The seeded context of a continuation is **exactly** what the store holds:
/// the rows are read back from the store, never reconstructed from a live
/// in-memory channel, and every row is re-verified with the repository's own
/// recogniser before it may be seeded. A row that fails re-verification is
/// refused rather than seeded.
async fn seed_delegated_context(
    store: Option<&Arc<dyn AgentRunTranscriptStore>>,
    run_id: Option<&codegg_core::identity::AgentRunId>,
    provenance: Option<DelegatedAttemptProvenance>,
) -> Result<Option<String>, String> {
    let (Some(store), Some(run_id)) = (store, run_id) else {
        return Ok(None);
    };
    let read = store
        .read(
            run_id,
            0,
            codegg_core::agent_run_transcript::MAX_TRANSCRIPT_READ_LIMIT,
        )
        .await
        .map_err(|error| format!("the delegated transcript could not be read back: {error}"))?;
    let page = match read {
        codegg_core::agent_run_transcript::AgentRunTranscriptRead::Absent => {
            // A run with no recorded transcript has nothing to seed. A
            // continuation must never start from nothing and present itself
            // as a continuation.
            if provenance == Some(DelegatedAttemptProvenance::Continuation) {
                return Err(
                    "the delegated run has no recorded transcript, so the continuation is refused"
                        .to_string(),
                );
            }
            return Ok(None);
        }
        codegg_core::agent_run_transcript::AgentRunTranscriptRead::Present(page) => page,
    };
    for entry in &page.entries {
        codegg_core::agent_run_attempt::reverify_transcript_row(entry.kind, &entry.redacted_body)
            .map_err(|error| {
            format!(
                "a stored transcript row failed redaction re-verification ({error:?}) and is \
                     refused rather than seeded"
            )
        })?;
    }
    Ok(Some(codegg_core::agent_run_attempt::build_seeded_context(
        &page,
    )))
}

/// The failure class a delegated child's terminal error names.
///
/// The classification uses the repository's own provider taxonomy, so a
/// provider authentication failure and a provider rate limit are told apart
/// without a second recogniser. `None` means the failure has no recognised
/// class, which the continuability decision treats as not continuable.
pub fn classify_delegated_failure(
    error: &(dyn std::error::Error + 'static),
) -> Option<&'static str> {
    use codegg_core::error::{AppError, ToolError};
    // The wall-clock timeout is a plain string error from the worker's own
    // `tokio::time::timeout`, not an `AppError`, so it never reaches the
    // taxonomy below. Name it here so the durable record carries
    // `deadline_exceeded` instead of falling back to `"executor"`.
    if error.to_string().contains("wall-clock timeout") {
        return Some("deadline_exceeded");
    }
    match error.downcast_ref::<AppError>()? {
        AppError::Provider(provider) => Some(match provider.error_class() {
            "auth" => "provider_authentication",
            "rate_limit" => "provider_rate_limit",
            "timeout" | "server" | "stream_interrupted" | "connect" | "tls" | "io" | "hyper"
            | "pool" | "transport" | "proxy_connect" => "provider_transient",
            _ => return None,
        }),
        AppError::Cancelled => Some("cancelled"),
        AppError::Permission(_) => Some("tool_permission_denied"),
        AppError::Tool(ToolError::Permission(_)) => Some("tool_permission_denied"),
        AppError::Tool(ToolError::Timeout(_)) => Some("deadline_exceeded"),
        _ => None,
    }
}

/// The terminal text of a delegated run's provider events.
///
/// The boundary is the last tool interaction: everything after the final
/// `ToolCall`/`ToolResult` is the terminal turn. Text before that boundary
/// is pre-tool narration the transcript already records as its own context,
/// so carrying it into the recorded result would append the stream onto the
/// terminal message instead of replacing it. A run with no tool interaction
/// has no boundary and keeps the whole stream.
fn terminal_text(events: &[crate::provider::ChatEvent]) -> String {
    let mut boundary: Option<usize> = None;
    for (index, event) in events.iter().enumerate() {
        if matches!(
            event,
            crate::provider::ChatEvent::ToolCall(_) | crate::provider::ChatEvent::ToolResult { .. }
        ) {
            boundary = Some(index);
        }
    }
    let start = boundary.map(|index| index + 1).unwrap_or(0);
    let mut output = String::new();
    for event in &events[start..] {
        if let crate::provider::ChatEvent::TextDelta(text) = event {
            output.push_str(text);
        }
    }
    output
}

#[expect(clippy::too_many_arguments)]
async fn run_subagent_task_with_cancel(
    request: SubAgentRequest,
    task_store: Arc<TokioMutex<TaskStore>>,
    agents: Arc<Vec<Agent>>,
    provider_registry: Arc<ProviderRegistry>,
    config: Arc<Config>,
    session_store: Arc<SessionStore>,
    cancel_token: CancellationToken,
    lineage_token: CancellationToken,
    scheduler_cancel: CancellationToken,
    pool: Option<SqlitePool>,
    subagent_pool: Arc<SubAgentPool>,
    scheduled: bool,
) -> SubAgentResult {
    let task_id = request.task_id;
    let child_instance_id = request.child_instance_id.clone();
    let session_id = request.parent_id.clone().unwrap_or_default();

    // Draw the display name exactly once, here at spawn, and carry it in the
    // event. The lease is bound to this function's stack frame, so *every*
    // exit path below — success, each early failure return, cancellation, and
    // a panic — releases the name back to the pool through `Drop`. No call
    // site has to remember, which is what keeps the pool from slowly draining.
    let name_lease = crate::agent::subagent_names::SubagentNameLease::acquire(
        Arc::clone(&subagent_pool.name_registry),
        task_id,
    );

    // The descriptor is read off the lease rather than through a second,
    // caller-keyed lookup: it is by construction the entry behind the name
    // this subagent was actually given. A fallback name yields `None`, which
    // is carried honestly instead of substituting some other entry's profile.
    let descriptor = name_lease.entry();

    GlobalEventBus::publish(AppEvent::SubagentStarted {
        session_id: session_id.clone(),
        child_instance_id: child_instance_id.clone(),
        originating_turn_id: request.originating_turn_id.clone(),
        task_id,
        agent: request.agent.clone(),
        description: request.description.clone(),
        display_name: Some(name_lease.name_owned()),
        // Carried in the event for the same reason as the name: the projection
        // must be a pure function of its input, so it copies these verbatim
        // rather than re-deriving them from a name it cannot resolve.
        profile: descriptor.map(|entry| entry.profile.to_string()),
        usefulness: descriptor.map(|entry| entry.usefulness.to_string()),
        // The durable run id travels with the event. The TUI cannot recover it
        // by joining `task_id`: this node's `task_id` is a daemon-local `u64`
        // while `AgentRunSummary::task_id` is a UUID string, so that join can
        // never match.
        run_id: request.run_id.as_ref().map(|id| id.to_string()),
    });

    task_store
        .lock()
        .await
        .update_status(task_id, crate::tool::task::TaskStatus::Running)
        .await;

    GlobalEventBus::publish(AppEvent::SubagentProgress {
        session_id: session_id.clone(),
        child_instance_id: child_instance_id.clone(),
        task_id,
        agent: request.agent.clone(),
        message: "Task execution started".to_string(),
    });

    // The notes below land on the run's own transcript, not on a session.
    let transcript_store = delegated_transcript_store(pool.as_ref(), request.run_id.as_ref());
    let transcript_run_id = request.run_id.clone();
    let specialized_cancellation = CancellationToken::new();

    let result = tokio::select! {
        biased;
        _ = scheduler_cancel.cancelled() => {
            specialized_cancellation.cancel();
            GlobalEventBus::publish(AppEvent::SubagentFailed {
                session_id: session_id.clone(), task_id, agent: request.agent.clone(),
                child_instance_id: child_instance_id.clone(),
                error: "Task cancelled by scheduler".to_string(),
            });
            capture_transcript(
                transcript_store.as_ref(),
                transcript_run_id.as_ref(),
                TranscriptRole::Orchestrator,
                TranscriptKind::TerminalNote,
                "delegated run cancelled by the scheduler",
            ).await;
            SubAgentResult::failure(task_id, "Task cancelled".to_string())
        }
        _ = cancel_token.cancelled() => {
            specialized_cancellation.cancel();
            let msg = "Task cancelled during shutdown".to_string();
            GlobalEventBus::publish(AppEvent::SubagentFailed {
                session_id: session_id.clone(),
                child_instance_id: child_instance_id.clone(),
                task_id,
                agent: request.agent.clone(),
                error: msg.clone(),
            });
            capture_transcript(
                transcript_store.as_ref(),
                transcript_run_id.as_ref(),
                TranscriptRole::Orchestrator,
                TranscriptKind::TerminalNote,
                "delegated run cancelled during shutdown",
            ).await;
            // Don't update task store here - let handle_response do it
            SubAgentResult::failure(task_id, "Task cancelled".to_string())
        }
        _ = lineage_token.cancelled() => {
            specialized_cancellation.cancel();
            GlobalEventBus::publish(AppEvent::SubagentFailed {
                session_id: session_id.clone(), task_id, agent: request.agent.clone(),
                child_instance_id: child_instance_id.clone(),
                error: "Task cancelled by root lineage".to_string(),
            });
            capture_transcript(
                transcript_store.as_ref(),
                transcript_run_id.as_ref(),
                TranscriptRole::Orchestrator,
                TranscriptKind::TerminalNote,
                "delegated run cancelled by the root lineage",
            ).await;
            SubAgentResult::failure(task_id, "Task cancelled".to_string())
        }
        result = async {
            let (child_cancel_tx, child_cancel_rx) = tokio::sync::watch::channel(false);
            // The delegated task's future is boxed, and that is a stack
            // decision rather than a style one. This async fn is the whole
            // agent loop, so in an **unoptimized** build its generator's poll
            // frame is roughly 158 KB — rustc keeps a yielded local in a stack
            // slot and copies it into the generator state. The worker's stack
            // is 2 MiB (libtest's thread, and tokio's worker and blocking
            // threads alike), and the delegated chain from the worker loop down
            // to the transcript redaction is long enough that the unboxed
            // frame tipped it over: the delegated transcript test aborted with
            // a stack overflow.
            //
            // Boxing moves the state to the heap and leaves the poll frame
            // small, so the chain fits on a stock 2 MiB thread. The task's
            // behaviour is unchanged — a boxed future is polled identically.
            let execution = Box::pin(execute_agent_task(
                &request,
                &session_id,
                agents,
                provider_registry,
                Arc::clone(&config),
                session_store,
                pool,
                subagent_pool,
                child_cancel_tx.clone(),
                child_cancel_rx,
                scheduled,
                specialized_cancellation.clone(),
            ));
            run_subagent_execution(request.max_wall_clock_secs, &child_cancel_tx, execution).await
        } => {
            match result {
                Ok((output, report, validation, artifacts, peer_fenced_response_aborted)) => {
                    GlobalEventBus::publish(AppEvent::SubagentCompleted {
                        session_id: session_id.clone(),
                        child_instance_id: child_instance_id.clone(),
                        task_id,
                        agent: request.agent.clone(),
                        result_summary: output.chars().take(200).collect(),
                    });
                    // Don't update task store here - let handle_response do it
                    let mut result = if let Some(report) = report {
                        SubAgentResult::success_with_report(task_id, output, report)
                    } else {
                        SubAgentResult::success(task_id, output)
                    };
                    result.validation = validation;
                    result.artifacts = artifacts;
                    result.peer_fenced_response_aborted = peer_fenced_response_aborted;
                    result
                }
                Err(ref e) => {
                    let error_msg = format!("Subagent task failed: {}", e);
                    let agent_name = request.agent.clone();
                    let error_for_bus = error_msg.clone();
                    let session_id_for_bus = session_id.clone();
                    let _ = e;
                    GlobalEventBus::publish(AppEvent::SubagentFailed {
                        session_id: session_id_for_bus,
                        child_instance_id: child_instance_id.clone(),
                        task_id,
                        agent: agent_name,
                        error: error_for_bus,
                    });
                    // Don't update task store here - let handle_response do it
                    let failure_class =
                        classify_delegated_failure(e.as_ref()).map(str::to_string);
                    // The failure is the last note in the transcript, and it
                    // names the class the continuability decision reads. A
                    // note whose failure has no recognised class says so,
                    // rather than implying a class it does not have.
                    let terminal_note = match failure_class.as_deref() {
                        Some(class) => format!("{error_msg} [class={class}]"),
                        None => format!("{error_msg} [class=unclassified]"),
                    };
                    capture_transcript(
                        transcript_store.as_ref(),
                        transcript_run_id.as_ref(),
                        TranscriptRole::Orchestrator,
                        TranscriptKind::TerminalNote,
                        &terminal_note,
                    ).await;
                    SubAgentResult::failure_with_class(task_id, error_msg, failure_class)
                }
            }
        }
    };

    result
}

#[allow(clippy::too_many_arguments)]
async fn execute_agent_task(
    request: &SubAgentRequest,
    usage_session_id: &str,
    agents: Arc<Vec<Agent>>,
    provider_registry: Arc<ProviderRegistry>,
    config: Arc<Config>,
    session_store: Arc<SessionStore>,
    pool: Option<SqlitePool>,
    subagent_pool: Arc<SubAgentPool>,
    child_cancel_tx: tokio::sync::watch::Sender<bool>,
    child_cancel_rx: tokio::sync::watch::Receiver<bool>,
    scheduler_admitted: bool,
    specialized_cancellation: CancellationToken,
) -> Result<
    (
        String,
        Option<SubAgentReport>,
        Vec<codegg_core::run_result::ValidationEvidence>,
        Vec<codegg_core::run_result::AgentRunArtifact>,
        bool,
    ),
    Box<dyn std::error::Error + Send + Sync>,
> {
    let agent_name = &request.agent;
    let agent = agents
        .iter()
        .find(|a| a.name == *agent_name)
        .ok_or_else(|| format!("Agent '{}' not found", agent_name))?;

    let remote_execution = request.remote_execution.clone();
    let is_remote = remote_execution.is_some();
    if is_remote && request.workspace_root.is_some() {
        return Err("remote subagent request must not carry a local workspace root".into());
    }

    // Resolved before the pool is handed to the child's loop.
    let transcript_store = delegated_transcript_store(pool.as_ref(), request.run_id.as_ref());
    let attempt_store = delegated_attempt_store(pool.as_ref());
    let transcript_run_id = request.run_id.clone();

    // Phase 3: Apply safety envelope to prevent custom files from escalating
    // permissions beyond session/config/hard policy bounds.
    let session_rules = crate::permission::PermissionRuleset::default();
    let config_rules = crate::permission::config_ruleset(Some(&config));
    let mut hard_deny = vec!["todowrite".to_string(), "todoread".to_string()];
    let safe_without_commit =
        agent.apply_safety_envelope(&session_rules, &config_rules, &hard_deny);
    // A child may only commit after the scheduler has given it an owned
    // worktree. Pushes, history rewrites, and destructive cleanup remain
    // independently denied by the child tool surface and Git policy.
    if request.workspace_root.is_none() || !has_explicit_git_write(&safe_without_commit) {
        hard_deny.push("commit".to_string());
    }
    let safe_agent = agent.apply_safety_envelope(&session_rules, &config_rules, &hard_deny);

    // Build a fully resolved execution profile with model inheritance and alias resolution.
    let profile = crate::agent::ResolvedAgentExecutionProfile::resolve(
        &safe_agent,
        &config,
        request.parent_model.as_deref(),
    );

    tracing::debug!(
        "Subagent '{}': runtime_kind={}, resolved_model='{}'",
        agent_name,
        profile.runtime_kind,
        profile.resolved_model,
    );

    if is_remote
        && matches!(
            profile.runtime_kind,
            crate::agent::AgentRuntimeKind::Research
                | crate::agent::AgentRuntimeKind::SecurityReview
        )
    {
        return Err(
            "specialized agents require a local workspace and cannot run on a remote host".into(),
        );
    }

    let specialized_prepared = if matches!(
        profile.runtime_kind,
        crate::agent::AgentRuntimeKind::Research | crate::agent::AgentRuntimeKind::SecurityReview
    ) {
        let mut cancellation_rx = child_cancel_rx.clone();
        let specialized_authority = crate::agent::specialized_runtime::SpecializedChildAuthority {
            workspace_id: request.workspace_id.clone(),
            workspace_locks: request.workspace_locks.clone(),
            parent_sandbox_profile: request.parent_sandbox_profile,
            parent_approval_mode: request.parent_approval_mode,
            process_admission: request.process_admission.clone(),
            writer_fence: request.writer_fence.clone(),
            execution_audit: request.execution_audit.clone(),
            remote_execution: remote_execution.clone(),
        };
        let preparation = crate::agent::specialized_runtime::prepare_delegated(
            profile.runtime_kind.clone(),
            scheduler_admitted,
            &request.prompt,
            usage_session_id,
            request.workspace_root.as_deref(),
            Some(&subagent_pool),
            &profile.resolved_model,
            &specialized_authority,
            specialized_cancellation.clone(),
        );
        tokio::pin!(preparation);
        let prepared = tokio::select! {
            biased;
            _ = async {
                loop {
                    if *cancellation_rx.borrow() {
                        return;
                    }
                    if cancellation_rx.changed().await.is_err() {
                        return;
                    }
                }
            } => {
                specialized_cancellation.cancel();
                return Err("specialized preparation cancelled before provider entry".into());
            }
            result = &mut preparation => result
                .map_err(|error| Box::new(error) as Box<dyn std::error::Error + Send + Sync>)?,
        };
        prepared
    } else {
        None
    };

    // Provider identity is resolved exactly as the parent turn resolves it
    // (`turn_runtime.rs`): one helper owns the runtime `<provider>/<model>`
    // grammar, and the provider half is a registry id while the model half is
    // the bare id the provider's wire profile actually knows.
    //
    // Two separate mistakes lived here. Splitting the string by hand made a
    // bare model id (`gpt-4o`) look like a provider name, and the `openai`
    // fallback below reinstated exactly the default `runtime_model_provider_
    // segment` exists to forbid — "an empty segment is simply unknown".
    // Passing the *prefixed* string on as the request model was the other:
    // `opencode_go` matches its wire mapping by exact model id, so a child
    // asking for `opencode_go/longcat-2.5-preview-free` failed closed with
    // "has no reviewed wire mapping" while the parent, sending the bare id
    // through the very same connection, succeeded.
    let provider_name =
        crate::core::session_selection::runtime_model_provider_segment(&profile.resolved_model)
            .to_string();
    // The segment names an instance (KIND or KIND:NAME); the builtin behind it
    // is keyed by the kind.
    let provider_kind =
        codegg_core::session::qualified_model::kind_of_segment(&provider_name).to_string();
    let model_name = match profile.resolved_model.split_once('/') {
        Some((_, model_id)) => model_id.to_string(),
        None => profile.resolved_model.clone(),
    };
    if provider_name.is_empty() {
        return Err(format!(
            "provider '{}' is not a known runtime provider id",
            profile.resolved_model
        )
        .into());
    }

    // A delegated run is the parent turn's own continuation, so it authenticates
    // with the parent session's durable connection rather than the ambient
    // registry. The ambient registry is built once with no connection authority,
    // which is why a provider holding several stored accounts resolves as
    // permanently ambiguous there and no subagent could ever run on one.
    let credential_locator = match pool.as_ref() {
        Some(pool) => {
            crate::core::session_selection::session_connection_credential_locator(
                pool,
                request.parent_id.as_deref().unwrap_or_default(),
            )
            .await
        }
        None => None,
    };
    let mut turn_registry = crate::provider::ProviderRegistry::new();
    let turn_registration = crate::provider::register_builtin_with_config_for_turn(
        &mut turn_registry,
        &config,
        &provider_kind,
        &provider_name,
        credential_locator.as_ref(),
        None,
    );
    if let Err(error) = turn_registration {
        tracing::warn!(
            target: "codegg::agent::worker",
            provider = %provider_name,
            code = error.code(),
            "delegated run credential resolution failed"
        );
    }
    // Prefer the connection-scoped registry; keep the ambient registry as a
    // fallback so a provider this path does not build (a plugin-registered one,
    // say) still behaves exactly as it did before.
    let provider = turn_registry
        .get(&provider_name)
        .or_else(|| provider_registry.get(&provider_name))
        .ok_or_else(|| format!("Provider '{}' not found", provider_name))?
        .clone_box();

    // Bootstraps the search backend (eggsearch by default) before the
    // agent loop starts, returning an explicit runtime context.
    // The bootstrap is idempotent: if the parent process has already
    // populated the shared daemon `McpService`, this reuses the
    // existing service without spawning a new eggsearch connection. If
    // the backend is `disabled`, the context carries no service and
    // the loop runs without MCP tools. Wrappers below receive this
    // context explicitly and never consult process-global slots.
    let (search_runtime, _report) =
        crate::search_backend::bootstrap::bootstrap_search_runtime(&config).await;

    // Child sandbox ceiling is the intersection/no-broader-than
    // parent plus child worktree ownership. `None` parent means the
    // older default (WorkspaceWrite, never FullHost). A requested
    // FullHost under a constrained parent fails closed here, before any
    // child loop or tool registry exists. The child's writable sandbox
    // root is its own workspace_root: for isolated worktree children that
    // is the leased worktree, for shared read-only children it is the
    // inherited parent root.
    let effective_child_approval_mode =
        resolve_child_approval_mode(request.parent_approval_mode.unwrap_or_default(), None);
    let parent_profile = request
        .parent_sandbox_profile
        .unwrap_or(codegg_core::approval::SandboxProfile::WorkspaceWrite);
    let requested_child = request.sandbox_profile.unwrap_or(parent_profile);
    let mut effective_child =
        codegg_core::approval::resolve_child_sandbox(parent_profile, requested_child)
            .map_err(|e| format!("child sandbox exceeds parent ceiling: {e}"))?;
    // Read-only child agents are narrowed to ReadOnly (always ≤ parent
    // except when parent is already ReadOnly, where it is equal).
    let existing_worktree_read_only = request
        .denied_tools
        .iter()
        .any(|tool| tool == EXISTING_WORKTREE_READ_ONLY_SENTINEL);
    if is_read_only_agent(agent) || existing_worktree_read_only {
        effective_child = codegg_core::approval::resolve_child_sandbox(
            parent_profile,
            codegg_core::approval::SandboxProfile::ReadOnly,
        )
        .map_err(|e| format!("read-only child sandbox narrowing failed: {e}"))?;
    }

    let security_bundle = specialized_prepared
        .as_ref()
        .and_then(|prepared| match prepared {
            crate::agent::specialized_runtime::PreparedSpecializedRuntime::Security { bundle } => {
                Some(bundle)
            }
            crate::agent::specialized_runtime::PreparedSpecializedRuntime::Research { .. } => None,
        });
    let lsp_context_input = security_bundle.map(|bundle| {
        crate::agent::turn_runtime::security_review_lsp_context_input(
            crate::agent::turn_runtime::LspAgentContextInput::default(),
            bundle,
        )
    });
    let m004_lsp_scope = if !is_remote
        && security_bundle.is_some()
        && effective_child.requires_filesystem_containment()
    {
        request.workspace_root.clone().and_then(|root| {
            crate::agent::turn_runtime::create_m004_lsp_service_scope(
                effective_child,
                codegg_core::approval::NetworkIntent::default(),
                root,
                config.lsp.clone().unwrap_or_default(),
                None,
            )
        })
    } else {
        None
    };
    let remote_template_root = if is_remote {
        let root = crate::scratch::session_scratch_dir(usage_session_id)
            .map_err(|error| format!("failed to prepare remote subagent scratch: {error}"))?
            .join("remote-subagent-template");
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("failed to create remote subagent scratch: {error}"))?;
        Some(root)
    } else {
        None
    };
    // Receive or refuse: the service a turn hands its tools is the daemon's, or
    // a containment-scoped one this turn owns. Building one here would start
    // language servers from a child turn with no admission, no live-process
    // budget and no contained profile, which is exactly the fallback
    // `scripts/check_lsp_service_identity.py` rejects. `create_m004_lsp_service_scope`
    // answers `Some` only under filesystem containment, so an unconstrained
    // profile gets `None` here and the LSP tools report themselves unavailable
    // instead of running unadmitted.
    let lsp_service = if is_remote {
        None
    } else {
        m004_lsp_scope.as_ref().map(|scope| scope.service())
    };

    let mut tool_registry = ToolRegistry::with_options(crate::tool::ToolRegistryOptions {
        workspace_root: if is_remote {
            remote_template_root.clone()
        } else {
            request.workspace_root.clone()
        },
        working_directory: if is_remote {
            None
        } else {
            request.workspace_root.as_ref().and_then(|root| {
                request
                    .default_working_directory
                    .as_ref()
                    .map(|relative| root.join(relative))
            })
        },
        tool_advisor: config.tool_advisor.clone(),
        decision_engine: config.decision_engine.clone(),
        command_intent: config.command_intent.clone(),
        child_git_policy: if is_remote {
            None
        } else {
            request
                .workspace_root
                .as_ref()
                .map(|_| crate::tool::git::ChildGitPolicy::LocalCommitOnly)
        },
        // Read-only git is a grant to *inspect*, and only to the agent that
        // asked for it. The tool re-checks per invocation, because `git` is one
        // tool covering both `branch` and `branch -d`.
        git_read_only: safe_agent.git_read_only.then(|| agent.name.clone()),
        tool_backends: crate::tool::ToolBackendConfig::from_config(&config),
        lsp_cache_config: crate::tool::convert_lsp_cache_config(&config.lsp_semantic_cache),
        search_runtime: Some(search_runtime.clone()),
        sandbox_profile: Some(effective_child),
        lsp_service: lsp_service.clone(),
        // A nested subagent inherits the parent's
        // process admission policy. The child can never be handed a wider
        // profile than the execution that delegated to it.
        process_admission: if is_remote {
            None
        } else {
            request.process_admission.clone()
        },
        ..Default::default()
    });
    // Subagents must NEVER have access to in-flight planning tools
    // (todowrite/todoread), long-horizon goal tools (goal_get,
    // goal_update_progress, goal_request_completion — not in
    // `with_defaults()` so already absent), or plan-mode control
    // (plan_enter, plan_exit). The parent's planning is the source of
    // truth; the subagent does the work.
    let subagent_blocked_tools: Vec<String> = vec![
        "todowrite".to_string(),
        "todoread".to_string(),
        "plan_enter".to_string(),
        "plan_exit".to_string(),
    ];
    tool_registry.filter_out(&subagent_blocked_tools);
    if existing_worktree_read_only {
        tool_registry.retain_only(&["read", "list", "glob"]);
    }
    let parent_is_read_only = is_read_only_agent(agent);
    if parent_is_read_only {
        tool_registry.filter_out(&read_only_blocked_tools());
    }
    if !request.denied_tools.is_empty() {
        tool_registry.filter_out(
            &request
                .denied_tools
                .iter()
                .filter(|tool| *tool != EXISTING_WORKTREE_READ_ONLY_SENTINEL)
                .cloned()
                .collect::<Vec<_>>(),
        );
    }
    if let Some(binding) = remote_execution.as_ref() {
        tool_registry = binding.remote_registry(tool_registry).map_err(|error| {
            format!("remote subagent tool registry could not be constructed: {error}")
        })?;
    }

    // Nested delegation is opt-in at the resolved agent definition. The
    // shared pool is installed only when the target has an explicit `task`
    // permission and the request did not inherit a task denial.
    let can_delegate = agent
        .permissions
        .get("task")
        .is_some_and(|level| level.eq_ignore_ascii_case("allow"))
        && !existing_worktree_read_only
        && !request.denied_tools.iter().any(|tool| tool == "task")
        && config.subagent.as_ref().and_then(|s| s.enabled) != Some(false);
    if can_delegate {
        // Acquire the four option slots concurrently rather than in
        // sequence; each is uncontended and the clones are cheap Arcs.
        let (durable_submission, durable_agent_runs, durable_run_control, durable_run_groups) = tokio::join!(
            async { subagent_pool.durable_submission.lock().await.clone() },
            async { subagent_pool.durable_agent_runs.lock().await.clone() },
            async { subagent_pool.durable_run_control.lock().await.clone() },
            async { subagent_pool.durable_run_groups.lock().await.clone() },
        );
        let mut inherited_denied = request.denied_tools.clone();
        if parent_is_read_only {
            inherited_denied.extend(read_only_blocked_tools());
            inherited_denied.sort();
            inherited_denied.dedup();
        }
        let durable_context = match (&durable_agent_runs, &request.run_id) {
            (Some(store), Some(run_id)) => {
                let run = store
                    .get_run(run_id)
                    .await
                    .map_err(|error| format!("durable subagent run lookup failed: {error}"))?
                    .ok_or_else(|| "durable subagent run is missing".to_string())?;
                let task = store
                    .get_task(&run.task_id)
                    .await
                    .map_err(|error| format!("durable subagent task lookup failed: {error}"))?
                    .ok_or_else(|| "durable subagent task is missing".to_string())?;
                Some((run, task))
            }
            (None, Some(_)) => {
                return Err("durable subagent run has no run store".into());
            }
            _ => None,
        };
        let mut task_tool = crate::tool::task::TaskTool::new(
            subagent_pool.task_store(),
            Some(subagent_pool.spawner()),
            Some(request.parent_id.clone().unwrap_or_default()),
            inherited_denied,
        )
        .with_spawnable_agents(subagent_pool.spawnable_agent_names())
        .with_depth(request.depth)
        .with_parent_model(Some(profile.resolved_model.clone()))
        .with_workspace_root(if is_remote {
            None
        } else {
            request.workspace_root.clone()
        })
        .with_remote_execution(remote_execution.clone())
        .with_workspace_locks(request.workspace_locks.clone())
        .with_parent_allowed_paths(request.allowed_paths.clone());
        if let Some(run_id) = request.run_id.clone() {
            task_tool = task_tool.with_run_owner(run_id);
        } else if let Some(turn_id) = durable_context
            .as_ref()
            .and_then(|(_, task)| task.originating_turn_id.clone())
        {
            task_tool = task_tool.with_turn_owner(
                durable_context
                    .as_ref()
                    .map(|(_, task)| task.originating_session_id.clone())
                    .unwrap_or_default(),
                turn_id,
            );
        }
        if let Some((run, task)) = durable_context {
            task_tool = task_tool
                .with_project_context(
                    Some(task.project_id),
                    task.repository_id,
                    task.originating_turn_id,
                )
                .with_workspace_id(Some(task.workspace_id))
                .with_max_depth(
                    run.budget
                        .max_depth
                        .unwrap_or(subagent_pool.max_depth as u32),
                );
        } else {
            task_tool = task_tool.with_max_depth(subagent_pool.max_depth as u32);
        }
        let task_tool = if is_remote {
            task_tool
        } else {
            match (
                durable_submission,
                durable_agent_runs,
                request.workspace_root.clone(),
            ) {
                (Some(submission), Some(agent_runs), Some(root)) => task_tool
                    .with_submission(submission, root)
                    .with_agent_run_store(agent_runs),
                _ => task_tool,
            }
        };
        let task_tool = match durable_run_control {
            Some(control) => task_tool.with_run_control_opt(Some(control)),
            _ => task_tool,
        };
        let task_tool = match durable_run_groups {
            Some(groups) => task_tool.with_run_group_service(Some(groups)),
            None => task_tool,
        };
        let task_tool =
            task_tool.with_workstream_claim_store(subagent_pool.pool.as_ref().map(|pool| {
                codegg_core::workstream_claim::WorkstreamClaimStore::new(pool.clone())
            }));
        tool_registry.register(task_tool);
    }

    let mut agent_authority = profile.agent.resolved_authority();
    if !request.allowed_paths.is_empty() {
        for path in &request.allowed_paths {
            // Allow the path itself and everything under it
            agent_authority
                .permission_ruleset
                .path_rules
                .push(crate::permission::PathRule {
                    pattern: path.clone(),
                    level: crate::permission::PermissionLevel::Allow,
                });
            if !path.ends_with('/') {
                agent_authority
                    .permission_ruleset
                    .path_rules
                    .push(crate::permission::PathRule {
                        pattern: format!("{}/{}", path, "**"),
                        level: crate::permission::PermissionLevel::Allow,
                    });
            } else {
                agent_authority
                    .permission_ruleset
                    .path_rules
                    .push(crate::permission::PathRule {
                        pattern: format!("{}{}", path, "**"),
                        level: crate::permission::PermissionLevel::Allow,
                    });
            }
        }
        // Deny everything else if specific paths are allowed
        agent_authority
            .permission_ruleset
            .path_rules
            .push(crate::permission::PathRule {
                pattern: "**".to_string(),
                level: crate::permission::PermissionLevel::Deny,
            });
    }

    let denied: std::collections::BTreeSet<String> = request.denied_tools.iter().cloned().collect();
    let disabled = std::collections::BTreeSet::new();
    // Resolved against the provider *and* the bare model id, exactly as the
    // parent turn does. Passing the prefixed string here made every adapter
    // lookup miss the profile's per-model entries.
    let adapter = codegg_core::model_profile::resolve_adapter(Some(&provider_name), &model_name);
    let wire_to_canonical: std::collections::BTreeMap<_, _> = adapter
        .tool_aliases
        .iter()
        .map(|(canonical, wire)| (wire.clone(), canonical.clone()))
        .collect();
    let surface = crate::agent::tool_surface::ResolvedToolSurface::from_registry_with_aliases(
        &tool_registry,
        &denied,
        &disabled,
        profile.agent.is_planner(),
        None,
        &wire_to_canonical,
    )
    .map_err(|error| format!("invalid subagent tool surface: {error:?}"))?;
    let mut available_tools: Vec<String> = surface
        .tools
        .iter()
        .map(|tool| tool.canonical_name.clone())
        .collect();
    available_tools.sort();

    // Subagents get an ephemeral decision store; parent ceiling and mode remain authoritative.
    let permission_checker = PermissionChecker::new(Some(&config), None)
        .with_agent_authority(agent_authority)
        .with_child_git_read_preapproval();

    // The subagent loop receives the MCP handle from the explicit
    // runtime context bootstrapped above (no second bootstrap, no
    // global lookup at execution time).
    let mcp_service = search_runtime.mcp();

    let subagent_session_id = request
        .parent_id
        .as_ref()
        .map(|parent_id| format!("{}-sub-{}", parent_id, request.task_id))
        .unwrap_or_else(|| format!("subagent-{}", request.task_id));
    if let Some(parent_id) = request.parent_id.as_deref() {
        if let Err(error) = session_store
            .ensure_delegated_child(parent_id, &subagent_session_id)
            .await
        {
            tracing::warn!(
                parent_id,
                child_session_id = %subagent_session_id,
                error = %error,
                "delegated child session row was not established; tool session events may not persist"
            );
        }
    }
    let subagent_session_id_for_context = subagent_session_id.clone();
    let workspace_root = if is_remote {
        std::path::PathBuf::new()
    } else {
        request
            .workspace_root
            .clone()
            .ok_or_else(|| "subagent execution requires an explicit workspace root".to_string())?
    };
    // A delegated run executes inside the managed checkout the
    // scheduler leased for it, so that checkout is the scope its native
    // writers are contained to.
    //
    // When the daemon resolved a writer fence for this
    // run, that fence is authoritative — it is the one that knows whether the
    // checkout is shared and takes the writer permit when it is. The
    // containment-only fence below is the fallback for a run that holds no
    // managed checkout.
    //
    // That fallback is now CONDITIONAL. The
    // containment-only fence can never take the writer permit, so using it
    // for a run that holds a managed checkout lets a nested child write
    // into the shared checkout while a group sibling holds the permit. A
    // run that holds a managed checkout must therefore receive a real fence
    // or be REFUSED — never silently downgraded.
    let writer_fence: Option<crate::tool::writer_fence::SharedWriterFence> = if is_remote {
        None
    } else {
        match request.writer_fence.clone() {
            Some(fence) => Some(fence),
            None => {
                let durable_runs = subagent_pool.durable_agent_runs.lock().await.clone();
                if request_holds_managed_checkout(durable_runs, request).await {
                    return Err(
                        "delegated run holds a managed checkout but no writer fence was resolved; \
                         refusing to downgrade to a containment-only fence"
                            .into(),
                    );
                }
                Some(std::sync::Arc::new(
                    crate::tool::writer_fence::WorkspaceWriterFence::new(workspace_root.clone()),
                ))
            }
        }
    };
    let mut agent_loop = AgentLoop::new(
        agents.iter().cloned().collect(),
        provider,
        permission_checker,
        tool_registry,
        (*config).clone(),
        mcp_service,
        pool,
        std::sync::Arc::new(crate::context::InMemoryArtifactStore::new()),
        workspace_root.clone(),
        subagent_session_id,
        writer_fence,
        // The inherited process admission policy.
        if is_remote {
            None
        } else {
            request.process_admission.clone()
        },
    );
    agent_loop.set_usage_session_id(usage_session_id);
    // The child's writes run on behalf of the actor
    // that admitted the dispatching turn. The child has no turn of its own,
    // so the dispatch site's attribution is what resolves its writer.
    agent_loop.set_inherited_execution_audit(request.execution_audit.clone());
    // The delegated run's transcript is captured **while the child runs**, not
    // after it finishes. The loop reports the model's message, an accepted
    // tool call, and a delivered tool result at the seam each one happens, and
    // this sink writes them to the run's durable transcript. A parent that
    // opens the child's transcript mid-run sees what the child has already
    // done, and a child that dies mid-turn leaves the observations it had
    // already made.
    // The delegated child's runtime obtains the post-commit
    // publisher from the runtime it was dispatched through — the subagent
    // pool the daemon owns and installed it on. There is no process-wide
    // registry, no TUI dependency, and no lookup at write time: a pool
    // with no publisher installed simply records without signalling.
    let transcript_publisher = subagent_pool.transcript_publisher();
    let transcript_capture = match (transcript_store.as_ref(), transcript_run_id.as_ref()) {
        (Some(store), Some(run_id)) => Some(Arc::new(match transcript_publisher.clone() {
            Some(publisher) => {
                crate::agent::transcript_capture::StoreTranscriptCapture::with_publisher(
                    store.clone(),
                    run_id.clone(),
                    publisher,
                )
            }
            None => crate::agent::transcript_capture::StoreTranscriptCapture::new(
                store.clone(),
                run_id.clone(),
            ),
        })),
        _ => None,
    };
    agent_loop.set_transcript_capture(transcript_capture.clone().map(|capture| {
        capture as Arc<dyn crate::agent::transcript_capture::AgentRunTranscriptCapture>
    }));
    if let Some(run_id) = request.run_id.as_ref() {
        let runs = subagent_pool
            .durable_agent_runs
            .lock()
            .await
            .clone()
            .ok_or_else(|| "durable scratch scope requires the AgentRun store".to_string())?;
        let run = runs
            .get_run(run_id)
            .await
            .map_err(|error| format!("load delegated run scratch grants: {error}"))?
            .ok_or_else(|| "delegated run is missing".to_string())?;
        let task = runs
            .get_task(&run.task_id)
            .await
            .map_err(|error| format!("load delegated task origin: {error}"))?
            .ok_or_else(|| "delegated task is missing".to_string())?;
        let mut grants = Vec::with_capacity(run.shared_scratch.len());
        for grant in &run.shared_scratch {
            let resource = runs
                .get_scratch_resource(&grant.scratch_id)
                .await
                .map_err(|error| format!("validate delegated scratch grant: {error}"))?
                .ok_or_else(|| "delegated scratch resource is missing".to_string())?;
            let has_admitted_lease = runs
                .has_scratch_attempt_lease(&grant.scratch_id, run_id)
                .await
                .map_err(|error| format!("validate delegated scratch lease: {error}"))?;
            if resource.session_id != task.originating_session_id
                || resource.owner_run_id != run.parent_run_id
                || (resource.revoked && !has_admitted_lease)
            {
                return Err(
                    "delegated scratch grant is stale or outside direct-parent authority".into(),
                );
            }
            grants.push(grant.clone());
        }
        let scratch_scope = crate::scratch::AgentScratchScope::from_authorized_grants(
            task.originating_session_id.clone(),
            run_id.clone(),
            &grants,
        )
        .map_err(|error| format!("provision delegated scratch: {error}"))?;
        agent_loop.set_scratch_scope(scratch_scope);
        agent_loop.set_peer_observation_session_id(task.originating_session_id);
    }
    if let Some(locks) = request.workspace_locks.clone() {
        agent_loop.set_workspace_locks(locks);
    }
    // A delegated child holds no workspace services lease, so it would
    // otherwise reach the broker with no workspace identity and no path
    // policy, and have every tool call refused with "verified tool
    // authority is missing workspace ...". Inherit the identity the
    // scheduler bound this job to, and install the policy for the root the
    // executor bound this run to. When that root is the workspace's
    // canonical root this is the same policy the parent turn holds.
    if let Some(workspace_id) = request.workspace_id.clone().or_else(|| {
        remote_execution
            .as_ref()
            .map(|binding| binding.workspace_id.clone())
    }) {
        agent_loop.set_workspace_id(workspace_id);
    }
    if let Some(binding) = remote_execution.as_ref() {
        agent_loop.set_workspace_path_policy(binding.workspace_path_policy());
    } else {
        agent_loop.set_workspace_path_policy(
            codegg_core::workspace_services::WorkspacePathPolicy::for_root(workspace_root.clone()),
        );
    }
    // Narrowed sandbox ceiling; inherited approval mode (never broader) and no human approval channel.
    agent_loop.set_approval_mode(effective_child_approval_mode);
    agent_loop.set_human_approval_channel(false);
    agent_loop.set_sandbox_profile(effective_child);
    agent_loop.set_subagent_pool(Arc::clone(&subagent_pool));

    // The durable control service feeds these existing loop channels.  The
    // registration happens only after the loop owns the receivers, so a
    // persisted control can never race provider transcript mutation.
    // The child loop always observes the cancellation watch: wall-clock
    // timeout and run-control cancellation both flip it, and tools (including
    // remote proxies) must see the signal before their invocation is
    // abandoned.
    agent_loop.set_cancel_receiver(child_cancel_rx.clone());
    let live_registration = if let Some(run_id) = request.run_id.clone() {
        let (steer_tx, steer_rx) = tokio::sync::mpsc::channel(32);
        agent_loop.set_steer_receiver(steer_rx);
        let control = subagent_pool.durable_run_control.lock().await.clone();
        if let Some(control) = control {
            agent_loop.set_run_control(control.clone(), run_id.clone());
            if let Some(runs) = subagent_pool.durable_agent_runs.lock().await.clone() {
                if let Ok(Some(run)) = runs.get_run(&run_id).await {
                    if let Ok(Some(task)) = runs.get_task(&run.task_id).await {
                        agent_loop.set_peer_observation_session_id(task.originating_session_id);
                    }
                }
            }
            if let Some(groups) = subagent_pool.durable_run_groups.lock().await.clone() {
                if let Ok(groups) = groups.groups_for_member(&run_id).await {
                    agent_loop.set_peer_group_memberships(
                        groups
                            .into_iter()
                            .take(16)
                            .map(|group| {
                                (
                                    group.group_id.to_string(),
                                    group
                                        .member_run_ids
                                        .into_iter()
                                        .map(|member| member.to_string())
                                        .collect(),
                                )
                            })
                            .collect(),
                    );
                }
            }
            control
                .register_live(
                    run_id.clone(),
                    crate::agent::run_control::LiveRunHandle {
                        follow_up_tx: agent_loop.follow_up_sender(),
                        steer_tx,
                        cancel_tx: child_cancel_tx.clone(),
                        interrupt_flag: agent_loop.interrupt_flag(),
                    },
                )
                .await;
            Some((control, run_id))
        } else {
            None
        }
    } else {
        None
    };

    if profile.agent.is_planner() {
        agent_loop.enter_plan_mode(Some(request.description.clone()));
    }

    agent_loop.set_agent(agent_name)?;
    let configured_tool_limit = config
        .subagent
        .as_ref()
        .and_then(|settings| settings.max_total_child_tool_calls);
    let child_tool_limit = match (request.max_tool_calls, configured_tool_limit) {
        (Some(requested), Some(configured)) => Some(requested.min(configured)),
        (Some(requested), None) => Some(requested),
        (None, Some(configured)) => Some(configured),
        (None, None) => None,
    };
    agent_loop.tighten_max_tool_calls(child_tool_limit);

    // Defense in depth: even if a todo/goal tool somehow gets registered,
    // the task state policy rejects writes. Subagents do not manage
    // in-flight todos or long-horizon goals — that's the parent's job.
    use crate::model_profile::types::{TaskStatePolicy, TodoMode};
    agent_loop.set_task_state_policy(TaskStatePolicy {
        mode: TodoMode::Disabled,
        allow_model_todo_read: false,
        allow_model_todo_write: false,
        ..Default::default()
    });

    let model_profile = crate::model_profile::ModelProfileResolver::new(&config)
        .resolve_for_provider(Some(&provider_name), &model_name);
    let available_agents = agents.as_ref().clone();
    let mut runtime_blocks = agent_loop
        .scratch_scope
        .as_ref()
        .map(|scope| {
            vec![crate::agent::prompt::PromptBlock::required(
                crate::agent::prompt::PromptBlockKind::Extension,
                "agent:scratch-scope",
                &scope.prompt_block(),
            )]
        })
        .unwrap_or_default();
    if let Some(prepared) = specialized_prepared.as_ref() {
        runtime_blocks.extend(crate::agent::specialized_runtime::prompt_blocks(prepared));
    }
    if let (Some(service), Some(input)) = (lsp_service.as_ref(), lsp_context_input) {
        if let Some(context) = crate::agent::turn_runtime::assemble_lsp_context_for_turn(
            service,
            Some(input),
            &model_profile.family,
            workspace_root.clone(),
        )
        .await
        {
            runtime_blocks.push(crate::agent::prompt::PromptBlock::optional(
                crate::agent::prompt::PromptBlockKind::LspContext,
                "lsp:security-review-context",
                &context,
            ));
        }
    }
    let compiled_prompt =
        crate::agent::prompt::PromptCompiler::compile(crate::agent::prompt::PromptCompilerInput {
            subject: crate::agent::prompt::PromptSubject::Delegated,
            agent: &safe_agent,
            model_profile: &model_profile,
            config: &config,
            tools: &available_tools,
            skills: &[],
            agents: &available_agents,
            is_plan_mode: profile.agent.is_planner(),
            snapshot: None,
            pin: None,
            execution: None,
            adapter_fingerprint: Some(&adapter.fingerprint),
            runtime_blocks: &runtime_blocks,
        });
    agent_loop.set_prompt_section_digests(crate::agent::prompt::section_digests(
        &compiled_prompt.blocks,
    ));
    // Captured where the child's messages are produced, so the stored body
    // is the text the child acted on. The system message is the child's
    // internal channel; the prompt is the orchestrator-visible one.
    capture_transcript(
        transcript_store.as_ref(),
        transcript_run_id.as_ref(),
        TranscriptRole::Internal,
        TranscriptKind::ModelMessage,
        &compiled_prompt.text,
    )
    .await;
    capture_transcript(
        transcript_store.as_ref(),
        transcript_run_id.as_ref(),
        TranscriptRole::Orchestrator,
        TranscriptKind::ModelMessage,
        &request.prompt,
    )
    .await;
    // The delegated run's provider entry.
    //
    // A durable delegated run reaches a provider entry only as the run's
    // original attempt or as a claimed continuation, and the attempt record
    // is where that is decided. A continuation must also carry its seeded
    // context: the recorded transcript, read back and re-verified, so a
    // continuation cannot smuggle an unreviewed context into a new provider
    // request.
    let provenance =
        delegated_attempt_provenance(attempt_store.as_ref(), transcript_run_id.as_ref()).await?;
    let seeded_context = seed_delegated_context(
        transcript_store.as_ref(),
        transcript_run_id.as_ref(),
        provenance,
    )
    .await?;
    if provenance == Some(DelegatedAttemptProvenance::Continuation) && seeded_context.is_none() {
        return Err(
            "a claimed continuation may not reach a provider entry without its seeded context"
                .into(),
        );
    }
    let mut messages = vec![crate::provider::Message::System {
        content: compiled_prompt.text.into(),
    }];

    // The seeded context leads the child's own turn: it is what the previous
    // attempt recorded, read back and re-verified. It is a separate part so
    // the child can tell the recorded conversation from the request that
    // continues it.
    let mut user_content = Vec::new();
    if let Some(seed) = seeded_context {
        user_content.push(crate::provider::ContentPart::Text { text: seed.into() });
    }
    user_content.push(crate::provider::ContentPart::Text {
        text: request.prompt.clone().into(),
    });
    messages.push(crate::provider::Message::User {
        content: user_content,
    });

    // The bare model id, never the `<provider>/<model>` string. This is the value
    // the provider's own wire profile matches against
    // (`opencode_go::resolve` → `resolve_route`), so sending the prefixed form
    // here is what made every delegated run on an adapted provider die with
    // "has no reviewed wire mapping".
    let model = model_name.clone();
    let request = crate::provider::ChatRequest {
        messages,
        model,
        tools: None,
        system: None,
        temperature: safe_agent.temperature,
        top_p: safe_agent.top_p,
        max_tokens: None,
        response_format: None,
        thinking_budget: None,
        reasoning_effort: None,
        context: crate::provider::ProviderRequestContext {
            session_id: Some(std::sync::Arc::from(
                subagent_session_id_for_context.as_str(),
            )),
            ..Default::default()
        },
    };

    let events = agent_loop.run(request).await;
    let peer_fenced_response_aborted = agent_loop.peer_fenced_response_aborted();
    if let Some((control, run_id)) = live_registration {
        control.unregister_live(&run_id).await;
    }
    // The transcript's own health, reported after the run on both the success
    // and the failure path. A transcript that stopped recording is not a
    // transcript that is complete, and the run's own outcome says nothing
    // about that.
    if let Some(capture) = transcript_capture.as_ref() {
        if capture.write_failed() {
            tracing::warn!(
                target: "codegg::agent::worker",
                run_id = ?transcript_run_id,
                "the delegated run's transcript is incomplete: at least one write failed"
            );
        }
        if capture.recording_stopped() {
            tracing::warn!(
                target: "codegg::agent::worker",
                run_id = ?transcript_run_id,
                "the delegated run's transcript stopped recording at the store's per-run bound"
            );
        }
    }
    // The run is over, so the advisory that was coalesced away must
    // not be left waiting for an append that will never come. The flush
    // publishes the run's final committed watermark.
    if let (Some(publisher), Some(run_id)) =
        (transcript_publisher.as_ref(), transcript_run_id.as_ref())
    {
        publisher.flush(run_id.as_str()).await;
    }
    // A failed run keeps the observations it had already made: they were
    // committed while the run was executing, at the seam each one happened.
    // The failure itself is classified and noted by the caller, so this path
    // never depends on an event stream the failed run did not produce.
    let events = events?;

    // A14: the recorded result is the terminal message, not the accumulated
    // stream. Text before the last tool interaction is pre-tool narration
    // (e.g. "I'll read the file..."), and appending it to the final answer
    // repeats content the transcript already holds as its own rows. Only a
    // run that never touched a tool has no boundary, and then the whole
    // stream is the terminal message.
    let mut output = terminal_text(&events);

    if output.is_empty() {
        output = format!(
            "Subagent '{}' completed with {} events (no text output)",
            agent_name,
            events.len()
        );
    }

    // The child's conversation is already recorded. The capture happened
    // inside the run: the model's message, an accepted tool call, and a
    // delivered tool result were written to the durable transcript at the
    // seam each one happened, so the transcript is readable while the child
    // is still running and stays readable when the child dies mid-turn.
    //
    // Nothing here reconstructs it from the event stream. The stream cannot
    // be the source of a tool result — no adapter constructs one — and a
    // batch reconstruction after the fact could only ever describe a child
    // that had already finished.

    let mut report = serde_json::from_str::<SubAgentReport>(&output).ok();
    let (mut validation, mut artifacts) =
        extract_validation_evidence(agent_loop.executed_tool_outcomes());
    if specialized_cancellation.is_cancelled() || *child_cancel_rx.borrow() {
        return Err("delegated run cancelled before specialized finalization".into());
    }
    if let Some(prepared) = specialized_prepared.as_ref() {
        let terminal = crate::agent::r#loop::AgentLoop::terminal_output(&events);
        let finalized = crate::agent::specialized_runtime::finalize(prepared, &terminal)?;
        output = finalized.result;
        report = finalized.report.or(report);
        validation.extend(finalized.validation);
        artifacts.extend(finalized.artifacts);
    }

    Ok((
        output,
        report,
        validation,
        artifacts,
        peer_fenced_response_aborted,
    ))
}

const VALIDATION_RESULT_PREFIX: &str = "CODEGG_VALIDATION_RESULT:";

#[derive(Debug, Deserialize)]
struct ValidationResultMarker {
    job_id: String,
    kind: String,
    status: String,
    summary: String,
}

fn extract_validation_evidence(
    outcomes: &crate::agent::r#loop::ExecutedToolOutcomes,
) -> (
    Vec<codegg_core::run_result::ValidationEvidence>,
    Vec<codegg_core::run_result::AgentRunArtifact>,
) {
    let mut validation = Vec::new();
    let mut artifacts = Vec::new();
    // The marker is written into a tool's output, and the executed outcomes
    // are where that output is.
    for outcome in &outcomes.entries {
        for line in outcome.output.lines() {
            let Some(payload) = line.strip_prefix(VALIDATION_RESULT_PREFIX) else {
                continue;
            };
            let Ok(marker) = serde_json::from_str::<ValidationResultMarker>(payload) else {
                continue;
            };
            let status = match marker.status.as_str() {
                "passed" => codegg_core::run_result::ValidationStatus::Passed,
                "failed" => codegg_core::run_result::ValidationStatus::Failed,
                "cancelled" => codegg_core::run_result::ValidationStatus::Cancelled,
                "timed_out" => codegg_core::run_result::ValidationStatus::TimedOut,
                // A3: a vacuous run selected zero tests — not evidence of a
                // pass and not a failure. Map to `Unknown` so it never reads
                // green downstream.
                "no_tests" => codegg_core::run_result::ValidationStatus::Unknown,
                _ => codegg_core::run_result::ValidationStatus::Unknown,
            };
            validation.push(codegg_core::run_result::ValidationEvidence {
                kind: marker.kind,
                status,
                summary: marker.summary,
            });
            artifacts.push(codegg_core::run_result::AgentRunArtifact {
                kind: "validation_job".into(),
                label: "scheduler validation job".into(),
                reference: Some(format!("job:{}", marker.job_id)),
            });
        }
    }
    (validation, artifacts)
}

/// Does this request's workspace root belong to a
/// managed checkout?
///
/// The durable run record is the authority. A run bound to a worktree
/// executes inside the daemon-managed checkout the scheduler leased for it,
/// and that checkout may be shared with a group sibling, so a write from
/// that run has to take the writer permit. A run with no worktree holds no
/// managed checkout, and the containment-only fence is the correct fallback
/// for it.
///
/// The lookup is best-effort in one direction only: a run store that is
/// absent answers "no", and a run record that cannot be **read** answers
/// "managed" — the refusal. The direction is deliberate, and it matches the
/// team-policy probe in the same change set, which withholds its fallback
/// on an unreadable store. Reading an unreadable record as "unmanaged" would
/// substitute a containment-only fence for a run that may in fact hold the
/// group's shared checkout, which is the anonymous-writer hole this
/// milestone exists to close.
///
/// The question is whether **this run** holds a managed checkout, so the
/// run's **own** durable record is authoritative. The parent's record is a
/// fallback for a request that carries no run id at all, and it is not a
/// second opinion: a delegated child of an isolated (mutating) parent holds
/// no checkout of its own, and reading the parent's checkout as the child's
/// would refuse the ordinary "a mutating agent spawns a read-only explorer"
/// pattern for a run that can never write.
async fn request_holds_managed_checkout(
    store: Option<Arc<dyn codegg_core::agent_run::AgentRunStore>>,
    request: &SubAgentRequest,
) -> bool {
    let Some(store) = store else {
        return false;
    };
    let Some(run_id) = request.run_id.as_ref().or(request.parent_run_id.as_ref()) else {
        return false;
    };
    match store.get_run(run_id).await {
        Ok(Some(run)) => run.worktree_id.is_some(),
        // The run's durable record is gone: it cannot be running.
        Ok(None) => false,
        Err(error) => {
            // An unreadable run record is an **unresolved** liveness, not an
            // absent one, and the refusal is the only safe direction.
            tracing::warn!(
                error = %error,
                run_id = %run_id,
                "managed checkout probe failed; treating the run as managed"
            );
            true
        }
    }
}

fn is_read_only_agent(agent: &Agent) -> bool {
    [
        "write",
        "edit",
        "apply_patch",
        "replace",
        "terminal",
        "bash",
        "git",
        "commit",
    ]
    .iter()
    .all(|tool| {
        agent
            .permissions
            .get(*tool)
            .is_some_and(|level| level == "deny")
    })
}

fn has_explicit_git_write(agent: &Agent) -> bool {
    // `git_read_only` grants inspection, not write authority: the tool refuses
    // every invocation codegg-git does not classify read-only, so this agent
    // has not been given the ability to change the repository and must not be
    // treated as having it (which would push it into isolation and, below,
    // strip its `commit`).
    if agent.git_read_only {
        return false;
    }
    agent
        .permissions
        .get("git")
        .is_some_and(|level| level.eq_ignore_ascii_case("allow"))
}

fn read_only_blocked_tools() -> Vec<String> {
    [
        "write",
        "edit",
        "apply_patch",
        "replace",
        "terminal",
        "git",
        "commit",
        "image",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn delegation_key(request: &SubAgentRequest) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(request.parent_id.as_deref().unwrap_or("<root>").as_bytes());
    hasher.update([0]);
    hasher.update(request.agent.as_bytes());
    hasher.update([0]);
    hasher.update(request.description.as_bytes());
    hasher.update([0]);
    hasher.update(request.prompt.as_bytes());
    format!("delegation-{:x}", hasher.finalize())
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn request(task_id: u64) -> SubAgentRequest {
        SubAgentRequest {
            task_id,
            child_instance_id: String::new(),
            originating_turn_id: None,
            prompt: "test".into(),
            agent: "build".into(),
            parent_id: Some("root-a".into()),
            parent_run_id: None,
            run_id: None,
            denied_tools: Vec::new(),
            allowed_paths: Vec::new(),
            description: format!("task-{task_id}"),
            depth: 0,
            max_tool_calls: None,
            max_wall_clock_secs: None,
            parent_model: None,
            workspace_root: None,
            remote_execution: None,
            default_working_directory: None,
            workspace_id: None,
            workspace_locks: None,
            parent_sandbox_profile: None,
            parent_approval_mode: None,
            sandbox_profile: None,
            process_admission: None,
            writer_fence: None,
            execution_audit: None,
        }
    }

    #[test]
    fn concurrent_admission_is_atomic_and_releases_once() {
        let registry = Arc::new(AdmissionRegistry {
            state: Mutex::new(AdmissionState::default()),
            max_active: 2,
            max_direct_children: usize::MAX,
            max_total_child_tool_calls: usize::MAX,
        });
        let barrier = Arc::new(Barrier::new(8));
        let mut joins = Vec::new();
        for task_id in 0..8 {
            let registry = Arc::clone(&registry);
            let barrier = Arc::clone(&barrier);
            joins.push(thread::spawn(move || {
                barrier.wait();
                registry.admit(&request(task_id), 0).ok()
            }));
        }
        let leases: Vec<_> = joins.into_iter().map(|join| join.join().unwrap()).collect();
        assert_eq!(leases.iter().filter(|lease| lease.is_some()).count(), 2);
        assert_eq!(registry.active_count(), 2);
        drop(leases);
        assert_eq!(registry.active_count(), 0);
    }

    #[test]
    fn rejected_admission_does_not_consume_identity_or_budget() {
        let registry = Arc::new(AdmissionRegistry {
            state: Mutex::new(AdmissionState::default()),
            max_active: 1,
            max_direct_children: usize::MAX,
            max_total_child_tool_calls: 3,
        });
        let lease = registry.admit(&request(1), 3).unwrap();
        assert!(registry.admit(&request(2), 1).is_err());
        assert_eq!(registry.active_count(), 1);
        drop(lease);
        assert_eq!(registry.active_count(), 0);
        assert!(registry.admit(&request(2), 0).is_ok());
    }

    #[test]
    fn poisoned_admission_lock_is_recovered() {
        let registry = Arc::new(AdmissionRegistry {
            state: Mutex::new(AdmissionState::default()),
            max_active: 1,
            max_direct_children: usize::MAX,
            max_total_child_tool_calls: usize::MAX,
        });
        let lease = registry.admit(&request(1), 0).unwrap();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = registry.state.lock().unwrap();
            panic!("poison admission lock");
        }));

        drop(lease);
        assert_eq!(registry.active_count(), 0);
    }

    #[test]
    fn scheduler_validation_markers_become_structured_evidence() {
        let outcomes = crate::agent::r#loop::ExecutedToolOutcomes {
            entries: vec![crate::agent::r#loop::ExecutedToolOutcome {
                tool_call_id: "test-call".into(),
                tool_name: "test".into(),
                output: "passed\nCODEGG_VALIDATION_RESULT:{\"job_id\":\"job-1\",\"kind\":\"test\",\"status\":\"passed\",\"summary\":\"12 tests passed\"}"
                    .into(),
                success: true,
                output_truncated: false,
            }],
            truncated: false,
        };
        let (validation, artifacts) = extract_validation_evidence(&outcomes);
        assert_eq!(validation.len(), 1);
        assert_eq!(
            validation[0].status,
            codegg_core::run_result::ValidationStatus::Passed
        );
        assert_eq!(validation[0].summary, "12 tests passed");
        assert_eq!(artifacts[0].reference.as_deref(), Some("job:job-1"));
    }

    /// A3: a `no_tests` marker is vacuous evidence — it maps to `Unknown`,
    /// never `Passed`, so a zero-test run cannot read green downstream.
    #[test]
    fn no_tests_marker_maps_to_unknown_not_passed() {
        let outcomes = crate::agent::r#loop::ExecutedToolOutcomes {
            entries: vec![crate::agent::r#loop::ExecutedToolOutcome {
                tool_call_id: "test-call".into(),
                tool_name: "test".into(),
                output: "no_tests: 0 tests selected (not a pass)\nCODEGG_VALIDATION_RESULT:{\"job_id\":\"job-9\",\"kind\":\"test\",\"status\":\"no_tests\",\"summary\":\"no_tests: 0 tests selected\"}"
                    .into(),
                success: true,
                output_truncated: false,
            }],
            truncated: false,
        };
        let (validation, _) = extract_validation_evidence(&outcomes);
        assert_eq!(validation.len(), 1);
        assert_eq!(
            validation[0].status,
            codegg_core::run_result::ValidationStatus::Unknown,
            "no_tests must not map to Passed"
        );
    }

    /// The delegated transcript capture reads the child's events; it never
    /// writes to them.
    ///
    /// The parent's turn transcript is built from the same event vector, so a
    /// tool call the provider emitted with no matching result must still be
    /// stored as `Pending`. A capture path that appended a synthetic
    /// `ChatEvent::ToolResult` would claim an outcome that never happened.
    #[test]
    fn the_delegated_capture_leaves_a_tool_call_without_a_result_pending() {
        let events = vec![crate::provider::ChatEvent::ToolCall(
            crate::provider::ToolCall {
                id: "call-1".to_string().into(),
                name: "read".to_string().into(),
                arguments: serde_json::json!({ "path": "notes.txt" }),
            },
        )];
        let transcript = crate::agent::transcript::build_turn_transcript(
            "parent-session",
            "run",
            "read the notes",
            &events,
        );
        let assistant = transcript
            .entries
            .iter()
            .find(|entry| entry.data.role == Some(crate::session::message::MessageRole::Assistant))
            .expect("the assistant transcript row");
        let (status, output) = assistant
            .data
            .parts
            .iter()
            .find_map(|part| match &part.data {
                crate::session::message::PartData::ToolCall { status, output, .. } => {
                    Some((status.clone(), output.clone()))
                }
                _ => None,
            })
            .expect("the tool call part");
        assert_eq!(
            status,
            crate::session::message::ToolStatus::Pending,
            "a tool call with no matching result must stay pending"
        );
        assert!(
            output.is_none(),
            "a pending tool call must carry no output, got: {output:?}"
        );
    }

    /// The provider/model split a delegated run performs.
    ///
    /// Kept as a named helper so the rule is testable directly: the identity is
    /// derived by the same helper the main loop uses, and the model half is the
    /// **bare** id. The bug this guards is that the child sent
    /// `opencode_go/longcat-2.5-preview-free` where the provider's wire profile
    /// matches on `longcat-2.5-preview-free`, so every adapted-provider
    /// subagent failed closed with "has no reviewed wire mapping" while the
    /// parent turn on the same connection succeeded.
    fn split_runtime_model(resolved_model: &str) -> (String, String) {
        let provider =
            crate::core::session_selection::runtime_model_provider_segment(resolved_model)
                .to_string();
        let model = match resolved_model.split_once('/') {
            Some((_, model_id)) => model_id.to_string(),
            None => resolved_model.to_string(),
        };
        (provider, model)
    }

    #[test]
    fn delegated_provider_and_model_are_split_like_the_parent_turn() {
        // The exact string that failed live.
        assert_eq!(
            split_runtime_model("opencode_go/longcat-2.5-preview-free"),
            (
                "opencode_go".to_string(),
                "longcat-2.5-preview-free".to_string()
            )
        );
    }

    #[test]
    fn a_bare_model_id_never_falls_back_to_openai() {
        // The old worker did `split('/').next()…unwrap_or("openai")`. The
        // regression that matters is the silent `openai` default: with no
        // provider segment to go on it invented one, so a bare id was routed
        // to whatever `openai` happened to be configured as instead of failing
        // with a name. `runtime_model_provider_segment` keeps the whole string
        // (it only strips a storage-key prefix), so the lookup simply misses and
        // the caller reports an unknown provider.
        let (provider, model) = split_runtime_model("gpt-4o");
        assert_eq!(model, "gpt-4o");
        assert_ne!(
            provider, "openai",
            "a bare model id must never be retargeted at openai"
        );
        assert_eq!(provider, "gpt-4o");
    }

    #[test]
    fn a_storage_key_provider_segment_is_normalised() {
        // `other:opencode_go` is a storage key, not a registry id; the helper
        // strips the prefix exactly as `ProviderKind::from_storage_key` in
        // reverse would produce it.
        assert_eq!(
            split_runtime_model("other:opencode_go/glongcat-2.5-preview-free"),
            (
                "opencode_go".to_string(),
                "glongcat-2.5-preview-free".to_string()
            )
        );
    }

    #[test]
    fn read_only_git_is_not_treated_as_git_write_authority() {
        // `git_read_only` grants inspection only. Counting it as git write
        // would re-create the isolation regression: a read-only agent must not
        // be pushed into a managed worktree merely for being allowed to read
        // `git status`.
        let mut agent = Agent {
            name: "explore".into(),
            description: "read-only".into(),
            mode: crate::agent::definition::AgentMode::Subagent,
            git_read_only: true,
            ..Agent::default()
        };
        agent.permissions.insert("git".into(), "allow".into());
        assert!(
            !has_explicit_git_write(&agent),
            "git_read_only must not count as explicit git write"
        );
    }

    #[test]
    fn git_allow_without_read_only_still_counts_as_write() {
        let mut agent = Agent {
            git_read_only: false,
            capability: crate::agent::AgentCapability::Full,
            name: "build".into(),
            description: "writer".into(),
            mode: crate::agent::definition::AgentMode::Primary,
            ..Agent::default()
        };
        agent.permissions.insert("git".into(), "allow".into());
        assert!(has_explicit_git_write(&agent));
    }

    /// A14: the recorded result is the terminal message, not the stream.
    ///
    /// Text before the last tool interaction is pre-tool narration the
    /// transcript already holds; the terminal turn replaces it. A two-turn
    /// run that calls a tool and then emits two paragraphs must record each
    /// paragraph exactly once.
    #[test]
    fn terminal_text_replaces_pre_tool_narration() {
        use crate::provider::{ChatEvent, ToolCall};
        let events = vec![
            ChatEvent::TextDelta("I'll read the file first.".to_string().into()),
            ChatEvent::ToolCall(ToolCall {
                id: "call-1".to_string().into(),
                name: "read".to_string().into(),
                arguments: serde_json::json!({ "path": "notes.txt" }),
            }),
            ChatEvent::ToolResult {
                tool_call_id: "call-1".to_string().into(),
                content: "contents".to_string().into(),
            },
            ChatEvent::TextDelta("First paragraph. ".to_string().into()),
            ChatEvent::TextDelta("Second paragraph.".to_string().into()),
        ];
        assert_eq!(terminal_text(&events), "First paragraph. Second paragraph.");
    }

    #[test]
    fn terminal_text_without_tools_keeps_the_whole_stream() {
        use crate::provider::ChatEvent;
        let events = vec![
            ChatEvent::TextDelta("First paragraph. ".to_string().into()),
            ChatEvent::TextDelta("Second paragraph.".to_string().into()),
        ];
        assert_eq!(terminal_text(&events), "First paragraph. Second paragraph.");
    }

    #[test]
    fn wall_clock_timeout_classifies_as_deadline_exceeded() {
        let error: Box<dyn std::error::Error + Send + Sync> =
            "subagent wall-clock timeout exceeded".into();
        assert_eq!(
            classify_delegated_failure(error.as_ref()),
            Some("deadline_exceeded")
        );
    }

    /// `SessionStore` needs a pool; these assertions are about agent
    /// classification and never touch it.
    async fn test_pool() -> SqlitePool {
        SqlitePool::connect("sqlite::memory:").await.unwrap()
    }

    #[tokio::test]
    async fn a_read_only_git_agent_does_not_require_isolation() {
        // Uses the real shipped `explore` definition rather than a hand-built
        // stand-in: this is about the agent an operator actually gets, and a
        // fixture that quietly forgot a `deny` would pass vacuously.
        let pool = SubAgentPool::new_with_store(
            &Config::default(),
            Arc::new(TokioMutex::new(TaskStore::new())),
            crate::agent::builtins::generated_builtin_agents(),
            ProviderRegistry::new(),
            Arc::new(SessionStore::new(test_pool().await)),
            None,
        )
        .await;

        let explore = pool
            .agents
            .iter()
            .find(|agent| agent.name == "explore")
            .expect("explore is a built-in agent");
        assert!(
            explore.git_read_only,
            "explore must declare read-only git inspection"
        );
        assert!(
            !explore
                .permissions
                .get("git")
                .is_some_and(|level| level.eq_ignore_ascii_case("deny")),
            "explore must not deny git outright any more"
        );
        assert!(
            !pool.requires_isolation("explore", &[]),
            "a read-only git agent must not be classified as mutating"
        );
    }

    #[tokio::test]
    async fn read_only_agents_do_not_demand_a_worktree() {
        // The exact regression: every one of these denied every mutating tool
        // and still demanded isolation, so every read-only subagent failed with
        // `isolation_unavailable`.
        let pool = SubAgentPool::new_with_store(
            &Config::default(),
            Arc::new(TokioMutex::new(TaskStore::new())),
            crate::agent::builtins::generated_builtin_agents(),
            ProviderRegistry::new(),
            Arc::new(SessionStore::new(test_pool().await)),
            None,
        )
        .await;
        for name in ["explore", "plan", "research", "verifier"] {
            assert!(
                !pool.requires_isolation(name, &[]),
                "{name} is a read-only agent and must not require isolation"
            );
        }
    }

    #[tokio::test]
    async fn a_git_write_agent_still_requires_isolation() {
        let mut build = Agent {
            git_read_only: false,
            capability: crate::agent::AgentCapability::Full,
            name: "build".into(),
            description: "writer".into(),
            mode: crate::agent::definition::AgentMode::Primary,
            ..Agent::default()
        };
        build.permissions.insert("git".into(), "allow".into());
        let pool = SubAgentPool::new_with_store(
            &Config::default(),
            Arc::new(TokioMutex::new(TaskStore::new())),
            vec![build],
            ProviderRegistry::new(),
            Arc::new(SessionStore::new(test_pool().await)),
            None,
        )
        .await;
        assert!(
            pool.requires_isolation("build", &[]),
            "git write authority must still demand isolation"
        );
    }
}

/// The containment-only fence is never substituted for a
/// run that holds a managed checkout.
///
/// The containment-only fence can never take the writer permit, so using it
/// for a managed checkout lets a nested child write into the shared checkout
/// while a group sibling holds the permit. The run's durable record is the
/// authority on whether the run holds one.
#[cfg(test)]
mod writer_fence_tests {
    use super::*;
    use codegg_core::agent_run::{
        AgentRunBudget, AgentRunStore, InMemoryAgentRunStore, NewAgentRun, NewAgentTask,
    };
    use codegg_core::identity::{
        AgentRunId, AgentTaskId, ProjectId, RepositoryId, WorkspaceId, WorktreeId,
    };

    fn request(run_id: Option<AgentRunId>, parent_run_id: Option<AgentRunId>) -> SubAgentRequest {
        SubAgentRequest {
            task_id: 1,
            child_instance_id: String::new(),
            originating_turn_id: None,
            prompt: "test".into(),
            agent: "build".into(),
            parent_id: Some("root-a".into()),
            parent_run_id,
            run_id,
            denied_tools: Vec::new(),
            allowed_paths: Vec::new(),
            description: "task-1".into(),
            depth: 0,
            max_tool_calls: None,
            max_wall_clock_secs: None,
            parent_model: None,
            workspace_root: None,
            remote_execution: None,
            default_working_directory: None,
            workspace_id: None,
            workspace_locks: None,
            parent_sandbox_profile: None,
            parent_approval_mode: None,
            sandbox_profile: None,
            process_admission: None,
            writer_fence: None,
            execution_audit: None,
        }
    }

    /// A durable run store holding one run, optionally placed on a managed
    /// checkout.
    async fn store_with_run(managed: bool) -> (Arc<dyn AgentRunStore>, AgentRunId) {
        let runs: Arc<dyn AgentRunStore> = Arc::new(InMemoryAgentRunStore::new());
        let run_id = AgentRunId::new();
        let workspace_id = WorkspaceId::new();
        let task = NewAgentTask {
            task_id: AgentTaskId::new(),
            parent_task_id: None,
            originating_session_id: "session-c009".into(),
            originating_turn_id: None,
            project_id: ProjectId::new(),
            repository_id: Some(RepositoryId::new()),
            workspace_id: workspace_id.clone(),
            requested_agent: "build".into(),
            delegation_key: format!("delegation-{}", uuid::Uuid::new_v4().simple()),
            request_fingerprint: "fingerprint-c009".into(),
            description: "c009 managed checkout probe".into(),
        };
        let run = NewAgentRun {
            run_id: run_id.clone(),
            parent_run_id: None,
            depth: 1,
            workspace_id,
            agent_name: "build".into(),
            agent_digest: None,
            provider: "test".into(),
            model: "test".into(),
            authority_digest: "authority-c009".into(),
            budget: AgentRunBudget::default(),
            shared_scratch: Vec::new(),
        };
        runs.create_or_get(task, run)
            .await
            .expect("create the durable run");
        if managed {
            runs.attach_worktree(&run_id, WorktreeId::new())
                .await
                .expect("place the run on a managed checkout");
        }
        (runs, run_id)
    }

    #[tokio::test]
    async fn a_run_on_a_managed_checkout_is_never_downgraded_to_containment_only() {
        let (runs, run_id) = store_with_run(true).await;
        assert!(
            request_holds_managed_checkout(
                Some(runs.clone()),
                &request(Some(run_id.clone()), None)
            )
            .await,
            "a run bound to a worktree holds a managed checkout"
        );
        assert!(
            request_holds_managed_checkout(Some(runs), &request(None, Some(run_id))).await,
            "a nested dispatch inherits its parent's managed checkout"
        );
    }

    #[tokio::test]
    async fn a_run_with_no_managed_checkout_keeps_the_containment_only_fallback() {
        let (runs, run_id) = store_with_run(false).await;
        assert!(
            !request_holds_managed_checkout(Some(runs), &request(Some(run_id), None)).await,
            "a run with no worktree holds no managed checkout"
        );
        assert!(
            !request_holds_managed_checkout(None, &request(None, None)).await,
            "a dispatch with no durable run holds no managed checkout"
        );
    }

    /// A delegated child is
    /// judged by its **own** durable record, not by its parent's.
    ///
    /// A delegated child of an isolated (mutating) parent holds no checkout
    /// of its own — the parent's checkout is the parent's — so reading the
    /// parent's checkout as the child's would refuse the ordinary "a mutating
    /// agent spawns a read-only explorer" pattern, for a run that can never
    /// write. The probe answers a question about *this* run, and this run's
    /// record is the only one that answers it.
    #[tokio::test]
    async fn a_delegated_child_is_judged_by_its_own_record_not_its_parents() {
        let runs: Arc<dyn AgentRunStore> = Arc::new(InMemoryAgentRunStore::new());
        let (parent_run_id, child_run_id) = (AgentRunId::new(), AgentRunId::new());
        for (index, run_id) in [parent_run_id.clone(), child_run_id.clone()]
            .into_iter()
            .enumerate()
        {
            let workspace_id = WorkspaceId::new();
            let task = NewAgentTask {
                task_id: AgentTaskId::new(),
                parent_task_id: None,
                originating_session_id: "session-c009-child".into(),
                originating_turn_id: None,
                project_id: ProjectId::new(),
                repository_id: Some(RepositoryId::new()),
                workspace_id: workspace_id.clone(),
                requested_agent: "build".into(),
                delegation_key: format!("delegation-child-{index}"),
                request_fingerprint: format!("fingerprint-child-{index}"),
                description: "c009 delegated child probe".into(),
            };
            let run = NewAgentRun {
                run_id,
                parent_run_id: None,
                depth: 1,
                workspace_id,
                agent_name: "build".into(),
                agent_digest: None,
                provider: "test".into(),
                model: "test".into(),
                authority_digest: format!("authority-child-{index}"),
                budget: AgentRunBudget::default(),
                shared_scratch: Vec::new(),
            };
            runs.create_or_get(task, run)
                .await
                .expect("create the durable run");
        }
        // Only the parent is placed on a managed checkout.
        runs.attach_worktree(&parent_run_id, WorktreeId::new())
            .await
            .expect("place the parent on a managed checkout");

        assert!(
            !request_holds_managed_checkout(
                Some(runs.clone()),
                &request(Some(child_run_id.clone()), Some(parent_run_id.clone()))
            )
            .await,
            "the child's own record is authoritative: a delegated child of a \
             managed parent holds no managed checkout of its own"
        );
        assert!(
            request_holds_managed_checkout(Some(runs), &request(Some(parent_run_id), None)).await,
            "the parent still holds a managed checkout"
        );
    }
}

#[cfg(test)]
mod prompt_ledger_tests {
    use super::*;
    use crate::agent::provider_turn::ProviderTurnAdapter;
    use crate::provider::{ChatRequest, ContentPart, Message};
    use std::str::FromStr;
    use std::time::Duration;

    async fn delegated_ledger_pool() -> SqlitePool {
        let name = format!("worker_prompt_ledger_{}", uuid::Uuid::new_v4().simple());
        let options = sqlx::sqlite::SqliteConnectOptions::from_str(&format!(
            "file:{name}?mode=memory&cache=shared"
        ))
        .expect("valid sqlite options")
        .create_if_missing(true)
        .busy_timeout(Duration::from_secs(10));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect in-memory sqlite");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrations run inside the helper");
        pool
    }

    fn compiled_delegated_prompt() -> crate::agent::prompt::CompiledPrompt {
        let agent = crate::agent::builtins::generated_builtin_agents()
            .into_iter()
            .find(|agent| agent.name == "build")
            .expect("the build agent is a built-in");
        let config = Config::default();
        let model_profile =
            crate::model_profile::ModelProfileResolver::new(&config).resolve("delegated-model");
        let adapter = crate::model_profile::resolve_adapter(None, "delegated-model");
        crate::agent::prompt::PromptCompiler::compile(crate::agent::prompt::PromptCompilerInput {
            subject: crate::agent::prompt::PromptSubject::Delegated,
            agent: &agent,
            model_profile: &model_profile,
            config: &config,
            tools: &["read".to_string(), "write".to_string()],
            skills: &[],
            agents: std::slice::from_ref(&agent),
            is_plan_mode: false,
            snapshot: None,
            pin: None,
            execution: None,
            adapter_fingerprint: Some(&adapter.fingerprint),
            runtime_blocks: &[],
        })
    }

    fn delegated_ledger_request(compiled: &crate::agent::prompt::CompiledPrompt) -> ChatRequest {
        ChatRequest {
            messages: vec![Message::User {
                content: vec![ContentPart::Text {
                    text: "inspect the delegated tree".to_string().into(),
                }],
            }],
            model: "delegated-model".to_string(),
            tools: None,
            system: Some(compiled.text.clone()),
            temperature: None,
            top_p: None,
            max_tokens: None,
            response_format: None,
            thinking_budget: None,
            reasoning_effort: None,
            context: Default::default(),
        }
    }

    fn delegated_loop_with_ledger(pool: SqlitePool, workspace: &std::path::Path) -> AgentLoop {
        AgentLoop::new(
            Vec::new(),
            Box::new(crate::research::tests::StubProvider),
            PermissionChecker::new(None, None),
            ToolRegistry::default(),
            Config::default(),
            None,
            Some(pool),
            Arc::new(crate::context::InMemoryArtifactStore::new()),
            workspace.to_path_buf(),
            "delegated-child-ledger".to_string(),
            None,
            None,
        )
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_delegated_childs_dispatched_prompt_records_its_section_digests() {
        let compiled = compiled_delegated_prompt();
        let digests = crate::agent::prompt::section_digests(&compiled.blocks);
        assert!(
            digests.contains_key("harness_contract"),
            "the delegated prompt has a harness contract section to attribute"
        );
        let pool = delegated_ledger_pool().await;
        let workspace = tempfile::tempdir().expect("ledger workspace");
        let mut child = delegated_loop_with_ledger(pool.clone(), workspace.path());
        assert_eq!(
            child.prompt_section_digests(),
            None,
            "a fresh child loop carries no section identity until the compiled prompt records it"
        );
        child.set_prompt_section_digests(digests.clone());
        let mut request = delegated_ledger_request(&compiled);
        let events =
            ProviderTurnAdapter::receive_with_retry_context(&mut child, &mut request, None)
                .await
                .expect("the delegated attempt completes");
        assert!(events.is_empty(), "the stub provider streams no events");
        let rows = crate::session::request_ledger::TurnRequestLedgerStore::new(pool)
            .turn_attempts("delegated-child-ledger", 1)
            .await
            .expect("read the delegated turn");
        assert_eq!(rows.len(), 1, "the delegated attempt wrote its request row");
        assert_eq!(
            rows[0].section_digests.as_ref(),
            Some(&digests),
            "the row carries the compiled delegated prompt's section digests"
        );
        assert_eq!(
            rows[0].system_digest,
            crate::context::tool_hash::system_prompt_digest(&request),
            "the section map belongs to the system prompt the child actually dispatched"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn host_prepared_research_ledger_is_recorded_in_the_child_system_transcript() {
        let agents = crate::agent::builtins::generated_builtin_agents();
        let agent = agents
            .iter()
            .find(|agent| agent.name == "research")
            .expect("research agent is built in");
        let config = Config::default();
        let model_profile =
            crate::model_profile::ModelProfileResolver::new(&config).resolve("delegated-model");
        let adapter = crate::model_profile::resolve_adapter(None, "delegated-model");
        let prepared = crate::agent::specialized_runtime::PreparedSpecializedRuntime::Research {
            plan: crate::research::runtime::build_plan(
                crate::research::runtime::RuntimeResearchRequest {
                    question: "question".into(),
                    scope: None,
                },
            ),
            ledger: crate::agent::specialized_runtime::ResearchEvidenceLedger {
                limitations: vec!["source backend unavailable".into()],
                ..Default::default()
            },
        };
        let runtime_blocks = crate::agent::specialized_runtime::prompt_blocks(&prepared);
        let compiled = crate::agent::prompt::PromptCompiler::compile(
            crate::agent::prompt::PromptCompilerInput {
                subject: crate::agent::prompt::PromptSubject::Delegated,
                agent,
                model_profile: &model_profile,
                config: &config,
                tools: &[],
                skills: &[],
                agents: &agents,
                is_plan_mode: false,
                snapshot: None,
                pin: None,
                execution: None,
                adapter_fingerprint: Some(&adapter.fingerprint),
                runtime_blocks: &runtime_blocks,
            },
        );
        let store: Arc<dyn AgentRunTranscriptStore> =
            Arc::new(codegg_core::agent_run_transcript::InMemoryAgentRunTranscriptStore::new());
        let run_id = codegg_core::identity::AgentRunId::new();
        capture_transcript(
            Some(&store),
            Some(&run_id),
            TranscriptRole::Internal,
            TranscriptKind::ModelMessage,
            &compiled.text,
        )
        .await;
        let page = store
            .read(
                &run_id,
                0,
                codegg_core::agent_run_transcript::MAX_TRANSCRIPT_READ_LIMIT,
            )
            .await
            .expect("read the captured system message");
        let codegg_core::agent_run_transcript::AgentRunTranscriptRead::Present(page) = page else {
            panic!("captured prompt transcript exists");
        };
        assert_eq!(page.entries.len(), 1);
        assert!(page.entries[0]
            .redacted_body
            .contains("The host supplies this ledger"));
        assert!(page.entries[0]
            .redacted_body
            .contains("source backend unavailable"));
    }
}
#[cfg(test)]
mod remote_execution_tests {
    use super::*;
    use std::path::Path;
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    use codegg_node_protocol::{
        AttachResult, CancelResult, ErrorClass, InvocationRefParams, InvocationState, InvokeParams,
        InvokeResult, IsolationFacts, IsolationProfile, NodeError, RemoteToolDescriptor,
    };
    use serde_json::{json, Value};

    use crate::core::remote_execution::{coordinator_template_execution, RemoteExecutionBinding};
    use crate::model_profile::types::TaskStatePolicy;
    use crate::remote::{NodeClientError, RemoteFailureCode, RemoteNodeConnection};
    use crate::tool::factory::{
        build_session_tool_registry_with_run_store_root, SessionToolContext,
    };
    use crate::tool::remote::registry_remote_tool_descriptors;

    struct WorkerRemoteNode {
        root: String,
        block_invoke: bool,
        requests: StdMutex<Vec<(String, Value)>>,
        invoke_started: tokio::sync::Notify,
        cancel_seen: tokio::sync::Notify,
    }

    impl WorkerRemoteNode {
        fn new(root: &str, block_invoke: bool) -> Arc<Self> {
            Arc::new(Self {
                root: root.to_owned(),
                block_invoke,
                requests: StdMutex::new(Vec::new()),
                invoke_started: tokio::sync::Notify::new(),
                cancel_seen: tokio::sync::Notify::new(),
            })
        }

        fn requests(&self) -> Vec<(String, Value)> {
            self.requests.lock().expect("requests lock").clone()
        }

        fn invoke_params(&self) -> Vec<InvokeParams> {
            self.requests()
                .into_iter()
                .filter(|(method, _)| method == "invoke")
                .map(|(_, params)| serde_json::from_value(params).expect("invoke params decode"))
                .collect()
        }

        fn cancel_params(&self) -> Vec<InvocationRefParams> {
            self.requests()
                .into_iter()
                .filter(|(method, _)| method == "cancel")
                .map(|(_, params)| serde_json::from_value(params).expect("cancel params decode"))
                .collect()
        }
    }

    #[async_trait::async_trait]
    impl RemoteNodeConnection for WorkerRemoteNode {
        async fn request(
            &self,
            method: &str,
            params: Value,
            _timeout: Duration,
        ) -> Result<Value, NodeClientError> {
            self.requests
                .lock()
                .expect("requests lock")
                .push((method.to_owned(), params.clone()));
            match method {
                "invoke" => {
                    let invoke: InvokeParams = serde_json::from_value(params)
                        .map_err(|_| NodeClientError::InvalidResponse)?;
                    if invoke.root != self.root {
                        let result = InvokeResult::failed(
                            &invoke.invocation_id,
                            NodeError::new(ErrorClass::AttachmentNotFound, "unknown attachment"),
                        );
                        return Ok(serde_json::to_value(result).expect("serialize invoke"));
                    }
                    self.invoke_started.notify_one();
                    if self.block_invoke {
                        self.cancel_seen.notified().await;
                        let result = InvokeResult::cancelled(
                            &invoke.invocation_id,
                            "cancelled by coordinator",
                        );
                        return Ok(serde_json::to_value(result).expect("serialize invoke"));
                    }
                    let result = InvokeResult::completed(
                        &invoke.invocation_id,
                        "REMOTE_ONLY_CONTENT".to_owned(),
                        false,
                        None,
                    );
                    Ok(serde_json::to_value(result).expect("serialize invoke"))
                }
                "cancel" => {
                    let _cancel: InvocationRefParams = serde_json::from_value(params)
                        .map_err(|_| NodeClientError::InvalidResponse)?;
                    self.cancel_seen.notify_one();
                    let result = CancelResult {
                        acknowledged: true,
                        state: Some(InvocationState::Cancelled),
                    };
                    Ok(serde_json::to_value(result).expect("serialize cancel"))
                }
                _ => Err(NodeClientError::Closed(RemoteFailureCode::TransportFailure)),
            }
        }

        async fn wait_closed(&self) -> RemoteFailureCode {
            RemoteFailureCode::TransportFailure
        }

        async fn shutdown(&self) {}
    }

    #[derive(Clone)]
    struct WorkerScriptedProvider {
        responses: Arc<StdMutex<std::collections::VecDeque<Vec<crate::provider::ChatEvent>>>>,
        requests: Arc<StdMutex<Vec<crate::provider::ChatRequest>>>,
    }

    impl WorkerScriptedProvider {
        fn new(responses: Vec<Vec<crate::provider::ChatEvent>>) -> Self {
            Self {
                responses: Arc::new(StdMutex::new(responses.into())),
                requests: Arc::new(StdMutex::new(Vec::new())),
            }
        }

        fn request_log(&self) -> Arc<StdMutex<Vec<crate::provider::ChatRequest>>> {
            Arc::clone(&self.requests)
        }
    }

    #[async_trait::async_trait]
    impl crate::provider::Provider for WorkerScriptedProvider {
        fn id(&self) -> &str {
            "scripted"
        }

        fn name(&self) -> &str {
            "Scripted Worker Provider"
        }

        fn clone_box(&self) -> Box<dyn crate::provider::Provider> {
            Box::new(self.clone())
        }

        async fn stream(
            &self,
            request: &crate::provider::ChatRequest,
        ) -> Result<crate::provider::EventStream, crate::provider::ProviderError> {
            self.requests
                .lock()
                .expect("requests lock")
                .push(request.clone());
            let events = self
                .responses
                .lock()
                .expect("responses lock")
                .pop_front()
                .unwrap_or_else(|| {
                    vec![crate::provider::ChatEvent::Finish {
                        stop_reason: "stop".to_string().into(),
                        usage: crate::provider::TokenUsage::default(),
                    }]
                });
            let stream = futures_util::stream::iter(
                events
                    .into_iter()
                    .map(Ok::<_, crate::provider::ProviderError>),
            );
            Ok(Box::pin(stream))
        }

        async fn models(
            &self,
        ) -> Result<Vec<crate::provider::ModelInfo>, crate::provider::ProviderError> {
            Ok(vec![crate::provider::ModelInfo {
                id: "model".to_string(),
                reasoning_capability: None,
                name: "Model".to_string(),
                provider: "scripted".to_string(),
                context_window: 4096,
                max_output_tokens: Some(2048),
                supports_tools: true,
                supports_vision: false,
                variants: vec![],
            }])
        }
    }

    async fn worker_test_pool() -> SqlitePool {
        use std::str::FromStr;
        let name = format!("worker_remote_{}", uuid::Uuid::new_v4().simple());
        let options = sqlx::sqlite::SqliteConnectOptions::from_str(&format!(
            "file:{name}?mode=memory&cache=shared"
        ))
        .expect("valid sqlite options")
        .create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect in-memory sqlite");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrate schema");
        pool
    }

    fn worker_config() -> Config {
        let mut config = Config::default();
        config.search = Some(crate::config::schema::SearchConfig {
            backend: Some(crate::config::schema::SearchBackendConfig::Disabled),
            ..Default::default()
        });
        config
    }

    fn node_descriptors(config: &Config, node_dir: &Path) -> Vec<RemoteToolDescriptor> {
        let execution = coordinator_template_execution(
            &codegg_core::workspace::WorkspaceId::new(),
            "remote-worker-node-template",
            node_dir.to_path_buf(),
            CancellationToken::new(),
        );
        let (registry, _artifact_store) = build_session_tool_registry_with_run_store_root(
            config,
            None,
            "remote-worker-node-template",
            None,
            TaskStatePolicy::default(),
            Some("scripted/model".to_owned()),
            execution,
            SessionToolContext {
                working_directory: Some(node_dir.to_path_buf()),
                sandbox_profile: Some(codegg_core::approval::SandboxProfile::WorkspaceWrite),
                ..Default::default()
            },
            Some(node_dir.join("runs")),
        );
        registry_remote_tool_descriptors(&registry)
    }

    fn remote_binding(
        root: &str,
        node: &Arc<WorkerRemoteNode>,
        descriptors: Vec<RemoteToolDescriptor>,
    ) -> Arc<RemoteExecutionBinding> {
        let connection: Arc<dyn RemoteNodeConnection> = node.clone();
        let attachment = crate::tool::remote::RemoteAttachment::from_attach_result(
            "rh_worker",
            connection,
            AttachResult {
                canonical_root: root.to_owned(),
                working_directory: root.to_owned(),
                tool_count: descriptors.len(),
                requested_isolation: IsolationProfile::WorkspaceWrite,
                obtained_isolation: IsolationFacts {
                    backend: "none".to_owned(),
                    abi: None,
                    guarantees: Vec::new(),
                    limits: Vec::new(),
                },
                tools: descriptors,
            },
        )
        .expect("attachment");
        Arc::new(
            RemoteExecutionBinding::from_attachment(
                codegg_core::workspace::WorkspaceId::new(),
                codegg_core::workspace::RemoteHostRef::parse("rh_worker").expect("host ref"),
                codegg_core::workspace::TargetRoot::new(root).expect("target root"),
                attachment,
            )
            .expect("binding"),
        )
    }

    fn remote_agent(runtime_kind: Option<crate::agent::AgentRuntimeKind>) -> Agent {
        let mut agent = Agent {
            name: "remote-test".to_string(),
            description: "remote test agent".to_string(),
            model: Some("scripted/model".to_string()),
            system_prompt: Some("You are a remote test agent.".to_string()),
            runtime_kind,
            ..Agent::default()
        };
        agent
            .permissions
            .insert("read".to_string(), "allow".to_string());
        agent
    }

    fn remote_request(
        binding: Arc<RemoteExecutionBinding>,
        agent: &str,
        task_id: u64,
    ) -> SubAgentRequest {
        SubAgentRequest {
            task_id,
            child_instance_id: String::new(),
            originating_turn_id: None,
            run_id: None,
            prompt: "read the remote file".to_string(),
            agent: agent.to_string(),
            parent_id: Some("remote-parent-session".to_string()),
            parent_run_id: None,
            denied_tools: Vec::new(),
            allowed_paths: Vec::new(),
            description: "remote child".to_string(),
            depth: 0,
            max_tool_calls: None,
            max_wall_clock_secs: None,
            parent_model: None,
            workspace_root: None,
            remote_execution: Some(binding),
            default_working_directory: None,
            workspace_id: None,
            workspace_locks: None,
            parent_sandbox_profile: None,
            parent_approval_mode: None,
            sandbox_profile: None,
            process_admission: None,
            writer_fence: None,
            execution_audit: None,
        }
    }

    async fn remote_subagent_pool(config: &Config, agent: &Agent) -> Arc<SubAgentPool> {
        let session_store = Arc::new(SessionStore::new(worker_test_pool().await));
        Arc::new(
            SubAgentPool::new_with_store(
                config,
                Arc::new(TokioMutex::new(TaskStore::new())),
                vec![agent.clone()],
                ProviderRegistry::new(),
                session_store,
                None,
            )
            .await,
        )
    }

    fn tool_call_events() -> Vec<Vec<crate::provider::ChatEvent>> {
        use crate::provider::{ChatEvent, ToolCall};
        vec![
            vec![
                ChatEvent::ToolCall(ToolCall {
                    id: "call-remote-read".to_string().into(),
                    name: "read".to_string().into(),
                    arguments: json!({"path": "remote.txt"}),
                }),
                ChatEvent::Finish {
                    stop_reason: "tool_calls".to_string().into(),
                    usage: crate::provider::TokenUsage::default(),
                },
            ],
            vec![
                ChatEvent::TextDelta("remote child done".to_string().into()),
                ChatEvent::Finish {
                    stop_reason: "stop".to_string().into(),
                    usage: crate::provider::TokenUsage::default(),
                },
            ],
        ]
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_subagent_executes_on_node_without_touching_local_paths() {
        let _scratch = crate::scratch::isolated_scratch_root("worker-remote-read");
        let config = worker_config();
        let node_dir = tempfile::tempdir().expect("node dir");
        let local_dir = tempfile::tempdir().expect("local dir");
        std::fs::write(local_dir.path().join("remote.txt"), "LOCAL_ONLY_CONTENT")
            .expect("local fixture");
        let root = format!(
            "/nonexistent-codegg-worker-read-{}",
            uuid::Uuid::new_v4().simple()
        );
        let node = WorkerRemoteNode::new(&root, false);
        let descriptors = node_descriptors(&config, node_dir.path());
        let binding = remote_binding(&root, &node, descriptors);
        let agent = remote_agent(None);
        let provider = WorkerScriptedProvider::new(tool_call_events());
        let request_log = provider.request_log();
        let mut provider_registry = ProviderRegistry::new();
        provider_registry.register(provider);
        let pool = remote_subagent_pool(&config, &agent).await;
        let session_store = Arc::new(SessionStore::new(worker_test_pool().await));
        let request = remote_request(Arc::clone(&binding), "remote-test", 71);
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let outcome = tokio::time::timeout(
            Duration::from_secs(30),
            execute_agent_task(
                &request,
                "remote-parent-session",
                Arc::new(vec![agent]),
                Arc::new(provider_registry),
                Arc::new(config),
                session_store,
                None,
                Arc::clone(&pool),
                cancel_tx,
                cancel_rx,
                false,
                CancellationToken::new(),
            ),
        )
        .await
        .expect("remote child completes within the timeout");
        let (output, report, _validation, _artifacts, peer_fenced) =
            outcome.expect("remote child must succeed");
        assert_eq!(output, "remote child done");
        assert!(report.is_none());
        assert!(!peer_fenced);

        let invokes = node.invoke_params();
        assert_eq!(
            invokes.len(),
            1,
            "the read must be dispatched once to the node"
        );
        assert_eq!(invokes[0].root, root);
        assert_eq!(invokes[0].tool, "read");
        assert_eq!(invokes[0].arguments, json!({"path": "remote.txt"}));
        assert!(
            codegg_node_protocol::validate_invocation_id(&invokes[0].invocation_id).is_ok(),
            "invocation id must be valid, got {}",
            invokes[0].invocation_id
        );
        assert!(
            node.cancel_params().is_empty(),
            "a completed remote read must not send a cancel"
        );

        let requests = request_log.lock().expect("request log").clone();
        assert_eq!(requests.len(), 2, "the loop needs a tool result turn");
        let tool_contents: Vec<String> = requests[1]
            .messages
            .iter()
            .filter_map(|message| match message {
                crate::provider::Message::Tool { content, .. } => Some(content.as_ref().clone()),
                _ => None,
            })
            .collect();
        assert_eq!(tool_contents.len(), 1);
        assert!(
            tool_contents[0].contains("REMOTE_ONLY_CONTENT"),
            "the provider must receive the node's tool output, got {:?}",
            tool_contents[0]
        );
        assert!(
            !tool_contents[0].contains("LOCAL_ONLY_CONTENT"),
            "the coordinator's local file must never satisfy a remote read"
        );
        assert_eq!(
            std::fs::read_to_string(local_dir.path().join("remote.txt")).expect("local fixture"),
            "LOCAL_ONLY_CONTENT",
            "the local fixture must remain untouched"
        );
        assert!(
            !Path::new(&root).exists(),
            "the remote root must never be created as a local path"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_subagent_cancellation_cancels_the_node_invocation() {
        let _scratch = crate::scratch::isolated_scratch_root("worker-remote-cancel");
        let config = worker_config();
        let node_dir = tempfile::tempdir().expect("node dir");
        let root = format!(
            "/nonexistent-codegg-worker-cancel-{}",
            uuid::Uuid::new_v4().simple()
        );
        let node = WorkerRemoteNode::new(&root, true);
        let descriptors = node_descriptors(&config, node_dir.path());
        let binding = remote_binding(&root, &node, descriptors);
        let agent = remote_agent(None);
        let provider = WorkerScriptedProvider::new(tool_call_events());
        let request_log = provider.request_log();
        let mut provider_registry = ProviderRegistry::new();
        provider_registry.register(provider);
        let pool = remote_subagent_pool(&config, &agent).await;
        let session_store = Arc::new(SessionStore::new(worker_test_pool().await));
        let request = remote_request(binding, "remote-test", 72);
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let cancel_watch = cancel_tx.clone();
        let node_for_invoke = Arc::clone(&node);
        let handle = tokio::spawn(async move {
            execute_agent_task(
                &request,
                "remote-parent-session",
                Arc::new(vec![agent]),
                Arc::new(provider_registry),
                Arc::new(config),
                session_store,
                None,
                pool,
                cancel_tx,
                cancel_rx,
                false,
                CancellationToken::new(),
            )
            .await
        });

        tokio::time::timeout(
            Duration::from_secs(10),
            node_for_invoke.invoke_started.notified(),
        )
        .await
        .expect("the node invocation must start");
        cancel_watch.send_replace(true);
        let outcome = tokio::time::timeout(Duration::from_secs(20), handle)
            .await
            .expect("cancelled child finishes within the timeout")
            .expect("child task joins");
        assert!(
            outcome.is_err(),
            "a cancelled remote child must not report success"
        );
        let invokes = node.invoke_params();
        assert_eq!(invokes.len(), 1);
        let cancels = node.cancel_params();
        assert_eq!(
            cancels.len(),
            1,
            "cancellation must send exactly one cancel to the node"
        );
        assert_eq!(
            cancels[0].invocation_id, invokes[0].invocation_id,
            "cancel must name the in-flight node invocation"
        );
        assert_eq!(cancels[0].root, root);
        let requests = request_log.lock().expect("request log").clone();
        assert_eq!(
            requests.len(),
            1,
            "cancellation must stop before the next provider turn"
        );
        assert!(
            !Path::new(&root).exists(),
            "the remote root must never be created as a local path"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_subagent_request_with_a_local_workspace_root_is_refused() {
        let _scratch = crate::scratch::isolated_scratch_root("worker-remote-refuse-root");
        let config = worker_config();
        let node_dir = tempfile::tempdir().expect("node dir");
        let local_dir = tempfile::tempdir().expect("local dir");
        let root = format!(
            "/nonexistent-codegg-worker-refuse-{}",
            uuid::Uuid::new_v4().simple()
        );
        let node = WorkerRemoteNode::new(&root, false);
        let descriptors = node_descriptors(&config, node_dir.path());
        let binding = remote_binding(&root, &node, descriptors);
        let agent = remote_agent(None);
        let pool = remote_subagent_pool(&config, &agent).await;
        let session_store = Arc::new(SessionStore::new(worker_test_pool().await));
        let mut request = remote_request(binding, "remote-test", 73);
        request.workspace_root = Some(local_dir.path().to_path_buf());
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let error = execute_agent_task(
            &request,
            "remote-parent-session",
            Arc::new(vec![agent]),
            Arc::new(ProviderRegistry::new()),
            Arc::new(config),
            session_store,
            None,
            pool,
            cancel_tx,
            cancel_rx,
            false,
            CancellationToken::new(),
        )
        .await
        .expect_err("remote child with a local workspace root must be refused");
        assert!(
            error
                .to_string()
                .contains("remote subagent request must not carry a local workspace root"),
            "unexpected refusal: {error}"
        );
        assert!(node.requests().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn specialized_agent_is_refused_on_a_remote_host_before_provider_entry() {
        let _scratch = crate::scratch::isolated_scratch_root("worker-remote-specialized");
        let config = worker_config();
        let node_dir = tempfile::tempdir().expect("node dir");
        let root = format!(
            "/nonexistent-codegg-worker-specialized-{}",
            uuid::Uuid::new_v4().simple()
        );
        let node = WorkerRemoteNode::new(&root, false);
        let descriptors = node_descriptors(&config, node_dir.path());
        let binding = remote_binding(&root, &node, descriptors);
        let agent = remote_agent(Some(crate::agent::AgentRuntimeKind::Research));
        let pool = remote_subagent_pool(&config, &agent).await;
        let session_store = Arc::new(SessionStore::new(worker_test_pool().await));
        let request = remote_request(binding, "remote-test", 74);
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let error = execute_agent_task(
            &request,
            "remote-parent-session",
            Arc::new(vec![agent]),
            Arc::new(ProviderRegistry::new()),
            Arc::new(config),
            session_store,
            None,
            pool,
            cancel_tx,
            cancel_rx,
            false,
            CancellationToken::new(),
        )
        .await
        .expect_err("specialized remote child must be refused");
        assert!(
            error.to_string().contains(
                "specialized agents require a local workspace and cannot run on a remote host"
            ),
            "unexpected refusal: {error}"
        );
        assert!(node.requests().is_empty());
    }
}
