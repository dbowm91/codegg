use std::sync::Arc;

use crate::agent::turn_runtime::TurnRuntime;

use codegg_core::jobs::{
    DaemonGeneration, InMemoryJobStore, InMemoryScheduleStore, JobStore, RecoveryPolicy,
    ScheduleStore, SqliteJobStore, SqliteScheduleStore,
};
use codegg_core::workspace_services::{WorkspaceServicePolicy, WorkspaceServiceRegistry};

struct DurableWorktreeOwnerResolver {
    runs: Arc<dyn codegg_core::agent_run::AgentRunStore>,
    /// The durable run-group service, when the daemon has one.
    ///
    /// A run that ends while it still holds a
    /// checkout **on behalf of a live group** is not finished with that
    /// checkout. The group's other members are still writing under that
    /// lease, so the reconcile path must not release it.
    groups: Option<Arc<codegg_core::agent_run_group::AgentRunGroupService>>,
}

#[async_trait::async_trait]
impl codegg_core::worktree_service::WorktreeOwnerResolver for DurableWorktreeOwnerResolver {
    async fn is_terminal(&self, owner: &codegg_core::identity::AgentRunId) -> Result<bool, String> {
        let run_terminal = self
            .runs
            .get_run(owner)
            .await
            .map_err(|error| error.to_string())?
            .is_some_and(|run| run.status.is_terminal());
        if !run_terminal {
            return Ok(false);
        }
        // The run is terminal. It may still hold the group's shared checkout
        // on the group's behalf, in which case the lease stays: the
        // surviving members are the ones writing under it.
        if let Some(groups) = self.groups.as_ref() {
            let live = groups
                .groups_for_run(owner)
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .any(|group| !group.status.is_terminal());
            if live {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn default_connection_manager(
    pool: &sqlx::SqlitePool,
) -> Option<Arc<crate::core::provider_connections::ConnectionManager>> {
    let credential_store = codegg_providers::CredentialStore::at_default_location().ok()?;
    let metadata_store =
        Arc::new(codegg_core::provider_connections::ProviderConnectionStore::new(pool.clone()));
    let factory = Arc::new(codegg_providers::ProviderConnectionFactory::from_store(
        Arc::new(credential_store),
    ));
    Some(Arc::new(
        crate::core::provider_connections::ConnectionManager::new(metadata_store, factory),
    ))
}

/// Transitional container for concrete agent runtime dependencies.
///
/// Subagent spawning remains here for legacy construction paths; scheduled
/// work is owned exclusively by the durable scheduler stores.
#[derive(Clone, Default)]
pub struct LegacyAgentRuntimeDeps {
    pub subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
}

/// Bundles optional runtime dependencies for [`CoreDaemon`].
///
/// This localizes concrete agent/tool types so `CoreDaemon` does not
/// need to import `SubAgentPool` directly.
pub struct CoreRuntimeDeps {
    pub pool: Option<sqlx::SqlitePool>,
    pub memory_store: Option<Arc<crate::memory::MemoryStore>>,
    /// Daemon configuration snapshot controlling successful post-turn memory consolidation.
    pub memory_auto_consolidate: bool,
    /// Where the habit candidates live.
    ///
    /// The daemon's promotion workflow reads the
    /// habit candidate from here, and the model-facing tool reads it from
    /// the same place. It is a host setting: `None` means the standard
    /// user-scoped memory root.
    pub habit_root: Option<std::path::PathBuf>,
    pub legacy_agent: LegacyAgentRuntimeDeps,
    /// Canonical durable ownership store for delegated agent tasks/runs.
    pub agent_run_store: Arc<dyn codegg_core::agent_run::AgentRunStore>,
    /// Durable mailbox/journal bridge for delegated-run controls.
    pub run_control: Arc<crate::agent::run_control::RunControlService>,
    /// Durable bounded run-group coordination over the canonical run store.
    pub run_group_service: Arc<codegg_core::agent_run_group::AgentRunGroupService>,
    /// Durable convergence records and bounded cycle state.
    pub convergence_store: Arc<dyn codegg_core::agent_convergence::ConvergenceStore>,
    /// The turn runtime that owns tool registry, permission checker,
    /// agent loop construction, and turn execution.
    ///
    /// Always present: defaults to [`crate::agent::turn_runtime::DefaultTurnRuntime`].
    pub turn_runtime: Arc<dyn TurnRuntime>,
    /// Shared LSP service for context assembly in agent prompts.
    /// `None` in socket/remote mode; `Some` in local mode.
    pub lsp_service: Option<Arc<crate::lsp::service::LspService>>,
    pub lsp_process_budget: Option<Arc<egglsp::launch::LspLiveProcessBudget>>,
    /// Phase 3: workspace services registry. The daemon owns exactly
    /// one of these; it is created during `CoreDaemon` construction
    /// using the daemon's workspace registry and a factory appropriate
    /// for the runtime mode. `None` only in legacy/test daemons that
    /// have not yet been migrated; production daemons always populate
    /// this.
    pub workspace_services: Option<Arc<WorkspaceServiceRegistry>>,
    /// Durable daemon-owned managed worktree service.
    pub worktree_service: Option<Arc<codegg_core::worktree_service::WorktreeService>>,
    /// Durable, generation-fenced checkout writer permit
    /// service.
    ///
    /// The daemon owns exactly one. It is the *authority* for who may write
    /// to a managed checkout, and it is deliberately **not** wired to any
    /// writer: this service builds the permit, and the writer paths are what
    /// route through it. No shared mutation is enabled by its presence.
    pub writer_permit_service: Option<Arc<crate::core::writer_permit::WriterPermitService>>,
    /// The durable, recoverable session-launch service.
    ///
    /// It places a new or forked session in an isolated managed
    /// checkout. Like the permit service it is durable: the launch
    /// request is recorded before any work happens, so a retry
    /// converges instead of allocating a second checkout.
    ///
    /// The daemon owns exactly one. A daemon without a pool has no
    /// durable launch record, so it gets none.
    pub session_launch_service: Option<Arc<crate::core::session_launch::SessionLaunchService>>,
    /// Phase 3: workspace service lifecycle policy. Tunables for
    /// `max_active_workspaces` and `idle_evict_after`. The daemon
    /// constructs a default policy if the caller does not supply one.
    pub workspace_service_policy: WorkspaceServicePolicy,
    /// Phase 4: durable job control plane store.
    pub job_store: Arc<dyn JobStore>,
    /// Phase 4: durable schedule store.
    pub schedule_store: Arc<dyn ScheduleStore>,
    /// Phase 4: recovery policy applied at daemon startup.
    pub recovery_policy: RecoveryPolicy,
    /// Phase 4: daemon generation for attempt lease tracking.
    pub daemon_generation: DaemonGeneration,
    /// Phase 5: global admission control scheduler. The daemon owns
    /// exactly one of these when enabled; it is created during
    /// `CoreDaemon` construction using the configured budgets and a
    /// default executor set. `None` in legacy daemons that have not
    /// yet been migrated; production daemons populate this when
    /// `[scheduler].enabled = true`.
    pub scheduler: Option<Arc<crate::scheduler::JobScheduler>>,
    /// Daemon-owned create/enqueue facade. Production tools use this
    /// instead of writing to `JobStore` and dispatching separately.
    pub submission: Option<Arc<crate::scheduler::JobSubmissionService>>,
    /// Daemon-scoped singleton job-terminal notifier. Created once per
    /// daemon lifetime and injected into turn runtime + watch service; per-turn
    /// construction is the older fallback only. `None` in legacy/test
    /// daemons that have not yet asked for the shared handle.
    pub job_notification_service:
        Option<Arc<crate::scheduler::job_notifications::JobNotificationService>>,
    /// Daemon-scoped singleton CI-watch service. Created once per
    /// daemon lifetime alongside the notifier above; shared by every turn
    /// and by the daemon-owned idle driver. `None` until initialized.
    pub ci_watch_service: Option<Arc<crate::scheduler::ci_watch::CiWatchService>>,
    /// Daemon-scoped singleton idle-continuation grant/intent store.
    /// Created once per daemon lifetime alongside the notifier above.
    /// Production idle provider dispatch remains blocked (fail-closed):
    /// no daemon path calls `maybe_dispatch` with a real executor until
    /// an authenticated host-grant workflow exists. The store is owned
    /// here so future grant issuance can bind server-resolved principal,
    /// session, and workspace instead of caller-supplied strings.
    pub continuation_service: Option<Arc<crate::scheduler::idle_continuation::ContinuationService>>,
    /// Daemon-owned idle CI-watch coordinator (earliest-due wake loop).
    /// `None` when idle watch support is unavailable (pool-less) or not yet
    /// started; exactly one loop per daemon when present.
    pub ci_watch_driver: Option<Arc<crate::scheduler::ci_watch_idle::CiWatchIdleDriver>>,
    /// Phase 5: scheduler configuration applied at construction time.
    /// Even when `scheduler` is `None`, the resolved config is held
    /// here so it can be queried for snapshots and settings pages.
    pub scheduler_config: crate::scheduler::config::ResolvedSchedulerConfig,
    /// Daemon-owned admission policy for explicit remote job
    /// targets.
    ///
    /// `None` means "derive the policy from the daemon configuration at
    /// construction time". `Some` is an explicit policy the caller owns:
    /// the daemon never overrides it. Either way the resolved policy
    /// approves no node until an administrator names one, so a daemon
    /// that never opted in refuses every remote target at the host
    /// boundary while local execution keeps working unchanged.
    pub remote_target_policy: Option<Arc<crate::core::remote_targets::RemoteTargetPolicy>>,
    /// Daemon-owned lazy provider-connection runtime manager. `None` keeps
    /// legacy/test constructors source-compatible; production wiring can
    /// install it with [`Self::with_connection_manager`].
    pub connection_manager: Option<Arc<crate::core::provider_connections::ConnectionManager>>,
    /// Daemon-owned coordinator for remote node host
    /// telemetry.
    ///
    /// One service per daemon, holding one cache and one probe lock per
    /// named node, so concurrent readers of the same node coalesce onto a
    /// single upstream read. `None` means no `[eggwork.nodes]` table was
    /// configured, which the request surfaces as an explicit status rather
    /// than an empty list.
    ///
    /// The service is independent of job dispatch: it exists whether or not
    /// the scheduler is enabled, and reading it never touches the queue.
    pub node_telemetry: Option<Arc<crate::scheduler::eggwork_telemetry::NodeTelemetryService>>,
    /// The daemon-owned run store.
    ///
    /// The daemon audits every daemon-effect command as a canonical `Run`
    /// (ADR-0052). It needs a run store to open that run, and it refuses
    /// to execute a command when this is `None`: an unaudited daemon
    /// effect is not permitted.
    pub run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
    pub search_runtime: Option<crate::search_backend::SearchRuntimeContext>,
    /// Daemon-owned data root when the caller pinned one. `None` resolves
    /// the default root at construction time (without touching the
    /// filesystem until a remote host actually connects).
    pub daemon_data_root: Option<std::path::PathBuf>,
}

impl Clone for CoreRuntimeDeps {
    fn clone(&self) -> Self {
        Self {
            habit_root: self.habit_root.clone(),
            pool: self.pool.clone(),
            memory_store: self.memory_store.clone(),
            memory_auto_consolidate: self.memory_auto_consolidate,
            legacy_agent: self.legacy_agent.clone(),
            agent_run_store: Arc::clone(&self.agent_run_store),
            run_control: Arc::clone(&self.run_control),
            run_group_service: Arc::clone(&self.run_group_service),
            convergence_store: Arc::clone(&self.convergence_store),
            turn_runtime: Arc::clone(&self.turn_runtime),
            lsp_service: self.lsp_service.clone(),
            lsp_process_budget: self.lsp_process_budget.clone(),
            workspace_services: self.workspace_services.clone(),
            worktree_service: self.worktree_service.clone(),
            writer_permit_service: self.writer_permit_service.clone(),
            session_launch_service: self.session_launch_service.clone(),
            workspace_service_policy: self.workspace_service_policy.clone(),
            job_store: Arc::clone(&self.job_store),
            schedule_store: Arc::clone(&self.schedule_store),
            recovery_policy: self.recovery_policy.clone(),
            daemon_generation: self.daemon_generation.clone(),
            scheduler: self.scheduler.clone(),
            submission: self.submission.clone(),
            job_notification_service: self.job_notification_service.clone(),
            ci_watch_service: self.ci_watch_service.clone(),
            continuation_service: self.continuation_service.clone(),
            ci_watch_driver: self.ci_watch_driver.clone(),
            scheduler_config: self.scheduler_config.clone(),
            connection_manager: self.connection_manager.clone(),
            remote_target_policy: self.remote_target_policy.clone(),
            node_telemetry: self.node_telemetry.clone(),
            run_store: self.run_store.clone(),
            search_runtime: self.search_runtime.clone(),
            daemon_data_root: self.daemon_data_root.clone(),
        }
    }
}

impl CoreRuntimeDeps {
    /// Set the daemon-owned automatic memory consolidation policy.
    pub fn with_memory_auto_consolidate(mut self, enabled: bool) -> Self {
        self.memory_auto_consolidate = enabled;
        self
    }

    /// Install the daemon-owned remote-target admission policy.
    ///
    /// The policy is built from the daemon configuration at construction
    /// time so the host boundary answers "may this client name that
    /// node?" without re-reading configuration on every request.
    pub fn with_remote_target_policy(
        mut self,
        policy: crate::core::remote_targets::RemoteTargetPolicy,
    ) -> Self {
        self.remote_target_policy = Some(Arc::new(policy));
        self
    }

    /// Install the daemon-owned node telemetry coordinator.
    ///
    /// Production wiring builds this from the daemon configuration; the
    /// builder exists so a test can install a coordinator over a scripted
    /// node without a TLS fixture.
    pub fn with_node_telemetry(
        mut self,
        service: Arc<crate::scheduler::eggwork_telemetry::NodeTelemetryService>,
    ) -> Self {
        self.node_telemetry = Some(service);
        self
    }

    /// Shared daemon-scoped notifier, creating it once on first use.
    /// The same `Arc` is returned on every call (pointer identity is the
    /// singleton proof); per-turn construction must not replace it.
    pub fn shared_job_notification_service(
        &mut self,
    ) -> Arc<crate::scheduler::job_notifications::JobNotificationService> {
        if let Some(existing) = self.job_notification_service.clone() {
            return existing;
        }
        let created = Arc::new(match self.pool.clone() {
            Some(pool) => {
                crate::scheduler::job_notifications::JobNotificationService::with_pool(pool)
            }
            None => crate::scheduler::job_notifications::JobNotificationService::new(),
        });
        self.job_notification_service = Some(created.clone());
        created
    }

    /// Shared daemon-scoped watch service, creating it once on first use
    /// over the shared notifier above. Pointer identity is the singleton proof.
    pub fn shared_ci_watch_service(&mut self) -> Arc<crate::scheduler::ci_watch::CiWatchService> {
        if let Some(existing) = self.ci_watch_service.clone() {
            return existing;
        }
        // Avoid double-borrow: build the notifier first, then the watcher.
        let notifier = self.shared_job_notification_service();
        let created = Arc::new(match self.pool.clone() {
            Some(pool) => crate::scheduler::ci_watch::CiWatchService::with_pool(
                pool,
                notifier,
                crate::scheduler::ci_watch::CiWatchConfig::from_env(),
            ),
            None => crate::scheduler::ci_watch::CiWatchService::new(
                notifier,
                crate::scheduler::ci_watch::CiWatchConfig::from_env(),
            ),
        });
        self.ci_watch_service = Some(created.clone());
        created
    }

    /// Shared daemon-scoped continuation store, creating it once on
    /// first use. Pointer identity is the singleton proof. Production
    /// dispatch stays fail-closed: owning the store does not start turns.
    pub fn shared_continuation_service(
        &mut self,
    ) -> Arc<crate::scheduler::idle_continuation::ContinuationService> {
        if let Some(existing) = self.continuation_service.clone() {
            return existing;
        }
        let created = Arc::new(match self.pool.clone() {
            Some(pool) => crate::scheduler::idle_continuation::ContinuationService::with_pool(pool),
            None => crate::scheduler::idle_continuation::ContinuationService::new(),
        });
        self.continuation_service = Some(created.clone());
        created
    }
}

impl CoreRuntimeDeps {
    pub fn new(
        pool: Option<sqlx::SqlitePool>,
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
        memory_store: Option<Arc<crate::memory::MemoryStore>>,
    ) -> Self {
        // Use in-memory stores for the legacy convenience constructor.
        let job_store: Arc<dyn JobStore> = Arc::new(InMemoryJobStore::new());
        let schedule_store: Arc<dyn ScheduleStore> =
            Arc::new(InMemoryScheduleStore::new(Arc::clone(&job_store)));
        let agent_run_store: Arc<dyn codegg_core::agent_run::AgentRunStore> =
            Arc::new(codegg_core::agent_run::InMemoryAgentRunStore::new());
        let run_control =
            crate::agent::run_control::RunControlService::in_memory(agent_run_store.clone());
        let run_group_service =
            codegg_core::agent_run_group::AgentRunGroupService::in_memory(agent_run_store.clone());
        let convergence_store: Arc<dyn codegg_core::agent_convergence::ConvergenceStore> =
            Arc::new(codegg_core::agent_convergence::InMemoryConvergenceStore::new());
        run_control.set_group_service_sync(run_group_service.clone());
        Self {
            pool,
            memory_store,
            memory_auto_consolidate: false,
            habit_root: None,
            daemon_data_root: None,
            legacy_agent: LegacyAgentRuntimeDeps { subagent_pool },
            agent_run_store,
            run_control,
            run_group_service,
            convergence_store,
            turn_runtime: Arc::new(crate::agent::turn_runtime::DefaultTurnRuntime),
            lsp_service: None,
            lsp_process_budget: None,
            workspace_services: None,
            worktree_service: Some(codegg_core::worktree_service::WorktreeService::memory(
                std::path::PathBuf::from(".codegg/worktrees"),
                Arc::new(codegg_core::workspace_services::WorkspaceLockTable::new()),
            )),
            writer_permit_service: None,
            session_launch_service: None,
            workspace_service_policy: WorkspaceServicePolicy::default(),
            job_store,
            schedule_store,
            recovery_policy: RecoveryPolicy::default(),
            daemon_generation: DaemonGeneration::new(),
            scheduler: None,
            submission: None,
            job_notification_service: None,
            ci_watch_service: None,
            continuation_service: None,
            ci_watch_driver: None,
            scheduler_config: crate::scheduler::config::ResolvedSchedulerConfig::default(),
            connection_manager: None,
            remote_target_policy: None,
            node_telemetry: None,
            run_store: None,
            search_runtime: None,
        }
    }

    pub fn from_parts(
        pool: Option<sqlx::SqlitePool>,
        memory_store: Option<Arc<crate::memory::MemoryStore>>,
        legacy_agent: LegacyAgentRuntimeDeps,
        turn_runtime: Arc<dyn TurnRuntime>,
    ) -> Self {
        let job_store: Arc<dyn JobStore> = Arc::new(InMemoryJobStore::new());
        let schedule_store: Arc<dyn ScheduleStore> =
            Arc::new(InMemoryScheduleStore::new(Arc::clone(&job_store)));
        let agent_run_store: Arc<dyn codegg_core::agent_run::AgentRunStore> =
            Arc::new(codegg_core::agent_run::InMemoryAgentRunStore::new());
        let run_control =
            crate::agent::run_control::RunControlService::in_memory(agent_run_store.clone());
        let run_group_service =
            codegg_core::agent_run_group::AgentRunGroupService::in_memory(agent_run_store.clone());
        let convergence_store: Arc<dyn codegg_core::agent_convergence::ConvergenceStore> =
            Arc::new(codegg_core::agent_convergence::InMemoryConvergenceStore::new());
        run_control.set_group_service_sync(run_group_service.clone());
        Self {
            pool,
            memory_store,
            memory_auto_consolidate: false,
            habit_root: None,
            daemon_data_root: None,
            legacy_agent,
            agent_run_store,
            run_control,
            run_group_service,
            convergence_store,
            turn_runtime,
            lsp_service: None,
            lsp_process_budget: None,
            workspace_services: None,
            worktree_service: Some(codegg_core::worktree_service::WorktreeService::memory(
                std::path::PathBuf::from(".codegg/worktrees"),
                Arc::new(codegg_core::workspace_services::WorkspaceLockTable::new()),
            )),
            // No pool means no durable permit store. The permit is a durable
            // authority; an in-memory one would be a second, weaker answer to
            // "who may write", which is exactly what this milestone is trying
            // not to create.
            writer_permit_service: None,
            session_launch_service: None,
            workspace_service_policy: WorkspaceServicePolicy::default(),
            job_store,
            schedule_store,
            recovery_policy: RecoveryPolicy::default(),
            daemon_generation: DaemonGeneration::new(),
            scheduler: None,
            submission: None,
            job_notification_service: None,
            ci_watch_service: None,
            continuation_service: None,
            ci_watch_driver: None,
            scheduler_config: crate::scheduler::config::ResolvedSchedulerConfig::default(),
            connection_manager: None,
            remote_target_policy: None,
            node_telemetry: None,
            run_store: None,
            search_runtime: None,
        }
    }

    /// Construct `CoreRuntimeDeps` with production SQLite-backed stores.
    ///
    /// This is the preferred constructor for daemons that have a pool.
    pub fn with_jobs(
        pool: sqlx::SqlitePool,
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
        memory_store: Option<Arc<crate::memory::MemoryStore>>,
    ) -> Self {
        let job_store: Arc<dyn JobStore> = Arc::new(SqliteJobStore::new(pool.clone()));
        let schedule_store: Arc<dyn ScheduleStore> = Arc::new(SqliteScheduleStore::new(
            pool.clone(),
            Arc::clone(&job_store),
        ));
        let connection_manager = default_connection_manager(&pool);
        let agent_run_store: Arc<dyn codegg_core::agent_run::AgentRunStore> = Arc::new(
            codegg_core::agent_run::SqliteAgentRunStore::new(pool.clone()),
        );
        let run_control = crate::agent::run_control::RunControlService::with_pool(
            agent_run_store.clone(),
            pool.clone(),
        );
        let run_group_service = codegg_core::agent_run_group::AgentRunGroupService::with_pool(
            agent_run_store.clone(),
            pool.clone(),
        );
        let convergence_store: Arc<dyn codegg_core::agent_convergence::ConvergenceStore> = Arc::new(
            codegg_core::agent_convergence::SqliteConvergenceStore::new(pool.clone()),
        );
        run_control.set_group_service_sync(run_group_service.clone());
        let worktree_service = codegg_core::worktree_service::WorktreeService::sqlite(
            pool.clone(),
            codegg_core::storage::DaemonPaths::default()
                .data_root()
                .join(codegg_core::worktree_service::DEFAULT_WORKTREE_DIRECTORY),
            Arc::new(codegg_core::workspace_services::WorkspaceLockTable::new()),
        )
        .with_owner_resolver(Arc::new(DurableWorktreeOwnerResolver {
            runs: agent_run_store.clone(),
            groups: Some(run_group_service.clone()),
        }))
        // Removing a managed checkout is not releasing a lease. A lease is held
        // by a running agent run; an idle session holds none, so without this
        // seam the checkout a session's working directory points at stays
        // removable and that session's next turn starts in a directory that no
        // longer exists. The service refuses while any non-archived session is
        // bound to the checkout's workspace, and refuses when it cannot find
        // out — an unreadable session store is not an empty one.
        .with_session_bindings(Arc::new(
            crate::core::worktree_session_bindings::SqliteWorktreeSessionBindings::new(
                pool.clone(),
            ),
        ));
        // The daemon owns the contained managed-worktree creation path.
        //
        // Without it, `WorktreeService::create_reserved` reaches `git worktree
        // add`, which is classified as requiring `CleanSmudgeFilter`
        // containment, and the Git execution policy refuses it — so managed
        // worktree creation always fails closed and a delegated
        // mutation-capable child in a Git repository cannot obtain its
        // isolated checkout.
        //
        // The creator is installed only when a Git executable can be pinned.
        // When it is absent the creation keeps failing closed, exactly as
        // before: there is no uncontained fallback, because an uncontained
        // creation would be a weaker guarantee presented as a stronger one.
        let worktree_service = match crate::git_contained_worktree::resolve_git_binary() {
            Some(git_binary) => worktree_service.with_contained_creator(Arc::new(
                crate::git_contained_worktree::ContainedGitWorktreeCreator::new(
                    git_binary,
                    crate::git_contained_worktree::default_worktree_scratch_root(),
                ),
            )),
            None => worktree_service,
        };
        // The permit service is the daemon's authority
        // for who may write to a managed checkout. It shares the daemon's pool
        // and the daemon's worktree service, so the scope it resolves is read
        // from the same authoritative records the rest of the daemon uses.
        //
        // The authorization seam is wired here, so
        // the permit resolves the writer's `file.modify` grant **for the
        // checkout's own project** through the daemon's authorization
        // service. Without it every writer that reached the authority held
        // the same blanket authority the local owner has — a team member with
        // no membership in the project, or a principal from another project,
        // wrote the checkout exactly as the owner does. The local owner keeps
        // its broad policy; every other principal is now decided by its own
        // grant, and a principal with no grant is refused.
        let writer_permit_service = crate::core::writer_permit::WriterPermitService::new(
            codegg_core::writer_permit::WriterPermitStore::new(pool.clone()),
            crate::core::writer_permit::WorktreePermitAuthority::new(worktree_service.clone())
                .with_groups(run_group_service.clone())
                .with_authorization(Arc::new(
                    codegg_core::authorization::AuthorizationService::new(
                        codegg_core::team::TeamStore::new(pool.clone()),
                    ),
                )),
        );
        Self {
            habit_root: None,
            pool: Some(pool.clone()),
            memory_store,
            memory_auto_consolidate: false,
            legacy_agent: LegacyAgentRuntimeDeps { subagent_pool },
            agent_run_store: agent_run_store.clone(),
            run_control,
            run_group_service,
            convergence_store,
            turn_runtime: Arc::new(crate::agent::turn_runtime::DefaultTurnRuntime),
            lsp_service: None,
            lsp_process_budget: None,
            workspace_services: None,
            worktree_service: Some(worktree_service),
            writer_permit_service: Some(writer_permit_service),
            session_launch_service: None,
            workspace_service_policy: WorkspaceServicePolicy::default(),
            job_store,
            schedule_store,
            recovery_policy: RecoveryPolicy::default(),
            daemon_generation: DaemonGeneration::new(),
            scheduler: None,
            submission: None,
            job_notification_service: None,
            ci_watch_service: None,
            continuation_service: None,
            ci_watch_driver: None,
            scheduler_config: crate::scheduler::config::ResolvedSchedulerConfig::default(),
            connection_manager,
            remote_target_policy: None,
            node_telemetry: None,
            run_store: None,
            search_runtime: None,
            daemon_data_root: None,
        }
    }

    /// Builder-style setter for the checkout writer permit service.
    ///
    /// The daemon owns exactly one of these; the
    /// pool-backed constructor installs one by default.
    pub fn with_writer_permit_service(
        mut self,
        service: Arc<crate::core::writer_permit::WriterPermitService>,
    ) -> Self {
        self.writer_permit_service = Some(service);
        self
    }

    /// Builder-style setter for the session launch service.
    ///
    /// The daemon owns exactly one of these; the constructor
    /// installs one when a pool is available.
    pub fn with_session_launch_service(
        mut self,
        service: Arc<crate::core::session_launch::SessionLaunchService>,
    ) -> Self {
        self.session_launch_service = Some(service);
        self
    }

    /// Builder-style setter for the turn runtime.
    pub fn with_turn_runtime(mut self, runtime: Arc<dyn TurnRuntime>) -> Self {
        self.turn_runtime = runtime;
        self
    }

    /// Builder-style setter for the shared LSP service.
    /// Install the daemon-owned run store used to audit
    /// daemon-effect commands as canonical `Run`s.
    /// Point the habit candidates at an explicit root.
    pub fn with_habit_root(mut self, root: std::path::PathBuf) -> Self {
        self.habit_root = Some(root);
        self
    }

    pub fn with_run_store(mut self, store: Arc<dyn codegg_core::run_store::RunStore>) -> Self {
        self.run_store = Some(store);
        self
    }

    /// Point the remote subsystem at an explicit daemon data root.
    pub fn with_daemon_data_root(mut self, root: std::path::PathBuf) -> Self {
        self.daemon_data_root = Some(root);
        self
    }

    pub fn with_search_runtime(
        mut self,
        runtime: crate::search_backend::SearchRuntimeContext,
    ) -> Self {
        self.search_runtime = Some(runtime);
        self
    }

    pub fn with_lsp_service(mut self, service: Arc<crate::lsp::service::LspService>) -> Self {
        self.lsp_process_budget = service.live_process_budget();
        self.lsp_service = Some(service);
        self
    }

    /// Builder-style setter for the workspace services registry.
    pub fn with_workspace_services(mut self, services: Arc<WorkspaceServiceRegistry>) -> Self {
        self.workspace_services = Some(services);
        self
    }

    /// Builder-style setter for the workspace service policy.
    pub fn with_workspace_service_policy(mut self, policy: WorkspaceServicePolicy) -> Self {
        self.workspace_service_policy = policy;
        self
    }

    /// Builder-style setter for the global admission scheduler.
    pub fn with_scheduler(
        mut self,
        scheduler: Arc<crate::scheduler::JobScheduler>,
        config: crate::scheduler::config::ResolvedSchedulerConfig,
    ) -> Self {
        self.scheduler = Some(scheduler);
        self.scheduler_config = config;
        self
    }

    pub fn with_submission(
        mut self,
        submission: Arc<crate::scheduler::JobSubmissionService>,
    ) -> Self {
        self.submission = Some(submission);
        self
    }

    pub fn with_run_control(
        mut self,
        run_control: Arc<crate::agent::run_control::RunControlService>,
    ) -> Self {
        self.run_control = run_control;
        self
    }

    /// Install the daemon-owned lazy provider-connection manager.
    pub fn with_connection_manager(
        mut self,
        manager: Arc<crate::core::provider_connections::ConnectionManager>,
    ) -> Self {
        self.connection_manager = Some(manager);
        self
    }
}

#[cfg(test)]
mod lsp_process_budget_tests {
    use super::*;

    #[test]
    fn daemon_dependencies_retain_the_shared_lsp_live_process_budget() {
        let budget = Arc::new(egglsp::launch::LspLiveProcessBudget::new(3).unwrap());
        let service =
            crate::lsp::service::LspService::new_arc_with_launcher_and_live_process_budget(
                egglsp::config::LspConfig::Disabled(false),
                Arc::new(egglsp::launch::DirectLspProcessLauncher),
                Some(budget.clone()),
            );
        let deps = CoreRuntimeDeps::new(None, None, None).with_lsp_service(service);
        assert!(Arc::ptr_eq(
            &deps.lsp_process_budget.expect("daemon budget"),
            &budget
        ));
    }
}
