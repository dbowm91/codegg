//! The editor's configurable keymap: Helix-style minor modes.
//!
//! The format, the layering, the command names and the shipped defaults
//! are documented in `architecture/tui.md`.

use std::collections::{BTreeMap, HashMap};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use codegg::config::editor::{EditorConfigFile, KeymapFocus, ScopedKeyBinding};

use crate::editor::{EditorCommand, EditorCommandName, EditorPrefix, HelixVerb};
use crate::input::{ActionKey, InputAction};

/// How deep a minor mode may nest.
pub const MAX_MENU_DEPTH: usize = 4;

const DEFAULT_EDITOR_CONFIG: &str = include_str!("../assets/editor.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedKey {
    Space,
    Esc,
    Ret,
    Tab,
    Backspace,
    Del,
    Ins,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

impl NamedKey {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "space" => Self::Space,
            "esc" => Self::Esc,
            "ret" => Self::Ret,
            "tab" => Self::Tab,
            "backspace" => Self::Backspace,
            "del" => Self::Del,
            "ins" => Self::Ins,
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            "home" => Self::Home,
            "end" => Self::End,
            "pageup" => Self::PageUp,
            "pagedown" => Self::PageDown,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Space => "space",
            Self::Esc => "esc",
            Self::Ret => "ret",
            Self::Tab => "tab",
            Self::Backspace => "backspace",
            Self::Del => "del",
            Self::Ins => "ins",
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
            Self::Home => "home",
            Self::End => "end",
            Self::PageUp => "pageup",
            Self::PageDown => "pagedown",
        }
    }

    pub fn from_code(code: KeyCode) -> Option<Self> {
        Some(match code {
            KeyCode::Char(' ') => Self::Space,
            KeyCode::Esc => Self::Esc,
            KeyCode::Enter => Self::Ret,
            KeyCode::Tab => Self::Tab,
            KeyCode::Backspace => Self::Backspace,
            KeyCode::Delete => Self::Del,
            KeyCode::Insert => Self::Ins,
            KeyCode::Left => Self::Left,
            KeyCode::Right => Self::Right,
            KeyCode::Up => Self::Up,
            KeyCode::Down => Self::Down,
            KeyCode::Home => Self::Home,
            KeyCode::End => Self::End,
            KeyCode::PageUp => Self::PageUp,
            KeyCode::PageDown => Self::PageDown,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyPattern {
    pub glyph: Option<char>,
    pub named: Option<NamedKey>,
    pub modifiers: Modifiers,
}

impl KeyPattern {
    pub fn parse(text: &str) -> Option<Self> {
        let mut rest = text;
        let mut modifiers = Modifiers::default();
        let mut shift = false;
        while let Some((prefix, tail)) = rest.split_once('-') {
            match prefix {
                "C" => modifiers.control = true,
                "A" => modifiers.alt = true,
                "S" => shift = true,
                _ => return None,
            }
            rest = tail;
            if rest.is_empty() {
                return None;
            }
        }
        if rest.is_empty() {
            return None;
        }
        if let Some(named) = NamedKey::parse(rest) {
            return Some(Self {
                glyph: None,
                named: Some(named),
                modifiers,
            });
        }
        let mut chars = rest.chars();
        let first = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        Some(Self {
            glyph: Some(if shift {
                first.to_ascii_uppercase()
            } else {
                first
            }),
            named: None,
            modifiers,
        })
    }

    pub fn label(self) -> String {
        let mut out = String::new();
        if self.modifiers.control {
            out.push_str("C-");
        }
        if self.modifiers.alt {
            out.push_str("A-");
        }
        match (self.glyph, self.named) {
            (Some(glyph), _) => out.push(glyph),
            (None, Some(named)) => out.push_str(named.label()),
            (None, None) => {}
        }
        out
    }

    /// The `(modifiers, code)` tuples a binding map stores this key under.
    pub fn event_spellings(self) -> Vec<(KeyModifiers, KeyCode)> {
        let mut base = KeyModifiers::NONE;
        if self.modifiers.control {
            base |= KeyModifiers::CONTROL;
        }
        if self.modifiers.alt {
            base |= KeyModifiers::ALT;
        }
        let mut out = Vec::new();
        match (self.glyph, self.named) {
            (Some(glyph), None) => {
                if glyph.is_ascii_uppercase() {
                    out.push((base, KeyCode::Char(glyph)));
                    out.push((base | KeyModifiers::SHIFT, KeyCode::Char(glyph)));
                    out.push((
                        base | KeyModifiers::SHIFT,
                        KeyCode::Char(glyph.to_ascii_lowercase()),
                    ));
                } else {
                    out.push((base, KeyCode::Char(glyph)));
                }
            }
            (None, Some(named)) => {
                let code = match named {
                    NamedKey::Space => KeyCode::Char(' '),
                    NamedKey::Esc => KeyCode::Esc,
                    NamedKey::Ret => KeyCode::Enter,
                    NamedKey::Tab => KeyCode::Tab,
                    NamedKey::Backspace => KeyCode::Backspace,
                    NamedKey::Del => KeyCode::Delete,
                    NamedKey::Ins => KeyCode::Insert,
                    NamedKey::Left => KeyCode::Left,
                    NamedKey::Right => KeyCode::Right,
                    NamedKey::Up => KeyCode::Up,
                    NamedKey::Down => KeyCode::Down,
                    NamedKey::Home => KeyCode::Home,
                    NamedKey::End => KeyCode::End,
                    NamedKey::PageUp => KeyCode::PageUp,
                    NamedKey::PageDown => KeyCode::PageDown,
                };
                out.push((base, code));
            }
            _ => {}
        }
        out
    }

    pub fn matches(self, key: KeyEvent) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if control != self.modifiers.control || alt != self.modifiers.alt {
            return false;
        }
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match (self.glyph, self.named) {
            (Some(glyph), None) => match key.code {
                KeyCode::Char(c) => {
                    let normalized = if shift { c.to_ascii_uppercase() } else { c };
                    normalized == glyph
                }
                _ => false,
            },
            (None, Some(named)) => NamedKey::from_code(key.code) == Some(named),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuPath {
    keys: [KeyPattern; MAX_MENU_DEPTH],
    len: u8,
}

impl MenuPath {
    pub fn root() -> Self {
        Self::default()
    }

    pub fn child(self, key: KeyPattern) -> Option<Self> {
        if self.len as usize >= MAX_MENU_DEPTH {
            return None;
        }
        let mut next = self;
        next.keys[next.len as usize] = key;
        next.len += 1;
        Some(next)
    }

    pub fn is_root(self) -> bool {
        self.len == 0
    }

    pub fn id(self) -> String {
        let mut parts = vec!["space".to_string()];
        for key in &self.keys[..self.len as usize] {
            parts.push(key.label());
        }
        parts.join(".")
    }

    pub fn label(self) -> String {
        let mut parts = vec!["space".to_string()];
        for key in &self.keys[..self.len as usize] {
            parts.push(key.label());
        }
        parts.join(" ")
    }

    pub fn title(self) -> String {
        let mut parts = vec!["Space".to_string()];
        for key in &self.keys[..self.len as usize] {
            parts.push(key.label());
        }
        parts.join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    Command(EditorCommandName),
    KeyAction(EditorKeyAction),
    Menu(MenuPath),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub key: KeyPattern,
    pub action: MenuAction,
}

/// A stable action name a scoped keymap entry can bind.
///
/// The vocabulary is the editor's own names (`EditorCommandName`), the Helix
/// motion / verb / mode verbs this editor implements, and the global
/// [`ActionKey`] names for actions the editor delegates to the App.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorKeyAction {
    Command(EditorCommandName),
    Motion(EditorCommand),
    Insert(EditorCommand),
    OpenLine(EditorCommand),
    Verb(HelixVerb),
    Delete,
    Change,
    Yank,
    PasteAfter,
    PasteBefore,
    PasteReplace,
    Undo,
    Redo,
    Search,
    SearchBackward,
    CommandLine,
    Save,
    Resync,
    RepeatInsert,
    FormatPreview,
    ExpandSyntaxSelection,
    ShrinkSyntaxSelection,
    InlineApprove,
    InlineDiscard,
    Global(ActionKey),
}

impl EditorKeyAction {
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(command) = EditorCommandName::from_config_name(name) {
            return Some(Self::Command(command));
        }
        let motion = match name {
            "move_char_left" => EditorCommand::MoveLeft,
            "move_char_right" => EditorCommand::MoveRight,
            "move_char_up" => EditorCommand::MoveUp,
            "move_char_down" => EditorCommand::MoveDown,
            "move_next_word_start" | "move_word_forward" => EditorCommand::WordForward,
            "move_prev_word_start" | "move_word_backward" => EditorCommand::WordBackward,
            "move_next_word_end" | "move_word_end" => EditorCommand::WordEnd,
            "move_next_long_word_start" | "move_long_word_forward" => {
                EditorCommand::LongWordForward
            }
            "move_prev_long_word_start" | "move_long_word_backward" => {
                EditorCommand::LongWordBackward
            }
            "move_next_long_word_end" | "move_long_word_end" => EditorCommand::LongWordEnd,
            "goto_line_start" => EditorCommand::LineStart,
            "goto_line_end" => EditorCommand::LineEnd,
            "goto_file_start" => EditorCommand::BufferStart,
            "goto_file_end" => EditorCommand::BufferEnd,
            "goto_first_nonwhitespace" => EditorCommand::FirstNonWhitespace,
            "page_up" => EditorCommand::PageUp,
            "page_down" => EditorCommand::PageDown,
            "half_page_up" => EditorCommand::HalfPageUp,
            "half_page_down" => EditorCommand::HalfPageDown,
            _ => return Self::parse_verb_or_global(name),
        };
        Some(Self::Motion(motion))
    }

    fn parse_verb_or_global(name: &str) -> Option<Self> {
        let action = match name {
            "insert_mode" => Self::Insert(EditorCommand::InsertBefore),
            "append_mode" => Self::Insert(EditorCommand::InsertAfter),
            "insert_at_line_start" => Self::Insert(EditorCommand::InsertLineStart),
            "insert_at_line_end" => Self::Insert(EditorCommand::InsertLineEnd),
            "open_below" => Self::OpenLine(EditorCommand::OpenLineBelow),
            "open_above" => Self::OpenLine(EditorCommand::OpenLineAbove),
            "select_char" | "select_mode" => Self::Verb(HelixVerb::SelectChar),
            "select_line" => Self::Verb(HelixVerb::SelectLine),
            "select_all" => Self::Verb(HelixVerb::SelectAll),
            "collapse_selection" => Self::Verb(HelixVerb::CollapseSelection),
            "flip_selections" => Self::Verb(HelixVerb::FlipSelections),
            "ensure_selections_forward" => Self::Verb(HelixVerb::EnsureSelectionsForward),
            "keep_primary_selection" => Self::Verb(HelixVerb::KeepPrimarySelection),
            "remove_primary_selection" => Self::Verb(HelixVerb::RemovePrimarySelection),
            "extend_to_line_bounds" => Self::Verb(HelixVerb::ExtendToLineBounds),
            "shrink_to_line_bounds" => Self::Verb(HelixVerb::ShrinkToLineBounds),
            "trim_selections" => Self::Verb(HelixVerb::TrimSelections),
            "split_selection_on_newlines" => Self::Verb(HelixVerb::SplitSelectionOnNewlines),
            "merge_selections" => Self::Verb(HelixVerb::MergeSelections),
            "merge_consecutive_selections" => Self::Verb(HelixVerb::MergeConsecutiveSelections),
            "join_lines" => Self::Verb(HelixVerb::JoinLines {
                select_space: false,
            }),
            "join_lines_select_space" => Self::Verb(HelixVerb::JoinLines { select_space: true }),
            "indent" => Self::Verb(HelixVerb::IndentSelection { outdent: false }),
            "outdent" => Self::Verb(HelixVerb::IndentSelection { outdent: true }),
            "align_selections" => Self::Verb(HelixVerb::AlignSelections),
            "toggle_comments" | "toggle_line_comments" => {
                Self::Verb(HelixVerb::ToggleComments { block: false })
            }
            "toggle_block_comments" => Self::Verb(HelixVerb::ToggleComments { block: true }),
            "rotate_selections_forward" => {
                Self::Verb(HelixVerb::RotateSelections { member_delta: 1 })
            }
            "rotate_selections_backward" => {
                Self::Verb(HelixVerb::RotateSelections { member_delta: -1 })
            }
            "rotate_selection_contents_forward" => {
                Self::Verb(HelixVerb::RotateSelectionContents { member_delta: 1 })
            }
            "rotate_selection_contents_backward" => {
                Self::Verb(HelixVerb::RotateSelectionContents { member_delta: -1 })
            }
            "copy_selection_on_next_line" => {
                Self::Verb(HelixVerb::CopySelectionOnLine { line_delta: 1 })
            }
            "copy_selection_on_prev_line" => {
                Self::Verb(HelixVerb::CopySelectionOnLine { line_delta: -1 })
            }
            "delete_selection" | "delete" => Self::Delete,
            "change_selection" | "change" => Self::Change,
            "yank" | "yank_selection" => Self::Yank,
            "paste_after" => Self::PasteAfter,
            "paste_before" => Self::PasteBefore,
            "replace_with_yanked" => Self::PasteReplace,
            "undo" => Self::Undo,
            "redo" => Self::Redo,
            "search" => Self::Search,
            "search_backward" => Self::SearchBackward,
            "command_line" | "command_mode" => Self::CommandLine,
            "save" => Self::Save,
            "resync" => Self::Resync,
            "repeat_insert" | "repeat_last_insert" => Self::RepeatInsert,
            "format_preview" | "format" => Self::FormatPreview,
            "expand_selection" | "expand_syntax_selection" => Self::ExpandSyntaxSelection,
            "shrink_selection" | "shrink_syntax_selection" => Self::ShrinkSyntaxSelection,
            "inline_approve" => Self::InlineApprove,
            "inline_discard" => Self::InlineDiscard,
            _ => return Self::parse_global(name),
        };
        Some(action)
    }

    fn parse_global(name: &str) -> Option<Self> {
        let encoded = serde_json::to_string(name).ok()?;
        serde_json::from_str::<ActionKey>(&encoded)
            .ok()
            .map(Self::Global)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Command(command) => command.config_name(),
            Self::Motion(command) => match command {
                EditorCommand::MoveLeft => "move_char_left",
                EditorCommand::MoveRight => "move_char_right",
                EditorCommand::MoveUp => "move_char_up",
                EditorCommand::MoveDown => "move_char_down",
                EditorCommand::WordForward => "move_next_word_start",
                EditorCommand::WordBackward => "move_prev_word_start",
                EditorCommand::WordEnd => "move_next_word_end",
                EditorCommand::LongWordForward => "move_next_long_word_start",
                EditorCommand::LongWordBackward => "move_prev_long_word_start",
                EditorCommand::LongWordEnd => "move_next_long_word_end",
                EditorCommand::LineStart => "goto_line_start",
                EditorCommand::LineEnd => "goto_line_end",
                EditorCommand::BufferStart => "goto_file_start",
                EditorCommand::BufferEnd => "goto_file_end",
                EditorCommand::FirstNonWhitespace => "goto_first_nonwhitespace",
                EditorCommand::PageUp => "page_up",
                EditorCommand::PageDown => "page_down",
                EditorCommand::HalfPageUp => "half_page_up",
                EditorCommand::HalfPageDown => "half_page_down",
                _ => "motion",
            },
            Self::Insert(_) => "insert_mode",
            Self::OpenLine(_) => "open_line",
            Self::Verb(_) => "selection_verb",
            Self::Delete => "delete_selection",
            Self::Change => "change_selection",
            Self::Yank => "yank",
            Self::PasteAfter => "paste_after",
            Self::PasteBefore => "paste_before",
            Self::PasteReplace => "replace_with_yanked",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Search => "search",
            Self::SearchBackward => "search_backward",
            Self::CommandLine => "command_line",
            Self::Save => "save",
            Self::Resync => "resync",
            Self::RepeatInsert => "repeat_insert",
            Self::FormatPreview => "format_preview",
            Self::ExpandSyntaxSelection => "expand_selection",
            Self::ShrinkSyntaxSelection => "shrink_selection",
            Self::InlineApprove => "inline_approve",
            Self::InlineDiscard => "inline_discard",
            Self::Global(action) => action.label(),
        }
    }
}

/// A key sequence waiting to be completed by the configured editor keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeymapPath {
    keys: [KeyPattern; MAX_MENU_DEPTH],
    len: u8,
}

impl KeymapPath {
    pub fn root() -> Self {
        Self::default()
    }

    pub fn child(self, key: KeyPattern) -> Option<Self> {
        if self.len as usize >= MAX_MENU_DEPTH {
            return None;
        }
        let mut next = self;
        next.keys[next.len as usize] = key;
        next.len += 1;
        Some(next)
    }

    pub fn is_root(self) -> bool {
        self.len == 0
    }

    pub fn keys(&self) -> &[KeyPattern] {
        &self.keys[..self.len as usize]
    }

    pub fn label(self) -> String {
        self.keys()
            .iter()
            .map(|key| key.label())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// One node of the configured key-sequence tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BindingNode {
    children: Vec<(KeyPattern, BindingNode)>,
    action: Option<EditorKeyAction>,
}

/// How one key resolves against the configured editor keymap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyLookup {
    Action(EditorKeyAction),
    Pending(KeymapPath),
}

impl BindingNode {
    fn child_for_event(&self, key: KeyEvent) -> Option<(KeyPattern, &BindingNode)> {
        self.children
            .iter()
            .find(|(pattern, _)| pattern.matches(key))
            .map(|(pattern, node)| (*pattern, node))
    }

    fn child_for_pattern(&self, key: KeyPattern) -> Option<&BindingNode> {
        self.children
            .iter()
            .find(|(pattern, _)| pattern.label() == key.label())
            .map(|(_, node)| node)
    }

    fn lookup(&self, path: &KeymapPath, key: KeyEvent) -> Option<KeyLookup> {
        let mut node = self;
        for pattern in path.keys() {
            node = node.child_for_pattern(*pattern)?;
        }
        let (pattern, child) = node.child_for_event(key)?;
        if let Some(action) = &child.action {
            return Some(KeyLookup::Action(action.clone()));
        }
        if child.children.is_empty() {
            return None;
        }
        path.child(pattern).map(KeyLookup::Pending)
    }

    fn insert(&mut self, keys: &[KeyPattern], action: EditorKeyAction) -> Result<(), String> {
        let Some((head, rest)) = keys.split_first() else {
            return Err("empty key sequence".into());
        };
        let label = head.label();
        let existing = self
            .children
            .iter()
            .position(|(pattern, _)| pattern.label() == label);
        if rest.is_empty() {
            if let Some(index) = existing {
                if !self.children[index].1.children.is_empty() {
                    return Err(format!(
                        "`{label}` is already the prefix of a longer key sequence"
                    ));
                }
                self.children[index].1.action = Some(action);
                return Ok(());
            }
            self.children.push((
                *head,
                BindingNode {
                    children: Vec::new(),
                    action: Some(action),
                },
            ));
            self.children.sort_by_key(|(pattern, _)| pattern.label());
            return Ok(());
        }
        if let Some(index) = existing {
            let child = &mut self.children[index].1;
            if child.action.is_some() {
                return Err(format!(
                    "`{label}` is already bound and cannot also be a prefix"
                ));
            }
            return child.insert(rest, action);
        }
        let mut child = BindingNode::default();
        child.insert(rest, action)?;
        self.children.push((*head, child));
        self.children.sort_by_key(|(pattern, _)| pattern.label());
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinorMode {
    pub id: String,
    pub entries: Vec<MenuEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorMenuEntry {
    pub key: String,
    pub label: String,
    pub is_menu: bool,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorMenuView {
    pub path: String,
    pub entries: Vec<EditorMenuEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorKeymap {
    menus: BTreeMap<String, MinorMode>,
    completion_popup: Option<bool>,
    editor_normal_root: BindingNode,
    editor_normal_bindings: Vec<(Vec<KeyPattern>, EditorKeyAction)>,
    global_bindings: Vec<(KeyPattern, ActionKey)>,
    composer_bindings: Vec<(KeyPattern, ActionKey)>,
    panel_bindings: Vec<(KeyPattern, ActionKey)>,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppScope {
    Global,
    Composer,
    Panel,
}

impl AppScope {
    fn name(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Composer => "composer",
            Self::Panel => "panel",
        }
    }
}

impl EditorPrefix {
    /// The minor mode this prefix is waiting in, when it is waiting in one.
    ///
    /// The space menu and its nested menus are one grammar, so the path is
    /// what tells the resolver which menu's entries the next key is
    /// matched against.
    pub fn space_menu_path(self) -> Option<MenuPath> {
        match self {
            EditorPrefix::Space => Some(MenuPath::root()),
            EditorPrefix::SpaceMenu(path) => Some(path),
            _ => None,
        }
    }
}

impl EditorCommandName {
    /// The snake_case name a configuration file binds this command by.
    ///
    /// Helix names its commands in snake_case, so the configuration's
    /// vocabulary is this one and not the colon line's short spellings.
    pub fn config_name(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::Quit => "quit",
            Self::WriteQuit => "write_quit",
            Self::ForceQuit => "force_quit",
            Self::Reload => "reload",
            Self::WriteAll => "write_all",
            Self::New => "new",
            Self::Open => "open",
            Self::Complete => "complete",
            Self::SplitRegex => "split_regex",
            Self::KeepRegex => "keep_regex",
            Self::RemoveRegex => "remove_regex",
            Self::SelectRegex => "select_regex",
            Self::RenamePreview => "rename_preview",
            Self::GotoLine => "goto_line",
            Self::LlmInsert => "llm_insert",
            Self::VimMode => "vim",
            Self::HelixMode => "helix",
        }
    }

    /// The command a configuration file's name binds.
    ///
    /// One list, the registry's own: a command that is not in
    /// the registry's ALL list has no name here either.
    pub fn from_config_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|command| command.config_name() == name)
    }
}

impl EditorKeymap {
    pub fn defaults() -> Self {
        let mut keymap = Self::default();
        match codegg::config::editor::parse_editor_config(DEFAULT_EDITOR_CONFIG) {
            Ok(config) => keymap.apply(&config),
            Err(error) => keymap.problems.push(format!(
                "the shipped editor configuration is unreadable: {error}"
            )),
        }
        keymap
    }

    pub fn load(project_root: Option<&std::path::Path>) -> Self {
        let mut keymap = Self::defaults();
        let loaded = codegg::config::editor::load_editor_config(project_root);
        keymap.apply(&loaded.config);
        keymap.problems.extend(loaded.problems);
        keymap
    }

    pub fn apply(&mut self, config: &EditorConfigFile) {
        if let Some(flag) = config.editor.completion_popup {
            self.completion_popup = Some(flag);
        }
        for binding in config.flatten_legacy_modes() {
            match binding.mode.as_str() {
                "normal" => self.apply_editor_binding(&binding),
                "insert" | "select" => self.problems.push(format!(
                    "`keys.{}` is not a mode the editor can configure yet",
                    binding.mode
                )),
                _ => {}
            }
        }
        for binding in config.flatten_focus(KeymapFocus::Editor) {
            match binding.mode.as_str() {
                "normal" => self.apply_editor_binding(&binding),
                other => self.problems.push(format!(
                    "`keys.editor.{other}` is not a mode the editor can configure yet"
                )),
            }
        }
        for binding in config.flatten_focus(KeymapFocus::Global) {
            self.apply_app_binding(&binding, AppScope::Global);
        }
        for binding in config.flatten_focus(KeymapFocus::Composer) {
            self.apply_app_binding(&binding, AppScope::Composer);
        }
        for binding in config.flatten_focus(KeymapFocus::Panel) {
            self.apply_app_binding(&binding, AppScope::Panel);
        }
    }

    fn apply_editor_binding(&mut self, binding: &ScopedKeyBinding) {
        let mut keys = Vec::new();
        for text in &binding.keys {
            let Some(key) = KeyPattern::parse(text) else {
                self.problems
                    .push(format!("`{text}` is not a key this editor can press"));
                return;
            };
            keys.push(key);
        }
        if keys.len() > MAX_MENU_DEPTH {
            self.problems.push(format!(
                "`{}` nests deeper than the editor allows",
                keys.iter()
                    .map(|key| key.label())
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
            return;
        }
        let Some(action) = EditorKeyAction::parse(&binding.action) else {
            self.problems.push(format!(
                "`{}` is not an action this editor knows",
                binding.action
            ));
            return;
        };
        if keys.len() == 1 && keys[0].label() == "space" {
            self.problems.push(
                "`space` opens the editor's minor-mode menu and cannot be bound to a single action"
                    .into(),
            );
            return;
        }
        if keys[0].label() == "space" {
            if let Err(problem) = self.insert_space_action(&keys, action) {
                self.problems.push(problem);
            }
            return;
        }
        match self.editor_normal_root.insert(&keys, action.clone()) {
            Ok(()) => {
                if let Some(slot) = self
                    .editor_normal_bindings
                    .iter_mut()
                    .find(|(existing, _)| {
                        existing.len() == keys.len()
                            && existing
                                .iter()
                                .zip(keys.iter())
                                .all(|(left, right)| left.label() == right.label())
                    })
                {
                    slot.1 = action;
                } else {
                    self.editor_normal_bindings.push((keys, action));
                }
            }
            Err(problem) => self.problems.push(problem),
        }
    }

    fn insert_space_action(
        &mut self,
        keys: &[KeyPattern],
        action: EditorKeyAction,
    ) -> Result<(), String> {
        let leaf_key = *keys
            .last()
            .ok_or_else(|| "empty key sequence".to_string())?;
        let parent_keys = &keys[1..keys.len() - 1];
        let mut path = MenuPath::root();
        for key in parent_keys {
            let child = path
                .child(*key)
                .ok_or_else(|| format!("`{}` nests deeper than the editor allows", path.label()))?;
            self.set_menu_entry(path, *key, MenuAction::Menu(child));
            path = child;
        }
        let menu_action = match action {
            EditorKeyAction::Command(command) => MenuAction::Command(command),
            other => MenuAction::KeyAction(other),
        };
        self.set_menu_entry(path, leaf_key, menu_action);
        Ok(())
    }

    fn set_menu_entry(&mut self, path: MenuPath, key: KeyPattern, action: MenuAction) {
        let id = path.id();
        let mode = self.menus.entry(id.clone()).or_insert_with(|| MinorMode {
            id,
            entries: Vec::new(),
        });
        match mode
            .entries
            .iter_mut()
            .find(|entry| entry.key.label() == key.label())
        {
            Some(entry) => entry.action = action,
            None => {
                mode.entries.push(MenuEntry { key, action });
                mode.entries.sort_by_key(|entry| entry.key.label());
            }
        }
    }

    fn apply_app_binding(&mut self, binding: &ScopedKeyBinding, scope: AppScope) {
        let focus = scope.name();
        let supported_mode = match scope {
            AppScope::Global | AppScope::Composer => {
                matches!(binding.mode.as_str(), "normal" | "insert")
            }
            AppScope::Panel => binding.mode == "normal",
        };
        if !supported_mode {
            self.problems.push(format!(
                "`keys.{focus}.{}` is not a mode the {focus} scope supports",
                binding.mode
            ));
            return;
        }
        if binding.keys.len() != 1 {
            self.problems.push(format!(
                "`{}` in the {focus} scope is a multi-key sequence, which the {focus} scope does not support yet",
                binding.keys.join(" ")
            ));
            return;
        }
        let Some(pattern) = KeyPattern::parse(&binding.keys[0]) else {
            self.problems.push(format!(
                "`{}` is not a key this editor can press",
                binding.keys[0]
            ));
            return;
        };
        let encoded = serde_json::to_string(&binding.action).unwrap_or_default();
        let Some(action) = serde_json::from_str::<ActionKey>(&encoded).ok() else {
            self.problems
                .push(format!("`{}` is not a global action", binding.action));
            return;
        };
        let list = match scope {
            AppScope::Global => &mut self.global_bindings,
            AppScope::Composer => &mut self.composer_bindings,
            AppScope::Panel => &mut self.panel_bindings,
        };
        if let Some(slot) = list
            .iter_mut()
            .find(|(existing, _)| existing.label() == pattern.label())
        {
            slot.1 = action;
        } else {
            list.push((pattern, action));
        }
    }

    /// Look one key up in the configured editor Normal-mode tree.
    ///
    /// `None` for `path` starts from the root; `Some(path)` continues a
    /// sequence already waiting for its next key.
    pub fn editor_normal_lookup(
        &self,
        path: Option<KeymapPath>,
        key: KeyEvent,
    ) -> Option<KeyLookup> {
        let path = path.unwrap_or_else(KeymapPath::root);
        self.editor_normal_root.lookup(&path, key)
    }

    pub fn editor_normal_bindings(&self) -> &[(Vec<KeyPattern>, EditorKeyAction)] {
        &self.editor_normal_bindings
    }

    pub fn global_action_for(&self, key: KeyEvent) -> Option<ActionKey> {
        self.global_bindings
            .iter()
            .find(|(pattern, _)| pattern.matches(key))
            .map(|(_, action)| *action)
    }

    pub fn global_bindings(&self) -> &[(KeyPattern, ActionKey)] {
        &self.global_bindings
    }

    pub fn composer_bindings(&self) -> &[(KeyPattern, ActionKey)] {
        &self.composer_bindings
    }

    pub fn panel_bindings(&self) -> &[(KeyPattern, ActionKey)] {
        &self.panel_bindings
    }

    /// The configured bindings as `(key, action, scope)` rows for help.
    pub fn help_rows(&self) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for (keys, action) in &self.editor_normal_bindings {
            let key = keys
                .iter()
                .map(|key| key.label())
                .collect::<Vec<_>>()
                .join(" ");
            out.push((key, action.label().to_string(), "editor normal".to_string()));
        }
        for (pattern, action) in &self.global_bindings {
            out.push((
                pattern.label(),
                action.label().to_string(),
                "global".to_string(),
            ));
        }
        for (pattern, action) in &self.composer_bindings {
            out.push((
                pattern.label(),
                action.label().to_string(),
                "composer".to_string(),
            ));
        }
        for (pattern, action) in &self.panel_bindings {
            out.push((
                pattern.label(),
                action.label().to_string(),
                "panel".to_string(),
            ));
        }
        out
    }

    pub fn apply_global(&self, map: &mut HashMap<(KeyModifiers, KeyCode), InputAction>) {
        Self::apply_action_bindings(&self.global_bindings, map);
    }

    pub fn apply_composer(&self, map: &mut HashMap<(KeyModifiers, KeyCode), InputAction>) {
        Self::apply_action_bindings(&self.composer_bindings, map);
    }

    pub fn apply_panel(&self, map: &mut HashMap<(KeyModifiers, KeyCode), InputAction>) {
        Self::apply_action_bindings(&self.panel_bindings, map);
    }

    fn apply_action_bindings(
        list: &[(KeyPattern, ActionKey)],
        map: &mut HashMap<(KeyModifiers, KeyCode), InputAction>,
    ) {
        for (pattern, action) in list {
            for spelling in pattern.event_spellings() {
                map.insert(spelling, action.to_input_action());
            }
        }
    }

    pub fn menu(&self, id: &str) -> Option<&MinorMode> {
        self.menus.get(id)
    }

    pub fn completion_popup_enabled(&self) -> bool {
        self.completion_popup.unwrap_or(true)
    }

    pub fn menu_view(&self, path: MenuPath) -> Option<EditorMenuView> {
        let mut entries: Vec<EditorMenuEntry> = Vec::new();
        if path.is_root() {
            for leaf in crate::editor::SPACE_LEAVES {
                let Some((_, label)) = crate::editor::SPACE_LEAF_LABELS
                    .iter()
                    .find(|(glyph, _)| *glyph == leaf.glyph)
                else {
                    continue;
                };
                let available = !matches!(
                    leaf.action,
                    crate::editor::PrefixAction::Effect(
                        crate::editor_effect::EditorPendingEffect::Unavailable(_)
                    )
                );
                entries.push(EditorMenuEntry {
                    key: leaf.glyph.to_string(),
                    label: (*label).to_string(),
                    is_menu: false,
                    available,
                });
            }
        }
        if let Some(mode) = self.menus.get(&path.id()) {
            for entry in &mode.entries {
                let key = entry.key.label();
                let is_menu = matches!(entry.action, MenuAction::Menu(_));
                let label = match &entry.action {
                    MenuAction::Command(command) => command.help().to_string(),
                    MenuAction::KeyAction(action) => action.label().to_string(),
                    MenuAction::Menu(_) => format!("the {key} menu"),
                };
                match entries.iter_mut().find(|slot| slot.key == key) {
                    Some(slot) => {
                        slot.label = label;
                        slot.is_menu = is_menu;
                        slot.available = true;
                    }
                    None => entries.push(EditorMenuEntry {
                        key,
                        label,
                        is_menu,
                        available: true,
                    }),
                }
            }
        }
        if entries.is_empty() {
            return None;
        }
        Some(EditorMenuView {
            path: path.title(),
            entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::config::editor::parse_editor_config;

    fn key(text: &str) -> KeyPattern {
        KeyPattern::parse(text).expect("a key this editor can press")
    }

    fn space_q() -> MenuPath {
        MenuPath::root().child(key("q")).expect("one level deep")
    }

    #[test]
    fn the_shipped_defaults_bind_the_space_menu_to_llm_insert() {
        let keymap = EditorKeymap::defaults();
        assert!(keymap.problems.is_empty(), "{:?}", keymap.problems);
        let menu = keymap.menu(&space_q().id()).expect("the q menu");
        assert_eq!(menu.entries.len(), 1);
        let entry = &menu.entries[0];
        assert_eq!(entry.key.label(), "a");
        assert_eq!(
            entry.action,
            MenuAction::Command(EditorCommandName::LlmInsert)
        );
        assert_eq!(
            keymap.menu(&MenuPath::root().id()).map(|m| m.entries.len()),
            Some(1)
        );
    }

    #[test]
    fn the_defaults_leave_the_completion_popup_on() {
        assert!(EditorKeymap::defaults().completion_popup_enabled());
    }

    #[test]
    fn a_configured_command_binds_by_its_snake_case_name() {
        let config = parse_editor_config("[keys.normal.space.q]\na = \"llm_insert\"\n")
            .expect("a readable configuration");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        let menu = keymap.menu(&space_q().id()).expect("the q menu");
        assert_eq!(
            menu.entries[0].action,
            MenuAction::Command(EditorCommandName::LlmInsert)
        );
    }

    #[test]
    fn an_unknown_command_is_reported_and_not_bound() {
        let config = parse_editor_config("[keys.normal.space.q]\na = \"not_a_command\"\n")
            .expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert!(keymap
            .problems
            .iter()
            .any(|problem| problem.contains("not_a_command")));
        let menu = keymap.menu(&space_q().id()).expect("the q menu");
        assert_eq!(
            menu.entries.len(),
            1,
            "an unusable binding leaves the shipped default in place"
        );
        assert_eq!(
            menu.entries[0].action,
            MenuAction::Command(EditorCommandName::LlmInsert)
        );
    }

    fn plain_char(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
    }

    #[test]
    fn a_configured_sequence_can_be_rooted_at_any_key() {
        let config =
            parse_editor_config("[keys.normal.x]\na = \"llm_insert\"\n").expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert!(keymap.problems.is_empty(), "{:?}", keymap.problems);
        let Some(KeyLookup::Pending(path)) = keymap.editor_normal_lookup(None, plain_char('x'))
        else {
            panic!("x opens the configured sequence");
        };
        assert_eq!(
            keymap.editor_normal_lookup(Some(path), plain_char('a')),
            Some(KeyLookup::Action(EditorKeyAction::Command(
                EditorCommandName::LlmInsert
            )))
        );
    }

    #[test]
    fn a_direct_normal_chord_binds_a_configurable_action() {
        let config = parse_editor_config("[keys.normal]\nx = \"llm_insert\"\n").expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert!(keymap.problems.is_empty(), "{:?}", keymap.problems);
        assert_eq!(
            keymap.editor_normal_lookup(None, plain_char('x')),
            Some(KeyLookup::Action(EditorKeyAction::Command(
                EditorCommandName::LlmInsert
            )))
        );
    }

    #[test]
    fn canonical_scoped_bindings_override_the_legacy_alias() {
        let config = parse_editor_config(
            "[keys.normal]\nx = \"llm_insert\"\n[keys.editor.normal]\nx = \"select_line\"\n",
        )
        .expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert_eq!(
            keymap.editor_normal_lookup(None, plain_char('x')),
            Some(KeyLookup::Action(EditorKeyAction::Verb(
                HelixVerb::SelectLine
            )))
        );
    }

    #[test]
    fn a_key_cannot_be_both_an_action_and_a_prefix() {
        let config = parse_editor_config(
            "[keys.normal]\nx = \"select_line\"\n[keys.editor.normal.x]\na = \"llm_insert\"\n",
        )
        .expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert!(
            keymap
                .problems
                .iter()
                .any(|problem| problem.contains("already bound")),
            "{:?}",
            keymap.problems
        );
        assert_eq!(
            keymap.editor_normal_lookup(None, plain_char('x')),
            Some(KeyLookup::Action(EditorKeyAction::Verb(
                HelixVerb::SelectLine
            )))
        );
    }

    #[test]
    fn unknown_actions_and_unsupported_scopes_are_reported() {
        let config = parse_editor_config(
            "[keys.editor.normal]\nx = \"not_an_action\"\n[keys.global.select]\n\"C-x\" = \"help\"\n[keys.global.normal.g]\nx = \"help\"\n",
        )
        .expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert!(keymap.problems.iter().any(|p| p.contains("not_an_action")));
        assert!(keymap.problems.iter().any(|p| p.contains("global.select")));
        assert!(keymap
            .problems
            .iter()
            .any(|p| p.contains("multi-key sequence")));
    }

    #[test]
    fn global_composer_and_panel_bindings_layer_over_the_static_maps() {
        let config = parse_editor_config(
            "[keys.global.normal]\n\"C-t\" = \"help\"\n[keys.composer.normal]\nx = \"cancel\"\n[keys.panel.normal]\nj = \"quit\"\n",
        )
        .expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert!(keymap.problems.is_empty(), "{:?}", keymap.problems);
        assert_eq!(
            keymap.global_action_for(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL)),
            Some(ActionKey::Help)
        );
        let mut base = HashMap::new();
        keymap.apply_global(&mut base);
        keymap.apply_composer(&mut base);
        assert_eq!(
            base.get(&(KeyModifiers::CONTROL, KeyCode::Char('t'))),
            Some(&InputAction::Help)
        );
        assert_eq!(
            base.get(&(KeyModifiers::NONE, KeyCode::Char('x'))),
            Some(&InputAction::Cancel)
        );
        let mut panel = HashMap::new();
        keymap.apply_panel(&mut panel);
        assert_eq!(
            panel.get(&(KeyModifiers::NONE, KeyCode::Char('j'))),
            Some(&InputAction::Quit)
        );
    }

    #[test]
    fn the_completion_popup_can_be_switched_off() {
        let config = parse_editor_config("[editor]\ncompletion-popup = false\n").expect("readable");
        let mut keymap = EditorKeymap::defaults();
        keymap.apply(&config);
        assert!(!keymap.completion_popup_enabled());
    }

    #[test]
    fn key_patterns_parse_helix_spellings() {
        assert_eq!(key("a").glyph, Some('a'));
        assert_eq!(key("A").glyph, Some('A'));
        assert_eq!(key("space").named, Some(NamedKey::Space));
        assert_eq!(key("esc").named, Some(NamedKey::Esc));
        assert!(key("C-x").modifiers.control);
        assert!(key("A-x").modifiers.alt);
        assert_eq!(key("S-x").glyph, Some('X'));
        assert!(KeyPattern::parse("").is_none());
        assert!(KeyPattern::parse("ab").is_none());
        assert!(KeyPattern::parse("nope").is_none());
    }

    #[test]
    fn a_key_pattern_matches_the_key_it_names() {
        let plain = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
        assert!(key("a").matches(plain));
        assert!(!key("A").matches(plain));
        assert!(key("A").matches(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::SHIFT)));
        assert!(key("A").matches(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::NONE)));
        assert!(!key("a").matches(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::SHIFT)));
        assert!(key("C-x").matches(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)));
        assert!(!key("C-x").matches(plain));
        assert!(key("space").matches(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)));
        assert!(key("esc").matches(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    }

    #[test]
    fn a_project_config_extends_the_shipped_defaults() {
        let root = std::env::temp_dir().join(format!("codegg-keymap-{}", std::process::id()));
        let project = root.join("repo");
        std::fs::create_dir_all(project.join(".codegg")).expect("the project config dir");
        std::fs::write(
            project.join(".codegg").join("editor.toml"),
            "[keys.normal.space.q]\nb = \"llm_insert\"\n",
        )
        .expect("the project config");
        let keymap = EditorKeymap::load(Some(&project));
        std::fs::remove_dir_all(&root).ok();
        let menu = keymap.menu(&space_q().id()).expect("the q menu");
        let keys: Vec<String> = menu.entries.iter().map(|entry| entry.key.label()).collect();
        assert!(
            keys.contains(&"b".to_string()),
            "the project binding is loaded: {keys:?}"
        );
        assert!(
            keys.contains(&"a".to_string()),
            "the shipped default survives: {keys:?}"
        );
    }
    #[test]
    fn the_root_menu_lists_the_built_in_space_leaves() {
        let keymap = EditorKeymap::defaults();
        let menu = keymap.menu_view(MenuPath::root()).expect("the root menu");
        assert!(
            menu.entries.iter().any(|entry| entry.key == "q"),
            "the configured submenu is listed"
        );
        assert!(
            menu.entries.iter().any(|entry| entry.key == "f"),
            "a built-in leaf is listed"
        );
        assert!(
            menu.entries.iter().any(|entry| entry.key == "?"),
            "the palette entry is listed"
        );
    }

    #[test]
    fn a_nested_menu_lists_only_its_own_entries() {
        let keymap = EditorKeymap::defaults();
        let menu = keymap.menu_view(space_q()).expect("the q menu");
        assert_eq!(menu.entries.len(), 1);
        assert_eq!(menu.entries[0].key, "a");
    }

    #[test]
    fn a_menu_path_names_its_menu() {
        let root = MenuPath::root();
        assert_eq!(root.id(), "space");
        assert_eq!(root.label(), "space");
        let nested = root.child(key("q")).expect("one level deep");
        assert_eq!(nested.id(), "space.q");
        assert_eq!(nested.label(), "space q");
        assert!(root
            .child(key("r"))
            .and_then(|p| p.child(key("s")))
            .is_some());
        let mut deep = root;
        for _ in 0..MAX_MENU_DEPTH {
            deep = deep.child(key("z")).expect("room to nest");
        }
        assert!(deep.child(key("z")).is_none());
    }
}
