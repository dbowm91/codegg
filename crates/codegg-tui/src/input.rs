//! Keyboard input handling and keybindings; contract in `architecture/tui.md`.

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[cfg(feature = "debug-logging")]
macro_rules! debug_log {
    ($($arg:tt)*) => {
        tracing::debug!(target: "codegg::tui::input", "{}", format!($($arg)*));
    };
}

#[cfg(not(feature = "debug-logging"))]
macro_rules! debug_log {
    ($($arg:tt)*) => {};
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputMode {
    #[default]
    Insert,
    Normal,
}

impl InputMode {
    pub fn toggle(&mut self) {
        *self = match self {
            InputMode::Insert => InputMode::Normal,
            InputMode::Normal => InputMode::Insert,
        };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpMode {
    Insert,
    Normal,
    Command,
    Dialog,
}

/// How the help box was opened; every route lists the same entries (ADR-0100).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpRoute {
    Command,
}

pub struct HelpEntry {
    pub mode: HelpMode,
    pub key: &'static str,
    pub action: &'static str,
    pub condition: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputAction {
    Send,
    Newline,
    Cancel,
    NavigateUp,
    NavigateDown,
    SwitchAgent,
    SelectModel,
    ClearSession,
    NewSession,
    ToggleAgentRun,
    ToggleSidebar,
    FocusSidebar,
    OpenPanelManager,
    ToggleLeftRepos,
    ToggleRightSession,
    ToggleFocusView,
    /// Directional pane gesture; all four share one contextual dispatcher.
    DirectionLeft,
    DirectionRight,
    DirectionUp,
    DirectionDown,
    /// Expand the unified tasks overlay (distinct from `/tasks` schedules).
    ToggleTasksList,
    ToggleSection,
    CloseSession,
    Help,
    FocusPrompt,
    StashPrompt,
    RestorePrompt,
    CopyMessage,
    CycleModelForward,
    CycleModelBackward,
    ToggleReasoning,
    /// Advance the reasoning level accepted by the current model (not transcript ToggleReasoning).
    CycleReasoningLevel,
    /// Expand or collapse every transcript disclosure; model prose is untouched.
    ExpandAllDisclosures,
    Quit,
    /// Explicit exit (Ctrl+C); Esc is Cancel and never terminates the app.
    ForceQuit,
    ExternalEditor,
    Char(char),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Search,
    SearchNext,
    SearchPrev,
    ClearSearch,
    Command,
    ToggleTts,
    StopTts,
    ToggleFullscreen,
    TogglePermissionMode,
    OpenDiff,
    GoToTop,
    GoToBottom,
    OpenProjectPicker,
    NextProjectTab,
    PreviousProjectTab,
    CloseProjectTab,
    /// Cycle center tabs (Main, delegated runs, open documents); wraps.
    NextCenterTab,
    PreviousCenterTab,
    /// Close the active center tab; never closes Main and does not cancel the run.
    CloseCenterTab,
    /// Retry a failed delegated-run transcript follow from its cursor; no-op otherwise.
    RetryTranscriptFollow,
    /// Toggle Session/Task composer mode (bare Tab at root focus; Ctrl+G alias).
    ToggleComposerMode,
    /// Open the global Workspace dashboard overlay; Esc preserves active state.
    OpenWorkspaceDashboard,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ActionKey {
    Send,
    Newline,
    Cancel,
    NavigateUp,
    NavigateDown,
    SwitchAgent,
    SelectModel,
    ClearSession,
    NewSession,
    ToggleAgentRun,
    ToggleSidebar,
    FocusSidebar,
    OpenPanelManager,
    ToggleLeftRepos,
    ToggleRightSession,
    ToggleFocusView,
    DirectionLeft,
    DirectionRight,
    DirectionUp,
    DirectionDown,
    ToggleTasksList,
    ToggleSection,
    CloseSession,
    Help,
    FocusPrompt,
    StashPrompt,
    RestorePrompt,
    CopyMessage,
    CycleModelForward,
    CycleModelBackward,
    ToggleReasoning,
    CycleReasoningLevel,
    ExpandAllDisclosures,
    Quit,
    ForceQuit,
    ExternalEditor,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Search,
    SearchNext,
    SearchPrev,
    ClearSearch,
    Command,
    ToggleTts,
    StopTts,
    ToggleFullscreen,
    TogglePermissionMode,
    OpenDiff,
    GoToTop,
    GoToBottom,
    OpenProjectPicker,
    NextProjectTab,
    PreviousProjectTab,
    CloseProjectTab,
    NextCenterTab,
    PreviousCenterTab,
    CloseCenterTab,
    RetryTranscriptFollow,
    ToggleComposerMode,
    OpenWorkspaceDashboard,
}

/// Configurable action metadata; `ActionKey::all()` is the exhaustive list.
/// `InputAction::Char` is prompt text, not a configurable action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionDescriptor {
    pub key: ActionKey,
    pub label: &'static str,
    pub description: &'static str,
}

impl ActionKey {
    pub const fn all() -> &'static [Self] {
        &[
            Self::Send,
            Self::Newline,
            Self::Cancel,
            Self::NavigateUp,
            Self::NavigateDown,
            Self::SwitchAgent,
            Self::SelectModel,
            Self::ClearSession,
            Self::NewSession,
            Self::ToggleAgentRun,
            Self::ToggleSidebar,
            Self::FocusSidebar,
            Self::ToggleLeftRepos,
            Self::ToggleRightSession,
            Self::ToggleFocusView,
            Self::ToggleSection,
            Self::CloseSession,
            Self::Help,
            Self::FocusPrompt,
            Self::StashPrompt,
            Self::RestorePrompt,
            Self::CopyMessage,
            Self::CycleModelForward,
            Self::CycleModelBackward,
            Self::ToggleReasoning,
            Self::CycleReasoningLevel,
            Self::ExpandAllDisclosures,
            Self::Quit,
            Self::ForceQuit,
            Self::ExternalEditor,
            Self::Backspace,
            Self::Delete,
            Self::Left,
            Self::Right,
            Self::Home,
            Self::End,
            Self::PageUp,
            Self::PageDown,
            Self::Search,
            Self::SearchNext,
            Self::SearchPrev,
            Self::ClearSearch,
            Self::Command,
            Self::ToggleTts,
            Self::StopTts,
            Self::ToggleFullscreen,
            Self::TogglePermissionMode,
            Self::OpenDiff,
            Self::GoToTop,
            Self::GoToBottom,
            Self::OpenProjectPicker,
            Self::NextProjectTab,
            Self::PreviousProjectTab,
            Self::CloseProjectTab,
            Self::NextCenterTab,
            Self::PreviousCenterTab,
            Self::CloseCenterTab,
            Self::RetryTranscriptFollow,
            Self::ToggleComposerMode,
            Self::OpenWorkspaceDashboard,
            Self::ToggleTasksList,
        ]
    }

    pub const fn to_input_action(self) -> InputAction {
        match self {
            Self::Send => InputAction::Send,
            Self::Newline => InputAction::Newline,
            Self::Cancel => InputAction::Cancel,
            Self::NavigateUp => InputAction::NavigateUp,
            Self::NavigateDown => InputAction::NavigateDown,
            Self::SwitchAgent => InputAction::SwitchAgent,
            Self::SelectModel => InputAction::SelectModel,
            Self::ClearSession => InputAction::ClearSession,
            Self::NewSession => InputAction::NewSession,
            Self::ToggleAgentRun => InputAction::ToggleAgentRun,
            Self::ToggleSidebar => InputAction::ToggleSidebar,
            Self::FocusSidebar => InputAction::FocusSidebar,
            Self::OpenPanelManager => InputAction::OpenPanelManager,
            Self::ToggleLeftRepos => InputAction::ToggleLeftRepos,
            Self::ToggleRightSession => InputAction::ToggleRightSession,
            Self::ToggleFocusView => InputAction::ToggleFocusView,
            Self::DirectionLeft => InputAction::DirectionLeft,
            Self::DirectionRight => InputAction::DirectionRight,
            Self::DirectionUp => InputAction::DirectionUp,
            Self::DirectionDown => InputAction::DirectionDown,
            Self::ToggleSection => InputAction::ToggleSection,
            Self::CloseSession => InputAction::CloseSession,
            Self::Help => InputAction::Help,
            Self::FocusPrompt => InputAction::FocusPrompt,
            Self::StashPrompt => InputAction::StashPrompt,
            Self::RestorePrompt => InputAction::RestorePrompt,
            Self::CopyMessage => InputAction::CopyMessage,
            Self::CycleModelForward => InputAction::CycleModelForward,
            Self::CycleModelBackward => InputAction::CycleModelBackward,
            Self::ToggleReasoning => InputAction::ToggleReasoning,
            Self::CycleReasoningLevel => InputAction::CycleReasoningLevel,
            Self::ExpandAllDisclosures => InputAction::ExpandAllDisclosures,
            Self::Quit => InputAction::Quit,
            Self::ForceQuit => InputAction::ForceQuit,
            Self::ExternalEditor => InputAction::ExternalEditor,
            Self::Backspace => InputAction::Backspace,
            Self::Delete => InputAction::Delete,
            Self::Left => InputAction::Left,
            Self::Right => InputAction::Right,
            Self::Home => InputAction::Home,
            Self::End => InputAction::End,
            Self::PageUp => InputAction::PageUp,
            Self::PageDown => InputAction::PageDown,
            Self::Search => InputAction::Search,
            Self::SearchNext => InputAction::SearchNext,
            Self::SearchPrev => InputAction::SearchPrev,
            Self::ClearSearch => InputAction::ClearSearch,
            Self::Command => InputAction::Command,
            Self::ToggleTts => InputAction::ToggleTts,
            Self::StopTts => InputAction::StopTts,
            Self::ToggleFullscreen => InputAction::ToggleFullscreen,
            Self::TogglePermissionMode => InputAction::TogglePermissionMode,
            Self::OpenDiff => InputAction::OpenDiff,
            Self::GoToTop => InputAction::GoToTop,
            Self::GoToBottom => InputAction::GoToBottom,
            Self::OpenProjectPicker => InputAction::OpenProjectPicker,
            Self::NextProjectTab => InputAction::NextProjectTab,
            Self::PreviousProjectTab => InputAction::PreviousProjectTab,
            Self::CloseProjectTab => InputAction::CloseProjectTab,
            Self::NextCenterTab => InputAction::NextCenterTab,
            Self::PreviousCenterTab => InputAction::PreviousCenterTab,
            Self::CloseCenterTab => InputAction::CloseCenterTab,
            Self::RetryTranscriptFollow => InputAction::RetryTranscriptFollow,
            Self::ToggleComposerMode => InputAction::ToggleComposerMode,
            Self::OpenWorkspaceDashboard => InputAction::OpenWorkspaceDashboard,
            Self::ToggleTasksList => InputAction::ToggleTasksList,
        }
    }

    /// Canonical [`ActionKey`] for a bindable action; `None` for typed characters.
    /// Sole reconciliation of help prose and binding names.
    pub fn from_input_action(action: &InputAction) -> Option<Self> {
        let candidate = match action {
            InputAction::Char(_) => return None,
            InputAction::Send => Self::Send,
            InputAction::Newline => Self::Newline,
            InputAction::Cancel => Self::Cancel,
            InputAction::NavigateUp => Self::NavigateUp,
            InputAction::NavigateDown => Self::NavigateDown,
            InputAction::SwitchAgent => Self::SwitchAgent,
            InputAction::SelectModel => Self::SelectModel,
            InputAction::ClearSession => Self::ClearSession,
            InputAction::NewSession => Self::NewSession,
            InputAction::ToggleAgentRun => Self::ToggleAgentRun,
            InputAction::ToggleSidebar => Self::ToggleSidebar,
            InputAction::FocusSidebar => Self::FocusSidebar,
            InputAction::OpenPanelManager => Self::OpenPanelManager,
            InputAction::ToggleLeftRepos => Self::ToggleLeftRepos,
            InputAction::ToggleRightSession => Self::ToggleRightSession,
            InputAction::ToggleFocusView => Self::ToggleFocusView,
            InputAction::DirectionLeft => Self::DirectionLeft,
            InputAction::DirectionRight => Self::DirectionRight,
            InputAction::DirectionUp => Self::DirectionUp,
            InputAction::DirectionDown => Self::DirectionDown,
            InputAction::ToggleTasksList => Self::ToggleTasksList,
            InputAction::ToggleSection => Self::ToggleSection,
            InputAction::CloseSession => Self::CloseSession,
            InputAction::Help => Self::Help,
            InputAction::FocusPrompt => Self::FocusPrompt,
            InputAction::StashPrompt => Self::StashPrompt,
            InputAction::RestorePrompt => Self::RestorePrompt,
            InputAction::CopyMessage => Self::CopyMessage,
            InputAction::CycleModelForward => Self::CycleModelForward,
            InputAction::CycleModelBackward => Self::CycleModelBackward,
            InputAction::ToggleReasoning => Self::ToggleReasoning,
            InputAction::CycleReasoningLevel => Self::CycleReasoningLevel,
            InputAction::ExpandAllDisclosures => Self::ExpandAllDisclosures,
            InputAction::Quit => Self::Quit,
            InputAction::ForceQuit => Self::ForceQuit,
            InputAction::ExternalEditor => Self::ExternalEditor,
            InputAction::Backspace => Self::Backspace,
            InputAction::Delete => Self::Delete,
            InputAction::Left => Self::Left,
            InputAction::Right => Self::Right,
            InputAction::Home => Self::Home,
            InputAction::End => Self::End,
            InputAction::PageUp => Self::PageUp,
            InputAction::PageDown => Self::PageDown,
            InputAction::Search => Self::Search,
            InputAction::SearchNext => Self::SearchNext,
            InputAction::SearchPrev => Self::SearchPrev,
            InputAction::ClearSearch => Self::ClearSearch,
            InputAction::Command => Self::Command,
            InputAction::ToggleTts => Self::ToggleTts,
            InputAction::StopTts => Self::StopTts,
            InputAction::ToggleFullscreen => Self::ToggleFullscreen,
            InputAction::TogglePermissionMode => Self::TogglePermissionMode,
            InputAction::OpenDiff => Self::OpenDiff,
            InputAction::GoToTop => Self::GoToTop,
            InputAction::GoToBottom => Self::GoToBottom,
            InputAction::OpenProjectPicker => Self::OpenProjectPicker,
            InputAction::NextProjectTab => Self::NextProjectTab,
            InputAction::PreviousProjectTab => Self::PreviousProjectTab,
            InputAction::CloseProjectTab => Self::CloseProjectTab,
            InputAction::NextCenterTab => Self::NextCenterTab,
            InputAction::PreviousCenterTab => Self::PreviousCenterTab,
            InputAction::CloseCenterTab => Self::CloseCenterTab,
            InputAction::RetryTranscriptFollow => Self::RetryTranscriptFollow,
            InputAction::ToggleComposerMode => Self::ToggleComposerMode,
            InputAction::OpenWorkspaceDashboard => Self::OpenWorkspaceDashboard,
        };
        Some(candidate)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::Newline => "Newline",
            Self::Cancel => "Cancel",
            Self::NavigateUp => "Navigate up",
            Self::NavigateDown => "Navigate down",
            Self::SwitchAgent => "Switch agent",
            Self::SelectModel => "Select model",
            Self::ClearSession => "Clear session",
            Self::NewSession => "New session",
            Self::ToggleAgentRun => "Stop / resume agent (Ctrl+Alt+X)",
            Self::ToggleSidebar => "Toggle sidebar",
            Self::FocusSidebar => "Focus sidebar",
            Self::OpenPanelManager => "Open panel manager (Shift+S)",
            Self::ToggleLeftRepos => "Toggle left Repos panel ([)",
            Self::ToggleRightSession => "Toggle right Session panel (])",
            Self::ToggleFocusView => "Toggle focus view (\\)",
            Self::DirectionLeft => "Pane left",
            Self::DirectionRight => "Pane right",
            Self::DirectionUp => "Previous panel",
            Self::DirectionDown => "Next panel",
            Self::ToggleSection => "Toggle section",
            Self::CloseSession => "Close session",
            Self::Help => "Show help",
            Self::FocusPrompt => "Focus prompt (Ctrl+Alt+E)",
            Self::StashPrompt => "Stash prompt",
            Self::RestorePrompt => "Restore prompt",
            Self::CopyMessage => "Copy message",
            Self::CycleModelForward => "Cycle model forward",
            Self::CycleModelBackward => "Cycle model backward",
            Self::ToggleReasoning => "Toggle reasoning",
            Self::CycleReasoningLevel => "Cycle thinking level (Ctrl+Alt+T)",
            Self::ExpandAllDisclosures => "Expand or collapse every detail (Ctrl+Alt+O)",
            Self::Quit => "Quit",
            Self::ForceQuit => "Force quit",
            Self::ExternalEditor => "External editor",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Left => "Move left",
            Self::Right => "Move right",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "Page up",
            Self::PageDown => "Page down",
            Self::Search => "Search",
            Self::SearchNext => "Search next",
            Self::SearchPrev => "Search previous",
            Self::ClearSearch => "Clear search",
            Self::Command => "Command mode",
            Self::ToggleTts => "Toggle TTS",
            Self::StopTts => "Stop TTS",
            Self::ToggleFullscreen => "Toggle fullscreen",
            Self::TogglePermissionMode => "Toggle permission mode",
            Self::OpenDiff => "Open diff",
            Self::GoToTop => "Go to top",
            Self::GoToBottom => "Go to bottom",
            Self::OpenProjectPicker => "Open project picker (Shift+F)",
            Self::NextProjectTab => "Next project tab",
            Self::PreviousProjectTab => "Previous project tab",
            Self::CloseProjectTab => "Close project tab",
            Self::NextCenterTab => "Next center tab (Shift+N)",
            Self::PreviousCenterTab => "Previous center tab (Shift+P)",
            Self::CloseCenterTab => "Close center tab (Shift+X)",
            Self::RetryTranscriptFollow => "Retry the delegated transcript read (Ctrl+Alt+R)",
            Self::ToggleComposerMode => "Toggle composer mode (Session/Task)",
            Self::OpenWorkspaceDashboard => "Open Project view (selected-project chat)",
            Self::ToggleTasksList => "Toggle tasks (todos, subagents, jobs) (Ctrl+T)",
        }
    }

    pub const fn descriptor(self) -> ActionDescriptor {
        ActionDescriptor {
            key: self,
            label: self.label(),
            description: self.label(),
        }
    }

    pub fn descriptors() -> Vec<ActionDescriptor> {
        Self::all().iter().copied().map(Self::descriptor).collect()
    }
}

impl InputAction {
    pub fn is_configurable(&self) -> bool {
        !matches!(self, Self::Char(_))
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct KeybindConfig {
    #[serde(default)]
    pub bindings: HashMap<String, ActionKey>,
}

static DEFAULT_BINDINGS: Lazy<HashMap<(KeyModifiers, KeyCode), InputAction>> =
    Lazy::new(default_bindings_internal);

/// Actions that exist only in Normal mode.
///
/// The binding map is shared across modes, so Insert suppresses these. An action
/// whose only spelling is a `Ctrl` chord must not be listed: it is already safe in Insert.
pub(crate) fn is_normal_only(action: &InputAction) -> bool {
    matches!(
        action,
        InputAction::DirectionLeft
            | InputAction::DirectionRight
            | InputAction::DirectionUp
            | InputAction::DirectionDown
            | InputAction::OpenPanelManager
            | InputAction::ToggleLeftRepos
            | InputAction::ToggleRightSession
            | InputAction::ToggleFocusView
            | InputAction::NextCenterTab
            | InputAction::PreviousCenterTab
            | InputAction::CloseCenterTab
    )
}

/// Bind Shift-qualified pane directions and Normal-only panel toggles under both SHIFT and NONE encodings.
fn insert_panel_direction_bindings(map: &mut HashMap<(KeyModifiers, KeyCode), InputAction>) {
    for (key_code, action) in [
        (KeyCode::Left, InputAction::DirectionLeft),
        (KeyCode::Right, InputAction::DirectionRight),
        (KeyCode::Up, InputAction::DirectionUp),
        (KeyCode::Down, InputAction::DirectionDown),
    ] {
        map.insert((KeyModifiers::SHIFT, key_code), action);
    }
    for (letter, action) in [
        ('H', InputAction::DirectionLeft),
        ('J', InputAction::DirectionDown),
        ('K', InputAction::DirectionUp),
        ('L', InputAction::DirectionRight),
    ] {
        map.insert((KeyModifiers::SHIFT, KeyCode::Char(letter)), action.clone());
        map.insert((KeyModifiers::NONE, KeyCode::Char(letter)), action);
    }
    map.insert(
        (KeyModifiers::SHIFT, KeyCode::Char('S')),
        InputAction::OpenPanelManager,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('S')),
        InputAction::OpenPanelManager,
    );
    map.insert(
        (KeyModifiers::SHIFT, KeyCode::Char('F')),
        InputAction::OpenProjectPicker,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('F')),
        InputAction::OpenProjectPicker,
    );
    for (letter, action) in [
        ('N', InputAction::NextCenterTab),
        ('P', InputAction::PreviousCenterTab),
        ('X', InputAction::CloseCenterTab),
    ] {
        map.insert((KeyModifiers::SHIFT, KeyCode::Char(letter)), action.clone());
        map.insert((KeyModifiers::NONE, KeyCode::Char(letter)), action);
    }
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('[')),
        InputAction::ToggleLeftRepos,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char(']')),
        InputAction::ToggleRightSession,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('\\')),
        InputAction::ToggleFocusView,
    );
}

/// Bind Ctrl+Alt+T (extended-thinking level) in both maps; contract in architecture/tui.md.
fn insert_reasoning_level_binding(map: &mut HashMap<(KeyModifiers, KeyCode), InputAction>) {
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('t'),
        ),
        InputAction::CycleReasoningLevel,
    );
}

fn default_bindings_internal() -> HashMap<(KeyModifiers, KeyCode), InputAction> {
    let mut map = HashMap::new();
    insert_panel_direction_bindings(&mut map);
    insert_reasoning_level_binding(&mut map);
    map.insert((KeyModifiers::SHIFT, KeyCode::Enter), InputAction::Newline);
    map.insert((KeyModifiers::NONE, KeyCode::Enter), InputAction::Send);
    // Ctrl+C is the only unconditional exit; Esc cancels and never terminates.
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('c')),
        InputAction::ForceQuit,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Esc), InputAction::Cancel);
    map.insert((KeyModifiers::NONE, KeyCode::Char('q')), InputAction::Quit);
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('x'),
        ),
        InputAction::ToggleAgentRun,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('e'),
        ),
        InputAction::FocusPrompt,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Up), InputAction::NavigateUp);
    map.insert(
        (KeyModifiers::NONE, KeyCode::Down),
        InputAction::NavigateDown,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('j')),
        InputAction::NavigateDown,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('k')),
        InputAction::NavigateUp,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Char('h')), InputAction::Left);
    map.insert((KeyModifiers::NONE, KeyCode::Char('l')), InputAction::Right);
    map.insert(
        (KeyModifiers::NONE, KeyCode::Tab),
        InputAction::ToggleComposerMode,
    );
    map.insert(
        (KeyModifiers::SHIFT, KeyCode::Tab),
        InputAction::TogglePermissionMode,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('l')),
        InputAction::SelectModel,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('k')),
        InputAction::ClearSession,
    );
    // Ctrl+N is not bound: it arms panel resize mode in commands::panels.
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('t')),
        InputAction::ToggleTasksList,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('b')),
        InputAction::ToggleSidebar,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('r'),
        ),
        InputAction::RetryTranscriptFollow,
    );
    // Multi-modifier chords use {CONTROL, ALT} only: Ctrl+<letter> is a terminal
    // control character and Ctrl+Shift is undecodable in legacy xterm (architecture/tui.md).
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('s'),
        ),
        InputAction::FocusSidebar,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('w')),
        InputAction::CloseSession,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('a')),
        InputAction::SwitchAgent,
    );
    // `/` stays FocusPrompt (not composer-claimed); position-0 slash enters command mode via on_char().
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('/')),
        InputAction::FocusPrompt,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Char('?')), InputAction::Help);
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('s')),
        InputAction::StashPrompt,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('r')),
        InputAction::RestorePrompt,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('p')),
        InputAction::CycleModelForward,
    );
    // Ctrl+Alt+P cycles backward; Ctrl+Alt+M would collide with Enter (0x0D).
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('p'),
        ),
        InputAction::CycleModelBackward,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Backspace),
        InputAction::Backspace,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Delete), InputAction::Delete);
    map.insert((KeyModifiers::NONE, KeyCode::Left), InputAction::Left);
    map.insert((KeyModifiers::NONE, KeyCode::Right), InputAction::Right);
    map.insert((KeyModifiers::NONE, KeyCode::Home), InputAction::Home);
    map.insert((KeyModifiers::NONE, KeyCode::End), InputAction::End);
    map.insert((KeyModifiers::NONE, KeyCode::PageUp), InputAction::PageUp);
    map.insert(
        (KeyModifiers::NONE, KeyCode::PageDown),
        InputAction::PageDown,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('g')),
        InputAction::GoToTop,
    );
    // GoToBottom uses Ctrl+End so Shift+G stays typeable in Insert.
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::End),
        InputAction::GoToBottom,
    );
    map.insert((KeyModifiers::CONTROL, KeyCode::Home), InputAction::GoToTop);
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('d')),
        InputAction::PageDown,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('u')),
        InputAction::PageUp,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('q')),
        InputAction::Quit,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('t')),
        InputAction::ToggleTasksList,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('b')),
        InputAction::ToggleSidebar,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('r'),
        ),
        InputAction::RetryTranscriptFollow,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('f')),
        InputAction::Search,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('e')),
        InputAction::ExternalEditor,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('y')),
        InputAction::ToggleTts,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('y'),
        ),
        InputAction::StopTts,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('f'),
        ),
        InputAction::ToggleFullscreen,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('n'),
        ),
        InputAction::NextProjectTab,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('b'),
        ),
        InputAction::PreviousProjectTab,
    );
    map.insert(
        (KeyModifiers::ALT, KeyCode::Char('w')),
        InputAction::CloseProjectTab,
    );
    // Root Tab toggles composer mode; Ctrl+G aliases it, Ctrl+A is SwitchAgent.
    // Ctrl+I/H/M/J are normalized to Tab/Backspace/Enter and must not be used here.
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('g')),
        InputAction::ToggleComposerMode,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('a')),
        InputAction::SwitchAgent,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('o')),
        InputAction::OpenWorkspaceDashboard,
    );
    // Ctrl+Alt+O toggles all transcript disclosures; Ctrl+Shift+O is undecodable in legacy xterm.
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('o'),
        ),
        InputAction::ExpandAllDisclosures,
    );
    map
}

pub fn default_bindings() -> HashMap<(KeyModifiers, KeyCode), InputAction> {
    DEFAULT_BINDINGS.clone()
}

fn vim_bindings_internal() -> HashMap<(KeyModifiers, KeyCode), InputAction> {
    let mut map = HashMap::new();
    insert_panel_direction_bindings(&mut map);
    insert_reasoning_level_binding(&mut map);

    map.insert((KeyModifiers::NONE, KeyCode::Enter), InputAction::Send);
    map.insert((KeyModifiers::SHIFT, KeyCode::Enter), InputAction::Newline);
    map.insert((KeyModifiers::NONE, KeyCode::Esc), InputAction::Cancel);
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('c')),
        InputAction::ForceQuit,
    );

    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('j')),
        InputAction::NavigateDown,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('k')),
        InputAction::NavigateUp,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('x'),
        ),
        InputAction::ToggleAgentRun,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Char('h')), InputAction::Left);
    map.insert((KeyModifiers::NONE, KeyCode::Char('l')), InputAction::Right);
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('e'),
        ),
        InputAction::FocusPrompt,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char(':')),
        InputAction::Command,
    );

    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('g')),
        InputAction::GoToTop,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('s'),
        ),
        InputAction::FocusSidebar,
    );
    map.insert(
        (KeyModifiers::SHIFT, KeyCode::Char('G')),
        InputAction::GoToBottom,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('d')),
        InputAction::PageDown,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('u')),
        InputAction::PageUp,
    );

    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('n')),
        InputAction::NewSession,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Char('q')), InputAction::Quit);
    map.insert((KeyModifiers::NONE, KeyCode::Char('?')), InputAction::Help);

    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('t')),
        InputAction::ToggleTasksList,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('b')),
        InputAction::ToggleSidebar,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Tab),
        InputAction::ToggleComposerMode,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('a')),
        InputAction::SwitchAgent,
    );
    map.insert(
        (KeyModifiers::SHIFT, KeyCode::Tab),
        InputAction::TogglePermissionMode,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('f')),
        InputAction::Search,
    );

    map.insert(
        (KeyModifiers::NONE, KeyCode::Backspace),
        InputAction::Backspace,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Delete), InputAction::Delete);
    map.insert((KeyModifiers::NONE, KeyCode::Up), InputAction::NavigateUp);
    map.insert(
        (KeyModifiers::NONE, KeyCode::Down),
        InputAction::NavigateDown,
    );
    map.insert((KeyModifiers::NONE, KeyCode::Left), InputAction::Left);
    map.insert((KeyModifiers::NONE, KeyCode::Right), InputAction::Right);
    map.insert((KeyModifiers::NONE, KeyCode::Home), InputAction::Home);
    map.insert((KeyModifiers::NONE, KeyCode::End), InputAction::End);
    map.insert((KeyModifiers::NONE, KeyCode::PageUp), InputAction::PageUp);
    map.insert(
        (KeyModifiers::NONE, KeyCode::PageDown),
        InputAction::PageDown,
    );

    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('f'),
        ),
        InputAction::ToggleFullscreen,
    );

    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('}')),
        InputAction::NextProjectTab,
    );
    map.insert(
        (KeyModifiers::NONE, KeyCode::Char('{')),
        InputAction::PreviousProjectTab,
    );
    map.insert(
        (KeyModifiers::SHIFT, KeyCode::Char('Q')),
        InputAction::CloseProjectTab,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('n'),
        ),
        InputAction::NextProjectTab,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('b'),
        ),
        InputAction::PreviousProjectTab,
    );
    map.insert(
        (KeyModifiers::ALT, KeyCode::Char('w')),
        InputAction::CloseProjectTab,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('g')),
        InputAction::ToggleComposerMode,
    );
    map.insert(
        (KeyModifiers::SHIFT, KeyCode::Char('W')),
        InputAction::OpenWorkspaceDashboard,
    );
    map.insert(
        (KeyModifiers::CONTROL, KeyCode::Char('o')),
        InputAction::OpenWorkspaceDashboard,
    );
    map.insert(
        (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('o'),
        ),
        InputAction::ExpandAllDisclosures,
    );

    map
}

static VIM_BINDINGS: Lazy<HashMap<(KeyModifiers, KeyCode), InputAction>> =
    Lazy::new(vim_bindings_internal);

pub fn vim_bindings() -> HashMap<(KeyModifiers, KeyCode), InputAction> {
    VIM_BINDINGS.clone()
}

/// All default help entries across every mode.
pub fn default_help_entries() -> Vec<HelpEntry> {
    let mut entries = vec![
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Enter",
            action: "Send prompt",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Shift+Enter",
            action: "Newline in prompt",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Esc",
            action: "Cancel — switch to normal mode",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+L",
            action: "Select model",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+E",
            action: "Open prompt in external editor",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+End",
            action: "Go to bottom",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+K",
            action: "Clear session",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+T",
            action: "Toggle tasks (todos, subagents, jobs)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+B",
            action: "Toggle sidebar",
            condition: None,
        },
        // Normal-mode pane moves are also listed under Insert: the app boots in Insert.
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Shift+→ / Shift+L",
            action: "Focus side panel (normal mode)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Shift+← / Shift+H",
            action: "Focus main buffer (normal mode)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+S",
            action: "Focus sidebar",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+W",
            action: "Close session",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Tab",
            action: "Toggle composer mode (Session/Task)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+A",
            action: "Switch agent",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+S",
            action: "Stash prompt",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+R",
            action: "Restore prompt",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+P",
            action: "Cycle model forward",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+P",
            action: "Cycle model backward",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+T",
            action: "Cycle thinking level",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Y",
            action: "Toggle TTS (speak)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+Y",
            action: "Stop TTS",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+F",
            action: "Toggle fullscreen",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+F",
            action: "Search",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+C",
            action: "Force quit — unwind like Esc, then exit",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Q",
            action: "Quit",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+N",
            action: "Next project tab",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+B",
            action: "Previous project tab",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Alt+W",
            action: "Close project tab",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+G",
            action: "Toggle composer mode (Session/Task, alias)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+O",
            action: "Open Project view (selected-project chat)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "Ctrl+Alt+O",
            action: "Expand or collapse every detail (Ctrl+Alt+O)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "PgUp/PgDn",
            action: "Scroll viewport",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "/",
            action: "Type / (slash command at prompt start)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "?",
            action: "Type ?",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Insert,
            key: "@",
            action: "File completions (at prompt start)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "j/k",
            action: "Navigate up/down",
            condition: Some("composer content fits its box"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Space",
            action: "Open or close the contextual space menu",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Enter",
            action: "Inspect sidebar selection (a subagent row opens its transcript tab)",
            condition: Some("sidebar focus"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "←/→",
            action: "Collapse/expand sidebar row",
            condition: Some("sidebar focus"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "h/l",
            action: "Collapse/expand sidebar row",
            condition: Some("vim mode, sidebar focus"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Esc",
            action: "Cancel — leave sidebar focus",
            condition: Some("sidebar focus"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "g/G",
            action: "Go to top/bottom",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "?",
            action: "Show help",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+Alt+E",
            action: "Focus prompt (insert mode)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: ":",
            action: "Command mode",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "n",
            action: "New session",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "q",
            action: "Quit",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+Alt+X",
            action: "Stop / resume agent (toggle the running turn)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "}",
            action: "Next project tab",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "{",
            action: "Previous project tab",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Q",
            action: "Close project tab",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+Alt+N",
            action: "Next project tab",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+Alt+B",
            action: "Previous project tab",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Alt+W",
            action: "Close project tab",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+G",
            action: "Toggle composer mode (Session/Task, alias)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+O",
            action: "Open Project view (selected-project chat)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+Alt+O",
            action: "Expand or collapse every detail (Ctrl+Alt+O)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "W",
            action: "Open Project view (selected-project chat)",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "h/l",
            action: "Move cursor left/right",
            condition: Some("vim mode"),
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Esc",
            action: "Cancel — clear draft / close popup (never exits)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+C",
            action: "Force quit — unwind like Esc, then exit",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Tab",
            action: "Toggle composer mode (Session/Task)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+A",
            action: "Switch agent",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+L",
            action: "Select model",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+T",
            action: "Toggle tasks (todos, subagents, jobs)",
            condition: None,
        },
        // Editor route intercepts Ctrl+T for its file tree before the binding table.
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+T",
            action: "Toggle the file tree instead of the tasks overlay",
            condition: Some("editor route"),
        },
        // Editor route intercepts Ctrl+S for buffer save before StashPrompt.
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+S",
            action: "Stash prompt (saves the buffer on the Editor route)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+R",
            action: "Restore prompt",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+P",
            action: "Cycle model forward",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+Alt+P",
            action: "Cycle model backward",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+F",
            action: "Search",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Ctrl+D/U",
            action: "Page down/up",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/",
            action: "Start slash command",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "Tab",
            action: "Complete",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "Esc",
            action: "Cancel command",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "Up/Down",
            action: "History navigation",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "Enter",
            action: "Execute command",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "!cmd",
            action: "Run shell command",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "!!cmd",
            action: "Run and promote output",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/shell list",
            action: "List recent shell commands",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/shell show <id>",
            action: "Show shell command details",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/shell expand <id> stdout|stderr [range]",
            action: "Expand shell command output",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/shell kill <id>",
            action: "Kill running shell command",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/shell rerun <id>",
            action: "Rerun shell command",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/terminal",
            action: "Open an interactive terminal in a box (Shift+L docks it into the panel)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/terminal attach <handle>",
            action: "Attach to an interactive terminal",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/terminal resume [handle]",
            action: "Resume live terminal output",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/terminal show <handle>",
            action: "Show an interactive terminal",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/terminal focus [handle]",
            action: "Send keystrokes to an interactive terminal",
            condition: None,
        },

        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+L / Shift+Right",
            action: "Pane right — dock the open box into the side panel, or select a pane when none is open",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+Left / Shift+H",
            action: "Pane left — return the keyboard to the main buffer",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+Up / Shift+Down",
            action: "Next panel — cycle which panel is loaded in the side column",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+S",
            action: "Open panel manager — pick which panel the side column holds, and bind its Ctrl+1..Ctrl+0 hotkey",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "[",
            action: "Toggle left Repos panel — show Repos on the left, or restore the prior left panel",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "]",
            action: "Toggle right Session panel — show Session on the right, or restore the prior right panel",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "\\",
            action: "Toggle focus view — hide or restore all panels",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+F",
            action: "Open project picker (Shift+F; F also works in normal mode)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+N",
            action: "Next center tab in the main buffer (cycles through the conversation)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+P",
            action: "Previous center tab in the main buffer",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Normal,
            key: "Shift+X",
            action: "Close center tab — a run keeps going, a document closes",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/panels",
            action: "Same side-panel manager, reachable while composing — the gesture above is the letter S in Insert",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/terminal list",
            action: "List interactive terminals in this project",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/collaborators",
            action:
                "Show live presence for the active project (ephemeral; membership admin is /team)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/collaborators refresh",
            action: "Refresh collaborator presence",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/team",
            action:
                "Manage project membership and chat access (Owner; LocalOwner issues device tokens)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/observe <session-id>",
            action: "Follow another session read-only",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/stop-observing",
            action: "Stop following the observed session",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/chat",
            action: "Show project chat for the active project",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/chat send <text>",
            action: "Send a chat message (bare input while observing)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/chat history",
            action: "Reload the project chat window",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/chat actions [message-id]",
            action: "List structured actions for a message",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Command,
            key: "/chat sync",
            action: "Sync project chat changes",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Dialog,
            key: "i (terminal view)",
            action: "Focus terminal: keystrokes go to the process",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Dialog,
            key: "Esc (terminal focused)",
            action: "Leave terminal focus (never submits)",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Dialog,
            key: "Esc",
            action: "Close/cancel",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Dialog,
            key: "Enter",
            action: "Accept/confirm",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Dialog,
            key: "↑/↓ or j/k",
            action: "Navigate",
            condition: None,
        },
        HelpEntry {
            mode: HelpMode::Dialog,
            key: "Tab",
            action: "Next field",
            condition: Some("some dialogs"),
        },
    ];

    // Composer verbs are derived from the claim table; no hand-written copy.
    let composer = composer_help_entries();
    if !composer.is_empty() {
        let at = entries
            .iter()
            .position(|entry| entry.mode == HelpMode::Normal)
            .unwrap_or(entries.len());
        entries.splice(at..at, composer);
    }
    entries
}

/// One help row per live composer claim, derived from the claim table; reserved claims are omitted.
fn composer_help_entries() -> Vec<HelpEntry> {
    crate::composer_claims::composer_verb_entries()
        .into_iter()
        .map(|entry| HelpEntry {
            mode: HelpMode::Normal,
            key: entry.key_text,
            action: entry.label,
            condition: entry.condition.label(),
        })
        .collect()
}

/// Help entries for a mode and route; every route lists the same entries (ADR-0100).
pub fn help_entries_for_mode_and_route(mode: HelpMode, _route: HelpRoute) -> Vec<HelpEntry> {
    default_help_entries()
        .into_iter()
        .filter(|entry| entry.mode == mode)
        .collect()
}

/// Returns help entries filtered by the given mode.
pub fn help_entries_for_mode(mode: HelpMode) -> Vec<HelpEntry> {
    default_help_entries()
        .into_iter()
        .filter(|e| e.mode == mode)
        .collect()
}

/// Build display help lines; vim_mode adds vim bindings and active_mode orders sections.
pub fn build_help_lines(vim_mode: bool, active_mode: HelpMode, _route: HelpRoute) -> Vec<String> {
    let all_entries: Vec<HelpEntry> = default_help_entries();
    let mut lines = Vec::new();
    lines.push(format!(
        "Editor profile: {}",
        if vim_mode { "VIM" } else { "Helix" }
    ));
    lines.push(String::new());

    let mut add_section = |mode: HelpMode, header: &str| {
        let entries: Vec<&HelpEntry> = all_entries
            .iter()
            .filter(|e| e.mode == mode)
            .filter(|e| {
                if !vim_mode {
                    if let Some(cond) = e.condition {
                        return !cond.contains("vim mode");
                    }
                }
                true
            })
            .collect();

        if entries.is_empty() {
            return;
        }

        lines.push(header.to_string());
        lines.push("".to_string());
        for entry in &entries {
            // Render every condition so conditional rows are not shown as unconditional.
            let condition_note = match entry.condition {
                Some(cond) if !cond.is_empty() => format!(" ({cond})"),
                _ => String::new(),
            };
            lines.push(format!(
                "  {:<16} {}{}",
                entry.key, entry.action, condition_note
            ));
        }
        lines.push("".to_string());
    };

    match active_mode {
        HelpMode::Insert => {
            add_section(HelpMode::Insert, "Insert Mode (text input)");
            add_section(HelpMode::Normal, "Normal Mode (Esc to enter)");
            add_section(HelpMode::Command, "Command Mode");
            add_section(HelpMode::Dialog, "Dialog Mode");
        }
        HelpMode::Normal => {
            add_section(HelpMode::Normal, "Normal Mode");
            add_section(HelpMode::Insert, "Insert Mode (text input)");
            add_section(HelpMode::Command, "Command Mode");
            add_section(HelpMode::Dialog, "Dialog Mode");
        }
        HelpMode::Command => {
            add_section(HelpMode::Command, "Command Mode");
            add_section(HelpMode::Insert, "Insert Mode (text input)");
            add_section(HelpMode::Normal, "Normal Mode");
            add_section(HelpMode::Dialog, "Dialog Mode");
        }
        HelpMode::Dialog => {
            add_section(HelpMode::Dialog, "Dialog Mode");
            add_section(HelpMode::Insert, "Insert Mode (text input)");
            add_section(HelpMode::Normal, "Normal Mode");
            add_section(HelpMode::Command, "Command Mode");
        }
    }

    if lines.last() == Some(&"".to_string()) {
        lines.pop();
    }

    lines
}

pub fn build_bindings(
    overrides: Option<&KeybindConfig>,
    vim_mode: bool,
) -> HashMap<(KeyModifiers, KeyCode), InputAction> {
    let mut bindings = if vim_mode {
        vim_bindings()
    } else {
        default_bindings()
    };

    if let Some(cfg) = overrides {
        for (key_str, action) in &cfg.bindings {
            if let Some((mods, code)) = parse_key(key_str) {
                let action = action.to_input_action();
                bindings.insert((mods, code), action);
            }
        }
    }
    bindings
}

fn parse_key(s: &str) -> Option<(KeyModifiers, KeyCode)> {
    let parts: Vec<&str> = s.split('+').collect();
    let mut mods = KeyModifiers::NONE;
    let code_str = parts.last()?;

    for part in &parts[..parts.len() - 1] {
        match *part {
            "ctrl" | "control" => mods |= KeyModifiers::CONTROL,
            "shift" => mods |= KeyModifiers::SHIFT,
            "alt" => mods |= KeyModifiers::ALT,
            _ => {}
        }
    }

    let code = match *code_str {
        "enter" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "backspace" => KeyCode::Backspace,
        "delete" => KeyCode::Delete,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "space" => KeyCode::Char(' '),
        c if c.len() == 1 => KeyCode::Char(c.chars().next().unwrap()),
        _ => return None,
    };
    Some((mods, code))
}

pub fn handle_event(event: Event) -> Option<InputAction> {
    handle_event_with_bindings_moded(event, None, InputMode::Insert)
}

pub fn handle_event_with_bindings(
    event: Event,
    bindings: Option<&HashMap<(KeyModifiers, KeyCode), InputAction>>,
) -> Option<InputAction> {
    handle_event_with_bindings_moded(event, bindings, InputMode::Insert)
}

pub fn handle_event_with_bindings_moded(
    event: Event,
    bindings: Option<&HashMap<(KeyModifiers, KeyCode), InputAction>>,
    mode: InputMode,
) -> Option<InputAction> {
    match event {
        Event::Key(key) => handle_key_with_bindings(key, bindings, mode),
        _ => None,
    }
}

fn is_printable_char(c: char) -> bool {
    !c.is_control()
}

fn is_text_modifier(modifiers: KeyModifiers) -> bool {
    modifiers == KeyModifiers::NONE || modifiers == KeyModifiers::SHIFT
}

pub(crate) fn handle_key_with_bindings(
    key: KeyEvent,
    bindings: Option<&HashMap<(KeyModifiers, KeyCode), InputAction>>,
    mode: InputMode,
) -> Option<InputAction> {
    let map = bindings.unwrap_or(&DEFAULT_BINDINGS);

    let key_tuple = (key.modifiers, key.code);
    debug_log!(
        "key event: modifiers={:?}, code={:?}, mode={:?}",
        key.modifiers,
        key.code,
        mode
    );

    match mode {
        InputMode::Insert => {
            // Insert mode treats bare chars as text; only modifier combos and special keys bind.
            let is_bare_char = matches!(key.code, KeyCode::Char(c)
                if key.modifiers == KeyModifiers::NONE && is_printable_char(c));
            // Default built-in Shift+letter bindings are text in Insert unless the user bound them.
            let is_text_key = matches!(key.code, KeyCode::Char(c)
                if is_text_modifier(key.modifiers) && is_printable_char(c));
            // A built-in Shift+letter stays composed text even when a resolved map is passed
            // (`App::on_key` always passes one); an explicit user binding still wins.
            let is_builtin_text_key = is_text_key
                && (map.get(&key_tuple) == DEFAULT_BINDINGS.get(&key_tuple)
                    || map.get(&key_tuple) == VIM_BINDINGS.get(&key_tuple));

            if let Some(action) = map.get(&key_tuple) {
                if is_bare_char || is_normal_only(action) || is_builtin_text_key {
                    debug_log!("insert mode: skipping bare char binding: {:?}", action);
                } else {
                    debug_log!("insert mode: matched binding: {:?}", action);
                    return Some(action.clone());
                }
            }
            if let Some(_user_bindings) = bindings {
                if let Some(action) = DEFAULT_BINDINGS.get(&key_tuple) {
                    if is_bare_char || is_normal_only(action) || is_text_key {
                        debug_log!("insert mode: skipping bare char default: {:?}", action);
                    } else {
                        debug_log!("insert mode: fallback to default: {:?}", action);
                        return Some(action.clone());
                    }
                }
            }
            if let KeyCode::Char(c) = key.code {
                if is_printable_char(c) && is_text_modifier(key.modifiers) {
                    debug_log!("insert mode: passing char as Char action: {:?}", c);
                    return Some(InputAction::Char(c));
                }
            }
            debug_log!("insert mode: key not handled");
            None
        }
        InputMode::Normal => {
            if let Some(action) = map.get(&key_tuple) {
                debug_log!("normal mode: matched binding: {:?}", action);
                return Some(action.clone());
            }
            if let Some(_user_bindings) = bindings {
                if let Some(action) = DEFAULT_BINDINGS.get(&key_tuple) {
                    debug_log!("normal mode: fallback to default: {:?}", action);
                    return Some(action.clone());
                }
            }
            debug_log!("normal mode: key not handled");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, KeyModifiers};
    use std::collections::BTreeSet;

    fn make_key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn c001_bare_tab_owns_composer_cycle_in_both_modes() {
        let tab = make_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(
            handle_key_with_bindings(tab, None, InputMode::Insert),
            Some(InputAction::ToggleComposerMode)
        );
        assert_eq!(
            handle_key_with_bindings(tab, None, InputMode::Normal),
            Some(InputAction::ToggleComposerMode)
        );
        let ctrl_g = make_key(KeyCode::Char('g'), KeyModifiers::CONTROL);
        assert_eq!(
            handle_key_with_bindings(ctrl_g, None, InputMode::Insert),
            Some(InputAction::ToggleComposerMode)
        );
        assert_eq!(
            handle_key_with_bindings(ctrl_g, None, InputMode::Normal),
            Some(InputAction::ToggleComposerMode)
        );
        let ctrl_a = make_key(KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(
            handle_key_with_bindings(ctrl_a, None, InputMode::Insert),
            Some(InputAction::SwitchAgent)
        );
        assert_eq!(
            handle_key_with_bindings(ctrl_a, None, InputMode::Normal),
            Some(InputAction::SwitchAgent)
        );
        for bindings in [default_bindings(), vim_bindings()] {
            let tab_actions: Vec<_> = bindings
                .iter()
                .filter(|((mods, code), _)| *mods == KeyModifiers::NONE && *code == KeyCode::Tab)
                .map(|(_, action)| action.clone())
                .collect();
            assert_eq!(tab_actions, vec![InputAction::ToggleComposerMode]);
            for forbidden in ['i', 'h', 'm', 'j'] {
                assert_ne!(
                    bindings.get(&(KeyModifiers::CONTROL, KeyCode::Char(forbidden))),
                    Some(&InputAction::SwitchAgent),
                    "SwitchAgent must not use terminal-ambiguous Ctrl+{forbidden}"
                );
            }
        }
    }

    #[test]
    fn test_shift_char_insert_mode() {
        let key = make_key(KeyCode::Char('A'), KeyModifiers::SHIFT);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('A')));
    }

    #[test]
    fn test_shift_punctuation_insert_mode() {
        let key = make_key(KeyCode::Char('!'), KeyModifiers::SHIFT);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('!')));

        let key = make_key(KeyCode::Char('?'), KeyModifiers::SHIFT);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('?')));

        let key = make_key(KeyCode::Char('_'), KeyModifiers::SHIFT);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('_')));
    }

    #[test]
    fn test_ctrl_p_returns_cycle_model_forward() {
        let key = make_key(KeyCode::Char('p'), KeyModifiers::CONTROL);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::CycleModelForward));
    }

    #[test]
    fn test_ctrl_alt_p_returns_cycle_model_backward() {
        let key = make_key(
            KeyCode::Char('p'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        );
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::CycleModelBackward));
    }

    #[test]
    fn ctrl_alt_m_is_not_a_chord() {
        let key = make_key(
            KeyCode::Char('m'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        );
        assert_ne!(
            handle_key_with_bindings(key, None, InputMode::Insert),
            Some(InputAction::CycleModelBackward),
            "Ctrl+Alt+M must not resolve to model cycling; use Ctrl+Alt+P"
        );
    }

    #[test]
    fn the_retired_ctrl_alt_w_no_longer_opens_the_panel_manager() {
        let key = make_key(
            KeyCode::Char('w'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        );
        for mode in [InputMode::Insert, InputMode::Normal] {
            assert_ne!(
                handle_key_with_bindings(key, None, mode),
                Some(InputAction::OpenPanelManager),
                "the retired chord must not reach the panel manager in {mode:?}"
            );
        }
    }

    #[test]
    fn the_panel_manager_is_reachable_from_shift_s_in_normal_only() {
        for modifiers in [KeyModifiers::SHIFT, KeyModifiers::NONE] {
            let key = make_key(KeyCode::Char('S'), modifiers);
            assert_eq!(
                handle_key_with_bindings(key, None, InputMode::Normal),
                Some(InputAction::OpenPanelManager),
                "the panel manager must be reachable in Normal mode"
            );
            assert!(
                !matches!(
                    handle_key_with_bindings(key, None, InputMode::Insert),
                    Some(InputAction::OpenPanelManager)
                ),
                "the panel manager must not steal the letter S mid-word"
            );
        }
    }

    #[test]
    fn bare_ctrl_w_still_closes_the_session() {
        let key = make_key(KeyCode::Char('w'), KeyModifiers::CONTROL);
        assert_eq!(
            handle_key_with_bindings(key, None, InputMode::Insert),
            Some(InputAction::CloseSession)
        );
    }

    #[test]
    fn test_shift_enter_returns_newline() {
        let key = make_key(KeyCode::Enter, KeyModifiers::SHIFT);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Newline));
    }

    #[test]
    fn test_shift_tab_returns_toggle_permission_mode() {
        let key = make_key(KeyCode::Tab, KeyModifiers::SHIFT);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::TogglePermissionMode));
    }

    #[test]
    fn test_custom_shift_binding_wins_over_char() {
        use std::collections::HashMap;
        let mut custom_bindings = HashMap::new();
        custom_bindings.insert((KeyModifiers::SHIFT, KeyCode::Char('A')), InputAction::Help);
        let key = make_key(KeyCode::Char('A'), KeyModifiers::SHIFT);
        let result = handle_key_with_bindings(key, Some(&custom_bindings), InputMode::Insert);
        assert_eq!(result, Some(InputAction::Help));
    }

    #[test]
    fn test_bare_slash_inserts_char_in_insert_mode() {
        let key = make_key(KeyCode::Char('/'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('/')));
    }

    #[test]
    fn test_bare_question_inserts_char_in_insert_mode() {
        let key = make_key(KeyCode::Char('?'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('?')));
    }

    #[test]
    fn test_bare_g_inserts_char_in_insert_mode() {
        let key = make_key(KeyCode::Char('g'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('g')));
    }

    #[test]
    fn test_bare_j_inserts_char_in_insert_mode() {
        let key = make_key(KeyCode::Char('j'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('j')));
    }

    #[test]
    fn test_bare_k_inserts_char_in_insert_mode() {
        let key = make_key(KeyCode::Char('k'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('k')));
    }

    #[test]
    fn shift_f_opens_picker_in_normal_only() {
        for modifiers in [KeyModifiers::SHIFT, KeyModifiers::NONE] {
            let key = make_key(KeyCode::Char('F'), modifiers);
            assert_eq!(
                handle_key_with_bindings(key, None, InputMode::Normal),
                Some(InputAction::OpenProjectPicker),
                "Shift+F must open the picker in Normal (modifiers={modifiers:?})"
            );
        }
        let shifted = make_key(KeyCode::Char('F'), KeyModifiers::SHIFT);
        assert_eq!(
            handle_key_with_bindings(shifted, None, InputMode::Insert),
            Some(InputAction::Char('F')),
            "Shift+F must type text while composing"
        );
        let chord = make_key(KeyCode::Char('\\'), KeyModifiers::CONTROL);
        assert_ne!(
            handle_key_with_bindings(chord, None, InputMode::Insert),
            Some(InputAction::OpenProjectPicker),
            "Ctrl+\\ must not open the picker in Insert mode"
        );
        assert_ne!(
            handle_key_with_bindings(chord, None, InputMode::Normal),
            Some(InputAction::OpenProjectPicker),
            "Ctrl+\\ must not open the picker in Normal mode"
        );
    }

    #[test]
    fn panel_toggles_are_normal_only_in_both_builtin_maps() {
        for vim_mode in [false, true] {
            let map = build_bindings(None, vim_mode);
            for (ch, expected) in [
                ('[', InputAction::ToggleLeftRepos),
                (']', InputAction::ToggleRightSession),
                ('\\', InputAction::ToggleFocusView),
            ] {
                assert_eq!(
                    handle_key_with_bindings(
                        make_key(KeyCode::Char(ch), KeyModifiers::NONE),
                        Some(&map),
                        InputMode::Normal
                    ),
                    Some(expected),
                    "{ch:?} must resolve in Normal (vim_mode={vim_mode})"
                );
                assert_eq!(
                    handle_key_with_bindings(
                        make_key(KeyCode::Char(ch), KeyModifiers::NONE),
                        Some(&map),
                        InputMode::Insert
                    ),
                    Some(InputAction::Char(ch)),
                    "{ch:?} must stay text in Insert (vim_mode={vim_mode})"
                );
            }
        }
    }

    #[test]
    fn backslash_toggles_focus_view_and_picker_keeps_f_and_shift_f() {
        for vim_mode in [false, true] {
            let map = build_bindings(None, vim_mode);
            for (modifiers, code) in [
                (KeyModifiers::NONE, KeyCode::Char('F')),
                (KeyModifiers::SHIFT, KeyCode::Char('F')),
            ] {
                assert_eq!(
                    handle_key_with_bindings(
                        make_key(code, modifiers),
                        Some(&map),
                        InputMode::Normal
                    ),
                    Some(InputAction::OpenProjectPicker),
                    "F/Shift+F must still open the picker (vim_mode={vim_mode})"
                );
            }
            assert_ne!(
                handle_key_with_bindings(
                    make_key(KeyCode::Char('\\'), KeyModifiers::NONE),
                    Some(&map),
                    InputMode::Normal
                ),
                Some(InputAction::OpenProjectPicker),
                "bare backslash is no longer the picker (vim_mode={vim_mode})"
            );
            assert_ne!(
                handle_key_with_bindings(
                    make_key(KeyCode::Char('\\'), KeyModifiers::CONTROL),
                    Some(&map),
                    InputMode::Normal
                ),
                Some(InputAction::OpenProjectPicker)
            );
            assert_ne!(
                handle_key_with_bindings(
                    make_key(KeyCode::Char('\\'), KeyModifiers::CONTROL),
                    Some(&map),
                    InputMode::Insert
                ),
                Some(InputAction::OpenProjectPicker)
            );
        }
    }

    #[test]
    fn help_documents_panel_toggles_and_keeps_the_picker_on_shift_f() {
        let normal = help_entries_for_mode(HelpMode::Normal);
        for (key, needle) in [("[", "Repos"), ("]", "Session"), ("\\", "focus view")] {
            let rows: Vec<_> = normal.iter().filter(|entry| entry.key == key).collect();
            assert_eq!(rows.len(), 1, "exactly one Normal help row for {key:?}");
            assert!(
                rows[0].action.contains(needle),
                "the {key:?} row must describe {needle:?}: {:?}",
                rows[0].action
            );
        }
        assert!(
            !normal
                .iter()
                .any(|entry| entry.key == "\\" && entry.action.contains("project picker")),
            "bare backslash must not still advertise the project picker"
        );
        assert!(
            normal
                .iter()
                .any(|entry| entry.key == "Shift+F" && entry.action.contains("project picker")),
            "the project picker keeps its Shift+F row"
        );
    }

    #[test]
    fn space_is_not_help_and_question_mark_remains_help() {
        let space = make_key(KeyCode::Char(' '), KeyModifiers::NONE);
        for mode in [InputMode::Normal, InputMode::Insert] {
            assert_ne!(
                handle_key_with_bindings(space, None, mode),
                Some(InputAction::Help),
                "bare space must never open help in {mode:?}"
            );
        }
        assert_eq!(
            handle_key_with_bindings(space, None, InputMode::Insert),
            Some(InputAction::Char(' ')),
            "space remains text in Insert"
        );
        let question = make_key(KeyCode::Char('?'), KeyModifiers::NONE);
        assert_eq!(
            handle_key_with_bindings(question, None, InputMode::Normal),
            Some(InputAction::Help),
            "? remains help in Normal mode"
        );
        assert_eq!(
            handle_key_with_bindings(question, None, InputMode::Insert),
            Some(InputAction::Char('?')),
            "? is text in Insert mode"
        );
    }

    #[test]
    fn sidebar_focus_keeps_a_reachable_chord() {
        let key = make_key(
            KeyCode::Char('s'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        );
        assert_eq!(
            handle_key_with_bindings(key, None, InputMode::Normal),
            Some(InputAction::FocusSidebar)
        );
    }

    #[test]
    fn test_bare_chars_trigger_in_normal_mode() {
        let key = make_key(KeyCode::Char('g'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Normal);
        assert_eq!(result, Some(InputAction::GoToTop));

        let key = make_key(KeyCode::Char('?'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Normal);
        assert_eq!(result, Some(InputAction::Help));

        let key = make_key(KeyCode::Char('j'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Normal);
        assert_eq!(result, Some(InputAction::NavigateDown));

        let key = make_key(KeyCode::Char('k'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Normal);
        assert_eq!(result, Some(InputAction::NavigateUp));
    }

    #[test]
    fn test_ctrl_combo_still_works_in_insert_mode() {
        let key = make_key(KeyCode::Char('l'), KeyModifiers::CONTROL);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::SelectModel));
    }

    #[test]
    fn test_custom_bare_char_binding_ignored_in_insert_mode() {
        use std::collections::HashMap;
        let mut custom = HashMap::new();
        custom.insert((KeyModifiers::NONE, KeyCode::Char('x')), InputAction::Help);
        let key = make_key(KeyCode::Char('x'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, Some(&custom), InputMode::Insert);
        assert_eq!(result, Some(InputAction::Char('x')));
    }

    #[test]
    fn test_custom_bare_char_binding_works_in_normal_mode() {
        use std::collections::HashMap;
        let mut custom = HashMap::new();
        custom.insert((KeyModifiers::NONE, KeyCode::Char('x')), InputAction::Help);
        let key = make_key(KeyCode::Char('x'), KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, Some(&custom), InputMode::Normal);
        assert_eq!(result, Some(InputAction::Help));
    }

    /// Ctrl+T opens the pending-work overlay from Insert and Normal modes.
    #[test]
    fn ctrl_t_opens_the_tasks_overlay_in_both_modes() {
        for mode in [InputMode::Insert, InputMode::Normal] {
            let key = make_key(KeyCode::Char('t'), KeyModifiers::CONTROL);
            assert_eq!(
                handle_key_with_bindings(key, None, mode),
                Some(InputAction::ToggleTasksList),
                "Ctrl+T must open the tasks overlay in {mode:?}"
            );
        }
    }

    #[test]
    fn capital_t_composes_text_in_insert_mode() {
        for modifiers in [KeyModifiers::SHIFT, KeyModifiers::NONE] {
            let key = make_key(KeyCode::Char('T'), modifiers);
            assert_eq!(
                handle_key_with_bindings(key, None, InputMode::Insert),
                Some(InputAction::Char('T')),
                "a capital T must compose text, not open the overlay \
                 (modifiers {modifiers:?})"
            );
        }
    }

    #[test]
    fn lowercase_t_is_not_the_tasks_overlay() {
        for mode in [InputMode::Insert, InputMode::Normal] {
            let key = make_key(KeyCode::Char('t'), KeyModifiers::NONE);
            assert_ne!(
                handle_key_with_bindings(key, None, mode),
                Some(InputAction::ToggleTasksList),
                "lowercase t must not open the tasks overlay in {mode:?}"
            );
        }
    }

    #[test]
    fn ctrl_t_is_the_only_spelling_of_the_tasks_overlay() {
        for vim_mode in [false, true] {
            let map = build_bindings(None, vim_mode);
            let spellings: Vec<(KeyModifiers, KeyCode)> = map
                .iter()
                .filter(|(_, action)| **action == InputAction::ToggleTasksList)
                .map(|(key, _)| *key)
                .collect();
            assert_eq!(
                spellings,
                vec![(KeyModifiers::CONTROL, KeyCode::Char('t'))],
                "vim_mode={vim_mode}: the overlay must have exactly one spelling, \\
                 Ctrl+T; found {spellings:?}"
            );
        }
        assert_eq!(
            ActionKey::from_input_action(&InputAction::ToggleTasksList),
            Some(ActionKey::ToggleTasksList),
            "the tasks overlay keeps its configurable action name"
        );
    }

    #[test]
    fn ctrl_b_toggles_sidebar_in_both_maps_and_modes() {
        for insert in [false, true] {
            let key = make_key(KeyCode::Char('b'), KeyModifiers::CONTROL);
            let mode = if insert {
                InputMode::Insert
            } else {
                InputMode::Normal
            };
            assert_eq!(
                handle_key_with_bindings(key, None, mode),
                Some(InputAction::ToggleSidebar),
                "Ctrl+B must toggle the sidebar (insert={insert})"
            );
        }
    }

    #[test]
    fn ctrl_t_is_not_still_bound_to_the_sidebar() {
        for insert in [false, true] {
            let key = make_key(KeyCode::Char('t'), KeyModifiers::CONTROL);
            let mode = if insert {
                InputMode::Insert
            } else {
                InputMode::Normal
            };
            assert_ne!(
                handle_key_with_bindings(key, None, mode),
                Some(InputAction::ToggleSidebar),
                "Ctrl+T must not still reach ToggleSidebar (insert={insert})"
            );
        }
    }

    #[test]
    fn test_esc_returns_cancel_in_insert_mode() {
        let key = make_key(KeyCode::Esc, KeyModifiers::NONE);
        let result = handle_key_with_bindings(key, None, InputMode::Insert);
        assert_eq!(result, Some(InputAction::Cancel));
    }

    #[test]
    fn configurable_action_catalog_is_exhaustive() {
        let descriptors = ActionKey::descriptors();
        assert_eq!(descriptors.len(), ActionKey::all().len());
        assert!(descriptors.iter().all(|descriptor| {
            descriptor.key.to_input_action().is_configurable()
                && !descriptor.label.is_empty()
                && !descriptor.description.is_empty()
        }));
        assert!(!InputAction::Char('x').is_configurable());
    }

    /// Cross-check `ActionKey::all()` against the serde round-trip of accepted action names.
    #[test]
    fn action_key_all_lists_every_configurable_action() {
        let all = ActionKey::all();
        let mut listed: BTreeSet<String> = BTreeSet::new();
        for key in all {
            assert!(
                listed.insert(serde_json::to_string(key).expect("ActionKey serializes")),
                "duplicate ActionKey in all(): {key:?}"
            );
        }
        assert_eq!(listed.len(), all.len(), "ActionKey::all() has duplicates");

        let from_all: BTreeSet<String> = all
            .iter()
            .map(|k| format!("{:?}", k.to_input_action()))
            .collect();
        assert_eq!(
            from_all.len(),
            ActionKey::descriptors().len(),
            "ActionKey::all() does not cover every configurable action"
        );
    }

    /// Built-in `Shift+<letter>` bindings must be composed text in Insert across both keymaps.
    #[test]
    fn builtin_shift_letters_are_composed_text_in_insert_mode() {
        let mut seen: BTreeSet<char> = BTreeSet::new();
        for vim_mode in [false, true] {
            let map = build_bindings(None, vim_mode);
            for letter in 'A'..='Z' {
                if !map.contains_key(&(KeyModifiers::SHIFT, KeyCode::Char(letter))) {
                    continue;
                }
                seen.insert(letter);
                let resolved = handle_key_with_bindings(
                    KeyEvent::new(KeyCode::Char(letter), KeyModifiers::SHIFT),
                    Some(&map),
                    InputMode::Insert,
                );
                assert!(
                    matches!(resolved, Some(InputAction::Char(_)) | None),
                    "Shift+{letter} must compose in Insert (vim_mode={vim_mode}), \
                     got {resolved:?}"
                );
            }
        }
        assert_eq!(
            seen,
            ['F', 'G', 'H', 'J', 'K', 'L', 'N', 'P', 'Q', 'S', 'W', 'X']
                .into_iter()
                .collect::<BTreeSet<char>>(),
            "the sweep must observe every built-in Shift-letter mnemonic"
        );
    }

    /// An explicit user binding for a shifted capital still fires in Insert.
    #[test]
    fn a_user_binding_for_a_shift_letter_still_fires_in_insert_mode() {
        let mut map = build_bindings(None, false);
        map.insert(
            (KeyModifiers::SHIFT, KeyCode::Char('Q')),
            InputAction::ToggleSidebar,
        );
        assert_eq!(
            handle_key_with_bindings(
                KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT),
                Some(&map),
                InputMode::Insert,
            ),
            Some(InputAction::ToggleSidebar),
            "a custom Shift+<letter> binding must still win over composed text"
        );
    }

    /// `Shift+G` reaches the prompt in Insert; `GoToBottom` remains reachable on Ctrl+End.
    #[test]
    fn shift_g_inserts_char_in_insert_mode() {
        let key = make_key(KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(
            handle_key_with_bindings(key, None, InputMode::Insert),
            Some(InputAction::Char('G'))
        );
    }

    /// `GoToBottom` remains reachable on Ctrl+End.
    #[test]
    fn go_to_bottom_reachable_from_insert_map() {
        let bindings = build_bindings(None, false);
        assert!(
            bindings.values().any(|a| *a == InputAction::GoToBottom),
            "GoToBottom lost its default binding in the Insert map"
        );
    }

    /// Every advertised chord resolves to the action it advertises in the mode it is
    /// advertised under. Conditional entries and `InputAction::Char` are exempt from
    /// label comparison but must still resolve.
    #[test]
    fn documented_keys_resolve_in_the_active_map() {
        let mut unbound: Vec<String> = Vec::new();
        let mut mislabelled: Vec<String> = Vec::new();
        for mode in [HelpMode::Normal, HelpMode::Insert] {
            for vim_mode in [false, true] {
                let active = build_bindings(None, vim_mode);
                for entry in help_entries_for_mode(mode) {
                    if !vim_mode && entry.condition.is_some_and(|c| c.contains("vim mode")) {
                        continue;
                    }
                    let Some((modifiers, code)) = parse_key(&entry.key.to_lowercase()) else {
                        continue;
                    };
                    // Composer-claimed letters resolve in the composer, not the app map; their rows
                    // are audited against the claim table by `every_claimed_composer_letter_has_a_help_row`.
                    if mode == HelpMode::Normal && composer_claims_key(modifiers, code) {
                        continue;
                    }
                    // Space is handled by the App before the binding map, not an InputAction (ADR-0100).
                    if mode == HelpMode::Normal && code == KeyCode::Char(' ') {
                        continue;
                    }
                    let spellings = key_spellings(modifiers, code);
                    let input_mode = match mode {
                        HelpMode::Normal => InputMode::Normal,
                        _ => InputMode::Insert,
                    };
                    let mut resolved: Vec<InputAction> = Vec::new();
                    for (mods, candidate) in spellings {
                        if let Some(action) = handle_key_with_bindings(
                            KeyEvent::new(candidate, mods),
                            Some(&active),
                            input_mode,
                        ) {
                            if !resolved.contains(&action) {
                                resolved.push(action);
                            }
                        }
                    }
                    if resolved.is_empty() {
                        unbound.push(format!(
                            "{mode:?} {:?} ({:?}, vim_mode={vim_mode}) is unbound",
                            entry.key, entry.action
                        ));
                        continue;
                    }
                    if entry.condition.is_some() {
                        continue;
                    }
                    if !resolved.iter().any(|a| advertises(entry.action, a)) {
                        mislabelled.push(format!(
                            "{mode:?} {:?} advertises {:?} but performs {} \
                             (vim_mode={vim_mode})",
                            entry.key,
                            entry.action,
                            resolved
                                .iter()
                                .map(|a| format!("{a:?}"))
                                .collect::<Vec<_>>()
                                .join(" or "),
                        ));
                    }
                }
            }
        }
        assert!(
            unbound.is_empty() && mislabelled.is_empty(),
            "help rows that do not match the binding table:\n  unbound: {:#?}\n  \
             mislabelled: {:#?}",
            unbound,
            mislabelled
        );
    }

    /// Whether the composer claim table owns this letter in Normal mode.
    fn composer_claims_key(modifiers: KeyModifiers, code: KeyCode) -> bool {
        crate::composer_claims::claim_for(modifiers, code).is_some()
    }

    /// Every composer-claimed letter has a Normal-mode help row (the other half of the I6 exemption).
    #[test]
    fn every_claimed_composer_letter_has_a_help_row() {
        let normal = help_entries_for_mode(HelpMode::Normal);
        for claim in crate::composer_claims::COMPOSER_CLAIMS {
            let key = claim.key.to_string();
            assert!(
                normal.iter().any(|entry| entry.key == key),
                "the composer claims {key:?} but the Normal-mode help has no row \
                 for it"
            );
        }
    }

    #[test]
    fn the_help_does_not_advertise_bare_a_as_the_sidebars_gesture() {
        for entry in default_help_entries() {
            assert!(
                !(entry.key == "a" && entry.action.to_ascii_lowercase().contains("sidebar")),
                "the help still advertises bare `a` as a sidebar gesture: \
                 key {:?}, action {:?}",
                entry.key,
                entry.action
            );
        }
    }

    /// Plausible terminal spellings of a shifted letter; audits the binding table, not terminal trivia.
    fn key_spellings(modifiers: KeyModifiers, code: KeyCode) -> Vec<(KeyModifiers, KeyCode)> {
        let mut spellings: Vec<(KeyModifiers, KeyCode)> = vec![(modifiers, code)];
        if let KeyCode::Char(c) = code {
            if c.is_ascii_alphabetic() {
                let upper = KeyCode::Char(c.to_ascii_uppercase());
                spellings.push((modifiers, upper));
                if !modifiers.contains(KeyModifiers::SHIFT) {
                    spellings.push((modifiers | KeyModifiers::SHIFT, upper));
                }
            }
        }
        spellings
    }

    /// Whether `advertised` help prose names `action`; compares canonical labels with
    /// trailing key hints stripped, by substring so qualified rows match.
    fn advertises(advertised: &str, action: &InputAction) -> bool {
        let Some(key) = ActionKey::from_input_action(action) else {
            return true;
        };
        let label = key.label();
        let core = label.split(" (").next().unwrap_or(label).trim();
        advertised
            .to_ascii_lowercase()
            .contains(&core.to_ascii_lowercase())
    }

    /// Proves the I6 assertion rejects a mismatched label.
    #[test]
    fn i6_advertisement_check_rejects_a_mislabelled_action() {
        assert!(
            !advertises("Toggle sidebar", &InputAction::ToggleTasksList),
            "advertises() must reject prose naming a different action"
        );
        assert!(
            advertises(
                "Toggle tasks (todos, subagents, jobs)",
                &InputAction::ToggleTasksList
            ),
            "advertises() must accept prose naming the action"
        );
        assert!(advertises("Type ?", &InputAction::Char('?')));
    }

    #[test]
    fn custom_bindings_round_trip_new_editor_actions() {
        let config: KeybindConfig = serde_json::from_str(
            r#"{"bindings":{"ctrl+e":"external_editor","ctrl+o":"open_diff"}}"#,
        )
        .expect("action keys deserialize");
        let bindings = build_bindings(Some(&config), false);
        assert_eq!(
            bindings.get(&(KeyModifiers::CONTROL, KeyCode::Char('e'))),
            Some(&InputAction::ExternalEditor)
        );
        assert_eq!(
            bindings.get(&(KeyModifiers::CONTROL, KeyCode::Char('o'))),
            Some(&InputAction::OpenDiff)
        );
    }

    #[test]
    fn test_help_builder_includes_insert_mode_modifier_shortcuts() {
        let entries = help_entries_for_mode(HelpMode::Insert);
        let keys: Vec<&str> = entries.iter().map(|e| e.key).collect();
        assert!(keys.contains(&"Ctrl+L"), "missing Ctrl+L in insert help");
        assert!(keys.contains(&"Ctrl+T"), "missing Ctrl+T in insert help");
        assert!(keys.contains(&"Ctrl+P"), "missing Ctrl+P in insert help");
        assert!(keys.contains(&"Ctrl+S"), "missing Ctrl+S in insert help");
        assert!(keys.contains(&"Ctrl+R"), "missing Ctrl+R in insert help");
        assert!(keys.contains(&"Ctrl+Y"), "missing Ctrl+Y in insert help");
        assert!(
            keys.contains(&"Ctrl+Alt+F"),
            "missing Ctrl+Alt+F in insert help"
        );
    }

    #[test]
    fn test_help_builder_qualifies_bare_printable_keys_by_mode() {
        let entries = help_entries_for_mode(HelpMode::Insert);
        let q_entry = entries.iter().find(|e| e.key == "?");
        assert!(q_entry.is_some(), "insert mode should document '?'");
        assert!(
            q_entry.unwrap().action.contains("Type"),
            "insert mode '?' should say 'Type ?', got: {}",
            q_entry.unwrap().action
        );

        let entries = help_entries_for_mode(HelpMode::Normal);
        let q_entry = entries.iter().find(|e| e.key == "?");
        assert!(q_entry.is_some(), "normal mode should document '?'");
        assert_eq!(
            q_entry.unwrap().action,
            ActionKey::Help.label(),
            "normal mode '?' must use the canonical label"
        );

        let entries = help_entries_for_mode(HelpMode::Insert);
        let slash_entry = entries.iter().find(|e| e.key == "/");
        assert!(slash_entry.is_some(), "insert mode should document '/'");
        assert!(
            slash_entry.unwrap().action.contains("Type"),
            "insert mode '/' should say 'Type /', got: {}",
            slash_entry.unwrap().action
        );
    }

    #[test]
    fn test_build_help_lines_insert_mode_shows_insert_first() {
        let lines = build_help_lines(false, HelpMode::Insert, HelpRoute::Command);
        let insert_header = lines.iter().position(|l| l.contains("Insert Mode"));
        let normal_header = lines.iter().position(|l| l.contains("Normal Mode"));
        assert!(insert_header.is_some(), "should have Insert Mode section");
        assert!(normal_header.is_some(), "should have Normal Mode section");
        assert!(
            insert_header.unwrap() < normal_header.unwrap(),
            "Insert Mode section should come before Normal Mode"
        );
    }

    #[test]
    fn test_build_help_lines_normal_mode_shows_normal_first() {
        let lines = build_help_lines(false, HelpMode::Normal, HelpRoute::Command);
        let insert_header = lines.iter().position(|l| l.contains("Insert Mode"));
        let normal_header = lines.iter().position(|l| l.contains("Normal Mode"));
        assert!(insert_header.is_some());
        assert!(normal_header.is_some());
        assert!(
            normal_header.unwrap() < insert_header.unwrap(),
            "Normal Mode section should come before Insert Mode"
        );
    }

    #[test]
    fn test_build_help_lines_vim_mode_includes_vim_keys() {
        let lines = build_help_lines(true, HelpMode::Normal, HelpRoute::Command);
        let text = lines.join("\n");
        assert!(
            text.contains("vim mode"),
            "vim help should mention vim mode"
        );
        assert!(
            text.contains("i"),
            "vim help should include 'i' for focus prompt"
        );
        assert!(
            text.contains(":"),
            "vim help should include ':' for command mode"
        );
    }

    #[test]
    fn test_build_help_lines_no_vim_hides_vim_only_keys() {
        let lines = build_help_lines(false, HelpMode::Normal, HelpRoute::Command);
        let text = lines.join("\n");
        let normal_section_start = text.find("Normal Mode").unwrap();
        let normal_section = &text[normal_section_start..];
        assert!(
            !normal_section.contains("(vim mode)"),
            "non-vim help should not show vim mode conditions"
        );
    }

    #[test]
    fn test_build_help_lines_command_mode_section() {
        let lines = build_help_lines(false, HelpMode::Command, HelpRoute::Command);
        let text = lines.join("\n");
        assert!(
            text.contains("Command Mode"),
            "should have Command Mode section"
        );
        assert!(text.contains("Start slash command"));
        assert!(text.contains("Complete"));
    }

    #[test]
    fn test_build_help_lines_dialog_mode_section() {
        let lines = build_help_lines(false, HelpMode::Dialog, HelpRoute::Command);
        let text = lines.join("\n");
        assert!(
            text.contains("Dialog Mode"),
            "should have Dialog Mode section"
        );
        assert!(text.contains("Close/cancel"));
        assert!(text.contains("Accept/confirm"));
    }

    #[test]
    fn test_help_entries_for_mode_filters_correctly() {
        let insert_entries = help_entries_for_mode(HelpMode::Insert);
        assert!(insert_entries.iter().all(|e| e.mode == HelpMode::Insert));

        let normal_entries = help_entries_for_mode(HelpMode::Normal);
        assert!(normal_entries.iter().all(|e| e.mode == HelpMode::Normal));

        let command_entries = help_entries_for_mode(HelpMode::Command);
        assert!(command_entries.iter().all(|e| e.mode == HelpMode::Command));

        let dialog_entries = help_entries_for_mode(HelpMode::Dialog);
        assert!(dialog_entries.iter().all(|e| e.mode == HelpMode::Dialog));
    }

    /// Expand-all is bound in both maps, to the same action.
    #[test]
    fn the_expand_all_chord_is_bound_in_both_maps() {
        let chord = (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('o'),
        );
        for (name, map) in [
            ("default", build_bindings(None, false)),
            ("vim", build_bindings(None, true)),
        ] {
            assert_eq!(
                map.get(&chord),
                Some(&InputAction::ExpandAllDisclosures),
                "the expand-all chord must reach the expand-all action in the {name} map"
            );
        }
    }

    /// Expand-all uses Ctrl+Alt+O; Ctrl+Shift+O is undecodable in legacy xterm encoding.
    #[test]
    fn no_map_binds_a_control_shift_chord() {
        for (name, map) in [
            ("default", build_bindings(None, false)),
            ("vim", build_bindings(None, true)),
        ] {
            for (modifiers, code) in map.keys() {
                assert!(
                    !(modifiers.contains(KeyModifiers::CONTROL)
                        && modifiers.contains(KeyModifiers::SHIFT)),
                    "the {name} map binds {code:?} with CONTROL|SHIFT, which legacy \
                     xterm encoding cannot deliver — use CONTROL|ALT instead"
                );
            }
        }
    }

    /// Ctrl+O still opens the Workspace dashboard in both maps.
    #[test]
    fn the_workspace_dashboard_keeps_ctrl_o_in_both_maps() {
        let dashboard = (KeyModifiers::CONTROL, KeyCode::Char('o'));
        for (name, map) in [
            ("default", build_bindings(None, false)),
            ("vim", build_bindings(None, true)),
        ] {
            assert_eq!(
                map.get(&dashboard),
                Some(&InputAction::OpenWorkspaceDashboard),
                "the workspace dashboard must keep Ctrl+O in the {name} map"
            );
        }
    }

    #[test]
    fn ctrl_alt_t_cycles_the_thinking_level_in_both_maps() {
        let chord = (
            KeyModifiers::CONTROL | KeyModifiers::ALT,
            KeyCode::Char('t'),
        );
        for (name, map) in [
            ("default", build_bindings(None, false)),
            ("vim", build_bindings(None, true)),
        ] {
            assert_eq!(
                map.get(&chord),
                Some(&InputAction::CycleReasoningLevel),
                "the thinking-level chord must be bound in the {name} map"
            );
        }
    }

    #[test]
    fn the_thinking_level_chord_is_reachable_in_insert_and_normal() {
        let key = make_key(
            KeyCode::Char('t'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        );
        for mode in [InputMode::Insert, InputMode::Normal] {
            assert_eq!(
                handle_key_with_bindings(key, None, mode),
                Some(InputAction::CycleReasoningLevel),
                "the thinking-level chord must work in {mode:?}"
            );
        }
    }

    #[test]
    fn the_help_lists_the_thinking_level_chord() {
        let entry = default_help_entries()
            .into_iter()
            .find(|entry| entry.key == "Ctrl+Alt+T")
            .expect("the help must list the thinking-level chord");
        assert_eq!(entry.action, "Cycle thinking level");
    }
}
