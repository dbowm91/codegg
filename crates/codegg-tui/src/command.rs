use crate::app::Dialog;
use crate::plugin::registry::{PluginCommandRegistration, PluginRegistry};
use codegg::util::fuzzy::fuzzy_score;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandCategory {
    Session,
    Agent,
    System,
}

/// Stable user-facing task domains used by discovery surfaces.
///
/// `CommandCategory` remains available for compatibility with the older
/// three-way classification.  This taxonomy is presentation metadata only;
/// it does not decide whether a command may execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
pub enum CommandDomain {
    Project,
    Session,
    Agent,
    Execution,
    GitReview,
    Research,
    Provider,
    Collaboration,
    Memory,
    Diagnostics,
    System,
}

impl fmt::Display for CommandDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Project => "Project",
            Self::Session => "Session",
            Self::Agent => "Agent",
            Self::Execution => "Execution",
            Self::GitReview => "Git/Review",
            Self::Research => "Research",
            Self::Provider => "Provider",
            Self::Collaboration => "Collaboration",
            Self::Memory => "Memory",
            Self::Diagnostics => "Diagnostics",
            Self::System => "System",
        };
        write!(f, "{label}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandScope {
    Global,
    Project,
}

impl fmt::Display for CommandScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            if matches!(self, Self::Project) {
                "project"
            } else {
                "global"
            }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandSource {
    BuiltIn,
    Config,
    Project,
    Plugin { id: String },
}

impl fmt::Display for CommandSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltIn => write!(f, "built-in"),
            Self::Config => write!(f, "config"),
            Self::Project => write!(f, "project"),
            Self::Plugin { id } => write!(f, "plugin:{id}"),
        }
    }
}

impl fmt::Display for CommandCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandCategory::Session => write!(f, "Session"),
            CommandCategory::Agent => write!(f, "Agent"),
            CommandCategory::System => write!(f, "System"),
        }
    }
}

/// Exhaustive built-in slash operations.
///
/// Each variant corresponds to one executable built-in command authority
/// in the canonical registry. Aliases resolve to the same variant as
/// their canonical command. The TUI dispatcher matches this enum
/// exhaustively; no production branch may introduce a new built-in
/// behavior by comparing a raw command name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinSlashAction {
    ProjectInit,
    Reload,
    Skills,
    Exit,
    Help,
    Tree,
    AgentSelect,
    Agents,
    /// Interrupt the turn the agent is currently running.
    Stop,
    /// Carry on after a stopped turn.
    ///
    /// Spelled `/start`, not `/resume`: `/sessions` has answered `resume`
    /// since before turns were stoppable, and there it means "pick a stored
    /// session back up" — a different act from carrying on after a stopped
    /// turn. The registry rejects a name/alias collision rather than letting
    /// one silently shadow the other, so the newer command takes the
    /// unambiguous spelling and pairs with `/stop`.
    StartTurn,
    New,
    Compact,
    Connect,
    Connections,
    Status,
    /// Read the daemon-owned bounded advisor configuration status.
    Advisor,
    Policy,
    Approval,
    Sandbox,
    Network,
    Context,
    Cost,
    Usage,
    Themes,
    Tui,
    TuiStats,
    Tts,
    Collaborators,
    Team,
    Control,
    Observe,
    StopObserving,
    /// Open the side-panel manager. The second spelling of `Shift+S`, so
    /// the panel switcher is reachable while composing a prompt — where
    /// `Shift+S` is the letter `S` and must stay typeable.
    Panels,
    Chat,
    ChatSend,
    ChatReply,
    ChatHistory,
    ChatSync,
    ChatRead,
    ChatEdit,
    ChatRedact,
    ChatComposing,
    ChatActionTask,
    ChatActionReview,
    ChatActionList,
    Sessions,
    Share,
    Unshare,
    Rename,
    Timeline,
    Undo,
    Redo,
    Export,
    Import,
    Timestamps,
    Thinking,
    /// Cycle the per-turn extended-thinking setting (off / default / effort).
    Reasoning,
    /// Expand every tool call and every reasoning block in the transcript, or
    /// collapse every one of them.
    ExpandAllDisclosures,
    ModelsRefresh,
    Variants,
    Fork,
    Worktree,
    Editor,
    /// M006-A: open one workspace-relative document in the
    /// editor primary view.
    OpenDocument,
    Loop,
    Tasks,
    Task,
    Workspace,
    Schedules,
    TaskDel,
    Memory,
    MemorySearch,
    MemoryList,
    MemoryRemember,
    MemoryForget,
    MemoryConsolidate,
    Habits,
    HabitDismiss,
    SkillPromote,
    SkillProposals,
    SkillProposal,
    Goal,
    Plan,
    State,
    Search,
    Doctor,
    /// Read-only window over recent daemon log lines and the retained
    /// toast history.
    Logs,
    /// Open the retained notification history without daemon log lines.
    Toast,
    ToolContracts,
    LspStatus,
    /// Eggwork M002: read-only view of the configured remote nodes' host
    /// telemetry.
    Nodes,
    LspPreviews,
    LspPreview,
    LspPreviewClear,
    LspPreviewRefresh,
    LspPreviewApply,
    /// M006-E: open a review of a pending agent change. Applies nothing
    /// until the user accepts it.
    Review,
    LspServers,
    LspCapabilities,
    LspErrors,
    LspRoot,
    LspDoctor,
    LspContextDiagnostics,
    LspRepairLocal,
    LspRepairHunk,
    LspReviewFile,
    LspReviewDiff,
    LspSecurityReview,
    LspImpact,
    LspTestRepair,
    LspInterface,
    LspCrossRepair,
    LspCallNeighbors,
    LspRestart,
    LspStop,
    LspCacheStatus,
    LspCacheClear,
    ToolBackends,
    Diff,
    Tests,
    Test,
    Revert,
    EditUndo,
    EditReapply,
    EditCheckpoints,
    Research,
    ResearchRuns,
    ResearchOpen,
    ResearchShow,
    SecurityReview,
    SecurityReviewShow,
    SecurityReviewCancel,
    ShellList,
    ShellShow,
    ShellInclude,
    ShellRerun,
    ShellKill,
    ShellAsk,
    ShellExpand,
    Plugins,
    TerminalCreate,
    TerminalList,
    TerminalAttach,
    TerminalShow,
    TerminalFocus,
    TerminalSend,
    TerminalResize,
    TerminalResume,
    TerminalDetach,
    TerminalTerminate,
    TerminalRemove,
    /// Bare `/terminal`: show the active interactive terminal in a box.
    Terminal,
    /// `/terminal-clear`: drop a terminal's local scrollback.
    TerminalClear,
    PluginInfo,
    PluginEnable,
    PluginDisable,
    PluginDoctor,
    PluginRemove,
    PluginInstall,
    /// M004: open the session's waiting-prompt box.
    Queue,
    /// C007: address the next prompt to one subagent (`/subagent-send`), or
    /// clear that address (`/subagent-send off`).
    ///
    /// A command rather than a key on purpose. C007 §5 binds no new chord:
    /// arming is a mode the user must be able to see, name, and undo from
    /// the palette, and a key would give it none of those.
    SubagentSend,
}

/// Typed executable authority for a registry entry.
///
/// The registry owns names, aliases, and discovery metadata, but
/// execution dispatches on this action. `Dialog`, `Template`, `Process`,
/// and `Plugin` actions are handled without entering the built-in
/// action switch; `Builtin` actions are dispatched exhaustively.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandAction {
    Dialog(Dialog),
    Builtin(BuiltinSlashAction),
    Template,
    Process,
    Plugin,
}

#[derive(Debug, Clone)]
pub struct Command {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub category: CommandCategory,
    pub domain: CommandDomain,
    pub scope: CommandScope,
    pub dialog: Option<Dialog>,
    pub template: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub source: Option<String>,
    pub source_kind: CommandSource,
    pub keywords: Vec<String>,
    /// Process execution spec for `runtime: process` commands.
    pub process: Option<codegg::command::ProcessCommandSpec>,
    /// Typed executable authority. Dispatch matches on this value;
    /// it must agree with the `dialog`/`template`/`process` fields:
    /// `Dialog(d)` requires `dialog == Some(d)`, `Template` requires
    /// `template.is_some()`, `Process` requires `process.is_some()`.
    pub action: CommandAction,
}

impl Command {
    pub fn new(name: &str, category: CommandCategory, action: CommandAction) -> Self {
        let dialog = match &action {
            CommandAction::Dialog(d) => Some(d.clone()),
            _ => None,
        };
        Self {
            name: name.to_string(),
            aliases: Vec::new(),
            description: String::new(),
            category,
            domain: classify_domain(name, category),
            scope: CommandScope::Global,
            dialog,
            template: None,
            agent: None,
            model: None,
            source: Some("built-in".to_string()),
            source_kind: CommandSource::BuiltIn,
            keywords: Vec::new(),
            process: None,
            action,
        }
    }

    pub fn with_aliases(mut self, aliases: &[&str]) -> Self {
        self.aliases = aliases.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn with_description(mut self, desc: &str) -> Self {
        self.description = desc.to_string();
        self.keywords = search_terms(&self.name, &self.description);
        self
    }

    pub fn with_keywords(mut self, keywords: &[&str]) -> Self {
        self.keywords
            .extend(keywords.iter().map(|keyword| keyword.to_string()));
        self
    }

    pub fn with_template(mut self, template: &str) -> Self {
        self.template = Some(template.to_string());
        self
    }

    pub fn all_names(&self) -> Vec<&str> {
        let mut names = vec![self.name.as_str()];
        names.extend(self.aliases.iter().map(|s| s.as_str()));
        names
    }

    /// The argument the user typed after the command spelling.
    ///
    /// This is the **single extraction point** for a slash command's
    /// argument: the typed line is resolved to a registry entry first, and
    /// the entry takes the argument out of the line here. A handler
    /// receives the argument and nothing else — never the typed line, never
    /// a line that still starts with the command's name.
    ///
    /// The spelling that is removed is the one the **user typed**, resolved
    /// against this entry's canonical name *and* its aliases. An alias is a
    /// spelling of the same command, so `/agent` and `/agents` each have to
    /// lose their own token; stripping only the canonical name would leave
    /// the alias in the argument, which is the same defect one step later.
    ///
    /// A token that names no entry of this command is not an error: the
    /// command palette executes the highlighted row, which is not always the
    /// token the user typed. The token is still where the argument starts.
    pub fn argument_from_typed_line<'a>(&self, typed_line: &'a str) -> &'a str {
        let trimmed = typed_line.trim();
        // The spelling the user typed is resolved against this entry's
        // canonical name **and its aliases**: an alias is a spelling of the
        // same command, so `/agent` and `/agents` each have to lose their
        // own token. Stripping only the canonical name would leave the
        // alias in the argument, which is the same defect one step later.
        for name in self.all_names() {
            if let Some(rest) = strip_named_token(trimmed, name) {
                return rest;
            }
        }
        // No spelling of this entry names the line's first token. The
        // command palette executes the highlighted row, which is not always
        // the token the user typed; the token is still where the argument
        // starts.
        split_first_token(trimmed).1.trim()
    }

    /// Returns true if this is a process-backed command.
    pub fn is_process(&self) -> bool {
        self.process.is_some()
    }

    pub fn source_label(&self) -> String {
        self.source_kind.to_string()
    }
}

/// The first whitespace-delimited token of `text`, and the text after it.
fn split_first_token(text: &str) -> (&str, &str) {
    match text.find(char::is_whitespace) {
        Some(index) => (&text[..index], &text[index..]),
        None => (text, ""),
    }
}

/// The text after `name`, when `name` is the first token of `text`.
fn strip_named_token<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (token, rest) = split_first_token(text);
    if CommandRegistry::normalize_name(token) == CommandRegistry::normalize_name(name) {
        Some(rest.trim())
    } else {
        None
    }
}

fn classify_domain(name: &str, category: CommandCategory) -> CommandDomain {
    let name = name.trim_start_matches('/').to_ascii_lowercase();
    let first = name.split('-').next().unwrap_or(name.as_str());
    if [
        "project",
        "projects",
        "workspace",
        "workspaces",
        "tree",
        "files",
        "editor",
        "open",
    ]
    .contains(&first)
    {
        return CommandDomain::Project;
    }
    if ["agent", "agents"].contains(&first) {
        return CommandDomain::Agent;
    }
    if [
        "connect",
        "connections",
        "connection",
        "models",
        "model",
        "mcps",
        "mcp",
        "tool",
    ]
    .contains(&first)
    {
        return CommandDomain::Provider;
    }
    if ["research", "search"].contains(&first) {
        return CommandDomain::Research;
    }
    if ["memory", "habits", "habit", "skill", "skills"].contains(&first) {
        return CommandDomain::Memory;
    }
    if ["git", "diff", "review", "pr", "issue", "revert"].contains(&first) {
        return CommandDomain::GitReview;
    }
    if ["chat", "collaborators", "collaborator", "observe", "stop"].contains(&first) {
        return CommandDomain::Collaboration;
    }
    if [
        "loop",
        "task",
        "tasks",
        "test",
        "tests",
        "shell",
        "terminal",
        "checkpoint",
        "goal",
        "plan",
        "state",
        "run",
        "runs",
    ]
    .contains(&first)
    {
        return CommandDomain::Execution;
    }
    if name.starts_with("lsp-") || ["doctor", "diagnostics", "status"].contains(&first) {
        return CommandDomain::Diagnostics;
    }
    match category {
        CommandCategory::Session => CommandDomain::Session,
        CommandCategory::Agent => CommandDomain::Agent,
        CommandCategory::System => CommandDomain::System,
    }
}

fn search_terms(name: &str, description: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for value in [name, description] {
        for term in value
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|term| term.len() >= 2)
        {
            let term = term.to_ascii_lowercase();
            if !terms.contains(&term) {
                terms.push(term);
            }
        }
    }
    terms
}

#[derive(Debug, Clone)]
pub struct CommandRegistry {
    pub(crate) commands: Vec<Command>,
}

impl CommandRegistry {
    /// Construct the immutable built-in/global command catalog.
    pub fn new() -> Self {
        Self {
            commands: Self::built_in_commands(),
        }
    }

    /// Construct a command catalog scoped to one explicit workspace root.
    /// Project-local command files are never discovered from process cwd.
    pub fn new_for_workspace_root(root: &Path) -> Self {
        let mut registry = Self::new();
        registry.append_dynamic_commands(root);
        registry
    }

    fn built_in_commands() -> Vec<Command> {
        vec![
            Command::new("/init", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ProjectInit))
                .with_description("Preview and initialize root AGENTS.md for this project"),
            Command::new("/connect", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Connect))
                .with_description("Connect provider"),
            Command::new("/connections", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Connections))
                .with_aliases(&["/connection", "/select-connection"])
                .with_description("Select provider connection and model for current session"),
            Command::new("/exit", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Exit))
                .with_aliases(&["quit", "q"])
                .with_description("Exit the app"),
            Command::new("/status", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Status)).with_description("View status"),
            Command::new("/advisor", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Advisor))
                .with_description("Show bounded advisor configuration and forwarding disclosure"),
            Command::new("/policy", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Policy))
                .with_description("Show effective approval mode and sandbox profile (/policy)"),
            Command::new("/approval", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Approval))
                .with_aliases(&["/approval-mode"])
                .with_description("Select approval mode: interactive, automatic, or yolo (/approval [mode])"),
            Command::new("/sandbox", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Sandbox))
                .with_aliases(&["/sandbox-profile"])
                .with_description("Select sandbox profile: read-only, workspace-write, or full-host (/sandbox [profile])"),
            Command::new("/network", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Network))
                .with_description("Set child network policy: offline or unrestricted (/network [offline|unrestricted confirm])"),
            Command::new("/themes", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Themes))
                .with_aliases(&["/theme"])
                .with_description("Switch theme (/theme, /theme list, /theme use <name>, /theme reload, /theme diagnostics)"),
            Command::new("/help", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Help)).with_description("Help"),
            Command::new("/sessions", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Sessions))
                // `resume` stays a session switcher — "pick a stored session
                // back up" is what it has always meant here. Carrying on after
                // a *stopped turn* is spelled `/start`, because the registry
                // rejects a name/alias collision rather than letting one
                // silently shadow the other.
                .with_aliases(&["resume", "continue"])
                .with_description("Switch session"),
            Command::new("/new", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::New))
                .with_aliases(&["clear"])
                .with_description("New session"),
            Command::new("/stop", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Stop))
                .with_description("Stop the agent's running turn (/stop)"),
            Command::new("/start", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::StartTurn))
                .with_description("Carry on after a stopped turn (/start)"),
            Command::new("/share", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Share))
                .with_description("Share session"),
            Command::new("/unshare", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Unshare))
                .with_description("Unshare session"),
            Command::new("/rename", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Rename))
                .with_description("Rename session"),
            Command::new("/compact", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Compact))
                .with_aliases(&["summarize"])
                .with_description("Compact session"),
            Command::new("/timeline", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Timeline))
                .with_description("Jump to message"),
            Command::new("/fork", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Fork))
                .with_description("Fork from message"),
            Command::new("/undo", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Undo))
                .with_description("Undo previous message"),
            Command::new("/redo", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Redo)).with_description("Redo"),
            Command::new("/export", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Export))
                .with_description("Export session transcript"),
            Command::new("/import", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Import))
                .with_description("Import session"),
            Command::new("/timestamps", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Timestamps))
                .with_aliases(&["toggle-timestamps"])
                .with_description("Toggle timestamps"),
            Command::new("/thinking", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Thinking))
                .with_aliases(&["toggle-thinking"])
                .with_description("Toggle thinking display"),
            Command::new("/reasoning", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Reasoning))
                .with_aliases(&["reasoning-effort", "thinking-budget"])
                .with_description("Cycle extended thinking: default / effort / off"),
            Command::new("/expand-all", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::ExpandAllDisclosures))
                .with_aliases(&["expand-disclosures", "collapse-all"])
                .with_description("Expand every tool call and reasoning block (or collapse every one)"),
            Command::new("/models", CommandCategory::System, CommandAction::Dialog(Dialog::Model))
                .with_aliases(&["/model"])
                .with_description("Switch model (/models, alias /model)"),
            Command::new("/models-refresh", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ModelsRefresh))
                .with_aliases(&["refresh-models"])
                .with_description("Refresh model list"),
            Command::new("/reload", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Reload))
                .with_aliases(&["reload", "/skills-refresh", "/agents-refresh"])
                .with_description("Refresh project runtime assets (/reload skills|agents)"),
            Command::new("/skills", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Skills))
                .with_description("Inspect effective skills and shadowed alternatives (/skills [name])"),
            Command::new("/variants", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Variants))
                .with_description("Switch model variant"),
            Command::new("/agents", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Agents))
                .with_description("Manage agents (/agents, /agents --all, show <name>, diff <name>, validate, rebuild)"),
            Command::new("/agent", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::AgentSelect))
                .with_description("Select active agent (/agent <name>)"),
            Command::new("/mcps", CommandCategory::System, CommandAction::Dialog(Dialog::Mcp))
                .with_description("Manage MCP servers"),
            Command::new("/tree", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Tree)).with_description("Show session tree"),
            Command::new("/files", CommandCategory::System, CommandAction::Dialog(Dialog::Files))
                .with_description("Browse workspace files"),
            Command::new("/editor", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Editor)).with_description("Open editor"),
            Command::new(
                "/open",
                CommandCategory::Session,
                CommandAction::Builtin(BuiltinSlashAction::OpenDocument),
            )
            .with_description("Open a workspace document in the editor view (/open <path>)"),
            Command::new("/keybinds", CommandCategory::System, CommandAction::Dialog(Dialog::Keybind))
                .with_description("Customize keybindings"),
            Command::new("/context", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Context))
                .with_description("View context window usage"),
            Command::new("/cost", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Cost))
                .with_description("View token usage and cost"),
            Command::new("/usage", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Usage))
                .with_description("View rate limits and quota"),
            Command::new("/stats", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::TuiStats))
                .with_description("View session analytics and cost breakdown"),
            Command::new("/queue", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Queue))
                .with_description(
                    "Open this session's waiting-prompt box: j/k move, r refresh, a add, \
                     e edit, [ ] reorder, d delete, s send now",
                ),
            Command::new(
                "/subagent-send",
                CommandCategory::Session,
                CommandAction::Builtin(BuiltinSlashAction::SubagentSend),
            )
            .with_description(
                "Address the next prompt to a running subagent (/subagent-send <name or task \
                 id>), or clear it (/subagent-send off)",
            ),
            Command::new("/tui", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Tui))
                .with_aliases(&["fullscreen"])
                .with_description("Toggle fullscreen mode"),
            Command::new("/tts", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Tts))
                .with_aliases(&["voice"])
                .with_description("Toggle text-to-speech"),
            Command::new("/loop", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Loop))
                .with_description("Schedule periodic task (e.g. /loop 5m \"check status\")"),
            Command::new("/tasks", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Tasks))
                .with_description(
                    "Project tasks: running, waiting, attention, and recent WorkOrders (/task, /schedules for low-level schedules)",
                ),
            Command::new("/task", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Task))
                .with_aliases(&["/task-view"])
                .with_description("Open the project Task view (WorkOrders)"),
            Command::new("/workspace", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Workspace))
                .with_description(
                    "Global Workspace dashboard: every authorized project with running, future, and attention state (hotkey Ctrl+O / W)",
                ),
            Command::new("/schedules", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Schedules))
                .with_description(
                    "Low-level schedule diagnostics (recurring Subagent templates; project tasks live in /tasks)",
                ),
            Command::new("/task-del", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::TaskDel))
                .with_description("Delete background task"),
            Command::new("/memory", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Memory))
                .with_description("Memory dashboard"),
            Command::new("/memory-search", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::MemorySearch))
                .with_description("Search memories (args: query)"),
            Command::new("/memory-list", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::MemoryList))
                .with_description("List memories (args: namespace)"),
            Command::new("/memory-remember", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::MemoryRemember))
                .with_description("Remember something (args: text)"),
            Command::new("/memory-forget", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::MemoryForget))
                .with_description("Forget a memory (args: id)"),
            Command::new("/memory-consolidate", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::MemoryConsolidate))
                .with_description("Consolidate session into memories"),
            Command::new("/habits", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Habits))
                .with_description("Inspect workflow habit candidates (args: ready)"),
            Command::new("/habit-dismiss", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::HabitDismiss))
                .with_description("Dismiss a workflow habit candidate (args: id)"),
            Command::new("/skill-promote", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::SkillPromote))
                .with_description("Draft one skill proposal from a ready habit (args: habit id)"),
            Command::new("/skill-proposals", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::SkillProposals))
                .with_description("List skill proposals"),
            Command::new("/skill-proposal", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::SkillProposal))
                .with_description("Preview, publish, or reject a skill proposal (args: id | publish id [project|global] | reject id)"),
            Command::new("/goal", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Goal))
                .with_description("Manage active long-running goal (/goal set, show, pause, resume, clear, done, checkpoint, from-file, budget [show|raise <axis> <n>])"),
            Command::new("/plan", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Plan))
                .with_description("Show the session's plan, as the daemon published it (/plan)"),
            Command::new("/state", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::State))
                .with_description("Show work/session state view"),
            Command::new("/pr", CommandCategory::Agent, CommandAction::Template)
                .with_description("GitHub pull requests")
                .with_template("Use GitHub MCP (mcp__github) to {args}"),
            Command::new("/issue", CommandCategory::Agent, CommandAction::Template)
                .with_aliases(&["/bugs", "/features"])
                .with_description("GitHub issues")
                .with_template("Use GitHub MCP (mcp__github) to {args}"),
            Command::new("/review", CommandCategory::Session, CommandAction::Dialog(Dialog::Review))
                .with_description("Review changed files"),
            Command::new("/diff", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Diff))
                .with_description("Show diff for a file (/diff <path>)"),
            Command::new("/tests", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Tests))
                .with_description("Show test state (/tests, /tests last, /tests failed)"),
            Command::new("/test", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Test))
                .with_description("Run supervised tests (/test, /test workspace, /test changed, /test package <name>, /test file <path>, /test previous, /test custom <command>)"),
            Command::new("/revert", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Revert))
                .with_description("Revert a file change (/revert <path>)"),
            Command::new("/research", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::Research))
                .with_description("Run research on a question (/research <question> [--mode <mode>] [--depth <depth>])"),
            Command::new("/research-runs", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::ResearchRuns))
                .with_description("List recent research runs"),
            Command::new("/research-open", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::ResearchOpen))
                .with_description("Show artifacts for a research run (/research-open <run_id>)"),
            Command::new("/research-show", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::ResearchShow))
                .with_description("Show research runs and details (/research-show report|handoff|claims <run_id>)"),
            Command::new("/search", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Search))
                .with_description("Search session transcript"),
            Command::new("/doctor", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Doctor))
                .with_description("Run diagnostics (search backend, MCP, providers)"),
            Command::new("/logs", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Logs))
                .with_description("Show recent daemon log lines and past notifications"),
            Command::new("/toast", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Toast))
                .with_description("Show the notification history without daemon log lines"),
            Command::new("/lsp-status", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspStatus))
                .with_description("Show LSP server status and diagnostics"),
            Command::new("/nodes", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Nodes))
                .with_description("Show remote Eggwork node host telemetry"),
            Command::new("/lsp-previews", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspPreviews))
                .with_aliases(&["/preview-list"])
                .with_description("List LSP preview artifacts"),
            Command::new("/lsp-preview", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspPreview))
                .with_aliases(&["/preview-show"])
                .with_description("Show LSP preview detail (args: <id>)"),
            Command::new("/lsp-preview-clear", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspPreviewClear))
                .with_aliases(&["/preview-clear"])
                .with_description("Clear LSP preview(s) (args: <id> or --all)"),
            Command::new("/lsp-preview-refresh", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspPreviewRefresh))
                .with_aliases(&["/preview-refresh"])
                .with_description("Refresh LSP preview staleness (args: <id>)"),
            Command::new("/lsp-preview-apply", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspPreviewApply))
                .with_aliases(&["/preview-apply"])
                .with_description("Apply LSP preview patches to disk with hash revalidation (args: <id>)"),
            Command::new("/review-change", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Review))
                .with_aliases(&["/preview-review"])
                .with_description("Review a pending agent change before applying it (args: <preview-id>)"),
            Command::new("/lsp-servers", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspServers))
                .with_aliases(&["/lsp-detail"])
                .with_description("List active LSP servers with status, root, generation"),
            Command::new("/lsp-capabilities", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspCapabilities))
                .with_description("Show effective LSP capabilities (args: server-key)"),
            Command::new("/lsp-errors", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspErrors))
                .with_description("Show LSP server errors and health (args: server-key)"),
            Command::new("/lsp-root", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspRoot))
                .with_description("Diagnose LSP root for a file path (args: <path>)"),
            Command::new("/lsp-restart", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspRestart))
                .with_description("Restart an LSP server (args: server-key)"),
            Command::new("/lsp-stop", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspStop))
                .with_description("Stop one LSP server in the active session workspace"),
            Command::new("/lsp-cache-status", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspCacheStatus))
                .with_description("Show LSP semantic cache status and stats"),
            Command::new("/lsp-cache-clear", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspCacheClear))
                .with_description("Clear the active session workspace's LSP semantic cache"),
            Command::new("/lsp-doctor", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspDoctor))
                .with_description("Diagnose LSP status for a file path (args: <path>)"),
            Command::new("/lsp-context-diagnostics", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspContextDiagnostics))
                .with_description("Show LSP context diagnostics for a file path"),
            Command::new("/lsp-repair-local", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspRepairLocal))
                .with_description("Repair localized issue (args: <path[:line]>)"),
            Command::new("/lsp-repair-hunk", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspRepairHunk))
                .with_description("Repair code around diff hunks (args: <path> [hunk-id|range])"),
            Command::new("/lsp-review-file", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspReviewFile))
                .with_description("Semantic review of a file (args: <path>)"),
            Command::new("/lsp-review-diff", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspReviewDiff))
                .with_description("Review changed files/hunks in current diff"),
            Command::new("/lsp-security-review", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspSecurityReview))
                .with_description("Enriched security review (args: [path|diff])"),
            Command::new("/lsp-impact", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspImpact))
                .with_description("Impact analysis for a symbol (args: <path:line:col>)"),
            Command::new("/lsp-test-repair", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspTestRepair))
                .with_description("Test failure repair (args: <test-file> [failure-text])"),
            Command::new("/lsp-interface", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspInterface))
                .with_description("API boundary review (args: <path[:symbol]>)"),
            Command::new("/lsp-cross-repair", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspCrossRepair))
                .with_description("Cross-file repair context (args: <primary> [related...])"),
            Command::new("/lsp-call-neighbors", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::LspCallNeighbors))
                .with_description("Call neighborhood (args: <path:line:col> [incoming|outgoing|both])"),
            Command::new("/tool-backends", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ToolBackends))
                .with_aliases(&["/tools", "/backends"])
                .with_description("Show resolved backend for each model-facing tool (Native / MCP / Builtin / Disabled)"),
            Command::new("/security-review", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::SecurityReview))
                .with_description("Security review of changed files (/security-review [--changed] [--base <ref>] [--json] [--prompts-only] [--findings-only] [--no-content] [--no-filename] [--max-findings N] [--max-prompts N] [--enrich] [--panel])"),
            Command::new("/security-review-show", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::SecurityReviewShow))
                .with_description("Reopen the latest security review result panel (no rerun)"),
            Command::new("/security-review-cancel", CommandCategory::Agent, CommandAction::Builtin(BuiltinSlashAction::SecurityReviewCancel))
                .with_description("Cancel an in-flight security review"),
            Command::new("/shell-list", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ShellList))
                .with_description("List recent shell commands"),
            Command::new("/shell-show", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ShellShow))
                .with_description("Show detailed info for a shell command (args: <id|last>)"),
            Command::new("/shell-include", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ShellInclude))
                .with_description("Include shell output in context (args: <id|last> [--tail N|--stdout|--stderr|--summary])"),
            Command::new("/shell-rerun", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ShellRerun))
                .with_description("Re-run a shell command (args: <id|last>)"),
            Command::new("/shell-kill", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ShellKill))
                .with_description("Kill a running shell command (args: <id|last>)"),
            Command::new("/shell-ask", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ShellAsk))
                .with_description("Ask about shell output (args: <id|last> <question>)"),
            Command::new("/shell-expand", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ShellExpand))
                .with_description("Expand raw shell output from projection handle (args: <id|last> stdout|stderr [start..end])"),
            Command::new("/terminal", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Terminal))
                .with_description("Open an interactive terminal box, starting a shell if none is live (Shift+L docks it into the panel; args: [handle])")
                .with_aliases(&["/term"]),
            Command::new("/terminal-clear", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalClear))
                .with_description("Clear a terminal's scrollback and screen; the process keeps running (args: [handle])"),
            Command::new("/terminal-create", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalCreate))
                .with_description("Create an interactive workspace terminal (args: <command> [args...])"),
            Command::new("/terminal-list", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalList))
                .with_description("List interactive terminals in this workspace"),
            Command::new("/terminal-attach", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalAttach))
                .with_description("Attach to an interactive terminal (args: <handle>)"),
            Command::new("/terminal-show", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalShow))
                .with_description("Show an interactive terminal (args: <handle>)"),
            Command::new("/terminal-focus", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalFocus))
                .with_description("Focus an interactive terminal so keystrokes go to the process (args: [handle])"),
            Command::new("/terminal-send", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalSend))
                .with_description("Send text to an interactive terminal (args: <handle> <text>)"),
            Command::new("/terminal-resize", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalResize))
                .with_description("Resize an interactive terminal (args: <handle> <cols> <rows>)"),
            Command::new("/terminal-resume", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalResume))
                .with_description("Resume live terminal output after lag/resync (args: [handle])"),
            Command::new("/terminal-detach", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalDetach))
                .with_description("Detach from an interactive terminal; the process keeps running (args: [handle])"),
            Command::new("/terminal-terminate", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalTerminate))
                .with_description("Terminate an interactive terminal process (args: [handle])"),
            Command::new("/terminal-remove", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TerminalRemove))
                .with_description("Remove an interactive terminal handle, freeing scrollback (args: [handle])"),
            Command::new("/tui-stats", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::TuiStats))
                .with_description("Show TUI runtime diagnostics"),
            Command::new("/plugins", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Plugins))
                .with_aliases(&["/plugin-list", "/plugin-ls"])
                .with_description("List installed and built-in plugins"),
            Command::new("/plugin-info", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::PluginInfo))
                .with_description("Show plugin runtime, capabilities, trust, and diagnostics (args: <plugin-id-or-name>)"),
            Command::new("/plugin-enable", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::PluginEnable))
                .with_description("Enable a plugin (args: <plugin-id-or-name>)"),
            Command::new("/plugin-disable", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::PluginDisable))
                .with_description("Disable a plugin (args: <plugin-id-or-name>)"),
            Command::new("/plugin-doctor", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::PluginDoctor))
                .with_description("Diagnose plugin configuration and runtime health (args: [plugin-id-or-name])"),
            Command::new("/plugin-remove", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::PluginRemove))
                .with_description("Remove a local installed plugin (args: <plugin-id-or-name>)"),
            Command::new("/plugin-install", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::PluginInstall))
                .with_description("Install a plugin from a local path (args: <path>)"),
            Command::new("/collaborators", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Collaborators))
                .with_aliases(&["/presence"])
                .with_description("Show collaborators for the active project (/collaborators, /collaborators refresh)"),
            Command::new("/team", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Team))
                .with_description("Manage project team membership and chat access (/team, /team add <principal-id> <role>, /team revoke <principal-id> <rev>; LocalOwner: /team principals, /team token-create <principal-id> <label>)"),
            Command::new("/control", CommandCategory::Session, CommandAction::Builtin(BuiltinSlashAction::Control))
                .with_description("Inspect and hand off the active-turn controller (/control, /control request [message], /control transfer <principal-id> <revision> [--reason <text>], /control release <revision>, /control takeover <revision> <reason>)"),
            Command::new("/observe", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Observe))
                .with_aliases(&["/watch"])
                .with_description("Follow another session read-only (/observe <session-id>)"),
            Command::new("/stop-observing", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::StopObserving))
                .with_aliases(&["/unwatch"])
                .with_description("Stop following the observed session"),
            Command::new("/panels", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Panels))
                .with_aliases(&["/panel", "/panel-manager"])
                .with_description(
                    "Open the side-panel manager: pick which panel the side column holds and bind its Ctrl+digit hotkey (hotkey Shift+S in Normal mode)",
                ),
            Command::new("/chat", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Chat))
                .with_description("Show project chat for the active project (/chat)"),
            Command::new("/chat-send", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatSend))
                .with_description("Send a chat message to the active project (/chat-send <text>)"),
            Command::new("/chat-reply", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatReply))
                .with_description("Reply to a chat message (/chat-reply <message-id> <text>)"),
            Command::new("/chat-history", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatHistory))
                .with_description("Reload the project chat window (/chat-history)"),
            Command::new("/chat-sync", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatSync))
                .with_description("Incrementally sync project chat from the cached cursor (/chat-sync)"),
            Command::new("/chat-read", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatRead))
                .with_description("Mark project chat as read up to the newest message (/chat-read)"),
            Command::new("/chat-edit", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatEdit))
                .with_description("Edit your chat message (/chat-edit <message-id> <new-text>)"),
            Command::new("/chat-redact", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatRedact))
                .with_description("Redact your chat message (/chat-redact <message-id> [reason])"),
            Command::new("/chat-composing", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatComposing))
                .with_description("Set or clear your typing indicator (/chat-composing on|off)"),
            Command::new("/chat-action-task", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatActionTask))
                .with_description("Submit an agent task linked to a chat message (/chat-action-task <message-id> <agent> <prompt>)"),
            Command::new("/chat-action-review", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatActionReview))
                .with_description("Request a review linked to a chat message (/chat-action-review <message-id> <agent> <prompt>)"),
            Command::new("/chat-action-list", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::ChatActionList))
                .with_description("List structured chat actions for the active channel (/chat-action-list [message-id])"),
            Command::new(
                "/edit-undo",
                CommandCategory::Session,
                CommandAction::Builtin(BuiltinSlashAction::EditUndo),
            )
            .with_description("Undo the latest durable edit checkpoint (/edit-undo [checkpoint-id])"),
            Command::new(
                "/edit-reapply",
                CommandCategory::Session,
                CommandAction::Builtin(BuiltinSlashAction::EditReapply),
            )
            .with_description("Reapply the latest undone edit checkpoint (/edit-reapply [checkpoint-id])"),
            Command::new(
                "/edit-checkpoints",
                CommandCategory::Session,
                CommandAction::Builtin(BuiltinSlashAction::EditCheckpoints),
            )
            .with_aliases(&["/checkpoints", "/history"])
            .with_description("List durable edit checkpoints (/edit-checkpoints, aliases /checkpoints and /history)"),
            Command::new(
                "/tool-contracts",
                CommandCategory::System,
                CommandAction::Builtin(BuiltinSlashAction::ToolContracts),
            )
            .with_description("Show tool contract diagnostics (/tool-contracts)"),
            Command::new(
                "/worktree",
                CommandCategory::System,
                CommandAction::Builtin(BuiltinSlashAction::Worktree),
            )
            .with_description("Open a workspace or worktree in the workspace view (/worktree)"),
        ]
    }

    fn append_dynamic_commands(&mut self, root: &Path) {
        let commands = &mut self.commands;
        let mut seen: HashMap<String, String> = HashMap::new();

        for cmd in commands.iter() {
            for name in cmd.all_names() {
                let normalized = Self::normalize_name(name);
                seen.insert(normalized, cmd.name.clone());
            }
        }

        let mut new_commands: Vec<Command> = Vec::new();

        let config = codegg::config::schema::Config::load_or_default();
        if let Some(config_commands) = config.commands.as_ref() {
            for cmd in codegg::command::resolve_commands_from_config(config_commands) {
                let normalized = Self::normalize_name(&cmd.name);
                if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(normalized) {
                    e.insert(cmd.name.clone());
                    new_commands.push(Self::from_dynamic_command(cmd));
                }
            }
        }

        let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let mut dynamic_commands = std::thread::scope(|s| {
            s.spawn(|| {
                codegg::command::find_command_files_sync(&base)
                    .into_iter()
                    .filter_map(|r| r.ok())
                    .collect::<Vec<_>>()
            })
            .join()
            .unwrap_or_default()
        });
        dynamic_commands.sort_by_key(|cmd| Self::normalize_name(&cmd.name));
        for cmd in dynamic_commands {
            let normalized = Self::normalize_name(&cmd.name);
            if let std::collections::hash_map::Entry::Vacant(entry) = seen.entry(normalized) {
                entry.insert(cmd.name.clone());
                new_commands.push(Self::from_dynamic_command(cmd));
            }
        }

        commands.append(&mut new_commands);
    }

    fn from_dynamic_command(cmd: codegg::command::Command) -> Command {
        let source_kind = if cmd.source == "config" {
            CommandSource::Config
        } else {
            CommandSource::Project
        };
        let scope = if matches!(source_kind, CommandSource::Config) {
            CommandScope::Global
        } else {
            CommandScope::Project
        };
        let name = Self::to_slash_name(&cmd.name);
        let description = cmd.description.unwrap_or_default();
        let is_process = cmd.process.is_some();
        let template = if is_process { None } else { Some(cmd.template) };
        let action = if is_process {
            CommandAction::Process
        } else {
            CommandAction::Template
        };
        Command {
            name: name.clone(),
            aliases: Vec::new(),
            description: description.clone(),
            category: CommandCategory::Agent,
            domain: classify_domain(&name, CommandCategory::Agent),
            scope,
            dialog: None,
            template,
            agent: cmd.agent,
            model: cmd.model,
            source: Some(cmd.source),
            source_kind,
            keywords: search_terms(&name, &description),
            process: cmd.process,
            action,
        }
    }

    fn normalize_name(name: &str) -> String {
        name.trim().trim_start_matches('/').to_lowercase()
    }

    fn to_slash_name(name: &str) -> String {
        if name.starts_with('/') {
            name.to_string()
        } else {
            format!("/{}", name)
        }
    }

    /// Append plugin-contributed commands to the registry.
    ///
    /// This is the integration seam for Phase 5. It converts plugin command
    /// registrations into TUI `Command` entries and appends them, skipping
    /// any that collide with existing command names (static or dynamic).
    pub async fn append_plugin_commands(
        commands: &mut Vec<Command>,
        plugin_registry: &PluginRegistry,
    ) {
        let mut seen: HashMap<String, String> = HashMap::new();

        for cmd in commands.iter() {
            for name in cmd.all_names() {
                let normalized = Self::normalize_name(name);
                seen.insert(normalized, cmd.name.clone());
            }
        }

        let mut registrations = plugin_registry.commands().await;
        registrations.sort_by_key(|reg| Self::normalize_name(&reg.name));
        for reg in registrations {
            let names =
                std::iter::once(reg.name.as_str()).chain(reg.aliases.iter().map(String::as_str));
            if names
                .map(Self::normalize_name)
                .all(|normalized| !seen.contains_key(&normalized))
            {
                for name in
                    std::iter::once(reg.name.as_str()).chain(reg.aliases.iter().map(String::as_str))
                {
                    seen.insert(Self::normalize_name(name), reg.name.clone());
                }
                commands.push(Self::from_plugin_command(reg));
            }
        }
    }

    /// Convert a plugin command registration into a TUI `Command`.
    fn from_plugin_command(reg: PluginCommandRegistration) -> Command {
        let name = Self::to_slash_name(&reg.name);
        let description = reg.description.unwrap_or_default();
        let source_kind = CommandSource::Plugin {
            id: reg.plugin_id.clone(),
        };
        Command {
            name: name.clone(),
            aliases: reg.aliases,
            description: description.clone(),
            category: CommandCategory::Agent,
            domain: classify_domain(&name, CommandCategory::Agent),
            scope: CommandScope::Global,
            dialog: None,
            template: None,
            agent: None,
            model: None,
            source: Some(source_kind.to_string()),
            source_kind,
            keywords: search_terms(&name, &description),
            process: None,
            action: CommandAction::Plugin,
        }
    }

    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    /// Validate the declarative catalog before a discovery surface consumes
    /// it.  A repeated alias belonging to the same command is harmless, but
    /// a name/alias collision across commands is rejected deterministically.
    ///
    /// A command colliding with *itself* is also rejected: `all_names()`
    /// yields the command name plus its aliases, so a repeated alias is
    /// benign, but a duplicate command name is not — `find_by_name_or_alias`
    /// returns the first match, which silently shadows the second command
    /// and leaves its action unreachable.
    pub fn validate(&self) -> Result<(), String> {
        let mut names: HashMap<String, String> = HashMap::new();
        let mut seen_this_command: HashSet<String> = HashSet::new();
        for command in &self.commands {
            if command.name.trim().is_empty() || command.description.trim().is_empty() {
                return Err(format!(
                    "command {:?} has incomplete metadata",
                    command.name
                ));
            }
            seen_this_command.clear();
            for name in command.all_names() {
                let normalized = Self::normalize_name(name);
                // The command's own name may appear once; any further
                // occurrence within the same command is a repeated alias.
                if !seen_this_command.insert(normalized.clone()) {
                    continue;
                }
                match names.get(&normalized) {
                    Some(owner) if owner != &command.name => {
                        return Err(format!(
                            "command name/alias collision: {name:?} belongs to {owner} and {}",
                            command.name
                        ));
                    }
                    Some(owner) => {
                        return Err(format!(
                            "duplicate command name {name:?}: registered twice as {owner}"
                        ));
                    }
                    None => {
                        names.insert(normalized, command.name.clone());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn find_by_name_or_alias(&self, name: &str) -> Option<&Command> {
        let needle = Self::normalize_name(name);
        self.commands.iter().find(|cmd| {
            Self::normalize_name(&cmd.name) == needle
                || cmd
                    .aliases
                    .iter()
                    .any(|alias| Self::normalize_name(alias) == needle)
        })
    }

    pub fn filter(&self, query: &str) -> Vec<(&Command, usize)> {
        let query = query.trim_start_matches('/');
        if query.is_empty() {
            return self.commands.iter().map(|c| (c, 0)).collect();
        }

        let mut scored: Vec<(&Command, usize)> = self
            .commands
            .iter()
            .filter_map(|cmd| {
                let mut best_score = 0usize;
                for name in cmd.all_names() {
                    let name_without_slash = name.trim_start_matches('/');
                    let mut score = fuzzy_score(query, name_without_slash);
                    score = score.max(fuzzy_score(query, &cmd.description));
                    score = score.max(fuzzy_score(query, &cmd.domain.to_string()));
                    score = score.max(
                        cmd.keywords
                            .iter()
                            .map(|keyword| fuzzy_score(query, keyword))
                            .max()
                            .unwrap_or(0),
                    );
                    if score > best_score {
                        best_score = score;
                    }
                }
                if best_score > 0 {
                    Some((cmd, best_score))
                } else {
                    None
                }
            })
            .collect();

        scored.sort_by_key(|b| std::cmp::Reverse(b.1));
        scored.truncate(10);
        scored
    }
}

impl Default for CommandRegistry {
    fn default() -> Self {
        Self::new()
    }
}

pub static COMMAND_REGISTRY: LazyLock<CommandRegistry> = LazyLock::new(CommandRegistry::new);

/// The exhaustive `BuiltinSlashAction` list, for tests that must visit every
/// variant (the dispatcher's reachability proof).
///
/// Re-exported from the test module so a test in another module reuses this
/// one list instead of keeping a second copy of the variants.
#[cfg(test)]
pub(crate) use tests::all_builtin_variants;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_command_count_matches_release_docs() {
        // Registry order, 1-based in `built_in_commands()`: 9th is
        // `/network`; `/panels` sits at 150th. The old anchors named a
        // `/projects` spelling that no longer exists, so positions above
        // are illustrative and only the total is pinned.
        // Keep `architecture/command.md` counts in sync when adding more.
        //
        // These positions were re-derived on 2026-10-21 against the merged
        // tree. The run of ordinals they replaced was never right: it matched
        // no ordering in the registry, on this branch or on `main`, and no
        // guard read it.
        //
        // This number moved 164 -> 165 for **M004's `/queue`**, which was
        // registered without updating this pin or `architecture/command.md`.
        // Both are now in step; the tripwire itself is unchanged.
        //
        // 166 -> 167 for **Eggwork M002's `/nodes`** (the read-only view of
        // the configured remote nodes' host telemetry).
        //
        // 165 -> 166 for **C007's `/subagent-send`**. Two pins guard this
        // number and they live in different files — this one and
        // `architecture/command.md` via `command_docs_count_matches_registry`.
        // Updating only the doc, as the M004 note's wording invites, leaves the
        // build red here with no indication which of the two drifted.
        // 167 -> 168 for **M005's `/network`** (the per-principal network
        // intent policy). `main` added `/nodes` for Eggwork M002 and this
        // branch added `/network`; both moved the same pin, so the merged
        // total is one higher than either side alone.
        //
        // 168 -> 169 for **M004's `/expand-all`** (the expand-all gesture
        // that mirrors the `Ctrl+Alt+O` chord). The same pin also lives in
        // `architecture/command.md` via `command_docs_count_matches_registry`,
        // so both have to move together.
        //
        // 169 -> 167 for M006 of the Workspace/panel corrective: the duplicate
        // /projects (alias /project) and /workspaces rows are gone; /workspace
        // is the survivor. The same pin lives in architecture/command.md via
        // command_docs_count_matches_registry.
        //
        // 167 -> 168 for M002 of the advisor-consultation line: `/advisor` is
        // the daemon-owned bounded advisor status surface. The same pin lives in
        // architecture/command.md via command_docs_count_matches_registry.
        // 168 -> 169 for `/toast`, the notification-history-only view.
        assert_eq!(CommandRegistry::built_in_commands().len(), 169);
    }

    #[test]
    fn built_in_catalog_passes_validation() {
        // Every built-in must resolve without a name/alias collision.
        // A duplicate name used to pass validation and silently shadow the
        // second command's action.
        let commands = CommandRegistry::built_in_commands();
        let registry = CommandRegistry {
            commands: commands.clone(),
        };
        if let Err(err) = registry.validate() {
            panic!("built-in command catalog must validate, got: {err}");
        }
    }

    #[test]
    fn validate_rejects_duplicate_command_names() {
        let registry = CommandRegistry {
            commands: vec![
                Command::new(
                    "/review",
                    CommandCategory::Session,
                    CommandAction::Dialog(Dialog::Review),
                )
                .with_description("Review changed files"),
                Command::new(
                    "/review",
                    CommandCategory::System,
                    CommandAction::Builtin(BuiltinSlashAction::Review),
                )
                .with_description("Review a pending agent change"),
            ],
        };
        let err = registry
            .validate()
            .expect_err("a same-name duplicate must be rejected");
        assert!(
            err.contains("duplicate command name"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn validate_allows_repeated_alias_within_one_command() {
        // Re-declaring the same alias on one command is harmless and must
        // stay allowed.
        let registry = CommandRegistry {
            commands: vec![Command::new(
                "/tui",
                CommandCategory::System,
                CommandAction::Builtin(BuiltinSlashAction::Tui),
            )
            .with_aliases(&["fullscreen", "/tui", "fullscreen"])
            .with_description("Toggle fullscreen mode")],
        };
        assert!(registry.validate().is_ok());
    }

    #[test]
    fn slash_commands_have_unique_names() {
        // `find_by_name_or_alias` returns the first match, so a repeated
        // name makes the later command unreachable.
        let mut seen = std::collections::HashSet::new();
        for command in CommandRegistry::built_in_commands() {
            let normalized = CommandRegistry::normalize_name(&command.name);
            assert!(
                seen.insert(normalized.clone()),
                "duplicate built-in command name: {normalized}"
            );
        }
    }

    #[test]
    fn stats_command_reaches_a_mountable_action() {
        // `/stats` used to be registered as `Dialog(Stats)`, which
        // `open_dialog` has no arm for, so the frame never rendered and
        // the stale `ui_state.dialog` swallowed the next keypress.
        let commands = CommandRegistry::built_in_commands();
        let stats = commands
            .iter()
            .find(|c| CommandRegistry::normalize_name(&c.name) == "stats")
            .expect("/stats must be registered");
        assert!(
            matches!(stats.action, CommandAction::Builtin(_)),
            "/stats must resolve to a built-in action, got {:?}",
            stats.action
        );
    }

    #[test]
    fn agent_change_review_command_is_reachable_by_a_distinct_name() {
        // The LSP preview review previously shared the name `/review`,
        // which the changed-files dialog shadowed.
        let commands = CommandRegistry::built_in_commands();
        let preview_review = commands
            .iter()
            .find(|c| c.action == CommandAction::Builtin(BuiltinSlashAction::Review))
            .expect("preview review must be registered");
        let registry = CommandRegistry {
            commands: commands.clone(),
        };
        let by_name = registry
            .find_by_name_or_alias(&preview_review.name)
            .expect("preview review must resolve");
        assert_eq!(
            by_name.action,
            CommandAction::Builtin(BuiltinSlashAction::Review),
            "preview review resolves to a different action — it is shadowed"
        );
    }

    #[test]
    fn command_docs_count_matches_registry() {
        // Guard against hand-maintained count drift: every hard-coded
        // built-in total in `architecture/command.md` must equal the
        // canonical registry length.
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let doc = manifest.join("../../architecture/command.md");
        let text = std::fs::read_to_string(&doc).expect("architecture/command.md must be readable");
        let mut counts = Vec::new();
        for cap in regex::Regex::new(r"(\d+)\s+(hardcoded|built-in|total)")
            .expect("count regex")
            .captures_iter(&text)
        {
            let n: usize = cap[1].parse().expect("count parses");
            counts.push(n);
        }
        // Fallback scan for the "Built-in count is N" invariant line.
        for cap in regex::Regex::new(r"[Cc]ount is (\d+)")
            .expect("invariant regex")
            .captures_iter(&text)
        {
            counts.push(cap[1].parse().expect("count parses"));
        }
        assert!(
            !counts.is_empty(),
            "command.md must state the built-in total"
        );
        let expected = CommandRegistry::built_in_commands().len();
        for n in counts {
            assert_eq!(
                n, expected,
                "architecture/command.md count {n} drifts from registry {expected}"
            );
        }
    }

    #[test]
    fn command_docs_builtin_slash_action_variant_count_matches_source() {
        // `command_docs_count_matches_registry` above can only see the
        // registry total: its regexes match `(\d+)\s+(hardcoded|built-in|total)`
        // and `[Cc]ount is (\d+)`, and a `BuiltinSlashAction` **variant** count
        // is neither. That blind spot is not hypothetical — the document
        // historical prose carried 149 and later 156–158 counts without a
        // source-backed variant assertion; the current total is 161.
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let doc = manifest.join("../../architecture/command.md");
        let text = std::fs::read_to_string(&doc).expect("architecture/command.md must be readable");
        let expected = all_builtin_variants().len();
        let re = regex::Regex::new(r"`BuiltinSlashAction`[\s\S]{0,120}?\((\d+) variants")
            .expect("variant count regex");
        let mut claims = 0usize;
        for cap in re.captures_iter(&text) {
            claims += 1;
            let claimed: usize = cap[1].parse().expect("count parses");
            assert_eq!(
                claimed, expected,
                "architecture/command.md claims BuiltinSlashAction has {claimed} \
                 variants; the enum has {expected}"
            );
        }
        assert!(
            claims > 0,
            "command.md must state the BuiltinSlashAction variant count"
        );
    }

    pub(crate) fn all_builtin_variants() -> Vec<BuiltinSlashAction> {
        use BuiltinSlashAction as B;
        vec![
            // Eggwork M002: `/nodes`. The variant was added to the enum and
            // to the registry but omitted here, so the "no surplus" arm of
            // `every_builtin_action_is_referenced_by_a_canonical_command`
            // failed with 159 registry variants against 158 listed ones.
            B::Nodes,
            // M004: `/queue`. The variant was added to the enum and to the
            // registry but omitted here, so this test failed to notice it.
            B::Queue,
            // C007: `/subagent-send`. Same reason the comment above records.
            B::SubagentSend,
            B::ProjectInit,
            B::Reload,
            B::Skills,
            B::Exit,
            B::Help,
            B::Tree,
            B::AgentSelect,
            B::Agents,
            B::Stop,
            B::StartTurn,
            B::New,
            B::Compact,
            B::Connect,
            B::Connections,
            B::Status,
            // M002: `/advisor`. Same omission the three comments above record:
            // the variant reached the enum and the registry, so the "no surplus"
            // arm had 160 registry variants against 159 listed ones.
            B::Advisor,
            B::Policy,
            B::Approval,
            B::Sandbox,
            B::Network,
            B::Context,
            B::Cost,
            B::Usage,
            B::Themes,
            B::Tui,
            B::TuiStats,
            B::Tts,
            B::Collaborators,
            B::Team,
            B::Control,
            B::Observe,
            B::StopObserving,
            B::Panels,
            B::Chat,
            B::ChatSend,
            B::ChatReply,
            B::ChatHistory,
            B::ChatSync,
            B::ChatRead,
            B::ChatEdit,
            B::ChatRedact,
            B::ChatComposing,
            B::ChatActionTask,
            B::ChatActionReview,
            B::ChatActionList,
            B::Sessions,
            B::Share,
            B::Unshare,
            B::Rename,
            B::Timeline,
            B::Undo,
            B::Redo,
            B::Export,
            B::Import,
            B::Timestamps,
            B::Thinking,
            B::Reasoning,
            B::ExpandAllDisclosures,
            B::ModelsRefresh,
            B::Variants,
            B::Fork,
            B::Worktree,
            B::Editor,
            B::OpenDocument,
            B::Loop,
            B::Tasks,
            B::Task,
            B::Workspace,
            B::Schedules,
            B::TaskDel,
            B::Memory,
            B::MemorySearch,
            B::MemoryList,
            B::MemoryRemember,
            B::MemoryForget,
            B::MemoryConsolidate,
            B::Habits,
            B::HabitDismiss,
            B::SkillPromote,
            B::SkillProposals,
            B::SkillProposal,
            B::Goal,
            B::Plan,
            B::State,
            B::Search,
            B::Doctor,
            B::Logs,
            B::Toast,
            B::ToolContracts,
            B::LspStatus,
            B::LspPreviews,
            B::LspPreview,
            B::LspPreviewClear,
            B::LspPreviewRefresh,
            B::LspPreviewApply,
            B::Review,
            B::LspServers,
            B::LspCapabilities,
            B::LspErrors,
            B::LspRoot,
            B::LspDoctor,
            B::LspContextDiagnostics,
            B::LspRepairLocal,
            B::LspRepairHunk,
            B::LspReviewFile,
            B::LspReviewDiff,
            B::LspSecurityReview,
            B::LspImpact,
            B::LspTestRepair,
            B::LspInterface,
            B::LspCrossRepair,
            B::LspCallNeighbors,
            B::LspRestart,
            B::LspStop,
            B::LspCacheStatus,
            B::LspCacheClear,
            B::ToolBackends,
            B::Diff,
            B::Tests,
            B::Test,
            B::Revert,
            B::EditUndo,
            B::EditReapply,
            B::EditCheckpoints,
            B::Research,
            B::ResearchRuns,
            B::ResearchOpen,
            B::ResearchShow,
            B::SecurityReview,
            B::SecurityReviewShow,
            B::SecurityReviewCancel,
            B::ShellList,
            B::ShellShow,
            B::ShellInclude,
            B::ShellRerun,
            B::ShellKill,
            B::ShellAsk,
            B::ShellExpand,
            B::Plugins,
            B::TerminalCreate,
            B::TerminalList,
            B::TerminalAttach,
            B::TerminalShow,
            B::TerminalFocus,
            B::TerminalSend,
            B::TerminalResize,
            B::TerminalResume,
            B::TerminalDetach,
            B::TerminalTerminate,
            B::TerminalRemove,
            B::Terminal,
            B::TerminalClear,
            B::PluginInfo,
            B::PluginEnable,
            B::PluginDisable,
            B::PluginDoctor,
            B::PluginRemove,
            B::PluginInstall,
        ]
    }

    #[test]
    fn every_builtin_entry_has_coherent_action() {
        let registry = CommandRegistry::new();
        for cmd in registry.commands() {
            match &cmd.action {
                CommandAction::Dialog(d) => {
                    assert_eq!(
                        cmd.dialog.as_ref(),
                        Some(d),
                        "{} dialog action must agree with dialog field",
                        cmd.name
                    );
                    assert!(
                        cmd.template.is_none(),
                        "{} dialog must not carry template",
                        cmd.name
                    );
                    assert!(
                        cmd.process.is_none(),
                        "{} dialog must not carry process",
                        cmd.name
                    );
                }
                CommandAction::Builtin(_) => {
                    assert!(
                        cmd.dialog.is_none(),
                        "{} builtin must not carry dialog",
                        cmd.name
                    );
                    assert!(
                        cmd.template.is_none(),
                        "{} builtin must not carry template",
                        cmd.name
                    );
                    assert!(
                        cmd.process.is_none(),
                        "{} builtin must not carry process",
                        cmd.name
                    );
                }
                CommandAction::Template => {
                    assert!(
                        cmd.dialog.is_none(),
                        "{} template must not carry dialog",
                        cmd.name
                    );
                    assert!(
                        cmd.template.is_some(),
                        "{} template action needs template",
                        cmd.name
                    );
                    assert!(
                        cmd.process.is_none(),
                        "{} template must not carry process",
                        cmd.name
                    );
                }
                CommandAction::Process => {
                    assert!(
                        cmd.process.is_some(),
                        "{} process action needs spec",
                        cmd.name
                    );
                }
                CommandAction::Plugin => {
                    panic!(
                        "built-in catalog must not contain plugin actions ({})",
                        cmd.name
                    );
                }
            }
        }
    }

    #[test]
    fn every_builtin_action_is_referenced_by_a_canonical_command() {
        let registry = CommandRegistry::new();
        let mut seen = std::collections::HashSet::new();
        for cmd in registry.commands() {
            if let CommandAction::Builtin(b) = &cmd.action {
                seen.insert(*b);
            }
        }
        for variant in all_builtin_variants() {
            assert!(
                seen.contains(&variant),
                "BuiltinSlashAction::{variant:?} has no canonical registry command"
            );
        }
        // No surplus: registry builtins must equal the exhaustive list.
        assert_eq!(
            seen.len(),
            all_builtin_variants().len(),
            "registry builtin count must match exhaustive variant list"
        );
    }

    /// M006: the duplicate project surfaces are gone, and the one survivor
    /// still resolves. The picker itself stays reachable from `Shift+F` and
    /// `Ctrl+\\`; only the duplicate command spellings were removed.
    #[test]
    fn duplicate_project_commands_are_gone() {
        let registry = CommandRegistry::new();
        for removed in ["/projects", "/project", "/workspaces"] {
            assert!(
                registry.find_by_name_or_alias(removed).is_none(),
                "{removed} must not be registered: /workspace is the only project surface"
            );
        }
        let survivor = registry
            .find_by_name_or_alias("/workspace")
            .expect("/workspace must remain registered");
        assert!(
            matches!(
                survivor.action,
                CommandAction::Builtin(BuiltinSlashAction::Workspace)
            ),
            "/workspace must open the workspace view"
        );
    }

    #[test]
    fn aliases_resolve_to_canonical_action() {
        let registry = CommandRegistry::new();
        for cmd in registry.commands() {
            for alias in &cmd.aliases {
                let resolved = registry
                    .find_by_name_or_alias(alias)
                    .unwrap_or_else(|| panic!("alias {alias} must resolve"));
                assert_eq!(
                    resolved.name, cmd.name,
                    "alias {alias} must resolve to canonical {}",
                    cmd.name
                );
                assert_eq!(
                    resolved.action, cmd.action,
                    "alias {alias} must share the canonical action"
                );
            }
        }
        // Spot-check the corrective reconciliation aliases.
        let models = registry
            .find_by_name_or_alias("/model")
            .expect("/model resolves");
        assert_eq!(models.name, "/models");
        assert!(matches!(models.action, CommandAction::Dialog(_)));
        let checkpoints = registry
            .find_by_name_or_alias("/checkpoints")
            .expect("/checkpoints resolves");
        assert_eq!(checkpoints.name, "/edit-checkpoints");
        let history = registry
            .find_by_name_or_alias("/history")
            .expect("/history resolves");
        assert_eq!(history.name, "/edit-checkpoints");
        assert_eq!(checkpoints.action, history.action);
    }

    #[test]
    fn builtin_aliases_win_dynamic_collisions() {
        // Under existing precedence rules built-ins win name collisions;
        // aliases participate in the reservation set.
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("commands")).unwrap();
        std::fs::write(
            root.path().join("commands/model.md"),
            "---\ndescription: Must lose to builtin alias\n---\nNope\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("commands/checkpoints.md"),
            "---\ndescription: Must lose to builtin alias\n---\nNope\n",
        )
        .unwrap();
        let registry = CommandRegistry::new_for_workspace_root(root.path());
        assert_eq!(
            registry
                .find_by_name_or_alias("/model")
                .unwrap()
                .source_kind,
            CommandSource::BuiltIn
        );
        assert_eq!(
            registry
                .find_by_name_or_alias("/checkpoints")
                .unwrap()
                .source_kind,
            CommandSource::BuiltIn
        );
        registry.validate().expect("scoped catalog is valid");
    }

    #[test]
    fn dialog_template_process_actions_bypass_builtin_switch() {
        let registry = CommandRegistry::new();
        // Dialog authorities. `/stats` is deliberately absent: it was
        // registered as `Dialog(Stats)`, but `open_dialog` has no
        // `Stats` arm, so the frame never rendered and the stale
        // `ui_state.dialog` swallowed the next keypress. It now routes to
        // the built-in action — see `stats_command_reaches_a_mountable_action`.
        for name in ["/models", "/mcps", "/keybinds", "/review"] {
            let cmd = registry.find_by_name_or_alias(name).unwrap();
            assert!(
                matches!(cmd.action, CommandAction::Dialog(_)),
                "{name} must be a dialog action"
            );
        }
        // Template authorities.
        for name in ["/pr", "/issue"] {
            let cmd = registry.find_by_name_or_alias(name).unwrap();
            assert!(
                matches!(cmd.action, CommandAction::Template),
                "{name} must be a template action"
            );
        }
        // Dynamic adapters preserve M010 scope.
        let template_cmd = CommandRegistry::from_dynamic_command(codegg::command::Command {
            name: "ship".to_string(),
            description: Some("Ship it".to_string()),
            template: "Release {args}".to_string(),
            agent: None,
            model: None,
            source: "test".to_string(),
            process: None,
        });
        assert!(matches!(template_cmd.action, CommandAction::Template));
        let process_cmd = CommandRegistry::from_dynamic_command(codegg::command::Command {
            name: "quota".to_string(),
            description: Some("quota".to_string()),
            template: String::new(),
            agent: None,
            model: None,
            source: "test".to_string(),
            process: Some(codegg::command::ProcessCommandSpec {
                command: "echo".to_string(),
                ..Default::default()
            }),
        });
        assert!(matches!(process_cmd.action, CommandAction::Process));
    }

    #[test]
    fn previously_unreachable_literals_now_resolve_to_bounded_actions() {
        let registry = CommandRegistry::new();
        let expectations: &[(&str, &str)] = &[
            ("/model", "/models"),
            ("/checkpoints", "/edit-checkpoints"),
            ("/history", "/edit-checkpoints"),
            ("/edit-undo", "/edit-undo"),
            ("/edit-reapply", "/edit-reapply"),
            ("/tool-contracts", "/tool-contracts"),
            ("/worktree", "/worktree"),
            ("/shell-ask", "/shell-ask"),
        ];
        for (literal, canonical) in expectations {
            let cmd = registry
                .find_by_name_or_alias(literal)
                .unwrap_or_else(|| panic!("{literal} must resolve"));
            assert_eq!(&cmd.name, canonical, "{literal} canonical mismatch");
            assert!(
                matches!(
                    cmd.action,
                    CommandAction::Builtin(_) | CommandAction::Dialog(_)
                ),
                "{literal} must carry a bounded executable action"
            );
        }
        // /edit-undo, /edit-reapply, /tool-contracts, /worktree, /shell-ask
        // are built-in actions; /model is a dialog alias; checkpoints share
        // one built-in action.
        let undo = registry.find_by_name_or_alias("/edit-undo").unwrap();
        assert_eq!(
            undo.action,
            CommandAction::Builtin(BuiltinSlashAction::EditUndo)
        );
        let reapply = registry.find_by_name_or_alias("/edit-reapply").unwrap();
        assert_eq!(
            reapply.action,
            CommandAction::Builtin(BuiltinSlashAction::EditReapply)
        );
        let list = registry.find_by_name_or_alias("/edit-checkpoints").unwrap();
        assert_eq!(
            list.action,
            CommandAction::Builtin(BuiltinSlashAction::EditCheckpoints)
        );
        let contracts = registry.find_by_name_or_alias("/tool-contracts").unwrap();
        assert_eq!(
            contracts.action,
            CommandAction::Builtin(BuiltinSlashAction::ToolContracts)
        );
        let worktree = registry.find_by_name_or_alias("/worktree").unwrap();
        assert_eq!(
            worktree.action,
            CommandAction::Builtin(BuiltinSlashAction::Worktree)
        );
        let ask = registry.find_by_name_or_alias("/shell-ask").unwrap();
        assert_eq!(
            ask.action,
            CommandAction::Builtin(BuiltinSlashAction::ShellAsk)
        );
    }

    #[test]
    fn checkpoint_has_evidence_backed_removal_disposition() {
        // No session-checkpoint operation has these semantics. Keep goal
        // checkpoints under `/goal checkpoint` and edit checkpoints under
        // `/edit-checkpoints` rather than redirecting `/checkpoint`.
        let registry = CommandRegistry::new();
        assert!(registry.find_by_name_or_alias("/checkpoint").is_none());
        assert!(registry.find_by_name_or_alias("/checkpoints").is_some());
        assert!(registry
            .find_by_name_or_alias("/edit-checkpoints")
            .is_some());
    }

    #[test]
    fn reconciled_commands_stay_observer_blocked() {
        // Fail-closed allowlist: none of the reconciled mutating/list
        // commands may become observer-allowed.
        for name in [
            "/model",
            "/edit-undo",
            "/edit-reapply",
            "/edit-checkpoints",
            "/checkpoints",
            "/history",
            "/tool-contracts",
            "/worktree",
            "/shell-ask",
        ] {
            assert!(
                !crate::app::state::observe::is_observer_allowed_command(name),
                "{name} must stay observer-blocked"
            );
        }
    }

    #[test]
    fn builtins_have_discovery_metadata() {
        let registry = CommandRegistry::new();
        registry.validate().expect("built-in catalog is valid");
        assert!(registry
            .commands()
            .iter()
            .all(|command| command.source_kind == CommandSource::BuiltIn));
        assert!(registry
            .commands()
            .iter()
            .all(|command| !command.keywords.is_empty()));
    }

    #[test]
    fn filter_matches_aliases_once_through_all_names() {
        let registry = CommandRegistry {
            commands: CommandRegistry::built_in_commands(),
        };

        let results = registry.filter("preview-show");
        assert_eq!(
            results.first().map(|(cmd, _)| cmd.name.as_str()),
            Some("/lsp-preview")
        );
    }

    #[test]
    fn filter_matches_domain_and_description_terms() {
        let registry = CommandRegistry::new();
        assert_eq!(
            registry
                .filter("provider")
                .first()
                .map(|(command, _)| command.name.as_str()),
            Some("/connect")
        );
        assert!(registry
            .filter("collaboration")
            .iter()
            .any(|(command, _)| command.name == "/chat"));
    }

    #[test]
    fn dynamic_command_conversion_normalizes_name() {
        let cmd = codegg::command::Command {
            name: "ship".to_string(),
            description: Some("Ship it".to_string()),
            template: "Release {args}".to_string(),
            agent: Some("build".to_string()),
            model: Some("model-a".to_string()),
            source: "test".to_string(),
            process: None,
        };

        let converted = CommandRegistry::from_dynamic_command(cmd);

        assert_eq!(converted.name, "/ship");
        assert_eq!(converted.description, "Ship it");
        assert_eq!(converted.template.as_deref(), Some("Release {args}"));
        assert_eq!(converted.agent.as_deref(), Some("build"));
        assert_eq!(converted.model.as_deref(), Some("model-a"));
        assert_eq!(converted.source.as_deref(), Some("test"));
        assert_eq!(converted.source_kind, CommandSource::Project);
        assert_eq!(converted.scope, CommandScope::Project);
        assert!(converted.process.is_none());
        assert_eq!(converted.action, CommandAction::Template);
    }

    #[test]
    fn process_command_conversion_carries_spec() {
        use codegg::command::ProcessCommandSpec;
        use codegg::config::schema::{CommandStdinMode, CommandStdoutMode};

        let cmd = codegg::command::Command {
            name: "quota".to_string(),
            description: Some("Show quota".to_string()),
            template: String::new(),
            agent: None,
            model: None,
            source: "test".to_string(),
            process: Some(ProcessCommandSpec {
                command: "python3".to_string(),
                args: vec!["scripts/quota.py".to_string()],
                stdin: CommandStdinMode::None,
                stdout: CommandStdoutMode::Text,
                timeout_ms: 5000,
                cwd: None,
                env: Vec::new(),
                output: Vec::new(),
            }),
        };

        let converted = CommandRegistry::from_dynamic_command(cmd);

        assert_eq!(converted.name, "/quota");
        assert!(converted.template.is_none());
        let proc = converted
            .process
            .as_ref()
            .expect("should have process spec");
        assert_eq!(proc.command, "python3");
        assert_eq!(proc.args, vec!["scripts/quota.py"]);
        assert!(converted.is_process());
        assert_eq!(converted.action, CommandAction::Process);
    }

    #[test]
    fn process_command_not_template() {
        let cmd = codegg::command::Command {
            name: "tool".to_string(),
            description: None,
            template: String::new(),
            agent: None,
            model: None,
            source: "test".to_string(),
            process: Some(codegg::command::ProcessCommandSpec {
                command: "echo".to_string(),
                ..Default::default()
            }),
        };

        let converted = CommandRegistry::from_dynamic_command(cmd);
        assert!(converted.is_process());
        assert!(converted.process.is_some());
        assert!(converted.template.is_none());
        assert_eq!(converted.action, CommandAction::Process);
    }

    #[test]
    fn project_command_catalog_is_scoped_to_explicit_root() {
        let root = tempfile::tempdir().unwrap();
        let project_a = root.path().join("a");
        let project_b = root.path().join("b");
        std::fs::create_dir_all(project_a.join("commands")).unwrap();
        std::fs::create_dir_all(project_b.join("commands")).unwrap();
        std::fs::write(
            project_a.join("commands/a-only.md"),
            "---\ndescription: A only\n---\nA\n",
        )
        .unwrap();
        std::fs::write(
            project_b.join("commands/b-only.md"),
            "---\ndescription: B only\n---\nB\n",
        )
        .unwrap();

        let a = CommandRegistry::new_for_workspace_root(&project_a);
        let b = CommandRegistry::new_for_workspace_root(&project_b);
        assert!(a.find_by_name_or_alias("/a-only").is_some());
        assert!(a.find_by_name_or_alias("/b-only").is_none());
        assert!(b.find_by_name_or_alias("/b-only").is_some());
        assert!(b.find_by_name_or_alias("/a-only").is_none());
    }

    #[test]
    fn project_catalog_order_is_stable_and_builtin_wins_collisions() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("commands")).unwrap();
        std::fs::write(
            root.path().join("commands/zeta.md"),
            "---\ndescription: Zeta command\n---\nZeta\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("commands/alpha.md"),
            "---\ndescription: Alpha command\n---\nAlpha\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("commands/help.md"),
            "---\ndescription: Must lose to builtin\n---\nNope\n",
        )
        .unwrap();

        let registry = CommandRegistry::new_for_workspace_root(root.path());
        let dynamic: Vec<&str> = registry
            .commands()
            .iter()
            .filter(|command| command.source_kind == CommandSource::Project)
            .map(|command| command.name.as_str())
            .collect();
        assert_eq!(dynamic, vec!["/alpha", "/zeta"]);
        assert_eq!(
            registry.find_by_name_or_alias("/help").unwrap().source_kind,
            CommandSource::BuiltIn
        );
        registry.validate().expect("scoped catalog is valid");
    }

    /// The argument is everything after the command spelling, and the
    /// spelling that is removed is the one the user typed.
    #[test]
    fn argument_from_typed_line_removes_the_canonical_name() {
        let registry = CommandRegistry::new_for_workspace_root(std::path::Path::new("/tmp"));
        let command = registry
            .find_by_name_or_alias("/themes")
            .expect("/themes is registered")
            .clone();
        assert_eq!(command.argument_from_typed_line("/themes dark"), "dark");
        assert_eq!(command.argument_from_typed_line("/themes"), "");
    }

    /// An alias is a spelling of the same command, so it has to lose its own
    /// token too. Stripping only the canonical name would leave the alias in
    /// the argument — the same defect one step later.
    #[test]
    fn argument_from_typed_line_removes_the_alias() {
        let registry = CommandRegistry::new_for_workspace_root(std::path::Path::new("/tmp"));
        let command = registry
            .find_by_name_or_alias("/theme")
            .expect("/theme is an alias of /themes")
            .clone();
        assert_eq!(command.name, "/themes");
        assert_eq!(command.argument_from_typed_line("/theme dark"), "dark");
        assert_eq!(command.argument_from_typed_line("/theme"), "");
    }

    /// The argument of a command whose flags are parsed by a helper is the
    /// flags, without the command name in front of them.
    #[test]
    fn argument_from_typed_line_removes_the_name_from_flag_arguments() {
        let registry = CommandRegistry::new_for_workspace_root(std::path::Path::new("/tmp"));
        let command = registry
            .find_by_name_or_alias("/security-review")
            .expect("/security-review is registered")
            .clone();
        assert_eq!(
            command.argument_from_typed_line("/security-review --json --base main"),
            "--json --base main"
        );
    }
}
