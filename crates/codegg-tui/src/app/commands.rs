//! TUI effect requests and asynchronous completions.

use super::types::{ConnectionLifecycleAction, TodoEntry};
use codegg::config::schema::SessionTemplate;
use codegg::protocol::core::CoreResponse;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct ShellPromotionStageResult {
    pub source_id: u64,
    pub promotion_id: uuid::Uuid,
    pub session_id: String,
    pub workspace_id: Option<String>,
    pub projection: String,
    pub duplicate: bool,
    pub status: Option<String>,
    pub error: Option<String>,
}

/// Which bookkeeping slot a terminal resume completion belongs to.
///
/// `User` owns the shared `dialog_state.terminal_request` generation; `Pull`
/// owns a per-attachment read id and must never touch that slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalResumeRequest {
    /// `/terminal resume`: the shared single-slot generation.
    User(u64),
    /// The cadence pull: a per-attachment read id.
    Pull { read_id: u64, attachment_id: String },
}

impl TerminalResumeRequest {
    /// The per-attachment read this answer claims, if it claims one.
    pub fn pull(&self) -> Option<(u64, &str)> {
        match self {
            TerminalResumeRequest::User(_) => None,
            TerminalResumeRequest::Pull {
                read_id,
                attachment_id,
            } => Some((*read_id, attachment_id)),
        }
    }
}

/// How a workspace launch attempt ended. A refusal is definitive; an unknown
/// result may have reached the daemon and must retain its idempotency key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceLaunchOutcome {
    Succeeded,
    Refused,
    Unknown,
}

#[derive(Debug, Clone)]
pub enum TuiCommand {
    DeleteSession {
        session_id: String,
    },
    ArchiveSession {
        session_id: String,
        unarchive: bool,
    },
    UndoDelete {
        session_id: String,
    },
    ForkSession {
        session_id: String,
    },
    ShareSession {
        session_id: String,
    },
    UnshareSession {
        session_id: String,
    },
    ExportSession {
        session_id: String,
    },
    RenameSession {
        session_id: String,
        new_title: String,
    },
    BulkDelete {
        session_ids: Vec<String>,
    },
    BulkArchive {
        session_ids: Vec<String>,
        unarchive: bool,
    },
    BulkExport {
        session_ids: Vec<String>,
    },
    /// Refresh all project runtime assets through the daemon-owned coordinator.
    RefreshAssets,
    ProjectInitDraft,
    ProjectInitDraftFinished {
        draft: Option<codegg::protocol::core::ProjectInitDraftDto>,
        error: Option<String>,
    },
    ProjectInitPublish {
        project_id: String,
        workspace_id: String,
        draft_token: String,
    },
    ProjectInitPublishFinished {
        project_id: String,
        workspace_id: String,
        error: Option<String>,
    },
    ProjectAgentTrustRead {
        request_id: u64,
        workspace_id: String,
    },
    ProjectAgentTrustLoaded {
        request_id: u64,
        workspace_id: String,
        state: Option<codegg::protocol::core::ProjectAgentTrustState>,
        error: Option<String>,
    },
    ProjectAgentTrustRecord {
        request_id: u64,
        workspace_id: String,
        allowed: bool,
    },
    ProjectAgentTrustRecorded {
        request_id: u64,
        workspace_id: String,
        state: Option<codegg::protocol::core::ProjectAgentTrustState>,
        error: Option<String>,
    },
    AssetRefreshFinished {
        report: Option<codegg::protocol::core::AssetRefreshReportDto>,
        error: Option<String>,
    },
    PermissionResponseFinished {
        /// Human-readable cause. `None` on a successful `Ack`.
        error: Option<String>,
    },
    LspPreviewApplyFinished {
        session_id: String,
        result: Option<codegg::protocol::lsp::LspPreviewApplyResultDto>,
        error: Option<String>,
    },
    ReloadSessions,
    OpenTreeDialog,
    /// Completion of a guarded `DocumentOpen` round trip; carries the request
    /// id and editor generation so a completion for a closed or switched
    /// document is discarded.
    EditorOpened {
        request_id: u64,
        generation: u64,
        result: Option<String>,
        state: codegg_client::DocumentState,
    },
    /// Settles an interactive open's `Pending` LSP witness; `None` preserves Pending.
    EditorLspSyncSettled {
        generation: u64,
        document_id: String,
        sync: Option<codegg_protocol::core::DocumentLspSync>,
    },
    /// Completion of a guarded editor lifecycle operation. Save preserves the
    /// frontend undo history; every reconciliation transition clears it.
    EditorOperationFinished {
        request_id: u64,
        generation: u64,
        operation: crate::app::state::EditorOperation,
        error: Option<String>,
        state: codegg_client::DocumentState,
    },
    DocumentDeleted {
        path: String,
        /// Authority root the delete ran under, so the completion knows which
        /// registry refresh the removal implies.
        scope: codegg_protocol::document::DocumentScope,
        error: Option<String>,
    },
    EditorDiagnosticsFinished {
        request_id: u64,
        scope: crate::editor_lsp::EditorLspScope,
        result: Option<codegg::protocol::lsp::LspDiagnosticsResultDto>,
        error: Option<String>,
    },
    EditorDiagnosticsStreamUpdated {
        scope: crate::editor_lsp::EditorLspScope,
        result: codegg::protocol::lsp::LspDiagnosticsResultDto,
        stale: bool,
    },
    EditorLspReadFinished {
        request_id: u64,
        scope: crate::editor_lsp::EditorLspScope,
        operation: codegg::protocol::lsp::LspReadOperation,
        document_revision: u64,
        request_position: Option<(u32, u32)>,
        result: Option<codegg::protocol::lsp::LspReadResultDto>,
        error: Option<String>,
    },
    /// Completion of one completion read; carries the request id and scope
    /// (document identity, revision, cursor) so a stale result is discarded.
    EditorInlineGenerated {
        request_id: String,
        generation: u64,
        document_id: String,
        document_revision: u64,
        outcome: codegg::protocol::core::EditorInlineOutcome,
    },
    EditorCompletionFinished {
        request_id: u64,
        /// Lifetime fencing epoch captured at request time; a pre-reset answer
        /// cannot satisfy a post-reset request even when scope and id coincide.
        completion_epoch: u64,
        scope: crate::editor_completion::EditorCompletionScope,
        result: Option<codegg::protocol::lsp::LspCompletionResultDto>,
        error: Option<String>,
    },
    /// Completion of a bounded daemon-owned directory listing; carries the
    /// request id, tree generation, and root so stale or other-workspace
    /// completions are discarded.
    FileTreeListed {
        request_id: u64,
        generation: u64,
        root: std::path::PathBuf,
        listing: crate::file_tree::TreeListing,
    },
    /// Failure of a daemon-owned directory listing, carrying the same fence as
    /// [`TuiCommand::FileTreeListed`]. Failures are fail-visible in the pane.
    FileTreeFailed {
        request_id: u64,
        generation: u64,
        root: std::path::PathBuf,
        message: String,
    },
    /// Completion of a daemon-executed workspace file mutation, undo or redo.
    /// Carries the request id, mutation serial and root so stale completions
    /// drop; paths are workspace-relative.
    WorkspaceFileMutationFinished {
        request_id: String,
        serial: u64,
        root: std::path::PathBuf,
        result: Option<codegg::protocol::workspace_files::WorkspaceFileMutationResultDto>,
        error: Option<String>,
    },
    /// Completion of a daemon-owned workspace change projection read, fenced
    /// by generation and workspace key.
    WorkspaceChangesLoaded {
        generation: u64,
        project_id: String,
        workspace_id: String,
        result: Option<codegg::protocol::git::GitWorkspaceChangesDto>,
        error: Option<String>,
    },
    /// Completion of a change-review accept, fenced by request id and review
    /// generation; `error` carries the daemon's refusal text verbatim.
    ChangeReviewAccepted {
        request_id: u64,
        generation: u64,
        written_files: Vec<String>,
        checkpoint_id: String,
        error: Option<String>,
    },
    /// Completion of an async project catalog refresh; carries the request id
    /// so stale completions are dropped at apply time.
    ProjectCatalogRefreshed {
        request_id: u64,
        supported: bool,
        entries: Vec<codegg::protocol::dto::ProjectSummaryDto>,
        truncated: bool,
        error: Option<String>,
    },
    RefreshProjectCatalog,
    PreviewImport {
        source: crate::components::dialogs::import::ImportSource,
    },
    ConfirmImport {
        source: crate::components::dialogs::import::ImportSource,
    },
    CreateFromTemplate {
        key: String,
        template: SessionTemplate,
    },
    LoadSessionMessages {
        session_id: String,
    },
    SpawnSubagent {
        agent_name: String,
        prompt: String,
    },
    ListTasks,
    TaskSchedule {
        interval_secs: u64,
        message: String,
    },
    MemorySummary {
        command_id: String,
        form: String,
    },
    MemorySearch {
        query: String,
    },
    MemoryRemember {
        text: String,
    },
    MemoryForget {
        id: String,
    },
    HabitList {
        ready_only: bool,
    },
    HabitDismiss {
        id: String,
    },
    /// The daemon's answer to one promotion request; the frontend holds no state.
    SkillPromotionFinished {
        action: codegg::protocol::skill::SkillPromotionActionDto,
        response: Option<codegg::protocol::core::CoreResponse>,
        error: Option<String>,
    },
    HabitResult {
        toast_message: String,
        is_error: bool,
    },
    /// The daemon's answer to a compaction request; the frontend never claims
    /// a compaction it did not cause.
    CompactSessionFinished {
        session_id: String,
        response: Option<codegg::protocol::core::CoreResponse>,
        error: Option<String>,
    },
    OpenDiffDialog {
        old_content: Box<str>,
        new_content: Box<str>,
        title: Box<str>,
    },
    SendNotification {
        notification_type: crate::components::notification::NotificationType,
        body: String,
    },
    GoalSet {
        session_id: String,
        project_id: String,
        objective: String,
    },
    GoalFromFile {
        session_id: String,
        project_id: String,
        path: String,
    },
    GoalShow {
        session_id: String,
    },
    GoalPause {
        session_id: String,
    },
    GoalResume {
        session_id: String,
    },
    GoalClear {
        session_id: String,
    },
    GoalDone {
        session_id: String,
    },
    GoalCheckpoint {
        session_id: String,
        project_id: String,
    },
    /// View or mutate the active goal's budget:
    /// "show"; "raise tokens|turns|tool-calls|wallclock <n>"; "raise clear <axis>".
    GoalBudget {
        session_id: String,
        subcommand: String,
    },
    RefreshSessionState {
        session_id: String,
    },
    McpServersLoaded {
        request_id: String,
        session_id: String,
        snapshot: Option<codegg_protocol::core::McpServerListDto>,
    },
    SnippetsLoaded {
        purpose: crate::commands::snippet::SnippetListPurpose,
        result: Result<Vec<crate::components::dialogs::snippet::SnippetRecord>, String>,
    },
    SnippetWriteFinished {
        outcome: crate::commands::snippet::SnippetWriteOutcome,
    },
    SnippetLibraryFinished {
        outcome: crate::commands::snippet::SnippetLibraryOutcome,
    },
    SkillCatalogueLoaded {
        request_id: String,
        session_id: String,
        project_id: String,
        catalogue: Option<codegg_protocol::skill::SkillCatalogueDto>,
    },
    UpdateModels {
        models: Vec<String>,
        capabilities: Vec<(String, codegg_protocol::provider::ReasoningCapabilityDto)>,
    },
    ResearchListRuns,
    ResearchLoadRun {
        run_id: String,
    },
    ResearchLoadSection {
        run_id: String,
        section: String,
    },
    OpenRunDetailLoaded {
        request_id: u64,
        dialog: crate::components::dialogs::run_detail::RunDetailDialog,
    },
    OpenRunDetailError {
        request_id: u64,
        error: String,
    },
    LogsTailLoaded {
        request_id: u64,
        log_path: String,
        tail: Result<Vec<String>, String>,
    },
    OpenJobDetailLoaded {
        request_id: u64,
        job_id: String,
        job: Option<codegg::protocol::dto::JobRecordDto>,
        attempts: Vec<codegg::protocol::dto::JobAttemptDto>,
        error: Option<String>,
        notice: Option<String>,
    },
    TestRunHistoryLoaded {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        runs: Result<Vec<codegg::protocol::dto::RunSummaryDto>, String>,
    },
    RunRerunFinished {
        parent_run_id: String,
        child_job_id: Option<String>,
        error: Option<String>,
        clear_in_flight: bool,
    },
    SessionsReloaded {
        request_id: u64,
        sessions: Vec<codegg::protocol::dto::Session>,
        message_counts: std::collections::HashMap<String, usize>,
        checkouts:
            std::collections::HashMap<String, crate::components::dialogs::session::CheckoutInfo>,
        error: Option<String>,
    },
    SessionLaunch {
        project_id: String,
        intent: codegg::protocol::core::SessionLaunchIntentDto,
        parent_session_id: Option<String>,
        placement: codegg::protocol::core::SessionLaunchPlacementDto,
        idempotency_key: String,
    },
    /// Completion: single session metadata refresh; fallback for id-only
    /// `CoreEvent::SessionUpdated` events.
    SessionRefreshed {
        request_id: u64,
        session_id: String,
        title: Option<String>,
        error: Option<String>,
    },
    /// Daemon-authorized binding read used before changing the execution root.
    SessionActivated {
        request_id: u64,
        tab_id: String,
        session: Option<codegg::session::Session>,
        workspace_root: Option<std::path::PathBuf>,
        error: Option<String>,
    },
    /// Completion for daemon-owned Eggpool provisioning; secret-free.
    EggpoolConnectionFinished {
        operation_id: String,
        result: Result<codegg::protocol::provider::CreateEggpoolConnectionResult, String>,
    },
    /// Setup catalog backing `/connect`; secret-free metadata only.
    ConnectSetupLoaded {
        providers: Vec<codegg::protocol::provider::ProviderSetupEntryDto>,
        error: Option<String>,
    },
    /// Secret-free snapshot update for a daemon-owned OAuth sign-in flow.
    OAuthFlowUpdated {
        flow: codegg::protocol::provider::ProviderOAuthFlowDto,
    },
    /// Completion for daemon-owned provider-neutral provisioning; secret-free.
    ProviderConnectionFinished {
        operation_id: String,
        provider_id: String,
        display_name: String,
        result: Result<codegg::protocol::provider::CreateProviderConnectionResult, String>,
    },
    ConnectionRotationFinished {
        operation_id: String,
        result: Result<codegg::protocol::provider::ConnectionRotateStatusDto, String>,
    },
    SessionMessagesLoaded {
        request_id: u64,
        session_id: String,
        messages: Vec<codegg::session::message::Message>,
        error: Option<String>,
    },
    SessionSelectionRefresh {
        focus_connection_id: Option<String>,
    },
    SessionSelectionLoad {
        session_id: String,
        focus_connection_id: Option<String>,
        preference: Option<codegg::protocol::core::RuntimePreferenceDto>,
    },
    /// Persist an explicit `/model` choice to durable session selection.
    ModelSelectPersist {
        session_id: String,
        model: String,
        reasoning: Option<codegg::protocol::core::ReasoningOverride>,
        /// The preference revision last seen by the client.
        expected_revision: Option<u64>,
    },
    /// Completion for [`TuiCommand::ModelSelectPersist`]; `error` is `None` only
    /// when durably accepted, and `preference` is the row the daemon wrote.
    ModelSelectPersisted {
        model: String,
        preference: Option<codegg::protocol::core::RuntimePreferenceDto>,
        error: Option<String>,
    },
    /// Load the connection catalog for a model dialog with no session yet.
    ModelDialogConnectionsLoad,
    ModelDialogConnectionsLoaded {
        connections: Vec<codegg::protocol::provider::ProviderConnectionSummaryDto>,
        models: Vec<codegg::protocol::provider::SelectedModelDto>,
        error: Option<String>,
    },
    ModelFavoritesLoad,
    ModelFavoritesLoaded {
        favorites: Vec<codegg::protocol::core::ModelFavoriteDto>,
        revision: Option<u64>,
        error: Option<String>,
    },
    /// Replace global model favorites under the last-seen revision.
    ModelFavoritesSet {
        favorites: Vec<codegg::protocol::core::ModelFavoriteDto>,
        expected_revision: Option<u64>,
    },
    /// Completion for ModelFavoritesSet; `conflict` marks a stale revision.
    ModelFavoritesSetFinished {
        favorites: Vec<codegg::protocol::core::ModelFavoriteDto>,
        revision: Option<u64>,
        error: Option<String>,
        conflict: bool,
    },
    ConnectionLifecycle {
        action: ConnectionLifecycleAction,
        connection_id: String,
        expected_revision: u64,
    },
    /// Selection refresh completion: resolved selection, redacted connections,
    /// and the focused connection's model catalog when known.
    SessionSelectionLoaded {
        session_id: String,
        selection: Option<codegg::protocol::provider::SessionSelectionDto>,
        connections: Vec<codegg::protocol::provider::ProviderConnectionSummaryDto>,
        models: Vec<codegg::protocol::provider::SelectedModelDto>,
        focused_connection_id: Option<String>,
        error: Option<String>,
    },
    ConnectionLifecycleFinished {
        action: ConnectionLifecycleAction,
        connection_id: String,
        message: Option<String>,
        error: Option<String>,
    },
    TreeDialogLoaded {
        current_session_id: Option<String>,
        nodes: Vec<crate::components::dialogs::tree::TreeNode>,
        error: Option<String>,
    },
    ImportPreviewLoaded {
        request_id: u64,
        session: Option<codegg::session::Session>,
        msg_count: usize,
        error: Option<String>,
    },
    ImportConfirmed {
        request_id: u64,
        session: Option<codegg::session::Session>,
        error: Option<String>,
    },
    ResearchRunsLoaded {
        request_id: u64,
        runs: Vec<codegg::research::service::ResearchRunSummary>,
        error: Option<String>,
    },
    ResearchRunLoaded {
        request_id: u64,
        run_id: String,
        bundle: Option<Box<codegg::research::types::ResearchBundle>>,
        error: Option<String>,
    },
    ResearchSectionLoaded {
        request_id: u64,
        section: String,
        content: Option<(crate::components::dialogs::research::ReportSection, String)>,
        error: Option<String>,
    },
    MemoryResult {
        toast_message: String,
        is_error: bool,
    },
    DoctorResult {
        summary: String,
        is_error: bool,
    },
    AdvisorStatusLoaded {
        message: String,
        is_error: bool,
    },
    /// Run diagnostics asynchronously; the result is logged and shown as a toast.
    RunDoctor,
    ToolContracts,
    /// Run `/security-review` asynchronously. See `architecture/security.md`.
    SecurityReviewRun {
        id: String,
        root: PathBuf,
        args: codegg::security::workflow::SecurityReviewCommandArgs,
        lsp_tool: Option<Arc<codegg::tool::lsp::LspTool>>,
    },
    /// A background security review finished; the run id guards staleness.
    SecurityReviewFinished {
        id: String,
        receipt: Option<Box<codegg::security::workflow::SecurityReviewReceipt>>,
        error: Option<String>,
    },
    SubagentSpawnFinished {
        agent_name: String,
        session_id: String,
        task_id: u64,
        prompt: String,
        error: Option<String>,
    },
    /// A background git sidebar refresh finished; generation-guarded.
    GitSidebarRefreshFinished {
        generation: u64,
        root: Option<String>,
        branch: Option<String>,
        dirty: bool,
        staged_count: usize,
        unstaged_count: usize,
        untracked_count: usize,
        conflicted_count: usize,
        ahead: Option<i32>,
        behind: Option<i32>,
        error: Option<String>,
        /// Active operation family (merge, rebase, cherry-pick, revert, etc.).
        operation_state_label: Option<String>,
        available_actions: Vec<String>,
        conflicted_paths: Vec<String>,
    },
    RunHumanShell {
        command: String,
        promote_after: bool,
        cwd: PathBuf,
        confirmed_dangerous: bool,
    },
    RemoteShellRunAccepted {
        local_id: u64,
        command: String,
        cwd: PathBuf,
        promote_after: bool,
        shell_binding: (Option<String>, Option<String>),
        binding: codegg::shell::daemon::RemoteShellRunBinding,
    },
    RemoteShellRunCancelResult {
        message: String,
    },
    TestRun {
        scope: String,
        args: String,
    },
    TestRunFinished {
        request_id: u64,
        report: Option<Box<codegg::test_runner::TestReport>>,
        summary: Option<String>,
        error: Option<String>,
    },
    ShellEvent(codegg::shell::ShellEvent),
    RegisterShellHandle {
        id: u64,
        handle: codegg::shell::runtime::ShellHandle,
    },
    ShellInclude {
        id: u64,
        mode: String,
        question: Option<String>,
    },
    ShellRerun {
        id: u64,
    },
    ShellKill {
        id: u64,
    },
    ShellList,
    ShellShow {
        id: u64,
    },
    ShellAskSubmitted {
        id: u64,
        promotion_id: Option<uuid::Uuid>,
        text: String,
        error: Option<String>,
    },
    ShellPromotionStaged {
        result: ShellPromotionStageResult,
    },
    ShellPromotionsLoaded {
        session_id: String,
        workspace_id: Option<String>,
        promotions: Vec<codegg::protocol::core::HumanShellPromotionDto>,
        error: Option<String>,
    },
    /// The daemon's prompt-queue projection for one session (ADR-0035); `error`
    /// distinguishes a failed read from an empty queue.
    UserPromptQueueLoaded {
        session_id: String,
        entries: Vec<codegg::protocol::core::UserPromptQueueEntryDto>,
        error: Option<String>,
    },
    /// The daemon's answer to `UserPromptQueueDelete`. `entries` is the
    /// projection the delete produced; `code` separates a `delivering` refusal
    /// from other errors, and `error` never contains prompt text.
    UserPromptQueueDeleteFinished {
        request_id: u64,
        session_id: String,
        entries: Vec<codegg::protocol::core::UserPromptQueueEntryDto>,
        code: Option<String>,
        error: Option<String>,
    },
    /// An add finished; carries the minted `entry_id` and `text` for restoration.
    UserPromptQueueAddFinished {
        request_id: u64,
        session_id: String,
        entries: Vec<codegg::protocol::core::UserPromptQueueEntryDto>,
        code: Option<String>,
        error: Option<String>,
        entry_id: String,
        text: String,
    },
    UserPromptQueueEditFinished {
        request_id: u64,
        session_id: String,
        entries: Vec<codegg::protocol::core::UserPromptQueueEntryDto>,
        code: Option<String>,
        error: Option<String>,
        entry_id: String,
        text: String,
    },
    /// A reorder finished; `order_mismatch` makes the applier re-read once.
    UserPromptQueueReorderFinished {
        request_id: u64,
        session_id: String,
        entries: Vec<codegg::protocol::core::UserPromptQueueEntryDto>,
        code: Option<String>,
        error: Option<String>,
    },
    /// A send-now finished; carries the daemon's outcome, refusal included.
    UserPromptQueueSendNowFinished {
        request_id: u64,
        session_id: String,
        entries: Vec<codegg::protocol::core::UserPromptQueueEntryDto>,
        outcome: Option<codegg::protocol::core::UserPromptQueueSendNowResult>,
        error: Option<String>,
    },
    /// An addressed reply reached — or failed to reach — the turn owning the
    /// subagent. Carries the daemon's code for the shared refusal vocabulary;
    /// its sentence is only a scrubbed transport-error fallback.
    SubagentSteerFinished {
        request_id: u64,
        addressee: String,
        /// The user's own words, carried so a refusal can restore them.
        body: String,
        code: Option<String>,
        error: Option<String>,
    },
    ShellPromotionsSubmitted {
        promotions: Vec<(uuid::Uuid, u64)>,
        error: Option<String>,
    },
    /// A `TurnSubmit` request finished. Carries a typed outcome so the
    /// completion arm can distinguish contention, transport failure and refusal;
    /// `generation` fences staleness and `request_id` is the idempotency key.
    TurnSubmissionFinished {
        request_id: String,
        generation: u64,
        outcome: crate::app::turn_submit::TurnSubmitOutcome,
    },
    /// A `TurnCancel` request finished; superseded completions are dropped.
    TurnCancelRequested {
        session_id: String,
        turn_id: String,
        error: Option<String>,
    },
    TurnStartRequested {
        session_id: String,
        error: Option<String>,
    },
    TurnRetryRequested {
        session_id: String,
        turn_id: Option<String>,
        error: Option<String>,
    },
    ShellExpand {
        id: u64,
        stream: String,
        range: Option<String>,
    },
    TerminalShow {
        handle: String,
    },
    TerminalCreateFinished {
        request_id: u64,
        handle: Option<String>,
        workspace_id: Option<String>,
        command_label: Option<String>,
        error: Option<String>,
    },
    TerminalListFinished {
        request_id: u64,
        processes: Option<Vec<codegg::protocol::interactive_process::InteractiveProcessMetadata>>,
        error: Option<String>,
    },
    /// Completion of terminal attach; carries the attachment and initial chunk.
    TerminalAttachFinished {
        request_id: u64,
        handle: String,
        attachment_id: Option<String>,
        chunk: Option<codegg::protocol::interactive_process::InteractiveOutputChunk>,
        resync: Option<codegg::protocol::interactive_process::InteractiveResync>,
        error: Option<String>,
    },
    TerminalResumeFinished {
        request: TerminalResumeRequest,
        handle: String,
        chunk: Option<codegg::protocol::interactive_process::InteractiveOutputChunk>,
        resync: Option<codegg::protocol::interactive_process::InteractiveResync>,
        error: Option<String>,
    },
    /// Completion of a terminal operation; resize echo and terminate outcome.
    TerminalOpFinished {
        request_id: u64,
        op: String,
        handle: String,
        exit_code: Option<i32>,
        exit_signal: Option<i32>,
        cols: Option<u16>,
        rows: Option<u16>,
        error: Option<String>,
    },
    FileDiffStatsReady {
        path: PathBuf,
        generation: u64,
        result: crate::file_diff::FileDiffStatsResult,
    },
    ShareSessionFinished {
        session_id: String,
        session: Option<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    UnshareSessionFinished {
        session_id: String,
        session: Option<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    ExportSessionFinished {
        session_id: String,
        json: Option<String>,
        error: Option<String>,
    },
    GoalOperationFinished {
        session_id: String,
        op: String,
        response: Option<CoreResponse>,
        error: Option<String>,
        panel: bool,
    },
    /// Completion of the daemon's preview read; the TUI never reads a local copy.
    ChangeReviewOpened {
        request_id: u64,
        response: Option<CoreResponse>,
        error: Option<String>,
    },
    /// Completion of the daemon's `/revert`; the TUI never restores a file itself.
    RevertFinished {
        response: Option<CoreResponse>,
        error: Option<String>,
    },
    /// Completion of the daemon's diff read; the TUI never reads the tree itself.
    DiffFinished {
        response: Option<CoreResponse>,
        error: Option<String>,
    },
    SessionStateRefreshed {
        /// `Some` is authoritative; `None` means the read failed and the visible
        /// list must be left untouched.
        todos: Option<Vec<TodoEntry>>,
        active_goal: Option<crate::bus::events::GoalSnapshot>,
        error: Option<String>,
    },
    TasksListed {
        request_id: u64,
        tasks: Vec<serde_json::Value>,
        error: Option<String>,
    },
    TaskOperationFinished {
        request_id: u64,
        op: String,
        task_id: Option<String>,
        error: Option<String>,
    },
    TemplateSessionCreated {
        request_id: u64,
        session: Option<codegg::protocol::dto::Session>,
        agent: Option<String>,
        model: Option<String>,
        error: Option<String>,
    },
    /// Completion of a user-initiated new session (`n` in Normal mode, `/new`);
    /// created eagerly so session-scoped surfaces work before the first prompt.
    NewSessionCreated {
        request_id: u64,
        session: Option<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    /// Completion of nonblocking session creation for a prompt submitted before
    /// a session existed; route and prompt are carried for apply.
    PromptSessionCreated {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        prompt: String,
        session: Option<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    SessionSeamCreated {
        request_id: u64,
        session: Option<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    NotificationSent {
        error: Option<String>,
    },
    TuiStats,
    SessionMutationFinished {
        request_id: u64,
        op: SessionMutationOp,
        affected_ids: Vec<String>,
        message: String,
        reload_after: bool,
        error: Option<String>,
    },
    PluginCommandRun {
        spec: codegg::command::ProcessCommandSpec,
        args: Vec<String>,
        session_id: Option<String>,
        model: Option<String>,
        workspace_root: PathBuf,
    },
    PluginCommandFinished {
        invocation_id: String,
        command: String,
        tab_id: Option<String>,
        session_id: Option<String>,
        active_view_epoch: u64,
        response: Option<Box<codegg::protocol::plugin::PluginResponse>>,
        stdout: Option<String>,
        stderr: Option<String>,
        error: Option<String>,
    },
    PluginUiEffect {
        effect: codegg::protocol::ui::UiEffect,
    },
    PluginList,
    PluginInfo {
        selector: String,
    },
    PluginEnable {
        selector: String,
    },
    PluginDisable {
        selector: String,
    },
    PluginDoctor {
        selector: Option<String>,
    },
    PluginRemove {
        selector: String,
    },
    PluginInstall {
        path: String,
    },
    PluginListFinished {
        lines: Vec<String>,
        error: Option<String>,
    },
    PluginInfoFinished {
        plugin_id: String,
        lines: Vec<String>,
        error: Option<String>,
    },
    PluginEnableFinished {
        plugin_id: String,
        error: Option<String>,
    },
    PluginDisableFinished {
        plugin_id: String,
        error: Option<String>,
    },
    PluginDoctorFinished {
        lines: Vec<String>,
        error: Option<String>,
    },
    PluginRemoveFinished {
        plugin_id: String,
        removed_files: bool,
        install_path: Option<String>,
        warning: Option<String>,
        error: Option<String>,
    },
    PluginInstallFinished {
        source: String,
        lines: Vec<String>,
        error: Option<String>,
    },
    StartGetProject {
        request_id: u64,
        project_id: String,
        picker_generation: u64,
        picker_request_id: u64,
    },
    ProjectGetLoaded {
        request_id: u64,
        target_project_id: String,
        picker_generation: u64,
        picker_request_id: u64,
        result: Option<codegg::protocol::dto::ProjectDetailsDto>,
        error: Option<String>,
    },
    /// Completion of `ProjectGet` for permanent-destroy confirmation; no side effects.
    ProjectDestroyConfirmationLoaded {
        picker_request_id: u64,
        project_id: String,
        display_name: Option<String>,
        session_count: Option<usize>,
        error: Option<String>,
    },
    ProjectLifecycleFinished {
        picker_request_id: u64,
        project_id: String,
        error: Option<String>,
    },
    ProjectDeleteFinished {
        picker_request_id: u64,
        project_id: String,
        deleted_session_count: Option<usize>,
        error: Option<String>,
    },
    ProjectEditLoaded {
        picker_request_id: u64,
        project_id: String,
        display_name: Option<String>,
        root: Option<String>,
        expected_updated_at: Option<i64>,
        error: Option<String>,
    },
    ProjectUpdateFinished {
        picker_request_id: u64,
        project: Option<codegg::protocol::dto::ProjectSummaryDto>,
        workspace: Option<codegg::protocol::dto::ProjectWorkspaceSummaryDto>,
        previous_display_name: Option<String>,
        previous_root: Option<String>,
        error: Option<String>,
    },
    StartListProjectSessions {
        tab_id: crate::app::state::ProjectTabId,
        project_id: String,
        workspace_id: String,
    },
    ProjectSessionsLoaded {
        request_id: u64,
        tab_id: crate::app::state::ProjectTabId,
        project_id: String,
        workspace_id: String,
        sessions: Vec<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    StartRegisterWorkspace {
        path: String,
    },
    ProjectRegistered {
        request_id: u64,
        picker_request_id: u64,
        workspace_id: String,
        workspace_root: String,
        project_id: Option<String>,
        error: Option<String>,
    },
    NextProjectTab,
    PreviousProjectTab,
    CloseProjectTab,
    RefreshPresence {
        project_id: String,
    },
    /// Completion of a snapshot fetch, fenced by request id and reconnect epoch;
    /// `unauthorized` covers `project_not_found`, `unsupported` older daemons.
    PresenceSnapshotLoaded {
        request_id: u64,
        project_id: String,
        snapshot: Option<codegg::protocol::core::PresenceSnapshotDto>,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    /// Liveness hint (`CoreEvent::PresenceUpdated`); triggers a bounded re-fetch.
    PresenceHint {
        project_id: String,
    },
    ManifestRestoreRequested,
    /// Completion of `ProjectGet` during manifest restore; fenced by request and project id.
    ManifestRestoreProjectGetLoaded {
        request_id: u64,
        project_id: String,
        result: Option<codegg::protocol::dto::ProjectDetailsDto>,
        error: Option<String>,
    },
    /// Completion of manifest restore; carries the restored project/workspace/session triples.
    ManifestRestoreFinished {
        plan: crate::app::state::restore::RestorePlanWire,
        pending_heavy_load: Option<String>,
        diagnostics: Vec<crate::app::state::restore::RestoreDiagnosticWire>,
        daemon_capability_supported: bool,
    },
    ManifestPersistenceDisable,
    ManifestPersistenceEnable,
    ManifestPersistenceReset,
    EditUndoLatest {
        session_id: String,
        workspace_id: String,
    },
    EditReapplyLatest {
        session_id: String,
        workspace_id: String,
    },
    EditUndo {
        checkpoint_id: String,
        session_id: String,
        workspace_id: String,
    },
    EditReapply {
        checkpoint_id: String,
        session_id: String,
        workspace_id: String,
    },
    EditCheckpointList {
        session_id: String,
        workspace_id: String,
    },
    EditUndoFinished {
        session_id: String,
        result: Option<codegg::protocol::dto::EditRestoreResultDto>,
        error: Option<String>,
    },
    EditReapplyFinished {
        session_id: String,
        result: Option<codegg::protocol::dto::EditRestoreResultDto>,
        error: Option<String>,
    },
    EditCheckpointListFinished {
        session_id: String,
        checkpoints: Vec<codegg::protocol::dto::EditCheckpointSummaryDto>,
        error: Option<String>,
    },
    StartObserve {
        project_id: String,
        session_id: String,
    },
    /// Subscribe completion, fenced by request id and reconnect epoch;
    /// `unauthorized` covers `project_not_found`, `unsupported` older daemons.
    ObserveSubscribed {
        request_id: u64,
        project_id: String,
        session_id: String,
        subscription_id: Option<codegg::protocol::projection::replay::ProjectionSubscriptionId>,
        cursor: Option<codegg::protocol::projection::replay::ProjectionCursor>,
        /// Authoritative snapshot returned with the subscription.
        projection: Option<(
            codegg::protocol::projection::replay::ProjectionStreamDescriptor,
            codegg::protocol::projection::replay::ProjectionSnapshotBundle,
        )>,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    ObserveResumed {
        request_id: u64,
        project_id: String,
        session_id: String,
        subscription_id: Option<codegg::protocol::projection::replay::ProjectionSubscriptionId>,
        cursor: Option<codegg::protocol::projection::replay::ProjectionCursor>,
        projection: Option<(
            codegg::protocol::projection::replay::ProjectionStreamDescriptor,
            codegg::protocol::projection::replay::ProjectionSnapshotBundle,
        )>,
        replay: Option<codegg::protocol::projection::replay::ProjectionReplayBatch>,
        last_delivered_seq: u64,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        capabilities: Option<codegg::protocol::projection::caps::ProjectionCapabilities>,
        reconnect_epoch: u64,
    },
    /// Stop the active observation; carries the subscription id for unsubscribe.
    StopObserving,
    ObserveUnsubscribed {
        subscription_id: Option<codegg::protocol::projection::replay::ProjectionSubscriptionId>,
    },
    PrimaryProjectionSubscribed {
        request_id: u64,
        project_id: String,
        session_id: String,
        tab_id: Option<String>,
        subscription_id: Option<codegg::protocol::projection::replay::ProjectionSubscriptionId>,
        cursor: Option<codegg::protocol::projection::replay::ProjectionCursor>,
        projection: Option<(
            codegg::protocol::projection::replay::ProjectionStreamDescriptor,
            codegg::protocol::projection::replay::ProjectionSnapshotBundle,
        )>,
        error: Option<String>,
        unsupported: bool,
    },
    /// One bounded transcript page, fenced by request id, route token, tab, run
    /// and cursor so a stale completion is dropped.
    SubagentTranscriptPage {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        tab_id: String,
        run_id: String,
        from_ordinal: i64,
        page: Option<codegg::protocol::projection::dto::AgentRunTranscriptPageDto>,
        error: Option<String>,
        error_code: Option<String>,
    },
    /// The next bounded catch-up pass for one delegated tab; reads at most four
    /// pages and reschedules itself while rows remain.
    SubagentTranscriptPass {
        tab_id: String,
    },
    RefreshChat {
        project_id: String,
    },
    ChatHistoryLoaded {
        request_id: u64,
        project_id: String,
        channel_id: String,
        messages: Vec<codegg::protocol::core::ChatMessageDto>,
        next_cursor: u64,
        truncated: bool,
        retention_floor_seq: u64,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    ChatHistoryOlderLoaded {
        request_id: u64,
        project_id: String,
        channel_id: String,
        messages: Vec<codegg::protocol::core::ChatMessageDto>,
        has_older: bool,
        retention_floor_seq: u64,
        error: Option<String>,
        reconnect_epoch: u64,
    },
    ChatSyncLoaded {
        request_id: u64,
        project_id: String,
        channel_id: String,
        messages: Vec<codegg::protocol::core::ChatMessageDto>,
        next_cursor: u64,
        resync_required: bool,
        retention_floor_seq: u64,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    /// Send completion; `draft` echoes the body on failure, `duplicate` marks
    /// idempotent convergence.
    ChatMessageSent {
        request_id: u64,
        project_id: String,
        channel_id: String,
        message: Option<codegg::protocol::core::ChatMessageDto>,
        duplicate: bool,
        draft: String,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    ChatEditFinished {
        request_id: u64,
        project_id: String,
        channel_id: String,
        message: Option<codegg::protocol::core::ChatMessageDto>,
        message_id: String,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    ChatRedactFinished {
        request_id: u64,
        project_id: String,
        channel_id: String,
        message_id: String,
        revision: u64,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    ChatReadMarkerSet {
        project_id: String,
        channel_id: String,
        last_read_seq: u64,
        error: Option<String>,
    },
    ChatComposingLoaded {
        request_id: u64,
        project_id: String,
        channel_id: String,
        composing: Vec<codegg::protocol::core::ChatComposingDto>,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    /// Liveness hint for committed/composing chat; triggers a bounded re-fetch.
    ChatHint {
        project_id: String,
        channel_id: String,
    },
    ChatActionListLoaded {
        request_id: u64,
        project_id: String,
        channel_id: String,
        actions: Vec<codegg::protocol::core::ChatActionDto>,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    /// Action liveness hint (`ChatActionUpdated`); triggers a bounded re-fetch.
    ChatActionHint {
        project_id: String,
        channel_id: String,
        message_id: String,
    },
    /// Refresh the cached one-line LSP status shown in the footer.
    LspStatusRefreshRequested,
    LspStatusRefreshed {
        status: Option<String>,
    },
    LspStatusDetailRequested,
    LspStatusDetailLoaded {
        detail: Option<String>,
    },
    LspErrorsRequested {
        server_id: String,
    },
    LspServersRequested,
    LspCapabilitiesRequested {
        server_id: String,
    },
    LspRestartRequested {
        server_id: String,
    },
    /// A `/lsp` control form; the catalog id is always `lsp`.
    LspControlRequested {
        form: &'static str,
        argument: String,
    },
    /// A `/lsp` workflow form; one id, a declared form.
    LspWorkflowRequested {
        form: &'static str,
        argument: String,
    },
    NodeTelemetryRequested,
    /// Completion of node telemetry; snapshots are verbatim and never filled in.
    NodeTelemetryLoaded {
        nodes: Vec<codegg::protocol::dto::NodeTelemetryDto>,
        error: Option<String>,
    },
    /// Request a daemon-resolved policy snapshot; the TUI never invents state.
    PolicySnapshotRequested {
        request_id: u64,
        reason: crate::commands::policy::PolicySnapshotReason,
    },
    /// Completion of a policy snapshot; mismatched request ids are dropped.
    PolicySnapshotLoaded {
        request_id: u64,
        reason: crate::commands::policy::PolicySnapshotReason,
        preference: Option<codegg::protocol::core::RuntimePreferenceDto>,
        snapshot: Option<codegg::protocol::core::ExecutionPolicySnapshotDto>,
        error: Option<String>,
    },
    /// Completion of `RuntimePolicySet`; failures keep the previous policy cached.
    PolicyUpdateFinished {
        request_id: u64,
        preference: Option<codegg::protocol::core::RuntimePreferenceDto>,
        snapshot: Option<codegg::protocol::core::ExecutionPolicySnapshotDto>,
        error: Option<String>,
    },
    ReasoningPreferenceUpdated {
        request_id: u64,
        preference: Option<codegg::protocol::core::RuntimePreferenceDto>,
        previous: codegg::protocol::core::ReasoningMode,
        error: Option<String>,
    },
    /// Completion of `ReasoningPreferenceGet`; the selection is daemon state.
    ReasoningPreferenceLoaded {
        request_id: u64,
        preference: Option<codegg::protocol::core::RuntimePreferenceDto>,
        error: Option<String>,
    },
    /// Scheduling-sheet prefetch completion; stale completions are dropped and
    /// the prompt text is never moved.
    TaskSheetPrefetched {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        project_id: String,
        data: Option<crate::commands::work_orders::SheetPrefetchData>,
        error: Option<String>,
    },
    /// `WorkOrderCreate` completion. A late success is never undone; the
    /// projection refreshes when next foregrounded.
    WorkOrderCreated {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        project_id: String,
        prompt: String,
        work_order: Option<codegg::protocol::work_order::WorkOrderDto>,
        duplicate: bool,
        schedule_summary: String,
        error: Option<String>,
    },
    /// Task view list refresh completion; `generation` invalidates superseded answers.
    TaskViewRefreshed {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        generation: u64,
        project_id: String,
        work_orders: Vec<codegg::protocol::work_order::WorkOrderDto>,
        summary: Option<codegg::protocol::work_order::WorkOrderSummaryDto>,
        lanes: Vec<codegg::protocol::work_order::SequenceLaneDto>,
        capabilities_supported: bool,
        truncated: bool,
        error: Option<String>,
    },
    /// Lazy single-row occurrence detail for the selected row only.
    TaskOccurrenceLoaded {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        generation: u64,
        work_order_id: String,
        occurrence: Option<codegg::protocol::work_order::WorkOrderOccurrenceDto>,
        error: Option<String>,
    },
    /// CAS lane reorder completion; conflicts refresh the lane instead of
    /// applying speculative order.
    LaneReordered {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        generation: u64,
        lane_id: String,
        revision: u64,
        error: Option<String>,
    },
    /// Cancel/resume completion for waiting tasks only.
    TaskMutationFinished {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        generation: u64,
        op: String,
        work_order_id: String,
        error: Option<String>,
    },
    /// Materialized-session focus completion; opens through canonical session loading.
    TaskSessionFocus {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        generation: u64,
        project_id: String,
        session_id: String,
        sessions: Vec<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    TaskModelPrefetched {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        connection: Option<String>,
        model: Option<String>,
        revision: u64,
        error: Option<String>,
    },
    /// Best-effort Task-model persist after create; failures warn only.
    TaskModelPrefSaved {
        request_id: u64,
        revision: Option<u64>,
        error: Option<String>,
    },
    /// Global dashboard page completion; replaces the cache when `generation`
    /// and `reconnect_epoch` are current.
    WorkspaceDashboardLoaded {
        request_id: u64,
        generation: u64,
        reconnect_epoch: u64,
        rows: Vec<codegg::protocol::work_order::ProjectActivitySummaryDto>,
        truncated: bool,
        next_cursor: Option<String>,
        error: Option<String>,
    },
    /// Lazy inline expansion for the selected project.
    WorkspaceDashboardExpanded {
        request_id: u64,
        generation: u64,
        reconnect_epoch: u64,
        project_id: String,
        tasks: Vec<codegg::protocol::work_order::WorkOrderDto>,
        error: Option<String>,
    },
    /// A project's workspaces from `ProjectGet`.
    WorkspaceProjectLoaded {
        request_id: u64,
        view_instance_id: uuid::Uuid,
        generation: u64,
        reconnect_epoch: u64,
        project_id: String,
        project: Option<Box<codegg::protocol::dto::ProjectDetailsDto>>,
        error: Option<String>,
    },
    TaskProjectMaterialized {
        request_id: u64,
        project_id: String,
        workspace_id: String,
        generation: u64,
        reconnect_epoch: u64,
        project: Option<Box<codegg::protocol::dto::ProjectDetailsDto>>,
        error: Option<String>,
    },
    TaskScheduleProjectMaterialized {
        request_id: u64,
        project_id: String,
        workspace_id: String,
        reconnect_epoch: u64,
        project: Option<Box<codegg::protocol::dto::ProjectDetailsDto>>,
        error: Option<String>,
    },
    WorktreeRowsLoaded {
        request_id: u64,
        rows: Vec<codegg::protocol::dto::ManagedWorktreeDto>,
        error: Option<String>,
    },
    /// One cleanup answer; `error` is the daemon's refusal text verbatim.
    WorktreeCleanupFinished {
        request_id: u64,
        label: String,
        error: Option<String>,
    },
    WorkspaceWorktreesLoaded {
        request_id: u64,
        workspace_id: String,
        worktrees: Vec<codegg::protocol::dto::ManagedWorktreeDto>,
        error: Option<String>,
    },
    WorkspaceBranchesLoaded {
        request_id: u64,
        branches: Vec<String>,
        error: Option<String>,
    },
    /// The launch answered; `outcome` keeps the refusal/transport distinction so
    /// a retry reuses its idempotency key unless definitively refused.
    WorkspaceLaunchFinished {
        request_id: u64,
        session_id: Option<String>,
        workspace_id: Option<String>,
        branch: Option<String>,
        stage: String,
        converged: bool,
        outcome: WorkspaceLaunchOutcome,
        error: Option<String>,
    },
    /// `WorkOrderTriggerCreate` completion; `secret` is present only on fresh
    /// creation and is never logged.
    WorkOrderTriggerCreated {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        project_id: String,
        work_order_id: String,
        trigger: Option<codegg::protocol::work_order::TaskTriggerMetadataDto>,
        secret: Option<String>,
        duplicate: bool,
        error: Option<String>,
    },
    /// Trigger metadata listing for one WorkOrder (never secrets).
    WorkOrderTriggersListed {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        generation: u64,
        project_id: String,
        work_order_id: String,
        triggers: Vec<codegg::protocol::work_order::TaskTriggerMetadataDto>,
        truncated: bool,
        error: Option<String>,
    },
    /// `WorkOrderTriggerRevoke` completion; never displays a secret.
    WorkOrderTriggerRevoked {
        request_id: u64,
        route: crate::app::state::UiRouteToken,
        project_id: String,
        work_order_id: String,
        trigger_id: String,
        trigger: Option<codegg::protocol::work_order::TaskTriggerMetadataDto>,
        error: Option<String>,
    },
    /// `/team` membership and chat-policy view completion, fenced to the
    /// captured project; `unauthorized` and `unsupported` render identically.
    TeamMembershipLoaded {
        request_id: u64,
        project_id: String,
        memberships: Option<Vec<codegg::protocol::core::TeamMembershipDto>>,
        policy: Option<codegg::protocol::core::ChatProjectPolicyDto>,
        truncated: bool,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    /// Principal listing completion (LocalOwner-only, never secrets).
    TeamPrincipalsLoaded {
        request_id: u64,
        principals: Option<Vec<codegg::protocol::core::TeamPrincipalDto>>,
        truncated: bool,
        error: Option<String>,
        unauthorized: bool,
        reconnect_epoch: u64,
    },
    /// Token metadata listing for one principal (LocalOwner-only, never secrets).
    TeamTokensLoaded {
        request_id: u64,
        principal_id: String,
        tokens: Option<Vec<codegg::protocol::core::TeamTokenDto>>,
        truncated: bool,
        error: Option<String>,
        unauthorized: bool,
        reconnect_epoch: u64,
    },
    /// Team mutation completion; success refreshes `/team`, `message` is a
    /// structural summary and never carries secrets.
    TeamMutationFinished {
        request_id: u64,
        project_id: Option<String>,
        message: Option<String>,
        error: Option<String>,
        unauthorized: bool,
        reconnect_epoch: u64,
    },
    /// `TeamTokenCreate` completion; `plaintext` is present only on fresh
    /// creation and is never logged.
    TeamTokenCreated {
        request_id: u64,
        project_id: Option<String>,
        principal_id: String,
        token: Option<codegg::protocol::core::TeamTokenDto>,
        plaintext: Option<String>,
        error: Option<String>,
        unauthorized: bool,
        reconnect_epoch: u64,
    },
    /// `/control` lease view completion, fenced to the captured session and
    /// never carrying secrets.
    ControlLoaded {
        request_id: u64,
        session_id: String,
        controller: Option<codegg::protocol::core::SessionControllerDto>,
        requests: Vec<codegg::protocol::core::SessionControlRequestDto>,
        truncated: bool,
        error: Option<String>,
        unauthorized: bool,
        unsupported: bool,
        reconnect_epoch: u64,
    },
    /// Control mutation completion; success refreshes `/control`, never secrets.
    ControlMutationFinished {
        request_id: u64,
        session_id: Option<String>,
        message: Option<String>,
        error: Option<String>,
        unauthorized: bool,
        reconnect_epoch: u64,
    },
    ReposSnapshotLoaded {
        generation: u64,
        snapshot: Option<codegg::protocol::dto::ReposPanelSnapshotDto>,
        error: Option<String>,
    },
    ReposPinFinished {
        request_id: u64,
        snapshot: Option<codegg::protocol::dto::ReposPanelSnapshotDto>,
        error: Option<String>,
    },
    ReposRemoveFinished {
        request_id: u64,
        snapshot: Option<codegg::protocol::dto::ReposPanelSnapshotDto>,
        error: Option<String>,
    },
    ReposRegisterFinished {
        request_id: u64,
        label: String,
        error: Option<String>,
    },
    /// New-session options completion (generation-fenced per project).
    ReposOptionsLoaded {
        generation: u64,
        project_id: String,
        options: Option<codegg::protocol::dto::ReposNewSessionOptionsDto>,
        error: Option<String>,
    },
    ReposNewSessionStarted {
        request_id: u64,
        project_id: String,
        session: Option<codegg::protocol::dto::Session>,
        error: Option<String>,
    },
    /// Directory listing completion (generation-fenced).
    ReposDirectoryLoaded {
        generation: u64,
        listing: Option<codegg::protocol::dto::ReposDirectoryListDto>,
        error: Option<String>,
    },
    ReposDirectoryCreated {
        request_id: u64,
        host_id: Option<String>,
        parent: String,
        entry: Option<codegg::protocol::dto::ReposDirectoryEntryDto>,
        error: Option<String>,
    },
    /// `/ssh`: host list completion (generation-fenced).
    SshHostsLoaded {
        generation: u64,
        hosts: Option<Vec<codegg::protocol::dto::RemoteHostSummaryDto>>,
        error: Option<String>,
    },
    SshAddFinished {
        request_id: u64,
        host: Option<codegg::protocol::dto::RemoteHostSummaryDto>,
        error: Option<String>,
    },
    SshDeleteFinished {
        request_id: u64,
        host_id: String,
        error: Option<String>,
    },
    SshConnectFinished {
        request_id: u64,
        host_id: String,
        error: Option<String>,
    },
    /// `/git`: changes snapshot completion (generation-fenced).
    GitChangesLoaded {
        generation: u64,
        project_id: String,
        workspace_id: String,
        result: Option<codegg::protocol::git::GitChangesDto>,
        error: Option<String>,
    },
    /// `/git`: history snapshot completion (generation-fenced).
    GitHistoryLoaded {
        generation: u64,
        project_id: String,
        workspace_id: String,
        result: Option<codegg::protocol::git::GitHistoryDto>,
        error: Option<String>,
    },
    GitStageFinished {
        request_id: u64,
        paths: Vec<String>,
        result: Option<codegg::protocol::git::GitStageResultDto>,
        error: Option<String>,
    },
    GitCommitFinished {
        request_id: u64,
        result: Option<codegg::protocol::git::GitCommitResultDto>,
        error: Option<String>,
    },
    GitPushFinished {
        request_id: u64,
        choice: crate::app::state::git_panel::GitPushChoice,
        result: Option<codegg::protocol::git::GitPushResultDto>,
        error: Option<String>,
    },
    /// `/git`: commit-message generation completion (generation-fenced).
    GitCommitMessageGenerated {
        generation: u64,
        outcome: Option<codegg::protocol::git::GitCommitMessageOutcome>,
        error: Option<String>,
    },
    /// `/git`: diff read completion (request-fenced).
    GitDiffFinished {
        request_id: u64,
        response: Option<codegg::protocol::core::CoreResponse>,
        error: Option<String>,
    },
    /// `/debug`: read/control completion, fenced by request and generation.
    DebugLoaded {
        request_id: u64,
        generation: u64,
        result: Option<codegg::protocol::debug::DebugResultDto>,
        error: Option<String>,
    },
}

/// Send a command on the bounded TUI effect channel.
pub(crate) fn send_tui(tx: &mpsc::Sender<TuiCommand>, cmd: TuiCommand) -> bool {
    match tx.try_send(cmd) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(_)) => {
            tracing::warn!("TUI command channel full; dropping command");
            false
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tracing::warn!("TUI command channel closed; dropping command");
            false
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionMutationOp {
    Delete,
    /// A session was launched into an isolated checkout.
    Launch,
    Archive,
    Unarchive,
    Fork,
    BulkDelete,
    BulkArchive,
    BulkExport,
    Rename,
    UndoDelete,
}
