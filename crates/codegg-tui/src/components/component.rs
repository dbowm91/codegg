use crossterm::event::KeyEvent;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::Frame;
use std::any::Any;
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;
use crate::theme::Theme;

pub mod context;
pub mod focus;

pub use context::AppContext;
pub use focus::FocusManager;

#[derive(Debug, Clone, PartialEq)]
pub enum DialogType {
    Share,
    Model,
    Agent,
    Session,
    Help,
    Tree,
    Files,
    Repos,
    Ssh,
    Git,
    Debug,
    Theme,
    Permission,
    PanelManager,
    Mcp,
    Question,
    Diff,
    Import,
    Template,
    Connect,
    ConnectionSelection,
    Keybind,
    Context,
    Cost,
    Usage,
    Stats,
    Goto,
    Plan,
    Review,
    Confirm,
    ProjectAgentTrust,
    ResearchBrowser,
    SecurityReview,
    SourcePreview,
    ShellShow,
    Terminal,
    TaskList,
    GoalShow,
    MemoryResults,
    DoctorReport,
    Logs,
    Plugin,
    RunDetail,
    TestRunHistory,
    JobDetail,
    Collaborators,
    ProjectChat,
    Team,
    /// `/control` output; a separate identity from `/team` for its own panel.
    Control,
    TeamTokenSecret,
    ProjectPicker,
    /// `/worktree`: the current project's worktrees, for switching.
    WorktreePicker,
    TaskSchedule,
    TaskView,
    TriggerSecret,
    WorkspaceDashboard,
    PolicySelector,
    /// The session's waiting prompts (`/queue`).
    Queue,
    /// `/statusline`: the footer's element picker; see `components/dialogs/status_line.rs`.
    StatusLine,
    Snippets,
    /// The Session panel's section editor; see `components/dialogs/session_panel_sections.rs`.
    SessionPanelSections,
    /// `/agents`: the management surface, distinct from the `Agent` text report.
    Agents,
    None,
}

impl DialogType {
    pub fn is_modal(&self) -> bool {
        !matches!(self, DialogType::None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogEscDisposition {
    /// Esc closes this dialog when it is in Normal mode.
    CloseInNormal,
    /// The dialog has an active Insert/input state that must handle Esc first.
    PreserveInsert,
    /// Esc is an explicit authorization answer and must reach the dialog.
    AuthorizationAnswer,
}

pub trait Component: Send + Any + AsAny {
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg>;
    fn dialog_esc_disposition(&self) -> DialogEscDisposition;
    /// Whether this box consumes `Tab` itself for in-box field focus.
    ///
    /// Default false: `FocusManager` rotates the box's focus ring on `Tab`
    /// (ADR-0042). A multi-field form whose `Tab` moves between its own
    /// fields overrides this and handles `Tab` in `handle_key`.
    fn handles_tab(&self) -> bool {
        false
    }
    /// Whether the panel host may intercept the docking gesture for this box.
    ///
    /// Default false: a box with a composer, filter or mode must answer the
    /// gesture itself. See `architecture/tui.md`.
    fn docks_as_viewer(&self) -> bool {
        false
    }
    /// Whether this box inserts a bare space as text right now.
    ///
    /// The app-level space menu yields to an active input field: Insert mode
    /// and filter fields keep their space character instead of opening the
    /// menu.
    fn claims_space_text(&self) -> bool {
        matches!(
            self.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        )
    }
    /// Authoritative structured keymap row; override this, not `keymap_hint`.
    fn keymap_hint_line(&self) -> Option<HintLine> {
        None
    }
    /// Render `keymap_hint_line` for the host's contextual space menu.
    fn keymap_hint(&self) -> Option<String> {
        self.keymap_hint_line().map(|line| line.render(0))
    }
    /// Hint rows this surface advertises; defaults to the keymap line.
    fn advertised_hints(&self) -> Vec<HintLine> {
        self.keymap_hint_line().into_iter().collect()
    }
    /// Render into a side-panel column instead of the modal render.
    ///
    /// Override when the widget paints its own chrome. See `architecture/tui.md`.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render(frame, area, theme);
    }
    fn handle_paste(&mut self, _text: String) -> Option<TuiMsg> {
        None
    }
    /// The rect this dialog wants inside `available`; legacy 60% × 50% popup.
    fn preferred_area(&self, available: Rect) -> Rect {
        centered_rect(60, 50, available)
    }
    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg>;
    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>);
    fn dialog_type(&self) -> DialogType;
    fn is_modal(&self) -> bool {
        self.dialog_type().is_modal()
    }
    /// Hit-test a click at `rel_y`; `None` disables mouse selection.
    fn hit_test(&self, _rel_y: usize) -> Option<usize> {
        None
    }
    /// Set the selected index, e.g. to sync a mouse click; the default does nothing.
    fn set_selected(&mut self, _idx: usize) {}
    fn focus_next(&mut self) {}
    fn focus_prev(&mut self) {}
    fn focusable_count(&self) -> usize {
        1
    }
    fn focused_index(&self) -> usize {
        0
    }
    fn set_focused(&mut self, _idx: usize) {}
}

/// Centered `percent_x` × `percent_y` rect inside `area`; default `preferred_area`.
pub fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

/// A component that can be drawn either as a modal box or as a docked panel
pub trait AsAny {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Any> AsAny for T {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
