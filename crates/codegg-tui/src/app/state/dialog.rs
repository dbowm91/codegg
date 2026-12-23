//! Dialog state module: non-visual dialog domain state.

pub struct DialogState {
    pub job_detail_request: crate::app::state::async_request::AsyncUiRequestState,
    pub run_detail_request: crate::app::state::async_request::AsyncUiRequestState,
    pub test_run_history_request: crate::app::state::async_request::AsyncUiRequestState,
    /// In-memory per-parent rerun reservations held across session create and rerun.
    pub run_rerun_in_flight: std::collections::HashSet<String>,
    pub logs_tail_request: crate::app::state::async_request::AsyncUiRequestState,
    pub project_init_draft: Option<codegg::protocol::core::ProjectInitDraftDto>,
    // Transitional seeds for stateful dialogs whose async reducers are being
    // moved to FocusManager-owned instances. They are not render/input
    // authorities; all mounted components live in FocusManager.
    pub model_dialog: crate::components::dialogs::model::ModelDialog,
    pub session_dialog: crate::components::dialogs::session::SessionDialog,
    pub tree_dialog: crate::components::dialogs::tree::TreeDialog,
    pub theme_picker: Option<crate::components::dialogs::theme::ThemePickerDialog>,
    pub question_dialog: Option<crate::components::dialogs::question::QuestionDialog>,
    /// Command-mode palette state is a prompt completion surface, not a
    /// modal component and is not placed on the focus stack.
    pub command_palette: crate::components::dialogs::command::CommandPalette,
    pub question_session_id: Option<String>,
    pub permission_perm_id: Option<String>,
    pub permission_dialog: Option<crate::components::dialogs::permission::PermissionDialog>,
    /// Approvals that arrived while another one was on screen.
    ///
    /// A batch can ask for several approvals at once; each request stays queued
    /// so no daemon-side waiter is stranded without UI.
    pub permission_queue: std::collections::VecDeque<PendingPermission>,
    pub keybind_dialog: Option<crate::components::dialogs::keybind::KeybindDialog>,
    pub mcp_dialog: Option<crate::components::dialogs::mcp::McpDialog>,
    pub share_dialog: Option<crate::components::dialogs::share::ShareDialog>,
    pub import_dialog: Option<crate::components::dialogs::import::ImportDialog>,
    pub template_dialog: Option<crate::components::dialogs::template::TemplateDialog>,
    pub connect_dialog: Option<crate::components::dialogs::connect::ConnectDialog>,
    pub connection_selection_dialog:
        Option<crate::components::dialogs::connection_selection::ConnectionSelectionDialog>,
    pub goto_dialog: Option<crate::components::dialogs::goto::GotoDialog>,
    /// `/approval` / `/sandbox` fast-select seed. Mounted onto the focus
    /// stack by `open_policy_selector`; see `policy_selector.rs`.
    pub policy_selector: Option<crate::components::dialogs::policy_selector::PolicySelectorDialog>,
    pub plan_dialog: Option<crate::components::dialogs::plan::PlanDialog>,
    pub diff_dialog: Option<crate::components::dialogs::diff::DiffDialog>,
    pub review_dialog: Option<crate::components::dialogs::review::ReviewDialog>,
    pub security_review_dialog:
        Option<crate::components::dialogs::security_review::SecurityReviewDialog>,
    pub research_browser: Option<crate::components::dialogs::research::ResearchBrowserDialog>,
    pub help_dialog: Option<crate::components::dialogs::help::HelpDialog>,
    /// Currently viewed interactive terminal handle (for terminal dialog
    /// action shortcuts and key routing).
    pub terminal_detail_handle: Option<String>,
    pub pending_delete_session: Option<String>,
    pub pending_archive_session: Option<(String, bool)>,
    pub pending_bulk_delete: Option<usize>,
    pub pending_bulk_delete_ids: Option<Vec<String>>,
    pub pending_bulk_archive: Option<(usize, bool)>,
    pub pending_bulk_archive_ids: Option<Vec<String>>,
    pub pending_shell_command: Option<(String, bool, std::path::PathBuf)>,
    pub pending_connection_lifecycle: Option<(crate::app::ConnectionLifecycleAction, String, u64)>,
    /// Pending files-panel delete confirmation (ADR-0101). Typed so a
    /// confirmation only acts on the selection and workspace it opened for.
    pub pending_workspace_file_delete: Option<PendingWorkspaceFileDelete>,
    /// Pending repositories-panel confirmation action (repository removal or
    /// local repository add). Cleared by `push_dialog`; the opener records it
    /// after the confirmation is mounted.
    pub pending_repos_action: Option<PendingReposAction>,
    /// Confirmed-but-not-yet-applied approval/sandbox change
    /// awaiting explicit confirmation dialog(s). Bound to the preference
    /// revision the user saw (CAS); cancelling clears it and changes
    /// nothing.
    pub pending_policy_confirm: Option<crate::commands::policy::PendingPolicyConfirm>,
    /// Currently viewed shell detail command ID (for shell detail dialog action shortcuts).
    pub shell_detail_id: Option<u64>,
    /// Async request state for import preview/confirm operations.
    pub import_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for research browser operations (list, load run, load section).
    pub research_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for session reload operations.
    pub session_reload_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for single-session metadata refresh
    /// (`CoreEvent::SessionUpdated`, e.g. daemon-side auto-title).
    pub session_refresh_request: crate::app::state::AsyncUiRequestState,
    /// Session activation read. The selected session is rebound only after
    /// the daemon returns its current canonical workspace binding.
    pub session_activation_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for task list operations.
    pub task_list_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for task delete operations.
    pub task_delete_request: crate::app::state::AsyncUiRequestState,
    /// Scheduling-sheet prefetch (lanes,
    /// summary, capabilities, Task-model preference) before the sheet
    /// opens. Stale completions are dropped at apply time.
    pub task_sheet_request: crate::app::state::AsyncUiRequestState,
    /// `WorkOrderCreate` continuation. A late
    /// success may have committed daemon state; it is never undone —
    /// the projection refreshes when next foregrounded.
    pub work_order_create_request: crate::app::state::AsyncUiRequestState,
    /// Task view list refresh.
    pub work_order_list_request: crate::app::state::AsyncUiRequestState,
    /// CAS lane reorder.
    pub work_order_reorder_request: crate::app::state::AsyncUiRequestState,
    /// Cancel/resume/update mutations.
    pub work_order_mutation_request: crate::app::state::AsyncUiRequestState,
    /// Lazy single-row occurrence detail.
    pub work_order_occurrence_request: crate::app::state::AsyncUiRequestState,
    /// Task-model preference read/persist.
    pub task_model_pref_request: crate::app::state::AsyncUiRequestState,
    /// One-time trigger bearer display (transient, never persisted
    /// or logged; cleared on close/switch/reconnect/authority loss).
    pub trigger_secret: Option<crate::app::state::OneTimeTriggerSecret>,
    /// One-time device-token plaintext display (transient, never
    /// persisted or logged; cleared on close/switch/reconnect/authority
    /// loss). Token metadata stays listable; the credential is never
    /// re-readable.
    pub team_token_secret: Option<crate::app::state::OneTimeDeviceToken>,
    /// `TeamMembership*`/`TeamPrincipal*`/`TeamToken*`/chat-policy
    /// continuations for the `/team` administration surface. Stale
    /// completions (newer request, tab switch, reconnect) are dropped at
    /// apply time.
    pub team_request: crate::app::state::AsyncUiRequestState,
    pub workspace_team_request_id: Option<u64>,
    /// `SessionControl*` continuations for the `/control` shared-
    /// session surface. Stale completions are dropped at apply time.
    pub control_request: crate::app::state::AsyncUiRequestState,
    /// Last-known controller lease for the active session
    /// `(session_id, controller)`. Display cache only; authority stays
    /// daemon-side. `None` controller means the last fetch observed no
    /// active lease (idle or released). Refresh with `/control`.
    pub control_last: Option<(String, Option<codegg::protocol::core::SessionControllerDto>)>,
    /// `WorkOrderTriggerCreate` continuation (WorkOrder+trigger
    /// chain, retry, and rotation creates).
    pub trigger_create_request: crate::app::state::AsyncUiRequestState,
    /// Trigger metadata/revoke continuations (list/get/revoke).
    pub trigger_manage_request: crate::app::state::AsyncUiRequestState,
    /// Last-known trigger metadata per WorkOrder (DTOs only,
    /// never secrets). Drives Task-view status/retry/revoke/rotate.
    pub trigger_metadata: std::collections::HashMap<
        String,
        Vec<codegg::protocol::work_order::TaskTriggerMetadataDto>,
    >,
    /// Setup-incomplete diagnostics per WorkOrder (retry path
    /// without deleting the WorkOrder).
    pub trigger_setup_error: std::collections::HashMap<String, String>,
    /// User-requested trigger setups awaiting metadata
    /// reconciliation (ambiguous-timeout safe: list first, create only
    /// when no active trigger exists).
    pub trigger_setup_pending: std::collections::HashSet<String>,
    /// Open scheduling-sheet draft (`None`
    /// = sheet closed). The editable prompt text stays in the prompt
    /// widget until `WorkOrderCreate` succeeds; failure restores it
    /// exactly once.
    pub task_schedule_draft: Option<crate::app::state::TaskScheduleDraft>,
    /// ProjectGet continuation restoring the confirmed schedule's captured project/workspace.
    pub task_schedule_project_resolution_request: crate::app::state::AsyncUiRequestState,
    pub pending_task_schedule_project_resolution:
        Option<crate::app::state::PendingTaskScheduleProjectResolution>,
    /// Cached project Task view projection.
    /// Daemon-owned truth; this is a bounded display cache only.
    pub task_view: crate::app::state::TaskViewState,
    /// Async request state for template creation operations.
    pub template_create_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for user-initiated new-session creation (Ctrl+N,
    /// `/new`). Stale completions with a mismatched id are ignored.
    pub new_session_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for session mutation requests. Stale completions
    /// with a mismatched id are silently ignored.
    pub session_mutation_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for session message loading.
    pub session_messages_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for test run operations. Stale completions
    /// with a mismatched id are silently ignored.
    pub test_run_request: crate::app::state::AsyncUiRequestState,
    /// Async request state for interactive terminal operations
    /// (create/list/attach/resume/input/resize/detach/terminate/remove).
    /// Stale completions with a mismatched id are silently ignored.
    pub terminal_request: crate::app::state::AsyncUiRequestState,
    /// Project picker dialog state.
    pub project_picker: Option<crate::app::state::ProjectPickerState>,
    /// `/worktree` picker state. `None` when the box is closed; the rows are a
    /// rendering of one `ManagedWorktreeList` answer and never a cache.
    pub worktree_picker: Option<crate::app::state::WorktreePickerState>,
    /// Cached global Workspace dashboard
    /// projection (`None` = dashboard closed). Daemon-owned truth;
    /// this is a bounded display cache only. Entering/leaving never
    /// cancels daemon work.
    pub workspace_dashboard: Option<crate::app::state::WorkspaceDashboardState>,
    /// Monotonic target ids whose terminal result outlives the dashboard view.
    pub workspace_project_request_sequence: u64,
    pub workspace_composer_target_completion:
        Option<crate::app::state::workspace_view::ComposerTargetCompletion>,
    /// One immutable caller intent paired with the single pending target lookup.
    pub workspace_composer_target_intent:
        Option<crate::app::state::workspace_view::PendingComposerTargetAction>,
    /// `/queue` delete continuation. Stale completions are dropped at
    /// apply time, and `cancel()` on close invalidates any delete still in
    /// flight so a late answer cannot mutate a projection nobody is looking at.
    pub queue_delete_request: crate::app::state::AsyncUiRequestState,
    /// One generation per mutation kind rather than one shared slot: a
    /// delete racing an edit must not silently cancel the edit, and a single
    /// state would make whichever key was pressed last the only one that could
    /// ever land.
    pub queue_add_request: crate::app::state::AsyncUiRequestState,
    pub queue_edit_request: crate::app::state::AsyncUiRequestState,
    pub queue_reorder_request: crate::app::state::AsyncUiRequestState,
    /// In-flight send-now request. Its own generation, so a slow steer
    /// cannot be completed by — or overwrite — a later one.
    pub queue_send_request: crate::app::state::AsyncUiRequestState,
    pub project_agent_trust_read_request: crate::app::state::AsyncUiRequestState,
    pub project_agent_trust_record_request: crate::app::state::AsyncUiRequestState,
    pub project_agent_trust_workspace_id: Option<String>,
    pub project_agent_trust_state: Option<codegg::protocol::core::ProjectAgentTrustState>,
    pub project_agent_trust_read_deferred: bool,
}

/// A repositories-panel action awaiting confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingReposAction {
    /// Remove a repository (archive its sessions, never delete files).
    RemoveProject { project_id: String },
    /// Register a chosen directory as a local repository.
    AddLocalRepository { path: String, label: String },
    /// Register a chosen directory on a remote host as a remote repository.
    AddRemoteRepository {
        host_id: String,
        path: String,
        label: String,
    },
}

/// Which destructive files-panel operation a confirmation dialog asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceFileDeleteKind {
    /// Move the row to the system trash; recoverable and undoable.
    MoveToTrash,
    /// Remove the row permanently; not recoverable and never undoable.
    DeletePermanent,
}

/// The selection and workspace a files-panel delete confirmation was opened
/// for, captured when the dialog opened.
///
/// `TuiMsg::ConfirmResult` compares the live selection and execution context
/// against these fields, so a confirmation whose selection or workspace moved
/// cannot delete the new target. The dialog is closed without a request when
/// they differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingWorkspaceFileDelete {
    /// Which confirmed operation the dialog asks for.
    pub kind: WorkspaceFileDeleteKind,
    /// Workspace-relative path the confirmation names.
    pub path: String,
    /// Daemon project binding captured when the dialog opened.
    pub project_id: String,
    /// Daemon workspace binding captured when the dialog opened.
    pub workspace_id: String,
    /// The workspace root the tree was bound to when the dialog opened.
    pub root: std::path::PathBuf,
}

/// An approval the user has not answered yet, held so a later request cannot
/// evict it.
#[derive(Debug, Clone)]
pub struct PendingPermission {
    pub perm_id: String,
    pub request: codegg::permission::PermissionRequest,
}
