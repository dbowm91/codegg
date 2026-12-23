//! `CoreDaemon` request-family ownership map.
//!
//! `CoreDaemon` remains the single daemon composition/lifecycle authority.
//! [`DaemonRequestFamily::of`] is the only request-to-owner routing table:
//! the thin dispatcher in `super::daemon` routes each envelope to exactly
//! one family handler on the same daemon-owned state. Chat, team,
//! interactive-process, and work-order requests are classified here for
//! documentation but are served before the router.
//!
//! | Family | Owner module | Responsibility |
//! |---|---|---|---|
//! | `assets` | `daemon_assets.rs` | runtime-asset refresh/status over the daemon-owned AssetRefreshCoordinator |
//! | `providers` | `daemon_providers.rs` | Eggpool provisioning and provider-connection lifecycle over the daemon-owned provisioner |
//! | `sessions` | `daemon_sessions.rs` | session CRUD, selection reads, message reads, and import/export over daemon-owned session stores |
//! | `turns` | `daemon_turns.rs` | turn submit/cancel/steer, agent/model selection writes, permission/question responses, and transport lifecycle |
//! | `jobs` | `daemon_jobs.rs` | durable jobs, schedules, run records, tool-program inspection, and legacy task shims over the scheduler/job stores |
//! | `projects` | `daemon_projects.rs` | project catalog, workspace registry/services, managed worktrees, and daemon/workspace snapshots |
//! | `goals` | `daemon_goals.rs` | session goals, todos, and edit checkpoints over daemon-owned stores |
//! | `projection` | `daemon_projection.rs` | projection replay plus ephemeral presence leases |
//! | `ops` | `daemon_ops.rs` | audit, memory, and notification routing over daemon-owned stores |
//! | `chat` | `daemon.rs::handle_chat_request` (pre-router, boxed) | durable project chat channels/messages/actions |
//! | `team` | `daemon_team.rs::handle_team_request` (pre-router, boxed) | canonical project membership + LocalOwner principal/device-token administration |
//! | `interactive` | `daemon.rs::run_interactive_request` (pre-router, spawned task) | bounded attach/resume over the scheduler admission controller |
//! | `work_orders` | `daemon_work_orders.rs::handle_work_order_request` (pre-router, boxed)| `work_orders` | `daemon_work_orders.rs::handle_work_order_request` (pre-router, boxed) | durable project work orders/occurrences/lanes |
//! | `documents` | `daemon_documents.rs::handle_document_request` | ephemeral editor documents, writer leases, and changes |
//! | `project_init` | `daemon_project_init.rs::handle_project_init_request` | bounded project instruction draft and root publication |
//! | `lsp` | `daemon_lsp.rs::handle_lsp_request` | bounded LSP reads and the authoritative diagnostics pull |
//! | `scratch` | `daemon_scratch.rs::handle_scratch_request` | the read-only scratch usage census |
//! | `git` | `daemon_reads.rs::handle_git_request` | Phase 3: read-only git facts for a project's bound repository |
//! | `skills` | `daemon_reads.rs::handle_skill_catalogue_request` | Phase 3: the skill catalogue a project discovers |
//! | `commands` | `daemon_commands.rs::handle_command_request` | the daemon-owned catalog and the daemon-effect executor |

use crate::protocol::core::CoreRequest;

/// Coherent `CoreRequest` family with exactly one owner module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonRequestFamily {
    Assets,
    Providers,
    Sessions,
    Turns,
    Jobs,
    Projects,
    Goals,
    Projection,
    Ops,
    Chat,
    Team,
    Interactive,
    HumanShell,
    WorkOrders,
    Documents,
    ProjectInitialization,
    /// Read authority only: `LspPreviewApply` stays in `Goals` so the
    /// ADR-0008 write path keeps its existing owner and is not disturbed.
    Lsp,
    Debug,
    /// Measurement only: the scratch census reads the daemon's own
    /// disposable cache and mutates nothing.
    Scratch,
    /// Phase 3. Read authority only: read-only git facts (status, diff
    /// summary, branch list) for the repository a project is bound to.
    Git,
    /// Phase 3. Read authority only: the skill catalogue a project can
    /// discover.
    Skills,
    /// The daemon owns the command catalog and executes the
    /// daemon-effect command forms under `command.execute` (ADR-0052).
    Commands,
    /// The four mutating plugin forms and the
    /// daemon's plugin registry, which is the single authority for the
    /// plugin catalogue.
    Plugins,
    /// The durable delegated-run surface: the session-scoped
    /// transcript page read. Its authority is the **run's own durable
    /// ownership**, not the session's.
    AgentRuns,
}

impl DaemonRequestFamily {
    /// Route one request to its single owning family.
    pub fn of(request: &CoreRequest) -> Self {
        match request {
            CoreRequest::DocumentCapabilities
            | CoreRequest::DocumentOpen { .. }
            | CoreRequest::DocumentCreate { .. }
            | CoreRequest::DocumentDelete { .. }
            | CoreRequest::DocumentSnapshotGet { .. }
            | CoreRequest::DocumentStatusGet { .. }
            | CoreRequest::DocumentWriterAcquire { .. }
            | CoreRequest::DocumentChange { .. }
            | CoreRequest::DocumentSave { .. }
            | CoreRequest::DocumentReload { .. }
            | CoreRequest::DocumentClose { .. }
            | CoreRequest::WorkspaceDirectoryList { .. }
            | CoreRequest::WorkspaceFileMutation { .. }
            | CoreRequest::WorkspaceFileUndo { .. }
            | CoreRequest::WorkspaceFileRedo { .. }
            | CoreRequest::EditorInlineGenerate { .. } => Self::Documents,
            CoreRequest::ProjectInitDraftGet { .. } | CoreRequest::ProjectInitPublish { .. } => {
                Self::ProjectInitialization
            }
            CoreRequest::DebugRead { .. } | CoreRequest::DebugControl { .. } => Self::Debug,
            // LSP reads. The write-side `LspPreviewApply` deliberately
            // stays routed to `Goals` above; splitting read from write authority
            // keeps ADR-0008's mutation path independently readable.
            CoreRequest::LspReadGet { .. }
            | CoreRequest::LspDiagnosticsGet { .. }
            | CoreRequest::LspServerStatusGet { .. }
            | CoreRequest::LspControl { .. }
            | CoreRequest::LspWorkflowExecute { .. }
            | CoreRequest::LspDiagnosticsSubscribe { .. }
            | CoreRequest::LspCompletionGet { .. }
            // A preview read is read authority.
            | CoreRequest::LspPreviewRead { .. }
            | CoreRequest::SecurityReviewRead { .. } => Self::Lsp,
            // The scratch census is measurement only. It never mutates
            // the tree it measures, so it owns no write authority. The
            // operator disposition removes one tree, and it owns no project
            // authority either.
            CoreRequest::ScratchUsage { .. } | CoreRequest::ScratchReclaim { .. } => Self::Scratch,
            // Phase 3: the read-only project-scoped fact reads. Both are
            // reads: the git facts come from the read-only git fact layer,
            // the catalogue from the canonical skill registry.
            //
            // The daemon's own `/revert` joins the
            // git family. It is the one *write* the family owns, and it is
            // fenced by the checkout writer fence.
            CoreRequest::GitRead { .. }
            | CoreRequest::GitRevert { .. }
            | CoreRequest::GitStage { .. }
            | CoreRequest::GitCommit { .. }
            | CoreRequest::GitPush { .. }
            | CoreRequest::GitCommitMessageGenerate { .. } => Self::Git,
            // The daemon's own diff read joins the
            // git family. It is a **read**: the daemon resolves the checkout
            // from its own durable binding and reads the bytes through the
            // read-only git fact layer.
            CoreRequest::GitDiff { .. } => Self::Git,
            CoreRequest::SkillCatalogueList { .. } => Self::Skills,
            // The daemon owns the promotion
            // workflow's durable record and its publication.
            CoreRequest::SkillPromotion { .. } => Self::Skills,
            CoreRequest::HabitCandidateList { .. } | CoreRequest::HabitCandidateDismiss { .. } => {
                Self::Skills
            }
            // The daemon-owned command catalog and the daemon-effect
            // command executor. Both are project-scoped: the scope names the
            // project and the workspace the catalog is read for and the
            // command runs in.
            CoreRequest::CommandCatalog { .. } | CoreRequest::CommandExecute { .. } => {
                Self::Commands
            }
            // The four mutating plugin forms. The daemon owns the
            // effect and the registry; the read-only plugin forms are
            // frontend effects and never reach the daemon.
            CoreRequest::PluginManage { .. } => Self::Plugins,
            CoreRequest::AssetRefresh { .. } => Self::Assets,
            CoreRequest::AssetRefreshCapabilities => Self::Assets,
            CoreRequest::AssetRefreshStatus { .. } => Self::Assets,
            CoreRequest::ConnectionDelete { .. } => Self::Providers,
            CoreRequest::ConnectionDisable { .. } => Self::Providers,
            CoreRequest::ConnectionEnable { .. } => Self::Providers,
            CoreRequest::ConnectionGet { .. } => Self::Providers,
            CoreRequest::ConnectionListDetail => Self::Providers,
            CoreRequest::ConnectionPurge { .. } => Self::Providers,
            CoreRequest::ConnectionRefreshBegin { .. } => Self::Providers,
            CoreRequest::ConnectionRefreshCancel { .. } => Self::Providers,
            CoreRequest::ConnectionRefreshStatus { .. } => Self::Providers,
            CoreRequest::ConnectionRestore { .. } => Self::Providers,
            CoreRequest::ConnectionRotateBegin { .. } => Self::Providers,
            CoreRequest::ConnectionRotateCancel { .. } => Self::Providers,
            CoreRequest::ConnectionRotateSecretStage { .. } => Self::Providers,
            CoreRequest::ConnectionRotateStatus { .. } => Self::Providers,
            CoreRequest::EggpoolConnectionCancel { .. } => Self::Providers,
            CoreRequest::EggpoolConnectionCreate { .. } => Self::Providers,
            CoreRequest::EggpoolConnectionStatus { .. } => Self::Providers,
            CoreRequest::ProviderConnectionCreate { .. } => Self::Providers,
            CoreRequest::ProviderConnectionImport { .. } => Self::Providers,
            CoreRequest::ProviderSetupList => Self::Providers,
            CoreRequest::ProviderOAuthBegin { .. } => Self::Providers,
            CoreRequest::ProviderOAuthStatus { .. } => Self::Providers,
            CoreRequest::ProviderOAuthCancel { .. } => Self::Providers,
            CoreRequest::ProviderConnectionList => Self::Providers,
            CoreRequest::ProviderConnectionModels { .. } => Self::Providers,
            CoreRequest::SessionArchive { .. } => Self::Sessions,
            CoreRequest::SessionAttach { .. } => Self::Sessions,
            CoreRequest::SessionCompact { .. } => Self::Sessions,
            CoreRequest::SessionCreate { .. } => Self::Sessions,
            CoreRequest::SessionCreateFromTemplate { .. } => Self::Sessions,
            CoreRequest::SessionDelete { .. } => Self::Sessions,
            CoreRequest::SessionExport { .. } => Self::Sessions,
            CoreRequest::SessionFork { .. } => Self::Sessions,
            CoreRequest::SessionLaunch { .. } => Self::Sessions,
            CoreRequest::SessionImportData { .. } => Self::Sessions,
            CoreRequest::SessionLifecycleGet { .. } => Self::Sessions,
            CoreRequest::SessionList { .. } => Self::Sessions,
            CoreRequest::SessionLoad { .. } => Self::Sessions,
            CoreRequest::SessionMessageCounts { .. } => Self::Sessions,
            // The delegated-run transcript page read. Its own family:
            // the handler's authority is the run's durable ownership.
            CoreRequest::AgentRunTranscriptRead { .. } => Self::AgentRuns,
            CoreRequest::SessionMessagesLoad { .. } => Self::Sessions,
            CoreRequest::SessionRename { .. } => Self::Sessions,
            CoreRequest::SessionRestore { .. } => Self::Sessions,
            CoreRequest::SessionSelectionGet { .. } => Self::Sessions,
            CoreRequest::SessionSelectionList { .. } => Self::Sessions,
            CoreRequest::SessionSelectionModels { .. } => Self::Sessions,
            CoreRequest::SessionSelectionUpdate { .. } => Self::Sessions,
            CoreRequest::SessionShare { .. } => Self::Sessions,
            CoreRequest::SessionUnshare { .. } => Self::Sessions,
            CoreRequest::AgentSelect { .. } => Self::Turns,
            CoreRequest::ModelSelect { .. } => Self::Turns,
            CoreRequest::ModelsRefresh => Self::Turns,
            CoreRequest::PermissionRespond { .. } => Self::Turns,
            CoreRequest::QuestionRespond { .. } => Self::Turns,
            CoreRequest::Resume { .. } => Self::Turns,
            CoreRequest::SnapshotModels => Self::Turns,
            CoreRequest::SnapshotSession { .. } => Self::Turns,
            CoreRequest::Subscribe { .. } => Self::Turns,
            CoreRequest::TurnCancel { .. } => Self::Turns,
            CoreRequest::TurnSteer { .. } => Self::Turns,
            CoreRequest::TurnSubmit { .. } => Self::Turns,
            CoreRequest::SessionPromptSubmit { .. } => Self::Turns,
            CoreRequest::SessionRetry { .. } => Self::Turns,
            // The ask is one request, so
            // it belongs to the same family as the prompt submit it
            // replaces.
            CoreRequest::SessionPromptSubmitWithHumanShellPromotions { .. } => Self::Turns,
            CoreRequest::HumanShellPromotionStage { .. } => Self::Turns,
            CoreRequest::HumanShellPromotionsGet { .. } => Self::Turns,
            CoreRequest::UserPromptQueueList { .. } => Self::Turns,
            // The queue mutations share the Turns family with the read and with
            // turn submission. They are not a scheduler or execution surface —
            // a queued entry becomes a turn only through ordinary `TurnSubmit`.
            CoreRequest::UserPromptQueueAdd { .. } => Self::Turns,
            CoreRequest::UserPromptQueueEdit { .. } => Self::Turns,
            CoreRequest::UserPromptQueueDelete { .. } => Self::Turns,
            CoreRequest::UserPromptQueueReorder { .. } => Self::Turns,
            CoreRequest::UserPromptQueueAdopt { .. } => Self::Turns,
            CoreRequest::UserPromptQueueTransfer { .. } => Self::Turns,
            // Send-now is a steering request in the Turns
            // family, not a queue mutation — ADR-0037 deliberately excludes
            // steering from the owner binding, so it is admitted here on the
            // turn side and its settlement re-checks the queue side in the store.
            CoreRequest::UserPromptQueueSendNow { .. } => Self::Turns,
            CoreRequest::SessionControlGet { .. } => Self::Turns,
            CoreRequest::SessionControlRequest { .. } => Self::Turns,
            CoreRequest::SessionControlTransfer { .. } => Self::Turns,
            CoreRequest::SessionControlRelease { .. } => Self::Turns,
            CoreRequest::SessionControlTakeover { .. } => Self::Turns,
            CoreRequest::JobAttempts { .. } => Self::Jobs,
            CoreRequest::JobCancel { .. } => Self::Jobs,
            // Grant management is ordinary
            // principal-authorized project mutation on the daemon-owned
            // continuation store; it shares the Jobs owner, store, and
            // audit seams. Dispatch itself is never a wire operation.
            CoreRequest::ContinuationGrantCreate { .. } => Self::Jobs,
            CoreRequest::ContinuationGrantRevoke { .. } => Self::Jobs,
            CoreRequest::ContinuationGrantStatus { .. } => Self::Jobs,
            CoreRequest::JobGet { .. } => Self::Jobs,
            CoreRequest::JobList { .. } => Self::Jobs,
            CoreRequest::JobRecoveryReport => Self::Jobs,
            CoreRequest::JobRetry { .. } => Self::Jobs,
            CoreRequest::JobSubmit { .. } => Self::Jobs,
            CoreRequest::JobWait { .. } => Self::Jobs,
            CoreRequest::RunArtifactRead { .. } => Self::Jobs,
            CoreRequest::RunGet { .. } => Self::Jobs,
            CoreRequest::RunList { .. } => Self::Jobs,
            CoreRequest::RunRerun { .. } => Self::Jobs,
            CoreRequest::ScheduleCreate { .. } => Self::Jobs,
            CoreRequest::ScheduleDelete { .. } => Self::Jobs,
            CoreRequest::ScheduleGet { .. } => Self::Jobs,
            CoreRequest::ScheduleList { .. } => Self::Jobs,
            CoreRequest::SchedulePause { .. } => Self::Jobs,
            CoreRequest::ScheduleResume { .. } => Self::Jobs,
            CoreRequest::SchedulerSnapshot => Self::Jobs,
            CoreRequest::NodeTelemetry { .. } => Self::Jobs,
            CoreRequest::TaskDelete { .. } => Self::Jobs,
            CoreRequest::TaskList => Self::Jobs,
            CoreRequest::TaskSchedule { .. } => Self::Jobs,
            CoreRequest::ToolProgramCallPage { .. } => Self::Jobs,
            CoreRequest::ToolProgramInspect { .. } => Self::Jobs,
            CoreRequest::ToolProgramList { .. } => Self::Jobs,
            CoreRequest::ToolProgramNotificationReinject { .. } => Self::Jobs,
            CoreRequest::ToolProgramRecoveryDebugInspect { .. } => Self::Jobs,
            CoreRequest::ManagedWorktreeArchive { .. } => Self::Projects,
            CoreRequest::ManagedWorktreeCleanup { .. } => Self::Projects,
            CoreRequest::ManagedWorktreeGet { .. } => Self::Projects,
            CoreRequest::ManagedWorktreeList { .. } => Self::Projects,
            CoreRequest::ProjectArchive { .. } => Self::Projects,
            CoreRequest::ProjectDelete { .. } => Self::Projects,
            CoreRequest::ProjectCatalogCapabilities => Self::Projects,
            CoreRequest::ProjectGet { .. } => Self::Projects,
            CoreRequest::ProjectHealth { .. } => Self::Projects,
            CoreRequest::ProjectList { .. } => Self::Projects,
            CoreRequest::WorkspaceDashboard { .. } => Self::Projects,
            CoreRequest::ProjectRegister { .. } => Self::Projects,
            CoreRequest::ProjectUpdate { .. } => Self::Projects,
            CoreRequest::ProjectRestore { .. } => Self::Projects,
            CoreRequest::ReposPanelQuery
            | CoreRequest::ReposPinToggle { .. }
            | CoreRequest::ReposProjectRemove { .. }
            | CoreRequest::ReposDirectoryList { .. }
            | CoreRequest::ReposDirectoryCreate { .. }
            | CoreRequest::ReposNewSessionOptions { .. }
            | CoreRequest::ReposNewSessionStart { .. }
            | CoreRequest::RemoteHostList
            | CoreRequest::RemoteHostAdd { .. }
            | CoreRequest::RemoteHostDelete { .. }
            | CoreRequest::RemoteHostConnect { .. }
            | CoreRequest::WorkspaceRegisterRemote { .. } => Self::Projects,
            CoreRequest::SnapshotDaemon => Self::Projects,
            CoreRequest::SnapshotWorkspace { .. } => Self::Projects,
            CoreRequest::WorkspaceArchive { .. } => Self::Projects,
            CoreRequest::WorkspaceConfigReload { .. } => Self::Projects,
            CoreRequest::WorkspaceList { .. } => Self::Projects,
            CoreRequest::WorkspaceRegister { .. } => Self::Projects,
            CoreRequest::WorkspaceServicesSnapshot => Self::Projects,
            CoreRequest::WorkspaceSnapshotRequest { .. } => Self::Projects,
            CoreRequest::ProjectAgentTrustRead { .. } => Self::Projects,
            CoreRequest::ProjectAgentTrustRecord { .. } => Self::Projects,
            CoreRequest::WorktreeList { .. } => Self::Projects,
            CoreRequest::ActiveGoalLoad { .. } => Self::Goals,
            CoreRequest::EditCheckpointGet { .. } => Self::Goals,
            CoreRequest::EditCheckpointList { .. } => Self::Goals,
            CoreRequest::EditCheckpointReapply { .. } => Self::Goals,
            CoreRequest::EditCheckpointReapplyLatest { .. } => Self::Goals,
            CoreRequest::EditCheckpointUndo { .. } => Self::Goals,
            CoreRequest::EditCheckpointUndoLatest { .. } => Self::Goals,
            CoreRequest::GoalCheckpoint { .. } => Self::Goals,
            CoreRequest::GoalClear { .. } => Self::Goals,
            CoreRequest::GoalDone { .. } => Self::Goals,
            CoreRequest::GoalFromFile { .. } => Self::Goals,
            CoreRequest::GoalPause { .. } => Self::Goals,
            CoreRequest::GoalResume { .. } => Self::Goals,
            CoreRequest::GoalSet { .. } => Self::Goals,
            CoreRequest::GoalSetBudget { .. } => Self::Goals,
            CoreRequest::GoalShow { .. } => Self::Goals,
            // The review's start takes ADR-0008's write path.
            CoreRequest::LspPreviewApply { .. } | CoreRequest::SecurityReviewStart { .. } => {
                Self::Goals
            }
            CoreRequest::TodoList { .. } => Self::Goals,
            CoreRequest::WorkPlanBindRepository { .. } => Self::Goals,
            CoreRequest::WorkPlanRepositoryBinding { .. } => Self::Goals,
            CoreRequest::WorkOrderBindRepository { .. } => Self::WorkOrders,
            CoreRequest::PresenceCapabilities => Self::Projection,
            CoreRequest::PresenceHeartbeat { .. } => Self::Projection,
            CoreRequest::PresenceSnapshotGet { .. } => Self::Projection,
            CoreRequest::ProjectionAck { .. } => Self::Projection,
            CoreRequest::ProjectionArtifactList { .. } => Self::Projection,
            CoreRequest::ProjectionArtifactRead { .. } => Self::Projection,
            CoreRequest::ProjectionCapabilities => Self::Projection,
            CoreRequest::ProjectionResume { .. } => Self::Projection,
            CoreRequest::ProjectionSnapshotGet { .. } => Self::Projection,
            CoreRequest::ProjectionSubscribe { .. } => Self::Projection,
            CoreRequest::ProjectionUnsubscribe { .. } => Self::Projection,
            CoreRequest::AuditCapabilities => Self::Ops,
            CoreRequest::AuditExport { .. } => Self::Ops,
            CoreRequest::AuditQuery { .. } => Self::Ops,
            CoreRequest::McpServersGet => Self::Ops,
            CoreRequest::SnippetList => Self::Ops,
            CoreRequest::SnippetUpsert { .. } => Self::Ops,
            CoreRequest::SnippetDelete { .. } => Self::Ops,
            CoreRequest::SnippetImport { .. } => Self::Ops,
            CoreRequest::SnippetExport { .. } => Self::Ops,
            CoreRequest::ApprovalPreferenceGet => Self::Ops,
            CoreRequest::ApprovalModeSet { .. } => Self::Ops,
            CoreRequest::SandboxProfileSet { .. } => Self::Ops,
            CoreRequest::NetworkIntentSet { .. } => Self::Ops,
            CoreRequest::RuntimePolicySet { .. } => Self::Ops,
            CoreRequest::TaskModelPreferenceSet { .. } => Self::Ops,
            CoreRequest::ReasoningPreferenceGet => Self::Ops,
            CoreRequest::ReasoningPreferenceSet { .. } => Self::Ops,
            CoreRequest::ReasoningCapabilities => Self::Ops,
            CoreRequest::ModelFavoritesGet => Self::Ops,
            CoreRequest::ModelFavoritesSet { .. } => Self::Ops,
            CoreRequest::ExecutionPolicyGet { .. } => Self::Ops,
            CoreRequest::MemoryForget { .. } => Self::Ops,
            CoreRequest::MemoryList { .. } => Self::Ops,
            CoreRequest::MemoryRemember { .. } => Self::Ops,
            CoreRequest::MemorySearch { .. } => Self::Ops,
            CoreRequest::MemoryConsolidate { .. } => Self::Ops,
            CoreRequest::NotificationSpeak { .. } => Self::Ops,
            CoreRequest::NotificationStop => Self::Ops,
            CoreRequest::ChatActionGet { .. } => Self::Chat,
            CoreRequest::ChatActionList { .. } => Self::Chat,
            CoreRequest::ChatActionSubmit { .. } => Self::Chat,
            CoreRequest::ChatCapabilities => Self::Chat,
            CoreRequest::ChatChannelEnsure { .. } => Self::Chat,
            CoreRequest::ChatChannelList { .. } => Self::Chat,
            CoreRequest::ChatChannelPolicySet { .. } => Self::Chat,
            CoreRequest::ChatComposingList { .. } => Self::Chat,
            CoreRequest::ChatComposingSet { .. } => Self::Chat,
            CoreRequest::ChatEdit { .. } => Self::Chat,
            CoreRequest::ChatHistory { .. } | CoreRequest::ChatHistoryOlder { .. } => Self::Chat,
            CoreRequest::ChatPolicyGet { .. } => Self::Chat,
            CoreRequest::ChatPolicyList { .. } => Self::Chat,
            CoreRequest::ChatProjectPolicySet { .. } => Self::Chat,
            CoreRequest::ChatReadGet { .. } => Self::Chat,
            CoreRequest::ChatReadSet { .. } => Self::Chat,
            CoreRequest::ChatRedact { .. } => Self::Chat,
            CoreRequest::ChatSend { .. } => Self::Chat,
            CoreRequest::ChatSync { .. } => Self::Chat,
            CoreRequest::TeamCapabilities => Self::Team,
            CoreRequest::TeamMembershipList { .. } => Self::Team,
            CoreRequest::TeamMembershipAdd { .. } => Self::Team,
            CoreRequest::TeamMembershipUpdate { .. } => Self::Team,
            CoreRequest::TeamMembershipRevoke { .. } => Self::Team,
            CoreRequest::TeamPrincipalList { .. } => Self::Team,
            CoreRequest::TeamPrincipalCreate { .. } => Self::Team,
            CoreRequest::TeamPrincipalStatusSet { .. } => Self::Team,
            CoreRequest::TeamTokenList { .. } => Self::Team,
            CoreRequest::TeamTokenCreate { .. } => Self::Team,
            CoreRequest::TeamTokenRevoke { .. } => Self::Team,
            CoreRequest::WorkOrderBatchCreate { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderCancel { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderCapabilities => Self::WorkOrders,
            CoreRequest::WorkOrderCreate { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderGet { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderLaneAttach { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderLaneCreate { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderLaneGet { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderLaneList { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderLaneReorder { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderList { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderOccurrenceGet { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderOccurrenceList { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderPause { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderResume { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderSummary { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderTriggerCreate { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderTriggerGet { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderTriggerList { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderTriggerRevoke { .. } => Self::WorkOrders,
            CoreRequest::WorkOrderUpdate { .. } => Self::WorkOrders,
            CoreRequest::InteractiveProcessAttach { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessCapabilities => Self::Interactive,
            CoreRequest::InteractiveProcessCreate { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessDetach { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessInput { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessList { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessRemove { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessResize { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessResume { .. } => Self::Interactive,
            CoreRequest::InteractiveProcessTerminate { .. } => Self::Interactive,
            CoreRequest::HumanShellRunCapabilities
            | CoreRequest::HumanShellRunCreate { .. }
            | CoreRequest::HumanShellRunRead { .. }
            | CoreRequest::HumanShellRunList { .. }
            | CoreRequest::HumanShellRunCancel { .. } => Self::HumanShell,
            CoreRequest::Initialize => Self::Turns,
        }
    }

    /// Owner module path, for documentation and diagnostics.
    pub fn owner_module(&self) -> &'static str {
        match self {
            Self::Assets => "src/core/daemon_assets.rs",
            Self::Providers => "src/core/daemon_providers.rs",
            Self::Sessions => "src/core/daemon_sessions.rs",
            // The durable delegated-run surface. The transcript page
            // read is served from the refresh module, which already owns
            // the delegated-run transcript boundary read.
            Self::AgentRuns => "src/core/daemon_refresh.rs",
            Self::Turns => "src/core/daemon_turns.rs",
            Self::Jobs => "src/core/daemon_jobs.rs",
            Self::Projects => "src/core/daemon_projects.rs",
            Self::Goals => "src/core/daemon_goals.rs",
            Self::Projection => "src/core/daemon_projection.rs",
            Self::Ops => "src/core/daemon_ops.rs",
            Self::Chat => "src/core/daemon.rs::handle_chat_request",
            Self::Team => "src/core/daemon_team.rs::handle_team_request",
            Self::Interactive => "src/core/daemon.rs::run_interactive_request",
            Self::HumanShell => "src/core/daemon_human_shell.rs::handle_human_shell_request",
            Self::WorkOrders => "src/core/daemon_work_orders.rs::handle_work_order_request",
            Self::Documents => "src/core/daemon_documents.rs::handle_document_request",
            Self::ProjectInitialization => {
                "src/core/daemon_project_init.rs::handle_project_init_request"
            }
            Self::Lsp => "src/core/daemon_lsp.rs::handle_lsp_request",
            Self::Debug => "src/core/daemon_debug.rs::handle_debug_request",
            Self::Scratch => "src/core/daemon_scratch.rs::handle_scratch_request",
            Self::Git => "src/core/daemon_git.rs::handle_git_family_request",
            Self::Skills => "src/core/daemon_reads.rs::handle_skill_catalogue_request",
            Self::Commands => "src/core/daemon_commands.rs::handle_command_request",
            Self::Plugins => "src/core/daemon_plugins.rs::handle_plugin_request",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::core::{CoreRequest, CoreResponse};

    #[test]
    fn request_family_routes_each_coherent_family() {
        let cases: Vec<(CoreRequest, DaemonRequestFamily)> = vec![
            (
                CoreRequest::DebugRead {
                    request: codegg_protocol::debug::DebugRequestDto {
                        project_id: "p".into(),
                        workspace_id: Some("w".into()),
                        operation: codegg_protocol::debug::DebugOperationDto::AdapterList,
                    },
                },
                DaemonRequestFamily::Debug,
            ),
            (
                CoreRequest::DebugControl {
                    request: codegg_protocol::debug::DebugRequestDto {
                        project_id: "p".into(),
                        workspace_id: Some("w".into()),
                        operation: codegg_protocol::debug::DebugOperationDto::SessionStop {
                            debug_session_id: "s".into(),
                        },
                    },
                },
                DaemonRequestFamily::Debug,
            ),
            (
                CoreRequest::ProjectInitDraftGet {
                    project_id: "p".into(),
                    workspace_id: "w".into(),
                },
                DaemonRequestFamily::ProjectInitialization,
            ),
            (
                CoreRequest::AssetRefreshCapabilities,
                DaemonRequestFamily::Assets,
            ),
            (
                CoreRequest::ProviderConnectionList,
                DaemonRequestFamily::Providers,
            ),
            (
                CoreRequest::SessionAttach {
                    session_id: "s".into(),
                },
                DaemonRequestFamily::Sessions,
            ),
            (
                CoreRequest::SessionLoad {
                    session_id: "s".into(),
                },
                DaemonRequestFamily::Sessions,
            ),
            (
                CoreRequest::AgentRunTranscriptRead {
                    session_id: "s".into(),
                    run_id: "r".into(),
                    from_ordinal: 0,
                    limit: 64,
                },
                DaemonRequestFamily::AgentRuns,
            ),
            (CoreRequest::ModelsRefresh, DaemonRequestFamily::Turns),
            (
                CoreRequest::Subscribe { session_id: None },
                DaemonRequestFamily::Turns,
            ),
            (CoreRequest::Initialize, DaemonRequestFamily::Turns),
            (CoreRequest::TaskList, DaemonRequestFamily::Jobs),
            (
                CoreRequest::ProjectCatalogCapabilities,
                DaemonRequestFamily::Projects,
            ),
            (
                CoreRequest::TodoList {
                    session_id: "s".into(),
                },
                DaemonRequestFamily::Goals,
            ),
            (
                CoreRequest::ProjectionCapabilities,
                DaemonRequestFamily::Projection,
            ),
            (
                CoreRequest::PresenceCapabilities,
                DaemonRequestFamily::Projection,
            ),
            (CoreRequest::AuditCapabilities, DaemonRequestFamily::Ops),
            (CoreRequest::SnippetList, DaemonRequestFamily::Ops),
            (
                CoreRequest::SnippetUpsert {
                    request: codegg_protocol::core::SnippetUpsertDto {
                        id: None,
                        description: String::new(),
                        command: String::new(),
                        tag: Vec::new(),
                        output: String::new(),
                        folders: Vec::new(),
                        favorite: false,
                        expected_revision: None,
                    },
                },
                DaemonRequestFamily::Ops,
            ),
            (
                CoreRequest::SnippetDelete {
                    request: codegg_protocol::core::SnippetDeleteDto {
                        id: String::new(),
                        expected_revision: 0,
                    },
                },
                DaemonRequestFamily::Ops,
            ),
            (
                CoreRequest::SnippetImport {
                    request: codegg_protocol::core::SnippetImportDto {
                        path: String::new(),
                        origin_library: String::new(),
                    },
                },
                DaemonRequestFamily::Ops,
            ),
            (
                CoreRequest::SnippetExport {
                    request: codegg_protocol::core::SnippetExportDto {
                        path: String::new(),
                        overwrite: false,
                    },
                },
                DaemonRequestFamily::Ops,
            ),
            (CoreRequest::ReasoningCapabilities, DaemonRequestFamily::Ops),
            (CoreRequest::ChatCapabilities, DaemonRequestFamily::Chat),
            (
                CoreRequest::InteractiveProcessCapabilities,
                DaemonRequestFamily::Interactive,
            ),
            (
                CoreRequest::HumanShellRunCreate {
                    request: codegg_protocol::human_shell::HumanShellRunCreateRequestDto {
                        protocol_version: 1,
                        submission_id: String::new(),
                        project_id: String::new(),
                        workspace_id: String::new(),
                        session_id: None,
                        origin: codegg_protocol::human_shell::HumanShellOriginDto::Bang,
                        confirmed_dangerous: false,
                        command: String::new(),
                        timeout_secs: 300,
                    },
                },
                DaemonRequestFamily::HumanShell,
            ),
            (
                CoreRequest::ScratchUsage {
                    request: codegg_protocol::scratch::ScratchUsageRequestDto { refresh: false },
                },
                DaemonRequestFamily::Scratch,
            ),
            (
                CoreRequest::ScratchReclaim {
                    request: codegg_protocol::scratch::ScratchReclaimRequestDto {
                        tree: "0".repeat(64),
                        apply: false,
                    },
                },
                DaemonRequestFamily::Scratch,
            ),
        ];
        for (request, expected) in &cases {
            assert_eq!(DaemonRequestFamily::of(request), *expected);
            assert!(!expected.owner_module().is_empty());
        }
    }

    /// The scratch census is served from the daemon's own snapshot and
    /// is never reachable on the remote transport.
    #[tokio::test(flavor = "current_thread")]
    async fn scratch_census_answers_from_the_daemon_and_stays_local() {
        use crate::core::daemon::CoreDaemon;
        let daemon = CoreDaemon::new(None, None, None);
        let response = daemon
            .handle_request(crate::core::new_request(
                "req-scratch".into(),
                CoreRequest::ScratchUsage {
                    request: codegg_protocol::scratch::ScratchUsageRequestDto { refresh: false },
                },
            ))
            .await
            .expect("dispatch succeeds");
        match response {
            CoreResponse::ScratchUsage { report } => {
                assert_eq!(report.trees.len(), report.tree_count);
                assert!(!report.truncated);
            }
            other => panic!("expected a scratch usage report, got {other:?}"),
        }

        // The census measures the local owner's cache. A remote client is
        // authenticated to the server, not to this machine's owner.
        let request = CoreRequest::ScratchUsage {
            request: codegg_protocol::scratch::ScratchUsageRequestDto { refresh: false },
        };
        assert!(request.is_local_only());

        // The operator disposition removes one of those trees, so it
        // is local-only for the same reason — and it is destructive, so a
        // remote client must never reach it.
        let request = CoreRequest::ScratchReclaim {
            request: codegg_protocol::scratch::ScratchReclaimRequestDto {
                tree: "0".repeat(64),
                apply: true,
            },
        };
        assert!(request.is_local_only());
    }

    /// The thin dispatcher must reach the owning family handler instead of
    /// falling through to the historical `unimplemented` contract. A
    /// pool-less daemon answers every capability probe below without durable
    /// state, so each response proves one family delegation path.
    #[tokio::test(flavor = "current_thread")]
    async fn thin_dispatcher_delegates_to_family_handlers() {
        use crate::core::daemon::CoreDaemon;
        let daemon = CoreDaemon::new(None, None, None);
        for payload in [
            CoreRequest::AssetRefreshCapabilities,
            CoreRequest::AuditCapabilities,
            CoreRequest::PresenceCapabilities,
            CoreRequest::ProjectionCapabilities,
            CoreRequest::ProjectCatalogCapabilities,
        ] {
            let response = daemon
                .handle_request(crate::core::new_request("req-family".into(), payload))
                .await
                .expect("dispatch succeeds");
            if let CoreResponse::Error { code, .. } = response {
                assert_ne!(
                    code, "unimplemented",
                    "router must reach the owning family handler"
                );
            }
        }
        // Jobs family: legacy tasks keep their explicit rejection contract.
        let response = daemon
            .handle_request(crate::core::new_request(
                "req-family".into(),
                CoreRequest::TaskList,
            ))
            .await
            .expect("dispatch succeeds");
        match response {
            CoreResponse::Error { code, .. } => assert_ne!(code, "unimplemented"),
            other => panic!("expected legacy task rejection, got {other:?}"),
        }
    }
}
