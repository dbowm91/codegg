use std::sync::Arc;

use sqlx::SqlitePool;

use crate::config::schema::Config;
use crate::context::{ContextArtifactStore, FileArtifactStore};
use crate::model_profile::types::TaskStatePolicy;
use crate::tool::integrated_config;
use crate::tool::{ToolRegistry, ToolRegistryOptions};

use codegg_core::workspace::ExecutionContext;

/// The daemon-issued connection identity used when a durable origin
/// attribution is restored into a principal.
///
/// The attribution row carries the principal, kind,
/// auth method, and transport class; it does not carry the connection that
/// owned the binding, because the restored principal outlives that
/// connection. A fixed daemon-owned id records that the restoration was
/// performed by the daemon rather than by a live transport.
pub const RESTORED_ORIGIN_CLIENT_ID: &str = "codegg-daemon-origin";

/// Restore the transport-bound principal recorded in a durable origin
/// attribution.
///
/// The attribution row was written by the daemon at
/// the request admission boundary with [`codegg_core::authorization::OriginAttribution::from_authority`],
/// from the transport-bound principal and its authorization decision. This
/// is therefore lossless restoration of already-admitted durable
/// attribution — not synthesis from a request payload, a tool argument, or
/// model output. The caller must supply the row it read from the durable
/// store.
pub fn principal_from_origin_attribution(
    attribution: &codegg_core::authorization::OriginAttribution,
) -> codegg_core::transport_auth::AuthenticatedPrincipal {
    codegg_core::transport_auth::AuthenticatedPrincipal::reconstructed(
        attribution.origin_principal.clone(),
        attribution.origin_kind,
        attribution.auth_method,
        attribution.transport_class,
        RESTORED_ORIGIN_CLIENT_ID,
    )
}

/// Read the durable origin attribution for a scope and restore it as a
/// trusted execution-audit context.
///
/// The daemon writes the transport-bound principal and
/// its authorization decision into the durable origin-attribution store at
/// the admission boundary. This reads that row back and rebuilds the trusted
/// context from it — lossless restoration of already-admitted attribution,
/// never synthesis from a request payload, a tool argument, or model output.
///
/// `Ok(None)` means the scope named no actor: there is no row, or the row
/// carries the explicit legacy marker, which names no team identity and must
/// not be promoted into one.
pub async fn resolve_origin_execution_audit(
    pool: &SqlitePool,
    scope_kind: &str,
    scope_id: &str,
    chain: codegg_core::audit_instrumentation::AuditChainContext,
) -> Result<
    Option<codegg_core::audit_instrumentation::TrustedExecutionAuditContext>,
    codegg_core::error::StorageError,
> {
    let store = codegg_core::authorization::OriginAttributionStore::new(pool.clone());
    let attribution = store.get(scope_kind, scope_id).await?;
    let Some(attribution) = attribution else {
        return Ok(None);
    };
    if attribution.is_legacy() {
        return Ok(None);
    }
    let principal = principal_from_origin_attribution(&attribution);
    let provenance = codegg_core::audit::AuditDecisionProvenance::new(
        attribution.decision_id.clone(),
        attribution.correlation_id.clone(),
        attribution.policy.as_str(),
        None,
    );
    // The attribution owns the correlation id: the chain names the scope the
    // attribution was recorded for, and the two must not drift apart.
    let mut chain = chain;
    chain.correlation_id = Some(attribution.correlation_id.clone());
    Ok(Some(
        codegg_core::audit_instrumentation::TrustedExecutionAuditContext::new(
            &principal,
            &provenance,
            chain,
        ),
    ))
}

/// Immutable runtime-asset context captured for one session/turn tool
/// registry. The snapshot is fixed for the turn; the pin records only
/// path-free activation digests.
#[derive(Default)]
pub struct RuntimeAssetContext {
    pub snapshot: Option<Arc<crate::agent::asset_snapshot::ProjectAssetSnapshot>>,
    pub pin: Option<Arc<std::sync::Mutex<crate::agent::asset_snapshot::RuntimeAssetPin>>>,
}

/// Session-scoped inputs shared by the scheduler-backed task tool and the
/// immutable runtime-asset surface.
#[derive(Default)]
pub struct SessionToolContext {
    /// Captured durable session default directory for this turn.
    pub working_directory: Option<std::path::PathBuf>,
    pub submission: Option<Arc<crate::scheduler::JobSubmissionService>>,
    pub agent_run_store: Option<Arc<dyn codegg_core::agent_run::AgentRunStore>>,
    pub run_control: Option<Arc<crate::agent::run_control::RunControlService>>,
    pub run_group_service: Option<Arc<codegg_core::agent_run_group::AgentRunGroupService>>,
    pub convergence_store: Option<Arc<dyn codegg_core::agent_convergence::ConvergenceStore>>,
    pub project_id: Option<codegg_core::identity::ProjectId>,
    pub repository_id: Option<codegg_core::identity::RepositoryId>,
    pub turn_id: Option<String>,
    pub runtime_assets: RuntimeAssetContext,
    pub notification_service:
        Option<Arc<crate::scheduler::tool_program_notifications::ToolProgramNotificationService>>,
    pub job_notification_service:
        Option<Arc<crate::scheduler::job_notifications::JobNotificationService>>,
    pub ci_watch_service: Option<Arc<crate::scheduler::ci_watch::CiWatchService>>,
    pub workspace_locks: Option<Arc<codegg_core::workspace_services::WorkspaceLockTable>>,
    /// Daemon-resolved LSP service shared by prompt context collection and
    /// the model-facing LSP tool. `None` preserves explicit unavailable
    /// behavior for runtimes without LSP.
    pub lsp_service: Option<Arc<crate::lsp::service::LspService>>,
    /// Daemon-owned canonical document state used to serialize preview apply.
    pub document_service: Option<Arc<crate::document_service::DocumentService>>,
    /// Explicit runtime-owned search/MCP context. When `Some`,
    /// search/evidence wrappers execute against this context instead of
    /// any process-global slot. Turn construction bootstraps this
    /// before building the registry; when `None`, the registry falls
    /// back to an isolated config-derived default context.
    pub search_runtime: Option<crate::search_backend::SearchRuntimeContext>,
    /// Turn-resolved provider + model handed to the `research` tool so its
    /// model-backed phases (evidence extraction, claim construction, semantic
    /// verification) actually execute. `None` leaves research on its
    /// deterministic fallbacks. Both fields must be `Some` to take effect.
    pub research_provider: Option<Arc<dyn crate::provider::Provider>>,
    /// Model id paired with [`Self::research_provider`].
    pub research_model: Option<String>,
    /// Execution-reliability: resolved sandbox profile for this
    /// session/turn. `None` means the `WorkspaceWrite` default. Daemon
    /// turn construction threads the persisted principal preference here;
    /// child construction narrows it against the parent ceiling.
    pub sandbox_profile: Option<codegg_core::approval::SandboxProfile>,
    pub memory_store: Option<Arc<codegg_core::memory::MemoryStore>>,
    pub project_identity: Option<String>,
    pub extension_catalog: Option<Arc<crate::plugin::marketplace::MarketplaceService>>,
    /// The process admission policy for this session's
    /// checkout scope.
    ///
    /// `None` leaves the session on the ordinary profile, where processes
    /// are unrestricted.
    pub process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
    /// Remote execution binding when this registry is being built for a
    /// remote workspace session. The registry is constructed over a local
    /// coordinator template and then converted into a remote proxy registry.
    pub remote_execution: Option<Arc<crate::core::remote_execution::RemoteExecutionBinding>>,
}

/// Build a session-scoped [`ToolRegistry`] with default tools, goal tools,
/// and the optional task tool (when a task tool runtime is available).
///
/// Returns the registry and a shared artifact store. The artifact store
/// is used both by `context_read` (registered in the registry when
/// context projection is enabled) and by the agent loop for capturing
/// tool output artifacts.
///
/// `execution` is the immutable daemon-resolved workspace context. The
/// factory anchors the per-session `RunStore` at
/// `<workspace_root>/.codegg/runs` instead of inferring it from process
/// cwd. Pre-Phase-2 callers without an execution context should use the
/// `_legacy_no_workspace_root` variant, which is reserved for tests that
/// have not yet been migrated and explicitly opt out.
///
/// This function consolidates tool construction that was previously inline
/// in `CoreDaemon`. It serves as a seam so that `core/daemon.rs` does not
/// need to import individual tool types directly.
pub fn build_session_tool_registry(
    config: &Config,
    pool: Option<SqlitePool>,
    session_id: &str,
    task_tool_runtime: Option<&crate::agent::task_tool_runtime::TaskToolRuntime>,
    task_state_policy: TaskStatePolicy,
    parent_model: Option<String>,
    execution: Arc<ExecutionContext>,
    session_context: SessionToolContext,
) -> (ToolRegistry, Arc<dyn ContextArtifactStore>) {
    build_session_tool_registry_with_run_store_root(
        config,
        pool,
        session_id,
        task_tool_runtime,
        task_state_policy,
        parent_model,
        execution,
        session_context,
        None,
    )
}

/// Build the canonical session registry with an explicit optional run-store root.
/// The execution node uses its own disposable scratch directory; ordinary sessions
/// retain the workspace-local default above.
// Keep this established public wiring signature explicit; bundling its resolved inputs would
// churn the API and callers for this lint alone.
#[allow(clippy::too_many_arguments)]
pub fn build_session_tool_registry_with_run_store_root(
    config: &Config,
    pool: Option<SqlitePool>,
    session_id: &str,
    task_tool_runtime: Option<&crate::agent::task_tool_runtime::TaskToolRuntime>,
    task_state_policy: TaskStatePolicy,
    parent_model: Option<String>,
    execution: Arc<ExecutionContext>,
    session_context: SessionToolContext,
    run_store_root: Option<std::path::PathBuf>,
) -> (ToolRegistry, Arc<dyn ContextArtifactStore>) {
    build_session_tool_registry_with_run_store_root_and_search_session(
        config,
        pool,
        session_id,
        task_tool_runtime,
        task_state_policy,
        parent_model,
        execution,
        session_context,
        run_store_root,
        crate::tool::tool_search::ToolSearchSession::new(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_session_tool_registry_with_run_store_root_and_search_session(
    config: &Config,
    pool: Option<SqlitePool>,
    session_id: &str,
    task_tool_runtime: Option<&crate::agent::task_tool_runtime::TaskToolRuntime>,
    task_state_policy: TaskStatePolicy,
    parent_model: Option<String>,
    execution: Arc<ExecutionContext>,
    session_context: SessionToolContext,
    run_store_root: Option<std::path::PathBuf>,
    tool_search_session: crate::tool::tool_search::ToolSearchSession,
) -> (ToolRegistry, Arc<dyn ContextArtifactStore>) {
    let SessionToolContext {
        working_directory,
        submission,
        agent_run_store,
        run_control,
        run_group_service,
        convergence_store,
        project_id,
        repository_id,
        turn_id,
        runtime_assets: asset_context,
        notification_service,
        job_notification_service,
        ci_watch_service,
        workspace_locks,
        lsp_service,
        document_service,
        search_runtime,
        research_provider,
        research_model,
        sandbox_profile,
        memory_store,
        project_identity,
        extension_catalog,
        process_admission,
        remote_execution,
    } = session_context;
    let is_remote = remote_execution.is_some();
    let todo_state = Arc::new(tokio::sync::Mutex::new(crate::task_state::TodoState::new()));
    let preview_apply_locks = workspace_locks.clone();
    let preview_apply_lsp_service = lsp_service.clone();

    // Determine whether context_read should be registered.
    let ctx_config = config.context.as_ref();
    let artifact_store_enabled = ctx_config.and_then(|c| c.artifact_store).unwrap_or(true);
    let _project_enabled = ctx_config
        .and_then(|c| c.project_tool_outputs)
        .unwrap_or(true);
    let context_read_enabled = artifact_store_enabled;

    let artifact_store: Arc<dyn ContextArtifactStore> =
        Arc::new(FileArtifactStore::new(&execution.workspace_root));

    let integrated = integrated_config::resolve_integrated_config(config);

    // Explicit search/MCP runtime context: prefer the
    // bootstrapped context threaded through `SessionToolContext`,
    // otherwise derive an isolated config-only context (no shared
    // service). Neither path reads the deprecated process-global slots.
    let search_runtime = search_runtime.or_else(|| {
        Some(crate::search_backend::SearchRuntimeContext::from_config(
            &config.search.clone().unwrap_or_default(),
        ))
    });

    // Bind run-store access to the execution workspace, never process-global cwd.
    let run_store: Option<Arc<dyn codegg_core::run_store::RunStore>> = {
        let root =
            run_store_root.unwrap_or_else(|| execution.workspace_root.join(".codegg").join("runs"));
        let store = codegg_core::run_store::FsRunStore::new(root);
        Some(Arc::new(store) as Arc<dyn codegg_core::run_store::RunStore>)
    };

    // Build the private index publication backend. The journal lives
    // in the **daemon's** session pool, which is the same pool the startup
    // reconciler reads, so a publication recorded by a turn is resolvable by
    // the next daemon start.
    //
    // The backend is absent — and the `Add` mutation therefore refused —
    // when there is no pool or no pinned Git executable. It is never
    // downgraded to the legacy in-place `git add` route, which cannot be
    // made compare-and-swap safe.
    let publication: Option<Arc<crate::git_publication::GitIndexPublisher>> =
        match (pool.clone(), crate::git_publication::resolve_git_binary()) {
            (Some(pool), Some(git_binary)) => {
                let store = Arc::new(codegg_core::git_publication::GitIndexPublicationStore::new(
                    pool,
                ));
                let staging = Arc::new(crate::git_publication::ContainedGitIndexStaging::new(
                    git_binary,
                ));
                Some(Arc::new(crate::git_publication::GitIndexPublisher::new(
                    store,
                    crate::git_publication::default_publication_scratch_root(),
                    staging,
                    std::time::Duration::from_secs(30),
                )))
            }
            (None, _) => None,
            (_, None) => None,
        };

    let mut tool_registry = ToolRegistry::with_options_and_tool_search_session(
        ToolRegistryOptions {
            git_read_only: None,
            tool_advisor: config.tool_advisor.clone(),
            decision_engine: config.decision_engine.clone(),
            todo_state: Some(todo_state),
            todo_policy: Some(task_state_policy),
            pool: pool.clone(),
            session_id: Some(session_id.to_string()),
            lsp_service,
            document_service: document_service.clone(),
            lsp_preview_registry: None,
            tool_backends: crate::tool::ToolBackendConfig::from_config(config),
            browser: config.browser.clone(),
            context_artifact_store: if context_read_enabled {
                Some(artifact_store.clone())
            } else {
                None
            },
            context_session_id: if context_read_enabled {
                Some(session_id.to_string())
            } else {
                None
            },
            context_read_enabled,
            lsp_cache_config: crate::tool::convert_lsp_cache_config(&config.lsp_semantic_cache),
            evidence_config: integrated.evidence,
            deterministic_config: integrated.deterministic,
            preflight_config: integrated.preflight,
            run_store,
            publication,
            submission: submission.clone(),
            command_intent: config.command_intent.clone(),
            windows_shell: config.shell.as_ref().and_then(|shell| shell.windows_shell),
            workspace_root: Some(execution.workspace_root.clone()),
            working_directory: working_directory.clone(),
            child_git_policy: None,
            asset_snapshot: asset_context.snapshot,
            asset_pin: asset_context.pin,
            notification_service,
            job_notification_service: job_notification_service.clone(),
            ci_watch_service,
            search_runtime,
            research_provider,
            research_model,
            sandbox_profile,
            memory_store,
            memory_read_scope: Some(
                if is_remote {
                    codegg_core::memory::MemoryReadScope::resolve(project_id.as_ref(), None)
                } else {
                    codegg_core::memory::MemoryReadScope::resolve(
                        project_id.as_ref(),
                        Some(&execution.workspace_root),
                    )
                }
                .with_session_id(session_id),
            ),
            project_identity,
            extension_catalog,
            // Carry the process admission policy into the
            // registry so the broker's final dispatch and every tool's
            // pre-spawn check see the same authority.
            process_admission: if is_remote {
                None
            } else {
                process_admission.clone()
            },
        },
        tool_search_session,
    );
    // This refusing stub is installed only on the owning session registry.
    // Delegated loops build an independent narrowed registry and cannot advertise it.
    tool_registry.register(crate::advisor::AdvisorTool);

    if !is_remote {
        if let (Some(pool), Some(session_id), Some(root)) = (
            pool.clone(),
            Some(session_id.to_owned()),
            Some(execution.workspace_root.clone()),
        ) {
            // The proposal tool writes the promotion
            // record into the daemon's own store, keyed on the canonical
            // workspace. The rooted tool replaces the unrooted registration the
            // base registry carries, so the tool can never record a proposal
            // against a namespace the daemon does not own.
            tool_registry.register(crate::tool::skill_proposal::SkillProposalTool::new(
                pool.clone(),
                execution.workspace_id.as_str(),
                execution.workspace_root.clone(),
                crate::core::daemon_skills::default_habit_root(),
            ));
            // `Present` verifies a declared
            // deliverable against the turn's durable edit checkpoint before the
            // declaration is recorded. It is registered here, in the daemon's
            // per-turn registry, and deliberately NOT in
            // `ToolRegistry::with_defaults`: a delegated child builds its registry
            // through `with_options`, so this is the same denial mechanism that
            // keeps every unreviewed tool out of a child. A child's result is
            // machine-derived from Git state; a model-authored declaration about
            // the same work would be a second, weaker claim.
            tool_registry.register(crate::tool::present::PresentTool::new(
                execution.workspace_root.clone(),
                execution.workspace_id.as_str().to_owned(),
                session_id.clone(),
                turn_id.clone(),
                Some(Arc::new(
                    crate::snapshot::checkpoint::EditCheckpointManager::new(
                        pool.clone(),
                        execution.workspace_root.clone(),
                    ),
                )),
            ));
            tool_registry.register(
                crate::tool::session_working_directory::SessionWorkingDirectoryTool::new(
                    pool, session_id, root,
                ),
            );
        }
    }

    // Register the model-facing checked LSP apply adapter only when
    // every daemon-owned dependency is present. The adapter shares the same
    // service and preview handle as `lsp`; it never reconstructs a preview
    // from model input or routes through a synthetic CoreRequest.
    if !is_remote {
        if let (
            Some(pool_for_preview_apply),
            Some(workspace_locks_for_preview_apply),
            Some(lsp_service_for_preview_apply),
            Some(preview_registry),
        ) = (
            pool.clone(),
            preview_apply_locks,
            preview_apply_lsp_service,
            tool_registry.lsp_preview_registry(),
        ) {
            tool_registry.register(crate::tool::lsp_preview_apply::LspPreviewApplyTool::new(
                pool_for_preview_apply,
                execution.workspace_root.clone(),
                execution.workspace_id.as_str().to_owned(),
                session_id.to_owned(),
                turn_id.clone(),
                workspace_locks_for_preview_apply,
                lsp_service_for_preview_apply,
                document_service.clone(),
                preview_registry,
            ));
        }
    }

    // Register the task/subagent tool when a runtime is available.
    if let Some(runtime) = task_tool_runtime {
        let task_tool = crate::tool::task::TaskTool::new(
            runtime.store(),
            runtime.spawner(),
            Some(session_id.to_string()),
            Vec::new(),
        )
        .with_spawnable_agents(runtime.spawnable_agent_names())
        .with_parent_model(parent_model.clone())
        .with_default_working_directory(if is_remote {
            None
        } else {
            working_directory.clone()
        })
        .with_remote_execution(remote_execution.clone())
        .with_orchestration_config(config.orchestration.clone())
        .with_workspace_locks(workspace_locks)
        .with_turn_owner(session_id.to_string(), turn_id.clone().unwrap_or_default())
        .with_max_depth(
            config
                .subagent
                .as_ref()
                .and_then(|s| s.max_depth)
                .unwrap_or(3) as u32,
        );
        let task_tool = if let Some(seconds) = config
            .subagent
            .as_ref()
            .and_then(|settings| settings.wall_clock_timeout_secs)
        {
            task_tool.with_max_wall_clock_secs(seconds)
        } else {
            task_tool
        };
        let task_tool = if is_remote {
            task_tool
                .with_agent_run_store_opt(agent_run_store.clone())
                .with_run_control_opt(run_control.clone())
                .with_run_group_service(run_group_service.clone())
                .with_convergence_store(convergence_store.clone())
                .with_project_context(project_id.clone(), repository_id.clone(), turn_id.clone())
        } else if let Some(submission) = submission {
            task_tool
                .with_submission(submission, execution.workspace_root.clone())
                .with_agent_run_store_opt(agent_run_store.clone())
                .with_run_control_opt(run_control.clone())
                .with_run_group_service(run_group_service.clone())
                .with_convergence_store(convergence_store.clone())
                .with_project_context(project_id.clone(), repository_id.clone(), turn_id.clone())
        } else {
            task_tool
        };
        let task_tool =
            task_tool
                .with_workspace_id(Some(execution.workspace_id.clone()))
                .with_workstream_claim_store(pool.as_ref().map(|pool| {
                    codegg_core::workstream_claim::WorkstreamClaimStore::new(pool.clone())
                }))
                // The durable notifier: a delegated run subscribes for its own
                // terminal notice, so the orchestrator hears about the child even
                // when its turn has already ended.
                .with_job_notifications(job_notification_service.clone())
                // The durable delegated transcript: a continuation seeds its
                // child from the transcript as it was recorded, so the tool
                // needs to read the store back.
                .with_transcript_store(pool.as_ref().map(|pool| {
                    std::sync::Arc::new(
                        codegg_core::agent_run_transcript::SqliteAgentRunTranscriptStore::new(
                            pool.clone(),
                        ),
                    )
                        as std::sync::Arc<
                            dyn codegg_core::agent_run_transcript::AgentRunTranscriptStore,
                        >
                }));
        tool_registry.register(task_tool);
    }

    // Register the agent WorkOrder tool when durability + project
    // scope are available. Distinct from TaskTool delegation: this creates
    // durable future sessions through the canonical WorkOrderService, never
    // live child runs. The bound project/session/turn/effective-model are
    // daemon-resolved; per-call ceilings come from ToolExecutionContext.
    if let (Some(pool_for_work_order), Some(work_order_project)) =
        (pool.clone(), project_id.clone())
    {
        let work_order_tool =
            crate::tool::work_order::WorkOrderTool::new(Some(pool_for_work_order))
                .with_project(Some(work_order_project))
                .with_turn_owner(session_id.to_string(), turn_id.clone().unwrap_or_default())
                .with_effective_model(parent_model.clone());
        tool_registry.register(work_order_tool);
    }

    // Register goal tools.
    if let Some(p) = pool {
        tool_registry.register(crate::tool::goal::GoalGetTool::new(
            p.clone(),
            session_id.to_string(),
        ));
        tool_registry.register(crate::tool::goal::GoalUpdateProgressTool::new(
            p.clone(),
            session_id.to_string(),
        ));
        tool_registry.register(crate::tool::goal::GoalRequestCompletionTool::new(
            p,
            session_id.to_string(),
        ));
    }

    (tool_registry, artifact_store)
}
