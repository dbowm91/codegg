//! Pluggable side-panel host.
//!
//! This module introduces the pieces that make the region a *host*:
//!
//! * [`SidePanelId`] — the closed set of panels a host can show. Adding a
//!   panel is one enum variant plus one [`SidePanel`] impl; there is no
//!   per-panel `if` left in the render path.
//! * [`PanelSlot`] — one dockable edge of the frame. There is a slot per
//!   [`PanelPlacement`], so more than one edge can be showing a panel at
//!   once, and each remembers what it was showing before its current
//!   occupant arrived.
//! * [`SidePanelHost`] — which edge each panel is docked to, which edge the
//!   keyboard gestures act on, and whether that edge holds focus. Which
//!   panel is loaded is chosen by the manager box (`Shift+S`), which is a
//!   *dialog* rather than an overlay drawn inside the column — a box can
//!   show what it is about to change, which a 30-column overlay never could.
//!
//! Panel *state* is keyed by [`SidePanelId`], not by edge: one `ChatPanel`,
//! one `SessionPanel`. A slot only records which edge is showing which id.
//! That is what lets [`SidePanelHost::dock`] move a panel between edges
//! without losing its cursor, filter or scroll offset — and why a panel is
//! never loaded on two edges at once.
//!
//! ## Key ownership
//!
//! A focused panel owns *navigation*: arrows, `j`/`k`, paging, channel
//! switching and the panel's own verbs. It consumes every one of those, so a
//! stray `j` can never be read as a keystroke somewhere else.
//!
//! A focused panel does **not** own text. The chat panel is a viewer — it
//! renders messages and has no composer of its own — so a printable key and
//! `Enter` return [`PanelKey::PassThrough`] and land in the bottom composer.
//! That is safe now in a way it was not when this module was written: the
//! composer is the only input surface and it renders an explicit
//! `[BUILD]`/`[CHAT]` target badge, so what happens to the key is decided by
//! a value the user can see before they type, not by which widget happened to
//! be focused. The old rule ("a leak would submit an agent turn") is now a
//! rule about *displayed state* instead of a rule about swallowing keys.
//!
//! `PassThrough` is only legal for a panel that holds no draft of its own. A
//! panel with a text buffer must consume everything, or falling text would be
//! edited in one buffer while rendered in another.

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
/// `&mut Frame` to the host's `&mut Buffer`.
///
/// ratatui's `Frame` has no public constructor, so the widget is rendered into
/// an in-memory backend sized to the column and the result is copied out.
///
/// ## The host owns the chrome
///
/// The edge painted here is the panel's identity: the name, and the `●` that
/// marks which panel has the keyboard. It comes from [`chrome::PanelChrome`],
/// so a hosted panel indicates focus exactly as a bespoke one does — the title
/// string a caller passes no longer carries the focus decision. A widget that
/// then painted its own border over the same rect did not layer, it
/// overwrote — the title and the focus dot included. Hence
/// [`Component::render_in_panel`].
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
    // Rebuilt each frame: a cached terminal would let ratatui's diffing keep
    // cells a shrunken widget no longer paints. `TestBackend` cannot fail.
    let Some(mut terminal) = Terminal::new(TestBackend::new(area.width, area.height)).ok() else {
        return;
    };
    // Backdrop first: modal widgets paint text, not backgrounds — as modals
    // they relied on the dimmed overlay behind them. Untouched scratch cells
    // would otherwise copy out as terminal-default (transparent) cells over
    // the cleared column, which reads as missing styling.
    for cell in terminal.current_buffer_mut().content.iter_mut() {
        cell.set_bg(theme.background);
    }
    let _ = terminal.draw(|frame| {
        chrome::PanelChrome::new(label, focused, theme).draw(frame.area(), frame.buffer_mut());
        // The widget keeps the whole column, not the inset area: its own
        // `render_in_panel` is what positions the body inside the host's
        // edge, and handing it the inset would inset it twice.
        widget.render_in_panel(frame, frame.area(), theme);
    });

    // Copy the origin-based scratch into `buf` at `area`: intersecting with
    // `buf.area` painted the panel over the top-left corner.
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

/// Composer badge for the main agent buffer, shown when no panel owns the
/// keyboard.
///
/// A side panel is a *destination* the user can move into and out of; the main
/// transcript is one too, and it is the one they are in most of the time. It
/// gets a name for the same reason the panels do — the composer's badge has to
/// name every surface it can target, or it names none of them.
pub const MAIN_BUFFER_TITLE: &str = "LLM";

/// A direction the user can move in.
///
/// The four directions are **one gesture family with two meanings**, resolved
/// in a single place ([`crate::commands::panels::move_directionally`]):
/// a dockable box is open, so the direction moves that box into the panel;
/// otherwise the direction selects a pane. A box and its panel therefore
/// cannot disagree about what `L` means, which is the whole point of having
/// one seam instead of a per-surface rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelDirection {
    Left,
    Right,
    Up,
    Down,
}

impl PanelDirection {
    /// The vim letter that spells this gesture, e.g. `H` for left.
    ///
    /// Used in the messages that *explain* a direction — a refusal that names
    /// "left" when every other key in the UI names `Shift+H` teaches the user
    /// one vocabulary and then switches to another mid-error.
    pub fn gesture(self) -> &'static str {
        match self {
            Self::Left => "H",
            Self::Right => "L",
            Self::Up => "K",
            Self::Down => "J",
        }
    }

    /// How this direction is spelled in a key hint: `Shift+→/Shift+L`.
    ///
    /// Both accepted forms, because the arrow is the one every terminal
    /// reports with the modifier set, while the letter is what a vim hand
    /// reaches for. The letter is taken from [`gesture`](Self::gesture) so this
    /// cannot drift from the dispatcher that parses it.
    pub fn gesture_key(self) -> String {
        let arrow = match self {
            Self::Left => "←",
            Self::Right => "→",
            Self::Up => "↑",
            Self::Down => "↓",
        };
        format!("Shift+{arrow}/Shift+{}", self.gesture())
    }

    /// Prose for the same explanations ("no panel on the left yet").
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
/// Groundwork for more than one panel. The directionals already address panes
/// *by direction* — `Shift+H` means "the pane on my left" — so what was
/// missing was a way to say **which** pane the one existing host is currently
/// living in. Without that, every gesture silently assumed "right".
///
/// `Right` is the default and reproduces the layout that shipped first, so a
/// user who configures nothing sees no change at all.
///
/// The three placements are the ones the frame can honestly host today: a
/// left column, a right column, and a full-width row beneath the main input
/// box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelPlacement {
    /// The shipped default: a column beside the main buffer, on the right.
    #[default]
    Right,
    /// A column on the other side, so `Shift+H` is the gesture that enters
    /// the panel and `Shift+L` returns to the buffer.
    Left,
    /// A full-width row under the main input box, so `Shift+J` enters it and
    /// `Shift+K` returns to the buffer.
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

    /// The persisted spelling. Same rule as [`SidePanelId::config_key`]: user
    /// data, so it is written down rather than derived from a label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
            Self::Bottom => "bottom",
        }
    }

    /// Read a persisted placement, tolerating the word users reach for.
    ///
    /// Returns `None` for an unknown value so the caller falls back to the
    /// default rather than starting with no panel at all — a hand-edited
    /// typo in a preference is not worth refusing to boot over, matching how
    /// a bad panel hotkey drops one slot.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "right" => Some(Self::Right),
            "left" => Some(Self::Left),
            "bottom" | "down" => Some(Self::Bottom),
            _ => None,
        }
    }

    /// Position in [`Self::ALL`], which is also the slot-table index.
    ///
    /// Derived rather than hand-written so a variant added to `ALL` without
    /// an index arm fails to compile instead of silently aliasing another
    /// slot's state.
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

    /// The edge a directional gesture names, or `None` when it names none.
    ///
    /// The gesture is literal — `Shift+H` means the left column — rather than
    /// being reinterpreted through some selected edge's axis. That is the same
    /// rule every surface uses, so a box, the manager and the main buffer
    /// cannot disagree about what `H` means.
    ///
    /// `Up` names no edge. There is no top, and inventing one would let
    /// `Shift+K` silently mean "stay here" in one surface and "go somewhere
    /// else" in another.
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

    /// The gesture that moves the keyboard **back** to the main buffer.
    ///
    /// Exactly [`toward`](Self::toward) inverted, so the pair can never
    /// disagree about which key is the way out of a pane.
    pub fn away(self) -> PanelDirection {
        match self {
            Self::Right => PanelDirection::Left,
            Self::Left => PanelDirection::Right,
            Self::Bottom => PanelDirection::Up,
        }
    }

    /// How far `direction` walks the loaded panel types, or `None` when the
    /// direction runs *along* the placement axis.
    ///
    /// This is the whole reason placement and direction cannot be two
    /// independent lists: in a right-hand column `↑`/`↓` walk the panel list
    /// because `←`/`→` already have a job, and under a bottom row that swaps
    /// over. Deriving the answer from the placement keeps each direction doing
    /// the one thing that still changes something.
    pub fn cycle_step(self, direction: PanelDirection) -> Option<i8> {
        match (self, direction) {
            (Self::Right | Self::Left, PanelDirection::Up) => Some(-1),
            (Self::Right | Self::Left, PanelDirection::Down) => Some(1),
            (Self::Bottom, PanelDirection::Left) => Some(-1),
            (Self::Bottom, PanelDirection::Right) => Some(1),
            // Along the axis: the gesture means "enter the panel" or "return
            // to the buffer", and `move_directionally` has already answered it.
            _ => None,
        }
    }

    /// Whether the panel is a column beside the buffer rather than a row
    /// beneath it. The render path needs this to know which axis to split.
    pub fn is_column(self) -> bool {
        !matches!(self, Self::Bottom)
    }
}

/// Resolve a `Shift`-qualified directional gesture: `←/→/↑/↓`, or the vim
/// `H`/`J`/`K`/`L` twins.
///
/// One matcher, shared by every surface. A modal short-circuits key routing
/// before the binding map is consulted, so a box has to recognise the gesture
/// in its own key handler; the main buffer reaches the same actions *through*
/// that handler's `InputAction`. Sharing the matcher is what makes the box and
/// its panel one surface instead of two implementations that happen to agree
/// today.
///
/// Returns `None` for everything else, deliberately including bare arrows and
/// bare lowercase letters: those are within-surface navigation verbs and must
/// keep meaning that.
pub fn direction_of(key: KeyEvent) -> Option<PanelDirection> {
    // A chord is a different gesture. `Ctrl+L` selects a model; letting it
    // also move a pane would make one keystroke do two unrelated things.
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
        // Uppercase only: a terminal may report `Shift+L` as `Char('L')`
        // with or without SHIFT, but `Char('l')` is a bare `l` — a
        // within-surface vim verb, never the directional gesture.
        KeyCode::Char('H') => Some(PanelDirection::Left),
        KeyCode::Char('J') => Some(PanelDirection::Down),
        KeyCode::Char('K') => Some(PanelDirection::Up),
        KeyCode::Char('L') => Some(PanelDirection::Right),
        _ => None,
    }
}

/// Two disjoint mutable borrows into a slot table, by placement.
///
/// Written out rather than open-coded at each call site because getting the
/// index order backwards silently addresses the wrong slot — the move would
/// still typecheck and still swap *something*, which is exactly the kind of
/// bug that reads as "the gesture is just weird". Ordering the two first and
/// splitting only once removes the case where the branches disagree.
/// Two slots borrowed at once, named by their place in the slot table.
///
/// The fields are named rather than positional because the helper sorts its
/// arguments, so a tuple's meaning depends on the two indices rather than on
/// the call. One caller destructured the tuple as `(from, to)` and was right
/// only while the destination's index was the higher of the two: a move to an
/// edge **earlier** in the table (`Left`→`Right`, `Bottom`→`Right`,
/// `Bottom`→`Left`) read the destination as the origin, moved the
/// destination's panel into the origin, and then selected an edge that never
/// received the panel. Naming the fields makes that unreadable rather than
/// wrong.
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

/// One swappable side panel.
/// Adding a panel is an enum variant in [`SidePanelId`], an entry in
/// [`SidePanelId::ALL`], and one impl of this trait. Nothing else in the
/// render or key path needs to know it exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidePanelId {
    /// Session projection: goal, plan, todos, file changes, tool programs,
    /// agent runs, convergences. Delegates to [`SidebarWidget`], which owns
    /// its own logical-row focus model.
    Session,
    /// Project chat: browse, compose, edit, reply, redact, mark-read, page,
    /// and switch channels without leaving the side column.
    Chat,
    /// The interactive terminal, driven from the side column with the same
    /// Viewing/Focused split the box uses.
    Terminal,
    /// The project catalog, so a project can be switched without
    /// leaving the session or opening the whole Workspace view.
    Workspace,
    /// The keybinding reference. Hosts the same [`HelpDialog`] the box does,
    /// so a filter typed here behaves identically to one typed there.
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
    /// Every registered panel, in manager order.
    ///
    /// Order is *load-bearing* in two places and neither may drift:
    /// [`index`](Self::index) is derived from this list (so `↑`/`↓` walking
    /// and the manager's cursor agree), and `PanelManagerDialog` renders this
    /// list directly — there is no second registry to keep in sync.
    ///
    /// The bespoke panels lead, then every box that can dock into the
    /// column. Bespoke means "owns its own implementation" — see
    /// [`is_bespoke`](Self::is_bespoke), which is what `SidePanelHost` filters
    /// on. **A panel appears here only if selecting it does something**:
    /// either the box that fills it exists, or selecting it states the reason
    /// it cannot act.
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

    /// The composer's destination badge for this panel, e.g. `[CHAT]`.
    ///
    /// Distinct from [`label`](Self::label): that one is prose for the title
    /// bar, this one is the uppercase token the bottom input uses to answer
    /// "what does Enter send this to?". Every panel needs one — a destination
    /// the user cannot name is a destination they cannot trust.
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

    /// The stable config spelling of a panel, used for persisted `Ctrl+digit`
    /// hotkey bindings.
    ///
    /// These strings are user-visible: they are written into the user's
    /// global config and read back on a later run, so they are **not**
    /// derived from [`label`](Self::label) — rewording a title must not
    /// orphan an existing binding.
    ///
    /// `Session` keeps its original `sessions` spelling, and the `/sessions`
    /// box panel therefore takes `session_switcher` rather than colliding
    /// with it.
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
        // `sessions` has always meant the session projection and still does;
        // the `/sessions` box panel takes `session_switcher` instead. The
        // singular is accepted here because a hand-edited config reaches for
        // it, and it names the same surface.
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

    /// Whether this panel owns a live projection or a controller and so has
    /// its own `SidePanel` implementation, rather than being a box adopted at
    /// runtime.
    ///
    /// **One predicate, two consumers.** [`SidePanelHost::new`] filters this
    /// out of the hosted list, and the bespoke-or-hosted test reads the same
    /// function. When those were two separate `matches!` literals they drifted
    /// the moment a fifth bespoke panel was added: `Agents` kept its own
    /// `AgentsPanel` *and* got a hosted placeholder, so
    /// `hosted_panel_has_content` answered `Some(false)` for it and
    /// `materialize_hosted_panel` treated it as an unloaded box — calling
    /// `open_panel_box`, which calls `select_panel`, which calls
    /// `materialize_hosted_panel`. `/agents` recursed until the stack died.
    ///
    /// Adding a bespoke panel means adding it here and nothing else; the
    /// hosted list and the test both follow.
    pub fn is_bespoke(self) -> bool {
        matches!(
            self,
            Self::Session | Self::Chat | Self::Terminal | Self::Help
        )
    }

    /// Position in [`SidePanelId::ALL`].
    ///
    /// Derived by searching [`Self::ALL`] rather than hand-numbered. A
    /// hand-numbered match is a 32-arm match that silently disagrees with the
    /// list the moment a panel is inserted, and the disagreement is invisible:
    /// the manager cursor and the `↑`/`↓` walk would each be *self-consistent*
    /// and would simply select different panels.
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
/// This used to be an inference. `materialize_hosted_panel` called the arm,
/// then re-read `App::dock_target()` and guessed from the answer which of
/// three things had happened — and a fourth, the panel that had silently done
/// nothing, looked exactly like the first. The guess about which boxes were
/// mid-load lived in `matches!(id, Research | TaskView)` at the call site, so a
/// new panel arm could not state its own answer and had to be added to a list
/// somewhere else entirely.
///
/// Each arm of `open_panel_box` now returns one of these instead. That is the
/// whole point: **a panel that cannot be filled says so here**, next to the
/// work that could not do it, rather than leaving a caller to infer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelFill {
    /// A box whose content is already resolved is mounted, and it belongs to
    /// the panel that was asked for. Adopt it.
    Filled,
    /// A load started and **nothing is mounted yet**. Select the panel and
    /// show a progress state; the box arrives through its own completion path,
    /// which is where it has always docked.
    Loading,
    /// A box is mounted but its data has not arrived. Leave it live.
    StillLoading,
    /// A box was mounted, but it belongs to `other` rather than to the panel
    /// that was asked for. The box keeps the keyboard and names its own panel.
    OpenedAs(SidePanelId),
    /// The panel cannot act without something the manager cannot supply.
    ///
    /// The reason is a *why*, never a command to run: naming a `/` command
    /// here is what told the user to leave a panel that was already in place.
    /// The toast still says what to do — it is transient, and by the time the
    /// user looks at the column again it is gone.
    Cannot(&'static str),
    /// The panel owns its own live projection, so there was nothing to fill
    /// and no box to adopt.
    ///
    /// Unreachable from the manager, which returns before calling the arm for
    /// a panel that is not hosted. It exists because "nothing to do" and
    /// "could not act" are different answers and [`Cannot`] would have claimed
    /// the second.
    Bespoke,
}

/// Result of routing one key to the active panel.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelKey {
    /// The panel consumed the key and wants this intent applied by
    /// `App::process_msg`, which routes it into an existing command seam.
    Intent(TuiMsg),
    /// The panel consumed the key; it changed presentation only.
    Consumed,
    /// The panel does not own this key — it belongs to the composer.
    ///
    /// Only legal for a panel that holds no draft. See "Key ownership" in the
    /// module docs for why this is now safe where it was not before.
    PassThrough,
}

/// Read-only view of the frontend state a panel may render from, plus the
/// writable handles a panel legitimately needs (the session sidebar it
/// delegates to, and the chat state whose draft mirrors the composer).
///
/// Deliberately narrow: there is no `CoreClient` here, and no path or
/// locator the panel could turn into ambient project authority.
pub struct PanelCtx<'a> {
    pub theme: Arc<Theme>,
    /// Display-only clock for composing-lease expiry. No I/O.
    pub now_ms: i64,
    /// Session projection; the Session panel delegates its focus model here.
    pub session: &'a mut SidebarWidget,
    /// Shared chat projection — the same one `/chat` reads, never a second
    /// cache.
    pub chat: &'a mut ChatState,
    /// The interactive terminal controller — the same views, focus flags and
    /// VT state the `/terminal` box drives.
    ///
    /// Granted for the same reason `chat` is: a panel must be able to render
    /// the surface it hosts, and a second copy of the parser would disagree
    /// with the box about what is on screen. It holds no client and no
    /// locator, so it grants no authority — only presentation state.
    pub terminal: &'a mut crate::interactive_terminal::InteractiveTerminalController,
    /// Global vim setting, so a panel that lists mode-gated keys (Help)
    /// describes the mode actually in force.
    pub vim_mode: bool,
    /// The active keymap resolver, so the Help panel reflects the user's
    /// configured bindings rather than only the shipped static table.
    pub keymap: Option<&'a crate::editor_keymap::EditorKeymap>,
    /// Project the chat panel is bound to, if any. Resolved by the command
    /// layer from the active tab or the Workspace selection; a panel never
    /// picks a project itself.
    pub chat_project: Option<&'a str>,
    /// Region the host was given this frame, for viewport-sized paging.
    pub area: Rect,
    /// Whether the host currently holds keyboard focus.
    pub focused: bool,
    /// The main composer's real input mode.
    ///
    /// The key resolver is invoked for panel keys in the panel's own mode,
    /// not the app's, so without this the host cannot tell a `Shift+H` meant
    /// as "type a capital H while composing" from one meant as "move focus".
    /// `DirectionLeft`/`DirectionRight`/… are Normal-mode gestures by
    /// contract, and this is what enforces that even while a panel is focused.
    pub input_mode: crate::input::InputMode,
    /// Whether the terminal caret's blink is in its visible phase this frame.
    ///
    /// Granted from the one frame clock
    /// ([`spinner::cursor_blink_visible_now`](crate::components::spinner::cursor_blink_visible_now))
    /// rather than read inside the panel, for the same reason `now_ms` is:
    /// the host owns time, the panel owns presentation. It also makes the
    /// phase *pinnable* — a test can render both phases of the blink without
    /// racing the clock, where a panel that called the seam itself could only
    /// be asserted by sampling it.
    ///
    /// Presentation only, like everything else in this context: reporting a
    /// phase may not move the keyboard.
    pub caret_blink_on: bool,
}

/// A swappable side panel. See [`SidePanelId`] for the extension procedure.
/// Read-only context for [`SidePanel::composer_hints`].
///
/// Deliberately narrower than [`PanelCtx`]: a hint is display-only, and
/// taking the full panel context would force the caller to hand out
/// `&mut` borrows of the sidebar and chat state just to read a string. The
/// narrow shape also makes the seam cheap enough to call during render.
#[derive(Debug, Clone, Copy)]
pub struct PanelHints<'a> {
    /// Whether the panel currently owns the keyboard.
    ///
    /// Real focus state, not a hardcoded `true`. A panel that will describe
    /// verbs which are *not* currently live has to be able to tell that, and
    /// hardcoding the flag made every panel's unfocused branch dead code.
    pub focused: bool,
    /// Which edge this panel is docked to.
    ///
    /// The gesture that hands the keyboard to a panel depends on it —
    /// `Shift+→` for a right column, `Shift+←` for a left one, `Shift+↓` for
    /// the bottom row — so a hint naming "press this to go in" cannot be
    /// written without it. Passing the placement rather than a finished string
    /// keeps the wording in the panel and the meaning in the geometry.
    pub placement: PanelPlacement,
    /// Daemon project id the chat panel is bound to, if any.
    pub chat_project: Option<&'a str>,
    /// The app's current mode.
    ///
    /// A panel whose Insert means something other than "type into the composer"
    /// has to say so on the hint line, or the user is reading a mode they are
    /// not actually in.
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

    /// Whether this panel claims the host's directional gesture
    /// (`Shift`+arrows, `H`/`J`/`K`/`L`).
    ///
    /// The host answers the directions before consulting the panel, because
    /// they are the only way out of a focused panel. That is right for a
    /// *viewer* and wrong for a surface with the keyboard: the Terminal panel
    /// in INS mode is a live PTY, and the app's `InputMode` is still `Normal`
    /// there, so a `Normal`-mode gate alone let an uppercase `H`/`J`/`K`/`L`
    /// be read as "move the panel" instead of a character the user typed. In a
    /// shell those are ordinary letters, so a command containing one lost the
    /// character and the column moved out from under the user.
    ///
    /// Takes `ctx` for the same reason [`Self::owns_exit_key`] does: the answer
    /// depends on controller state the panel does not own.
    fn claims_panel_directions(&self, _ctx: &PanelCtx<'_>) -> bool {
        true
    }

    /// Whether the panel claims the host's exit key (`Shift+Q`) before the
    /// host drops focus.
    ///
    /// A panel with an input mode uses the key to leave that mode — keeping
    /// its buffer — instead. The host drops focus only once the panel
    /// declines.
    ///
    /// Takes `ctx` because the claim can depend on state the panel does not
    /// own: the Terminal panel claims the key only while its PTY view is
    /// focused, which lives on the controller rather than on the panel.
    fn owns_exit_key(&self, _key: KeyEvent, _ctx: &PanelCtx<'_>) -> bool {
        false
    }

    /// Whether this panel wants the keyboard in **Insert** mode.
    ///
    /// A panel that fronts something other than itself — a live PTY — needs
    /// the opposite: Insert must reach the process, or a user who docked the
    /// terminal with `Shift+L` and typed got their keystrokes into a composer
    /// they could not see. Opting in here is what makes "INS types into the
    /// terminal" true on both surfaces.
    ///
    /// Only the *focused* panel is ever asked, so this cannot be used to take
    /// keys from an unrelated surface.
    fn claims_insert_keys(&self, _ctx: &PanelCtx<'_>) -> bool {
        false
    }

    /// Whether this panel inserts a bare space as text right now.
    ///
    /// A panel with an open filter or input field keeps its space character;
    /// every other focused panel lets `space` toggle the contextual space menu.
    fn claims_space_text(&self, _ctx: &PanelCtx<'_>) -> bool {
        false
    }

    /// The keys that apply to *this* panel, rendered on the shared hint line
    /// directly above the composer while it holds the keyboard.
    ///
    /// This is the generalisation seam. A panel declares the verbs it owns
    /// and the user reads them next to the input they modify, instead of
    /// every surface growing its own footer — and adding the next panel is
    /// still one enum variant, one `SidePanelId::ALL` entry, and one impl.
    /// `None` means "no hints"; the default keeps an existing panel's
    /// behavior unchanged.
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
/// The composer is the single input surface for both destinations, so the
/// only thing standing between "I meant this for the agent" and "I sent my
/// prompt to the team chat" is whether the user can see which one is armed.
/// This is a *derived* value rather than stored state: the panel host
/// already knows which panel is active and whether it holds the keyboard,
/// and a second copy of that fact could drift out of sync with the badge
/// that is supposed to be reporting it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputTarget {
    /// The agent session. The default, and what the composer targets
    /// whenever no panel owns the keyboard.
    #[default]
    Build,
    /// The project chat. Armed only while the Chat panel itself holds
    /// focus, so moving focus away re-arms Build automatically.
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

/// Number of dockable edges — one slot per [`PanelPlacement`].
///
/// A named constant rather than `PanelPlacement::ALL.len()` so the slot table
/// is a fixed-size array that cannot be resized by a variant added for a
/// different reason, and so a mismatch between the table and the enum is a
/// compile error at the type level instead of a panic at runtime.
pub const PANEL_SLOT_COUNT: usize = 3;

/// How many panels a side remembers before dropping the oldest.
/// Bounded because this is a *convenience* memory, not an undo stack: the
/// only thing it is ever asked for is "what was here before the thing that
/// just left", so one entry deep already answers every real case. Two spare
/// entries cover a user bouncing a panel between two edges. The cap is what
/// stops a long session of docking from growing the host without limit.
pub const PANEL_HISTORY_DEPTH: usize = 3;

/// What an edge was showing, at a moment in the past.
///
/// Visibility is part of the remembered state, not an afterthought. An edge
/// the user had already collapsed with `Ctrl+B` must come back *collapsed*
/// when its panel is moved away — restoring it expanded would pop a column
/// back onto the frame the user had deliberately closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SlotState {
    panel: SidePanelId,
    visible: bool,
}

/// One dockable edge of the frame: what it shows now, and what it showed
/// before.
///
/// The history is what makes swapping sides feel like moving a panel rather
/// than deleting one. When a panel leaves an edge — because the user pushed it
/// to the other side — that edge restores the state it was showing, so the
/// thing they displaced comes back instead of the column going blank. An edge
/// whose history is empty restores to *collapsed*, which is the honest
/// answer: nothing was there before, so there is nothing to bring back.
///
/// Deliberately a value type with no back-reference to the host. Restoring a
/// panel cannot run a load or touch a client — it puts an already-constructed
/// panel back on screen — so this stays plain data and the whole swap stays
/// testable without an `App`.
#[derive(Debug, Clone)]
pub struct PanelSlot {
    /// The panel this edge is showing.
    panel: SidePanelId,
    /// Whether the edge is collapsed (`Ctrl+B`).
    ///
    /// Per-slot rather than one global flag because the whole point of
    /// swapping is that the two edges end up in *different* states: the panel
    /// that moved is up, and the edge it left is collapsed again. A shared flag
    /// would collapse both or neither.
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

    /// Put `panel` on this edge, remembering what it displaced.
    ///
    /// Selecting the panel already showing is a no-op rather than a
    /// self-push: re-selecting the current panel would fill the history with
    /// the panel it is supposed to be restoring, so the next swap would bring
    /// back what never left.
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
        // Occupying always reveals: a panel cannot be selected into a
        // collapsed edge, or `Enter` in the manager would look like a no-op.
        self.visible = true;
    }

    /// Put `panel` here without revealing it. `occupy` cannot restore: it
    /// reveals and records the default as history, which a swap would revive.
    pub fn restore(&mut self, panel: SidePanelId) {
        self.panel = panel;
        self.history.clear();
    }

    /// Move whatever is here to `target`, leaving this edge restored.
    ///
    /// Returns the panel that left, so the caller can hand it to the other
    /// edge. This is the swap primitive: the panel is *moved*, never copied,
    /// so it cannot end up loaded in two places at once.
    ///
    /// The vacated edge puts back the state it was in — panel *and*
    /// collapsed-ness — or collapses when it never had one, which is the case
    /// a user reaches by docking into a column they had previously emptied
    /// with `Ctrl+B`.
    pub fn release_to(&mut self, target: &mut PanelSlot) -> SidePanelId {
        let leaving = self.panel;
        match self.history.pop_back() {
            Some(previous) => {
                self.panel = previous.panel;
                self.visible = previous.visible;
            }
            None => {
                // Nothing was here before, so "restoring" means going back to
                // the collapsed state this edge was in before the first dock.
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
    /// One slot per placement, indexed by [`PanelPlacement::index`].
    ///
    /// The panel *state* below (session, chat, terminal, …) is still shared
    /// and keyed by [`SidePanelId`]; the slots only record which edge is
    /// showing which panel. That split is what lets a panel move between
    /// edges — the state travels with the id rather than living in the edge.
    slots: [PanelSlot; PANEL_SLOT_COUNT],
    /// Which edge the keyboard-facing API (`active`, `placement`, `Ctrl+B`)
    /// speaks for.
    selected: PanelPlacement,
    focused: bool,
    /// Whether yazi-style resize mode is armed (`Ctrl+N`).
    ///
    /// Host state rather than `App` state because the *subject* of a resize is
    /// "whatever surface has the keyboard", and only the host knows that: a
    /// panel takes the keyboard through [`Self::focus`], the main buffer takes
    /// it through [`Self::blur`], and the two mean opposite resizes.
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
    /// Every box-derived panel, in [`SidePanelId::ALL`] order from index 4 on.
    ///
    /// A `Vec` rather than 28 named fields: these panels share one
    /// implementation ([`hosted::HostPanel`]), so a field per panel would be
    /// 28 declarations that all say the same thing. Ordering is not relied on
    /// — lookup is by [`SidePanelId`] — but keeping it parallel to `ALL`
    /// makes a debugger dump of the host readable in registry order.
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

    /// A host whose selected edge is `placement`.
    ///
    /// The startup path uses this rather than `new()` plus `select_placement`
    /// because the placement is restored from config while the `App` struct
    /// literal is still being built — there is no moment where a half-built
    /// host could paint the wrong edge.
    pub fn with_placement(placement: PanelPlacement) -> Self {
        let mut host = Self::new();
        // Point the frame and the gestures at the *same* edge. Repointing
        // only `selected` left the shipped edge visible: the column on screen
        // kept drawing Right while every selection occupied the collapsed
        // configured edge, so the first panel a user opened appeared in a
        // second column beside the session panel instead of replacing it.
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

    /// Show Repos on the left edge, or restore the left edge's prior state.
    ///
    /// During focus view the first press restores the hidden layout and shows
    /// Repos, keeping an existing override active; a second press restores the
    /// pre-override left state.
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

    /// Point the gestures at `placement`.
    ///
    /// Deliberately does not move the keyboard or change what is loaded:
    /// choosing which edge you are driving is not a request to enter it, and
    /// is emphatically not a request to re-select the panel it holds.
    pub fn select_placement(&mut self, placement: PanelPlacement) {
        self.exit_focus_view();
        self.selected = placement;
        // Focus is a property of the panel you are *in*, so pointing the
        // gestures elsewhere hands it back rather than leaving a highlight on
        // an edge the user has walked away from.
        self.focused = false;
    }

    /// Step the selected edge to the next placement, returning the new one.
    pub fn cycle_placement(&mut self) -> PanelPlacement {
        self.settle_temporary_layout();
        let next = self.selected.next();
        self.selected = next;
        next
    }

    /// Show `id` on `placement`, and remember what that edge was showing.
    ///
    /// This is a *swap* when the panel currently lives somewhere else: it is
    /// moved rather than copied, so the edge it leaves restores its own
    /// previous panel (or collapses, if it never had one) instead of going
    /// blank. See [`PanelSlot::release_to`].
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
            // Borrow both slots at once, so the move is a single operation
            // rather than two steps a reader could interleave wrongly. The
            // pair is named by table position, so which borrow is the origin
            // is decided here and not by the order the helper happened to
            // receive or return.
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

    /// Whether a hosted panel currently has a real box adopted into it, as
    /// opposed to the placeholder it shows when nothing has been docked.
    ///
    /// `None` for the bespoke panels, which are not hosted (`is_bespoke`). Exposed so a
    /// test can observe adoption without reaching through a private field.
    pub fn hosted_panel_has_content(&self, id: SidePanelId) -> Option<bool> {
        self.hosted
            .iter()
            .find(|panel| panel.id() == id)
            .map(hosted::HostPanel::has_content)
    }

    /// Whether `id`'s placeholder is still reporting a load in flight.
    ///
    /// A completion path reads this to decide whether the panel is *waiting*
    /// for the answer it is delivering. A panel that was never asked, or that
    /// already holds a box, must not have its state rewritten by an unrelated
    /// answer.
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

    /// Record what happened when the command layer last tried to fill `id`.
    ///
    /// The placeholder is how a panel admits that it did nothing, so the layer
    /// that just tried has to be the one saying what it did. A no-op for the
    /// bespoke panels, which are not hosted and never show a placeholder.
    pub fn set_placeholder_state(&mut self, id: SidePanelId, state: hosted::PlaceholderState) {
        if let Some(panel) = self.hosted_mut(id) {
            panel.set_placeholder_state(state);
        }
    }

    /// Drop the adopted box of a hosted panel, leaving its placeholder.
    ///
    /// Used when leaving a read-only diff surface: the next selection must
    /// not resurrect the previous diff before its own read lands.
    pub fn clear_hosted_panel(&mut self, id: SidePanelId) {
        if let Some(panel) = self.hosted_mut(id) {
            panel.reset();
        }
    }

    /// Hand a just-unmounted box to the panel that can hold it.
    ///
    /// This is what makes docking a *move* rather than a copy: the component
    /// [`FocusManager::pop`] returned is the very one the box was painting, so
    /// the panel starts with the same filter, cursor, scroll offset and
    /// selection. Returns `false` for a panel that is not hosted (the
    /// bespoke ones), which is a programming error rather than a runtime
    /// condition — those panels have their own dock paths.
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

    /// Mutate the component a hosted panel owns, when it is of type `T`.
    ///
    /// The seam the frame pass needs to reach a **docked** box: a docked box
    /// is owned by this host, not by the focus manager.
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

    /// Where the composer sends while this host owns the state.
    ///
    /// Only the Chat panel redirects delivery; every other panel leaves the
    /// composer aimed at the agent session, so focusing Session cannot
    /// silently retarget a half-typed prompt.
    pub fn input_target(&self) -> InputTarget {
        if self.is_focused() && self.active() == SidePanelId::Chat {
            InputTarget::Chat
        } else {
            InputTarget::Build
        }
    }

    /// Badge title for whatever currently owns the composer.
    ///
    /// Derived from the same focus state as [`input_target`](Self::input_target)
    /// rather than stored, so the badge cannot drift from the surface it is
    /// reporting. Note this is *narrower* than the delivery target: selecting
    /// the Session panel still delivers to the agent, but the badge reads
    /// `[SESSIONS]` because that is the panel the keyboard is now in — the
    /// user needs to know which panel they are driving, and both facts are
    /// true at once.
    pub fn destination_title(&self) -> &'static str {
        if self.is_focused() {
            self.active().title()
        } else {
            MAIN_BUFFER_TITLE
        }
    }

    /// Selected-message index of the chat panel.
    ///
    /// Exposed so a caller can describe chat position (and so the parity
    /// tests can observe the cursor without reaching through a private
    /// panel field). Meaningless while the chat panel is not the active one.
    pub fn chat_cursor(&self) -> usize {
        self.chat.cursor()
    }

    /// The contextual space-menu hints for the active panel.
    ///
    /// The composer is aimed at the agent session whenever no panel has
    /// focus, so a panel whose verbs are only live *with* the keyboard has
    /// nothing to say then — `None` is the correct answer for the session,
    /// chat, help, agents and terminal surfaces.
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
        // Read-only dispatch: a hint must not require an exclusive borrow of
        // the panel, or the menu provider could not ask for it during render.
        //
        // Asked whether or not this panel is focused, on purpose, and the two
        // answers differ by *kind* rather than by accident:
        //
        // - A **hosted** panel is a box the user adopted. Its verbs are
        //   undiscoverable any other way — the `/files` keymap exists only in
        //   this line — so an unfocused hosted panel advertises itself and the
        //   gesture that enters it. Those verbs are inert without the keyboard,
        //   and the line says so (`"/shift+→ in"` leads, `back` does not
        //   appear).
        // - A **bespoke** panel holds a live projection the user can already
        //   see and whose chrome names it, so an unfocused one declines and
        //   its hints are absent entirely.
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
        // The panel's **exit** is `Shift+Q`, and the panel's own verbs never
        // mention it: they say what the panel *does*, not how the user leaves
        // it. `Esc` used to be that answer and it no longer is — it is the
        // mode switch — so a reader who presses it to get out stays put, and a
        // row that does not say otherwise is a trap.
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

    /// Chat panel's composer buffer, so a keystroke can mirror it into the
    /// shared per-project draft.
    pub fn chat_panel_mut(&mut self) -> &mut chat::ChatPanel {
        &mut self.chat
    }

    /// Drop the chat panel's per-view state.
    ///
    /// Called when the chat projection is cleared (revocation, project
    /// switch) so the composer buffer cannot survive the data it was
    /// composed against.
    pub fn reset_chat_panel(&mut self) {
        self.chat = chat::ChatPanel::default();
    }

    /// The terminal panel, so the command layer can point it at a handle and
    /// learn when that handle goes away. Panels stay free of app access; this
    /// is the same narrow grant the chat panel already has.
    pub fn terminal_panel_mut(&mut self) -> &mut terminal::TerminalPanel {
        &mut self.terminal
    }

    /// The help panel, so parity tests can read the filter and mode the panel
    /// is showing without having to drive a render.
    pub fn help_panel(&self) -> &help::HelpPanel {
        &self.help
    }

    /// The handle the terminal panel is showing, if any. Used to resolve
    /// "whichever terminal the user is looking at" for a command that takes
    /// an optional handle.
    pub fn terminal_handle(&self) -> Option<&str> {
        self.terminal.handle()
    }

    /// The terminal handle shown by the panel docked at `placement`.
    ///
    /// Placement-scoped rather than global because a mouse event names the
    /// column it landed in. The Session panel is not a terminal and answers
    /// `None`, which is what keeps a wheel over it on its own scroll path.
    pub fn terminal_handle_at(&self, placement: PanelPlacement) -> Option<&str> {
        if self.panel_at(placement) != SidePanelId::Terminal {
            return None;
        }
        self.terminal.handle()
    }

    /// Adopt `handle` in the terminal panel. Called after a terminal is
    /// created or attached so docking `/terminal` shows something.
    pub fn show_terminal(&mut self, handle: Option<&str>) {
        self.terminal.show(handle);
    }

    /// The terminal the panel is *currently showing*, if that panel is docked
    /// and visible on screen.
    ///
    /// Visibility is part of the answer on purpose. A terminal adopted by a
    /// panel that is collapsed, swapped out for another panel, or moved off
    /// the edge is not on anyone's screen, so nothing it produces is worth a
    /// read; treating "adopted" as "mounted" is how a background terminal ends
    /// up polling forever for nobody.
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

    /// True when the active panel has nothing to show. Focus is refused
    /// rather than stranding keys in a panel that cannot act on them.
    fn panel_is_empty(&self) -> bool {
        match self.active() {
            SidePanelId::Session => false,
            SidePanelId::Chat => self.chat.is_unbound(),
            // The terminal panel is always actionable: `i` takes the keyboard
            // of a terminal that exists, or starts a shell when there is
            // none, so refusing focus would only strand the keyboard on the
            // one surface that can fix it. The rule matches that argument:
            // an empty terminal is focusable, and the `i` it then receives is
            // what fills it.
            SidePanelId::Terminal => false,
            // Help always has rows, so it can always take focus.
            SidePanelId::Help => false,
            // The agents panel is never "empty": even with no agents loaded
            // it can create one, and `n` is the action that fills it. The
            // Terminal precedent applies — a surface that can act must be
            // reachable, or the key that would fix it never arrives.
            SidePanelId::Agents => false,
            // A hosted panel with nothing adopted into it is empty, and
            // refusing focus is what leaves the keyboard in the composer —
            // where the user can immediately type the `/` command that fills
            // it. Taking focus instead would hand every key to a widget that
            // has no verbs, which is the dead end the rule exists to avoid.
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

    /// Read-only twin of [`Self::panel`].
    ///
    /// Queries that only *ask* a panel something must not need exclusive
    /// access to it: `claims_insert_keys` is consulted on the hot key path
    /// while a `PanelCtx` holds the other borrows, and taking `&mut` here would
    /// force every such query to be sequenced around unrelated state.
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

    /// Panel *state* is keyed by [`SidePanelId`] rather than by edge, which is
    /// what lets a panel move between edges without losing its cursor, filter
    /// or scroll offset: the state travels with the id, and the slot only
    /// records which edge is showing which id.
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

    /// Switch to `id`. The previous panel is deactivated and the new one
    /// activated; focus follows only if it already had it, so selecting a
    /// panel from an unfocused state does not silently capture the composer.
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
        // Goes through the slot so the panel this edge was showing is
        // remembered: selecting a different panel here is the same act as
        // docking one, and the panel that was displaced must come back if
        // this edge is later vacated by a swap.
        self.slot_mut(self.selected).occupy(id);
        // Activate *before* asking whether the panel is empty. A panel that
        // adopts its content on activation — the Terminal panel adopts the
        // controller's active handle — would otherwise be judged empty for
        // exactly one frame, refuse focus, and the first `/terminal` dock
        // would land unfocused.
        self.panel().on_activate(ctx);
        // A panel that still cannot act (chat with no bound project, no
        // terminal yet) must not appear to hold focus.
        if self.panel_is_empty() {
            self.focused = false;
        }
    }

    /// Step `delta` panels, wrapping. Selecting from an unfocused host
    /// leaves it unfocused; `Shift+S` or a focus action drives focus
    /// explicitly.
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

    /// Take keyboard focus. Returns `false` when the active panel cannot
    /// act, leaving focus with the composer.
    pub fn focus(&mut self) -> bool {
        self.exit_focus_view();
        if self.panel_is_empty() {
            self.focused = false;
            return false;
        }
        self.focused = true;
        true
    }

    /// Point the gestures at `placement` *and* take the keyboard, which is
    /// what a click on that column means.
    ///
    /// One step rather than `select_placement` followed by `focus`, because
    /// `select_placement` deliberately hands focus back — doing that and then
    /// re-taking it here is the same operation written twice, and the two can
    /// drift. Refuses when the placement holds no panel, so a click in a gap
    /// between columns leaves the keyboard where it was.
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

    /// Which surface a resize key acts on.
    ///
    /// The focused panel when the keyboard is in one, otherwise the main
    /// buffer — which is the whole reason the mode lives here: a chat column
    /// and the transcript beside it share a border, and `h` has to mean the
    /// opposite thing on each side of it.
    pub fn resize_subject(&self) -> crate::panel_resize::ResizeSubject {
        use crate::panel_resize::ResizeSubject;
        if self.focused && self.is_visible_at(self.selected) {
            ResizeSubject::Panel(self.selected)
        } else {
            ResizeSubject::Main
        }
    }

    /// Every edge currently showing a panel, in [`PanelPlacement::ALL`] order.
    ///
    /// The same list the render path derives, read from one place so a resize
    /// can never reason about a border that is not actually on screen.
    pub fn occupied_placements(&self) -> Vec<PanelPlacement> {
        PanelPlacement::ALL
            .iter()
            .copied()
            .filter(|placement| self.is_visible_at(*placement))
            .collect()
    }

    /// Whether the focused panel takes the keyboard in Insert mode.
    ///
    /// See [`SidePanel::claims_insert_keys`]. The answer is *scoped to Insert*,
    /// so the host keeps its ordinary Normal-mode contract for every panel that
    /// has not opted in.
    pub fn claims_insert_keys(&self, ctx: &mut PanelCtx<'_>) -> bool {
        self.focused && self.panel_ref().claims_insert_keys(ctx)
    }

    /// Whether the focused panel inserts a bare space as text right now.
    ///
    /// See [`SidePanel::claims_space_text`]. Only a focused panel is asked,
    /// so a background panel cannot claim a key it does not own.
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
        // `Ctrl+B` hides the column this panel lives in, so it is the only
        // key that must work *from* inside a focused panel. Answering it here
        // is what stops the toggle from working exactly once: the first
        // press focuses a panel, and because a focused panel consumes every
        // key, the second press was swallowed by the panel that press had
        // just focused — leaving the column stuck open and the keyboard
        // stranded. The intent is routed through `App::process_msg` so the
        // toggle has exactly one implementation.
        if action == Some(InputAction::ToggleSidebar) {
            return Some(PanelKey::Intent(TuiMsg::ToggleSidebar));
        }
        // The directions are answered here, before the panel, for the same
        // reason: they are the only way out of a focused panel, and a panel
        // that swallowed them would trap the keyboard. Answered as
        // `MoveDirection` rather than as a resolved focus change so the
        // contextual dispatcher still sees the whole picture — including the
        // fact that no box is open, which is what makes this a pane move.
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
        // `Shift+Q` is the panel exit and is handled by the host so it does
        // not have to be special-cased per panel. The panel gets first
        // refusal: a panel that owns the key itself answers it.
        if is_exit_key(key) && ctx.input_mode == crate::input::InputMode::Normal {
            if self.panel().owns_exit_key(key, ctx) {
                // The panel answered the key itself, so its intent has to
                // reach the caller. Discarding it here and returning a bare
                // `Consumed` meant a panel could claim the key and emit
                // `TerminalPanelBlur` into nothing: focus stayed on the PTY,
                // the host looked like it had handled the key, and there was no
                // exit left. Returning the panel's own answer keeps the
                // first-refusal contract and the effect.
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

    /// Paint the panel docked to `placement`.
    ///
    /// Takes the edge explicitly rather than reading the selected one, so the
    /// render path can paint every occupied column in one pass without
    /// re-pointing the app's idea of "the" panel as a side effect. Focus is
    /// answered per-edge for the same reason: the focused edge is the selected
    /// one *and* still up.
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

/// Whether a key is the host-level exit that returns focus to the composer.
///
/// `Shift+Q`, and nothing else. `Esc` is the **mode** switch — Insert to
/// Normal, and back out of a filter — so it must not take the keyboard away
/// from a panel the user is working in: a panel that owns a text field needs
/// `Esc` to leave that field, and a panel that owns a live PTY needs `Esc` to
/// reach the terminal. `q` is the program's quit key, and a quit key that
/// also meant "leave this panel" was two meanings for one press.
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

    // The directional matcher itself is exercised end-to-end in
    // `crates/codegg-tui/tests/tui_render/tui_panel_docking.inc`; what matters *here* is that the registry
    // stays internally consistent.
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

    // ------------------------------------------------------------ placements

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

    /// `away` is the way *out*. If it ever stopped being the exact inverse of
    /// `toward`, a panel would have no gesture that returns to the composer
    /// and the keyboard would be stranded in it.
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

    /// The column placements keep `↑`/`↓` walking the panel list — the
    /// behavior that shipped — and only the bottom row swaps the axis.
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

    /// A persisted spelling is user data: it is written to disk and read back
    /// next run, so every placement needs a round trip. A variant that forgot
    /// one would silently reset to the default layout on the next launch.
    /// A configured placement is the edge the frame shows.
    ///
    /// The host used to keep the shipped edge visible while pointing
    /// `selected` at the configured one, so the column on screen and the
    /// column every selection occupied were different edges. Opening a panel
    /// then produced a second column rather than replacing the visible one.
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
        // Tolerant of what a user would actually type and of stray casing.
        assert_eq!(
            PanelPlacement::parse("  Bottom "),
            Some(PanelPlacement::Bottom)
        );
        assert_eq!(PanelPlacement::parse("DOWN"), Some(PanelPlacement::Bottom));
        // A typo drops the preference rather than refusing to boot.
        assert_eq!(PanelPlacement::parse("sideways"), None);
    }

    /// Cycling must cover every placement and return home, or `p` would
    /// strand the user on a layout they cannot leave.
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

    /// The default is the layout that shipped first, so a user with no stored
    /// preference sees no change at all.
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

    // ------------------------------------------------------------ the swap

    /// The whole point of the slot history: pushing a panel to another edge
    /// must not cost the edge it left whatever it was showing.
    #[test]
    fn a_moved_panel_restores_what_the_edge_it_left_was_showing() {
        let mut host = SidePanelHost::new();
        host.dock(SidePanelId::Chat, PanelPlacement::Right);
        // `Session` was on the right before `Chat` displaced it.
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

    /// The direction the slot table gets wrong when its borrows are named by
    /// argument order rather than by position: a move to an edge **earlier**
    /// in the table.
    ///
    /// [`PanelPlacement::index`] orders `Right` 0, `Left` 1, `Bottom` 2, and
    /// [`two_slots_mut`] returns its pair sorted by that index. Reading the
    /// pair as `(from, to)` therefore moves the *destination* into the
    /// origin, so the panel the gesture named disappears and the edge the
    /// host then selects never received it. Every existing swap test moves to
    /// a later edge (`Right`→`Left`, `Right`→`Bottom`, `Left`→`Bottom`),
    /// which is the direction that happened to read correctly.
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

        // The same index direction from the other edge: Left is 1, Right is 0.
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

    /// The user's own scenario: an edge that was collapsed before the panel
    /// arrived has nothing to restore, so it goes back to collapsed rather
    /// than to an arbitrary default panel.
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

    /// A panel is *moved*, never copied. Two edges showing the same panel id
    /// would mean one widget state rendered twice, which is how a chat panel
    /// ends up drawing the same selection into two columns.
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

    /// Re-docking a panel to the edge it is already on must not push itself
    /// onto that edge's history: the next swap would then "restore" a panel
    /// that never left.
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

    /// The history is a convenience memory, not an undo stack, so it must
    /// not grow without bound in a long session.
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

    /// Collapsing is per-edge. It has to be: the entire swap experience is
    /// that the edge a panel left and the edge it arrived at can be in
    /// different states at the same time.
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

    /// A fresh frame is still the single right-hand column that shipped,
    /// even though the host now carries slots for three edges.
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

    /// Every panel must be nameable on disk and describable in the manager.
    ///
    /// `config_key` is what a persisted `Ctrl+digit` binding is stored under, and
    /// `label`/`hint` are what the manager row reads. A variant that forgets
    /// them is reachable but cannot be bound or identified.
    ///
    /// It does not any more: a panel describes its *state*, and the only
    /// consumer of a per-panel command string was the copy that told the user
    /// to go and run it.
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

    /// Persisted hotkey spellings are user data: two panels sharing one
    /// means a binding silently retargets on reload.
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

    /// The hosted bridge paints into the column, not the screen corner, and
    /// fills the theme backdrop behind widgets that paint text only.
    #[test]
    fn render_hosted_paints_at_the_column_with_a_backdrop() {
        use crate::components::component::{Component, DialogType};

        /// A widget that paints nothing: as a modal it relied on the dimmed
        /// overlay behind it, so every interior cell must come from the bridge.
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

        // Nothing outside the column is touched. The old copy loop
        // intersected the scratch with the screen buffer, which painted the
        // panel over the top-left corner of the main view.
        for y in 0..30 {
            for x in 0..100 {
                if x >= 70 && (5..25).contains(&y) {
                    continue;
                }
                let cell = buf.cell((x, y)).expect("in bounds");
                assert_eq!(cell.symbol(), "X", "stray paint at ({x}, {y})");
            }
        }
        // The border lands at the column's top-left, not the screen's.
        assert_eq!(buf.cell((70, 5)).expect("in bounds").symbol(), "┌");
        // Untouched interior cells carry the theme backdrop, not the
        // terminal default showing through as transparency.
        let interior = buf.cell((75, 10)).expect("in bounds");
        assert_eq!(interior.bg, theme.background);
    }

    /// Titles are the composer's destination badge. Two panels sharing one
    /// makes `[X]` ambiguous about which surface has the keyboard.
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

    /// The hosted adapter is the implementation for every box-derived panel,
    /// so the host must have constructed one for each of them. A panel in
    /// `ALL` with no backing `HostPanel` would make `panel()` panic the first
    /// time it is selected.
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

    /// The invariant `materialize_hosted_panel` actually branches on.
    ///
    /// It proceeds only for `Some(false)` — a hosted panel with no box adopted
    /// yet — and its first move is to `open_panel_box`, which comes straight
    /// back through `select_panel`. So a bespoke panel answering `Some(false)`
    /// is an infinite recursion, not a slow path. The bespoke-or-hosted test
    /// above cannot see this: it compared against the same stale literal that
    /// built the list, so it agreed with the bug.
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

    // ---------------------------------------------- panel keymaps

    /// A widget that says nothing about its keys, so the host's generic
    /// fallback is what shows. Stands in for the boxes that have not yet
    /// answered [`Component::keymap_hint`].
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

    /// A host showing `id` on the given edge, with `widget` adopted into it.
    ///
    /// Focus is left off: the requirement is that a docked panel advertises
    /// its keys *before* the user goes in, and every assertion here depends on
    /// the host reporting focus honestly rather than assuming it.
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

    /// The reported defect, as an assertion: a `/files` box docked in a side
    /// panel showed no keymap anywhere until the user had already guessed the
    /// keys correctly. The line must appear the moment the box is docked,
    /// keyboard or no keyboard.
    ///
    /// The verbs come from the widget's own hint, not from a list written here:
    /// such a list was a second copy of the vocabulary, and it drifted.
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

    /// The verbs are not live until the panel has the keyboard, so an unfocused
    /// line leads with the gesture that makes them live — and that gesture is
    /// different on every edge.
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

    /// Every other hosted panel's line is byte-identical to what shipped. The
    /// generic fallback still exists for widgets that have no keymap of their
    /// own, and this is the line it produces.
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
            // The host's own exit leads the line: `Shift+Q` is the panel exit,
            // and a panel's own verbs never say so.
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

    /// A panel with nothing in it has no verbs, and cannot be given the keyboard
    /// to discover them with — so it says nothing in either state. The
    /// placeholder itself names the command; the space menu is not a second
    /// place to have to keep that in sync.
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

    /// The columns nobody docked stay quiet. A pre-docked session column is on
    /// screen from the first frame of every session; making it announce itself
    /// would put a key line on screen that no one asked for, permanently.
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

    /// The host's border and title are the panel's identity, including the
    /// focus dot that distinguishes a focused panel from an unfocused one. A
    /// widget that repaints its own chrome over them destroys the only signal
    /// the column had — which is why `render_in_panel` exists.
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

    /// The host's own block is the default contract: a widget that paints no
    /// chrome keeps working when adopted, which is why `render_in_panel`
    /// defaults to `render` rather than being required.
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

    // ----------------------------------------- temporary panel layers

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
