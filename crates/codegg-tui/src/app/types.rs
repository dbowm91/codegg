use crate::components::dialogs::help::HelpRoute;
use crate::components::dialogs::model::ModelTarget;

#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    None,
    Model,
    /// The agents management surface's *text report* (`/agents show`, `--all`,
    /// `diff`, `validate`, `reload`); `DialogType::Agent` is still its token.
    AgentsInfo,
    /// The agents management **surface** itself — the box the bare `/agents`
    /// opens and the one `Shift+H/J/K/L` docks into the Agents panel.
    Agents,
    Session,
    /// The help box, with the route it was opened by.
    ///
    /// The route is part of the **request** rather than a separate argument,
    /// so a call site cannot open the help box without saying which help box
    /// it is: the composer's chord (which owns the copy gesture) or the app's
    /// `/help` (which does not). See
    /// [`crate::components::dialogs::help::HelpRoute`].
    Help(HelpRoute),
    Tree,
    Files,
    Repos,
    Ssh,
    Git,
    Debug,
    Theme,
    Question,
    Permission,
    PanelManager,
    Mcp,
    Keybind,
    Share,
    Import,
    Template,
    Connect,
    ConnectionSelection,
    Context,
    Cost,
    Usage,
    Stats,
    Goto,
    Plan,
    Diff,
    Confirm,
    ProjectAgentTrust,
    Review,
    ResearchBrowser,
    SecurityReview,
    SourcePreview,
    ShellShow,
    Terminal,
    TaskList,
    GoalShow,
    MemoryResults,
    DoctorReport,
    /// Read-only `/logs` window: bounded daemon log tail plus retained
    /// toast notifications. Own variant so `ui_state.dialog` reports
    /// what is actually on screen.
    Logs,
    Plugin,
    RunDetail,
    TestRunHistory,
    JobDetail,
    ProjectPicker,
    /// `/worktree`: the current project's worktrees, for switching.
    WorktreePicker,
    Collaborators,
    ProjectChat,
    /// Project team administration
    /// view (durable membership management). FocusManager-owned; see
    /// `team.rs`. `/collaborators` remains ephemeral presence.
    Team,
    /// `/control` inspector. Split from `Team` because the panel host reads
    /// the discriminator to decide where a box docks; see
    /// [`crate::components::component::DialogType::Control`].
    Control,
    /// One-time device-token plaintext display (transient,
    /// secret-safe; see `device_secret.rs`). FocusManager-owned.
    TeamTokenSecret,
    /// Task scheduling sheet (confirm/cancel
    /// a WorkOrder create). FocusManager-owned; see `task_schedule.rs`.
    TaskSchedule,
    /// Project Task view (running/waiting/
    /// attention/recent). FocusManager-owned; see `task_view.rs`.
    TaskView,
    /// One-time external-trigger bearer display (transient,
    /// secret-safe; see `trigger_secret.rs`). FocusManager-owned.
    TriggerSecret,
    /// Global Workspace dashboard (bounded
    /// per-project activity rows). FocusManager-owned; see
    /// `workspace_dashboard.rs`. Not a durable Workspace object.
    WorkspaceDashboard,
    /// `/approval` + `/sandbox` fast-select. FocusManager-owned; see
    /// `policy_selector.rs`.
    PolicySelector,
    /// The session's waiting prompts. FocusManager-owned; see
    /// `components/dialogs/queue.rs`. The dialog map gives this identity no
    /// dock target, so the box is a modal and never docks.
    Queue,
    /// `/statusline`: the footer's element picker, FocusManager-owned; see `components/dialogs/status_line.rs`.
    StatusLine,
    Snippets,
    /// The Session panel's section editor; opened by `e` on the focused panel.
    SessionPanelSections,
}

impl Dialog {
    /// True when a dialog of any variant is on screen.
    ///
    /// The predicate covers **every** variant of the enum. An earlier
    /// version matched 50 of 53 and omitted `PanelManager` and `Control`.
    /// `scripts/check_command_argument_contract.py`
    /// fails when a variant is missing from this list.
    pub fn is_open(&self) -> bool {
        matches!(
            self,
            Self::Model
                | Self::AgentsInfo
                | Self::Session
                | Self::Help(_)
                | Self::Tree
                | Self::Files
                | Self::Repos
                | Self::Ssh
                | Self::Git
                | Self::Debug
                | Self::Agents
                | Self::Theme
                | Self::Question
                | Self::Permission
                | Self::PanelManager
                | Self::Mcp
                | Self::Keybind
                | Self::Share
                | Self::Import
                | Self::Template
                | Self::Connect
                | Self::ConnectionSelection
                | Self::Context
                | Self::Cost
                | Self::Usage
                | Self::Stats
                | Self::Goto
                | Self::Plan
                | Self::Diff
                | Self::Confirm
                | Self::ProjectAgentTrust
                | Self::Review
                | Self::ResearchBrowser
                | Self::SecurityReview
                | Self::SourcePreview
                | Self::ShellShow
                | Self::Terminal
                | Self::TaskList
                | Self::GoalShow
                | Self::MemoryResults
                | Self::DoctorReport
                | Self::Logs
                | Self::Plugin
                | Self::RunDetail
                | Self::TestRunHistory
                | Self::JobDetail
                | Self::ProjectPicker
                | Self::WorktreePicker
                | Self::Collaborators
                | Self::ProjectChat
                | Self::Team
                | Self::Control
                | Self::TeamTokenSecret
                | Self::TaskSchedule
                | Self::TaskView
                | Self::TriggerSecret
                | Self::WorkspaceDashboard
                | Self::PolicySelector
                | Self::Queue
                | Self::StatusLine
                | Self::Snippets
                | Self::SessionPanelSections
        )
    }
}

/// Synchronous component/user intent consumed by `App::process_msg`.
///
/// This enum is not a completion channel. Intent handlers may update cached
/// UI state or enqueue a typed `TuiCommand` effect for the runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum TuiMsg {
    SubmitPrompt,
    NavigateUp,
    NavigateDown,
    NavigateLeft,
    NavigateRight,
    CycleAgent,
    OpenModelDialog,
    OpenAgentDialog,
    OpenSessionDialog,
    OpenHelpDialog,
    /// Copy the composer's held selection to the system clipboard.
    ///
    /// ADR-0042 part 7: the copy gesture is the help box's, reached through
    /// the `space` chord. The help box **returns** this message rather than
    /// copying, because the focused component is a clone of the dialog and a
    /// clone cannot reach the app's composer. The app performs the copy and
    /// reports the outcome.
    CopyComposerSelection,
    OpenTreeDialog,
    OpenThemeDialog,
    OpenShareDialog,
    OpenImportDialog,
    OpenDiffDialog {
        old_content: Box<str>,
        new_content: Box<str>,
        title: Box<str>,
    },
    /// A model was chosen in the `/models` box, with the thinking level
    /// picked there for it, if any.
    SelectModel {
        model: String,
        reasoning: Option<codegg_protocol::core::ReasoningMode>,
        /// The session's own model (`/models`) or the advisor's model for this checkout (`/advisor`).
        target: ModelTarget,
    },
    /// The `/models` dialog asked to add or remove one favorite
    /// model/reasoning combo. The app sends the write; the UI updates from
    /// the daemon's response.
    ToggleModelFavorite {
        favorite: codegg_protocol::core::ModelFavoriteDto,
    },
    SelectSession(Box<Session>),
    SubmitConnect,
    /// Cancel the active daemon-owned OAuth sign-in flow from `/connect`.
    CancelOAuthConnect {
        flow_id: String,
    },
    /// The footer's element selection was committed: adopt it, store it, close; the app resolves the ids.
    StatusLineCommit {
        segments: Vec<String>,
    },
    /// The picker was cancelled: restore the selection it opened with; the box edits a copy.
    StatusLineRevert {
        segments: Vec<String>,
    },
    OpenSessionPanelSections,
    SessionPanelSectionsPreview {
        sections: Vec<String>,
    },
    SessionPanelSectionsCommit {
        sections: Vec<String>,
    },
    SessionPanelSectionsRevert {
        sections: Vec<String>,
    },
    CloseDialog,
    ProjectInitApprove,
    ProjectAgentTrustAnswer {
        allowed: bool,
    },
    ToggleSidebar,
    /// A directional pane gesture, resolved contextually.
    MoveDirection(crate::panels::PanelDirection),
    /// Put the keyboard on the panel docked at `placement`.
    FocusPanelAt {
        placement: crate::panels::PanelPlacement,
    },
    /// The terminal panel took the PTY's keyboard.
    ///
    /// A panel cannot focus the terminal itself: the focus flag lives on the
    /// controller the box also drives, and the toast that explains where
    /// keystrokes now go needs the app's message state.
    TerminalPanelFocus {
        handle: String,
    },
    /// Hand the keyboard back to the host (the panel's `Ctrl-]`).
    TerminalPanelBlur {
        handle: String,
    },
    /// Forward bytes to a live PTY.
    ///
    /// Carries the payload rather than the side effect on purpose: the send
    /// is a bounded daemon operation, and doing it in the command layer is
    /// what keeps a panel from becoming an execution surface.
    TerminalPanelInput {
        handle: String,
        bytes: Vec<u8>,
    },
    /// Clear the terminal's local scrollback and screen.
    TerminalPanelClear {
        handle: String,
    },
    /// Start a shell for the terminal panel.
    ///
    /// A panel can ask but cannot act: spawning is a daemon operation, and
    /// *which surface* the result lands on is app state a panel is
    /// structurally unable to see. One intent, one owner.
    StartTerminal,
    /// Load `panel` into the side column and close the manager.
    SelectPanel {
        panel: crate::panels::SidePanelId,
    },
    /// Bind `digit` to `panel` and persist it.
    SavePanelHotkey {
        digit: char,
        panel: crate::panels::SidePanelId,
    },
    /// Move the panel to `placement` and persist the choice.
    ///
    /// Separate from `SelectPanel` on purpose: the two answer different
    /// questions — *which panel* is loaded versus *where the panel lives* —
    /// and folding them together would make the layout strip a way to
    /// silently retarget the loaded panel.
    SetPanelPlacement {
        placement: crate::panels::PanelPlacement,
    },
    /// Step to the next placement. The manager's single layout key.
    CyclePanelPlacement,
    /// Put the manager's highlighted panel on `placement`.
    ///
    /// The Normal-mode directional inside the manager, so *where* a panel lives
    /// is the same gesture everywhere else in the TUI. Separate from
    /// [`SelectPanel`](Self::SelectPanel): this one positions and leaves the
    /// panel unloaded, so arriving on an edge and filling it are two
    /// deliberate acts rather than one gesture that silently starts a load.
    MovePanelTo {
        panel: crate::panels::SidePanelId,
        placement: crate::panels::PanelPlacement,
    },
    /// Toggle the `/sessions` list between the active workspace and the whole project.
    ToggleSessionScope,
    /// Show or hide empty session rows in `/sessions`.
    ToggleSessionShowEmpty,
    /// Start or confirm the counted cleanup of empty sessions.
    CleanupEmptySessions,
    /// Open the unified tasks overlay: todos, subagents, jobs.
    ToggleTasksList,
    ToggleFullscreen,
    ToggleReasoning,
    ToggleTts,
    CycleModelForward,
    CycleModelBackward,
    ClearSession,
    NewSession,
    CloseSession,
    CharInput(char),
    Backspace,
    Delete,
    CursorLeft,
    CursorRight,
    CursorHome,
    CursorEnd,
    PageUp,
    PageDown,
    Search,
    SearchNext,
    SearchPrev,
    ClearSearch,
    StashPrompt,
    RestorePrompt,
    CopyMessage,
    Quit,
    ExternalEditor,
    UndoDelete,
    /// Legacy alias for `ThemeCommit`. Kept so any in-tree call sites
    /// that still send `SelectTheme` continue to work; new code should
    /// prefer the `ThemePreviewChanged` / `ThemeCommit` / `ThemeRevert`
    /// trio.
    SelectTheme {
        theme_name: String,
    },
    /// Live-preview a theme in the running UI without persisting it. The
    /// app updates its current `Theme` to match; nothing is written to
    /// the database. Used while the user navigates the theme picker.
    ThemePreviewChanged {
        theme_id: String,
    },
    /// Persist a theme (DB row + config mirror) and close the picker.
    /// Distinct from `SelectTheme` so live preview can keep emitting
    /// previews until the user explicitly commits.
    ThemeCommit {
        theme_id: String,
    },
    /// Revert the running UI to the last committed theme. Used by Esc
    /// and by the dialog-close revert path.
    ThemeRevert,
    SubmitPermission {
        choice_index: usize,
    },
    SubmitQuestionAnswers {
        answers_json: String,
    },
    SelectTreeSession {
        session_id: String,
    },
    ForkTreeSession {
        session_id: String,
    },
    ForkSession {
        session_id: String,
    },
    /// Launch a session into an isolated checkout.
    ///
    /// `parent_session_id` is set when the launch is a *fork* of that
    /// session. `worktree_id` names the managed checkout to place the
    /// session in; `None` means a new checkout is allocated.
    LaunchSession {
        parent_session_id: Option<String>,
        worktree_id: Option<String>,
    },
    /// The selected session runs in the project's own root, so
    /// there is no managed checkout to reuse.
    LaunchNeedsCheckout,
    SubmitImportPreview,
    ConfirmImport,
    SelectTemplate {
        key: String,
        template: Box<SessionTemplate>,
    },
    GotoMessage {
        index: usize,
    },
    CopyShareUrl,
    McpAction {
        server_name: String,
        action: String,
    },
    KeybindChanged {
        action: String,
        binding: String,
    },
    ConfirmDeleteSession {
        session_id: String,
    },
    ConfirmArchiveSession {
        session_id: String,
        unarchive: bool,
    },
    ConfirmBulkDelete {
        count: usize,
        session_ids: Vec<String>,
    },
    ConfirmBulkArchive {
        count: usize,
        unarchive: bool,
        session_ids: Vec<String>,
    },
    ConfirmResult(Option<bool>),
    /// A row in the `/approval` / `/sandbox` fast-select was chosen. Exactly
    /// one axis is populated; `App::process_msg` forwards it to
    /// `policy::request_policy_change`, so the warning matrix and the
    /// daemon CAS still apply.
    PolicyOptionSelected {
        approval_mode: Option<String>,
        sandbox_profile: Option<String>,
    },
    /// `/Queue` asked the daemon to discard one entry.
    ///
    /// Carries the `entry_id` the box had selected rather than an index, so a
    /// projection that changed between the keystroke and the request cannot
    /// make the delete name a different prompt. The daemon decides whether it
    /// is allowed at all (`ControllerScope::QueueMutation`); the box does not
    /// pre-empt it.
    QueueDeleteSelected {
        entry_id: String,
    },
    /// Re-read the queue projection for the active session. Emitted by
    /// `r` in the box, which is the only surface the push path cannot cover —
    /// a mutation made by a second attached frontend.
    QueueRefreshRequested,
    /// `Enter` on a fresh compose step. The box has already left the
    /// text step by the time this is observed.
    ///
    /// Carries the composed text and **not** an `entry_id`: the id is minted
    /// here, at commit, rather than when the step opened. Minting it up front
    /// would make an abandoned compose step burn an id, and — worse — make the
    /// retry story ambiguous about which text the id belongs to.
    QueueAddCommitted {
        text: String,
        /// The resolved due time, or `None` for an immediate
        /// entry.
        ///
        /// An absolute instant, not a duration: the duration was resolved
        /// against the wall clock when the user pressed `Enter`, and resolving
        /// it again at submit time would silently slide the entry by however
        /// long the queue box took to get here.
        run_at_ms: Option<i64>,
    },
    /// `Enter` on the edit step.
    ///
    /// Carries the entry's **existing** id. An edit replaces text; it does not
    /// replace identity, and minting a new id would orphan the row the user
    /// meant to correct.
    QueueEditCommitted {
        entry_id: String,
        text: String,
        /// `None` clears an existing schedule.
        run_at_ms: Option<i64>,
    },
    /// A duration the box could not parse, refused **before** any request.
    ///
    /// Carries the offending input verbatim so the message can quote what the
    /// user actually typed. This is the input — a short grammar token the user
    /// just composed — and never prompt text, which is the thing the rest of
    /// this surface refuses to name anywhere.
    QueueScheduleRejected {
        input: String,
    },
    /// The complete desired order of the **operable** (pending) rows.
    ///
    /// Already filtered and permuted by the box — see
    /// `QueueDialog::pending_permutation` for why a client that sends every id
    /// it rendered is refused the moment one row is mid-delivery. The TUI
    /// builds the permutation and the daemon validates it; neither sorts the
    /// other's data.
    QueueReorderSelected {
        entry_ids: Vec<String>,
    },
    /// A reorder that cannot be expressed, named so the user gets a
    /// reason instead of a keypress that does nothing.
    QueueReorderUnavailable {
        reason: crate::components::dialogs::queue::QueueReorderRefusal,
    },
    /// `S` on a queued prompt — hand it to the turn that is already
    /// running instead of waiting for that turn to finish.
    ///
    /// Carries the entry id the box had selected, for the same reason delete
    /// does: a projection that landed between the keystroke and the request must
    /// not make this name a different prompt. Carries **no text** — the daemon
    /// loads what the `add` stored, so a keystroke cannot submit text that no
    /// queue entry accounts for.
    QueueSendNowSelected {
        entry_id: String,
    },
    /// A send-now that produced no request, named so the user gets a
    /// reason instead of a keypress that does nothing.
    QueueSendNowUnavailable {
        reason: crate::components::dialogs::queue::QueueSendRefusal,
    },
    ReviewOpenDiff {
        path: String,
    },
    ResearchOpenRun {
        run_id: String,
    },
    ResearchRefreshRuns,
    ResearchLoadSection {
        run_id: String,
        section: String,
    },
    /// Copy a file path to the clipboard and surface a toast.
    /// Emitted by the security review panel's "jump to file" action;
    /// the file is never opened or mutated.
    SecurityReviewJump {
        path: String,
        line: Option<u32>,
    },
    OpenSourcePreview {
        path: PathBuf,
        line: Option<u32>,
        origin_label: Option<String>,
    },
    // ── Project chat window (`ChatDialog`) ────────────────────────────
    //
    // Pure intents. The dialog owns presentation and local view state
    // only; every variant below is routed by `App::process_msg` into the
    // existing `commands/chat.rs` `start_chat_*` seams, which own the
    // daemon round-trip, authorization, and stale-completion guards.
    /// Send a composed message, optionally as a reply.
    ChatSend {
        body: String,
        reply_to: Option<String>,
    },
    /// Replace one message body. The daemon resolves the expected
    /// revision and reports conflicts; the client never guesses one.
    ChatEdit {
        message_id: String,
        body: String,
    },
    /// Redact one message body irreversibly.
    ChatRedact {
        message_id: String,
    },
    /// Advance the read marker to the newest retained message.
    ChatMarkRead,
    /// Page backward from the current window (daemon-side backward
    /// paging; gated on the negotiated capability).
    ChatLoadOlder,
    /// Reload the active channel.
    ChatRefresh,
    /// Move the window to another channel of the same project. The
    /// reducer validates the channel against the daemon's own listing
    /// before switching, so an unknown id is rejected client-side too.
    ChatSwitchChannel {
        channel_id: String,
    },
    /// The daemon does not advertise backward paging, so `u` cannot be
    /// served. Surfaced as a hint rather than a silent no-op.
    ChatPagingUnsupported,
    /// A chat surface asked the shared composer to open an editor for it.
    ChatComposerSeed(crate::chat_browser::ChatComposeSeed),
    /// The chat panel's `Esc`: drop the armed reply/edit context and keep the
    /// text.
    ///
    /// `Esc` is the **mode switch** everywhere now — it leaves insert mode and
    /// cancels an armed compose rather than handing the panel's selection back
    /// to the conversation. The panel owns that intent, so it names it.
    CancelChatComposer,
    /// The agents surface asked to act on one agent.
    ///
    /// A *selection*, not an instruction: the command layer resolves the
    /// agent's provenance and decides whether the action is even available,
    /// so a verb the surface could not offer is still refused here.
    AgentAction {
        selection: crate::commands::agent_editor::AgentSelection,
        name: String,
    },
    /// The agents **box**'s `q`: close it. Inert in the docked panel, which
    /// has nothing to close — the same split `/files` makes.
    AgentsClose,
    /// The surface answered its own scope question. A separate message rather than
    /// a flag on `AgentAction`, so the question and its answer cannot be confused.
    AgentScopeChosen {
        purpose: crate::commands::agent_editor::ScopePurpose,
        name: String,
        scope: codegg_protocol::document::DocumentScope,
    },
    OpenMcpDialog,
    OpenRunDetail {
        run_id: String,
    },
    OpenJobDetail {
        job_id: String,
    },
    CancelJob {
        job_id: String,
    },
    ShellInclude {
        id: String,
        mode: String,
    },
    ShellAsk {
        id: String,
    },
    ShellRerun {
        id: String,
    },
    ShellKill {
        id: String,
    },
    RunRerun {
        run_id: String,
        workspace_id: Option<String>,
    },
    RunPromote {
        run_id: String,
    },
    RunCopyId {
        run_id: String,
    },
    /// Provider Connections Milestone 3: user confirms a connection +
    /// model selection update from the dialog.
    SubmitSelectionUpdate {
        session_id: String,
        connection_id: String,
        connection_revision: Option<u64>,
        model_id: String,
        catalog_revision: Option<String>,
    },
    /// Provider Connections Milestone 3: the daemon reported the
    /// current selection state for the dialog.
    SessionSelectionUpdated {
        selection: codegg::protocol::provider::SessionSelectionDto,
    },
    /// Provider Connections Milestone 3: the daemon reported the
    /// updated list of selectable connections.
    ProviderConnectionsUpdated {
        connections: Vec<codegg::protocol::provider::ProviderConnectionSummaryDto>,
    },
    /// Provider Connections Milestone 3: the daemon reported the
    /// bounded model catalog for a connection.
    ProviderConnectionModelsUpdated {
        connection_id: String,
        catalog_revision: Option<String>,
        models: Vec<codegg::protocol::provider::SelectedModelDto>,
    },
    /// The connection highlight moved in the selection dialog. The model
    /// pane is scoped to one connection, so the app refetches that
    /// connection's catalog; without this the previously focused
    /// connection's models stayed on screen and Enter could pair them with
    /// the wrong connection.
    ConnectionFocusChanged {
        connection_id: String,
    },
    OpenConnectionRotation {
        connection_id: String,
        expected_revision: u64,
    },
    ConnectionLifecycle {
        action: ConnectionLifecycleAction,
        connection_id: String,
        expected_revision: u64,
    },
    /// Open the project picker dialog.
    OpenProjectPicker,
    /// Switch to a worktree the `/worktree` picker offered. The App resolves
    /// it to a launch; the picker itself never launches anything.
    WorktreeSwitch {
        worktree_id: String,
    },
    /// `/worktree new [name]`: create a managed worktree and launch onto it.
    /// `None` asks the daemon for its own generated branch name, so the
    /// frontend mints nothing (D5).
    WorktreeCreate {
        name: Option<String>,
    },
    /// Switch to the next project tab.
    NextProjectTab,
    /// Switch to the previous project tab.
    PreviousProjectTab,
    /// Close the active project tab.
    CloseProjectTab,
    /// Open the subagent with this projection `task_id` as a tab in the main
    /// buffer.
    ///
    /// Addressed by the projection's canonical id rather than a row index so
    /// every surface that can open a tab — the tasks overlay today, the
    /// sessions panel's subagent section — agrees on identity even
    /// if the rows shift underneath between the keypress and the dispatch.
    ///
    /// Carries no authority: opening a tab reads state the projection already
    /// published and sends nothing to the subagent. Interacting with a
    /// subagent is a separate surface, not approved for planning.
    OpenSubagentTab {
        task_id: String,
    },
    /// Move to the next subagent tab, wrapping through the conversation.
    NextCenterTab,
    /// Move to the previous subagent tab, wrapping through the conversation.
    PreviousCenterTab,
    /// Close the active subagent tab, returning to the main buffer.
    CloseCenterTab,
    /// Select a project tab by visible index.
    SelectProjectTabByIndex {
        index: usize,
    },
    /// Toggle the prompt composer between
    /// Session and Task submission modes. `InputMode` is untouched.
    ToggleComposerMode,
    /// The scheduling sheet confirmed with
    /// edited values. Validation runs in `App` (prompt preserved on
    /// error); success spawns the `WorkOrderCreate` continuation.
    /// It carries the focused queue insertion position/revision and the
    /// external-trigger toggle.
    TaskScheduleConfirm {
        delay_text: String,
        not_before_text: String,
        repeat_text: String,
        sequential: bool,
        lane_id: Option<String>,
        queue_insert_position: Option<usize>,
        queue_expected_revision: Option<u64>,
        external_trigger: bool,
        gate_join_all: bool,
        model: Option<String>,
    },
    /// Move the sheet selection (`delta`
    /// rows). Component-local navigation also exists; this covers
    /// App-driven sync paths.
    TaskScheduleMove {
        delta: isize,
    },
    /// Move the Task-view selection.
    TaskViewMove {
        delta: isize,
    },
    /// Reorder the selected waiting task
    /// within its lane (`delta` positions). CAS-guarded; conflicts
    /// refresh with "queue changed; retry".
    TaskViewReorder {
        delta: isize,
    },
    /// Open the selected row — materialized
    /// session via canonical routing, or detail refresh for future
    /// tasks (never a fake session).
    TaskViewOpen,
    /// Refresh the Task view projection.
    TaskViewRefresh,
    /// Cancel the selected waiting task
    /// (`WorkOrderCancel`; running sessions use session/job control).
    TaskViewCancel,
    /// Resume the selected paused task
    /// (`WorkOrderResume`).
    TaskViewResume,
    /// Fetch occurrence detail for the
    /// selected row (lazy single-row fetch, never N+1).
    TaskViewDetail,
    /// Close the one-time trigger secret dialog and forget the
    /// bearer. Metadata stays listable; the secret is never re-readable.
    TriggerSecretClose,
    /// Close the one-time device-token secret dialog and forget
    /// the plaintext. Token metadata stays listable; the credential is
    /// never re-readable (rotation is revoke + create).
    TeamTokenSecretClose,
    /// Create/retry the external trigger for the selected Task
    /// row (or the setup-incomplete WorkOrder). Idempotent via the
    /// deterministic creation key; ambiguous timeouts reconcile via
    /// metadata before minting a new credential.
    TaskTriggerSetup,
    /// Revoke the active trigger for the selected row
    /// (monotonic; rotation is revoke + create and needs explicit
    /// user choice).
    TaskTriggerRevoke,
    /// Explicit rotation for the selected row (revoke old then
    /// create replacement, showing only the new bearer). The human must
    /// choose it; lost responses never auto-revoke.
    TaskTriggerRotate,
    /// Refresh trigger metadata for the selected row (list/get,
    /// never secrets).
    TaskTriggerRefresh,
    /// Open the global Workspace dashboard.
    OpenWorkspaceDashboard,
    /// Move the dashboard selection.
    WorkspaceDashboardMove {
        delta: isize,
    },
    /// Descend from the dashboard — focus
    /// the selected project tab and open its Task view (Enter on an
    /// expanded project with running work goes through the same Task
    /// view path; the dashboard never fabricates a session).
    WorkspaceDashboardOpen,
    /// Bounded dashboard refresh (one
    /// aggregate request, never N+1).
    WorkspaceDashboardRefresh,
    /// The Workspace picker panel chose a project. Opens or focuses
    /// that project's tab through the canonical routing path.
    WorkspacePickerOpen {
        project_id: String,
    },
    /// Expand/collapse the selected
    /// project's inline running-task detail (one bounded lazy fetch).
    WorkspaceDashboardToggleExpand,
    /// `/files`: open a workspace-relative file in the editor.
    ///
    /// The `/files` box is a navigator and never holds a document itself, so
    /// this intent is what turns a selected row into an attachment. The path
    /// is workspace-relative and reaches `open_editor`, which owns the
    /// lexical validation and the daemon-authorized attach.
    FilesOpenSelected {
        path: String,
    },
    /// `/files`: close the `/files` box (`q`) — inert in the docked panel.
    FilesClose,
    /// `/files`: re-walk the workspace root.
    ///
    /// An intent, not a walk. The command layer owns the async read and the
    /// completion returns through the existing generation-guarded listing
    /// path, so a refresh that lands after the user changed project is
    /// dropped rather than painted over the new workspace.
    FilesRefresh,
    /// Files tree / `/files` box: open an inline new-file name field (`n`).
    FilesNewFile,
    /// Files tree / `/files` box: open an inline new-directory name field (`d`).
    FilesNewDirectory,
    /// Files tree / `/files` box: open an inline rename field for the
    /// selected row (`r`).
    FilesRename,
    /// Files tree / `/files` box: undo the latest daemon-journaled rename (`u`).
    FilesUndo,
    /// Files tree / `/files` box: redo the latest undone rename (`Shift+U`).
    FilesRedo,
    /// Files tree / `/files` box: duplicate the selected row in its parent
    /// (`Shift+D`); the daemon applies the free ` copy` suffix rule.
    FilesDuplicate,
    /// Files tree / `/files` box: copy the selected row's name to the
    /// clipboard and mark the row as the paste source (`Shift+C`).
    FilesCopyName,
    /// Files tree / `/files` box: paste the marked source into the selected
    /// directory (`Shift+P`); a no-op with no marked source.
    FilesPaste,
    /// Files tree / `/files` box: ask to confirm moving the selected row to
    /// the system trash (`Delete`).
    FilesTrashSelected,
    /// Files tree / `/files` box: ask to confirm permanently deleting the
    /// selected row (`Shift+Delete`).
    FilesDeletePermanent,
    /// Files tree / `/files` box: type one character into the inline name field.
    FilesInlineChar {
        ch: char,
    },
    /// Files tree / `/files` box: delete the last character of the inline name field.
    FilesInlineBackspace,
    /// Files tree / `/files` box: submit the inline name field (`Enter`).
    FilesInlineSubmit,
    /// Files tree / `/files` box: cancel the inline name field (`Esc`).
    FilesInlineCancel,
    /// `/files`: open `path` (`l`, and `Enter` on a directory).
    ///
    /// The box holds a *view* of the shared tree structure and cannot reach
    /// `App` from `render`, so the motion is an intent like opening a file:
    /// the command layer decides whether the directory opens in place, the
    /// scope slides, or — for a file, which has nothing to enter — the
    /// document opens, and issues the walk. The path is workspace-relative,
    /// exactly as the listing reported it.
    FilesDescend {
        path: String,
    },
    FilesToggle {
        path: String,
    },
    /// `/files`: go up one level (`h`).
    ///
    /// Carries the path of the row the cursor is on: the **authority**
    /// resolves the relation, against the unfiltered row set.
    FilesAscend {
        path: String,
    },
    /// `/files`: make `path` the selection (`j`, `k`, `Ctrl+d`, `Ctrl+u`).
    ///
    /// The surface names the row it wants; the authority records it. The
    /// selection is a **path**, so it does not depend on a filter.
    FilesSelect {
        path: String,
    },
    /// `/repos`: switch to the chosen session and close the box if open.
    ReposActivateSession {
        session_id: String,
    },
    /// `/repos`: bare pinned-slot label typed in the main composer Normal mode.
    ReposQuickSwitch {
        label: char,
    },
    /// `/repos`: close the box (`q`); inert in the docked panel.
    ReposClose,
    /// `/repos`: request a fresh panel snapshot now.
    ReposRefresh,
    /// `/repos`: pin or unpin the chosen session (`p`).
    ReposPinToggle {
        session_id: String,
    },
    /// `/repos`: apply an inline session rename.
    ReposRenameSession {
        session_id: String,
        new_title: String,
    },
    /// `/repos`: ask to confirm removing a repository header (`Delete`).
    ReposRequestRemove {
        project_id: String,
        label: String,
    },
    /// `/repos`: fork the selected session into its current workspace (`f`).
    ReposForkSession {
        session_id: String,
    },
    /// `/repos`: fork the selected session into a new managed checkout (`Shift+F`).
    ReposForkNewWorktree {
        session_id: String,
        project_id: String,
    },
    /// `/repos`: open the new-session box on a preferred repository.
    ReposNewSessionOpen {
        project_id: Option<String>,
    },
    /// `/repos`: load daemon-resolved new-session options for one repository.
    ReposNewSessionOptions {
        project_id: String,
    },
    /// `/repos`: start a new session from the three-option box selections.
    ReposStartNewSession {
        project_id: String,
        worktree_kind: String,
        worktree_id: Option<String>,
        base_branch: Option<String>,
        target_branch: Option<String>,
    },
    /// `/repos`: launch the remote-host add flow from the host picker.
    ReposAddRemoteHost,
    /// `/repos`: request one bounded directory listing (`None` = target home).
    ReposDirectoryRequest {
        host_id: Option<String>,
        path: Option<String>,
    },
    /// `/repos`: create a directory under the current listing (`d`).
    ReposDirectoryCreate {
        host_id: Option<String>,
        parent: String,
        name: String,
    },
    /// `/repos`: choose a directory from the picker and ask to add it.
    ReposDirectorySelect {
        host_id: Option<String>,
        path: String,
        label: String,
    },
    /// `/ssh`: request a fresh remote-host list.
    SshRefresh,
    /// `/ssh`: ask the daemon to wake the host and connect now.
    SshConnect {
        host_id: String,
    },
    /// `/ssh`: delete the host connection (stops it, tombstones, keeps repos).
    SshDelete {
        host_id: String,
    },
    /// `/ssh`: submit the add-host form; carries any write-only password.
    SshAddSubmit {
        request: codegg::protocol::dto::RemoteHostAddRequestDto,
    },
    /// `/ssh`: close the box (`q`/`Shift+Q`); inert when another modal is on top.
    SshClose,
    /// `/git`: request a fresh panel snapshot now.
    GitPanelRefresh,
    /// `/git`: switch between Changes and History.
    GitPanelSetView {
        view: crate::app::state::git_panel::GitPanelView,
    },
    /// `/git`: stage or unstage one path or section.
    GitPanelToggleStage {
        paths: Vec<String>,
        stage: bool,
    },
    /// `/git`: open the split diff for a path or commit.
    GitPanelOpenDiff {
        path: Option<String>,
        commit: Option<String>,
    },
    /// The diff browser asks to return to the Git panel.
    GitDiffReturnToPanel,
    /// `/git`: activate the pending generated commit message in preview.
    GitPanelActivatePreview,
    /// `/git`: blank the commit message and open the editor in Insert.
    GitPanelBlankMessage,
    /// `/git`: edit the commit message in the commit editor.
    GitPanelEditMessage,
    /// `/git`: confirm the commit from the confirm surface.
    GitPanelConfirmCommit,
    /// `/git`: execute the selected push option.
    GitPanelPush {
        choice: crate::app::state::git_panel::GitPushChoice,
    },
    /// `/git`: open the model picker for commit-message generation.
    GitPanelModelPicker,
    /// `/git`: close the panel (`q`).
    GitPanelClose,
    /// `/debug`: request a fresh bounded panel snapshot now.
    DebugPanelRefresh,
    /// `/debug`: launch a configuration from the picker.
    DebugPanelLaunch {
        kind: codegg::protocol::debug::DebugLaunchKindDto,
        label: Option<String>,
    },
    /// `/debug`: select the session to inspect.
    DebugPanelSelectSession(String),
    /// `/debug`: select a thread from the active session.
    DebugPanelSelectThread(i64),
    /// `/debug`: select a stack frame.
    DebugPanelSelectFrame(i64),
    /// `/debug`: send an execution control action.
    DebugPanelControl(codegg::protocol::debug::DebugControlActionDto),
    /// `/debug`: stop the active session.
    DebugPanelStop,
    /// `/debug`: add a watch expression and evaluate it.
    DebugPanelAddWatch(String),
    /// `/debug`: remove the watch at the given index.
    DebugPanelRemoveWatch(usize),
    /// `/debug`: submit one console command.
    DebugPanelConsoleInput(String),
    /// `/debug`: open `.codegg/debug.json` in the editor.
    DebugPanelEditConfig,
    /// `/debug`: show the debugger documentation pointer.
    DebugPanelDocs,
    /// `/debug`: close the panel (`q`).
    DebugPanelClose,
    Snippet(crate::commands::snippet::SnippetIntent),
    Skill {
        name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionLifecycleAction {
    Refresh,
    Enable,
    Disable,
    Delete,
    Restore,
    Purge,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub text: String,
    pub score: f64,
    pub last_used: i64,
    pub frequency: u32,
}

impl HistoryEntry {
    pub fn new(text: String) -> Self {
        let now = now_ms();
        Self {
            text,
            score: 1.0,
            last_used: now,
            frequency: 1,
        }
    }

    pub fn touch(&mut self) {
        self.frequency += 1;
        self.last_used = now_ms();
        self.recalc_score();
    }

    fn recalc_score(&mut self) {
        let now = now_ms();
        let age_hours = ((now - self.last_used) as f64) / 3600000.0;
        let recency = 1.0 / (1.0 + age_hours);
        let freq = (self.frequency as f64).ln() + 1.0;
        self.score = recency * freq;
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

use std::path::PathBuf;

use codegg::config::schema::SessionTemplate;
use codegg::session::models::Session;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct TodoEntry {
    pub content: String,
    pub status: String,
    pub priority: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionStatus {
    Idle,
    Working,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CompletionType {
    Slash,
    File,
    Agent,
}
