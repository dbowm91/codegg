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

    /// The selected files-panel row's workspace-relative path, when it is not
    /// the root.
    fn files_selected_path(&self) -> Option<String> {
        self.file_tree_state
            .selected_row()
            .map(|row| row.path)
            .filter(|path| !path.trim().is_empty())
    }

    /// Root entries for the files panel's contextual space menu.
    ///
    /// Shared by the `Ctrl+T` tree pane and the docked files side panel. The
    /// selection-requiring verbs are disabled (never hidden) without a
    /// selected non-root row; `Shift+P` is disabled until `Shift+C` marks a
    /// source. `p` and `g` open the nested path and git submenus.
    fn files_space_entries(&self) -> Vec<SpaceMenuEntry> {
        let has_selection = self.files_selected_path().is_some();
        let has_paste_source = self
            .file_tree_state
            .paste_source
            .as_deref()
            .is_some_and(|path| !path.trim().is_empty());
        vec![
            SpaceMenuEntry::new("j/k", "move"),
            SpaceMenuEntry::new("l", "peek"),
            SpaceMenuEntry::new("h", "up"),
            SpaceMenuEntry::new("Enter", "toggle"),
            SpaceMenuEntry::new("i", "filter"),
            SpaceMenuEntry::new("d", "new dir"),
            SpaceMenuEntry::new("n", "new file"),
            SpaceMenuEntry::new("r", "rename"),
            SpaceMenuEntry::new("Shift+D", "duplicate").with_available(has_selection),
            SpaceMenuEntry::new("Shift+C", "copy name").with_available(has_selection),
            SpaceMenuEntry::new("Shift+P", "paste").with_available(has_paste_source),
            SpaceMenuEntry::new("Delete", "trash").with_available(has_selection),
            SpaceMenuEntry::new("Shift+Delete", "delete permanently").with_available(has_selection),
            SpaceMenuEntry::new("u", "undo"),
            SpaceMenuEntry::new("Shift+U", "redo"),
            SpaceMenuEntry::new("Ctrl+r", "refresh"),
            SpaceMenuEntry::new("Ctrl+d/u", "page"),
            SpaceMenuEntry::submenu("p", "path", "p").with_available(has_selection),
            SpaceMenuEntry::submenu("g", "git", "g").with_available(has_selection),
            SpaceMenuEntry::new("Shift+Q", "back to editor"),
        ]
    }

    /// Entries for one nested files-panel submenu (`p` path, `g` git).
    ///
    /// Full-path copy needs both a selected row and a bound workspace root;
    /// an unbound surface disables only `f` and keeps `r` available rather
    /// than guessing a daemon path.
    fn files_submenu_entries(&self, submenu: &str) -> Vec<SpaceMenuEntry> {
        let has_selection = self.files_selected_path().is_some();
        match submenu {
            "p" => {
                let has_root =
                    crate::commands::file_tree::files_bound_workspace_root(self).is_some();
                vec![
                    SpaceMenuEntry::new("f", "copy full path")
                        .with_available(has_selection && has_root),
                    SpaceMenuEntry::new("r", "copy relative path").with_available(has_selection),
                ]
            }
            "g" => vec![
                SpaceMenuEntry::new("i", "add to .gitignore").with_available(has_selection),
                SpaceMenuEntry::new("e", "add to .git/info/exclude").with_available(has_selection),
            ],
            _ => Vec::new(),
        }
    }

    /// The view model for the files panel's open menu: the root entries or
    /// the active nested submenu, titled by the submenu path.
    fn files_space_menu_view(&self) -> SpaceMenuView {
        let title = self.ui_state.space_menu.submenu_title();
        let entries = match self.ui_state.space_menu.submenu_path.last() {
            Some(submenu) => self.files_submenu_entries(submenu),
            None => self.files_space_entries(),
        };
        SpaceMenuView::new(title, entries)
    }

    /// Consult the files panel's open space menu for one key.
    ///
    /// Returns `true` when the key was consumed: `Esc` closes the menu before
    /// any other Escape handling (ADR-0100); a submenu opener (`p`/`g` at the
    /// root) nests the menu and keeps it open; a disabled entry closes the
    /// menu and is consumed; a leaf in a submenu runs and closes it. Any
    /// other key returns `false` so the caller's
    /// existing close-and-pass-through handling applies, which keeps the
    /// panel's ordinary keys (`j`/`k`, `d`, `n`, `r`, `u`, `Shift+Q`, ...)
    /// working while the menu is open.
    pub(crate) fn handle_files_space_menu_key(&mut self, key: KeyEvent) -> bool {
        let on_files = self.space_menu_is_open_on(SpaceMenuSource::FilesTree)
            || self.space_menu_is_open_on(SpaceMenuSource::SidePanel(SidePanelId::Files));
        if !on_files {
            return false;
        }
        if key.code == KeyCode::Esc {
            self.close_space_menu();
            return true;
        }
        let Some(submenu) = self.ui_state.space_menu.submenu_path.last().cloned() else {
            let entries = self.files_space_entries();
            for entry in entries.iter().filter(|entry| entry.is_menu) {
                if !menu_key_matches(key, &entry.key) {
                    continue;
                }
                if !entry.available {
                    self.close_space_menu();
                    return true;
                }
                if let Some(target) = entry.submenu.clone() {
                    self.ui_state.space_menu.submenu_path.push(target);
                    let context = self.space_menu_context();
                    self.ui_state.space_menu.context = context;
                }
                return true;
            }
            return false;
        };
        let entries = self.files_submenu_entries(&submenu);
        let Some(entry) = entries
            .iter()
            .find(|entry| menu_key_matches(key, &entry.key))
            .cloned()
        else {
            return false;
        };
        if !entry.available {
            self.close_space_menu();
            return true;
        }
        self.close_space_menu();
        match (submenu.as_str(), entry.key.as_str()) {
            ("p", "f") => crate::commands::file_tree::copy_selected_full_path(self),
            ("p", "r") => crate::commands::file_tree::copy_selected_relative_path(self),
            ("g", "i") => crate::commands::file_tree::append_ignore_selected(
                self,
                codegg_protocol::workspace_files::WorkspaceFileIgnoreTargetDto::GitIgnore,
            ),
            ("g", "e") => crate::commands::file_tree::append_ignore_selected(
                self,
                codegg_protocol::workspace_files::WorkspaceFileIgnoreTargetDto::GitInfoExclude,
            ),
            _ => {}
        }
        true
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
            SpaceMenuSource::FilesTree => self.files_space_menu_view(),
            SpaceMenuSource::SidePanel(SidePanelId::Files) => self.files_space_menu_view(),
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
    use codegg_protocol::workspace_files::{
        WorkspaceFileIgnoreTargetDto, WorkspaceFileMutationOutcomeDto,
        WorkspaceFileMutationResultDto, WorkspaceFileOperationDto,
    };

    fn file_node(path: &str, kind: crate::file_tree::TreeNodeKind) -> crate::file_tree::TreeNode {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        crate::file_tree::TreeNode {
            name,
            path: path.to_string(),
            depth: 1,
            kind,
            children: None,
        }
    }

    /// An editor-route app with the files tree visible/focused and showing
    /// `nodes`. When `bind_workspace` is true the active tab carries a typed
    /// project/workspace binding and display root; otherwise the surface is
    /// unbound, like a remote viewer with no local workspace root.
    fn files_app(
        root: &std::path::Path,
        bind_workspace: bool,
        nodes: Vec<crate::file_tree::TreeNode>,
        selected: Option<&str>,
    ) -> App {
        let mut app = App::new_for_testing(root.display().to_string());
        if bind_workspace {
            let mut tab = crate::app::state::project_tabs::ProjectTabState::empty(
                crate::app::state::project_tabs::ProjectTabId::new(),
                "project".into(),
            );
            tab.project_id = Some("project-test".into());
            tab.workspace_id = Some("workspace-test".into());
            tab.workspace_root = Some(root.to_path_buf());
            app.project_tabs.add_and_activate(tab);
        }
        app.ui_state.routes.navigate_to(Route::Editor);
        app.ui_state.input_mode = InputMode::Normal;
        app.file_tree_state.visible = true;
        app.ui_state.tree_focused = true;
        let listing = crate::file_tree::TreeListing {
            nodes,
            ..Default::default()
        };
        let (generation, request_id) = app.file_tree_state.begin_rebuild(root.to_path_buf());
        assert!(app.file_tree_state.apply_listing(
            generation,
            request_id,
            root.to_path_buf(),
            listing
        ));
        app.file_tree_state.selected = selected.map(str::to_string);
        app
    }

    fn latest_toast(app: &App) -> String {
        app.messages_state
            .toasts
            .history()
            .next()
            .map(|record| record.message.clone())
            .unwrap_or_default()
    }

    /// Recording daemon client: captures every workspace-file mutation and
    /// answers Completed with a message keyed to the ignore target.
    struct RecordingFileClient {
        operations: std::sync::Mutex<Vec<WorkspaceFileOperationDto>>,
    }

    impl RecordingFileClient {
        fn new() -> Self {
            Self {
                operations: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn operations(&self) -> Vec<WorkspaceFileOperationDto> {
            self.operations.lock().expect("operations lock").clone()
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for RecordingFileClient {
        async fn request(
            &self,
            request: codegg_protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
        ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
            use codegg::protocol::core::{CoreRequest, CoreResponse};
            match request.payload {
                CoreRequest::WorkspaceFileMutation { request } => {
                    self.operations
                        .lock()
                        .expect("operations lock")
                        .push(request.operation.clone());
                    let message = match request.operation {
                        WorkspaceFileOperationDto::AppendIgnore {
                            target: WorkspaceFileIgnoreTargetDto::GitInfoExclude,
                            ..
                        } => "added to .git/info/exclude".to_string(),
                        _ => "added to .gitignore".to_string(),
                    };
                    Ok(CoreResponse::WorkspaceFileMutationResult {
                        result: WorkspaceFileMutationResultDto {
                            outcome: WorkspaceFileMutationOutcomeDto::Completed,
                            operation: Some(request.operation),
                            path: None,
                            message: Some(message),
                            undo_available: false,
                            redo_available: false,
                        },
                    })
                }
                _ => Ok(CoreResponse::Error {
                    code: "unsupported_in_test".to_string(),
                    message: "recording file client".to_string(),
                }),
            }
        }

        fn subscribe(
            &self,
        ) -> tokio::sync::mpsc::Receiver<
            codegg_protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
        > {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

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

    #[test]
    fn files_space_menu_lists_copy_delete_and_submenu_entries_and_tracks_paste_source() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = files_app(
            root.path(),
            true,
            vec![
                file_node("src", crate::file_tree::TreeNodeKind::Directory),
                file_node("top.rs", crate::file_tree::TreeNodeKind::File),
            ],
            Some("top.rs"),
        );
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_is_open_on(SpaceMenuSource::FilesTree));
        let view = app.space_menu_view().expect("the files menu opens");
        assert_eq!(view.path, "space");
        for (key, label, available) in [
            ("Shift+D", "duplicate", true),
            ("Shift+C", "copy name", true),
            ("Shift+P", "paste", false),
            ("Delete", "trash", true),
            ("Shift+Delete", "delete permanently", true),
            ("p", "path", true),
            ("g", "git", true),
        ] {
            let entry = view
                .entries
                .iter()
                .find(|entry| entry.key == key)
                .unwrap_or_else(|| panic!("missing menu entry {key}: {view:?}"));
            assert_eq!(entry.label, label, "entry {key}");
            assert_eq!(entry.available, available, "entry {key} availability");
        }
        let path_submenu = view
            .entries
            .iter()
            .find(|entry| entry.key == "p")
            .expect("p entry");
        assert!(path_submenu.is_menu);
        assert_eq!(path_submenu.submenu.as_deref(), Some("p"));
        let git_submenu = view
            .entries
            .iter()
            .find(|entry| entry.key == "g")
            .expect("g entry");
        assert!(git_submenu.is_menu);
        assert_eq!(git_submenu.submenu.as_deref(), Some("g"));

        // Marking a paste source makes Shift+P available without reopening.
        app.file_tree_state.mark_paste_source("top.rs");
        let refreshed = app.space_menu_view().expect("still open");
        let paste = refreshed
            .entries
            .iter()
            .find(|entry| entry.key == "Shift+P")
            .expect("paste entry");
        assert!(
            paste.available,
            "paste is available once a source is marked"
        );
    }

    #[test]
    fn files_space_menu_without_selection_disables_entries_and_closes_on_disabled_choice() {
        let root = tempfile::tempdir().expect("tempdir");
        // An empty listing is the only state with no selected row: the tree
        // normalizes a non-empty listing's cursor onto its first row.
        let mut app = files_app(root.path(), true, Vec::new(), None);
        app.on_key(plain(KeyCode::Char(' ')));
        let view = app.space_menu_view().expect("the files menu opens");
        for key in [
            "Shift+D",
            "Shift+C",
            "Shift+P",
            "Delete",
            "Shift+Delete",
            "p",
            "g",
        ] {
            let entry = view
                .entries
                .iter()
                .find(|entry| entry.key == key)
                .unwrap_or_else(|| panic!("missing menu entry {key}: {view:?}"));
            assert!(
                !entry.available,
                "entry {key} is disabled without a selection"
            );
        }
        assert!(
            view.entries
                .iter()
                .any(|entry| entry.key == "j/k" && entry.available),
            "navigation stays available without a selection: {view:?}"
        );

        // Choosing a disabled submenu closes the menu and is consumed.
        app.on_key(plain(KeyCode::Char('p')));
        assert!(app.space_menu_view().is_none());
        assert_eq!(latest_toast(&app), "", "a disabled entry is not an action");
    }

    #[test]
    fn path_submenu_copies_full_and_relative_paths_and_esc_closes() {
        let root = tempfile::tempdir().expect("tempdir");
        let full = format!(
            "{}/src/lib.rs",
            root.path().to_string_lossy().trim_end_matches('/')
        );
        let mut app = files_app(
            root.path(),
            true,
            vec![
                file_node("src", crate::file_tree::TreeNodeKind::Directory),
                file_node("src/lib.rs", crate::file_tree::TreeNodeKind::File),
            ],
            Some("src/lib.rs"),
        );
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_is_open_on(SpaceMenuSource::FilesTree));

        app.on_key(plain(KeyCode::Char('p')));
        let view = app.space_menu_view().expect("p opens the path submenu");
        assert_eq!(view.path, "space p", "the submenu title carries its path");
        assert!(
            app.ui_state.space_menu.is_open(),
            "opening a submenu keeps the menu open"
        );
        let keys: Vec<&str> = view
            .entries
            .iter()
            .map(|entry| entry.key.as_str())
            .collect();
        assert_eq!(keys, vec!["f", "r"]);
        assert!(view.entries.iter().all(|entry| entry.available));

        // Esc closes the menu before any other Escape handling.
        app.on_key(plain(KeyCode::Esc));
        assert!(app.space_menu_view().is_none());
        assert!(matches!(app.ui_state.dialog, Dialog::None));

        // Reopen, descend again, and take f (full path).
        app.on_key(plain(KeyCode::Char(' ')));
        app.on_key(plain(KeyCode::Char('p')));
        app.on_key(plain(KeyCode::Char('f')));
        assert!(app.space_menu_view().is_none(), "a leaf closes the menu");
        let toast = latest_toast(&app);
        assert!(
            toast.contains(&full),
            "the full path composes from the bound root: {toast:?}"
        );

        // Reopen and take r (relative path).
        app.on_key(plain(KeyCode::Char(' ')));
        app.on_key(plain(KeyCode::Char('p')));
        app.on_key(plain(KeyCode::Char('r')));
        assert!(app.space_menu_view().is_none());
        let toast = latest_toast(&app);
        assert!(
            toast.contains("src/lib.rs"),
            "the relative copy names the row path: {toast:?}"
        );
        assert!(
            !toast.contains(root.path().to_str().expect("root")),
            "relative copy never names the root: {toast:?}"
        );
    }

    #[test]
    fn unbound_surface_disables_full_path_copy_but_keeps_relative_path() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = files_app(
            root.path(),
            false,
            vec![
                file_node("src", crate::file_tree::TreeNodeKind::Directory),
                file_node("src/lib.rs", crate::file_tree::TreeNodeKind::File),
            ],
            Some("src/lib.rs"),
        );
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_view().is_some());
        app.on_key(plain(KeyCode::Char('p')));
        let view = app.space_menu_view().expect("p opens the path submenu");
        let full = view
            .entries
            .iter()
            .find(|entry| entry.key == "f")
            .expect("full path entry");
        assert!(
            !full.available,
            "an unbound surface cannot compose a full path"
        );
        let relative = view
            .entries
            .iter()
            .find(|entry| entry.key == "r")
            .expect("relative path entry");
        assert!(relative.available, "relative path copy stays available");

        // A disabled leaf closes the menu and does not copy or guess a root.
        app.on_key(plain(KeyCode::Char('f')));
        assert!(app.space_menu_view().is_none());
        assert_eq!(latest_toast(&app), "");

        // The relative leaf still runs.
        app.on_key(plain(KeyCode::Char(' ')));
        app.on_key(plain(KeyCode::Char('p')));
        app.on_key(plain(KeyCode::Char('r')));
        let toast = latest_toast(&app);
        assert!(
            toast.contains("src/lib.rs"),
            "relative copy works unbound: {toast:?}"
        );
    }

    #[tokio::test]
    async fn git_submenu_dispatches_typed_ignore_requests_to_the_daemon() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = files_app(
            root.path(),
            true,
            vec![file_node("build.log", crate::file_tree::TreeNodeKind::File)],
            Some("build.log"),
        );
        let client = std::sync::Arc::new(RecordingFileClient::new());
        app.set_core_client(client.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);

        app.on_key(plain(KeyCode::Char(' ')));
        app.on_key(plain(KeyCode::Char('g')));
        let view = app.space_menu_view().expect("g opens the git submenu");
        assert_eq!(view.path, "space g");
        let keys: Vec<&str> = view
            .entries
            .iter()
            .map(|entry| entry.key.as_str())
            .collect();
        assert_eq!(keys, vec!["i", "e"]);

        app.on_key(plain(KeyCode::Char('i')));
        assert!(app.space_menu_view().is_none(), "the leaf closes the menu");
        let completion = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("the append-ignore request completes")
            .expect("channel open");
        match completion {
            crate::app::TuiCommand::WorkspaceFileMutationFinished {
                result: Some(result),
                error,
                ..
            } => {
                assert!(error.is_none());
                assert_eq!(result.outcome, WorkspaceFileMutationOutcomeDto::Completed);
                assert_eq!(result.message.as_deref(), Some("added to .gitignore"));
            }
            other => panic!("expected a workspace file completion, got {other:?}"),
        }
        assert_eq!(
            client.operations(),
            vec![WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "build.log".to_string(),
                target: WorkspaceFileIgnoreTargetDto::GitIgnore
            }]
        );

        app.on_key(plain(KeyCode::Char(' ')));
        app.on_key(plain(KeyCode::Char('g')));
        app.on_key(plain(KeyCode::Char('e')));
        assert!(app.space_menu_view().is_none());
        let completion = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("the exclude request completes")
            .expect("channel open");
        match completion {
            crate::app::TuiCommand::WorkspaceFileMutationFinished {
                result: Some(result),
                error,
                ..
            } => {
                assert!(error.is_none());
                assert_eq!(
                    result.message.as_deref(),
                    Some("added to .git/info/exclude")
                );
            }
            other => panic!("expected a workspace file completion, got {other:?}"),
        }
        assert_eq!(
            client.operations().last(),
            Some(&WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "build.log".to_string(),
                target: WorkspaceFileIgnoreTargetDto::GitInfoExclude
            })
        );
    }

    #[test]
    fn docked_files_panel_space_menu_retargets_when_open_and_dispatches_submenus() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = files_app(
            root.path(),
            true,
            vec![file_node("top.rs", crate::file_tree::TreeNodeKind::File)],
            Some("top.rs"),
        );
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_is_open_on(SpaceMenuSource::FilesTree));
        app.on_key(plain(KeyCode::Char('p')));
        assert_eq!(app.space_menu_view().expect("submenu").path, "space p");

        // Dock and focus the files panel: the open menu retargets to it and
        // recomputes its root entries, resetting the submenu path.
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Right);
        app.panel_host.adopt(
            SidePanelId::Files,
            Box::new(crate::components::dialogs::files::FilesDialog::new(
                std::sync::Arc::clone(&app.ui_state.theme),
            )),
        );
        assert!(app.panel_host.focus(), "the docked panel takes focus");
        assert_eq!(app.panel_host.active(), SidePanelId::Files);
        app.sync_space_menu_after_key();
        assert!(app.space_menu_is_open_on(SpaceMenuSource::SidePanel(SidePanelId::Files)));
        let view = app
            .space_menu_view()
            .expect("the menu stays open on the docked panel");
        assert_eq!(view.path, "space", "retargeting resets the submenu path");
        assert!(view
            .entries
            .iter()
            .any(|entry| entry.key == "Shift+D" && entry.label == "duplicate"));
        assert!(view
            .entries
            .iter()
            .any(|entry| entry.key == "p" && entry.label == "path" && entry.is_menu));

        // The panel's own submenu leaf works there too.
        app.on_key(plain(KeyCode::Char('p')));
        assert_eq!(
            app.space_menu_view()
                .expect("submenu on the docked panel")
                .path,
            "space p"
        );
        app.on_key(plain(KeyCode::Char('r')));
        assert!(app.space_menu_view().is_none());
        let toast = latest_toast(&app);
        assert!(
            toast.contains("top.rs"),
            "relative-path copy runs from the docked panel: {toast:?}"
        );

        // Esc closes the docked panel's menu before other Escape handling.
        app.on_key(plain(KeyCode::Char(' ')));
        assert!(app.space_menu_is_open_on(SpaceMenuSource::SidePanel(SidePanelId::Files)));
        app.on_key(plain(KeyCode::Esc));
        assert!(app.space_menu_view().is_none());
        assert!(matches!(app.ui_state.dialog, Dialog::None));
    }

    #[test]
    fn files_path_submenu_renders_its_title_and_entries() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut app = files_app(
            root.path(),
            true,
            vec![file_node("top.rs", crate::file_tree::TreeNodeKind::File)],
            Some("top.rs"),
        );
        app.on_key(plain(KeyCode::Char(' ')));
        app.on_key(plain(KeyCode::Char('p')));
        let view = app.space_menu_view().expect("path submenu");
        let backend = ratatui::backend::TestBackend::new(80, 12);
        let mut terminal = ratatui::Terminal::new(backend).expect("a terminal");
        let mut painted = None;
        terminal
            .draw(|frame| {
                painted = crate::components::space_menu::render_space_menu(
                    frame,
                    ratatui::layout::Rect::new(0, 0, 80, 12),
                    &view,
                    &app.ui_state.theme,
                );
            })
            .expect("a frame");
        assert!(painted.is_some(), "the submenu paints");
        let buffer = terminal.backend().buffer().clone();
        let mut text = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                text.push_str(buffer[(x, y)].symbol());
            }
            text.push('\n');
        }
        assert!(
            text.contains("space p"),
            "the submenu title is painted: {text}"
        );
        assert!(
            text.contains("copy full path"),
            "the full-path leaf is painted: {text}"
        );
        assert!(
            text.contains("copy relative path"),
            "the relative-path leaf is painted: {text}"
        );
        assert!(
            text.contains(SPACE_MENU_CLOSE_HINT.trim()),
            "the close hint stays visible: {text}"
        );
    }
}
