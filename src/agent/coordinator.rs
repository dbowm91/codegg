//! Coordinator-owned runtime seams for the agent turn.
//!
//! `AgentLoop` is deliberately small in authority: it owns the turn identity,
//! lifecycle sequencing, and live control channels.  The concrete provider,
//! context, tool, recovery, persistence, and projection capabilities are
//! retained in this bundle so they have one explicit construction boundary.
//! The bundle is not a second policy engine; each member remains the handle to
//! the canonical owner documented by `architecture/agent.md`.

use crate::agent::progress_recovery::RecoveryController;
use crate::agent::router::ModelRouter;
use crate::agent::Agent;
use crate::bus::events::AppEvent;
use crate::config::schema::{Config, ContextPackerConfig, ContextPolicyConfig, ToolDeferralConfig};
use crate::context::compaction::ContextTracker;
use crate::context::policy::ContextPolicyRuntimeState;
use crate::context::{ContextArtifactStore, ContextCacheStats, ProjectionConfig};
use crate::permission::PermissionChecker;
use crate::provider::{Provider, ToolDefinition};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{broadcast, RwLock};

pub(super) type ToolDefCache = (
    Option<String>,
    bool,
    bool,
    String,
    u64,
    String,
    bool,
    Option<ToolDeferralConfig>,
    Vec<ToolDefinition>,
    Vec<ToolDefinition>,
);

/// All long-lived capabilities used by one loop.
///
/// Keeping these handles together makes the ownership boundary visible at the
/// type level.  In particular, the loop does not present provider, tool,
/// context, recovery, snapshot, goal, and projection policy as independent
/// fields that can be initialized or replaced piecemeal.
pub(super) struct AgentLoopServices {
    pub(super) provider: Box<dyn Provider>,
    /// Optional runtime inference feedback for provider connection
    /// qualification. Present only when this turn is bound to a
    /// concrete durable provider connection revision; `None` for turns that
    /// are not, in which case nothing is inferred and nothing is written.
    pub(super) credential_observer:
        Option<super::provider_qualification::SharedProviderCredentialObserver>,
    /// The session's pending compaction request. `None`
    /// for a loop that is not bound to a session's runtime.
    pub(super) compaction_requested: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// The in-execution capture of a durable delegated run's transcript.
    ///
    /// Present only when this turn belongs to a durable delegated run; `None`
    /// for every other turn, in which case the loop records nothing and its
    /// behaviour is unchanged.
    pub(super) transcript_capture:
        Option<Arc<dyn super::transcript_capture::AgentRunTranscriptCapture>>,
    pub(super) permission_checker: PermissionChecker,
    pub(super) tool_registry: crate::tool::ToolRegistry,
    pub(super) hook_registry: Option<Arc<crate::hooks::HookRegistry>>,
    pub(super) context_tracker: ContextTracker,
    pub(super) progress_recovery: RecoveryController,
    pub(super) mcp_service: Option<Arc<RwLock<crate::mcp::McpService>>>,
    /// Explicit runtime-owned search/MCP context, derived at
    /// loop construction from the loop's `Config` plus its daemon-owned
    /// MCP handle. Capability gates and MCP exposure policy read this
    /// instead of the deprecated process-global slots.
    pub(super) search_runtime: crate::search_backend::SearchRuntimeContext,
    pub(super) tool_def_cache: Option<ToolDefCache>,
    pub(super) deferred_tool_definitions: Vec<ToolDefinition>,
    pub(super) model_router: ModelRouter,
    pub(super) semantic_router: super::semantic_router::SemanticRouter,
    pub(super) provider_registry: Arc<crate::provider::ProviderRegistry>,
    pub(super) snapshot_manager: Option<crate::snapshot::SnapshotManager>,
    pub(super) checkpoint_manager: Option<crate::snapshot::checkpoint::EditCheckpointManager>,
    pub(super) file_change_rx: broadcast::Receiver<AppEvent>,
    pub(super) usage_store: Option<Arc<crate::session::UsageStore>>,
    /// Durable session transcript sink. `None` when the loop was built without
    /// a pool (headless exec, one-shot CLI, subagents), and present but a no-op
    /// for synthetic session ids that have no `session` row — see
    /// [`crate::session::MessageStore::append_batch`].
    pub(super) message_store: Option<Arc<crate::session::MessageStore>>,
    pub(super) security_service: crate::security::service::SecurityService,
    pub(super) command_preflight: Option<crate::preflight::PreflightService>,
    pub(super) todo_state: Arc<tokio::sync::Mutex<crate::task_state::TodoState>>,
    pub(super) task_state_policy: crate::model_profile::types::TaskStatePolicy,
    pub(super) todo_pool: Option<sqlx::SqlitePool>,
    pub(super) event_store: Option<Arc<crate::session::EventStore>>,
    pub(super) execution_policy: Option<crate::agent::policy::ExecutionPolicy>,
    pub(super) artifact_store: Arc<dyn ContextArtifactStore>,
    pub(super) projection_config: ProjectionConfig,
    pub(super) context_packer_config: ContextPackerConfig,
    pub(super) context_policy_config: ContextPolicyConfig,
    pub(super) context_cache_stats: ContextCacheStats,
    pub(super) context_plan_cache_key: Option<String>,
    pub(super) prompt_compiler_fingerprint: Option<String>,
    pub(super) base_request_tools: Vec<ToolDefinition>,
    pub(super) tool_definition_refresh_token: Option<String>,
    pub(super) context_policy_runtime: ContextPolicyRuntimeState,
    pub(super) decision_engine: Arc<dyn codegg_core::decision::DecisionEngine>,
    pub(super) tool_advisor_mode: crate::tool_advisor::AdvisorMode,
    pub(super) tool_advisor_threshold: f64,
    pub(super) tool_advisor_max_promotions: usize,
    pub(super) tool_advisor_schema_budget: usize,
    pub(super) runtime_asset_pin:
        Option<Arc<std::sync::Mutex<crate::agent::asset_snapshot::RuntimeAssetPin>>>,
    pub(super) tool_broker: Arc<crate::tool::ToolBroker>,
    /// The checkout writer fence for this loop.
    ///
    /// The loop hands this to every tool execution context it builds, so a
    /// native writer can ask the daemon whether it may touch the checkout.
    /// `None` means the loop has no resolved scope — a headless or CLI path
    /// — and the native writers keep their older behaviour.
    pub(super) writer_fence: Option<crate::tool::writer_fence::SharedWriterFence>,
    /// The process admission policy for this loop.
    ///
    /// The loop hands this to every tool execution context it builds, so a
    /// process-capable tool can ask the daemon whether it may start a
    /// process in the checkout this loop is bound to. `None` means the loop
    /// has no resolved scope and processes are unrestricted.
    pub(super) process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
    pub(super) notification_service:
        Option<Arc<crate::scheduler::tool_program_notifications::ToolProgramNotificationService>>,
    pub(super) job_notification_service:
        Option<Arc<crate::scheduler::job_notifications::JobNotificationService>>,
    pub(super) ci_watch_service: Option<Arc<crate::scheduler::ci_watch::CiWatchService>>,
    pub(super) run_control: Option<Arc<crate::agent::run_control::RunControlService>>,
    pub(super) goal_store: Option<Arc<crate::goal::GoalStore>>,
    pub(super) habit_store: Option<Arc<codegg_core::memory::habit::HabitStore>>,
    pub(super) agents: HashMap<String, Agent>,
    pub(super) config: Config,
    /// User-facing approval mode for escalation routing. Defaults to
    /// `Interactive`; daemon turns resolve the persisted principal
    /// preference before construction. Approval and sandbox are separate
    /// fields: changing one never changes the other.
    pub(super) approval_mode: codegg_core::approval::ApprovalMode,
    /// Filesystem containment profile. Separate from approval mode;
    /// the preference is durable and part of the captured snapshot, and
    /// production enforcement wiring is not yet connected.
    pub(super) sandbox_profile: codegg_core::approval::SandboxProfile,
    /// Principal network policy, independent from filesystem profile.
    pub(super) network_intent: codegg_core::approval::NetworkIntent,
    /// Daemon-owned live policy projection shared with active turns. `None`
    /// on pool-less/test loops that use the fixed fields above.
    pub(super) live_policy: Option<Arc<codegg_core::approval::LivePolicyRegistry>>,
    /// Principal key for [`Self::live_policy`]. Required with the registry.
    pub(super) policy_principal_id: Option<String>,
    pub(super) human_approval_channel: bool,
}

/// Explicit lifecycle states used by the coordinator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TurnPhase {
    Admission,
    ContextPreparation,
    ProviderInvocation,
    ToolExecution,
    Recovery,
    Completion,
}

/// Bounded transient sequencing state. Durable run state remains owned by the
/// run-control and RunStore services.
#[derive(Debug, Clone, Copy)]
pub(super) struct TurnLifecycle {
    phase: TurnPhase,
    turn_index: usize,
}

impl TurnLifecycle {
    pub(super) fn new() -> Self {
        Self {
            phase: TurnPhase::Admission,
            turn_index: 0,
        }
    }

    pub(super) fn begin_turn(&mut self, turn_index: usize) {
        self.turn_index = turn_index;
        self.phase = TurnPhase::ContextPreparation;
    }

    pub(super) fn set_phase(&mut self, phase: TurnPhase) {
        self.phase = phase;
    }

    #[cfg(test)]
    pub(super) fn phase(&self) -> TurnPhase {
        self.phase
    }

    #[cfg(test)]
    pub(super) fn turn_index(&self) -> usize {
        self.turn_index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_exposes_typed_phase_transitions() {
        let mut lifecycle = TurnLifecycle::new();
        assert_eq!(lifecycle.phase(), TurnPhase::Admission);
        lifecycle.begin_turn(3);
        assert_eq!(lifecycle.phase(), TurnPhase::ContextPreparation);
        assert_eq!(lifecycle.turn_index(), 3);
        lifecycle.set_phase(TurnPhase::ProviderInvocation);
        assert_eq!(lifecycle.phase(), TurnPhase::ProviderInvocation);
        lifecycle.set_phase(TurnPhase::ToolExecution);
        lifecycle.set_phase(TurnPhase::Recovery);
        lifecycle.set_phase(TurnPhase::Completion);
        assert_eq!(lifecycle.phase(), TurnPhase::Completion);
    }
}
