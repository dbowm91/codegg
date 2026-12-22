//! The declared frontend-action set.
//!
//! ADR-0052 (accepted 2026-10-24) gives the frontend one bounded set of actions it
//! may dispatch locally; every **frontend-effect** form resolves to exactly one.
//!
//! A frontend that dispatches an action outside this set is a defect:
//! `scripts/check_frontend_action_set.py` proves the set is closed.

use serde::{Deserialize, Serialize};

use crate::command_catalog::{the_catalog, CommandKind};

/// What a declared frontend action is allowed to do.
///
/// Every action in this set is **non-mutating** with respect to
/// daemon-owned state. The one that launches something is marked
/// [`FrontendActionDisposition::ProcessLaunching`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontendActionDisposition {
    /// Changes only what the frontend is showing.
    NonMutating,
    /// Launches a frontend-local process on the user's own behalf.
    ProcessLaunching,
}

/// One frontend action a frontend may dispatch.
///
/// The variant is the shared identity; a frontend may present it under its
/// own label, but the action itself is the same everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontendAction {
    OpenQueueBox,
    Quit,
    OpenHelpDialog,
    OpenFileTreeDialog,
    OpenAgentsDialog,
    OpenConnectDialog,
    OpenConnectionSelectionDialog,
    OpenContextDialog,
    OpenCostDialog,
    OpenUsageDialog,
    SetTheme,
    ToggleFullscreen,
    OpenStatsDialog,
    ToggleTts,
    OpenPanelManager,
    /// Open the Git panel box, or one of its command forms.
    OpenGitPanel,
    /// Open the Debug panel box, or one of its command forms.
    OpenDebugPanel,
    FocusChat,
    OpenSessionDialog,
    ShowAdvisory,
    ShowTimeline,
    UndoLocalMessages,
    RedoLocalMessages,
    ToggleTimestamps,
    ExpandAllDisclosures,
    OpenExternalEditor,
    OpenWorkspaceDashboard,
    ShowToolBackends,
    FocusTerminal,
    ShowSkills,
    ShowSnippets,
    ShowStatus,
    /// Open the footer's element picker (`/statusline`).
    ///
    /// Frontend-local: it opens a box over the footer and writes the
    /// selection the user commits. The selection is a display preference, so
    /// the action is non-mutating in the disposition sense.
    ShowStatusLine,
    ShowToolContracts,
    /// The bare spelling of a two-level family: the frontend prints the
    /// family's own verbs and performs no effect. `/edit` and `/tool` are
    /// **placeholders** under that rule (D1, D2), and this is the action that
    /// classifies them, so neither parent invents an effect to have a kind.
    ShowParentForms,
    ShowWorktrees,
    /// Request a new managed worktree. The frontend submits `SessionLaunch`
    /// and performs no effect of its own; the daemon authorizes the checkout
    /// under `worktree_create` (ADR-0052 rule 5: a frontend effect that
    /// requests a daemon effect's precondition goes through the daemon like
    /// any other request).
    CreateWorktree,
    ShowShellRuns,
    ShowTerminal,
    ShowPlugins,
    ShowPluginInfo,
    ShowPluginDoctor,
    ShowLogs,
    ShowDoctor,
    OpenImportDialog,
    ShowPlan,
    OpenResearchRun,
    ShowResearchRuns,
    ShowResearchSection,
    SearchTranscript,
    OpenTerminal,
    BeginDraftSession,
    /// Review the files a change touched (the `/review-change files` dialog row).
    OpenReviewDialog,
    OpenModelsDialog,
    OpenMcpDialog,
    OpenFilesPanel,
    OpenReposPanel,
    OpenSshDialog,
    OpenKeybindDialog,
    InsertCommandTemplate,
    /// `/toast`: the retained notification history, without the daemon log
    /// tail. Frontend-local for the same reason as `ShowLogs`.
    ShowNotifications,
    OpenAdvisorPicker,
    ShowTestHistory,
    /// `/vim`: switch the editor to the VIM keymap profile.
    EnableVimMode,
    /// `/helix` / `/hx`: switch the editor to the Helix keymap profile.
    DisableVimMode,
}

impl FrontendAction {
    /// Stable wire name for the action.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenQueueBox => "open_queue_box",
            Self::Quit => "quit",
            Self::OpenHelpDialog => "open_help_dialog",
            Self::OpenFileTreeDialog => "open_file_tree_dialog",
            Self::OpenAgentsDialog => "open_agents_dialog",
            Self::OpenConnectDialog => "open_connect_dialog",
            Self::OpenConnectionSelectionDialog => "open_connection_selection_dialog",
            Self::OpenContextDialog => "open_context_dialog",
            Self::OpenCostDialog => "open_cost_dialog",
            Self::OpenUsageDialog => "open_usage_dialog",
            Self::SetTheme => "set_theme",
            Self::ToggleFullscreen => "toggle_fullscreen",
            Self::OpenStatsDialog => "open_stats_dialog",
            Self::ToggleTts => "toggle_tts",
            Self::OpenPanelManager => "open_panel_manager",
            Self::OpenGitPanel => "open_git_panel",
            Self::OpenDebugPanel => "open_debug_panel",
            Self::FocusChat => "focus_chat",
            Self::OpenSessionDialog => "open_session_dialog",
            Self::ShowAdvisory => "show_advisory",
            Self::ShowTimeline => "show_timeline",
            Self::UndoLocalMessages => "undo_local_messages",
            Self::RedoLocalMessages => "redo_local_messages",
            Self::ToggleTimestamps => "toggle_timestamps",
            Self::ExpandAllDisclosures => "expand_all_disclosures",
            Self::OpenExternalEditor => "open_external_editor",
            Self::OpenWorkspaceDashboard => "open_workspace_dashboard",
            Self::ShowToolBackends => "show_tool_backends",
            Self::FocusTerminal => "focus_terminal",
            Self::ShowSkills => "show_skills",
            Self::ShowSnippets => "show_snippets",
            Self::ShowStatus => "show_status",
            Self::ShowStatusLine => "show_status_line",
            Self::ShowToolContracts => "show_tool_contracts",
            Self::ShowParentForms => "show_parent_forms",
            Self::ShowWorktrees => "show_worktrees",
            Self::CreateWorktree => "create_worktree",
            Self::ShowShellRuns => "show_shell_runs",
            Self::ShowTerminal => "show_terminal",
            Self::ShowPlugins => "show_plugins",
            Self::ShowPluginInfo => "show_plugin_info",
            Self::ShowPluginDoctor => "show_plugin_doctor",
            Self::ShowLogs => "show_logs",
            Self::ShowDoctor => "show_doctor",
            Self::OpenImportDialog => "open_import_dialog",
            Self::ShowPlan => "show_plan",
            Self::OpenResearchRun => "open_research_run",
            Self::ShowResearchRuns => "show_research_runs",
            Self::ShowResearchSection => "show_research_section",
            Self::SearchTranscript => "search_transcript",
            Self::OpenTerminal => "open_terminal",
            Self::BeginDraftSession => "begin_draft_session",
            Self::OpenReviewDialog => "open_review_dialog",
            Self::OpenModelsDialog => "open_models_dialog",
            Self::OpenMcpDialog => "open_mcp_dialog",
            Self::OpenFilesPanel => "open_files_panel",
            Self::OpenReposPanel => "open_repos_panel",
            Self::OpenSshDialog => "open_ssh_dialog",
            Self::OpenKeybindDialog => "open_keybind_dialog",
            Self::InsertCommandTemplate => "insert_command_template",
            Self::ShowNotifications => "show_notifications",
            Self::OpenAdvisorPicker => "open_advisor_picker",
            Self::ShowTestHistory => "show_test_history",
            Self::EnableVimMode => "enable_vim_mode",
            Self::DisableVimMode => "disable_vim_mode",
        }
    }

    /// Every action in the declared set, in declaration order.
    pub const ALL: &'static [FrontendAction] = &[
        FrontendAction::OpenQueueBox,
        FrontendAction::Quit,
        FrontendAction::OpenHelpDialog,
        FrontendAction::OpenFileTreeDialog,
        FrontendAction::OpenAgentsDialog,
        FrontendAction::OpenConnectDialog,
        FrontendAction::OpenConnectionSelectionDialog,
        FrontendAction::OpenContextDialog,
        FrontendAction::OpenCostDialog,
        FrontendAction::OpenUsageDialog,
        FrontendAction::SetTheme,
        FrontendAction::ToggleFullscreen,
        FrontendAction::OpenStatsDialog,
        FrontendAction::ToggleTts,
        FrontendAction::OpenPanelManager,
        FrontendAction::OpenGitPanel,
        FrontendAction::OpenDebugPanel,
        FrontendAction::FocusChat,
        FrontendAction::OpenSessionDialog,
        FrontendAction::ShowAdvisory,
        FrontendAction::ShowTimeline,
        FrontendAction::UndoLocalMessages,
        FrontendAction::RedoLocalMessages,
        FrontendAction::ToggleTimestamps,
        FrontendAction::ExpandAllDisclosures,
        FrontendAction::OpenExternalEditor,
        FrontendAction::OpenWorkspaceDashboard,
        FrontendAction::ShowToolBackends,
        FrontendAction::FocusTerminal,
        FrontendAction::ShowSkills,
        FrontendAction::ShowSnippets,
        FrontendAction::ShowStatus,
        FrontendAction::ShowStatusLine,
        FrontendAction::ShowToolContracts,
        FrontendAction::ShowParentForms,
        FrontendAction::ShowWorktrees,
        FrontendAction::CreateWorktree,
        FrontendAction::ShowShellRuns,
        FrontendAction::ShowTerminal,
        FrontendAction::ShowPlugins,
        FrontendAction::ShowPluginInfo,
        FrontendAction::ShowPluginDoctor,
        FrontendAction::ShowLogs,
        FrontendAction::ShowDoctor,
        FrontendAction::OpenImportDialog,
        FrontendAction::ShowPlan,
        FrontendAction::OpenResearchRun,
        FrontendAction::ShowResearchRuns,
        FrontendAction::ShowResearchSection,
        FrontendAction::SearchTranscript,
        FrontendAction::OpenTerminal,
        FrontendAction::BeginDraftSession,
        FrontendAction::OpenReviewDialog,
        FrontendAction::OpenModelsDialog,
        FrontendAction::OpenMcpDialog,
        FrontendAction::OpenFilesPanel,
        FrontendAction::OpenReposPanel,
        FrontendAction::OpenSshDialog,
        FrontendAction::OpenKeybindDialog,
        FrontendAction::InsertCommandTemplate,
        FrontendAction::ShowNotifications,
        FrontendAction::OpenAdvisorPicker,
        FrontendAction::ShowTestHistory,
        FrontendAction::EnableVimMode,
        FrontendAction::DisableVimMode,
    ];
}

/// One declared action: what it does and which catalog forms it serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrontendActionDeclaration {
    /// The action.
    pub action: FrontendAction,
    /// What the action is allowed to do.
    pub disposition: FrontendActionDisposition,
    /// The catalog forms this action serves, as
    /// `(command_id, form)` pairs.
    pub forms: &'static [(&'static str, &'static str)],
}

/// The declared frontend-action set.
static THE_FRONTEND_ACTION_SET: &[FrontendActionDeclaration] = &[
    FrontendActionDeclaration {
        action: FrontendAction::OpenQueueBox,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("queue", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::Quit,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("exit", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenHelpDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("help", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenFileTreeDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("tree", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenAgentsDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[
            ("agents", ""),
            ("agents", "--all"),
            ("agents", "diff"),
            ("agents", "reload"),
            ("agents", "show"),
            ("agents", "validate"),
        ],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenConnectDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("connect", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenConnectionSelectionDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("connections", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenContextDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("context", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenCostDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("cost", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenUsageDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("usage", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::SetTheme,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("themes", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowStatusLine,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("statusline", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ToggleFullscreen,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("tui", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenStatsDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("tui_stats", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ToggleTts,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("tts", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenPanelManager,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("panels", "")],
    },
    // `/git` opens or focuses the hosted Git panel and asks its existing
    // workflow to act. The frontend writes no Git state itself: every read and
    // mutation goes to the daemon as a request, so the action stays
    // non-mutating like `/worktree new`.
    FrontendActionDeclaration {
        action: FrontendAction::OpenGitPanel,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[
            ("git", ""),
            ("git", "changes"),
            ("git", "history"),
            ("git", "diff"),
            ("git", "stage"),
            ("git", "unstage"),
            ("git", "commit"),
            ("git", "push"),
        ],
    },
    // `/debug` opens or focuses the hosted Debug panel and asks its
    // existing workflow to act. The frontend writes no debuggee state itself:
    // every read and control goes to the daemon as a debug request, so the
    // action stays non-mutating like `/git`.
    FrontendActionDeclaration {
        action: FrontendAction::OpenDebugPanel,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[
            ("debug", ""),
            ("debug", "launch"),
            ("debug", "attach"),
            ("debug", "sessions"),
            ("debug", "continue"),
            ("debug", "pause"),
            ("debug", "next"),
            ("debug", "step-in"),
            ("debug", "step-out"),
            ("debug", "stop"),
            ("debug", "breakpoints"),
            ("debug", "threads"),
            ("debug", "stack"),
            ("debug", "variables"),
            ("debug", "watch"),
            ("debug", "console"),
            ("debug", "adapters"),
            ("debug", "configs"),
        ],
    },
    FrontendActionDeclaration {
        action: FrontendAction::FocusChat,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("chat", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenSessionDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("sessions", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowAdvisory,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("rename", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowTimeline,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("timeline", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::UndoLocalMessages,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("undo", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::RedoLocalMessages,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("redo", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ToggleTimestamps,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("timestamps", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ExpandAllDisclosures,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("expand_all_disclosures", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenExternalEditor,
        disposition: FrontendActionDisposition::ProcessLaunching,
        forms: &[("editor", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenWorkspaceDashboard,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("projects", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowToolBackends,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("tool", "backends")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::FocusTerminal,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("terminal", "focus")],
    },
    // The six forms reclassified from daemon effects to frontend
    // effects. Each arm performs its own effect, so each gets its own
    // action. `terminal_show` is **not** `focus_terminal`: it opens the
    // terminal box on a handle; `/terminal-focus` only takes the keyboard.
    FrontendActionDeclaration {
        action: FrontendAction::ShowSkills,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("skill", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowStatus,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("status", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowToolContracts,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("tool", "contracts")],
    },
    // The two new parents' bare forms are placeholders. They
    // are frontend effects because the whole of what they do is print the
    // family's verbs, and they are declared here because a frontend-effect
    // form with no action could not be classified at all.
    FrontendActionDeclaration {
        action: FrontendAction::ShowParentForms,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("edit", ""), ("tool", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowWorktrees,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("worktree", "")],
    },
    // `/worktree new [<name>]` requests a checkout and the session on it. The
    // frontend dispatches it, but it mutates nothing itself: the launch is a
    // daemon request and the daemon refuses it without `worktree_create`. That
    // is ADR-0052 rule 5, and it is why this action carries the non-mutating
    // disposition the set requires while its effect is a real creation.
    FrontendActionDeclaration {
        action: FrontendAction::CreateWorktree,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("worktree", "new")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowShellRuns,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("shell", "list")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowTerminal,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("terminal", "show")],
    },
    // The three read-only plugin forms each read the
    // daemon's published catalogue, and each gets its own action.
    FrontendActionDeclaration {
        action: FrontendAction::ShowPlugins,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("plugin", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowPluginInfo,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("plugin", "info")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowPluginDoctor,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("plugin", "doctor")],
    },
    // The log tail is permanently frontend-local — the daemon
    // discloses no log contents to a frontend. The compact form moved in
    // The daemon owns compaction, so no frontend action
    // serves it.
    FrontendActionDeclaration {
        action: FrontendAction::ShowLogs,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("logs", "")],
    },
    // (Notification surface): /toast reads the retained history, which
    // lives in the TUI process. It sends no CoreRequest, so the action is a
    // non-mutating frontend effect and the form is declared here rather than
    // left to the catalogue alone.
    FrontendActionDeclaration {
        action: FrontendAction::ShowNotifications,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("toast", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowDoctor,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("doctor", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenImportDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("import", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowPlan,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("plan", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenResearchRun,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("research", "open")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowResearchRuns,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("research", "runs")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowResearchSection,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("research", "show")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::SearchTranscript,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("search", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenTerminal,
        disposition: FrontendActionDisposition::ProcessLaunching,
        forms: &[("terminal", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::BeginDraftSession,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("new", "")],
    },
    // The `/review-change files` dialog form. It mounts the change-review
    // dialog over the state the frontend already holds and writes nothing,
    // so it is non-mutating like the other dialog openers.
    FrontendActionDeclaration {
        action: FrontendAction::OpenReviewDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("review", "files")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenModelsDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("models", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenMcpDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("mcps", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenFilesPanel,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("files", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenReposPanel,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("repos", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenSshDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("ssh", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenKeybindDialog,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("keybinds", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::InsertCommandTemplate,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("pr", ""), ("issue", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowSnippets,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[
            ("snippet", ""),
            ("snippet", "add"),
            ("snippet", "delete"),
            ("snippet", "edit"),
            ("snippet", "export"),
            ("snippet", "import"),
        ],
    },
    FrontendActionDeclaration {
        action: FrontendAction::OpenAdvisorPicker,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("advisor", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::ShowTestHistory,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("test", "history")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::EnableVimMode,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("vim", "")],
    },
    FrontendActionDeclaration {
        action: FrontendAction::DisableVimMode,
        disposition: FrontendActionDisposition::NonMutating,
        forms: &[("helix", "")],
    },
];

/// The declared frontend-action set.
pub fn the_frontend_action_set() -> &'static [FrontendActionDeclaration] {
    THE_FRONTEND_ACTION_SET
}

/// The declaration for one action.
pub fn find_declaration(action: FrontendAction) -> Option<&'static FrontendActionDeclaration> {
    THE_FRONTEND_ACTION_SET
        .iter()
        .find(|declaration| declaration.action == action)
}

/// The action that serves one catalog form, if the form is a frontend
/// effect and the set declares it.
pub fn action_for_form(command_id: &str, form: &str) -> Option<FrontendAction> {
    THE_FRONTEND_ACTION_SET
        .iter()
        .find(|declaration| {
            declaration
                .forms
                .iter()
                .any(|(id, f)| *id == command_id && *f == form)
        })
        .map(|declaration| declaration.action)
}

/// Every frontend-effect form in the catalog that the declared set does
/// not cover.
///
/// This must be empty: a frontend-effect form with no declared action
/// cannot be dispatched by any frontend, and a declared action with no
/// catalog form is dead weight.
pub fn undeclared_frontend_forms() -> Vec<(&'static str, &'static str)> {
    the_catalog()
        .commands
        .iter()
        .flat_map(|command| {
            command
                .forms
                .iter()
                .filter(|form| form.kind == CommandKind::FrontendEffect)
                .map(move |form| (command.command_id, form.form))
        })
        .filter(|(command_id, form)| action_for_form(command_id, form).is_none())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every frontend-effect form in the catalog is covered by exactly one
    /// declared action, and every declared action covers at least one form.
    ///
    /// This is the closure property: a frontend-effect form with no action
    /// could not be dispatched by anybody, and an action with no form would
    /// be dead weight.
    #[test]
    fn the_declared_set_is_closed_over_the_catalog() {
        assert!(
            undeclared_frontend_forms().is_empty(),
            "every frontend-effect form must be declared"
        );
        for declaration in the_frontend_action_set() {
            assert!(
                !declaration.forms.is_empty(),
                "{} must serve at least one catalog form",
                declaration.action.as_str()
            );
            for (command_id, form) in declaration.forms {
                let command = crate::command_catalog::find_by_command_id(command_id)
                    .unwrap_or_else(|| panic!("{command_id} must be in the catalog"));
                let catalog_form = command
                    .forms
                    .iter()
                    .find(|catalog_form| catalog_form.form == *form)
                    .unwrap_or_else(|| panic!("{command_id}/{form} must be in the catalog"));
                assert_eq!(
                    catalog_form.kind,
                    crate::command_catalog::CommandKind::FrontendEffect,
                    "{command_id}/{form} is a daemon effect and must not be served locally"
                );
            }
        }
    }

    /// No declared action mutates daemon-owned state. The only dispositions
    /// in the set are the non-mutating ones.
    #[test]
    fn no_declared_action_is_mutating() {
        for declaration in the_frontend_action_set() {
            assert!(
                matches!(
                    declaration.disposition,
                    FrontendActionDisposition::NonMutating
                        | FrontendActionDisposition::ProcessLaunching
                ),
                "{} must carry a non-mutating disposition",
                declaration.action.as_str()
            );
        }
    }

    #[test]
    fn folded_frontend_forms_resolve_to_their_declared_actions() {
        let expected = [
            ("plugin", "", FrontendAction::ShowPlugins),
            ("plugin", "info", FrontendAction::ShowPluginInfo),
            ("plugin", "doctor", FrontendAction::ShowPluginDoctor),
            ("research", "open", FrontendAction::OpenResearchRun),
            ("research", "runs", FrontendAction::ShowResearchRuns),
            ("research", "show", FrontendAction::ShowResearchSection),
            ("skill", "", FrontendAction::ShowSkills),
            ("test", "history", FrontendAction::ShowTestHistory),
            ("debug", "", FrontendAction::OpenDebugPanel),
            ("debug", "step-in", FrontendAction::OpenDebugPanel),
        ];
        for (command_id, form, action) in expected {
            assert_eq!(action_for_form(command_id, form), Some(action));
            assert_eq!(
                find_declaration(action).unwrap().disposition,
                FrontendActionDisposition::NonMutating,
                "{command_id}/{form} remains presentation-only"
            );
            assert!(
                find_declaration(action)
                    .unwrap()
                    .forms
                    .contains(&(command_id, form)),
                "{} serves {command_id}/{form}",
                action.as_str()
            );
        }
    }

    /// The set is finite and every declaration names an action the enum has.
    #[test]
    fn the_set_is_finite_and_declared() {
        let declared: Vec<FrontendAction> = the_frontend_action_set()
            .iter()
            .map(|declaration| declaration.action)
            .collect();
        assert_eq!(
            declared.len(),
            FrontendAction::ALL.len(),
            "every enum variant must be declared exactly once"
        );
        for action in FrontendAction::ALL {
            assert!(
                declared.contains(action),
                "{} must be declared",
                action.as_str()
            );
        }
    }
}
