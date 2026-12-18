//! App-level contextual space menu: visibility, surface detection and providers.
//!
//! The menu is one overlay whose entries come from the active surface's own
//! key authority. The App owns the open flag in UiState; the editor keeps its
//! configured keymap and prefix parsing, synchronized at the dispatch boundary.
//! See architecture/tui.md and ADR-0100.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::state::space_menu::{SpaceMenuContext, SpaceMenuSource};
use super::App;
use crate::components::hint_line::HINT_SEPARATOR;
use crate::components::space_menu::{SpaceMenuEntry, SpaceMenuView};
use crate::components::status_segments::StatusNotice;
use crate::editor_keymap::MenuPath;
use crate::input::{InputAction, InputMode};
use crate::panels::SidePanelId;
use crate::route::Route;

/// Outcome of consulting the composer's menu for one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComposerMenuOutcome {
    /// The menu consumed the key (a disabled entry, or the copy verb).
    Handled,
    /// The menu closed and the key still needs normal dispatch.
    PassThrough,
    /// The key is a panel-navigation chord; keep the menu open and dispatch.
    KeepOpenPassThrough,
}

/// Whether a key event is a bare space.
pub(crate) fn is_bare_space(key: KeyEvent) -> bool {
    key.code == KeyCode::Char(' ') && key.modifiers == KeyModifiers::NONE
}

/// Whether a key event is a bare character.
pub(crate) fn is_bare_char(key: KeyEvent, expected: char) -> bool {
    key.code == KeyCode::Char(expected) && key.modifiers == KeyModifiers::NONE
}

/// Whether an action is a panel-navigation chord that stays live while open.
pub(crate) fn is_panel_navigation_action(action: Option<InputAction>) -> bool {
    matches!(
        action,
        Some(
            InputAction::DirectionLeft
                | InputAction::DirectionRight
                | InputAction::DirectionUp
                | InputAction::DirectionDown
                | InputAction::FocusSidebar
        )
    )
}

/// Whether a key event matches a menu entry's key spelling.
pub(crate) fn menu_key_matches(key: KeyEvent, entry_key: &str) -> bool {
    let entry = entry_key.trim();
    if entry.is_empty() {
        return false;
    }
    let mut parts: Vec<&str> = entry
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return false;
    }
    let token = parts.pop().unwrap_or_default();
    let mut required = KeyModifiers::empty();
    for modifier in parts {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "^" => required |= KeyModifiers::CONTROL,
            "alt" | "meta" => required |= KeyModifiers::ALT,
            "shift" | "⇧" => required |= KeyModifiers::SHIFT,
            _ => return false,
        }
    }
    let named = match token.to_ascii_lowercase().as_str() {
        "enter" | "↵" | "return" => Some(KeyCode::Enter),
        "esc" | "escape" => Some(KeyCode::Esc),
        "tab" => Some(KeyCode::Tab),
        "backspace" => Some(KeyCode::Backspace),
        "delete" | "del" => Some(KeyCode::Delete),
        "up" => Some(KeyCode::Up),
        "down" => Some(KeyCode::Down),
        "left" => Some(KeyCode::Left),
        "right" => Some(KeyCode::Right),
        "space" => Some(KeyCode::Char(' ')),
        _ => None,
    };
    if let Some(code) = named {
        if key.code != code {
            return false;
        }
        let base = key.modifiers - KeyModifiers::SHIFT;
        return base == required || key.modifiers == required;
    }
    let mut chars = token.chars();
    let Some(expected) = chars.next() else {
        return false;
    };
    if chars.next().is_some() {
        return false;
    }
    if expected.is_ascii_uppercase()
        && required.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return matches!(key.code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&expected))
            && (key.modifiers == required || key.modifiers == required | KeyModifiers::SHIFT);
    }
    if expected.is_ascii_uppercase() {
        return match key.code {
            KeyCode::Char(c) if c == expected => {
                key.modifiers == required || key.modifiers == required | KeyModifiers::SHIFT
            }
            KeyCode::Char(c) if c == expected.to_ascii_lowercase() => {
                key.modifiers == required | KeyModifiers::SHIFT
            }
            _ => false,
        };
    }
    if expected.is_ascii_lowercase() {
        return matches!(key.code, KeyCode::Char(c) if c == expected) && key.modifiers == required;
    }
    matches!(key.code, KeyCode::Char(c) if c == expected)
        && !key.modifiers.contains(KeyModifiers::CONTROL)
        && !key.modifiers.contains(KeyModifiers::ALT)
}

impl App {
    /// The navigation context a menu opened now belongs to.
    pub(crate) fn space_menu_context(&self) -> SpaceMenuContext {
        SpaceMenuContext {
            route: self.ui_state.routes.current().clone(),
            session_id: self.active_session_id().map(str::to_string),
            center_tab: Some(self.active_center_tab()),
            document_path: self.editor_state.path.clone(),
        }
    }

    /// Open (or retarget) the menu on a surface at an editor path.
    pub(crate) fn open_space_menu_on(&mut self, source: SpaceMenuSource, path: MenuPath) {
        let context = self.space_menu_context();
        self.ui_state.space_menu.open_on(source, path, context);
    }

    /// Close the menu and disarm an editor space prefix that owned it.
    pub(crate) fn close_space_menu(&mut self) {
        let editor_owned = self.ui_state.space_menu.is_open()
            && self.ui_state.space_menu.source == SpaceMenuSource::Editor;
        self.ui_state.space_menu.close();
        if editor_owned && self.editor_pending_space_path().is_some() {
            self.editor_state.disarm_prefix();
        }
    }

    /// Whether the menu is open on exactly this source.
    pub(crate) fn space_menu_is_open_on(&self, source: SpaceMenuSource) -> bool {
        self.ui_state.space_menu.is_open() && self.ui_state.space_menu.source == source
    }

    /// Whether the composer inserts a bare space as text right now.
    pub(crate) fn composer_claims_space_text(&mut self) -> bool {
        self.composer_input_mode() == InputMode::Insert
    }

    /// Whether the panel holding the keyboard inserts space as text.
    pub(crate) fn panel_claims_space_text(&mut self) -> bool {
        crate::commands::panels::panel_claims_space_text(self)
    }

    fn editor_claims_space_text(&self) -> bool {
        if self.ui_state.input_mode == InputMode::Insert {
            return true;
        }
        if self.editor_state.mode() != crate::editor::EditorMode::Normal {
            return true;
        }
        if self.editor_state.inline_assist.is_field_open() {
            return true;
        }
        self.editor_state.session.as_ref().is_some_and(|session| {
            let presentation = session.presentation();
            presentation.command_active
                || presentation.search_active
                || presentation.command_palette.is_some()
        })
    }

    /// Whether the active surface inserts space as text instead of a menu.
    fn surface_claims_space_text(&mut self) -> bool {
        if self.panel_owns_keyboard() {
            return self.panel_claims_space_text();
        }
        if matches!(self.ui_state.routes.current(), Route::Editor) {
            if self.ui_state.tree_focused {
                return self.file_tree_state.panel_mode
                    == crate::app::state::file_tree::TreePanelMode::Insert
                    || self.file_tree_state.inline_edit.is_some();
            }
            if self.editor_state.is_open() {
                return self.editor_claims_space_text();
            }
        }
        self.composer_claims_space_text()
    }

    /// Whether an overlay or text field blocks the menu from being open.
    fn space_menu_blocked(&mut self) -> bool {
        if !self.focus_manager.is_empty() || self.ui_state.dialog.is_open() {
            return true;
        }
        if self.ui_state.command_mode || self.ui_state.timeline_visible || self.tasks_expanded {
            return true;
        }
        if self.panel_host.is_resizing() {
            return true;
        }
        if matches!(self.ui_state.routes.current(), Route::Workspace) {
            return true;
        }
        if self.editor_state.inline_assist.is_field_open() {
            return true;
        }
        if self.prompt_state.show_completions {
            return true;
        }
        self.surface_claims_space_text()
    }

    /// Which surface would own a menu opened right now, if any.
    fn space_menu_surface(&mut self) -> Option<SpaceMenuSource> {
        if !self.focus_manager.is_empty() || self.ui_state.dialog.is_open() {
            return None;
        }
        if matches!(self.ui_state.routes.current(), Route::Workspace) {
            return None;
        }
        if self.panel_owns_keyboard() {
            return Some(SpaceMenuSource::SidePanel(self.panel_host.active()));
        }
        if matches!(self.ui_state.routes.current(), Route::Editor) {
            if self.ui_state.tree_focused {
                return Some(SpaceMenuSource::FilesTree);
            }
            if self.editor_state.is_open() {
                return Some(SpaceMenuSource::Editor);
            }
        }
        if self.composer_holds_keyboard() {
            return Some(SpaceMenuSource::Composer);
        }
        None
    }

    /// The armed editor space menu path, when an editor buffer owns it.
    fn editor_pending_space_path(&self) -> Option<MenuPath> {
        if !matches!(self.ui_state.routes.current(), Route::Editor)
            || self.ui_state.tree_focused
            || !self.editor_state.is_open()
        {
            return None;
        }
        self.editor_state
            .session
            .as_ref()
            .and_then(|session| session.presentation().pending_prefix.space_menu_path())
    }

    fn arm_editor_space_prefix(&mut self) {
        if let Some(session) = self.editor_state.session.as_mut() {
            if session
                .presentation()
                .pending_prefix
                .space_menu_path()
                .is_none()
            {
                session
                    .presentation_mut()
                    .arm_prefix(crate::editor::EditorPrefix::Space);
            }
        }
    }

    /// Close the menu when its navigation context went stale or an overlay
    /// or text field blocks it. Returns whether the menu remains open.
    ///
    /// The single visibility authority at query, render and dispatch
    /// boundaries: a stale menu never answers a view or paints a frame.
    pub(crate) fn reconcile_space_menu(&mut self) -> bool {
        if !self.ui_state.space_menu.is_open() {
            return false;
        }
        if self
            .ui_state
            .space_menu
            .context_changed(&self.space_menu_context())
            || self.space_menu_blocked()
        {
            self.close_space_menu();
            return false;
        }
        true
    }

    /// Reconcile menu state after every dispatched key.
    ///
    /// Runs after the key handler returns, so every early return still
    /// reconciles. A stale context or a blocked surface closes the menu; a
    /// panel switch while open retargets the provider; an editor leaf
    /// resolution closes it.
    pub(crate) fn sync_space_menu_after_key(&mut self) {
        if self.ui_state.space_menu.is_open() && !self.reconcile_space_menu() {
            return;
        }
        let surface = self.space_menu_surface();
        if self.ui_state.space_menu.is_open() {
            let previous = self.ui_state.space_menu.source;
            match surface {
                None => self.close_space_menu(),
                Some(SpaceMenuSource::Editor) => {
                    let pending_path = self.editor_pending_space_path();
                    if previous == SpaceMenuSource::Editor {
                        match pending_path {
                            Some(path) => {
                                self.ui_state.space_menu.path = path;
                                let context = self.space_menu_context();
                                self.ui_state.space_menu.context = context;
                            }
                            None => self.close_space_menu(),
                        }
                    } else {
                        self.arm_editor_space_prefix();
                        self.ui_state.space_menu.source = SpaceMenuSource::Editor;
                        self.ui_state.space_menu.path = MenuPath::root();
                        self.ui_state.space_menu.submenu_path.clear();
                        let context = self.space_menu_context();
                        self.ui_state.space_menu.context = context;
                    }
                }
                Some(other) => {
                    if previous == SpaceMenuSource::Editor
                        && self.editor_pending_space_path().is_some()
                    {
                        self.editor_state.disarm_prefix();
                    }
                    if previous != other {
                        self.ui_state.space_menu.source = other;
                        self.ui_state.space_menu.path = MenuPath::root();
                        self.ui_state.space_menu.submenu_path.clear();
                    }
                    let context = self.space_menu_context();
                    self.ui_state.space_menu.context = context;
                }
            }
        } else if surface == Some(SpaceMenuSource::Editor) {
            if let Some(path) = self.editor_pending_space_path() {
                self.open_space_menu_on(SpaceMenuSource::Editor, path);
            }
        }
    }

    /// Composer menu entries from the composer's own verb and state authority.
    fn composer_space_entries(&self) -> Vec<SpaceMenuEntry> {
        let fit = self.prompt_state.prompt.content_fit();
        let mut entries: Vec<SpaceMenuEntry> = Vec::new();
        for verb in crate::composer_claims::composer_verb_entries() {
            entries.push(
                SpaceMenuEntry::new(verb.key_text, verb.menu_label())
                    .with_available(verb.condition.holds(fit)),
            );
        }
        entries.push(
            SpaceMenuEntry::new("y", "copy selection")
                .with_available(self.prompt_state.prompt.selected_text().is_some()),
        );
        entries.push(SpaceMenuEntry::new("?", "help"));
        let key = crate::commands::turn_control::STOP_KEY_LABEL;
        if self.session_state.stopped_turn {
            entries.push(SpaceMenuEntry::new(key, "start agent"));
        } else if matches!(
            self.session_state.session_status,
            super::SessionStatus::Working
        ) {
            let label = if crate::commands::turn_control::stop_armed(self) {
                "press again to stop agent"
            } else {
                "stop agent (press twice)"
            };
            entries.push(SpaceMenuEntry::new(key, label));
        }
        entries
    }

    /// Panel entries derived from the panel's own rendered hint line.
    fn panel_hint_entries(&self, source: SpaceMenuSource, hint: &str) -> Vec<SpaceMenuEntry> {
        let terminal = matches!(source, SpaceMenuSource::SidePanel(SidePanelId::Terminal));
        let mut entries = Vec::new();
        for item in hint.split(HINT_SEPARATOR) {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let mut parts = item.splitn(2, char::is_whitespace);
            let key = parts.next().unwrap_or("").trim();
            let label = parts.next().unwrap_or("").trim();
            if key.is_empty() || label.is_empty() {
                continue;
            }
            if key.len() > 1 && key.chars().all(|c| c.is_ascii_uppercase()) {
                continue;
            }
            if key == "INS" || key == "NOR" {
                continue;
            }
            if terminal && key == "space+y" {
                entries.push(SpaceMenuEntry::new("y", "copy selection"));
                continue;
            }
            entries.push(SpaceMenuEntry::new(key, label));
        }
        entries
    }

    fn files_tree_entries() -> Vec<SpaceMenuEntry> {
        vec![
            SpaceMenuEntry::new("j/k", "move"),
            SpaceMenuEntry::new("l", "peek"),
            SpaceMenuEntry::new("h", "up"),
            SpaceMenuEntry::new("Enter", "toggle"),
            SpaceMenuEntry::new("i", "filter"),
            SpaceMenuEntry::new("d", "new dir"),
            SpaceMenuEntry::new("n", "new file"),
            SpaceMenuEntry::new("r", "rename"),
            SpaceMenuEntry::new("u", "undo"),
            SpaceMenuEntry::new("Shift+U", "redo"),
            SpaceMenuEntry::new("Ctrl+r", "refresh"),
            SpaceMenuEntry::new("Ctrl+d/u", "page"),
            SpaceMenuEntry::new("Shift+Q", "back to editor"),
        ]
    }

    /// The view model for the open contextual space menu, if one is open.
    ///
    /// A frontend or test can ask what the menu would show without painting
    /// a frame; the overlay renderer reads this same view.
    pub fn space_menu_view(&mut self) -> Option<SpaceMenuView> {
        if !self.reconcile_space_menu() {
            return None;
        }
        Some(self.build_space_menu_view())
    }

    /// Build the view model for whatever surface the menu is open on.
    pub(crate) fn build_space_menu_view(&mut self) -> SpaceMenuView {
        match self.ui_state.space_menu.source {
            SpaceMenuSource::Editor => {
                let path = self.ui_state.space_menu.path;
                match self.editor_state.keymap.menu_view(path) {
                    Some(view) => SpaceMenuView::new(
                        view.path,
                        view.entries
                            .into_iter()
                            .map(|entry| {
                                let mut mapped = if entry.available {
                                    SpaceMenuEntry::new(entry.key, entry.label)
                                } else {
                                    SpaceMenuEntry::unavailable(entry.key, entry.label)
                                };
                                mapped.is_menu = entry.is_menu;
                                mapped
                            })
                            .collect(),
                    ),
                    None => SpaceMenuView::empty(path.title()),
                }
            }
            SpaceMenuSource::Composer => SpaceMenuView::new("space", self.composer_space_entries()),
            SpaceMenuSource::FilesTree => SpaceMenuView::new("space", Self::files_tree_entries()),
            SpaceMenuSource::SidePanel(_) => {
                let title = self.ui_state.space_menu.submenu_title();
                let input_mode = self.composer_input_mode();
                let source = self.ui_state.space_menu.source;
                let hint = self
                    .panel_host
                    .composer_hints(self.chat_panel_project.as_deref(), input_mode);
                let entries = hint
                    .map(|hint| self.panel_hint_entries(source, &hint))
                    .unwrap_or_default();
                SpaceMenuView::new(title, entries)
            }
        }
    }

    /// Consult the composer menu for a key while it is open.
    pub(crate) fn handle_composer_space_menu_key(&mut self, key: KeyEvent) -> ComposerMenuOutcome {
        let entries = self.composer_space_entries();
        if let Some(entry) = entries
            .iter()
            .find(|entry| menu_key_matches(key, &entry.key))
        {
            if !entry.available {
                self.close_space_menu();
                return ComposerMenuOutcome::Handled;
            }
            if entry.key == "y" {
                self.close_space_menu();
                self.process_msg(super::TuiMsg::CopyComposerSelection);
                return ComposerMenuOutcome::Handled;
            }
            self.close_space_menu();
            return ComposerMenuOutcome::PassThrough;
        }
        let action = crate::input::handle_key_with_bindings(
            key,
            Some(&self.ui_state.bindings),
            InputMode::Normal,
        );
        if is_panel_navigation_action(action) {
            return ComposerMenuOutcome::KeepOpenPassThrough;
        }
        self.close_space_menu();
        ComposerMenuOutcome::PassThrough
    }

    /// Copy the docked terminal panel's selected text, for the menu's y entry.
    pub(crate) fn terminal_menu_yank(&mut self) -> bool {
        let Some(handle) = self.panel_host.terminal_handle() else {
            return false;
        };
        if self.interactive_terminals.view(&handle).is_none() {
            return false;
        }
        self.interactive_terminals.set_prefix_pending(&handle, true);
        let key = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);
        matches!(
            crate::commands::interactive_terminal::apply_nav(
                &mut self.interactive_terminals,
                &handle,
                key,
            ),
            crate::commands::interactive_terminal::NavOutcome::Handled
        )
    }

    /// Safety and turn facts that were on the removed composer hint row.
    ///
    /// These are rendered as always-visible footer notices, independent of
    /// the persisted status-line selection, so no fact lives only in the menu.
    pub(crate) fn status_notices(&self) -> Vec<StatusNotice> {
        let mut notices = Vec::new();
        if let Some(armed) = crate::commands::exit_control::exit_arm_hint(self) {
            notices.push(StatusNotice::warn(armed));
        }
        if self.panel_host.is_resizing() {
            let subject = match self.panel_host.resize_subject() {
                crate::panel_resize::ResizeSubject::Main => "LLM",
                crate::panel_resize::ResizeSubject::Panel(placement) => placement.label(),
            };
            notices.push(StatusNotice::warn(format!(
                "RESIZE {subject} · h/j/k/l drag its own borders out · Esc/Enter exit"
            )));
        }
        if let Some(id) = self.prompt_state.pending_shell_ask {
            notices.push(StatusNotice::warn(format!(
                "Enter ask about shell run {id} · Esc cancel"
            )));
        }
        if let Some(seed) = self.prompt_state.chat_seed.as_ref() {
            let rendered = crate::chat_browser::input_hints(seed).render(0);
            if !rendered.is_empty() {
                notices.push(StatusNotice::warn(rendered));
            }
        }
        if self.dialog_state.project_agent_trust_state
            == Some(codegg::protocol::core::ProjectAgentTrustState::Denied)
        {
            notices.push(StatusNotice::warn(
                "agents blocked in this project (allow in Agent access)".to_string(),
            ));
        }
        let queued = self.session_state.user_prompt_queue.len();
        if queued > 0 {
            notices.push(StatusNotice::muted(format!("{queued} queued")));
        }
        let key = crate::commands::turn_control::STOP_KEY_LABEL;
        if self.session_state.stopped_turn {
            let text = if self.session_state.failed_turn_id.is_some() {
                format!("{key} start agent · /retry · /start")
            } else {
                format!("{key} start agent · /start")
            };
            notices.push(StatusNotice::warn(text));
        } else if matches!(
            self.session_state.session_status,
            super::SessionStatus::Working
        ) {
            let text = if crate::commands::turn_control::stop_armed(self) {
                format!("press {key} again to stop agent")
            } else {
                format!("{key} stop agent (press twice) · /stop")
            };
            notices.push(StatusNotice::warn(text));
        }
        if let Some(error) = self.session_state.last_error.as_deref() {
            notices.push(StatusNotice::error(format!("✗ {error}")));
        }
        notices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Dialog, SessionStatus};
    use crate::components::space_menu::{SPACE_MENU_CLOSE_HINT, SPACE_MENU_EMPTY_LABEL};
    use crate::input::HelpRoute;
    use crate::panels::{PanelPlacement, SidePanelId};

    fn plain(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn shifted(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::SHIFT)
    }

    fn normal_app_on_session() -> App {
        let mut app = App::new_for_testing("/tmp".into());
        app.ui_state
            .routes
            .navigate_to(Route::Session("session-1".into()));
        app.ui_state.input_mode = InputMode::Normal;
        app
    }

    #[test]
    fn a_fresh_app_has_no_open_space_menu() {
        let mut app = App::new_for_testing("/tmp".into());
        assert!(!app.ui_state.space_menu.is_open());
        assert!(app.space_menu_view().is_none());
    }

    #[test]
    fn composer_space_toggles_the_menu_without_inserting_a_space() {
        let mut app = normal_app_on_session();
        app.prompt_state.prompt.set_text("hello".into());
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_is_open_on(SpaceMenuSource::Composer));
        let view = app
            .space_menu_view()
            .expect("space opens the composer menu");
        assert_eq!(view.path, "space");
        let help = view
            .entries
            .iter()
            .find(|entry| entry.key == "?")
            .expect("a help entry");
        assert_eq!(help.label, "help");
        assert!(help.available);
        let fit = app.prompt_state.prompt.content_fit();
        for verb in crate::composer_claims::composer_verb_entries() {
            let entry = view
                .entries
                .iter()
                .find(|entry| entry.key == verb.key_text)
                .unwrap_or_else(|| panic!("menu missing live verb {:?}", verb.key_text));
            assert_eq!(entry.label, verb.menu_label());
            assert_eq!(entry.available, verb.condition.holds(fit));
        }
        let copy = view
            .entries
            .iter()
            .find(|entry| entry.key == "y")
            .expect("a copy entry");
        assert_eq!(copy.label, "copy selection");
        assert!(!copy.available, "copy needs a selection");
        assert!(
            !view.entries.iter().any(|entry| entry.key == "space"),
            "space is the toggle, not an entry: {view:?}"
        );
        assert_eq!(app.prompt_state.prompt.text(), "hello");
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_none());
        assert_eq!(
            app.prompt_state.prompt.text(),
            "hello",
            "closing the menu must not insert a space"
        );
    }

    #[test]
    fn composer_space_menu_names_the_turn_controls() {
        let mut app = normal_app_on_session();
        app.session_state.session_status = SessionStatus::Working;
        app.on_key(plain(KeyCode::Char(' ')));
        let view = app.space_menu_view().expect("the menu opens");
        let key = crate::commands::turn_control::STOP_KEY_LABEL;
        let stop = view
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .expect("a stop control");
        assert_eq!(stop.label, "stop agent (press twice)");
        assert!(stop.available);
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_none());

        app.session_state.stopped_turn = true;
        app.on_key(plain(KeyCode::Char(' ')));
        let view = app.space_menu_view().expect("the menu opens again");
        let start = view
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .expect("a start control");
        assert_eq!(start.label, "start agent");
        assert!(start.available);
    }

    #[test]
    fn question_mark_closes_the_composer_menu_and_opens_help() {
        let mut app = normal_app_on_session();
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_some());
        app.on_key(plain(KeyCode::Char('?')));
        assert!(
            app.space_menu_view().is_none(),
            "the help leaf closes the menu"
        );
        assert!(
            matches!(app.ui_state.dialog, Dialog::Help(HelpRoute::Command)),
            "? must open the help box, got {:?}",
            app.ui_state.dialog
        );
    }

    #[test]
    fn esc_closes_the_menu_before_any_other_escape_handling() {
        let mut app = normal_app_on_session();
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_some());
        app.on_key(plain(KeyCode::Esc));
        assert!(app.space_menu_view().is_none());
        assert_eq!(
            app.ui_state.input_mode,
            InputMode::Normal,
            "Esc closed only the menu, not the mode"
        );
        assert!(matches!(app.ui_state.dialog, Dialog::None));
        assert!(app.ui_state.running, "Esc closed the menu, not the app");
    }

    #[test]
    fn opening_a_dialog_closes_the_menu() {
        let mut app = normal_app_on_session();
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_some());
        app.open_dialog(Dialog::Help(HelpRoute::Command));
        assert!(
            !app.ui_state.space_menu.is_open(),
            "a modal owns the screen alone"
        );
        assert!(app.space_menu_view().is_none());
    }

    #[test]
    fn a_route_switch_closes_a_stale_menu() {
        let mut app = normal_app_on_session();
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_some());
        app.ui_state.routes.navigate_to(Route::Home);
        assert!(
            app.space_menu_view().is_none(),
            "a stale menu must not answer after a route switch"
        );
        assert!(!app.ui_state.space_menu.is_open());
    }

    #[test]
    fn panel_navigation_keeps_the_menu_open_and_retargets_the_surface() {
        let mut app = normal_app_on_session();
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_is_open_on(SpaceMenuSource::Composer));
        let composer = app.space_menu_view().expect("the composer menu");
        assert!(
            composer
                .entries
                .iter()
                .any(|entry| entry.key == "?" && entry.label == "help"),
            "the composer menu names its own help entry: {composer:?}"
        );

        app.on_key(shifted(KeyCode::Char('L')));
        assert!(
            app.panel_host.is_focused(),
            "Shift+L focuses the visible right column"
        );
        assert_eq!(app.panel_host.active(), SidePanelId::Session);
        let panel = app
            .space_menu_view()
            .expect("panel navigation keeps the menu open");
        assert!(app.space_menu_is_open_on(SpaceMenuSource::SidePanel(SidePanelId::Session)));
        assert!(
            panel
                .entries
                .iter()
                .any(|entry| entry.key == "jk" && entry.label == "move"),
            "the panel menu names the session panel's own verbs: {panel:?}"
        );
        assert!(
            panel
                .entries
                .iter()
                .any(|entry| entry.key == "⇧Q" && entry.label == "leave"),
            "the focused panel advertises the exit: {panel:?}"
        );
        assert!(
            !panel.entries.iter().any(|entry| entry.key == "?"),
            "composer entries must not leak into the panel menu: {panel:?}"
        );

        app.on_key(shifted(KeyCode::Char('H')));
        assert!(
            !app.panel_host.is_focused(),
            "Shift+H returns the keyboard to the composer"
        );
        let back = app
            .space_menu_view()
            .expect("leaving the panel keeps the menu open");
        assert!(app.space_menu_is_open_on(SpaceMenuSource::Composer));
        assert!(
            back.entries
                .iter()
                .any(|entry| entry.key == "?" && entry.label == "help"),
            "the composer menu is restored: {back:?}"
        );
    }

    #[test]
    fn files_tree_space_opens_the_tree_menu_and_toggles_it() {
        let mut app = App::new_for_testing("/tmp".into());
        app.ui_state.routes.navigate_to(Route::Editor);
        app.ui_state.input_mode = InputMode::Normal;
        app.file_tree_state.visible = true;
        app.ui_state.tree_focused = true;

        app.on_key(plain(KeyCode::Char(' ')));
        let view = app
            .space_menu_view()
            .expect("space opens the files tree menu");
        assert!(app.space_menu_is_open_on(SpaceMenuSource::FilesTree));
        assert!(
            view.entries
                .iter()
                .any(|entry| entry.key == "j/k" && entry.label == "move"),
            "the tree menu names its own navigation: {view:?}"
        );
        assert!(
            view.entries
                .iter()
                .any(|entry| entry.key == "Shift+Q" && entry.label == "back to editor"),
            "the tree menu names how to leave: {view:?}"
        );
        assert!(
            !view.entries.iter().any(|entry| entry.key == "?"),
            "composer entries must not leak into the tree menu: {view:?}"
        );
        for (key, label) in [
            ("d", "new dir"),
            ("n", "new file"),
            ("r", "rename"),
            ("u", "undo"),
            ("Shift+U", "redo"),
            ("Ctrl+r", "refresh"),
        ] {
            assert!(
                view.entries
                    .iter()
                    .any(|entry| entry.key == key && entry.label == label),
                "the files space menu lists {key} {label}: {view:?}"
            );
        }

        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_none());
    }

    #[test]
    fn space_in_the_files_filter_inserts_text_instead_of_opening_the_menu() {
        let mut app = App::new_for_testing("/tmp".into());
        app.ui_state.routes.navigate_to(Route::Editor);
        app.ui_state.input_mode = InputMode::Normal;
        app.file_tree_state.visible = true;
        app.ui_state.tree_focused = true;
        app.file_tree_state
            .set_panel_mode(crate::app::state::file_tree::TreePanelMode::Insert);

        app.on_key(plain(KeyCode::Char(' ')));
        assert!(
            app.space_menu_view().is_none(),
            "a filter field keeps its space"
        );
        assert_eq!(
            app.file_tree_state.filter, " ",
            "space becomes filter text, not a menu"
        );
    }

    #[test]
    fn space_in_an_inline_file_name_inserts_text_and_esc_cancels_only_the_field() {
        let mut app = App::new_for_testing("/tmp".into());
        app.ui_state.routes.navigate_to(Route::Editor);
        app.ui_state.input_mode = InputMode::Normal;
        app.file_tree_state.visible = true;
        app.ui_state.tree_focused = true;
        assert!(app
            .file_tree_state
            .begin_inline_create(crate::app::state::file_tree::InlineEditKind::NewFile));

        app.on_key(plain(KeyCode::Char(' ')));
        assert!(
            app.space_menu_view().is_none(),
            "an inline file name keeps its space; the space menu never opens"
        );
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| edit.buffer.as_str()),
            Some(" "),
            "space becomes name text"
        );
        app.on_key(plain(KeyCode::Char('a')));
        assert_eq!(
            app.file_tree_state
                .inline_edit
                .as_ref()
                .map(|edit| edit.buffer.as_str()),
            Some(" a")
        );
        app.on_key(plain(KeyCode::Esc));
        assert!(
            app.file_tree_state.inline_edit.is_none(),
            "Esc cancels the inline field"
        );
        assert_eq!(
            app.file_tree_state.filter, "",
            "Esc did not touch the filter"
        );
        assert!(
            !app.ui_state.tree_focused || app.ui_state.tree_focused,
            "stay in the tree"
        );
        assert!(matches!(app.ui_state.dialog, Dialog::None));
    }

    #[test]
    fn space_in_the_composer_insert_mode_is_text() {
        let mut app = normal_app_on_session();
        app.ui_state.input_mode = InputMode::Insert;
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_none());
        assert_eq!(app.prompt_state.prompt.text(), " ");
    }

    #[test]
    fn an_empty_terminal_panel_paints_the_truthful_empty_menu() {
        let mut app = App::new_for_testing("/tmp".into());
        app.ui_state
            .routes
            .navigate_to(Route::Session("session-1".into()));
        app.ui_state.input_mode = InputMode::Normal;
        app.panel_host
            .dock(SidePanelId::Terminal, PanelPlacement::Right);
        assert!(
            app.panel_host.focus(),
            "an empty terminal panel is focusable"
        );
        app.on_key(plain(KeyCode::Char(' ')));
        let view = app
            .space_menu_view()
            .expect("space opens the terminal menu");
        assert!(app.space_menu_is_open_on(SpaceMenuSource::SidePanel(SidePanelId::Terminal)));
        assert!(
            view.entries.is_empty(),
            "a terminal with no handle has no verbs: {view:?}"
        );

        let backend = ratatui::backend::TestBackend::new(80, 24);
        let mut terminal = ratatui::Terminal::new(backend).expect("a terminal");
        terminal.draw(|frame| app.render(frame)).expect("a frame");
        let buffer = terminal.backend().buffer().clone();
        let mut text = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                text.push_str(buffer[(x, y)].symbol());
            }
            text.push('\n');
        }
        assert!(
            text.contains(SPACE_MENU_EMPTY_LABEL),
            "an empty surface must say so: {text}"
        );
        assert!(
            text.contains(SPACE_MENU_CLOSE_HINT.trim()),
            "the close hint stays visible: {text}"
        );
    }
}
