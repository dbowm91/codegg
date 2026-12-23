//! The global `JobScheduler`.
//!
//! The scheduler records admission before spawning, holds resource permits through
//! executor completion and result persistence, releases queue/admission locks before
//! awaiting execution, and never retries after an executor starts.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use codegg_core::agent_run::{AgentRunStore, AgentRunTerminalOutcome};
use codegg_core::jobs::{
    AttemptCompletion, AttemptId, AttemptState, CancelReason, DaemonGeneration,
    ExecutionSubjectDisposition, ExecutionSubjectProvenance, ExecutionSubjectSealKind,
    ExecutionSubjectUnavailableReason, ExecutionTarget, FailureClass, JobErrorRecord, JobId,
    JobRecord, JobState, JobStore, JobStoreError,
};
use codegg_core::workspace::WorkspaceId;
use codegg_core::workspace_services::WorkspaceServiceRegistry;
use futures_util::FutureExt;
use parking_lot::RwLock as ParkingRwLock;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::scheduler::admission::{AdmissionController, AdmissionDecision};
use crate::scheduler::config::ResolvedSchedulerConfig;
use crate::scheduler::events::{SchedulerEvent, WokeReason};
use crate::scheduler::executor::{
    ExecutorCompletion, ExecutorKind, ExecutorMetrics, ExecutorStatus, JobExecutionContext,
    JobExecutor, JobProgressSink,
};
use crate::scheduler::fair_queue::FairJobQueue;
use crate::scheduler::permit::PermitDimensions;
use crate::scheduler::snapshot::ExecutorHealthSnapshot;
use crate::scheduler::snapshot::{SchedulerSnapshot, SnapshotCounts};
use crate::scheduler::types::QueueEntry;
use crate::scheduler::types::QueueRemovalReason;

const EXECUTOR_CLEANUP_GRACE: Duration = Duration::from_secs(5);
const SHUTDOWN_CLEANUP_GRACE: Duration = Duration::from_secs(5);
/// Durable-state backstop for terminal transitions that publish no signal.
const COMPLETION_RECHECK_INTERVAL: Duration = Duration::from_millis(250);

/// Signals with live receivers are not evicted.
const COMPLETION_SIGNAL_CAPACITY: usize = 1024;

#[derive(Debug, Clone, Copy)]
pub struct SchedulerWake {
    pub reason: WokeReason,
    pub at: Instant,
}

impl SchedulerWake {
    pub fn new(reason: WokeReason) -> Self {
        Self {
            reason,
            at: Instant::now(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerShutdownMode {
    /// Finish admitted work until the deadline; cancel the rest.
    DrainQueuedUntil(Duration),
    /// Stop dispatch and cancel queued and running attempts.
    StopAcceptingAndCancelQueued,
    ImmediateInterrupt,
}

#[derive(Debug)]
pub struct RunningAttempt {
    pub job_id: JobId,
    pub attempt_id: AttemptId,
    pub workspace_id: WorkspaceId,
    pub started_at: Instant,
    pub cancellation: CancellationToken,
}

struct CompletionCache {
    entries: HashMap<JobId, (u64, ExecutorCompletion)>,
    order: BTreeMap<u64, JobId>,
}

impl CompletionCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn insert(&mut self, job_id: JobId, seq: u64, completion: ExecutorCompletion) {
        if let Some((old_seq, _)) = self.entries.get(&job_id) {
            self.order.remove(old_seq);
        }
        self.entries.insert(job_id.clone(), (seq, completion));
        self.order.insert(seq, job_id);

        while self.entries.len() > 1024 {
            if let Some((old_seq, oldest_job_id)) = self.order.pop_first() {
                if self
                    .entries
                    .get(&oldest_job_id)
                    .is_some_and(|(seq, _)| *seq == old_seq)
                {
                    self.entries.remove(&oldest_job_id);
                }
            }
        }
    }
}

/// Per-job signals wake all waiters for that job without consuming unrelated wakes.
struct CompletionSignals {
    entries: HashMap<JobId, watch::Sender<u64>>,
    order: BTreeMap<u64, JobId>,
    seq: u64,
    capacity: usize,
}

impl CompletionSignals {
    fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            seq: 0,
            capacity: capacity.max(1),
        }
    }

    fn subscribe(&mut self, job_id: &JobId) -> watch::Receiver<u64> {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        let sender = self.entries.entry(job_id.clone()).or_insert_with(|| {
            let (tx, _rx) = watch::channel(0u64);
            self.order.insert(seq, job_id.clone());
            tx
        });
        sender.subscribe()
    }

    /// Wake current waiters; cached completion covers callers that subscribe later.
    fn advance(&mut self, job_id: &JobId) {
        if let Some(sender) = self.entries.get(job_id) {
            sender.send_modify(|generation| *generation = generation.wrapping_add(1));
        }
    }

    /// Evict oldest entries without live receivers; pinned entries retain eviction order.
    fn evict_over_capacity(&mut self) {
        if self.entries.len() <= self.capacity {
            return;
        }
        let mut excess = self.entries.len() - self.capacity;
        let candidates: Vec<u64> = self
            .order
            .iter()
            .filter(|(_, job_id)| {
                self.entries
                    .get(job_id)
                    .is_some_and(|sender| sender.receiver_count() == 0)
            })
            .map(|(seq, _)| *seq)
            .take(excess)
            .collect();
        for seq in candidates {
            if let Some(job_id) = self.order.remove(&seq) {
                self.entries.remove(&job_id);
                excess = excess.saturating_sub(1);
            }
        }
    }
}

pub struct JobScheduler {
    store: Arc<dyn JobStore>,
    workspaces: Arc<WorkspaceServiceRegistry>,
    executors: Arc<AsyncMutex<crate::scheduler::executor::ExecutorRegistry>>,
    admission: Arc<AdmissionController>,
    queue: Arc<AsyncMutex<FairJobQueue>>,
    dispatch: AsyncMutex<()>,
    running: Arc<AsyncMutex<HashMap<AttemptId, RunningAttempt>>>,
    running_tasks: Arc<AsyncMutex<HashMap<AttemptId, JoinHandle<()>>>>,
    /// Bounded completion projections; durable job/attempt state remains authoritative.
    completions: Arc<AsyncMutex<CompletionCache>>,
    completions_seq: Arc<AtomicU64>,
    /// Per-job signals isolate completion wakeups from the run-loop `Notify`.
    completion_signals: Arc<AsyncMutex<CompletionSignals>>,
    running_per_workspace: Arc<AsyncMutex<HashMap<WorkspaceId, usize>>>,
    ready_counts: Arc<AsyncMutex<BTreeMap<String, usize>>>,
    job_kind_counts: Arc<AsyncMutex<BTreeMap<String, usize>>>,
    running_total: Arc<AtomicU64>,
    /// Process admission shared with daemon checkout reservations.
    process_admission:
        ParkingRwLock<Option<Arc<codegg_core::process_admission::ProcessAdmissionService>>>,
    admission_blocks: Arc<AtomicU64>,
    admission_block_reasons: Arc<AsyncMutex<BTreeMap<String, u64>>>,
    admission_impossible: Arc<AtomicU64>,
    queue_overflows: Arc<AtomicU64>,
    oldest_queued_age_secs: Arc<AsyncMutex<Option<u64>>>,
    /// Coalesced run-loop wake; completion waiters use per-job signals.
    notify: Arc<Notify>,
    shutdown: CancellationToken,
    config: Arc<ResolvedSchedulerConfig>,
    daemon_generation: DaemonGeneration,
    event_tx: Arc<AsyncMutex<Option<mpsc::Sender<SchedulerEvent>>>>,
    /// Delegated-run state synchronized on cancellation and generation recovery.
    agent_runs: Arc<AsyncMutex<Option<Arc<dyn AgentRunStore>>>>,
    /// Daemon-injected bounded audit emitter; terminal audits follow durable transitions.
    audit_emitter:
        Arc<AsyncMutex<Option<codegg_core::audit_instrumentation::ExecutionAuditEmitter>>>,
    /// Daemon-injected terminal notice service for subscribed background jobs.
    job_notifications:
        Arc<AsyncMutex<Option<std::sync::Arc<super::job_notifications::JobNotificationService>>>>,
}

impl JobScheduler {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<dyn JobStore>,
        workspaces: Arc<WorkspaceServiceRegistry>,
        config: ResolvedSchedulerConfig,
        daemon_generation: DaemonGeneration,
    ) -> Arc<Self> {
        let admission = Arc::new(AdmissionController::new(config.clone()));
        let queue = Arc::new(AsyncMutex::new(FairJobQueue::new(config.clone())));
        let running = Arc::new(AsyncMutex::new(HashMap::new()));
        let running_tasks = Arc::new(AsyncMutex::new(HashMap::new()));
        let running_per_workspace = Arc::new(AsyncMutex::new(HashMap::new()));
        let ready_counts = Arc::new(AsyncMutex::new(BTreeMap::new()));
        let job_kind_counts = Arc::new(AsyncMutex::new(BTreeMap::new()));
        let oldest_queued_age_secs = Arc::new(AsyncMutex::new(None));
        let event_tx = Arc::new(AsyncMutex::new(None));
        Arc::new(Self {
            store,
            workspaces,
            executors: Arc::new(AsyncMutex::new(
                crate::scheduler::executor::ExecutorRegistry::new(),
            )),
            admission,
            queue,
            dispatch: AsyncMutex::new(()),
            running,
            running_tasks,
            completions: Arc::new(AsyncMutex::new(CompletionCache::new())),
            completions_seq: Arc::new(AtomicU64::new(0)),
            completion_signals: Arc::new(AsyncMutex::new(CompletionSignals::new(
                COMPLETION_SIGNAL_CAPACITY,
            ))),
            running_per_workspace,
            ready_counts,
            job_kind_counts,
            running_total: Arc::new(AtomicU64::new(0)),
            process_admission: ParkingRwLock::new(None),
            admission_blocks: Arc::new(AtomicU64::new(0)),
            admission_block_reasons: Arc::new(AsyncMutex::new(BTreeMap::new())),
            admission_impossible: Arc::new(AtomicU64::new(0)),
            queue_overflows: Arc::new(AtomicU64::new(0)),
            oldest_queued_age_secs,
            notify: Arc::new(Notify::new()),
            shutdown: CancellationToken::new(),
            config: Arc::new(config),
            daemon_generation,
            event_tx,
            agent_runs: Arc::new(AsyncMutex::new(None)),
            audit_emitter: Arc::new(AsyncMutex::new(None)),
            job_notifications: Arc::new(AsyncMutex::new(None)),
        })
    }

    pub async fn set_audit_emitter(
        &self,
        emitter: codegg_core::audit_instrumentation::ExecutionAuditEmitter,
    ) {
        *self.audit_emitter.lock().await = Some(emitter);
    }

    pub async fn audit_emitter_snapshot(
        &self,
    ) -> Option<codegg_core::audit_instrumentation::ExecutionAuditEmitter> {
        self.audit_emitter.lock().await.clone()
    }

    pub async fn set_job_notification_service(
        &self,
        service: std::sync::Arc<super::job_notifications::JobNotificationService>,
    ) {
        *self.job_notifications.lock().await = Some(service);
    }

    /// Inject process admission so executors can recheck reservations before spawning.
    pub fn set_process_admission(
        &self,
        service: std::sync::Arc<codegg_core::process_admission::ProcessAdmissionService>,
    ) {
        *self.process_admission.write() = Some(service);
    }

    pub fn set_job_notification_service_sync(
        &self,
        service: std::sync::Arc<super::job_notifications::JobNotificationService>,
    ) {
        match self.job_notifications.try_lock() {
            Ok(mut slot) => {
                *slot = Some(service);
            }
            Err(_) => {
                tracing::warn!(
                    "scheduler notification-service install contended during construction; retrying via blocking task"
                );
                let slot = self.job_notifications.clone();
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        *slot.lock().await = Some(service);
                    });
                }
            }
        }
    }

    pub async fn job_notification_service_snapshot(
        &self,
    ) -> Option<std::sync::Arc<super::job_notifications::JobNotificationService>> {
        self.job_notifications.lock().await.clone()
    }

    /// Backfill bounded terminal notices after late subscriptions; failures are best-effort.
    pub async fn recover_missing_terminal_notices(
        &self,
    ) -> Result<usize, super::job_notifications::JobNotificationError> {
        let Some(service) = self.job_notifications.lock().await.clone() else {
            return Ok(0);
        };
        service.recover_from_store(&self.store).await
    }

    /// Notify only subscribed background jobs; insertion failure never reruns the job.
    async fn notify_job_terminal(
        &self,
        terminal_job: &JobRecord,
        summary: &str,
        run_id: Option<&str>,
    ) {
        let Some(service) = self.job_notifications.lock().await.clone() else {
            return;
        };
        match service.record_terminal(terminal_job, summary, run_id).await {
            Ok(Some(_)) | Ok(None) => {}
            Err(e) => {
                tracing::warn!(
                    job_id = %terminal_job.job_id,
                    error = %e,
                    "job terminal notice persistence failed; next-turn recovery will retry"
                );
            }
        }
    }

    pub async fn configure_agent_run_store(&self, store: Arc<dyn AgentRunStore>) {
        *self.agent_runs.lock().await = Some(store);
    }

    pub fn configure_agent_run_store_sync(
        &self,
        store: Arc<dyn AgentRunStore>,
    ) -> Result<(), JobSchedulerError> {
        let mut guard = self
            .agent_runs
            .try_lock()
            .map_err(|_| JobSchedulerError::Internal("agent-run store is busy".into()))?;
        *guard = Some(store);
        Ok(())
    }

    pub fn config(&self) -> &ResolvedSchedulerConfig {
        &self.config
    }

    pub fn admission(&self) -> &Arc<AdmissionController> {
        &self.admission
    }

    pub fn store(&self) -> &Arc<dyn JobStore> {
        &self.store
    }

    pub fn workspaces(&self) -> &Arc<WorkspaceServiceRegistry> {
        &self.workspaces
    }

    pub fn daemon_generation(&self) -> &DaemonGeneration {
        &self.daemon_generation
    }

    /// Disabled schedulers are introspection-only, not an execution bypass.
    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn is_mandatory(&self) -> bool {
        matches!(
            self.config.rollout,
            crate::scheduler::config::SchedulerRolloutMode::Mandatory
        )
    }

    pub async fn set_event_sink(&self, tx: mpsc::Sender<SchedulerEvent>) {
        let mut g = self.event_tx.lock().await;
        *g = Some(tx);
    }

    pub fn set_event_sink_blocking(&self, tx: mpsc::Sender<SchedulerEvent>) -> bool {
        if let Ok(mut g) = self.event_tx.try_lock() {
            *g = Some(tx);
            true
        } else {
            false
        }
    }

    pub async fn register_executor(
        &self,
        exec: Arc<dyn JobExecutor>,
    ) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
        let mut g = self.executors.lock().await;
        g.register(exec)
    }

    pub async fn register_executors_blocking(
        &self,
        execs: Vec<Arc<dyn JobExecutor>>,
    ) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
        let mut g = self.executors.lock().await;
        for exec in execs {
            g.register(exec)?;
        }
        Ok(())
    }

    pub fn register_executor_sync(
        &self,
        exec: Arc<dyn JobExecutor>,
    ) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
        let mut g = self
            .executors
            .try_lock()
            .map_err(|_| crate::scheduler::executor::ExecutorRegistryError::Busy)?;
        g.register(exec)
    }

    pub fn register_default_executors_sync(
        &self,
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
    ) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
        self.register_default_executors_sync_with_agent_runs(subagent_pool, None)
    }

    pub fn register_default_executors_sync_with_agent_runs(
        &self,
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
        agent_runs: Option<Arc<dyn codegg_core::agent_run::AgentRunStore>>,
    ) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
        self.register_default_executors_sync_with_agent_runs_and_control(
            subagent_pool,
            agent_runs,
            None,
        )
    }

    pub fn register_default_executors_sync_with_agent_runs_and_control(
        &self,
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
        agent_runs: Option<Arc<dyn codegg_core::agent_run::AgentRunStore>>,
        run_control: Option<Arc<crate::agent::run_control::RunControlService>>,
    ) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
        self.register_default_executors_sync_with_agent_runs_and_control_and_worktree(
            subagent_pool,
            agent_runs,
            run_control,
            None,
            None,
        )
    }

    pub fn register_default_executors_sync_with_agent_runs_and_control_and_worktree(
        &self,
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
        agent_runs: Option<Arc<dyn codegg_core::agent_run::AgentRunStore>>,
        run_control: Option<Arc<crate::agent::run_control::RunControlService>>,
        worktree_service: Option<Arc<codegg_core::worktree_service::WorktreeService>>,
        authority: Option<crate::scheduler::executors::SubagentAuthority>,
    ) -> Result<(), crate::scheduler::executor::ExecutorRegistryError> {
        use crate::scheduler::executors::{
            AgentTurnExecutor, ManagedArgvExecutor, PythonJobExecutor, SubagentJobExecutor,
            TestJobExecutor,
        };
        let mut registry = crate::scheduler::executor::ExecutorRegistry::new();
        registry.register(Arc::new(TestJobExecutor::new(
            None,
            Some(Arc::new(crate::test_runner::BusEventSink)),
        )))?;
        // Build/Lint/Format share one executor kind.
        registry.register(Arc::new(ManagedArgvExecutor::new("managed_argv")))?;
        registry.register(Arc::new(AgentTurnExecutor))?;
        // Python executor resolves the workspace RunStore from its execution context.
        registry.register(Arc::new(PythonJobExecutor::new(None)))?;
        if let Some(pool) = subagent_pool {
            let executor = match agent_runs {
                Some(store) => match worktree_service {
                    Some(worktree_service) => {
                        SubagentJobExecutor::new_with_agent_runs_and_control_and_worktree(
                            pool,
                            store,
                            run_control,
                            worktree_service,
                        )
                    }
                    None => SubagentJobExecutor::new_with_agent_runs_and_control(
                        pool,
                        store,
                        run_control,
                    ),
                },
                None => SubagentJobExecutor::new(pool),
            };
            let executor = match authority {
                Some(authority) => executor.with_authority(authority),
                None => executor,
            };
            registry.register(Arc::new(executor))?;
        }
        let kinds = registry.kinds();
        let execs: Vec<Arc<dyn JobExecutor>> =
            kinds.into_iter().filter_map(|k| registry.get(k)).collect();
        let mut g = self
            .executors
            .try_lock()
            .map_err(|_| crate::scheduler::executor::ExecutorRegistryError::Busy)?;
        for exec in execs {
            g.register(exec)?;
        }
        Ok(())
    }

    pub async fn executor_kinds(&self) -> Vec<ExecutorKind> {
        let g = self.executors.lock().await;
        g.kinds()
    }

    pub fn executor_kinds_sync(&self) -> Vec<ExecutorKind> {
        match self.executors.try_lock() {
            Ok(g) => g.kinds(),
            Err(_) => Vec::new(),
        }
    }

    pub fn wake(&self, reason: WokeReason) {
        self.notify.notify_one();
        let tx_clone = {
            let event_tx = self.event_tx.clone();
            let reason_clone = reason;
            tokio::spawn(async move {
                let result = std::panic::AssertUnwindSafe(async move {
                    let g = event_tx.lock().await;
                    if let Some(tx) = g.as_ref() {
                        if let Err(error) = tx
                            .send(SchedulerEvent::SchedulerWoke {
                                reason: reason_clone,
                            })
                            .await
                        {
                            tracing::debug!(?error, "scheduler wake event receiver is unavailable");
                        }
                    }
                })
                .catch_unwind()
                .await;
                if let Err(e) = result {
                    tracing::error!(panic = ?e, "scheduler wake event task panicked");
                }
            })
        };
        drop(tx_clone);
    }

    /// Wake all waiters for one job, independently of the run-loop wake.
    async fn signal_job(&self, job_id: &JobId) {
        let mut signals = self.completion_signals.lock().await;
        signals.advance(job_id);
        signals.evict_over_capacity();
    }

    /// Internal enqueue seam only; production submissions must use `JobSubmissionService::submit`.
    pub async fn submit(
        &self,
        spec: codegg_core::jobs::NewJob,
    ) -> Result<JobRecord, JobSchedulerError> {
        if !self.is_enabled() {
            return Err(JobSchedulerError::SchedulerDisabled);
        }
        let job = self.store.create_job(spec).await?;
        self.enqueue_existing(job.clone()).await?;
        Ok(job)
    }

    pub async fn enqueue_existing(&self, job: JobRecord) -> Result<(), JobSchedulerError> {
        if !self.is_enabled() {
            return Err(JobSchedulerError::SchedulerDisabled);
        }
        if !matches!(job.state, JobState::Queued) {
            return Err(JobSchedulerError::Internal(format!(
                "cannot enqueue job {} in state {:?}",
                job.job_id, job.state
            )));
        }
        self.wake(WokeReason::JobEnqueued);
        Ok(())
    }

    /// Wait for completion without executing in the caller task.
    pub async fn wait_for_completion(
        &self,
        job_id: &JobId,
        wait_timeout: Duration,
    ) -> Result<ExecutorCompletion, JobSchedulerError> {
        let deadline = Instant::now() + wait_timeout;
        // Subscribe before reading the cache to close the completion race.
        let mut completion_signal = {
            let mut signals = self.completion_signals.lock().await;
            signals.subscribe(job_id)
        };
        let mut signal_open = true;
        loop {
            if let Some(completion) = self
                .completions
                .lock()
                .await
                .entries
                .get(job_id)
                .map(|(_, c)| c)
                .cloned()
            {
                return Ok(completion);
            }
            if let Some(job) = self.store.get_job(job_id).await? {
                if job.state.is_terminal() {
                    let status = match job.state {
                        JobState::Completed => ExecutorStatus::Completed,
                        JobState::Cancelled => ExecutorStatus::Cancelled,
                        JobState::TimedOut => ExecutorStatus::TimedOut,
                        JobState::Interrupted => ExecutorStatus::Interrupted,
                        _ => ExecutorStatus::Failed,
                    };
                    return Ok(ExecutorCompletion {
                        status,
                        summary: format!(
                            "result summary unavailable: {}",
                            job.cancel_reason
                                .clone()
                                .unwrap_or_else(|| format!("job finished in {:?}", job.state))
                        ),
                        run_id: None,
                        metrics: ExecutorMetrics::default(),
                    });
                }
            } else {
                return Err(JobSchedulerError::Internal(format!(
                    "job {} disappeared while waiting",
                    job_id
                )));
            }
            if Instant::now() >= deadline {
                return Err(JobSchedulerError::Internal(format!(
                    "timed out waiting for job {}",
                    job_id
                )));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            // Each job's signal wakes its waiters without affecting other jobs.
            // Durable polling catches terminal transitions that publish no signal.
            let tick = tokio::time::sleep(remaining.min(COMPLETION_RECHECK_INTERVAL));
            tokio::pin!(tick);
            if signal_open {
                tokio::select! {
                    changed = completion_signal.changed() => {
                        if changed.is_err() {
                            signal_open = false;
                        }
                    }
                    _ = &mut tick => {}
                }
            } else {
                (&mut tick).await;
            }
            if Instant::now() >= deadline {
                return Err(JobSchedulerError::Internal(format!(
                    "timed out waiting for job {}",
                    job_id
                )));
            }
        }
    }

    pub async fn reconcile(&self) -> Result<ReconcileReport, JobSchedulerError> {
        let mut added = 0;
        let mut removed = 0;
        let mut duplicates = 0;
        let limit = self.config.queue.claim_batch;

        let query = codegg_core::jobs::store::JobStoreQuery {
            states: vec![JobState::Queued],
            workspace_id: None,
            kinds: vec![],
            limit: Some(limit as u32),
            session_id: None,
        };
        let durable = self.store.list_job_records(query).await?;
        let durable_ids: std::collections::HashSet<JobId> =
            durable.iter().map(|j| j.job_id.clone()).collect();

        let dependency_ids: std::collections::HashSet<JobId> = durable
            .iter()
            .flat_map(|job| job.depends_on.iter().cloned())
            .collect();
        let dependency_states: std::collections::HashMap<JobId, JobState> = self
            .store
            .get_jobs(&dependency_ids.into_iter().collect::<Vec<_>>())
            .await?
            .into_iter()
            .map(|job| (job.job_id, job.state))
            .collect();

        for job in durable {
            if !job_eligible(&job, &dependency_states) {
                continue;
            }
            let entry = QueueEntry::from_job(&job);
            let mut q = self.queue.lock().await;
            match q.insert(entry) {
                Ok(Some(_)) => duplicates += 1,
                Ok(None) => added += 1,
                Err(_) => {
                    self.queue_overflows.fetch_add(1, Ordering::SeqCst);
                }
            }
        }

        // Confirm entries outside the bounded page with direct reads before eviction.
        let candidates: Vec<JobId> = {
            let q = self.queue.lock().await;
            let mut v = Vec::new();
            for queue in q.lanes().values() {
                for lane in queue.lanes.values() {
                    for e in &lane.entries {
                        if !durable_ids.contains(&e.job_id) {
                            v.push(e.job_id.clone());
                        }
                    }
                }
            }
            v
        };
        let queued_ids: std::collections::HashSet<JobId> = self
            .store
            .get_jobs(&candidates)
            .await?
            .into_iter()
            .filter(|job| matches!(job.state, JobState::Queued))
            .map(|job| job.job_id)
            .collect();
        let to_remove: Vec<JobId> = candidates
            .into_iter()
            .filter(|job_id| !queued_ids.contains(job_id))
            .collect();
        {
            let mut q = self.queue.lock().await;
            for id in to_remove {
                if q.remove(&id, QueueRemovalReason::Dropped).is_some() {
                    removed += 1;
                }
            }
        }

        // Keep queue and statistics lock acquisition separate.
        let queue_snapshot = {
            let mut q = self.queue.lock().await;
            let now = Utc::now();
            q.recompute_aging(now);
            q.lanes()
                .iter()
                .map(|(class, lane_q)| {
                    let oldest = lane_q
                        .lanes
                        .values()
                        .flat_map(|lane| lane.entries.iter())
                        .map(|e| {
                            now.signed_duration_since(e.submitted_at)
                                .num_seconds()
                                .max(0) as u64
                        })
                        .max();
                    (format!("{:?}", class), lane_q.total(), oldest)
                })
                .collect::<Vec<_>>()
        };
        let oldest = queue_snapshot.iter().filter_map(|(_, _, age)| *age).max();
        let ready_counts = queue_snapshot
            .into_iter()
            .filter_map(|(class, total, _)| (total > 0).then_some((class, total)))
            .collect::<BTreeMap<_, _>>();
        *self.oldest_queued_age_secs.lock().await = oldest;
        *self.ready_counts.lock().await = ready_counts;

        match self
            .store
            .count_jobs_by_kind_state(&[JobState::Queued, JobState::Running])
            .await
        {
            Ok(counts) => *self.job_kind_counts.lock().await = counts,
            Err(e) => {
                tracing::debug!("reconcile: job-kind listing failed: {e}");
            }
        }

        if let Err(e) = self.cleanup_python_source_orphans().await {
            tracing::debug!("python source orphan cleanup failed: {e}");
        }

        Ok(ReconcileReport {
            added,
            removed,
            duplicates,
        })
    }

    pub fn spawn_run(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let me = Arc::clone(self);
        tokio::spawn(async move { me.run().await })
    }

    async fn cleanup_python_source_orphans(&self) -> Result<(), JobSchedulerError> {
        use codegg_core::jobs::JobKind;

        // Retain sources for interrupted jobs because recovery can requeue them.
        let query = codegg_core::jobs::store::JobStoreQuery {
            states: JobState::non_terminal_states(),
            workspace_id: None,
            kinds: vec![JobKind::Python],
            limit: Some(1000),
            session_id: None,
        };
        let jobs = self.store.list_job_records(query).await?;

        let mut workspace_digests: std::collections::HashMap<
            WorkspaceId,
            std::collections::HashSet<String>,
        > = std::collections::HashMap::new();
        for job in &jobs {
            if let codegg_core::jobs::JobPayload::Python {
                source_hash: Some(hash),
                ..
            } = &job.payload
            {
                workspace_digests
                    .entry(job.workspace_id.clone())
                    .or_default()
                    .insert(hash.clone());
            }
        }

        for (workspace_id, digests) in &workspace_digests {
            let Some(workspace) = self.workspaces.workspaces().resolve(workspace_id).await else {
                tracing::debug!(%workspace_id, "skipping orphan cleanup for unknown workspace");
                continue;
            };
            let active: Vec<String> = digests.iter().map(|s| s.to_string()).collect();
            let removed = tokio::task::spawn_blocking({
                let root = workspace.canonical_root.clone();
                move || {
                    let active_refs: Vec<&str> = active.iter().map(|s| s.as_str()).collect();
                    crate::python_script::source_store::PythonSourceStore::cleanup_stale(
                        &root,
                        &active_refs,
                    )
                }
            })
            .await
            .unwrap_or(0);
            if removed > 0 {
                tracing::info!(
                    %workspace_id,
                    root = %workspace.canonical_root.display(),
                    "python source orphan cleanup: removed {removed} files"
                );
            }
        }

        Ok(())
    }

    pub async fn run(self: Arc<Self>) {
        let reconcile_interval = Duration::from_millis(self.config.reconcile_interval_ms);
        loop {
            tokio::select! {
                _ = self.shutdown.cancelled() => {
                    break;
                }
                _ = tokio::time::sleep(reconcile_interval) => {
                }
                _ = self.notify.notified() => {
                }
            }
            if let Err(e) = self.clone().reconcile().await {
                tracing::warn!("scheduler reconcile failed: {e}");
            }
            self.clone().admit_and_dispatch_batch().await;
        }
    }

    pub async fn admit_and_dispatch_batch(self: Arc<Self>) -> usize {
        let _dispatch = self.dispatch.lock().await;
        if self.shutdown.is_cancelled() {
            return 0;
        }
        let mut dispatched = 0;
        let max_batch = 4usize; // bounded; the loop above will run again
                                // Skip a blocked head so unrelated workspaces can make progress.
        for _ in 0..(max_batch * 2) {
            if dispatched >= max_batch || self.shutdown.is_cancelled() {
                break;
            }
            match self.clone().try_dispatch_next().await {
                Ok(true) => dispatched += 1,
                Ok(false) => continue,
                Err(e) => {
                    tracing::debug!("scheduler dispatch error: {e}");
                    break;
                }
            }
        }
        dispatched
    }

    async fn try_dispatch_next(self: Arc<Self>) -> Result<bool, JobSchedulerError> {
        let entry = {
            let mut q = self.queue.lock().await;
            match q.select_next() {
                Some(outcome) => outcome.entry,
                None => return Ok(false),
            }
        };
        let Some(job) = self.store.get_job(&entry.job_id).await? else {
            return Ok(false);
        };
        if !matches!(job.state, JobState::Queued) {
            return Ok(false);
        }

        let dims = build_permit_dimensions(&job);

        let permit = match Arc::clone(&self.admission).try_admit_arc(&dims) {
            AdmissionDecision::Admitted(p) => p,
            AdmissionDecision::TemporarilyBlocked(reason) => {
                self.admission_blocks.fetch_add(1, Ordering::SeqCst);
                let diagnostic = reason.safe_diagnostic();
                {
                    let label = format!("{:?}", diagnostic);
                    let mut reasons = self.admission_block_reasons.lock().await;
                    *reasons.entry(label).or_insert(0) += 1;
                }
                self.emit_event(SchedulerEvent::AdmissionBlocked {
                    job_id: job.job_id.to_string(),
                    reason: diagnostic,
                })
                .await;
                let mut q = self.queue.lock().await;
                if let Err(error) = q.insert(entry) {
                    tracing::error!(
                        job_id = %job.job_id,
                        %error,
                        "scheduler failed to requeue an admission-blocked job"
                    );
                    return Err(JobSchedulerError::Internal(format!(
                        "failed to requeue admission-blocked job {}: {error}",
                        job.job_id
                    )));
                }
                return Ok(false);
            }
            AdmissionDecision::Impossible(reason) => {
                self.admission_impossible.fetch_add(1, Ordering::SeqCst);
                self.mark_unschedulable(&job, &format!("{:?}", reason))
                    .await?;
                return Ok(false);
            }
        };

        let lease = match self.workspaces.acquire(&job.workspace_id).await {
            Ok(l) => l,
            Err(e) => {
                drop(permit);
                tracing::warn!(
                    "scheduler: workspace lease failed for {}: {e}",
                    job.workspace_id
                );
                let mut q = self.queue.lock().await;
                if let Err(error) = q.insert(entry) {
                    tracing::error!(
                        job_id = %job.job_id,
                        %error,
                        "scheduler failed to requeue a job after workspace lease failure"
                    );
                    return Err(JobSchedulerError::Internal(format!(
                        "failed to requeue job {} after workspace lease failure: {error}",
                        job.job_id
                    )));
                }
                return Ok(false);
            }
        };

        // Validate the executor before creating an attempt.
        let exec = {
            let g = self.executors.lock().await;
            g.for_job(&job)
        };
        let Some(exec) = exec else {
            drop(permit);
            drop(lease);
            self.mark_unschedulable(&job, "no executor registered for job kind")
                .await?;
            return Ok(true);
        };
        if !exec.supports(job.kind) {
            drop(permit);
            drop(lease);
            self.mark_unschedulable(&job, "registered executor does not support job kind")
                .await?;
            return Ok(true);
        }
        if let Err(error) = exec.validate(&job) {
            drop(permit);
            drop(lease);
            self.mark_unschedulable(&job, &error.to_string()).await?;
            return Ok(true);
        }

        let attempt = self
            .store
            .begin_attempt(&job.job_id, &self.daemon_generation)
            .await?;

        let cancellation = CancellationToken::new();
        let mut ctx = JobExecutionContext {
            job: job.clone(),
            attempt_id: attempt.attempt_id.clone(),
            daemon_generation: self.daemon_generation.clone(),
            workspace_id: job.workspace_id.clone(),
            workspace_root: lease.path_policy().canonical_root.clone(),
            run_store: Some(lease.run_store()),
            subject_store: Some(self.store.clone()),
            source_subject_started: None,
            cancellation: cancellation.clone(),
            progress: Arc::new(DurableProgressSink {
                store: self.store.clone(),
                attempt_id: attempt.attempt_id.clone(),
            }),
            resources: permit,
            process_admission: self.process_admission.read().clone(),
        };

        // Capture workspace provenance before executor side effects.
        let (captured_subject, capture_reason) =
            crate::execution_subject_capture::capture_attempt_revision(
                &ctx.workspace_root,
                &ctx.workspace_id,
            )
            .await;
        let start_provenance = ExecutionSubjectProvenance {
            schema_version: 1,
            captured: captured_subject.clone(),
            sealed: None,
            disposition: ExecutionSubjectDisposition::Started,
            seal_kind: if matches!(&job.target, ExecutionTarget::Local) {
                ExecutionSubjectSealKind::LiveExecutionEnd
            } else {
                ExecutionSubjectSealKind::SnapshotMaterialized
            },
            unavailable_reason: capture_reason,
            materialization: None,
        };
        if let Err(error) = self
            .store
            .set_attempt_source_subject_started(&attempt.attempt_id, &start_provenance)
            .await
        {
            return Err(self
                .interrupt_failed_admission(
                    &job.job_id,
                    &attempt.attempt_id,
                    "persist source subject",
                    error,
                )
                .await);
        }
        ctx.source_subject_started = Some(start_provenance.clone());

        let execution_timeout = job
            .deadline
            .map(|deadline| (deadline - Utc::now()).to_std().unwrap_or(Duration::ZERO))
            .or(job.timeout);

        if let Err(error) = self
            .store
            .set_attempt_executor(&attempt.attempt_id, exec.kind().as_str())
            .await
        {
            return Err(self
                .interrupt_failed_admission(
                    &job.job_id,
                    &attempt.attempt_id,
                    "persist executor identity",
                    error,
                )
                .await);
        }

        // Persist the Running attempt and register it before exposing the executor.
        if let Err(error) = self.store.mark_attempt_running(&attempt.attempt_id).await {
            return Err(self
                .interrupt_failed_admission(
                    &job.job_id,
                    &attempt.attempt_id,
                    "mark attempt running",
                    error,
                )
                .await);
        }

        // Register before spawn to close the admitted-before-spawn cancellation window.
        let cancel_token = cancellation;
        {
            let mut running = self.running.lock().await;
            running.insert(
                attempt.attempt_id.clone(),
                RunningAttempt {
                    job_id: job.job_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    workspace_id: job.workspace_id.clone(),
                    started_at: Instant::now(),
                    cancellation: cancel_token.clone(),
                },
            );
        }
        // A cancellation request can arrive after `begin_attempt` but
        // before the running-map insertion. Re-read durable state now that
        // request_cancel can see the running attempt, and propagate any
        // already-recorded request before the executor task is spawned.
        let current = match self.store.get_job(&job.job_id).await {
            Ok(current) => current,
            Err(error) => {
                return Err(self
                    .interrupt_failed_admission(
                        &job.job_id,
                        &attempt.attempt_id,
                        "re-read cancellation state",
                        error,
                    )
                    .await);
            }
        };
        if current.is_some_and(|current| current.cancel_requested_at.is_some()) {
            cancel_token.cancel();
        }
        // Update per-workspace running counter.
        {
            let mut rpw = self.running_per_workspace.lock().await;
            *rpw.entry(job.workspace_id.clone()).or_insert(0) += 1;
        }
        self.running_total.fetch_add(1, Ordering::SeqCst);

        self.emit_event(SchedulerEvent::JobAdmitted {
            job_id: job.job_id.to_string(),
            attempt_id: attempt.attempt_id.clone(),
            run_id: None,
        })
        .await;

        // Coarse running status, emitted after admission when the job holds its permit.
        self.emit_event(SchedulerEvent::JobStatus {
            job_id: job.job_id.to_string(),
            attempt_id: attempt.attempt_id.clone(),
            phase: "running".to_string(),
        })
        .await;
        crate::bus::global::GlobalEventBus::publish(
            crate::bus::events::AppEvent::JobStatusObserved {
                session_id: job.session_id.clone().unwrap_or_default(),
                turn_id: job.turn_id.clone(),
                job_id: job.job_id.to_string(),
                kind: job.kind.as_str().to_string(),
                phase: "running".to_string(),
            },
        );

        // Dispatch via the already-validated executor; record completion.
        let me = self.clone();
        let attempt_id = attempt.attempt_id.clone();
        let job_id_for_task = job.job_id.clone();
        let workspace_id_for_task = job.workspace_id.clone();
        let lease_for_task = lease;
        let executor_kind = exec.kind();
        let executor_stats = {
            let executors = self.executors.lock().await;
            executors.stats(executor_kind)
        };
        if let Some(stats) = &executor_stats {
            stats.total_invocations.fetch_add(1, Ordering::Relaxed);
        }
        let running_tasks = self.running_tasks.clone();
        let task_attempt_id = attempt_id.clone();
        let audit_emitter_for_task = self.audit_emitter.lock().await.clone();
        let job_notifications_for_task = self.job_notifications.lock().await.clone();
        let job_for_task = job.clone();
        let subject_start_for_task = start_provenance.clone();
        let subject_root_for_task = ctx.workspace_root.clone();
        let subject_workspace_for_task = ctx.workspace_id.clone();
        let subject_target_for_task = job.target.clone();
        {
            let executor = Arc::clone(&exec);
            let store = self.store.clone();
            let running = self.running.clone();
            let running_total = self.running_total.clone();
            let rpw = self.running_per_workspace.clone();
            let completions = self.completions.clone();
            let completions_seq = self.completions_seq.clone();
            let event_tx = self.event_tx.clone();
            let executor_stats = executor_stats.clone();
            let task = tokio::spawn(async move {
                let completion = if ctx.cancellation.is_cancelled() {
                    ExecutorCompletion {
                        status: ExecutorStatus::Cancelled,
                        summary: "cancelled before executor start".into(),
                        run_id: None,
                        metrics: Default::default(),
                    }
                } else if let Err(error) = ctx.validate_runtime() {
                    ExecutorCompletion {
                        status: ExecutorStatus::Failed,
                        summary: error.to_string(),
                        run_id: None,
                        metrics: Default::default(),
                    }
                } else {
                    let mut execution = Box::pin(executor.execute(ctx));
                    match execution_timeout {
                        Some(timeout) => {
                            match tokio::time::timeout(timeout, execution.as_mut()).await {
                                Ok(completion) => completion,
                                Err(_) => {
                                    cancel_token.cancel();
                                    match tokio::time::timeout(
                                        EXECUTOR_CLEANUP_GRACE,
                                        execution.as_mut(),
                                    )
                                    .await
                                    {
                                        Ok(mut completion) => {
                                            completion.status = ExecutorStatus::TimedOut;
                                            completion
                                        }
                                        Err(_) => ExecutorCompletion {
                                            status: ExecutorStatus::TimedOut,
                                            summary: "scheduler execution deadline exceeded; executor cleanup did not finish"
                                                .into(),
                                            run_id: None,
                                            metrics: Default::default(),
                                        },
                                    }
                                }
                            }
                        }
                        None => execution.await,
                    }
                };
                let subject_end = if matches!(&subject_target_for_task, ExecutionTarget::Local) {
                    // Seal through the same v2 helper so an Eggplan-digest
                    // change between start and seal surfaces as Drifted.
                    crate::execution_subject_capture::capture_attempt_revision(
                        &subject_root_for_task,
                        &subject_workspace_for_task,
                    )
                    .await
                    .0
                } else {
                    None
                };
                let source_subject = if matches!(&subject_target_for_task, ExecutionTarget::Local) {
                    match (&subject_start_for_task.captured, &subject_end) {
                        (Some(start), Some(end)) if start == end => ExecutionSubjectProvenance {
                            schema_version: 1,
                            captured: Some(start.clone()),
                            sealed: Some(end.clone()),
                            disposition: ExecutionSubjectDisposition::Stable,
                            seal_kind: ExecutionSubjectSealKind::LiveExecutionEnd,
                            unavailable_reason: None,
                            materialization: None,
                        },
                        (Some(start), Some(end)) => ExecutionSubjectProvenance {
                            schema_version: 1,
                            captured: Some(start.clone()),
                            sealed: Some(end.clone()),
                            disposition: ExecutionSubjectDisposition::Drifted,
                            seal_kind: ExecutionSubjectSealKind::LiveExecutionEnd,
                            unavailable_reason: None,
                            materialization: None,
                        },
                        _ => ExecutionSubjectProvenance {
                            schema_version: 1,
                            captured: subject_start_for_task.captured.clone(),
                            sealed: None,
                            disposition: ExecutionSubjectDisposition::Unavailable,
                            seal_kind: ExecutionSubjectSealKind::LiveExecutionEnd,
                            unavailable_reason: subject_start_for_task
                                .unavailable_reason
                                .or(Some(ExecutionSubjectUnavailableReason::CaptureFailed)),
                            materialization: None,
                        },
                    }
                } else {
                    store
                        .list_attempts(&job_id_for_task)
                        .await
                        .ok()
                        .and_then(|attempts| {
                            attempts.into_iter().find(|a| a.attempt_id == attempt_id)
                        })
                        .and_then(|a| a.source_subject)
                        .filter(|p| p.disposition != ExecutionSubjectDisposition::Started)
                        .unwrap_or_else(|| ExecutionSubjectProvenance {
                            schema_version: 1,
                            captured: subject_start_for_task.captured.clone(),
                            sealed: None,
                            disposition: ExecutionSubjectDisposition::Unavailable,
                            seal_kind: ExecutionSubjectSealKind::SnapshotMaterialized,
                            unavailable_reason: Some(
                                ExecutionSubjectUnavailableReason::CaptureFailed,
                            ),
                            materialization: None,
                        })
                };
                if source_subject.disposition == ExecutionSubjectDisposition::Started {
                    tracing::error!(job_id = %job_id_for_task, attempt_id = %attempt_id, "executor returned without sealing materialized source subject");
                } else if let Ok(attempts) = store.list_attempts(&job_id_for_task).await {
                    let already_sealed = attempts
                        .iter()
                        .find(|a| a.attempt_id == attempt_id)
                        .and_then(|a| a.source_subject.as_ref())
                        .is_some_and(|p| p.disposition != ExecutionSubjectDisposition::Started);
                    if !already_sealed {
                        if let Err(error) = store
                            .seal_attempt_source_subject(&attempt_id, &source_subject)
                            .await
                        {
                            tracing::error!(job_id = %job_id_for_task, attempt_id = %attempt_id, %error, "failed to seal execution source subject; evidence remains unavailable");
                        }
                    }
                } else if let Err(error) = store
                    .seal_attempt_source_subject(&attempt_id, &source_subject)
                    .await
                {
                    tracing::error!(job_id = %job_id_for_task, attempt_id = %attempt_id, %error, "failed to seal execution source subject; evidence remains unavailable");
                }
                if let Some(run_id) = completion.run_id.as_ref() {
                    if let Err(error) = lease_for_task
                        .run_store()
                        .set_run_source_subject(run_id, &source_subject)
                        .await
                    {
                        tracing::error!(job_id = %job_id_for_task, attempt_id = %attempt_id, %run_id, %error, "failed to project attempt source subject into RunStore");
                    }
                }
                {
                    let mut completions_guard = completions.lock().await;
                    let seq = completions_seq.fetch_add(1, Ordering::Relaxed);
                    completions_guard.insert(job_id_for_task.clone(), seq, completion.clone());
                }
                // Publish terminal events only after the store accepts the transition;
                // replayed completions emit none.
                match persist_completion(&store, &attempt_id, &completion).await {
                    Ok(terminal_job) => {
                        {
                            let guard = event_tx.lock().await;
                            if let Some(tx) = guard.as_ref() {
                                let _ = tx
                                    .send(SchedulerEvent::JobStatus {
                                        job_id: terminal_job.job_id.to_string(),
                                        attempt_id: attempt_id.clone(),
                                        phase: match completion.status {
                                            ExecutorStatus::Completed => "completed",
                                            ExecutorStatus::Failed => "failed",
                                            ExecutorStatus::Cancelled => "cancelled",
                                            ExecutorStatus::TimedOut => "timed_out",
                                            ExecutorStatus::Interrupted => "interrupted",
                                        }
                                        .to_string(),
                                    })
                                    .await;
                            }
                        }
                        // Group-visible status: job identity, kind and phase only —
                        // never the command line, environment, logs, cache or artifact paths.
                        crate::bus::global::GlobalEventBus::publish(
                            crate::bus::events::AppEvent::JobStatusObserved {
                                session_id: terminal_job.session_id.clone().unwrap_or_default(),
                                turn_id: terminal_job.turn_id.clone(),
                                job_id: terminal_job.job_id.to_string(),
                                kind: terminal_job.kind.as_str().to_string(),
                                phase: match completion.status {
                                    ExecutorStatus::Completed => "completed",
                                    ExecutorStatus::Failed => "failed",
                                    ExecutorStatus::Cancelled => "cancelled",
                                    ExecutorStatus::TimedOut => "timed_out",
                                    ExecutorStatus::Interrupted => "interrupted",
                                }
                                .to_string(),
                            },
                        );
                        if let Some(emitter) = audit_emitter_for_task.as_ref() {
                            super::job_complete_audit::emit_terminal_completion(
                                emitter,
                                &terminal_job,
                                &attempt_id,
                                &completion,
                            )
                            .await;
                        }
                        // One idempotent terminal notice for explicitly
                        // subscribed background jobs only. Best-effort: never
                        // fails the job; recovery covers missed inserts.
                        if let Some(service) = job_notifications_for_task.as_ref() {
                            if let Err(e) = service
                                .record_terminal(
                                    &terminal_job,
                                    &completion.summary,
                                    completion.run_id.as_ref().map(|r| r.as_str()),
                                )
                                .await
                            {
                                tracing::warn!(
                                    job_id = %terminal_job.job_id,
                                    error = %e,
                                    "job terminal notice failed; recovery will retry"
                                );
                            }
                        }
                    }
                    Err(error) => {
                        tracing::error!(
                            job_id = %job_id_for_task,
                            attempt_id = %attempt_id,
                            %error,
                            "executor completed but durable completion persistence failed"
                        );
                    }
                }
                // Fallback chain locators from the pre-terminal record are
                // retained for diagnostics only; the audit event above uses
                // the durably-accepted terminal record.
                let _ = &job_for_task;
                if !matches!(completion.status, ExecutorStatus::Completed) {
                    if let Some(stats) = &executor_stats {
                        stats.total_failures.fetch_add(1, Ordering::Relaxed);
                    }
                }
                // Cancel active descendants when the
                // parent attempt terminates (timeout, failure, cancel,
                // interrupt). This ensures children are cleaned up
                // independently of executor-future liveness.
                if !matches!(completion.status, ExecutorStatus::Completed) {
                    if let Err(error) = store
                        .cancel_descendants(
                            &job_id_for_task,
                            CancelReason::new(
                                "scheduler",
                                format!(
                                    "parent attempt {} terminated: {}",
                                    attempt_id, completion.summary
                                ),
                            ),
                        )
                        .await
                    {
                        tracing::warn!(
                            job_id = %job_id_for_task,
                            attempt_id = %attempt_id,
                            %error,
                            "failed to cancel descendants after executor completion"
                        );
                    }
                }
                // Unregister running.
                let workspace_id = {
                    let mut rg = running.lock().await;
                    rg.remove(&attempt_id)
                        .map(|ra| ra.workspace_id)
                        .unwrap_or(workspace_id_for_task)
                };
                {
                    let mut rpw_g = rpw.lock().await;
                    if let Some(c) = rpw_g.get_mut(&workspace_id) {
                        *c = c.saturating_sub(1);
                    }
                }
                drop(lease_for_task);
                let g = event_tx.lock().await;
                if let Some(tx) = g.as_ref() {
                    if let Err(error) = tx
                        .send(SchedulerEvent::JobResourceReleased {
                            job_id: job_id_for_task.to_string(),
                            attempt_id: attempt_id.clone(),
                        })
                        .await
                    {
                        tracing::debug!(
                            ?error,
                            "scheduler resource-release event receiver is unavailable"
                        );
                    }
                }
                // Keep the running count visible until the final release
                // event has been emitted, so shutdown cannot mistake an
                // in-flight task for fully cleaned-up work.
                running_total.fetch_sub(1, Ordering::SeqCst);
                me.wake(WokeReason::ExecutorCompleted);
                // Delivery path for `wait_for_completion`: wake every waiter on
                // THIS job. `wake` above only nudges the run loop's
                // reconciliation, which is coalesced and single-consumer.
                me.signal_job(&job_id_for_task).await;
                running_tasks.lock().await.remove(&attempt_id);
            });
            self.running_tasks
                .lock()
                .await
                .insert(task_attempt_id, task);
        }
        Ok(true)
    }

    /// Snapshot of externally visible state. Composed from the
    /// queue, admission, running, and executor registry.
    pub async fn snapshot(&self) -> SchedulerSnapshot {
        let (queued_per_workspace, ready_window_count) = {
            let q = self.queue.lock().await;
            (q.per_workspace().clone(), q.total())
        };
        let admission = self.admission.snapshot();
        let running_attempts = { self.running.lock().await.len() };
        let rpw = { self.running_per_workspace.lock().await.clone() };
        let ready_counts = { self.ready_counts.lock().await.clone() };
        let executors_snap: Vec<ExecutorHealthSnapshot> = {
            let executors = self.executors.lock().await;
            executors
                .health_snapshot_with_stats()
                .into_iter()
                .map(|(k, h, stats)| ExecutorHealthSnapshot {
                    executor: k.as_str().to_string(),
                    health: h,
                    total_invocations: stats.total_invocations.load(Ordering::Relaxed),
                    total_failures: stats.total_failures.load(Ordering::Relaxed),
                })
                .collect()
        };
        let oldest = { *self.oldest_queued_age_secs.lock().await };

        let mut by_priority = BTreeMap::new();
        for (label, count) in ready_counts.iter() {
            by_priority.insert(label.clone(), *count);
        }
        let mut workspace_ids: std::collections::BTreeSet<WorkspaceId> =
            queued_per_workspace.keys().cloned().collect();
        workspace_ids.extend(rpw.keys().cloned());
        let per_workspace: Vec<_> = workspace_ids
            .into_iter()
            .map(|ws| {
                let queued = queued_per_workspace.get(&ws).copied().unwrap_or(0);
                crate::scheduler::snapshot::PerWorkspaceSummary {
                    workspace_id: ws.clone(),
                    queued,
                    running: rpw.get(&ws).copied().unwrap_or(0),
                    // The fair queue is the scheduler's ready window. The
                    // legacy `queued` field is retained for wire compatibility.
                    ready_window: queued,
                }
            })
            .collect();

        let durable_queued_count = ready_window_count;

        let by_kind_local = self.job_kind_counts.lock().await.clone();

        let resources = crate::scheduler::snapshot::ResourceSummary::from_admission(
            &admission,
            &crate::scheduler::snapshot::ResourceBudgetView {
                max_process_slots: self.config.resources.max_process_slots,
                max_cpu_weight: self.config.resources.max_cpu_weight,
                max_memory_mb_hint: self.config.resources.max_memory_mb_hint,
                max_io_weight: self.config.resources.max_io_weight,
                max_network_slots: self.config.resources.max_network_slots,
            },
        );

        SchedulerSnapshot {
            ready_window_count,
            durable_queued_count,
            running_attempts,
            per_priority: SnapshotCounts {
                by_priority,
                by_kind: by_kind_local,
            },
            per_workspace,
            resources,
            executors: executors_snap,
            overload: crate::scheduler::snapshot::OverloadSummary {
                rejected_admissions: self.admission_blocks.load(Ordering::SeqCst),
                impossible_admissions: self.admission_impossible.load(Ordering::SeqCst),
                queue_overflows: self.queue_overflows.load(Ordering::SeqCst),
            },
            admission_blocks: crate::scheduler::snapshot::AdmissionBlockSummary {
                total: self.admission_blocks.load(Ordering::SeqCst),
                by_reason: self.admission_block_reasons.lock().await.clone(),
            },
            oldest_queued_age_secs: oldest,
            rollout_mode: format!("{:?}", self.config.rollout),
            enabled: self.config.enabled,
        }
    }

    /// Initiate a drain shutdown. Honours the supplied mode. Returns
    /// when the running attempts have been signalled and the main
    /// loop has exited.
    pub async fn shutdown(&self, mode: SchedulerShutdownMode) {
        self.shutdown.cancel();
        let _dispatch = self.dispatch.lock().await;
        match mode {
            SchedulerShutdownMode::ImmediateInterrupt => {
                self.cancel_pending_and_running("shutdown immediate-interrupt")
                    .await;
                self.wait_for_running_cleanup(SHUTDOWN_CLEANUP_GRACE).await;
            }
            SchedulerShutdownMode::StopAcceptingAndCancelQueued => {
                self.cancel_pending_and_running("shutdown stop-accepting")
                    .await;
                self.wait_for_running_cleanup(SHUTDOWN_CLEANUP_GRACE).await;
            }
            SchedulerShutdownMode::DrainQueuedUntil(deadline) => {
                let deadline_at = Instant::now() + deadline;
                while Instant::now() < deadline_at
                    && (self.running_total.load(Ordering::SeqCst) > 0
                        || !self.running_tasks.lock().await.is_empty())
                {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                if self.running_total.load(Ordering::SeqCst) > 0
                    || !self.running_tasks.lock().await.is_empty()
                {
                    if self.running_total.load(Ordering::SeqCst) > 0 {
                        self.cancel_running().await;
                    }
                    self.wait_for_running_cleanup(SHUTDOWN_CLEANUP_GRACE).await;
                }
            }
        }
    }

    async fn cancel_pending_and_running(&self, reason: &str) {
        let mut ids = std::collections::HashSet::new();
        {
            let queue = self.queue.lock().await;
            ids.extend(
                queue
                    .lanes()
                    .values()
                    .flat_map(|lane_queue| lane_queue.lanes.values())
                    .flat_map(|lane| lane.entries.iter().map(|entry| entry.job_id.clone())),
            );
        }
        let query = codegg_core::jobs::store::JobStoreQuery {
            states: vec![JobState::Scheduled, JobState::Queued, JobState::Blocked],
            workspace_id: None,
            kinds: vec![],
            limit: None,
            session_id: None,
        };
        if let Ok(jobs) = self.store.list_jobs(query).await {
            ids.extend(jobs.into_iter().map(|job| job.job_id));
        }
        for id in ids {
            if let Err(error) = self.request_cancel(&id, reason).await {
                tracing::warn!(job_id = %id, %error, "scheduler failed to cancel a job during shutdown");
            }
        }
        self.cancel_running().await;
    }

    async fn wait_for_running_cleanup(&self, cleanup_grace: Duration) {
        let mut handles: Vec<_> = self
            .running_tasks
            .lock()
            .await
            .drain()
            .map(|(_, handle)| handle)
            .collect();
        if tokio::time::timeout(cleanup_grace, async {
            for handle in &mut handles {
                if let Err(error) = handle.await {
                    tracing::warn!(%error, "scheduler executor task failed during shutdown cleanup");
                }
            }
        })
        .await
        .is_err()
        {
            for handle in &handles {
                handle.abort();
            }
            for handle in handles {
                if let Err(error) = handle.await {
                    tracing::debug!(%error, "scheduler executor task ended after shutdown abort");
                }
            }
            tracing::warn!(
                running = self.running_total.load(Ordering::SeqCst),
                "scheduler shutdown cleanup deadline exceeded; executor tasks aborted"
            );
        }
    }

    async fn cancel_running(&self) {
        let cancellations: Vec<_> = self
            .running
            .lock()
            .await
            .values()
            .map(|attempt| attempt.cancellation.clone())
            .collect();
        for cancellation in cancellations {
            cancellation.cancel();
        }
    }

    /// Return a durable attempt to a terminal state when setup fails after
    /// `begin_attempt` but before the executor task owns it. The caller still
    /// receives the triggering store error; cleanup failures are surfaced too.
    async fn interrupt_failed_admission(
        &self,
        job_id: &JobId,
        attempt_id: &AttemptId,
        stage: &str,
        cause: JobStoreError,
    ) -> JobSchedulerError {
        // The cancellation re-read is the only failure point after registration,
        // and counters are not incremented until after it succeeds.
        self.running.lock().await.remove(attempt_id);
        let completion = AttemptCompletion {
            attempt_id: attempt_id.clone(),
            state: AttemptState::Interrupted,
            error: Some(JobErrorRecord {
                class: FailureClass::Unknown,
                message: format!("scheduler admission failed while trying to {stage}"),
                transient: true,
            }),
            run_id: None,
        };
        match self.store.finish_attempt(completion).await {
            Ok(_) => JobSchedulerError::Store(cause),
            Err(cleanup_error) => JobSchedulerError::Internal(format!(
                "scheduler admission failed while trying to {stage} for job {job_id}: {cause}; cleanup of attempt {attempt_id} also failed: {cleanup_error}"
            )),
        }
    }

    async fn mark_unschedulable(
        &self,
        job: &JobRecord,
        reason: &str,
    ) -> Result<(), JobSchedulerError> {
        // The job remains in JobStore; mark the attempt as failed.
        // We use begin_attempt to create the attempt if needed.
        // The `job_complete` event covers this durable terminal
        // transition as well (validation failure is a bounded terminal
        // outcome); emit only after the terminal state is accepted.
        let attempt = self
            .store
            .begin_attempt(&job.job_id, &self.daemon_generation)
            .await?;
        self.store.mark_attempt_running(&attempt.attempt_id).await?;
        let completion = AttemptCompletion {
            attempt_id: attempt.attempt_id.clone(),
            state: AttemptState::Failed,
            error: Some(JobErrorRecord {
                class: FailureClass::Validation,
                message: reason.to_string(),
                transient: false,
            }),
            run_id: None,
        };
        let terminal_job = self.store.finish_attempt(completion).await?;
        if let Some(emitter) = self.audit_emitter.lock().await.clone() {
            let ctx = super::job_complete_audit::trusted_context_for_terminal_job(
                &emitter,
                &terminal_job,
                None,
            )
            .await;
            let scope = super::job_complete_audit::terminal_scope(&attempt.attempt_id, "failure");
            super::job_complete_audit::emit_job_complete(
                &emitter,
                &ctx,
                &terminal_job.job_id,
                "failure",
                &scope,
            )
            .await;
        }
        self.notify_job_terminal(&terminal_job, reason, None).await;
        // Publish the terminal outcome to in-process waiters. `wait_for_completion`
        // re-reads the completion cache each time it is woken, and `signal_job`
        // below wakes exactly the waiters on this job, so without this a job that
        // can never run (for example, a kind with no registered executor) makes
        // its submitter block for the whole wait bound before reporting a failure
        // it already knows about.
        {
            let completion = ExecutorCompletion {
                status: ExecutorStatus::Failed,
                summary: reason.to_string(),
                run_id: None,
                metrics: ExecutorMetrics::default(),
            };
            let mut completions = self.completions.lock().await;
            let seq = self.completions_seq.fetch_add(1, Ordering::SeqCst);
            completions.insert(job.job_id.clone(), seq, completion);
        }
        self.wake(WokeReason::ExecutorCompleted);
        self.signal_job(&job.job_id).await;
        Ok(())
    }

    async fn emit_event(&self, event: SchedulerEvent) {
        let g = self.event_tx.lock().await;
        if let Some(tx) = g.as_ref() {
            if let Err(error) = tx.send(event).await {
                tracing::warn!(?error, "scheduler event receiver is unavailable");
            }
        }
    }

    /// Cancel a specific job. If the job is queued, the durable
    /// state is updated and the queue entry is removed. If the
    /// job is running, the executor's `CancellationToken` is
    /// triggered.
    pub async fn request_cancel(
        &self,
        job_id: &JobId,
        reason: &str,
    ) -> Result<codegg_core::jobs::CancelResult, JobSchedulerError> {
        let cancel = CancelReason::new("scheduler", reason);
        let job_before_cancel = self.store.get_job(job_id).await?;
        let result = self.store.request_cancel(job_id, cancel).await?;
        if matches!(result.state, codegg_core::jobs::CancelOutcome::Cancelled) {
            if let (
                Some(JobRecord {
                    payload: codegg_core::jobs::JobPayload::SubagentRun { run_id, .. },
                    ..
                }),
                Some(agent_runs),
            ) = (
                job_before_cancel.clone(),
                self.agent_runs.lock().await.clone(),
            ) {
                let _ = agent_runs
                    .finish(
                        &run_id,
                        AgentRunTerminalOutcome::Cancelled,
                        None,
                        Some("cancelled_before_admission".into()),
                        Some(reason.to_string()),
                    )
                    .await;
            }
            // Queued `request_cancel` terminalizes the job without an
            // attempt. Emit the single `job_complete` terminal (outcome
            // `cancelled`) only for this new terminal transition; running
            // cancels (`Requested`) terminalize later via the executor
            // completion path, and `AlreadyTerminal` replays emit nothing.
            if let Some(emitter) = self.audit_emitter.lock().await.clone() {
                if let Ok(Some(terminal_job)) = self.store.get_job(job_id).await {
                    let ctx = super::job_complete_audit::trusted_context_for_terminal_job(
                        &emitter,
                        &terminal_job,
                        None,
                    )
                    .await;
                    let scope = super::job_complete_audit::terminal_scope_for_job(
                        &terminal_job.job_id,
                        "cancelled",
                    );
                    super::job_complete_audit::emit_job_complete(
                        &emitter,
                        &ctx,
                        &terminal_job.job_id,
                        "cancelled",
                        &scope,
                    )
                    .await;
                }
            }
            // Queued cancellation before attempt is a final terminal
            // for subscribed background jobs (cancellation-before-start).
            if let Ok(Some(terminal_job)) = self.store.get_job(job_id).await {
                self.notify_job_terminal(&terminal_job, reason, None).await;
            }
        }
        // A queued job reaches its terminal state here without any executor
        // ever running, so it never publishes a completion. Wake its waiters
        // explicitly, otherwise they only learn about the cancel from the
        // durable-state backstop tick.
        if matches!(result.state, codegg_core::jobs::CancelOutcome::Cancelled) {
            self.signal_job(job_id).await;
            if let Some(terminal) = self.store.get_job(job_id).await? {
                self.emit_event(SchedulerEvent::JobTerminal {
                    job_id: job_id.as_str().to_string(),
                    state: terminal.state,
                })
                .await;
            }
        }
        // Remove from in-memory queue if present.
        let mut q = self.queue.lock().await;
        let _ = q.remove(job_id, QueueRemovalReason::Cancelled);
        drop(q);
        // If running, signal cancellation.
        let running = self.running.lock().await;
        for ra in running.values() {
            if ra.job_id == *job_id {
                ra.cancellation.cancel();
            }
        }
        drop(running);
        // Cancel active descendants independently of
        // the executor future. This ensures children are cleaned up
        // even when the executor has already exited or the future is
        // dropped.
        if let Err(error) = self
            .store
            .cancel_descendants(job_id, CancelReason::new("scheduler", reason))
            .await
        {
            tracing::warn!(
                job_id = %job_id,
                %error,
                "failed to cancel descendants during request_cancel"
            );
        }
        crate::test_failpoint::hit("tool_program_after_descendant_cancel");
        Ok(result)
    }

    /// Recover durable jobs whose attempts originated from a prior
    /// daemon generation. Called once at startup before the main
    /// loop begins admitting work. The recovery report is also
    /// exposed via `CoreRequest::JobRecoveryReport`.
    pub async fn recover_at_startup(
        &self,
        policy: &codegg_core::jobs::RecoveryPolicy,
    ) -> Result<codegg_core::jobs::RecoveryReport, JobSchedulerError> {
        // The `recover_generation` API expects the *new* generation
        // and interrupts any non-terminal attempt whose generation
        // does not match.
        let new_gen = self.daemon_generation.clone();
        let report = self.store.recover_generation(&new_gen, policy).await?;
        self.reconcile_agent_runs_after_recovery().await?;
        // Wake the scheduler so the requeued work is considered
        // during the next reconcile pass.
        self.wake(crate::scheduler::events::WokeReason::Reconciled);
        Ok(report)
    }

    async fn reconcile_agent_runs_after_recovery(&self) -> Result<(), JobSchedulerError> {
        let Some(agent_runs) = self.agent_runs.lock().await.clone() else {
            return Ok(());
        };
        match agent_runs.reconcile_scratch_attempt_leases().await {
            Ok(reconciled) if reconciled > 0 => {
                tracing::info!(
                    reconciled,
                    "stale managed scratch attempt leases reconciled"
                );
            }
            Ok(_) => {}
            Err(error) => {
                // Retaining a stale lease only delays cache cleanup; deleting
                // an ambiguous live lease could break an admitted process.
                tracing::warn!(?error, "managed scratch lease recovery deferred");
            }
        }
        let jobs = self
            .store
            .list_job_records(codegg_core::jobs::store::JobStoreQuery {
                kinds: vec![codegg_core::jobs::JobKind::Subagent],
                ..Default::default()
            })
            .await?;
        for job in jobs {
            let codegg_core::jobs::JobPayload::SubagentRun { run_id, .. } = job.payload else {
                continue;
            };
            let outcome = match job.state {
                JobState::Cancelled => Some(AgentRunTerminalOutcome::Cancelled),
                JobState::Interrupted => Some(AgentRunTerminalOutcome::Interrupted),
                JobState::Failed | JobState::TimedOut => Some(AgentRunTerminalOutcome::Interrupted),
                _ => None,
            };
            if let Some(outcome) = outcome {
                let _ = agent_runs
                    .finish(
                        &run_id,
                        outcome,
                        None,
                        Some("scheduler_recovery".into()),
                        Some(format!("job recovered as {}", job.state.as_str())),
                    )
                    .await;
            }
            crate::scheduler::executors::reclaim_revoked_shared_for_run(
                agent_runs.as_ref(),
                &run_id,
            )
            .await;
        }
        Ok(())
    }
}

/// Result of a reconcile pass. Useful for tests and diagnostics.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReconcileReport {
    pub added: usize,
    pub removed: usize,
    pub duplicates: usize,
}

/// Top-level scheduler errors.
#[derive(Debug, thiserror::Error)]
pub enum JobSchedulerError {
    #[error("job store error: {0}")]
    Store(#[from] JobStoreError),
    #[error("executor registry error: {0}")]
    Registry(#[from] crate::scheduler::executor::ExecutorRegistryError),
    #[error("workspace services error: {0}")]
    Workspace(String),
    #[error("scheduler is disabled; daemon-owned work cannot bypass admission")]
    SchedulerDisabled,
    #[error("internal: {0}")]
    Internal(String),
}

fn job_eligible(
    job: &JobRecord,
    dependency_states: &std::collections::HashMap<JobId, JobState>,
) -> bool {
    if !matches!(job.state, JobState::Queued) {
        return false;
    }
    let now = Utc::now();
    if let Some(nb) = job.not_before {
        if now < nb {
            return false;
        }
    }
    if let Some(dl) = job.deadline {
        if now > dl {
            return false;
        }
    }
    for dependency in &job.depends_on {
        if !matches!(dependency_states.get(dependency), Some(JobState::Completed)) {
            return false;
        }
    }
    true
}

fn build_permit_dimensions(job: &JobRecord) -> PermitDimensions {
    PermitDimensions {
        cpu_weight: job.resource_request.cpu_weight,
        memory_mb_hint: job.resource_request.memory_mb_hint,
        process_slots: job.resource_request.process_slots,
        io_weight: job.resource_request.io_weight,
        network_slots: job.resource_request.network_slots,
        exclusivity_keys: job.resource_request.exclusivity_keys.clone(),
        // The keyed quota scopes travel with the job, so a job
        // that was admitted under a scope releases exactly that scope.
        keyed_quotas: job.resource_request.keyed_quotas.clone(),
        // A remotely targeted job is reserved against its node, not
        // against the controller's local CPU/memory/process budget.
        remote_node: job.target.eggwork_node_id().map(str::to_owned),
    }
}

async fn persist_completion(
    store: &Arc<dyn JobStore>,
    attempt_id: &AttemptId,
    completion: &ExecutorCompletion,
) -> Result<JobRecord, JobStoreError> {
    let state = match completion.status {
        ExecutorStatus::Completed => AttemptState::Completed,
        ExecutorStatus::Failed => AttemptState::Failed,
        ExecutorStatus::Cancelled => AttemptState::Cancelled,
        ExecutorStatus::TimedOut => AttemptState::TimedOut,
        ExecutorStatus::Interrupted => AttemptState::Interrupted,
    };
    let err = if state != AttemptState::Completed {
        Some(JobErrorRecord {
            class: FailureClass::Execution,
            message: completion.summary.clone(),
            transient: false,
        })
    } else {
        None
    };
    let ac = AttemptCompletion {
        attempt_id: attempt_id.clone(),
        state,
        error: err,
        run_id: completion.run_id.clone(),
    };
    store.finish_attempt(ac).await
}

struct DurableProgressSink {
    store: Arc<dyn JobStore>,
    attempt_id: AttemptId,
}

#[async_trait::async_trait]
impl JobProgressSink for DurableProgressSink {
    async fn progress(&self, _job_id: &JobId, _message: &str) {
        if let Err(error) = self
            .store
            .record_heartbeat(&self.attempt_id, Utc::now())
            .await
        {
            tracing::debug!(%error, attempt_id = %self.attempt_id, "failed to persist executor heartbeat");
        }
    }
}

// `ExecutorHealth` and `ExecutorMetrics` are referenced by the
// snapshot builders; the type-level re-exports keep them alive.
#[allow(dead_code)]
fn _silence_executor_health() {}
#[allow(dead_code)]
fn _silence_executor_metrics() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum AdmissionFailurePoint {
        SourceSubject,
        Executor,
        MarkRunning,
        CancellationReread,
    }

    struct FailingAdmissionStore {
        inner: codegg_core::jobs::InMemoryJobStore,
        failure: AdmissionFailurePoint,
        fail_once: std::sync::atomic::AtomicBool,
        get_calls: std::sync::atomic::AtomicUsize,
    }

    impl FailingAdmissionStore {
        fn new(failure: AdmissionFailurePoint) -> Self {
            Self {
                inner: codegg_core::jobs::InMemoryJobStore::new(),
                failure,
                fail_once: std::sync::atomic::AtomicBool::new(true),
                get_calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn injected_error() -> JobStoreError {
            JobStoreError::Conflict("injected scheduler store failure".into())
        }

        fn should_fail(&self, point: AdmissionFailurePoint) -> bool {
            self.failure == point
                && self
                    .fail_once
                    .swap(false, std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[async_trait::async_trait]
    impl codegg_core::jobs::JobStore for FailingAdmissionStore {
        async fn create_job(
            &self,
            spec: codegg_core::jobs::NewJob,
        ) -> Result<JobRecord, JobStoreError> {
            self.inner.create_job(spec).await
        }

        async fn get_job(&self, id: &JobId) -> Result<Option<JobRecord>, JobStoreError> {
            let call = self
                .get_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.failure == AdmissionFailurePoint::CancellationReread
                && call == 1
                && self.should_fail(AdmissionFailurePoint::CancellationReread)
            {
                return Err(Self::injected_error());
            }
            self.inner.get_job(id).await
        }

        async fn list_jobs(
            &self,
            query: codegg_core::jobs::JobStoreQuery,
        ) -> Result<Vec<codegg_core::jobs::JobSummary>, JobStoreError> {
            self.inner.list_jobs(query).await
        }

        async fn list_attempts(
            &self,
            job_id: &JobId,
        ) -> Result<Vec<codegg_core::jobs::JobAttempt>, JobStoreError> {
            self.inner.list_attempts(job_id).await
        }

        async fn enqueue(&self, id: &JobId) -> Result<JobRecord, JobStoreError> {
            self.inner.enqueue(id).await
        }

        async fn begin_attempt(
            &self,
            id: &JobId,
            generation: &codegg_core::jobs::DaemonGeneration,
        ) -> Result<codegg_core::jobs::JobAttempt, JobStoreError> {
            self.inner.begin_attempt(id, generation).await
        }

        async fn mark_attempt_running(
            &self,
            attempt_id: &codegg_core::jobs::AttemptId,
        ) -> Result<(), JobStoreError> {
            if self.should_fail(AdmissionFailurePoint::MarkRunning) {
                return Err(Self::injected_error());
            }
            self.inner.mark_attempt_running(attempt_id).await
        }

        async fn set_attempt_source_subject_started(
            &self,
            attempt_id: &codegg_core::jobs::AttemptId,
            provenance: &codegg_core::jobs::ExecutionSubjectProvenance,
        ) -> Result<(), JobStoreError> {
            if self.should_fail(AdmissionFailurePoint::SourceSubject) {
                return Err(Self::injected_error());
            }
            self.inner
                .set_attempt_source_subject_started(attempt_id, provenance)
                .await
        }

        async fn set_attempt_executor(
            &self,
            attempt_id: &codegg_core::jobs::AttemptId,
            executor: &str,
        ) -> Result<(), JobStoreError> {
            if self.should_fail(AdmissionFailurePoint::Executor) {
                return Err(Self::injected_error());
            }
            self.inner.set_attempt_executor(attempt_id, executor).await
        }

        async fn record_heartbeat(
            &self,
            attempt_id: &codegg_core::jobs::AttemptId,
            at: chrono::DateTime<chrono::Utc>,
        ) -> Result<(), JobStoreError> {
            self.inner.record_heartbeat(attempt_id, at).await
        }

        async fn finish_attempt(
            &self,
            completion: codegg_core::jobs::AttemptCompletion,
        ) -> Result<JobRecord, JobStoreError> {
            self.inner.finish_attempt(completion).await
        }

        async fn request_cancel(
            &self,
            id: &JobId,
            reason: codegg_core::jobs::CancelReason,
        ) -> Result<codegg_core::jobs::CancelResult, JobStoreError> {
            self.inner.request_cancel(id, reason).await
        }

        async fn retry_job(
            &self,
            id: &JobId,
            generation: &codegg_core::jobs::DaemonGeneration,
            prior_attempt_id: &codegg_core::jobs::AttemptId,
        ) -> Result<codegg_core::jobs::JobAttempt, JobStoreError> {
            self.inner.retry_job(id, generation, prior_attempt_id).await
        }

        async fn block_job(&self, id: &JobId) -> Result<JobRecord, JobStoreError> {
            self.inner.block_job(id).await
        }

        async fn recover_generation(
            &self,
            stale: &codegg_core::jobs::DaemonGeneration,
            policy: &codegg_core::jobs::RecoveryPolicy,
        ) -> Result<codegg_core::jobs::RecoveryReport, JobStoreError> {
            self.inner.recover_generation(stale, policy).await
        }
    }

    struct AdmissionTestExecutor {
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl crate::scheduler::executor::JobExecutor for AdmissionTestExecutor {
        fn kind(&self) -> crate::scheduler::executor::ExecutorKind {
            crate::scheduler::executor::ExecutorKind::ManagedArgv
        }

        fn supports(&self, kind: codegg_core::jobs::JobKind) -> bool {
            kind == codegg_core::jobs::JobKind::Shell
        }

        async fn execute(
            &self,
            _ctx: crate::scheduler::executor::JobExecutionContext,
        ) -> crate::scheduler::executor::ExecutorCompletion {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            crate::scheduler::executor::ExecutorCompletion {
                status: crate::scheduler::executor::ExecutorStatus::Completed,
                summary: "test executor ran".into(),
                run_id: None,
                metrics: Default::default(),
            }
        }
    }

    async fn admission_failure_fixture(
        failure: AdmissionFailurePoint,
    ) -> (
        Arc<JobScheduler>,
        Arc<FailingAdmissionStore>,
        JobRecord,
        Arc<std::sync::atomic::AtomicUsize>,
        tempfile::TempDir,
    ) {
        let root = tempfile::tempdir().expect("workspace root");
        let workspace_registry = codegg_core::workspace::WorkspaceRegistry::load(Arc::new(
            codegg_core::workspace::InMemoryWorkspaceStore::new(),
        ))
        .await
        .expect("workspace registry");
        let workspace = workspace_registry
            .get_or_register(root.path())
            .await
            .expect("register workspace");
        let services = codegg_core::workspace_services::WorkspaceServiceRegistry::new(
            workspace_registry,
            Arc::new(codegg_core::workspace_services::ProductionWorkspaceServicesFactory),
            codegg_core::workspace_services::WorkspaceServicePolicy::default(),
        );
        let store = Arc::new(FailingAdmissionStore::new(failure));
        let store_trait: Arc<dyn codegg_core::jobs::JobStore> = store.clone();
        let generation = codegg_core::jobs::DaemonGeneration::new_unchecked("admission-test");
        let scheduler = JobScheduler::new(
            store_trait,
            services,
            ResolvedSchedulerConfig::default(),
            generation,
        );
        let executor_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        scheduler
            .register_executor(Arc::new(AdmissionTestExecutor {
                calls: Arc::clone(&executor_calls),
            }))
            .await
            .expect("register test executor");
        let spec = codegg_core::jobs::NewJob {
            workspace_id: workspace.id.clone(),
            session_id: None,
            turn_id: None,
            kind: codegg_core::jobs::JobKind::Shell,
            source: codegg_core::jobs::JobSource::Interactive,
            priority: codegg_core::jobs::JobPriority::Normal,
            payload: codegg_core::jobs::JobPayload::Shell {
                command: "true".into(),
                argv: None,
                cwd: None,
                sandbox_profile: None,
                network_intent: Default::default(),
            },
            resource_request: codegg_core::jobs::ResourceRequest::for_kind(
                codegg_core::jobs::JobKind::Shell,
            ),
            timeout: None,
            retry_policy: Default::default(),
            idempotency: codegg_core::jobs::IdempotencyClass::SafeRepeat,
            not_before: None,
            deadline: None,
            schedule_id: None,
            depends_on: Vec::new(),
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            target: codegg_core::jobs::ExecutionTarget::Local,
        };
        let created = store.create_job(spec).await.expect("create test job");
        let job = if created.state == JobState::Queued {
            created
        } else {
            store
                .enqueue(&created.job_id)
                .await
                .expect("queue test job")
        };
        scheduler
            .queue
            .lock()
            .await
            .insert(QueueEntry::from_job(&job))
            .expect("insert test queue entry");
        (scheduler, store, job, executor_calls, root)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn post_begin_attempt_store_failures_interrupt_without_stranding_running_jobs() {
        for failure in [
            AdmissionFailurePoint::SourceSubject,
            AdmissionFailurePoint::Executor,
            AdmissionFailurePoint::MarkRunning,
            AdmissionFailurePoint::CancellationReread,
        ] {
            let (scheduler, store, job, executor_calls, _root) =
                admission_failure_fixture(failure).await;
            let admitted = scheduler.clone().admit_and_dispatch_batch().await;
            assert!(
                !store.fail_once.load(std::sync::atomic::Ordering::SeqCst),
                "failure injection did not fire for {failure:?}"
            );
            assert_eq!(
                admitted, 0,
                "unexpected successful admission for {failure:?}"
            );

            let persisted = store
                .get_job(&job.job_id)
                .await
                .expect("read job after injected failure")
                .expect("job remains durable");
            assert_eq!(persisted.state, JobState::Interrupted);
            let attempts = store
                .list_attempts(&job.job_id)
                .await
                .expect("read attempt");
            assert_eq!(attempts.len(), 1);
            assert_eq!(attempts[0].state, AttemptState::Interrupted);
            assert!(scheduler.running.lock().await.is_empty());
            assert_eq!(scheduler.running_total.load(Ordering::SeqCst), 0);
            assert!(!scheduler
                .running_per_workspace
                .lock()
                .await
                .contains_key(&job.workspace_id));
            assert_eq!(executor_calls.load(Ordering::SeqCst), 0);
        }
    }

    fn completion() -> ExecutorCompletion {
        ExecutorCompletion {
            status: ExecutorStatus::Completed,
            summary: "ok".to_string(),
            run_id: None,
            metrics: ExecutorMetrics::default(),
        }
    }

    #[test]
    fn completion_cache_evicts_oldest_and_replaces_in_order() {
        let mut cache = CompletionCache::new();
        for seq in 0..1025 {
            cache.insert(
                JobId::new_unchecked(format!("job-{seq}")),
                seq,
                completion(),
            );
        }

        assert_eq!(cache.entries.len(), 1024);
        assert!(!cache.entries.contains_key(&JobId::new_unchecked("job-0")));
        assert!(cache.entries.contains_key(&JobId::new_unchecked("job-1")));

        cache.insert(JobId::new_unchecked("job-1024"), 1025, completion());
        assert_eq!(cache.entries.len(), 1024);
        assert!(cache.entries.contains_key(&JobId::new_unchecked("job-1")));
        assert_eq!(
            cache
                .entries
                .get(&JobId::new_unchecked("job-1024"))
                .map(|v| v.0),
            Some(1025)
        );

        cache.insert(JobId::new_unchecked("job-1025"), 1026, completion());
        assert_eq!(cache.entries.len(), 1024);
        assert!(!cache.entries.contains_key(&JobId::new_unchecked("job-1")));
    }
}
