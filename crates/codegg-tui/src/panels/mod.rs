//! Pluggable side-panel host.
//!
//! A region is a host when it owns:
//! * [`SidePanelId`] — the closed set of panels a host can show; adding one is
//!   an enum variant plus a [`SidePanel`] impl, with no per-panel render `if`.
//! * [`PanelSlot`] — one dockable edge per [`PanelPlacement`], remembering what
//!   it showed before its current occupant.
//! * [`SidePanelHost`] — each panel's docked edge, the edge keyboard gestures
//!   act on, and focus. The manager box (`Shift+S`) chooses which panel loads.
//!
//! Panel state is keyed by [`SidePanelId`], not by edge, so [`SidePanelHost::dock`]
//! moves a panel without losing cursor, filter or scroll offset, and a panel is
//! never loaded on two edges at once.
//!
//! ## Key ownership
//!
//! A focused panel owns navigation and consumes it. It does not own text: the
//! chat panel is a viewer, so printable keys and `Enter` return
//! [`PanelKey::PassThrough`] to the composer, whose visible `[BUILD]`/`[CHAT]`
//! badge shows the destination. `PassThrough` is only legal for a panel with no
//! draft; a panel with a text buffer must consume every key.

pub mod chat;
pub mod chrome;
pub mod help;
pub mod hosted;
pub mod session;
pub mod terminal;
pub mod workspace_picker;

use std::collections::VecDeque;
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect};

use crate::app::state::ChatState;
use crate::app::TuiMsg;
use crate::components::component::Component;
use crate::components::hint_line::HintLine;
use crate::components::sidebar::SidebarWidget;
use crate::input::{InputAction, InputMode};
use crate::theme::Theme;

/// Paint `widget` into `buf` at `area`, bridging `Component::render`'s
/// `&mut Frame` to the host's `&mut Buffer` via an in-memory backend.
///
/// The host owns the chrome: edge, title and focus dot come from
/// [`chrome::PanelChrome`], and [`Component::render_in_panel`] keeps a widget
/// from painting over them.
pub fn render_hosted(
    widget: &mut dyn crate::components::component::Component,
    buf: &mut Buffer,
    area: Rect,
    theme: &Arc<Theme>,
    label: &str,
    focused: bool,
) {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    if area.width == 0 || area.height == 0 {
        return;
    }
    // Rebuild each frame so diffing cannot keep cells a shrunken widget stopped painting.
    let Some(mut terminal) = Terminal::new(TestBackend::new(area.width, area.height)).ok() else {
        return;
    };
    // Fill the backdrop first: modal widgets paint text only and need non-transparent scratch cells.
    for cell in terminal.current_buffer_mut().content.iter_mut() {
        cell.set_bg(theme.background);
    }
    let _ = terminal.draw(|frame| {
        chrome::PanelChrome::new(label, focused, theme).draw(frame.area(), frame.buffer_mut());
        // The widget gets the whole column; render_in_panel positions the body inside the host edge.
        widget.render_in_panel(frame, frame.area(), theme);
    });

    // Copy the origin-based scratch into buf at area, never intersecting with buf.area.
    let scratch = terminal.backend().buffer();
    for y in 0..area.height {
        for x in 0..area.width {
            let (Some(src_cell), Some(dst_cell)) = (
                scratch.cell((x, y)),
                buf.cell_mut((area.x.saturating_add(x), area.y.saturating_add(y))),
            ) else {
                continue;
            };
            dst_cell.set_symbol(src_cell.symbol());
            dst_cell.set_style(src_cell.style());
        }
    }
}

/// Composer badge for the main agent buffer when no panel owns the keyboard.
/// The badge names every surface the composer can target.
pub const MAIN_BUFFER_TITLE: &str = "LLM";

/// A direction the user can move in.
///
/// The four directions are one gesture family with two meanings, resolved in
/// [`crate::commands::panels::move_directionally`]: move an open box into the
/// panel, or select a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelDirection {
    Left,
    Right,
    Up,
    Down,
}

impl PanelDirection {
    /// The vim letter that spells this gesture, e.g. `H` for left, used in
    /// messages so refusal wording matches key hints.
    pub fn gesture(self) -> &'static str {
        match self {
            Self::Left => "H",
            Self::Right => "L",
            Self::Up => "K",
            Self::Down => "J",
        }
    }

    /// How this direction is spelled in a key hint (`Shift+→/Shift+L`),
    /// deriving the letter from [`gesture`](Self::gesture).
    pub fn gesture_key(self) -> String {
        let arrow = match self {
            Self::Left => "←",
            Self::Right => "→",
            Self::Up => "↑",
            Self::Down => "↓",
        };
        format!("Shift+{arrow}/Shift+{}", self.gesture())
    }

    /// Prose for explanations ("no panel on the left yet").
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "above",
            Self::Down => "below",
        }
    }
}

/// Registry tier of a panel. See [`SidePanelId::class`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelClass {
    /// A surface the user lives in. Listed by the manager by default.
    Full,
    /// A view of a [`PanelClass::Full`] panel. Listed on request.
    Detail,
}

/// Which edge of the frame the panel host is painted into.
///
/// The three edges the frame can host: a left column, a right column (the
/// default), and a full-width row beneath the main input box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelPlacement {
    /// Default: a column beside the main buffer on the right.
    #[default]
    Right,
    /// Left column; `Shift+H` enters and `Shift+L` returns.
    Left,
    /// Full-width row under the input; `Shift+J` enters and `Shift+K` returns.
    Bottom,
}

impl PanelPlacement {
    /// Every placement, in the order the manager cycles them.
    pub const ALL: &'static [PanelPlacement] = &[Self::Right, Self::Left, Self::Bottom];

    /// Prose for the manager's layout strip.
    pub fn label(self) -> &'static str {
        match self {
            Self::Right => "Right",
            Self::Left => "Left",
            Self::Bottom => "Bottom",
        }
    }

    /// Persisted spelling; user data, written down rather than derived from a label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
            Self::Bottom => "bottom",
        }
    }

    /// Read a persisted placement, tolerating the word users reach for;
    /// unknown values return `None` so callers fall back to the default.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "right" => Some(Self::Right),
            "left" => Some(Self::Left),
            "bottom" | "down" => Some(Self::Bottom),
            _ => None,
        }
    }

    /// Position in [`Self::ALL`], which is also the slot-table index.
    pub fn index(self) -> usize {
        match self {
            Self::Right => 0,
            Self::Left => 1,
            Self::Bottom => 2,
        }
    }

    /// The placement a slot index names, or `None` when out of range.
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// The next placement in [`Self::ALL`], wrapping.
    pub fn next(self) -> Self {
        let index = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    /// The edge a directional gesture names, or `None`.
    ///
    /// Gestures are literal (`Shift+H` is the left column), so every surface
    /// agrees; `Up` names no edge because there is no top.
    pub fn named_by(direction: PanelDirection) -> Option<Self> {
        match direction {
            PanelDirection::Left => Some(Self::Left),
            PanelDirection::Right => Some(Self::Right),
            PanelDirection::Down => Some(Self::Bottom),
            PanelDirection::Up => None,
        }
    }

    /// The gesture that moves the keyboard **into** the panel.
    pub fn toward(self) -> PanelDirection {
        match self {
            Self::Right => PanelDirection::Right,
            Self::Left => PanelDirection::Left,
            Self::Bottom => PanelDirection::Down,
        }
    }

    /// The gesture that moves the keyboard back to the main buffer, exactly
    /// inverting [`toward`](Self::toward).
    pub fn away(self) -> PanelDirection {
        match self {
            Self::Right => PanelDirection::Left,
            Self::Left => PanelDirection::Right,
            Self::Bottom => PanelDirection::Up,
        }
    }

    /// How far `direction` walks the loaded panel types, or `None` along the
    /// placement axis; in a right column ↑/↓ walk panels, and a bottom row swaps.
    pub fn cycle_step(self, direction: PanelDirection) -> Option<i8> {
        match (self, direction) {
            (Self::Right | Self::Left, PanelDirection::Up) => Some(-1),
            (Self::Right | Self::Left, PanelDirection::Down) => Some(1),
            (Self::Bottom, PanelDirection::Left) => Some(-1),
            (Self::Bottom, PanelDirection::Right) => Some(1),
            // Along the axis: move_directionally has already answered this.
            _ => None,
        }
    }

    /// Whether the panel is a column beside the buffer rather than a row beneath it.
    pub fn is_column(self) -> bool {
        !matches!(self, Self::Bottom)
    }
}

/// Resolve a `Shift`-qualified directional gesture: arrows or vim H/J/K/L.
///
/// Shared by every surface. Returns `None` for everything else, including bare
/// arrows and lowercase letters, which are within-surface vim verbs.
pub fn direction_of(key: KeyEvent) -> Option<PanelDirection> {
    // A chord is a different gesture; Ctrl+L selects a model.
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return None;
    }
    // Arrows need the qualifier; letters carry it in the character itself.
    let shifted = key.modifiers.contains(KeyModifiers::SHIFT);
    match key.code {
        KeyCode::Left if shifted => Some(PanelDirection::Left),
        KeyCode::Right if shifted => Some(PanelDirection::Right),
        KeyCode::Up if shifted => Some(PanelDirection::Up),
        KeyCode::Down if shifted => Some(PanelDirection::Down),
        // Uppercase only: Char('l') is a within-surface vim verb, never a directional gesture.
        KeyCode::Char('H') => Some(PanelDirection::Left),
        KeyCode::Char('J') => Some(PanelDirection::Down),
        KeyCode::Char('K') => Some(PanelDirection::Up),
        KeyCode::Char('L') => Some(PanelDirection::Right),
        _ => None,
    }
}

/// Two disjoint mutable borrows into a slot table, sorted by placement.
///
/// Fields are named because the helper sorts by index, so positional order
/// would silently address the wrong slot when moving to an earlier edge.
struct SlotPair<'a> {
    /// The slot at the lower table index.
    low: &'a mut PanelSlot,
    /// The slot at the higher table index.
    high: &'a mut PanelSlot,
}

fn two_slots_mut(slots: &mut [PanelSlot], a: PanelPlacement, b: PanelPlacement) -> SlotPair<'_> {
    debug_assert_ne!(a, b, "a slot cannot be borrowed twice");
    let (first, second) = if a.index() <= b.index() {
        (a, b)
    } else {
        (b, a)
    };
    let (low, high) = slots.split_at_mut(second.index());
    SlotPair {
        low: &mut low[first.index()],
        high: &mut high[0],
    }
}

/// One swappable side panel. Adding one requires an enum variant, an
/// [`SidePanelId::ALL`] entry, and this impl.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidePanelId {
    /// Session projection; delegates to [`SidebarWidget`].
    Session,
    /// Project chat: browse, compose, edit, reply, redact, mark-read and switch channels.
    Chat,
    /// Interactive terminal with the same Viewing/Focused split as the box.
    Terminal,
    /// Project catalog for switching projects without leaving the session.
    Workspace,
    /// Keybinding reference hosting the same [`HelpDialog`] as the box.
    Help,
    /// `/tree` — workspace file tree.
    Tree,
    /// `/sessions` — session switcher.
    Sessions,
    /// `/tasks` — running, waiting and attention-capped project tasks.
    Tasks,
    /// `/plan` — the task plan.
    Plan,
    /// `/goal` — the active long-running goal.
    Goal,
    /// `/collaborators` — project presence.
    Collaborators,
    /// `/memory search` — memory results.
    Memory,
    /// `/research runs` — recent research runs.
    Research,
    /// `/logs` — bounded daemon log tail plus notification history.
    Logs,
    /// `/context` — context window usage.
    Context,
    /// `/cost` — token usage and cost.
    Cost,
    /// `/usage` — rate limits and quota.
    Usage,
    /// `/stats` — session analytics and cost breakdown.
    Stats,
    /// `/doctor` — diagnostics report.
    Doctor,
    /// `/shell list` — recent shell commands.
    ShellShow,
    /// `/security-review` — enriched security review findings.
    Security,
    /// `/models` — model switcher.
    Models,
    /// `/agents` — agent switcher.
    Agents,
    /// `/mcps` — MCP server management.
    Mcp,
    /// `/keybinds` — keybinding customisation.
    Keybinds,
    /// `/themes` — theme picker.
    Themes,
    /// `/plugin` — installed and built-in plugins.
    Plugins,
    /// `/team` — project team membership.
    Team,
    /// `/control` — active-turn controller.
    Control,
    /// `/task` — the project Task view (WorkOrders).
    TaskView,
    /// `/review-change patch` — diff for a file.
    Diff,
    /// `/review-change files` — review changed files.
    Review,
    /// `/files` — workspace file manager.
    Files,
    /// `/repos` — repositories and sessions panel.
    Repos,
    /// `/git` — working-tree changes and history panel.
    Git,
    /// `/debug` — daemon-owned debug sessions and inspection.
    Debug,
}

impl SidePanelId {
    /// Every registered panel, in manager order; load-bearing for
    /// [`index`](Self::index) and the manager dialog.
    ///
    /// Bespoke panels lead, then hosted box panels. A panel appears only if
    /// selecting it does something.
    pub const ALL: &'static [SidePanelId] = &[
        SidePanelId::Session,
        SidePanelId::Chat,
        SidePanelId::Terminal,
        SidePanelId::Workspace,
        SidePanelId::Help,
        SidePanelId::Tree,
        SidePanelId::Sessions,
        SidePanelId::Tasks,
        SidePanelId::Plan,
        SidePanelId::Goal,
        SidePanelId::Collaborators,
        SidePanelId::Memory,
        SidePanelId::Research,
        SidePanelId::Logs,
        SidePanelId::Context,
        SidePanelId::Cost,
        SidePanelId::Usage,
        SidePanelId::Stats,
        SidePanelId::Doctor,
        SidePanelId::ShellShow,
        SidePanelId::Security,
        SidePanelId::Models,
        SidePanelId::Agents,
        SidePanelId::Mcp,
        SidePanelId::Keybinds,
        SidePanelId::Themes,
        SidePanelId::Plugins,
        SidePanelId::Team,
        SidePanelId::Control,
        SidePanelId::TaskView,
        SidePanelId::Diff,
        SidePanelId::Review,
        SidePanelId::Files,
        SidePanelId::Repos,
        SidePanelId::Git,
        SidePanelId::Debug,
    ];

    /// Short label shown in the title bar and the manager.
    pub fn label(self) -> &'static str {
        match self {
            SidePanelId::Session => "Session",
            SidePanelId::Chat => "Chat",
            SidePanelId::Terminal => "Terminal",
            SidePanelId::Workspace => "Projects",
            SidePanelId::Help => "Help",
            SidePanelId::Tree => "Tree",
            SidePanelId::Files => "Files",
            SidePanelId::Sessions => "Sessions",
            SidePanelId::Tasks => "Tasks",
            SidePanelId::Plan => "Plan",
            SidePanelId::Goal => "Goal",
            SidePanelId::Collaborators => "Present",
            SidePanelId::Memory => "Memory",
            SidePanelId::Research => "Research",
            SidePanelId::Logs => "Logs",
            SidePanelId::Context => "Context",
            SidePanelId::Cost => "Cost",
            SidePanelId::Usage => "Usage",
            SidePanelId::Stats => "Stats",
            SidePanelId::Doctor => "Doctor",
            SidePanelId::ShellShow => "Shells",
            SidePanelId::Security => "Security",
            SidePanelId::Models => "Models",
            SidePanelId::Agents => "Agents",
            SidePanelId::Mcp => "MCP",
            SidePanelId::Keybinds => "Keys",
            SidePanelId::Themes => "Themes",
            SidePanelId::Plugins => "Plugins",
            SidePanelId::Team => "Team",
            SidePanelId::Control => "Control",
            SidePanelId::TaskView => "Task View",
            SidePanelId::Diff => "Diff",
            SidePanelId::Review => "Review",
            SidePanelId::Repos => "Repos",
            SidePanelId::Git => "Git",
            SidePanelId::Debug => "Debug",
        }
    }

    /// The composer's destination badge for this panel, e.g. `[CHAT]`;
    /// distinct from the prose [`label`](Self::label).
    pub fn title(self) -> &'static str {
        match self {
            SidePanelId::Session => "SESSIONS",
            SidePanelId::Chat => "CHAT",
            SidePanelId::Terminal => "TERMINAL",
            SidePanelId::Workspace => "PROJECTS",
            SidePanelId::Help => "HELP",
            SidePanelId::Tree => "TREE",
            SidePanelId::Files => "FILES",
            SidePanelId::Sessions => "SWITCHER",
            SidePanelId::Tasks => "TASKS",
            SidePanelId::Plan => "PLAN",
            SidePanelId::Goal => "GOAL",
            SidePanelId::Collaborators => "PRESENT",
            SidePanelId::Memory => "MEMORY",
            SidePanelId::Research => "RESEARCH",
            SidePanelId::Logs => "LOGS",
            SidePanelId::Context => "CONTEXT",
            SidePanelId::Cost => "COST",
            SidePanelId::Usage => "USAGE",
            SidePanelId::Stats => "STATS",
            SidePanelId::Doctor => "DOCTOR",
            SidePanelId::ShellShow => "SHELLS",
            SidePanelId::Security => "SECURITY",
            SidePanelId::Models => "MODELS",
            SidePanelId::Agents => "AGENTS",
            SidePanelId::Mcp => "MCP",
            SidePanelId::Keybinds => "KEYS",
            SidePanelId::Themes => "THEMES",
            SidePanelId::Plugins => "PLUGINS",
            SidePanelId::Team => "TEAM",
            SidePanelId::Control => "CONTROL",
            SidePanelId::TaskView => "ORDERS",
            SidePanelId::Diff => "DIFF",
            SidePanelId::Review => "REVIEW",
            SidePanelId::Repos => "REPOS",
            SidePanelId::Git => "GIT",
            SidePanelId::Debug => "DEBUG",
        }
    }

    /// Stable config spelling for persisted `Ctrl+digit` bindings; user data,
    /// not derived from [`label`](Self::label).
    ///
    /// `Session` keeps `sessions`; the `/sessions` panel uses `session_switcher`.
    pub fn config_key(self) -> &'static str {
        match self {
            SidePanelId::Session => "sessions",
            SidePanelId::Chat => "chat",
            SidePanelId::Terminal => "terminal",
            SidePanelId::Workspace => "workspace",
            SidePanelId::Help => "help",
            SidePanelId::Tree => "tree",
            SidePanelId::Files => "files",
            SidePanelId::Sessions => "session_switcher",
            SidePanelId::Tasks => "tasks",
            SidePanelId::Plan => "plan",
            SidePanelId::Goal => "goal",
            SidePanelId::Collaborators => "collaborators",
            SidePanelId::Memory => "memory",
            SidePanelId::Research => "research",
            SidePanelId::Logs => "logs",
            SidePanelId::Context => "context",
            SidePanelId::Cost => "cost",
            SidePanelId::Usage => "usage",
            SidePanelId::Stats => "stats",
            SidePanelId::Doctor => "doctor",
            SidePanelId::ShellShow => "shells",
            SidePanelId::Security => "security",
            SidePanelId::Models => "models",
            SidePanelId::Agents => "agents",
            SidePanelId::Mcp => "mcp",
            SidePanelId::Keybinds => "keybinds",
            SidePanelId::Themes => "themes",
            SidePanelId::Plugins => "plugins",
            SidePanelId::Team => "team",
            SidePanelId::Control => "control",
            SidePanelId::TaskView => "task_view",
            SidePanelId::Diff => "diff",
            SidePanelId::Review => "review",
            SidePanelId::Repos => "repos",
            SidePanelId::Git => "git",
            SidePanelId::Debug => "debug",
        }
    }

    /// Inverse of [`Self::config_key`]; an unknown name resolves to `None`.
    pub fn from_config_key(key: &str) -> Option<Self> {
        let needle = key.trim().to_ascii_lowercase();
        // `sessions` names the session projection and `session_switcher` the /sessions panel;
        // accept `session` for hand-edited configs.
        if needle == "session" || needle == "sessions" {
            return Some(Self::Session);
        }
        Self::ALL
            .iter()
            .copied()
            .find(|panel| panel.config_key() == needle)
    }

    /// A surface the user lives in, or a view of one. Presentation only.
    pub fn class(self) -> PanelClass {
        match self {
            Self::Session
            | Self::Chat
            | Self::Terminal
            | Self::Files
            | Self::Sessions
            | Self::Help
            | Self::Agents
            | Self::Tasks
            | Self::Logs
            | Self::Context
            | Self::Review
            | Self::Models
            | Self::Mcp
            | Self::Plugins
            | Self::Keybinds
            | Self::Themes
            | Self::Team
            | Self::Control
            | Self::Workspace
            | Self::Repos
            | Self::Git
            | Self::Debug => PanelClass::Full,
            _ => PanelClass::Detail,
        }
    }

    /// The full panel a folded view belongs to, rendered beside its row.
    pub fn parent(self) -> Option<Self> {
        match self {
            Self::Goal | Self::Plan | Self::Memory => Some(Self::Session),
            Self::Tree => Some(Self::Files),
            Self::Cost | Self::Usage | Self::Stats => Some(Self::Context),
            Self::Doctor => Some(Self::Logs),
            Self::ShellShow => Some(Self::Terminal),
            Self::Diff | Self::Security => Some(Self::Review),
            Self::TaskView | Self::Research => Some(Self::Tasks),
            Self::Collaborators => Some(Self::Team),
            _ => None,
        }
    }

    /// Whether this panel owns its own live projection or controller and has a
    /// `SidePanel` impl rather than being hosted.
    ///
    /// One predicate for both the hosted list and tests; adding a bespoke panel
    /// only requires adding it here.
    pub fn is_bespoke(self) -> bool {
        matches!(
            self,
            Self::Session | Self::Chat | Self::Terminal | Self::Help
        )
    }

    /// Position in [`SidePanelId::ALL`], derived by search so the manager
    /// cursor and ↑/↓ walk cannot disagree with the list.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|id| *id == self).unwrap_or(0)
    }

    /// Inverse of [`SidePanelId::index`], wrapping.
    pub fn from_index(index: usize) -> SidePanelId {
        let len = SidePanelId::ALL.len();
        if len == 0 {
            return SidePanelId::Session;
        }
        SidePanelId::ALL[index % len]
    }

    /// Short blurb shown under the manager entry.
    pub fn hint(self) -> &'static str {
        match self {
            SidePanelId::Session => "goal · todos · files",
            SidePanelId::Chat => "messages · channels",
            SidePanelId::Terminal => "shell · commands",
            SidePanelId::Workspace => "projects · switch",
            SidePanelId::Help => "keys · filters",
            SidePanelId::Tree => "session history",
            SidePanelId::Files => "browse · open in editor",
            SidePanelId::Sessions => "switch · resume",
            SidePanelId::Tasks => "running · waiting",
            SidePanelId::Plan => "steps · blockers",
            SidePanelId::Goal => "active goal · budget",
            SidePanelId::Collaborators => "present · online",
            SidePanelId::Memory => "recall · search",
            SidePanelId::Research => "runs · artifacts",
            SidePanelId::Logs => "daemon · notices",
            SidePanelId::Context => "window · usage",
            SidePanelId::Cost => "tokens · spend",
            SidePanelId::Usage => "rate limits · quota",
            SidePanelId::Stats => "analytics · cost",
            SidePanelId::Doctor => "diagnostics · health",
            SidePanelId::ShellShow => "recent commands",
            SidePanelId::Security => "findings · severity",
            SidePanelId::Models => "switch · provider",
            SidePanelId::Agents => "switch · roles",
            SidePanelId::Mcp => "servers · tools",
            SidePanelId::Keybinds => "map · customise",
            SidePanelId::Themes => "colours · reload",
            SidePanelId::Plugins => "installed · trust",
            SidePanelId::Team => "members · roles",
            SidePanelId::Control => "turn · handoff",
            SidePanelId::TaskView => "orders · triggers",
            SidePanelId::Diff => "hunks · files",
            SidePanelId::Review => "changed files",
            SidePanelId::Repos => "pinned · sessions",
            SidePanelId::Git => "changes · commit",
            SidePanelId::Debug => "sessions · breakpoints",
        }
    }
}

/// What selecting a panel from the manager actually did.
///
/// Each arm of `open_panel_box` returns one of these so a panel that cannot be
/// filled says so rather than leaving callers to infer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelFill {
    /// A resolved box is mounted and belongs to the requested panel.
    Filled,
    /// A load started and nothing is mounted yet; the box arrives through its completion path.
    Loading,
    /// A box is mounted but its data has not arrived. Leave it live.
    StillLoading,
    /// A box mounted for `other`; it keeps the keyboard and names its own panel.
    OpenedAs(SidePanelId),
    /// The panel cannot act without something the manager cannot supply; the
    /// reason is a why, never a command to run.
    Cannot(&'static str),
    /// The panel owns its own live projection, so there was nothing to fill;
    /// unreachable from the manager and distinct from [`Cannot`].
    Bespoke,
}

/// Result of routing one key to the active panel.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelKey {
    /// The panel consumed the key and wants this intent applied by `App::process_msg`.
    Intent(TuiMsg),
    /// The panel consumed the key; it changed presentation only.
    Consumed,
    /// The key belongs to the composer; legal only for a panel with no draft.
    /// See "Key ownership" in the module docs.
    PassThrough,
}

/// Read-only frontend state plus the writable handles a panel legitimately
/// needs (sidebar and chat draft state).
///
/// Deliberately narrow: no `CoreClient` or path/locator that grants ambient
/// project authority.
pub struct PanelCtx<'a> {
    pub theme: Arc<Theme>,
    /// Display-only clock for composing-lease expiry. No I/O.
    pub now_ms: i64,
    /// Session projection; the Session panel delegates its focus model here.
    pub session: &'a mut SidebarWidget,
    /// Shared chat projection — the same one `/chat` reads.
    pub chat: &'a mut ChatState,
    /// Interactive terminal controller shared with `/terminal`. Presentation
    /// state only: no client or locator, so no authority.
    pub terminal: &'a mut crate::interactive_terminal::InteractiveTerminalController,
    /// Global vim setting, so a panel that lists mode-gated keys (Help)
    /// describes the mode actually in force.
    pub vim_mode: bool,
    /// The active keymap resolver, so the Help panel reflects the user's
    /// configured bindings rather than only the shipped static table.
    pub keymap: Option<&'a crate::editor_keymap::EditorKeymap>,
    /// Project the chat panel is bound to, resolved by the command layer; a
    /// panel never picks one itself.
    pub chat_project: Option<&'a str>,
    /// Region the host was given this frame, for viewport-sized paging.
    pub area: Rect,
    /// Whether the host currently holds keyboard focus.
    pub focused: bool,
    /// The composer's real input mode, so panel key resolution can tell a
    /// typed `Shift+H` from a directional gesture.
    pub input_mode: crate::input::InputMode,
    /// Whether the terminal caret blink is visible this frame, granted from the
    /// shared frame clock and pinnable in tests. Presentation only.
    pub caret_blink_on: bool,
}

/// Read-only context for [`SidePanel::composer_hints`], narrower than
/// [`PanelCtx`] so reading a hint needs no mutable borrows.
#[derive(Debug, Clone, Copy)]
pub struct PanelHints<'a> {
    /// Whether the panel currently owns the keyboard; real focus state, not hardcoded.
    pub focused: bool,
    /// Which edge this panel is docked to, so hints can name the enter gesture.
    pub placement: PanelPlacement,
    /// Daemon project id the chat panel is bound to, if any.
    pub chat_project: Option<&'a str>,
    /// The app's current mode, so a panel whose Insert differs can say so.
    pub input_mode: InputMode,
}

impl<'a> PanelHints<'a> {
    /// The gesture that hands the keyboard to a panel on this edge.
    pub fn enter_gesture(&self) -> String {
        self.placement.toward().gesture_key()
    }

    /// The gesture that takes the keyboard back to the main buffer.
    pub fn exit_gesture(&self) -> String {
        self.placement.away().gesture_key()
    }
}

/// One swappable side panel. See [`SidePanelId`] for the extension procedure.
pub trait SidePanel {
    fn id(&self) -> SidePanelId;

    /// Render into `area`, which the host has already cleared of the
    /// previous panel's pixels.
    fn render(&mut self, ctx: &mut PanelCtx<'_>, buf: &mut Buffer, area: Rect);

    /// Route one key. Called only while the host holds focus, and must
    /// consume every key — see the module docs for why.
    fn handle_key(
        &mut self,
        key: KeyEvent,
        action: Option<InputAction>,
        ctx: &mut PanelCtx<'_>,
    ) -> PanelKey;

    /// Whether this panel claims the host's directional gesture before the host
    /// moves focus.
    ///
    /// Viewers let the host move, but a live surface such as the Terminal in
    /// INS mode must keep uppercase H/J/K/L as typed characters.
    fn claims_panel_directions(&self, _ctx: &PanelCtx<'_>) -> bool {
        true
    }

    /// Whether the panel claims `Shift+Q` before the host drops focus, for
    /// example to leave an input mode; the host drops focus only if declined.
    fn owns_exit_key(&self, _key: KeyEvent, _ctx: &PanelCtx<'_>) -> bool {
        false
    }

    /// Whether this panel wants the keyboard in Insert mode so typing reaches a
    /// live process rather than the composer. Asked only of the focused panel.
    fn claims_insert_keys(&self, _ctx: &PanelCtx<'_>) -> bool {
        false
    }

    /// Whether the panel inserts a bare space as text right now; otherwise space
    /// toggles the contextual menu.
    fn claims_space_text(&self, _ctx: &PanelCtx<'_>) -> bool {
        false
    }

    /// Keys applying to this panel, rendered on the shared hint line above the
    /// composer. `None` means no hints.
    fn composer_hints(&self, _hints: &PanelHints<'_>) -> Option<String> {
        None
    }

    /// Called when this panel becomes active. Default: nothing.
    fn on_activate(&mut self, _ctx: &mut PanelCtx<'_>) {}

    /// Called when this panel stops being active. Default: nothing.
    fn on_deactivate(&mut self, _ctx: &mut PanelCtx<'_>) {}
}

/// Where the main composer delivers its text on Enter.
///
/// Derived from the active panel and focus state, not stored, so the badge
/// cannot drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputTarget {
    /// The agent session; default when no panel owns the keyboard.
    #[default]
    Build,
    /// Project chat; armed only while the Chat panel holds focus.
    Chat,
}

impl InputTarget {
    /// The badge label rendered next to `[NOR]`/`[INS]` in the composer.
    pub fn label(self) -> &'static str {
        match self {
            InputTarget::Build => "BUILD",
            InputTarget::Chat => "CHAT",
        }
    }
}

/// Number of dockable edges, one slot per [`PanelPlacement`]; a fixed array size
/// keeps enum/table mismatches compile-time.
pub const PANEL_SLOT_COUNT: usize = 3;

/// How many panels an edge remembers before dropping the oldest; a convenience
/// memory, not an undo stack.
pub const PANEL_HISTORY_DEPTH: usize = 3;

/// What an edge was showing at a moment in the past, including whether it was
/// collapsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SlotState {
    panel: SidePanelId,
    visible: bool,
}

/// One dockable edge of the frame: what it shows now and what it showed before.
///
/// When a panel leaves, the edge restores its prior state or collapses if
/// nothing was there. Plain data with no host back-reference, so swaps are
/// testable without an `App`.
#[derive(Debug, Clone)]
pub struct PanelSlot {
    /// The panel this edge is showing.
    panel: SidePanelId,
    /// Whether the edge is collapsed (`Ctrl+B`), per-slot because swapped edges
    /// can be in different states.
    visible: bool,
    /// What this edge showed before its current panel, most recent last.
    history: VecDeque<SlotState>,
}

impl PanelSlot {
    /// A slot showing `panel`, expanded or collapsed.
    pub fn new(panel: SidePanelId, visible: bool) -> Self {
        Self {
            panel,
            visible,
            history: VecDeque::new(),
        }
    }

    pub fn panel(&self) -> SidePanelId {
        self.panel
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Put `panel` on this edge, remembering what it displaced; selecting the
    /// current panel is a no-op.
    pub fn occupy(&mut self, panel: SidePanelId) {
        if self.panel == panel {
            return;
        }
        if self.history.len() >= PANEL_HISTORY_DEPTH {
            self.history.pop_front();
        }
        self.history.push_back(SlotState {
            panel: self.panel,
            visible: self.visible,
        });
        self.panel = panel;
        // Occupying always reveals so Enter in the manager is never a visible no-op.
        self.visible = true;
    }

    /// Put `panel` here without revealing it. `occupy` cannot restore: it
    /// reveals and records the default as history, which a swap would revive.
    pub fn restore(&mut self, panel: SidePanelId) {
        self.panel = panel;
        self.history.clear();
    }

    /// Move whatever is here to `target`, leaving this edge restored, and
    /// return the panel that left.
    ///
    /// The vacated edge restores its prior panel and collapsed state, or
    /// collapses if it never had one.
    pub fn release_to(&mut self, target: &mut PanelSlot) -> SidePanelId {
        let leaving = self.panel;
        match self.history.pop_back() {
            Some(previous) => {
                self.panel = previous.panel;
                self.visible = previous.visible;
            }
            None => {
                // Nothing was here before: restore to collapsed.
                self.visible = false;
            }
        }
        target.occupy(leaving);
        leaving
    }

    /// Whether this edge currently has a panel showing.
    pub fn is_occupied(&self) -> bool {
        self.visible
    }

    /// How many panels this edge remembers. Exposed for the bound test.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }
}

/// Layout and focus captured when focus view is entered, so the second
/// toggle restores every edge exactly.
#[derive(Debug, Clone)]
struct FocusViewSnapshot {
    slots: [PanelSlot; PANEL_SLOT_COUNT],
    selected: PanelPlacement,
    focused: bool,
}

/// Which panel the side column shows, and whether it holds focus.
pub struct SidePanelHost {
    /// One slot per placement, indexed by [`PanelPlacement::index`]; panel state
    /// travels with [`SidePanelId`].
    slots: [PanelSlot; PANEL_SLOT_COUNT],
    /// Which edge the keyboard-facing API (`active`, `placement`, `Ctrl+B`)
    /// speaks for.
    selected: PanelPlacement,
    focused: bool,
    /// Whether yazi-style resize mode is armed (`Ctrl+N`); host state because
    /// the subject is whichever surface has the keyboard.
    resizing: bool,
    /// Left edge before `[` temporarily replaced it with Repos.
    left_override: Option<PanelSlot>,
    /// Right edge before `]` temporarily replaced it with Session.
    right_override: Option<PanelSlot>,
    /// Every edge and the focus flag while `\` hides all panels.
    focus_view: Option<FocusViewSnapshot>,
    session: session::SessionPanel,
    chat: chat::ChatPanel,
    terminal: terminal::TerminalPanel,
    help: help::HelpPanel,
    /// Every hosted box-derived panel, looked up by [`SidePanelId`].
    hosted: Vec<hosted::HostPanel>,
}

impl Default for SidePanelHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SidePanelHost {
    pub fn new() -> Self {
        Self {
            // Every edge starts on Session; only the selected one is shown,
            // so a fresh frame is still the single right-hand column.
            slots: std::array::from_fn(|index| {
                PanelSlot::new(
                    SidePanelId::Session,
                    PanelPlacement::from_index(index) == Some(PanelPlacement::default()),
                )
            }),
            // Right is the shipped layout.
            selected: PanelPlacement::default(),
            focused: false,
            resizing: false,
            left_override: None,
            right_override: None,
            focus_view: None,
            session: session::SessionPanel,
            chat: chat::ChatPanel::default(),
            terminal: terminal::TerminalPanel::default(),
            help: help::HelpPanel::default(),
            hosted: SidePanelId::ALL
                .iter()
                .copied()
                .filter(|id| !id.is_bespoke())
                .map(hosted::HostPanel::placeholder)
                .collect(),
        }
    }

    pub fn with_layout(
        placement: PanelPlacement,
        layout: &std::collections::BTreeMap<String, String>,
    ) -> Self {
        let mut host = Self::new();
        for edge in PanelPlacement::ALL {
            let Some(panel) = layout
                .get(edge.as_str())
                .and_then(|key| SidePanelId::from_config_key(key))
            else {
                continue;
            };
            host.slot_mut(*edge).restore(panel);
        }
        host.set_visible_at(PanelPlacement::default(), false);
        host.set_visible_at(placement, true);
        host.select_placement(placement);
        host
    }

    pub fn layout_map(&self) -> std::collections::BTreeMap<String, String> {
        PanelPlacement::ALL
            .iter()
            .map(|edge| {
                (
                    edge.as_str().to_string(),
                    self.persisted_panel_at(*edge).config_key().to_string(),
                )
            })
            .collect()
    }

    /// The panel a persisted layout records for `placement`, ignoring temporary
    /// overrides and focus-view hiding.
    fn persisted_panel_at(&self, placement: PanelPlacement) -> SidePanelId {
        let base = match &self.focus_view {
            Some(snapshot) => snapshot.slots[placement.index()].panel(),
            None => self.slots[placement.index()].panel(),
        };
        match placement {
            PanelPlacement::Left => self.left_override.as_ref().map_or(base, PanelSlot::panel),
            PanelPlacement::Right => self.right_override.as_ref().map_or(base, PanelSlot::panel),
            PanelPlacement::Bottom => base,
        }
    }

    /// A host whose selected edge is `placement`, used while restoring config
    /// during `App` construction.
    pub fn with_placement(placement: PanelPlacement) -> Self {
        let mut host = Self::new();
        // Point the frame and gestures at the same edge so the default Right edge is not also visible.
        host.set_visible_at(PanelPlacement::default(), false);
        host.set_visible_at(placement, true);
        host.select_placement(placement);
        host
    }

    /// The slot at `placement`.
    pub fn slot(&self, placement: PanelPlacement) -> &PanelSlot {
        &self.slots[placement.index()]
    }

    fn slot_mut(&mut self, placement: PanelPlacement) -> &mut PanelSlot {
        &mut self.slots[placement.index()]
    }

    /// Whether any edge is currently showing a panel.
    pub fn any_visible(&self) -> bool {
        self.slots.iter().any(PanelSlot::is_visible)
    }

    /// The panel `placement` is showing, whatever its expanded state.
    pub fn panel_at(&self, placement: PanelPlacement) -> SidePanelId {
        self.slot(placement).panel()
    }

    /// Whether `placement` is expanded right now.
    pub fn is_visible_at(&self, placement: PanelPlacement) -> bool {
        self.slot(placement).is_visible()
    }

    /// Expand or collapse `placement` without changing which panel it holds.
    pub fn set_visible_at(&mut self, placement: PanelPlacement, visible: bool) {
        self.exit_focus_view();
        self.slot_mut(placement).set_visible(visible);
        self.normalize_focus();
    }

    /// Whether focus view is currently hiding every edge.
    pub fn is_focus_view_active(&self) -> bool {
        self.focus_view.is_some()
    }

    /// Whether `[` currently holds a temporary Repos on the left edge.
    pub fn left_override_active(&self) -> bool {
        self.left_override.is_some()
    }

    /// Whether `]` currently holds a temporary Session on the right edge.
    pub fn right_override_active(&self) -> bool {
        self.right_override.is_some()
    }

    /// Show Repos on the left edge, or restore the prior state; during focus
    /// view the first press restores the hidden layout first.
    pub fn toggle_left_repos(&mut self) {
        let left = PanelPlacement::Left;
        if self.focus_view.is_some() {
            self.exit_focus_view();
            if self.left_override.is_some() {
                self.slots[left.index()].set_visible(true);
                self.normalize_focus();
                return;
            }
        }
        if let Some(previous) = self.left_override.take() {
            self.slots[left.index()] = previous;
            self.normalize_focus();
            return;
        }
        let previous = self.slots[left.index()].clone();
        self.left_override = Some(previous);
        self.slots[left.index()] = PanelSlot::new(SidePanelId::Repos, true);
        self.normalize_focus();
    }

    /// Show Session on the right edge, or restore the right edge's prior state.
    pub fn toggle_right_session(&mut self) {
        let right = PanelPlacement::Right;
        if self.focus_view.is_some() {
            self.exit_focus_view();
            if self.right_override.is_some() {
                self.slots[right.index()].set_visible(true);
                self.normalize_focus();
                return;
            }
        }
        if let Some(previous) = self.right_override.take() {
            self.slots[right.index()] = previous;
            self.normalize_focus();
            return;
        }
        let previous = self.slots[right.index()].clone();
        self.right_override = Some(previous);
        self.slots[right.index()] = PanelSlot::new(SidePanelId::Session, true);
        self.normalize_focus();
    }

    /// Hide every edge for focus view, or restore the captured layout and focus.
    pub fn toggle_focus_view(&mut self) {
        if let Some(snapshot) = self.focus_view.take() {
            self.slots = snapshot.slots;
            self.selected = snapshot.selected;
            self.focused = snapshot.focused;
            return;
        }
        self.focus_view = Some(FocusViewSnapshot {
            slots: self.slots.clone(),
            selected: self.selected,
            focused: self.focused,
        });
        for slot in &mut self.slots {
            slot.set_visible(false);
        }
        self.focused = false;
    }

    /// Restore the layout and drop every temporary override.
    pub fn settle_temporary_layout(&mut self) {
        self.exit_focus_view();
        self.settle_override_at(PanelPlacement::Left);
        self.settle_override_at(PanelPlacement::Right);
        self.normalize_focus();
    }

    fn exit_focus_view(&mut self) {
        if let Some(snapshot) = self.focus_view.take() {
            self.slots = snapshot.slots;
            self.selected = snapshot.selected;
            self.focused = snapshot.focused;
        }
    }

    fn override_on(&self, placement: PanelPlacement) -> bool {
        match placement {
            PanelPlacement::Left => self.left_override.is_some(),
            PanelPlacement::Right => self.right_override.is_some(),
            PanelPlacement::Bottom => false,
        }
    }

    fn settle_override_at(&mut self, placement: PanelPlacement) {
        match placement {
            PanelPlacement::Left => {
                if let Some(previous) = self.left_override.take() {
                    self.slots[placement.index()] = previous;
                }
            }
            PanelPlacement::Right => {
                if let Some(previous) = self.right_override.take() {
                    self.slots[placement.index()] = previous;
                }
            }
            PanelPlacement::Bottom => {}
        }
    }

    fn normalize_focus(&mut self) {
        if !self.is_visible_at(self.selected) {
            self.focused = false;
        }
    }

    /// Which edge the keyboard-facing gestures currently act on.
    pub fn placement(&self) -> PanelPlacement {
        self.selected
    }

    /// Point the gestures at `placement` without moving the keyboard or changing
    /// what is loaded.
    pub fn select_placement(&mut self, placement: PanelPlacement) {
        self.exit_focus_view();
        self.selected = placement;
        // Focus belongs to the panel you are in, so pointing gestures elsewhere hands it back.
        self.focused = false;
    }

    /// Step the selected edge to the next placement, returning the new one.
    pub fn cycle_placement(&mut self) -> PanelPlacement {
        self.settle_temporary_layout();
        let next = self.selected.next();
        self.selected = next;
        next
    }

    /// Show `id` on `placement`, remembering what that edge was showing.
    ///
    /// A swap moves the panel so the edge it leaves restores its prior panel or
    /// collapses (see [`PanelSlot::release_to`]).
    pub fn dock(&mut self, id: SidePanelId, placement: PanelPlacement) {
        self.settle_temporary_layout();
        // Where the panel is coming from, if anywhere.
        let origin = self
            .slots
            .iter()
            .position(|slot| slot.panel() == id)
            .and_then(PanelPlacement::from_index);
        if let Some(origin) = origin {
            if origin == placement {
                // Already here: just make sure it is showing and selected.
                self.slot_mut(placement).set_visible(true);
                self.selected = placement;
                return;
            }
            // Borrow both slots once, named by table position so origin/destination cannot swap.
            let pair = two_slots_mut(&mut self.slots, origin, placement);
            let (from_slot, to_slot) = if origin.index() < placement.index() {
                (pair.low, pair.high)
            } else {
                (pair.high, pair.low)
            };
            from_slot.release_to(to_slot);
        } else {
            self.slot_mut(placement).occupy(id);
        }
        self.selected = placement;
    }

    pub fn active(&self) -> SidePanelId {
        self.slot(self.selected).panel()
    }

    /// The hosted panel for `id`, if it is one.
    fn hosted_mut(&mut self, id: SidePanelId) -> Option<&mut hosted::HostPanel> {
        self.hosted.iter_mut().find(|panel| panel.id() == id)
    }

    fn hosted(&self, id: SidePanelId) -> Option<&hosted::HostPanel> {
        self.hosted.iter().find(|panel| panel.id() == id)
    }

    /// Whether a hosted panel has adopted a real box, or `None` for bespoke panels.
    pub fn hosted_panel_has_content(&self, id: SidePanelId) -> Option<bool> {
        self.hosted
            .iter()
            .find(|panel| panel.id() == id)
            .map(hosted::HostPanel::has_content)
    }

    /// Whether `id`'s placeholder is still reporting an in-flight load, so
    /// unrelated completions do not rewrite it.
    pub fn panel_is_loading(&self, id: SidePanelId) -> bool {
        matches!(
            self.placeholder_state(id),
            Some(hosted::PlaceholderState::Loading)
        )
    }

    /// What `id` is saying while it holds no box, for a caller that has to
    /// settle that state rather than merely test it.
    pub fn placeholder_state(&self, id: SidePanelId) -> Option<&hosted::PlaceholderState> {
        self.hosted
            .iter()
            .find(|panel| panel.id() == id)
            .and_then(hosted::HostPanel::placeholder_state)
    }

    /// Record what the command layer's last fill attempt did; a no-op for
    /// bespoke panels.
    pub fn set_placeholder_state(&mut self, id: SidePanelId, state: hosted::PlaceholderState) {
        if let Some(panel) = self.hosted_mut(id) {
            panel.set_placeholder_state(state);
        }
    }

    /// Drop a hosted panel's adopted box, leaving its placeholder so a stale
    /// diff cannot resurrect.
    pub fn clear_hosted_panel(&mut self, id: SidePanelId) {
        if let Some(panel) = self.hosted_mut(id) {
            panel.reset();
        }
    }

    /// Hand a just-unmounted box to the panel that can hold it, preserving
    /// filter, cursor, scroll offset and selection.
    ///
    /// Returns `false` for a non-hosted panel, which is a programming error.
    pub fn adopt(
        &mut self,
        id: SidePanelId,
        widget: Box<dyn crate::components::component::Component>,
    ) -> bool {
        match self.hosted_mut(id) {
            Some(panel) => {
                panel.adopt(widget);
                true
            }
            None => false,
        }
    }

    /// Mutate a hosted panel's adopted box when it is of type `T`.
    pub fn with_hosted_mut<T: Component + 'static, R>(
        &mut self,
        id: SidePanelId,
        f: impl FnOnce(&mut T) -> R,
    ) -> Option<R> {
        self.hosted_mut(id)?.with_widget_mut::<T, R>(f)
    }

    pub fn is_focused(&self) -> bool {
        self.focused && !self.panel_is_empty()
    }

    /// Where the composer sends while this host owns the state; only Chat
    /// redirects delivery, so other panels cannot retarget a half-typed prompt.
    pub fn input_target(&self) -> InputTarget {
        if self.is_focused() && self.active() == SidePanelId::Chat {
            InputTarget::Chat
        } else {
            InputTarget::Build
        }
    }

    /// Badge title for whatever currently owns the composer, derived from focus
    /// so it cannot drift.
    ///
    /// Narrower than the delivery target: selecting Session still delivers to
    /// the agent while the badge reads `[SESSIONS]`.
    pub fn destination_title(&self) -> &'static str {
        if self.is_focused() {
            self.active().title()
        } else {
            MAIN_BUFFER_TITLE
        }
    }

    /// Selected-message index of the chat panel; meaningless while chat is not active.
    pub fn chat_cursor(&self) -> usize {
        self.chat.cursor()
    }

    /// Contextual space-menu hints for the active panel; `None` when the panel
    /// has no focused verbs.
    pub fn composer_hints(
        &self,
        chat_project: Option<&str>,
        input_mode: InputMode,
    ) -> Option<String> {
        let hints = PanelHints {
            focused: self.is_focused(),
            placement: self.selected,
            chat_project,
            input_mode,
        };
        // Read-only dispatch so hints need no exclusive panel borrow during render.
        // Hosted panels advertise verbs while unfocused (leading with the enter gesture);
        // bespoke panels decline until focused.
        let panel = match self.active() {
            SidePanelId::Session => self.session.composer_hints(&hints),
            SidePanelId::Chat => self.chat.composer_hints(&hints),
            SidePanelId::Terminal => self.terminal.composer_hints(&hints),
            SidePanelId::Help => self.help.composer_hints(&hints),
            other => self
                .hosted
                .iter()
                .find(|panel| panel.id() == other)
                .and_then(|panel| panel.composer_hints(&hints)),
        };
        // The exit is Shift+Q, not Esc (the mode switch); hints lead with it.
        let terminal_reading =
            self.active() == SidePanelId::Terminal && input_mode == InputMode::Insert;
        if !self.is_focused() || terminal_reading {
            return panel;
        }
        panel.map(|panel| {
            let mut hint = HintLine::new();
            hint.push("⇧Q", "leave").push(&panel, "");
            hint.render(0)
        })
    }

    /// Chat panel's composer buffer, mirroring keystrokes into the shared project draft.
    pub fn chat_panel_mut(&mut self) -> &mut chat::ChatPanel {
        &mut self.chat
    }

    /// Drop the chat panel's per-view state when the projection is cleared, so
    /// the draft cannot survive the data it was composed against.
    pub fn reset_chat_panel(&mut self) {
        self.chat = chat::ChatPanel::default();
    }

    /// The terminal panel, so the command layer can point it at a handle and
    /// learn when it goes away.
    pub fn terminal_panel_mut(&mut self) -> &mut terminal::TerminalPanel {
        &mut self.terminal
    }

    /// The help panel, so parity tests can read its filter and mode without a render.
    pub fn help_panel(&self) -> &help::HelpPanel {
        &self.help
    }

    /// The handle the terminal panel is showing, if any.
    pub fn terminal_handle(&self) -> Option<&str> {
        self.terminal.handle()
    }

    /// The terminal handle shown by the panel at `placement`; a non-terminal
    /// panel returns `None`.
    pub fn terminal_handle_at(&self, placement: PanelPlacement) -> Option<&str> {
        if self.panel_at(placement) != SidePanelId::Terminal {
            return None;
        }
        self.terminal.handle()
    }

    /// Adopt `handle` in the terminal panel so docking `/terminal` shows something.
    pub fn show_terminal(&mut self, handle: Option<&str>) {
        self.terminal.show(handle);
    }

    /// The terminal currently shown on screen, or `None` when its panel is
    /// collapsed, swapped out or moved off the edge; adopted is not mounted.
    pub fn visible_terminal_handle(&self) -> Option<String> {
        if !self.terminal.is_empty() && self.panel_is_terminal_visible() {
            return self.terminal.handle().map(str::to_string);
        }
        None
    }

    fn panel_is_terminal_visible(&self) -> bool {
        PanelPlacement::ALL.iter().any(|placement| {
            self.panel_at(*placement) == SidePanelId::Terminal && self.is_visible_at(*placement)
        })
    }

    /// Drop the terminal panel's handle when its view disappears.
    pub fn forget_terminal(&mut self, handle: &str) {
        self.terminal.forget(handle);
    }

    /// True when the active panel has nothing to show; focus is refused rather than stranding keys.
    fn panel_is_empty(&self) -> bool {
        match self.active() {
            SidePanelId::Session => false,
            SidePanelId::Chat => self.chat.is_unbound(),
            // Terminal is always actionable: `i` moves into an existing terminal or starts one.
            SidePanelId::Terminal => false,
            // Help always has rows.
            SidePanelId::Help => false,
            // Agents can create one with `n`, so it is never empty.
            SidePanelId::Agents => false,
            // A hosted panel with no box is empty, keeping the keyboard in the composer where `/` fills it.
            other => self
                .hosted
                .iter()
                .find(|panel| panel.id() == other)
                .is_none_or(|panel| !panel.has_content()),
        }
    }

    fn panel(&mut self) -> &mut dyn SidePanel {
        let id = self.active();
        self.panel_by_id_mut(id)
    }

    /// Read-only twin of [`Self::panel`], so hot key-path queries need no exclusive borrow.
    fn panel_ref(&self) -> &dyn SidePanel {
        self.panel_by_id(self.active())
    }

    fn panel_by_id(&self, id: SidePanelId) -> &dyn SidePanel {
        match id {
            SidePanelId::Session => &self.session,
            SidePanelId::Chat => &self.chat,
            SidePanelId::Terminal => &self.terminal,
            SidePanelId::Help => &self.help,
            other => self
                .hosted(other)
                .expect("every non-bespoke panel is constructed from SidePanelId::ALL")
                as &dyn SidePanel,
        }
    }

    /// Panel state is keyed by [`SidePanelId`], so state travels with a panel across edges.
    fn panel_by_id_mut(&mut self, id: SidePanelId) -> &mut dyn SidePanel {
        match id {
            SidePanelId::Session => &mut self.session,
            SidePanelId::Chat => &mut self.chat,
            SidePanelId::Terminal => &mut self.terminal,
            SidePanelId::Help => &mut self.help,
            other => self
                .hosted_mut(other)
                .expect("every non-bespoke panel is constructed from SidePanelId::ALL")
                as &mut dyn SidePanel,
        }
    }

    /// Switch to `id`; focus follows only if it already had it, so selection
    /// does not silently capture the composer.
    pub fn select(&mut self, id: SidePanelId, ctx: &mut PanelCtx<'_>) {
        self.exit_focus_view();
        if id == self.active() {
            self.panel().on_activate(ctx);
            return;
        }
        self.panel().on_deactivate(ctx);
        if self.override_on(self.selected) {
            self.settle_override_at(self.selected);
        }
        if id == self.active() {
            self.panel().on_activate(ctx);
            if self.panel_is_empty() {
                self.focused = false;
            }
            return;
        }
        // Go through the slot so the displaced panel is remembered for a later swap.
        self.slot_mut(self.selected).occupy(id);
        // Activate before checking emptiness: Terminal adopts its handle on activation.
        self.panel().on_activate(ctx);
        // A panel that still cannot act must not appear to hold focus.
        if self.panel_is_empty() {
            self.focused = false;
        }
    }

    /// Step `delta` panels, wrapping, without changing unfocused state.
    pub fn step(&mut self, delta: i8, ctx: &mut PanelCtx<'_>) {
        let len = SidePanelId::ALL.len();
        if len == 0 {
            return;
        }
        let current = self.active().index() as i64;
        let next = (current + i64::from(delta)).rem_euclid(len as i64) as usize;
        let was_focused = self.focused;
        self.select(SidePanelId::from_index(next), ctx);
        self.focused = was_focused && !self.panel_is_empty();
    }

    /// Take keyboard focus; returns `false` when the active panel cannot act.
    pub fn focus(&mut self) -> bool {
        self.exit_focus_view();
        if self.panel_is_empty() {
            self.focused = false;
            return false;
        }
        self.focused = true;
        true
    }

    /// Point gestures at `placement` and take the keyboard, matching a click on
    /// that column. Refuses when the placement holds no panel.
    pub fn focus_at(&mut self, placement: PanelPlacement) -> bool {
        self.exit_focus_view();
        if !self.is_visible_at(placement) {
            self.focused = false;
            return false;
        }
        self.selected = placement;
        self.focus()
    }

    /// Return keyboard focus to the composer.
    pub fn blur(&mut self) {
        self.exit_focus_view();
        self.focused = false;
    }

    /// Whether resize mode is armed.
    pub fn is_resizing(&self) -> bool {
        self.resizing
    }

    /// Arm or disarm resize mode, returning the new state.
    pub fn set_resizing(&mut self, resizing: bool) -> bool {
        self.resizing = resizing;
        resizing
    }

    /// Flip resize mode, returning the new state.
    pub fn toggle_resizing(&mut self) -> bool {
        self.resizing = !self.resizing;
        self.resizing
    }

    /// Which surface a resize key acts on: the focused panel, else the main buffer.
    pub fn resize_subject(&self) -> crate::panel_resize::ResizeSubject {
        use crate::panel_resize::ResizeSubject;
        if self.focused && self.is_visible_at(self.selected) {
            ResizeSubject::Panel(self.selected)
        } else {
            ResizeSubject::Main
        }
    }

    /// Every edge currently showing a panel, in [`PanelPlacement::ALL`] order.
    pub fn occupied_placements(&self) -> Vec<PanelPlacement> {
        PanelPlacement::ALL
            .iter()
            .copied()
            .filter(|placement| self.is_visible_at(*placement))
            .collect()
    }

    /// Whether the focused panel takes Insert-mode keys; scoped to Insert so
    /// Normal keeps its contract.
    pub fn claims_insert_keys(&self, ctx: &mut PanelCtx<'_>) -> bool {
        self.focused && self.panel_ref().claims_insert_keys(ctx)
    }

    /// Whether the focused panel inserts a bare space as text right now.
    pub fn claims_space_text(&self, ctx: &mut PanelCtx<'_>) -> bool {
        self.focused && self.panel_ref().claims_space_text(ctx)
    }

    /// Route one key while the host holds focus.
    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        action: Option<InputAction>,
        ctx: &mut PanelCtx<'_>,
    ) -> Option<PanelKey> {
        if self.panel_is_empty() {
            return None;
        }
        // Ctrl+B is answered by the host even inside a focused panel so the toggle always works;
        // routed through `App::process_msg` for one implementation.
        if action == Some(InputAction::ToggleSidebar) {
            return Some(PanelKey::Intent(TuiMsg::ToggleSidebar));
        }
        // Directions are answered before the panel because they are the only way out of a focused panel.
        if ctx.input_mode == crate::input::InputMode::Normal
            && self.panel().claims_panel_directions(ctx)
        {
            let dir = match action {
                Some(InputAction::DirectionLeft) => Some(PanelDirection::Left),
                Some(InputAction::DirectionRight) => Some(PanelDirection::Right),
                Some(InputAction::DirectionUp) => Some(PanelDirection::Up),
                Some(InputAction::DirectionDown) => Some(PanelDirection::Down),
                _ => None,
            };
            if let Some(dir) = dir {
                return Some(PanelKey::Intent(TuiMsg::MoveDirection(dir)));
            }
        }
        if !self.focused {
            return None;
        }
        // Shift+Q is the panel exit; the panel gets first refusal.
        if is_exit_key(key) && ctx.input_mode == crate::input::InputMode::Normal {
            if self.panel().owns_exit_key(key, ctx) {
                // Return the panel's own answer so an intent (e.g. TerminalPanelBlur) is not discarded.
                return Some(self.panel().handle_key(key, action, ctx));
            }
            self.blur();
            return Some(PanelKey::Consumed);
        }
        Some(self.panel().handle_key(key, action, ctx))
    }

    /// Paint the active panel.
    pub fn render(&mut self, ctx: &mut PanelCtx<'_>, buf: &mut Buffer, area: Rect) {
        self.panel().render(ctx, buf, area);
    }

    /// Paint the panel docked to `placement`; takes the edge explicitly so every
    /// occupied column renders in one pass, with focus answered per-edge.
    pub fn render_at(
        &mut self,
        placement: PanelPlacement,
        ctx: &mut PanelCtx<'_>,
        buf: &mut Buffer,
        area: Rect,
    ) {
        let id = self.panel_at(placement);
        self.panel_by_id_mut(id).render(ctx, buf, area);
    }

    /// Whether the panel on `placement` is the one holding the keyboard.
    pub fn is_focused_at(&self, placement: PanelPlacement) -> bool {
        self.is_focused() && placement == self.selected
    }
}

/// Whether a key is the host-level exit (`Shift+Q`) that returns focus to the
/// composer; `Esc` is the mode switch and `q` is program quit.
fn is_exit_key(key: KeyEvent) -> bool {
    if !key.modifiers.contains(KeyModifiers::SHIFT) {
        return false;
    }
    matches!(key.code, KeyCode::Char('Q'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_indexes_round_trip() {
        for (index, id) in SidePanelId::ALL.iter().copied().enumerate() {
            assert_eq!(id.index(), index);
            assert_eq!(SidePanelId::from_index(index), id);
            assert!(!id.label().is_empty());
        }
    }

    #[test]
    fn from_index_wraps_instead_of_panicking() {
        let len = SidePanelId::ALL.len();
        assert_eq!(SidePanelId::from_index(len), SidePanelId::ALL[0]);
        assert_eq!(SidePanelId::from_index(len + 3), SidePanelId::ALL[3 % len]);
    }

    // Directional matching is covered in tui_panel_docking; here only registry consistency matters.
    #[test]
    fn the_registry_is_internally_consistent() {
        assert!(
            SidePanelId::ALL.len() >= 2,
            "a one-panel registry makes the vertical direction inert"
        );
        for panel in SidePanelId::ALL.iter().copied() {
            assert!(!panel.label().is_empty());
            assert!(!panel.title().is_empty());
            assert!(!panel.hint().is_empty());
        }
    }

    /// Every direction must mean exactly one thing under every placement.
    #[test]
    fn every_direction_is_exactly_one_gesture_per_placement() {
        for placement in PanelPlacement::ALL.iter().copied() {
            let toward = placement.toward();
            let away = placement.away();
            assert_ne!(toward, away, "{placement:?}: toward and away collide");
            for direction in [
                PanelDirection::Left,
                PanelDirection::Right,
                PanelDirection::Up,
                PanelDirection::Down,
            ] {
                let meanings = usize::from(direction == toward)
                    + usize::from(direction == away)
                    + usize::from(placement.cycle_step(direction).is_some());
                assert_eq!(
                    meanings, 1,
                    "{placement:?}: {direction:?} has {meanings} meanings, want exactly 1"
                );
            }
        }
    }

    /// `away` must exactly invert `toward`, or focus is stranded in the panel.
    #[test]
    fn away_is_the_exact_inverse_of_toward() {
        let inverse = |d: PanelDirection| match d {
            PanelDirection::Left => PanelDirection::Right,
            PanelDirection::Right => PanelDirection::Left,
            PanelDirection::Up => PanelDirection::Down,
            PanelDirection::Down => PanelDirection::Up,
        };
        for placement in PanelPlacement::ALL.iter().copied() {
            assert_eq!(placement.away(), inverse(placement.toward()));
        }
    }

    /// Column placements walk panels with ↑/↓; only the bottom row swaps the axis.
    #[test]
    fn the_panel_list_cycles_perpendicular_to_the_placement_axis() {
        assert_eq!(
            PanelPlacement::Right.cycle_step(PanelDirection::Down),
            Some(1)
        );
        assert_eq!(PanelPlacement::Right.cycle_step(PanelDirection::Left), None);
        assert_eq!(
            PanelPlacement::Left.cycle_step(PanelDirection::Down),
            Some(1)
        );
        assert_eq!(
            PanelPlacement::Bottom.cycle_step(PanelDirection::Right),
            Some(1)
        );
        assert_eq!(
            PanelPlacement::Bottom.cycle_step(PanelDirection::Down),
            None,
            "Down is how you enter a bottom panel, not how you walk the list"
        );
    }

    /// A configured placement is the edge the frame shows, and persisted
    /// spellings round-trip so a launch cannot silently reset the layout.
    #[test]
    fn a_configured_placement_is_the_edge_the_frame_shows() {
        let host = SidePanelHost::with_placement(PanelPlacement::Left);
        assert_eq!(host.placement(), PanelPlacement::Left);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert!(
            !host.is_visible_at(PanelPlacement::Right),
            "the shipped edge must not stay visible beside the configured one"
        );
        assert!(host.any_visible());
    }

    #[test]
    fn placements_round_trip_through_their_persisted_spelling() {
        for placement in PanelPlacement::ALL.iter().copied() {
            assert_eq!(PanelPlacement::parse(placement.as_str()), Some(placement));
            assert!(!placement.label().is_empty());
        }
        assert_eq!(
            PanelPlacement::parse("  Bottom "),
            Some(PanelPlacement::Bottom)
        );
        assert_eq!(PanelPlacement::parse("DOWN"), Some(PanelPlacement::Bottom));
        assert_eq!(PanelPlacement::parse("sideways"), None);
    }

    /// Cycling covers every placement and returns home.
    #[test]
    fn cycling_visits_every_placement_and_wraps() {
        let mut seen = vec![PanelPlacement::Right];
        let mut current = PanelPlacement::Right;
        for _ in 0..PanelPlacement::ALL.len() - 1 {
            current = current.next();
            seen.push(current);
        }
        assert_eq!(seen.len(), PanelPlacement::ALL.len());
        assert!(PanelPlacement::ALL.iter().all(|p| seen.contains(p)));
        assert_eq!(current.next(), PanelPlacement::Right);
    }

    /// The default layout is the right-hand column.
    #[test]
    fn the_default_placement_is_the_shipped_right_column() {
        assert_eq!(PanelPlacement::default(), PanelPlacement::Right);
        assert_eq!(SidePanelHost::new().placement(), PanelPlacement::Right);
    }

    #[test]
    fn with_placement_restores_without_disturbing_the_loaded_panel() {
        let mut host = SidePanelHost::with_placement(PanelPlacement::Bottom);
        assert_eq!(host.placement(), PanelPlacement::Bottom);
        assert_eq!(
            host.active(),
            SidePanelId::Session,
            "restoring a layout must not re-select a panel"
        );
        assert!(
            !host.is_focused(),
            "restoring a layout must not seize focus"
        );
        host.select_placement(PanelPlacement::Left);
        assert_eq!(host.placement(), PanelPlacement::Left);
    }

    /// Pushing a panel to another edge restores what the edge it left was showing.
    #[test]
    fn a_moved_panel_restores_what_the_edge_it_left_was_showing() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        host.dock(SidePanelId::Chat, PanelPlacement::Left);

        assert_eq!(
            host.panel_at(PanelPlacement::Left),
            SidePanelId::Chat,
            "the panel moved to the edge the gesture named"
        );
        assert_eq!(
            host.panel_at(PanelPlacement::Right),
            SidePanelId::Session,
            "and the edge it left brought its own panel back"
        );
        assert!(
            host.is_visible_at(PanelPlacement::Right),
            "a restore is visible — a column that reappeared empty reads as data loss"
        );
    }

    /// Moving to an edge earlier in the table must still move the named panel
    /// to the destination.
    #[test]
    fn a_move_to_an_earlier_edge_moves_the_panel_the_gesture_named() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Chat, PanelPlacement::Bottom);
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        assert_eq!(
            host.panel_at(PanelPlacement::Right),
            SidePanelId::Chat,
            "Bottom→Right must land the panel on the edge the gesture named"
        );
        assert_eq!(
            host.panel_at(PanelPlacement::Bottom),
            SidePanelId::Session,
            "and Bottom must restore the panel it was showing before"
        );

        host.dock(SidePanelId::Chat, PanelPlacement::Left);
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        assert_eq!(
            host.panel_at(PanelPlacement::Right),
            SidePanelId::Chat,
            "Left→Right must land the panel on the edge the gesture named"
        );
        assert_eq!(
            host.panel_at(PanelPlacement::Left),
            SidePanelId::Session,
            "and Left must restore the panel it was showing before"
        );
        assert_eq!(
            host.placement(),
            PanelPlacement::Right,
            "the selected edge is the one that received the panel"
        );
    }

    /// An edge collapsed before the panel arrived restores to collapsed.
    #[test]
    fn an_edge_that_was_collapsed_restores_to_collapsed() {
        let mut host = SidePanelHost::new();
        host.set_visible_at(PanelPlacement::Right, false);
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        assert!(host.is_visible_at(PanelPlacement::Right));

        host.dock(SidePanelId::Chat, PanelPlacement::Left);

        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Chat);
        assert!(
            !host.is_visible_at(PanelPlacement::Right),
            "nothing was there before the panel, so nothing comes back"
        );
        assert!(
            host.is_visible_at(PanelPlacement::Left),
            "and the edge that received it is up"
        );
    }

    /// A panel is moved, never copied; no two edges show the same id.
    #[test]
    fn a_panel_is_never_loaded_on_two_edges_at_once() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Help, PanelPlacement::Right);
        host.dock(SidePanelId::Help, PanelPlacement::Bottom);
        let showing: Vec<_> = PanelPlacement::ALL
            .iter()
            .copied()
            .filter(|placement| host.panel_at(*placement) == SidePanelId::Help)
            .collect();
        assert_eq!(showing, vec![PanelPlacement::Bottom]);
    }

    /// Re-docking to the current edge does not push onto history.
    #[test]
    fn re_docking_to_the_same_edge_does_not_corrupt_its_history() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        host.dock(SidePanelId::Chat, PanelPlacement::Left);
        assert_eq!(
            host.panel_at(PanelPlacement::Right),
            SidePanelId::Session,
            "the edge must restore what it had, not the panel that left it"
        );
    }

    /// The history cap bounds the convenience memory over a long session.
    #[test]
    fn the_history_is_bounded() {
        let mut slot = PanelSlot::new(SidePanelId::Session, true);
        for id in SidePanelId::ALL
            .iter()
            .copied()
            .take(PANEL_HISTORY_DEPTH + 4)
        {
            if id != SidePanelId::Session {
                slot.occupy(id);
            }
        }
        assert!(
            slot.history_len() <= PANEL_HISTORY_DEPTH,
            "history grew to {}",
            slot.history_len()
        );
    }

    /// Collapsing is per-edge, so swapped edges can be in different states.
    #[test]
    fn collapsing_one_edge_leaves_the_other_alone() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        host.dock(SidePanelId::Session, PanelPlacement::Left);
        host.set_visible_at(PanelPlacement::Right, false);
        assert!(!host.is_visible_at(PanelPlacement::Right));
        assert!(
            host.is_visible_at(PanelPlacement::Left),
            "collapsing one column must not take the other with it"
        );
        assert!(host.any_visible());
    }

    /// A fresh frame shows only the single right-hand column.
    #[test]
    fn a_fresh_host_shows_only_the_right_column() {
        let host = SidePanelHost::new();
        let shown: Vec<_> = PanelPlacement::ALL
            .iter()
            .copied()
            .filter(|placement| host.is_visible_at(*placement))
            .collect();
        assert_eq!(shown, vec![PanelPlacement::Right]);
    }

    /// Every panel has a config key, label and hint for persistence and the
    /// manager; a panel describes its state, not a command.
    #[test]
    fn every_panel_names_its_config_spelling_and_itself() {
        for panel in SidePanelId::ALL.iter().copied() {
            assert!(
                !panel.config_key().is_empty(),
                "{panel:?} has no persisted config spelling"
            );
            assert!(
                panel
                    .config_key()
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_'),
                "{panel:?} config spelling must be snake_case"
            );
            assert!(
                !panel.label().is_empty(),
                "{panel:?} has no title-bar label"
            );
            assert!(!panel.hint().is_empty(), "{panel:?} has no manager hint");
        }
    }

    /// Persisted hotkey spellings must be unique, or a binding retargets on reload.
    #[test]
    fn config_keys_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for panel in SidePanelId::ALL.iter().copied() {
            assert!(
                seen.insert(panel.config_key()),
                "duplicate persisted panel spelling: {}",
                panel.config_key()
            );
        }
    }

    #[test]
    fn every_config_key_resolves_back_to_its_panel() {
        for panel in SidePanelId::ALL.iter().copied() {
            assert_eq!(
                SidePanelId::from_config_key(panel.config_key()),
                Some(panel),
                "{} does not round-trip",
                panel.config_key()
            );
        }
    }

    /// A panel cannot be folded into a parent it cannot name.
    #[test]
    fn every_detail_panel_names_a_full_parent() {
        for panel in SidePanelId::ALL.iter().copied() {
            match panel.class() {
                PanelClass::Full => assert!(
                    panel.parent().is_none(),
                    "{} is full and names a parent",
                    panel.label()
                ),
                PanelClass::Detail => {
                    let parent = panel.parent().unwrap_or_else(|| {
                        panic!("{} is detail and names no parent", panel.label())
                    });
                    assert_eq!(
                        parent.class(),
                        PanelClass::Full,
                        "{} names a detail panel as its parent",
                        panel.label()
                    );
                }
            }
        }
    }

    #[test]
    fn a_saved_layout_restores_each_edge_and_reveals_the_selected_one() {
        let layout = std::collections::BTreeMap::from([
            ("right".to_string(), "chat".to_string()),
            ("left".to_string(), "files".to_string()),
            ("bottom".to_string(), "terminal".to_string()),
        ]);
        let host = SidePanelHost::with_layout(PanelPlacement::Left, &layout);
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Chat);
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
        assert_eq!(host.panel_at(PanelPlacement::Bottom), SidePanelId::Terminal);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert!(
            !host.is_visible_at(PanelPlacement::Right),
            "a restored layout opens one column, not three"
        );
        assert!(!host.is_visible_at(PanelPlacement::Bottom));
        assert_eq!(host.placement(), PanelPlacement::Left);
    }

    #[test]
    fn an_unknown_panel_name_leaves_that_edge_on_its_default() {
        let layout =
            std::collections::BTreeMap::from([("right".to_string(), "nonsense".to_string())]);
        let host = SidePanelHost::with_layout(PanelPlacement::Right, &layout);
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Session);
    }

    #[test]
    fn the_layout_round_trips_through_its_persisted_spelling() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Files, PanelPlacement::Left);
        let map = host.layout_map();
        let restored = SidePanelHost::with_layout(PanelPlacement::Left, &map);
        for edge in PanelPlacement::ALL.iter().copied() {
            assert_eq!(restored.panel_at(edge), host.panel_at(edge));
        }
    }

    /// The hosted bridge paints into the column, not the screen corner, and fills the backdrop.
    #[test]
    fn render_hosted_paints_at_the_column_with_a_backdrop() {
        use crate::components::component::{Component, DialogType};

        /// A widget that paints nothing, so every cell must come from the bridge.
        struct Blank;
        impl Component for Blank {
            fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
                crate::components::component::DialogEscDisposition::CloseInNormal
            }

            fn handle_key(&mut self, _key: KeyEvent) -> Option<TuiMsg> {
                None
            }
            fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
                None
            }
            fn render(&mut self, _frame: &mut ratatui::Frame, _area: Rect, _theme: &Arc<Theme>) {}
            fn dialog_type(&self) -> DialogType {
                DialogType::None
            }
        }

        let theme = Arc::new(Theme::default());
        let mut widget = Blank;
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 30));
        for cell in buf.content.iter_mut() {
            cell.set_symbol("X");
        }
        let area = Rect::new(70, 5, 30, 20);
        render_hosted(&mut widget, &mut buf, area, &theme, "Panel", false);

        // Nothing outside the column is touched.
        for y in 0..30 {
            for x in 0..100 {
                if x >= 70 && (5..25).contains(&y) {
                    continue;
                }
                let cell = buf.cell((x, y)).expect("in bounds");
                assert_eq!(cell.symbol(), "X", "stray paint at ({x}, {y})");
            }
        }
        assert_eq!(buf.cell((70, 5)).expect("in bounds").symbol(), "┌");
        // Untouched interior cells carry the theme backdrop, not terminal-default transparency.
        let interior = buf.cell((75, 10)).expect("in bounds");
        assert_eq!(interior.bg, theme.background);
    }

    /// Titles are the composer destination badge and must be unique per panel.
    #[test]
    fn composer_badges_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for panel in SidePanelId::ALL.iter().copied() {
            assert!(
                seen.insert(panel.title()),
                "duplicate composer badge: {}",
                panel.title()
            );
        }
    }

    /// Every hosted panel in `ALL` has a backing `HostPanel`, or `panel()` panics.
    #[test]
    fn every_box_derived_panel_has_a_hosted_instance() {
        let host = SidePanelHost::new();
        for panel in SidePanelId::ALL.iter().copied() {
            let hosted = host.hosted.iter().any(|candidate| candidate.id() == panel);
            assert_eq!(
                panel.is_bespoke(),
                !hosted,
                "{panel:?} must be exactly one of bespoke-or-hosted"
            );
        }
    }

    /// A bespoke panel must never answer `Some(false)` from
    /// `hosted_panel_has_content`, or `materialize_hosted_panel` recurses forever.
    #[test]
    fn a_bespoke_panel_never_reads_as_an_unloaded_hosted_panel() {
        let host = SidePanelHost::new();
        for panel in SidePanelId::ALL
            .iter()
            .copied()
            .filter(|id| id.is_bespoke())
        {
            assert_eq!(
                host.hosted_panel_has_content(panel),
                None,
                "{panel:?} is bespoke: reporting a hosted placeholder would send \
                 materialize_hosted_panel into open_panel_box and back again"
            );
        }
    }

    /// A widget with no keymap hint, so the host's generic fallback shows.
    struct Keyless;
    impl crate::components::component::Component for Keyless {
        fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
            crate::components::component::DialogEscDisposition::CloseInNormal
        }
        fn handle_key(&mut self, _key: KeyEvent) -> Option<TuiMsg> {
            None
        }
        fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
            None
        }
        fn render(&mut self, _frame: &mut ratatui::Frame, _area: Rect, _theme: &Arc<Theme>) {}
        fn dialog_type(&self) -> crate::components::component::DialogType {
            crate::components::component::DialogType::None
        }
    }

    /// A host showing `id` on `placement` with `widget` adopted and focus off.
    fn host_showing(id: SidePanelId, placement: PanelPlacement) -> SidePanelHost {
        let mut host = SidePanelHost::new();
        host.selected = placement;
        host.slots[placement.index()] = PanelSlot::new(id, true);
        host.focused = false;
        host
    }

    fn files_widget() -> Box<dyn crate::components::component::Component> {
        use crate::components::dialogs::files::FilesDialog;
        let mut state = crate::app::state::file_tree::FileTreeState::default();
        let root = std::env::temp_dir();
        let (generation, request_id) = state.begin_rebuild(root.clone());
        state.apply_listing(
            generation,
            request_id,
            root,
            crate::file_tree::build_tree(&std::env::temp_dir()),
        );
        let mut dialog = FilesDialog::new(Arc::new(Theme::default()));
        let revision = state.revision;
        let build = || state.structure();
        dialog.adopt_structure(revision, &build);
        Box::new(dialog)
    }

    /// A docked `/files` box shows the widget's own key hints immediately,
    /// focused or not.
    #[test]
    fn a_docked_files_panel_advertises_its_own_keymap_without_the_keyboard() {
        let mut host = host_showing(SidePanelId::Files, PanelPlacement::Right);
        assert!(
            host.adopt(SidePanelId::Files, files_widget()),
            "the files panel takes an adopted box"
        );
        assert!(
            !host.is_focused(),
            "the premise: the composer still owns the keyboard"
        );

        let hint = host
            .composer_hints(None, InputMode::Normal)
            .expect("a docked panel with content always advertises its keys");

        assert!(
            !hint.contains("i act"),
            "the host's generic line describes a verb `/files` does not have, got {hint:?}"
        );
        for verb in crate::components::dialogs::files::HINT.split(" · ") {
            assert!(hint.contains(verb), "missing {verb:?} in {hint:?}");
        }
    }

    /// An unfocused line leads with the edge-specific gesture that makes its verbs live.
    #[test]
    fn an_unfocused_panel_names_the_placement_correct_entry_gesture() {
        let expected = [
            (PanelPlacement::Right, "Shift+→/Shift+L"),
            (PanelPlacement::Left, "Shift+←/Shift+H"),
            (PanelPlacement::Bottom, "Shift+↓/Shift+J"),
        ];
        for (placement, gesture) in expected {
            let mut host = host_showing(SidePanelId::Files, placement);
            assert!(host.adopt(SidePanelId::Files, files_widget()));
            let hint = host
                .composer_hints(None, InputMode::Normal)
                .expect("a docked panel with content always advertises its keys");
            assert!(
                hint.contains(&format!("{gesture} in")),
                "{placement:?} must name {gesture} as the way in, got {hint:?}"
            );
            assert!(
                !hint.contains("back"),
                "an unfocused panel has not been entered, so there is nothing to go back from, got {hint:?}"
            );
        }
    }

    /// Focused, the line gains the way out instead of the way in.
    #[test]
    fn a_focused_panel_names_the_way_back_to_the_composer() {
        let mut host = host_showing(SidePanelId::Files, PanelPlacement::Right);
        assert!(host.adopt(SidePanelId::Files, files_widget()));
        assert!(host.focus(), "a visible panel takes the keyboard");

        let hint = host
            .composer_hints(None, InputMode::Normal)
            .expect("a focused panel advertises its keys");
        assert!(hint.contains("Shift+← back"), "got {hint:?}");
        assert!(
            !hint.contains("Shift+→"),
            "a panel that already has the keyboard does not need the way in, got {hint:?}"
        );
    }

    /// Generic fallback line for widgets with no keymap of their own.
    #[test]
    fn every_other_hosted_panel_keeps_its_original_hint_line() {
        for id in SidePanelId::ALL
            .iter()
            .copied()
            .filter(|id| !id.is_bespoke() && *id != SidePanelId::Files)
        {
            let mut host = host_showing(id, PanelPlacement::Right);
            assert!(host.adopt(id, Box::new(Keyless)));
            assert!(host.focus());
            // The host's own exit leads the line: Shift+Q is the panel exit.
            let expected = format!(
                "⇧Q leave · {} · j/k scroll · i act · Shift+← back",
                id.title()
            );
            assert_eq!(
                host.composer_hints(None, InputMode::Normal).as_deref(),
                Some(expected.as_str()),
                "{id:?} must keep the line it shipped with"
            );
        }
    }

    /// A panel with nothing in it has no verbs and says nothing in either state;
    /// the placeholder itself names the command.
    #[test]
    fn an_unloaded_panel_is_quiet_and_refuses_the_keyboard() {
        let mut host = host_showing(SidePanelId::Files, PanelPlacement::Right);
        assert_eq!(
            host.hosted_panel_has_content(SidePanelId::Files),
            Some(false),
            "the precondition: nothing is adopted yet"
        );
        assert_eq!(
            host.composer_hints(None, InputMode::Normal),
            None,
            "an empty panel has no keys to teach"
        );
        assert!(
            !host.focus(),
            "and it cannot take the keyboard, so there is no focused reading either"
        );
        assert_eq!(host.composer_hints(None, InputMode::Normal), None);
    }

    /// Undocked columns stay quiet; a pre-docked session column does not announce itself.
    #[test]
    fn a_column_the_user_never_entered_does_not_announce_itself() {
        let host = SidePanelHost::new();
        assert!(!host.is_focused());
        assert_eq!(
            host.composer_hints(None, InputMode::Normal),
            None,
            "the session panel is visible but not entered, so it has nothing to say"
        );
    }

    /// The host's border and title carry the focus dot; `render_in_panel` keeps
    /// a widget from repainting that identity.
    #[test]
    fn a_hosted_widget_does_not_paint_over_the_hosts_title() {
        use crate::components::dialogs::files::FilesDialog;

        let theme = Arc::new(Theme::default());
        let mut dialog = FilesDialog::new(Arc::clone(&theme));
        let area = Rect::new(0, 0, 30, 8);
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 8));
        render_hosted(&mut dialog, &mut buf, area, &theme, "Files", true);

        let title_row: String = (0..30)
            .map(|x| buf.cell((x, 0)).expect("in bounds").symbol().to_string())
            .collect();
        assert!(
            title_row.contains("Files ●"),
            "the host's title and focus dot must survive the widget, got {title_row:?}"
        );
    }

    /// `render_in_panel` defaults to `render`, so a chrome-less widget still works.
    #[test]
    fn a_widget_that_draws_no_chrome_renders_unchanged_in_the_column() {
        let theme = Arc::new(Theme::default());
        let mut widget = Keyless;
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 6));
        render_hosted(
            &mut widget,
            &mut buf,
            Rect::new(0, 0, 20, 6),
            &theme,
            "Keyless",
            false,
        );
        let row: String = (0..20)
            .map(|x| buf.cell((x, 0)).expect("in bounds").symbol().to_string())
            .collect();
        assert!(row.contains("Keyless"), "got {row:?}");
    }

    fn three_edge_host() -> SidePanelHost {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Files, PanelPlacement::Left);
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        host.dock(SidePanelId::Terminal, PanelPlacement::Bottom);
        host
    }

    #[test]
    fn left_repos_toggle_restores_visible_left_panel_exactly() {
        let mut host = three_edge_host();
        host.select_placement(PanelPlacement::Right);
        let before_history = host.slot(PanelPlacement::Left).history_len();
        let before_map = host.layout_map();
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);

        host.toggle_left_repos();
        assert!(host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Repos);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert_eq!(
            host.layout_map(),
            before_map,
            "the persisted layout ignores the override"
        );
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Chat);
        assert_eq!(host.panel_at(PanelPlacement::Bottom), SidePanelId::Terminal);

        host.toggle_left_repos();
        assert!(!host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert_eq!(
            host.slot(PanelPlacement::Left).history_len(),
            before_history
        );
        assert_eq!(host.layout_map(), before_map);
    }

    #[test]
    fn left_repos_toggle_restores_a_hidden_left_edge() {
        let mut host = SidePanelHost::new();
        assert!(!host.is_visible_at(PanelPlacement::Left));
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Session);

        host.toggle_left_repos();
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Repos);

        host.toggle_left_repos();
        assert!(
            !host.is_visible_at(PanelPlacement::Left),
            "hidden state must be restored"
        );
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Session);
    }

    #[test]
    fn right_session_toggle_restores_hidden_right_edge() {
        let mut host = SidePanelHost::new();
        host.set_visible_at(PanelPlacement::Right, false);
        host.toggle_right_session();
        assert!(host.right_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Session);
        assert!(host.is_visible_at(PanelPlacement::Right));

        host.toggle_right_session();
        assert!(!host.right_override_active());
        assert!(
            !host.is_visible_at(PanelPlacement::Right),
            "no-panel right edge comes back hidden"
        );
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Session);
    }

    #[test]
    fn right_session_toggle_restores_another_panel_and_its_history() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Files, PanelPlacement::Right);
        let history = host.slot(PanelPlacement::Right).history_len();
        let before_map = host.layout_map();
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Files);

        host.toggle_right_session();
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Session);
        assert!(host.is_visible_at(PanelPlacement::Right));
        assert_eq!(host.layout_map(), before_map);

        host.toggle_right_session();
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Files);
        assert!(host.is_visible_at(PanelPlacement::Right));
        assert_eq!(host.slot(PanelPlacement::Right).history_len(), history);
        assert!(!host.right_override_active());
    }

    #[test]
    fn focus_view_hides_and_restores_every_edge_and_focus() {
        let mut host = three_edge_host();
        host.select_placement(PanelPlacement::Bottom);
        assert!(host.focus(), "precondition: a focused visible panel");
        let before_map = host.layout_map();

        host.toggle_focus_view();
        assert!(host.is_focus_view_active());
        assert!(host.occupied_placements().is_empty());
        assert!(!host.any_visible());
        assert!(!host.is_focused());
        assert_eq!(host.layout_map(), before_map);

        host.toggle_focus_view();
        assert!(!host.is_focus_view_active());
        assert_eq!(host.occupied_placements(), PanelPlacement::ALL.to_vec());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Chat);
        assert_eq!(host.panel_at(PanelPlacement::Bottom), SidePanelId::Terminal);
        assert_eq!(host.placement(), PanelPlacement::Bottom);
        assert!(host.is_focused(), "focus captured on entry is restored");
    }

    #[test]
    fn focus_view_and_left_repos_layers_unwind_in_order() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Files, PanelPlacement::Left);
        host.select_placement(PanelPlacement::Right);
        let before_map = host.layout_map();

        host.toggle_left_repos();
        host.toggle_focus_view();
        assert!(host.is_focus_view_active());
        assert!(host.left_override_active());
        assert!(!host.any_visible());
        assert_eq!(host.layout_map(), before_map);

        host.toggle_left_repos();
        assert!(
            !host.is_focus_view_active(),
            "the shortcut exits focus view"
        );
        assert!(
            host.left_override_active(),
            "the active override stays active"
        );
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Repos);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert!(host.is_visible_at(PanelPlacement::Right));

        host.toggle_left_repos();
        assert!(!host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert_eq!(host.layout_map(), before_map);
    }

    #[test]
    fn focus_view_then_left_repos_shows_repos_and_restores_hidden_left() {
        let mut host = SidePanelHost::new();
        let before_map = host.layout_map();
        host.toggle_focus_view();

        host.toggle_left_repos();
        assert!(!host.is_focus_view_active());
        assert!(host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Repos);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert!(host.is_visible_at(PanelPlacement::Right));
        assert_eq!(host.layout_map(), before_map);

        host.toggle_left_repos();
        assert!(!host.left_override_active());
        assert!(!host.is_visible_at(PanelPlacement::Left));
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Session);
        assert_eq!(host.layout_map(), before_map);
    }

    #[test]
    fn focus_view_then_right_session_shows_session_and_exits_focus() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Files, PanelPlacement::Right);
        host.set_visible_at(PanelPlacement::Right, false);
        host.toggle_focus_view();
        let before_map = host.layout_map();

        host.toggle_right_session();
        assert!(!host.is_focus_view_active());
        assert!(host.right_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Session);
        assert!(host.is_visible_at(PanelPlacement::Right));
        assert_eq!(host.layout_map(), before_map);

        host.toggle_right_session();
        assert!(!host.right_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Files);
        assert!(!host.is_visible_at(PanelPlacement::Right));
    }

    #[test]
    fn both_edges_toggle_independently_preserving_the_other_snapshot() {
        let mut host = three_edge_host();
        host.select_placement(PanelPlacement::Right);
        let before_map = host.layout_map();
        let right_history = host.slot(PanelPlacement::Right).history_len();

        host.toggle_left_repos();
        host.toggle_right_session();
        assert!(host.left_override_active());
        assert!(host.right_override_active());
        assert_eq!(host.layout_map(), before_map);

        host.toggle_left_repos();
        assert!(!host.left_override_active());
        assert!(host.right_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Session);

        host.toggle_right_session();
        assert!(!host.left_override_active());
        assert!(!host.right_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Chat);
        assert_eq!(
            host.slot(PanelPlacement::Right).history_len(),
            right_history
        );
        assert_eq!(host.layout_map(), before_map);
    }

    #[test]
    fn temporary_layers_never_reach_the_persisted_layout() {
        let mut host = three_edge_host();
        let map = host.layout_map();
        host.toggle_left_repos();
        host.toggle_right_session();
        host.toggle_focus_view();
        assert_eq!(host.layout_map(), map);

        let reloaded = SidePanelHost::with_layout(PanelPlacement::Left, &map);
        assert!(!reloaded.left_override_active());
        assert!(!reloaded.right_override_active());
        assert!(!reloaded.is_focus_view_active());
        assert_eq!(reloaded.panel_at(PanelPlacement::Left), SidePanelId::Files);
        assert_eq!(reloaded.panel_at(PanelPlacement::Right), SidePanelId::Chat);
        assert_eq!(
            reloaded.panel_at(PanelPlacement::Bottom),
            SidePanelId::Terminal
        );
        assert!(reloaded.is_visible_at(PanelPlacement::Left));
        assert!(!reloaded.is_visible_at(PanelPlacement::Right));
        assert!(!reloaded.is_visible_at(PanelPlacement::Bottom));
    }

    #[test]
    fn layout_mutations_settle_temporary_layers_first() {
        let mut host = three_edge_host();
        host.select_placement(PanelPlacement::Right);
        host.toggle_left_repos();
        host.toggle_right_session();
        assert!(host.left_override_active());
        assert!(host.right_override_active());

        host.dock(SidePanelId::Usage, PanelPlacement::Right);
        assert!(!host.left_override_active());
        assert!(!host.right_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
        assert_eq!(host.panel_at(PanelPlacement::Right), SidePanelId::Usage);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert!(host.is_visible_at(PanelPlacement::Right));

        host.toggle_focus_view();
        host.toggle_left_repos();
        assert!(!host.is_focus_view_active());
        assert!(host.left_override_active());
        host.toggle_focus_view();
        assert!(host.is_focus_view_active());
        host.dock(SidePanelId::Context, PanelPlacement::Left);
        assert!(!host.is_focus_view_active());
        assert!(!host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Context);
        assert!(host.is_visible_at(PanelPlacement::Right));
        assert!(host.is_visible_at(PanelPlacement::Bottom));
    }

    #[test]
    fn cycling_placement_settles_overrides_and_keeps_the_base_panel() {
        let mut host = three_edge_host();
        host.select_placement(PanelPlacement::Left);
        host.toggle_left_repos();
        assert!(host.left_override_active());

        let next = host.cycle_placement();
        assert_ne!(next, PanelPlacement::Left);
        assert!(!host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
    }

    #[test]
    fn visibility_and_selection_exit_focus_view_without_dropping_the_override() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Files, PanelPlacement::Left);
        host.select_placement(PanelPlacement::Right);
        host.toggle_left_repos();
        host.toggle_focus_view();
        assert!(host.is_focus_view_active());

        host.set_visible_at(PanelPlacement::Left, true);
        assert!(!host.is_focus_view_active());
        assert!(host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Repos);
        assert!(host.is_visible_at(PanelPlacement::Left));
        assert!(host.is_visible_at(PanelPlacement::Right));
        host.toggle_left_repos();
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);

        host.toggle_left_repos();
        host.toggle_focus_view();
        host.select_placement(PanelPlacement::Right);
        assert!(!host.is_focus_view_active());
        assert!(host.left_override_active());
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Repos);
        host.toggle_left_repos();
        assert_eq!(host.panel_at(PanelPlacement::Left), SidePanelId::Files);
    }
}
