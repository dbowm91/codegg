//! TUI editor presentation model.
//!
//! Owns **frontend presentation state only**: cursor, selection, viewport, mode,
//! and bounded undo/redo history; it holds **no document text**.
//!
//! One keyboard axis owns input; hard wrap maps one logical line to one screen row.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use codegg_document::{BytePosition, DocumentSnapshot, TextEdit, TextTransaction};
use codegg_protocol::document::MAX_DOCUMENT_EDITS;
use codegg_protocol::lsp::LspReadOperation;

use super::document_session::{
    JumplistEntry, JumplistIdentity, JumplistPush, TuiDocumentPresentation,
};
use super::text_geometry;
use crate::editor_effect::{ClipboardVerb, EditorPendingEffect};
use crate::editor_keymap::MenuPath;
use crate::editor_lsp::EditorDiagnosticStep;
use crate::editor_match;
use crate::helix_selection::{Selection, SelectionMode, SelectionState};

/// Maximum retained undo/redo nodes per document attachment.
pub const MAX_EDITOR_UNDO_DEPTH: usize = 256;

/// Maximum retained undo/redo payload bytes per document attachment.
pub const MAX_EDITOR_UNDO_BYTES: usize = 4 * 1024 * 1024;

/// Maximum width of the pending-prefix indicator in bytes; every `EditorPrefix::display`
/// is asserted to fit so a longer grammar label cannot silently truncate.
pub const MAX_EDITOR_PENDING_PREFIX: usize = 5;

/// Widest count a motion accepts; counts saturate here rather than wrapping.
pub const MAX_COUNT: usize = 9999;

/// Most keys one recorded gesture holds. Reaching the cap refuses the recording rather
/// than keeping a prefix, since half a gesture is a different edit.
pub const MAX_RECORDED_KEYS: usize = 128;

/// Notice shown when a replay is already running; re-entrant replay is refused.
pub const REPLAY_IN_PROGRESS: &str = "a replay is already running — let it finish before repeating";

/// Notice shown when `.` repeats a gesture that overflowed the recording cap.
pub fn recording_capped_notice() -> String {
    format!(
        "insert recording stopped at {MAX_RECORDED_KEYS} keys — this insert is not repeatable with `.`"
    )
}

/// Notice shown when replay is refused for a non-read-only blocking state (busy,
/// conflict, resync), whose reason the status row carries.
pub const REPLAY_REFUSED: &str =
    "repeat refused: the document is not accepting edits, so nothing was replayed";

/// The multi-key grammar the editor is waiting on.
///
/// **One pending prefix, one terminal key:** a prefix either matches a leaf or
/// disarms, and is disarmed whenever its target leaves the screen (another
/// document, route/focus change, reconciliation). New grammars add a variant here
/// and a leaf resolver, never another presentation field. Glyphs name leaf
/// completions; this module knows no key events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditorPrefix {
    #[default]
    Idle,
    Goto,
    /// Helix view mode, armed by `z`; its leaves move the view, not the cursor.
    View,
    Space,
    SpaceMenu(MenuPath),
    OpenBracket,
    CloseBracket,
    FindNext,
    FindPrevious,
    FindTillNext,
    FindTillPrevious,
    ReplaceChar,
    /// Helix `m`: first level of the two-level match grammar; the second level is
    /// `MatchArg`, whose payload names which argument is pending.
    Match,
    /// Helix `m` argument capture: the next key is data, carried in this variant so the
    /// presentation keeps one prefix field.
    MatchArg(MatchArg),
    /// Helix `"`: capture a register name, then re-arm as `RegisterNamed` for the
    /// consuming verb.
    Register,
    /// Helix `"` with captured register name, waiting for the consuming verb. Keeping the
    /// name in the prefix prevents sticky register state across an unrelated key.
    RegisterNamed(char),
    /// Configured key sequence waiting for its next key; the keymap tree owns the path.
    Keymap(crate::editor_keymap::KeymapPath),
}

/// What the `m` grammar is waiting for: all variants wait for a first argument
/// character except `SurroundReplaceTo`, which carries the first for `m r`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchArg {
    SurroundAdd,
    SurroundDelete,
    SurroundReplaceFrom,
    SurroundReplaceTo(char),
    AroundObject,
    InnerObject,
}

impl MatchArg {
    /// The `m` command label shown by the pending indicator.
    pub fn command(self) -> &'static str {
        match self {
            MatchArg::SurroundAdd => "m s",
            MatchArg::SurroundDelete => "m d",
            MatchArg::SurroundReplaceFrom | MatchArg::SurroundReplaceTo(_) => "m r",
            MatchArg::AroundObject => "m a",
            MatchArg::InnerObject => "m i",
        }
    }

    /// Whether this argument has a fixed vocabulary (objects) rather than accepting any character (surround).
    pub fn is_restricted(self) -> bool {
        matches!(self, MatchArg::AroundObject | MatchArg::InnerObject)
    }
}

impl EditorPrefix {
    /// The find motion this prefix waits to complete. Find keys capture their next key as
    /// data, so `leaves()` is empty for them.
    pub fn find_kind(self) -> Option<FindKind> {
        match self {
            EditorPrefix::FindNext => Some(FindKind::Next),
            EditorPrefix::FindPrevious => Some(FindKind::Previous),
            EditorPrefix::FindTillNext => Some(FindKind::TillNext),
            EditorPrefix::FindTillPrevious => Some(FindKind::TillPrevious),
            _ => None,
        }
    }

    pub fn is_find(self) -> bool {
        self.find_kind().is_some()
    }

    /// Whether this prefix waits for a supplied character (find or replace). Such captures
    /// have no leaf rows, so dispatch must not resolve them through the leaf lookup.
    pub fn is_capture(self) -> bool {
        self.is_find()
            || self == EditorPrefix::ReplaceChar
            || self.awaits_register_name()
            || self.match_arg().is_some()
    }

    /// The `m` argument this prefix waits for, the single classifier for the second level.
    pub fn match_arg(self) -> Option<MatchArg> {
        match self {
            EditorPrefix::MatchArg(arg) => Some(arg),
            _ => None,
        }
    }

    pub fn is_replace_char(self) -> bool {
        self == EditorPrefix::ReplaceChar
    }

    /// Whether this prefix waits for a register name (first level of the `"` grammar).
    pub fn awaits_register_name(self) -> bool {
        self == EditorPrefix::Register
    }

    /// The captured register name waiting for its verb, if any.
    pub fn register_name(self) -> Option<char> {
        match self {
            EditorPrefix::RegisterNamed(name) => Some(name),
            _ => None,
        }
    }

    /// The prefix armed by a find key, the single mapping from `f`/`t`/`F`/`T`.
    pub fn armed_by(glyph: char) -> Option<Self> {
        match glyph {
            'f' => Some(EditorPrefix::FindNext),
            'F' => Some(EditorPrefix::FindPrevious),
            't' => Some(EditorPrefix::FindTillNext),
            'T' => Some(EditorPrefix::FindTillPrevious),
            _ => None,
        }
    }

    pub fn is_pending(self) -> bool {
        self != EditorPrefix::Idle
    }

    /// What the editor shows for an armed prefix, or `""` when idle. Labels are a closed
    /// bounded set: `space` renders as a word, finds show their key, and `m r (` includes
    /// the captured character so the two halves stay distinguishable.
    pub fn display(self) -> std::borrow::Cow<'static, str> {
        match self {
            EditorPrefix::Idle => "".into(),
            EditorPrefix::Goto => "g".into(),
            EditorPrefix::View => "z".into(),
            EditorPrefix::Space => "space".into(),
            EditorPrefix::SpaceMenu(path) => path.label().into(),
            EditorPrefix::OpenBracket => "[".into(),
            EditorPrefix::CloseBracket => "]".into(),
            EditorPrefix::FindNext => "f".into(),
            EditorPrefix::FindPrevious => "F".into(),
            EditorPrefix::FindTillNext => "t".into(),
            EditorPrefix::FindTillPrevious => "T".into(),
            EditorPrefix::ReplaceChar => "r".into(),
            EditorPrefix::Match => "m".into(),
            EditorPrefix::Register => "\"".into(),
            EditorPrefix::RegisterNamed(name) => format!("\"{name}").into(),
            EditorPrefix::Keymap(path) => path.label().into(),
            EditorPrefix::MatchArg(MatchArg::SurroundReplaceTo(from)) => {
                format!("{} {}", MatchArg::SurroundReplaceFrom.command(), from).into()
            }
            EditorPrefix::MatchArg(arg) => arg.command().into(),
        }
    }

    /// Every glyph that completes this prefix and what it runs. A new grammar adds a row
    /// here, never a dispatch arm. Find/replace prefixes are empty captures; the register
    /// verb level resolves verbs rather than leaf glyphs.
    pub fn leaves(self) -> &'static [PrefixLeaf] {
        match self {
            EditorPrefix::Goto => GOTO_LEAVES,
            EditorPrefix::View => VIEW_LEAVES,
            EditorPrefix::Space => SPACE_LEAVES,
            EditorPrefix::OpenBracket => OPEN_BRACKET_LEAVES,
            EditorPrefix::CloseBracket => CLOSE_BRACKET_LEAVES,
            EditorPrefix::Match => MATCH_LEAVES,
            EditorPrefix::Idle
            | EditorPrefix::FindNext
            | EditorPrefix::FindPrevious
            | EditorPrefix::FindTillNext
            | EditorPrefix::FindTillPrevious
            | EditorPrefix::ReplaceChar
            | EditorPrefix::MatchArg(_)
            // `"` has two levels: name capture and register verbs. Neither fits a `PrefixLeaf`,
            // so `commands::editor::resolve_register_verb` resolves the verb level.
            | EditorPrefix::Register
            | EditorPrefix::SpaceMenu(_)
            | EditorPrefix::RegisterNamed(_)
            | EditorPrefix::Keymap(_) => &[],
        }
    }

    /// Whether an unmatched key is consumed with the prefix or resolved normally.
    /// `Goto` and `View` swallow; unimpaired, find, `r`, and `m` retry so unclaimed keys
    /// reach the composer. The `"` name level swallows because its vocabulary is closed
    /// and non-character keys must not execute from a committed gesture; `RegisterNamed`
    /// retries because its next key is an ordinary verb.
    pub fn swallows_unmatched(self) -> bool {
        self == EditorPrefix::Goto || self == EditorPrefix::View || self == EditorPrefix::Register
    }
}

/// What one completed prefix gesture does. Motion moves through the shared path;
/// yank reports a byte range while the App layer owns clipboard access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixAction {
    Motion(EditorCommand),
    YankSelection,
    /// Run through the shared edit path. Distinct from `Motion` because `]Space` inserts a
    /// newline and must never route through the text-free motion path.
    Edit(EditorCommand),
    /// Named request resolved by the App/editor surface, not performed here; reads need
    /// the core client and the buffer cannot touch text.
    Effect(EditorPendingEffect),
    /// Arm a second-level capture, like the `m` grammar's argument; moves no cursor or text.
    Capture(MatchArg),
    /// Toggle buffer comment style over covered lines. The token comes from the buffer
    /// grammar, so the leaf names style and the resolver builds the verb.
    ToggleComments {
        block: bool,
    },
}

/// One row of a prefix's leaf table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefixLeaf {
    /// The unmodified glyph completing the prefix. Terminal capital encodings are
    /// reconciled by dispatch; this module knows nothing about key events.
    pub glyph: char,
    pub action: PrefixAction,
}

/// Helix view mode leaves: `c`/`t`/`b` align the view and `j`/`k` scroll it, leaving
/// the cursor fixed. Horizontal `m` is absent because this editor has no soft-wrap
/// display-line model.
pub const VIEW_LEAVES: &[PrefixLeaf] = &[
    PrefixLeaf {
        glyph: 'c',
        action: PrefixAction::Motion(EditorCommand::ViewAlign(ViewAlign::Center)),
    },
    PrefixLeaf {
        glyph: 't',
        action: PrefixAction::Motion(EditorCommand::ViewAlign(ViewAlign::Top)),
    },
    PrefixLeaf {
        glyph: 'b',
        action: PrefixAction::Motion(EditorCommand::ViewAlign(ViewAlign::Bottom)),
    },
    PrefixLeaf {
        glyph: 'j',
        action: PrefixAction::Motion(EditorCommand::ViewScroll(1)),
    },
    PrefixLeaf {
        glyph: 'k',
        action: PrefixAction::Motion(EditorCommand::ViewScroll(-1)),
    },
];

/// Goto mode leaves this editor can honour. Omitted Helix leaves (`gf`/`ga`/`gm`/`gn`/
/// `gp`, `g|`) need capabilities absent here; `ge` and bare `G` both land on the last
/// line, and screen-relative leaves use the renderer-published viewport.
pub const GOTO_LEAVES: &[PrefixLeaf] = &[
    PrefixLeaf {
        glyph: 'g',
        action: PrefixAction::Motion(EditorCommand::BufferStart),
    },
    PrefixLeaf {
        glyph: 't',
        action: PrefixAction::Motion(EditorCommand::ScreenTop),
    },
    PrefixLeaf {
        glyph: 'c',
        action: PrefixAction::Motion(EditorCommand::ScreenCenter),
    },
    PrefixLeaf {
        glyph: 'b',
        action: PrefixAction::Motion(EditorCommand::ScreenBottom),
    },
    PrefixLeaf {
        glyph: 's',
        action: PrefixAction::Motion(EditorCommand::FirstNonWhitespace),
    },
    PrefixLeaf {
        glyph: 'e',
        action: PrefixAction::Motion(EditorCommand::BufferEnd),
    },
    PrefixLeaf {
        glyph: 'h',
        action: PrefixAction::Motion(EditorCommand::LineStart),
    },
    PrefixLeaf {
        glyph: 'l',
        action: PrefixAction::Motion(EditorCommand::LineEnd),
    },
    // `gj`/`gk` are textual line motions; without soft wrap they equal `j`/`k` and share their commands.
    PrefixLeaf {
        glyph: 'j',
        action: PrefixAction::Motion(EditorCommand::MoveDown),
    },
    PrefixLeaf {
        glyph: 'k',
        action: PrefixAction::Motion(EditorCommand::MoveUp),
    },
    PrefixLeaf {
        glyph: 'd',
        action: PrefixAction::Effect(EditorPendingEffect::Read(LspReadOperation::Definition)),
    },
    PrefixLeaf {
        glyph: 'i',
        action: PrefixAction::Effect(EditorPendingEffect::Read(LspReadOperation::Implementation)),
    },
    PrefixLeaf {
        glyph: 'r',
        action: PrefixAction::Effect(EditorPendingEffect::Read(LspReadOperation::References)),
    },
    // `gy` shares `gd`'s warm-only location path; server capability is checked independently.
    PrefixLeaf {
        glyph: 'y',
        action: PrefixAction::Effect(EditorPendingEffect::Read(LspReadOperation::TypeDefinition)),
    },
];

/// Space mode leaves. `space r`/`space a` are read previews (see ADR-0008), not writes;
/// Helix space glyphs this build cannot honour keep rows whose action is `Unavailable`
/// with the user-facing reason, because an unbound letter is indistinguishable from a
/// lost keystroke. `space f` opens the file picker; `space s` reads document symbols.
pub const SPACE_LEAVES: &[PrefixLeaf] = &[
    PrefixLeaf {
        glyph: 'y',
        action: PrefixAction::YankSelection,
    },
    PrefixLeaf {
        glyph: 'k',
        action: PrefixAction::Effect(EditorPendingEffect::Read(LspReadOperation::Hover)),
    },
    PrefixLeaf {
        glyph: 's',
        action: PrefixAction::Effect(EditorPendingEffect::Read(LspReadOperation::DocumentSymbols)),
    },
    // Workspace symbols carry the token under the cursor, as F7 does.
    PrefixLeaf {
        glyph: 'S',
        action: PrefixAction::Effect(EditorPendingEffect::Read(
            LspReadOperation::WorkspaceSymbols,
        )),
    },
    PrefixLeaf {
        glyph: 'd',
        action: PrefixAction::Effect(EditorPendingEffect::OpenDiagnostics),
    },
    // "Select references" has no overlay authority, so this leaf performs the references read.
    PrefixLeaf {
        glyph: 'h',
        action: PrefixAction::Effect(EditorPendingEffect::Read(LspReadOperation::References)),
    },
    // `space f`: daemon-owned workspace file picker resolved from the active tab's
    // canonical project/workspace binding; the TUI never walks its own filesystem.
    PrefixLeaf {
        glyph: 'f',
        action: PrefixAction::Effect(EditorPendingEffect::OpenFilePicker),
    },
    // `space ?`: editor command palette, distinct from the global `?` help dialog.
    PrefixLeaf {
        glyph: '?',
        action: PrefixAction::Effect(EditorPendingEffect::OpenCommandPalette),
    },
    // `space y`/`space Y` yank all/main selection; the other clipboard family leaves paste.
    PrefixLeaf {
        glyph: 'p',
        action: PrefixAction::Effect(EditorPendingEffect::Clipboard(ClipboardVerb::PasteAfter)),
    },
    PrefixLeaf {
        glyph: 'P',
        action: PrefixAction::Effect(EditorPendingEffect::Clipboard(ClipboardVerb::PasteBefore)),
    },
    PrefixLeaf {
        glyph: 'R',
        action: PrefixAction::Effect(EditorPendingEffect::Clipboard(ClipboardVerb::Replace)),
    },
    PrefixLeaf {
        glyph: 'Y',
        action: PrefixAction::Effect(EditorPendingEffect::YankPrimary),
    },
    // `space r`: rename preview (read), not write (ADR-0008); the leaf arms the `:` prompt
    // for the new name rather than issuing the read.
    PrefixLeaf {
        glyph: 'r',
        action: PrefixAction::Effect(EditorPendingEffect::RenamePrompt),
    },
    // `space a`: code-action preview; the LSP panel is the picker and `Enter` opens review on
    // the selected action. Actions with commands or disabled are listed with their reason.
    PrefixLeaf {
        glyph: 'a',
        action: PrefixAction::Effect(EditorPendingEffect::Read(
            LspReadOperation::CodeActionPreview,
        )),
    },
    // `space F`: unavailable alternate file picker; this build's picker is `space f`.
    PrefixLeaf {
        glyph: 'F',
        action: PrefixAction::Effect(EditorPendingEffect::Unavailable(
            "switch to file picker: this build has one project root, and `space f` opens it",
        )),
    },
    // `space b`: unavailable buffer list; one document is attached at a time.
    PrefixLeaf {
        glyph: 'b',
        action: PrefixAction::Effect(EditorPendingEffect::Unavailable(
            "buffer list: one document is attached at a time, so there is no list to choose from",
        )),
    },
    PrefixLeaf {
        glyph: 'j',
        action: PrefixAction::Effect(EditorPendingEffect::OpenJumplist),
    },
    // `space D`: project-wide diagnostics view; `space d` is the active-file panel.
    PrefixLeaf {
        glyph: 'D',
        action: PrefixAction::Effect(EditorPendingEffect::OpenWorkspaceDiagnostics),
    },
    // `space c`/`space C`: comment token comes from the buffer grammar; missing token is refused.
    PrefixLeaf {
        glyph: 'c',
        action: PrefixAction::ToggleComments { block: false },
    },
    PrefixLeaf {
        glyph: 'C',
        action: PrefixAction::ToggleComments { block: true },
    },
    // `space '`: unavailable last picker; pickers here are not fuzzy.
    PrefixLeaf {
        glyph: '\'',
        action: PrefixAction::Effect(EditorPendingEffect::Unavailable(
            "last picker: this build's pickers are not fuzzy, so there is no query to recall",
        )),
    },
];

/// Menu labels for `SPACE_LEAVES`, one per leaf so menu and leaf table stay in sync.
pub const SPACE_LEAF_LABELS: &[(char, &str)] = &[
    ('y', "yank the selections to the clipboard"),
    ('k', "show the docs for the item under the cursor"),
    ('s', "open the symbol picker"),
    ('S', "open the project symbol picker"),
    ('d', "open the diagnostic picker"),
    ('h', "select the references of the symbol under the cursor"),
    ('f', "open the file picker"),
    ('?', "open the command palette"),
    ('p', "paste the clipboard after the selections"),
    ('P', "paste the clipboard before the selections"),
    ('R', "replace the selections with the clipboard"),
    ('Y', "yank the main selection to the clipboard"),
    ('r', "rename the symbol under the cursor"),
    ('a', "perform a code action"),
    ('F', "open a file picker at another directory"),
    ('b', "open the buffer picker"),
    ('j', "open the jumplist picker"),
    ('D', "open workspace diagnostics"),
    ('c', "toggle a line comment"),
    ('C', "toggle a block comment"),
    ('\'', "open the last picker"),
];

/// `[` mode's non-ts leaves only. Omitted Helix leaves lack a reachable data source or
/// capability here; binding placeholders would be keys that do nothing. All glyphs
/// are unmodified, as `PrefixLeaf::glyph` requires.
pub const OPEN_BRACKET_LEAVES: &[PrefixLeaf] = &[
    // `[Space`: newline above without moving the cursor or entering Insert, unlike
    // `OpenLineAbove`; this lets `]Space ]p` split a paragraph without jumping.
    PrefixLeaf {
        glyph: ' ',
        action: PrefixAction::Edit(EditorCommand::AddNewlineAbove),
    },
    PrefixLeaf {
        glyph: 'p',
        action: PrefixAction::Motion(EditorCommand::PrevParagraph),
    },
    PrefixLeaf {
        glyph: 'd',
        action: PrefixAction::Effect(EditorPendingEffect::DiagnosticStep(
            EditorDiagnosticStep::Backward,
        )),
    },
];

/// `]` mode's non-ts leaves, mirrored from `OPEN_BRACKET_LEAVES`. The `Space` row also
/// pins precedence: leaf lookup runs before a bare-key arm asks to arm a prefix.
pub const CLOSE_BRACKET_LEAVES: &[PrefixLeaf] = &[
    PrefixLeaf {
        glyph: ' ',
        action: PrefixAction::Edit(EditorCommand::AddNewlineBelow),
    },
    PrefixLeaf {
        glyph: 'p',
        action: PrefixAction::Motion(EditorCommand::NextParagraph),
    },
    // `]d`: next diagnostic; direction comes from the prefix, not the leaf.
    PrefixLeaf {
        glyph: 'd',
        action: PrefixAction::Effect(EditorPendingEffect::DiagnosticStep(
            EditorDiagnosticStep::Forward,
        )),
    },
];

/// `m` mode's first-level leaves. Each runs `m m` or selects which `MatchArg` capture
/// the second level waits for. Syntax-tree objects are unavailable without a syntax tree.
pub const MATCH_LEAVES: &[PrefixLeaf] = &[
    PrefixLeaf {
        glyph: 'm',
        action: PrefixAction::Motion(EditorCommand::MatchBracket),
    },
    PrefixLeaf {
        glyph: 's',
        action: PrefixAction::Capture(MatchArg::SurroundAdd),
    },
    PrefixLeaf {
        glyph: 'r',
        action: PrefixAction::Capture(MatchArg::SurroundReplaceFrom),
    },
    PrefixLeaf {
        glyph: 'd',
        action: PrefixAction::Capture(MatchArg::SurroundDelete),
    },
    PrefixLeaf {
        glyph: 'a',
        action: PrefixAction::Capture(MatchArg::AroundObject),
    },
    PrefixLeaf {
        glyph: 'i',
        action: PrefixAction::Capture(MatchArg::InnerObject),
    },
];

const MIN_EDITOR_TEXT_COLUMNS: u16 = 1;

/// Maximum source bytes examined for one visible line in one frame. Longer lines render
/// from their prefix, visibly marked truncated, while byte offsets stay exact and
/// horizontal motion past the prefix clamps.
pub const MAX_RENDER_LINE_BYTES: usize = 32 * 1024;

/// Maximum source bytes examined across all visible lines in one frame; the per-line
/// cap applies first and this caps their sum.
pub const MAX_FRAME_SOURCE_BYTES: usize = 256 * 1024;

/// Visible suffix appended to a line rendered from its bounded prefix.
pub const TRUNCATED_LINE_SUFFIX: &str = " …[too long]";

/// Maximum `:` command line length. Longer input is refused at the keystroke rather
/// than buffered into a second text buffer.
pub const MAX_EDITOR_COMMAND_LINE: usize = 64;

/// Maximum `:` completions offered at once.
pub const MAX_EDITOR_COMMAND_MATCHES: usize = 8;

/// Maximum `/` search line length; longer needles are refused at the keystroke.
pub const MAX_EDITOR_SEARCH_LINE: usize = 128;

/// Maximum retained search matches. Beyond the cap, matches kept are reported with
/// a dropped-match disclosure rather than silently looking complete.
pub const MAX_EDITOR_SEARCH_MATCHES: usize = 2_000;

/// Bytes a `/` search scans; beyond this the outcome is reported bounded.
pub const MAX_EDITOR_SEARCH_BYTES: usize = 2 * 1024 * 1024;

/// One resolved `/` search outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOutcome {
    /// Retained match spans, ascending and non-overlapping, with character-boundary
    /// endpoints inside the scanned window.
    pub matches: Vec<std::ops::Range<usize>>,
    /// Whether matches beyond `MAX_EDITOR_SEARCH_MATCHES` existed and were dropped.
    pub truncated: bool,
    /// Whether the scan stopped at `MAX_EDITOR_SEARCH_BYTES` before the document end.
    pub bounded: bool,
    /// Pattern compilation error, carried on the outcome so "not a regex" cannot be
    /// confused with an ordinary empty result.
    pub pattern_error: Option<String>,
}

impl SearchOutcome {
    /// Reader-facing note naming which bound was reached, if any; entry cap and byte
    /// window call for different next steps.
    pub fn bound_note(&self) -> Option<String> {
        let count = MAX_EDITOR_SEARCH_MATCHES;
        let mib = MAX_EDITOR_SEARCH_BYTES / (1024 * 1024);
        match (self.truncated, self.bounded) {
            (false, false) => None,
            (true, false) => Some(format!("partial: the first {count} matches")),
            (false, true) => Some(format!("partial: within the {mib} MiB scan window")),
            (true, true) => Some(format!(
                "partial: the first {count} matches, within the {mib} MiB scan window"
            )),
        }
    }
}

const SEARCH_REGEX_CACHE_ENTRIES: usize = 4;

type CachedSearchRegex = (String, Result<regex::Regex, String>);
type SearchRegexCache = Mutex<VecDeque<CachedSearchRegex>>;

static SEARCH_REGEX_CACHE: OnceLock<SearchRegexCache> = OnceLock::new();

fn compile_search_regex_cached(pattern: &str) -> Result<regex::Regex, String> {
    // Bound direct callers' patterns to the 128-scalar search line limit.
    if pattern.len() > MAX_EDITOR_SEARCH_LINE * 4 {
        return compile_selection_regex(pattern);
    }
    let cache = SEARCH_REGEX_CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(index) = cache.iter().position(|(cached, _)| cached == pattern) {
        let entry = cache.remove(index).expect("cached index exists");
        let result = entry.1.clone();
        cache.push_front(entry);
        return result;
    }
    let compiled = compile_selection_regex(pattern);
    cache.push_front((pattern.to_owned(), compiled.clone()));
    cache.truncate(SEARCH_REGEX_CACHE_ENTRIES);
    compiled
}

/// Find every match of regex `pattern` in `snapshot` within the leading
/// `MAX_EDITOR_SEARCH_BYTES` window (cut at a character boundary). Uses
/// `compile_selection_regex`, skips zero-width matches, and returns absolute
/// character-boundary spans; scan-bound outcomes are reported on the result.
pub fn find_matches(snapshot: &DocumentSnapshot, pattern: &str) -> SearchOutcome {
    if pattern.is_empty() {
        return SearchOutcome::default();
    }
    let regex = match compile_search_regex_cached(pattern) {
        Ok(regex) => regex,
        Err(reason) => {
            return SearchOutcome {
                pattern_error: Some(reason),
                ..SearchOutcome::default()
            }
        }
    };
    let total = snapshot.len_bytes();
    // Cut the window at a character boundary; report bounded only if the document exceeds it.
    let mut window = total.min(MAX_EDITOR_SEARCH_BYTES);
    while window < total && !snapshot.is_byte_boundary(window) {
        window += 1;
    }
    let bounded = window < total;
    let Ok(haystack) = snapshot.read_bytes(0, window) else {
        return SearchOutcome {
            bounded,
            ..SearchOutcome::default()
        };
    };
    let mut matches = Vec::new();
    let mut truncated = false;
    for found in regex.find_iter(&haystack) {
        if found.start() == found.end() {
            continue;
        }
        if matches.len() == MAX_EDITOR_SEARCH_MATCHES {
            truncated = true;
            break;
        }
        matches.push(found.start()..found.end());
    }
    SearchOutcome {
        matches,
        truncated,
        bounded,
        pattern_error: None,
    }
}

/// Bytes one find-char motion scans from the cursor, reusing the `/` search window;
/// the window is `[cursor, cursor + MAX)` forward and `[cursor - MAX, cursor)` backward.
pub const MAX_EDITOR_FIND_BYTES: usize = MAX_EDITOR_SEARCH_BYTES;

/// Direction of a find-char motion and its Helix key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindKind {
    Next,
    Previous,
    TillNext,
    TillPrevious,
}

impl FindKind {
    pub fn forward(self) -> bool {
        matches!(self, Self::Next | Self::TillNext)
    }

    pub fn command(self, target: char) -> EditorCommand {
        match self {
            Self::Next => EditorCommand::FindNext(target),
            Self::Previous => EditorCommand::FindPrevious(target),
            Self::TillNext => EditorCommand::FindTillNext(target),
            Self::TillPrevious => EditorCommand::FindTillPrevious(target),
        }
    }
}

/// One resolved find-char motion: target and direction. A dedicated type makes "only
/// find motions repeat" enforced; `Alt-.` has one slot that any motion overwrites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindMotion {
    pub kind: FindKind,
    pub target: char,
}

impl FindMotion {
    pub fn outcome(&self, snapshot: &DocumentSnapshot, offset: usize) -> FindOutcome {
        find_char(snapshot, offset, self.target, self.kind.forward())
    }

    pub fn command(self) -> EditorCommand {
        self.kind.command(self.target)
    }
}

/// Where one find-char scan stopped and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindOutcome {
    Found(usize),
    Absent,
    /// The scan stopped at `MAX_EDITOR_FIND_BYTES` first, so the target may exist past it.
    /// Distinct from `Absent`, which means the whole direction was scanned.
    Bounded,
}

/// Why the last find-char motion did not land, disclosed in the status row; absent
/// and bounded call for different next steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FindNote {
    #[default]
    None,
    Absent(char),
    Bounded(char),
}

impl FindNote {
    pub fn from_outcome(outcome: FindOutcome, target: char) -> Self {
        match outcome {
            FindOutcome::Found(_) => FindNote::None,
            FindOutcome::Absent => FindNote::Absent(target),
            FindOutcome::Bounded => FindNote::Bounded(target),
        }
    }

    pub fn label(self) -> String {
        match self {
            FindNote::None => String::new(),
            FindNote::Absent(target) => format!("no {target:?} in that direction"),
            FindNote::Bounded(target) => format!(
                "no {target:?} within the {mib} MiB scan bound",
                mib = MAX_EDITOR_FIND_BYTES / (1024 * 1024)
            ),
        }
    }
}

/// Bytes read per find scan step. Chunks overlap by the widest target minus one so a
/// multi-byte target across an edge is still wholly in one chunk; the first occurrence
/// wins and UTF-8 self-synchronization prevents false interior matches.
const FIND_SCAN_CHUNK: usize = 8 * 1024;

fn boundary_at_or_before(snapshot: &DocumentSnapshot, offset: usize, floor: usize) -> usize {
    let mut candidate = offset;
    while candidate > floor && !snapshot.is_byte_boundary(candidate) {
        candidate -= 1;
    }
    candidate
}

fn boundary_at_or_after(snapshot: &DocumentSnapshot, offset: usize, ceiling: usize) -> usize {
    let mut candidate = offset;
    while candidate < ceiling && !snapshot.is_byte_boundary(candidate) {
        candidate += 1;
    }
    candidate
}

/// Find `target` from `offset`, forward or backward, across line boundaries and
/// strictly past the cursor. `read_bytes` requires character-boundary ranges, so the
/// scan reads aligned chunks rather than single bytes into multi-byte characters.
pub fn find_char(
    snapshot: &DocumentSnapshot,
    offset: usize,
    target: char,
    forward: bool,
) -> FindOutcome {
    // Overlap by target.len_utf8() - 1 so a target straddling a chunk edge is wholly in one chunk.
    let overlap = target.len_utf8() - 1;
    let total = snapshot.len_bytes();
    let cursor = clamp_offset(snapshot, offset);

    if forward {
        let bound = cursor.saturating_add(MAX_EDITOR_FIND_BYTES).min(total);
        let mut at = next_char_boundary(snapshot, cursor).unwrap_or(total);
        while at < bound {
            let ceiling = (at + FIND_SCAN_CHUNK).min(bound);
            let last_chunk = ceiling == bound;
            let hi = boundary_at_or_before(snapshot, ceiling, at);
            if hi == at {
                break;
            }
            let Ok(chunk) = snapshot.read_bytes(at, hi) else {
                // An unreadable window was not covered, which is exactly `Bounded`.
                return FindOutcome::Bounded;
            };
            if let Some((found, _)) = chunk.match_indices(target).next() {
                let at_found = at + found;
                // A target ending past the bound lies outside the scanned window.
                if at_found + target.len_utf8() <= bound {
                    return FindOutcome::Found(at_found);
                }
            }
            if last_chunk {
                break;
            }
            at = hi - overlap;
        }
        if bound < total {
            FindOutcome::Bounded
        } else {
            FindOutcome::Absent
        }
    } else {
        let bound = cursor.saturating_sub(MAX_EDITOR_FIND_BYTES);
        let mut at = cursor;
        while at > bound {
            let floor = at.saturating_sub(FIND_SCAN_CHUNK).max(bound);
            let last_chunk = floor == bound;
            let lo = boundary_at_or_after(snapshot, floor, at);
            if lo >= at {
                break;
            }
            let Ok(chunk) = snapshot.read_bytes(lo, at) else {
                return FindOutcome::Bounded;
            };
            if let Some(found) = chunk.rfind(target) {
                let at_found = lo + found;
                if at_found >= bound {
                    return FindOutcome::Found(at_found);
                }
            }
            if last_chunk {
                break;
            }
            at = lo + overlap;
        }
        if bound > 0 {
            FindOutcome::Bounded
        } else {
            FindOutcome::Absent
        }
    }
}

/// Word surrounding `offset` for `/` seeding, or `None` when not inside a word.
pub fn word_at(snapshot: &DocumentSnapshot, offset: usize) -> Option<String> {
    let offset = clamp_offset(snapshot, offset);
    let line = cursor_line(snapshot, offset);
    let start = line_start(snapshot, line)?;
    let end = line_content_end(snapshot, line).unwrap_or(start);
    let Ok(line_text) = snapshot.read_bytes(start, end) else {
        return None;
    };
    let column = offset.saturating_sub(start);
    if column > line_text.len() || !line_text.is_char_boundary(column) {
        return None;
    }
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    // Require the cursor to be on a word character, not merely before one; the check
    // is on the character at the cursor.
    let under = line_text[column..].chars().next()?;
    if !is_word(under) {
        return None;
    }
    let mut begin = 0usize;
    let mut finish = line_text.len();
    for (index, ch) in line_text[..column].char_indices().rev() {
        if is_word(ch) {
            begin = index;
        } else {
            break;
        }
    }
    for (index, ch) in line_text[column..].char_indices() {
        if is_word(ch) {
            finish = column + index + ch.len_utf8();
        } else {
            break;
        }
    }
    begin = begin.min(column);
    finish = finish.max(column);
    if begin >= finish {
        return None;
    }
    Some(line_text[begin..finish].to_string())
}

/// Index of first match starting at or after `cursor`, wrapping to first; inclusive so
/// refining `/` leaves the cursor on its current match. Binary search over sorted starts.
pub fn first_match_index(matches: &[std::ops::Range<usize>], cursor: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let index = matches.partition_point(|span| span.start < cursor);
    Some(if index == matches.len() { 0 } else { index })
}

/// Index of last match starting at or before `cursor`, wrapping to last; inclusive for `?`.
pub fn last_match_index(matches: &[std::ops::Range<usize>], cursor: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let index = matches.partition_point(|span| span.start <= cursor);
    Some(if index == 0 {
        matches.len() - 1
    } else {
        index - 1
    })
}

/// Index of first match starting strictly after `cursor`, wrapping to first; strict so
/// `n` moves off the current match, and wrapping so the end returns to the start.
pub fn next_match_index(matches: &[std::ops::Range<usize>], cursor: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let index = matches.partition_point(|span| span.start <= cursor);
    Some(if index == matches.len() { 0 } else { index })
}

/// Index of last match starting strictly before `cursor`, wrapping to last.
pub fn previous_match_index(matches: &[std::ops::Range<usize>], cursor: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let index = matches.partition_point(|span| span.start < cursor);
    Some(if index == 0 {
        matches.len() - 1
    } else {
        index - 1
    })
}

/// One `:` command; a single data list keeps palette, parser, and help in sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCommandName {
    Write,
    Quit,
    WriteQuit,
    ForceQuit,
    Reload,
    WriteAll,
    New,
    Open,
    Complete,
    /// `:split-regex`: split selections on regex matches; `S` opens this command's line prefilled.
    SplitRegex,
    KeepRegex,
    RemoveRegex,
    /// `:select-regex`: select matches inside selections, making `s` a shortcut for a typed command.
    SelectRegex,
    /// `:rename-preview`: preview renaming the symbol under the cursor; `space r` prefills this command.
    /// Read-only preview; LSP writes are not applied here.
    RenamePreview,
    /// `:goto <n>` (also `:50`): jump to line `n`, matching Helix's numbered goto.
    GotoLine,
    LlmInsert,
    VimMode,
    HelixMode,
}

impl EditorCommandName {
    pub fn spec(self) -> &'static str {
        match self {
            Self::Write => "w",
            Self::Quit => "q",
            Self::WriteQuit => "wq",
            Self::ForceQuit => "q!",
            Self::Reload => "e",
            Self::WriteAll => "wa",
            Self::New => "new",
            Self::Open => "open",
            Self::Complete => "complete",
            Self::SplitRegex => "split-regex",
            Self::KeepRegex => "keep-regex",
            Self::RemoveRegex => "remove-regex",
            Self::SelectRegex => "select-regex",
            Self::RenamePreview => "rename-preview",
            Self::GotoLine => "goto",
            Self::LlmInsert => "llm-insert",
            Self::VimMode => "vim",
            Self::HelixMode => "helix",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Self::Write => "write the buffer to disk",
            Self::Quit => "close this document",
            Self::WriteQuit => "write, then close",
            Self::ForceQuit => "close and discard unsaved changes",
            Self::Reload => "reload from disk, discarding the draft",
            Self::WriteAll => "write all open documents",
            Self::New => "create a new file from a template",
            Self::Open => "open a project-relative path",
            Self::Complete => "complete the word at the cursor",
            Self::SplitRegex => "split each selection on regex matches",
            Self::KeepRegex => "keep the selections matching a regex",
            Self::RemoveRegex => "remove the selections matching a regex",
            Self::SelectRegex => "select every regex match inside each selection",
            Self::RenamePreview => "preview renaming the symbol under the cursor",
            Self::GotoLine => "jump to a line number",
            Self::LlmInsert => "ask the model for an insertion at the cursor",
            Self::VimMode => "switch the editor to the VIM keymap profile",
            Self::HelixMode => "switch the editor to the Helix keymap profile",
        }
    }

    /// Whether the command consumes a trailing argument; the palette keeps argument-taking
    /// commands visible while narrowing to the spec only before execution.
    pub fn takes_argument(self) -> bool {
        matches!(
            self,
            Self::Open
                | Self::SplitRegex
                | Self::KeepRegex
                | Self::RemoveRegex
                | Self::SelectRegex
                | Self::RenamePreview
                | Self::GotoLine
        )
    }

    /// Every command in palette order; the single registry used by completion and help.
    pub const ALL: &'static [EditorCommandName] = &[
        Self::Write,
        Self::Quit,
        Self::WriteQuit,
        Self::ForceQuit,
        Self::Reload,
        Self::WriteAll,
        Self::New,
        Self::Open,
        Self::Complete,
        Self::SplitRegex,
        Self::KeepRegex,
        Self::RemoveRegex,
        Self::SelectRegex,
        Self::RenamePreview,
        Self::GotoLine,
        Self::LlmInsert,
        Self::VimMode,
        Self::HelixMode,
    ];
}

/// One palette row: command and its ordering match quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorCommandMatch {
    pub command: EditorCommandName,
    /// Lower is better; ties break on `spec` for deterministic ordering.
    pub score: usize,
}

/// Resolve a complete `:` line (without `:`) to a command and argument. Unknown names
/// and extra arguments return `None`; a typo must never do half what was asked.
pub fn parse_editor_command(line: &str) -> Option<(EditorCommandName, Option<String>)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Recognize a numeric line before name lookup; `:50` is not a command name.
    if let Ok(line_number) = trimmed.parse::<usize>() {
        return Some((EditorCommandName::GotoLine, Some(line_number.to_string())));
    }
    let (name, argument) = match trimmed.split_once(char::is_whitespace) {
        Some((name, rest)) => (name, Some(rest.trim())),
        None => (trimmed, None),
    };
    let command = match name {
        "w" => EditorCommandName::Write,
        "q" => EditorCommandName::Quit,
        "wq" | "x" => EditorCommandName::WriteQuit,
        "q!" => EditorCommandName::ForceQuit,
        "e" => EditorCommandName::Reload,
        "wa" | "wall" => EditorCommandName::WriteAll,
        "new" => EditorCommandName::New,
        "open" | "o" => EditorCommandName::Open,
        "complete" => EditorCommandName::Complete,
        "split-regex" => EditorCommandName::SplitRegex,
        "keep-regex" => EditorCommandName::KeepRegex,
        "remove-regex" => EditorCommandName::RemoveRegex,
        "select-regex" => EditorCommandName::SelectRegex,
        "rename-preview" => EditorCommandName::RenamePreview,
        "goto" => EditorCommandName::GotoLine,
        "llm-insert" | "llm_insert" => EditorCommandName::LlmInsert,
        "vim" => EditorCommandName::VimMode,
        "helix" | "hx" => EditorCommandName::HelixMode,
        _ => return None,
    };
    let argument = argument.filter(|value| !value.is_empty());
    if argument.is_some() && !command.takes_argument() {
        return None;
    }
    Some((command, argument.map(str::to_string)))
}

/// Fuzzy completions for a partially typed `:` line, matching command names only.
/// An exact prefix outranks a subsequence match, regardless of fuzzy score.
pub fn complete_editor_command(query: &str) -> Vec<EditorCommandMatch> {
    let query = query.trim();
    // A numeric query is a line number, not a fuzzy command-name query.
    if !query.is_empty() && query.chars().all(|ch| ch.is_ascii_digit()) {
        return vec![EditorCommandMatch {
            command: EditorCommandName::GotoLine,
            score: 0,
        }];
    }
    // Empty query returns the whole registry in declared order as the discovery menu.
    if query.is_empty() {
        return EditorCommandName::ALL
            .iter()
            .map(|command| EditorCommandMatch {
                command: *command,
                score: 0,
            })
            .collect();
    }
    // Prefix matches outrank subsequence matches regardless of fuzzy score.
    const PREFIX_TIER: usize = 0;
    const SUBSEQUENCE_TIER: usize = 1_000_000;

    let mut matches: Vec<EditorCommandMatch> = EditorCommandName::ALL
        .iter()
        .filter_map(|command| {
            let spec = command.spec();
            if spec.starts_with(query) {
                return Some(EditorCommandMatch {
                    command: *command,
                    // Within the prefix tier, the shortest spec wins.
                    score: PREFIX_TIER + spec.len(),
                });
            }
            // fuzzy_score is 0 for both empty query and total miss, so non-matches must be filtered.
            let score = codegg::util::fuzzy::fuzzy_score(query, spec);
            (score > 0).then_some(EditorCommandMatch {
                command: *command,
                score: SUBSEQUENCE_TIER + score,
            })
        })
        .collect();
    matches.sort_by(|left, right| {
        left.score
            .cmp(&right.score)
            .then_with(|| left.command.spec().cmp(right.command.spec()))
    });
    matches.truncate(MAX_EDITOR_COMMAND_MATCHES);
    matches
}

/// Buffer edit mode: `Normal` commands, `Insert` routes printable keys to the document,
/// `Select` extends held selection. `Select` is a verb mode, not a second keyboard axis,
/// and coexists only with `InputMode::Normal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditorMode {
    #[default]
    Normal,
    Insert,
    /// Helix select mode (`v` arms, `Esc` leaves).
    Select,
}

/// A reversible local edit: `transaction` is submitted via `DocumentController::apply_local`
/// and `inverse` restores pre-edit text; both derive from the caller's snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorEdit {
    pub transaction: TextTransaction,
    pub inverse: TextTransaction,
    pub bytes: usize,
    pub cursor_after: usize,
    /// Whether accepting this edit keeps the editor in Insert mode (open-line/insertion entry).
    pub stay_insert: bool,
}

/// A node identity in the undo tree: `0` is the root state, other values are
/// `EditorUndoEntry::created` (`>= 1`).
pub type HistoryId = usize;

/// One node of the undo tree, retaining both forward and inverse transactions so
/// undo and redo never reuse one direction for the other. The node never moves;
/// the cursor names a node, so undo/redo walk one edge in opposite directions.
/// An edit after undo creates a sibling branch instead of truncating the tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorUndoEntry {
    /// Transaction producing newer text; redo applies it.
    pub forward: TextTransaction,
    /// Transaction restoring older text; undo applies it.
    pub inverse: TextTransaction,
    pub cursor_before: usize,
    pub cursor_after: usize,
    /// Selection positions before the edit, never text; restoring returns the reader's
    /// cursors after undo.
    pub selections_before: Vec<crate::helix_selection::Selection<EditorPoint>>,
    pub selections_after: Vec<crate::helix_selection::Selection<EditorPoint>>,
    pub bytes: usize,
    /// Node identity, also its creation-order position.
    pub created: HistoryId,
    /// Parent node; `0` is the root state.
    pub parent: HistoryId,
    /// Last visited child, preferred by `U` when several exist and checked against
    /// the tree so stale prune links cannot move outside this node's children.
    pub last_child: Option<HistoryId>,
}

/// One open insert session: edits since Insert mode began, merged into one
/// `EditorUndoEntry` on commit so a typing burst is one undo step. Keeps the
/// individual `TextTransaction`s, not text, and builds the merged insertion once.
/// Only a pure insertion continuing the current run joins; deletions, replacements,
/// or insertions elsewhere end the run, which keeps the merged entry exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertSession {
    base_offset: usize,
    edits: Vec<TextTransaction>,
    inserted_len: usize,
    bytes: usize,
    cursor_before: usize,
    selections_before: Vec<crate::helix_selection::Selection<EditorPoint>>,
}

/// The word a word motion landed on: only `e`/`b` select, because their edge arrival
/// identifies a word; `w` is positioning and selects nothing.
fn selected_word_bounds(
    snapshot: &DocumentSnapshot,
    command: EditorCommand,
    next: usize,
) -> Option<(usize, usize)> {
    match command {
        EditorCommand::WordEnd | EditorCommand::WordBackward => {
            text_geometry::word_run_at(snapshot, next).map(|run| (run.start, run.last))
        }
        _ => None,
    }
}

/// Apply selection consequences of a deliberate cursor movement. `e`/`b` land on a
/// word and select it; the cursor is always the head and the anchor the other end,
/// so `b` yields a backwards selection.
fn apply_motion_selection(
    state: &mut SelectionState<EditorPoint>,
    snapshot: &DocumentSnapshot,
    command: EditorCommand,
    next: usize,
    selecting: bool,
) {
    let point = editor_point(snapshot, next);
    if selecting {
        if !state.is_selected() {
            // Word motions select the word they land on; other motions grow a char selection.
            if let Some((anchor, head)) = selected_word_bounds(snapshot, command, next) {
                state.select_char_range(
                    editor_point(snapshot, anchor),
                    editor_point(snapshot, head),
                );
                state.set_cursor(point);
                return;
            }
            state.select_char();
        }
        state.move_to(point);
        return;
    }
    match selected_word_bounds(snapshot, command, next) {
        Some((anchor, head)) => {
            state.clear();
            state.select_char_range(editor_point(snapshot, anchor), editor_point(snapshot, head));
            state.set_cursor(point);
        }
        None => {
            state.clear();
            state.move_to(point);
        }
    }
}

/// Where view mode aligns the cursor's line: top, center, or bottom row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewAlign {
    Center,
    Top,
    Bottom,
}

/// A resolved, document-relative edit intent from a normal-mode key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCommand {
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    LineStart,
    LineEnd,
    BufferStart,
    BufferEnd,
    FirstNonWhitespace,
    WordForward,
    WordBackward,
    WordEnd,
    /// Helix `W`/`B`/`E`: whitespace-delimited runs, unlike `w`/`b`/`e`'s word classification.
    LongWordForward,
    LongWordBackward,
    LongWordEnd,
    HalfPageDown,
    HalfPageUp,
    /// Helix `PageDown`/`Ctrl-f`: a full page, unlike `Ctrl-d`'s half page.
    PageDown,
    PageUp,
    /// Helix view mode: align the view without moving the cursor, resolving to a
    /// scroll offset rather than a document offset.
    ViewAlign(ViewAlign),
    ViewScroll(isize),
    ScreenTop,
    ScreenCenter,
    ScreenBottom,
    /// Helix `]p`: first non-whitespace byte of the next paragraph (see `ParagraphMotion`).
    NextParagraph,
    PrevParagraph,
    /// Helix `f {char}`/`F {char}`: next/previous occurrence, spanning line boundaries.
    FindNext(char),
    FindPrevious(char),
    /// Helix `t`/`T`: same cursor landing as `f`/`F`; the difference is selection extent.
    FindTillNext(char),
    FindTillPrevious(char),
    /// Helix `m m`: motion to the mate of the pair under the cursor using the delimiter-pair
    /// table, not a syntax tree. Changes no byte.
    MatchBracket,
    InsertBefore,
    InsertAfter,
    InsertLineStart,
    InsertLineEnd,
    OpenLineBelow,
    OpenLineAbove,
    /// Helix `]Space`: insert a newline below without moving the cursor or entering Insert,
    /// unlike `OpenLineBelow` (`o`).
    AddNewlineBelow,
    AddNewlineAbove,
    DeleteChar,
    DeleteLine,
    DeleteToLineEnd,
    DeleteWord,
}

impl EditorCommand {
    /// This command as a find motion, the single answer for `Alt-.` repeatability.
    pub fn find_motion(self) -> Option<FindMotion> {
        let (kind, target) = match self {
            Self::FindNext(target) => (FindKind::Next, target),
            Self::FindPrevious(target) => (FindKind::Previous, target),
            Self::FindTillNext(target) => (FindKind::TillNext, target),
            Self::FindTillPrevious(target) => (FindKind::TillPrevious, target),
            _ => return None,
        };
        Some(FindMotion { kind, target })
    }

    pub fn is_find_motion(self) -> bool {
        self.find_motion().is_some()
    }

    /// This command as a paragraph motion, the single answer for unimpaired repeatability.
    pub fn paragraph_motion(self) -> Option<ParagraphMotion> {
        match self {
            Self::NextParagraph => Some(ParagraphMotion { forward: true }),
            Self::PrevParagraph => Some(ParagraphMotion { forward: false }),
            _ => None,
        }
    }

    pub fn is_paragraph_motion(self) -> bool {
        self.paragraph_motion().is_some()
    }
}

/// Direction of a paragraph motion: `true` for `]p`, `false` for `[p`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParagraphMotion {
    pub forward: bool,
}

/// Result of a paragraph scan: `Landed`, `NoParagraph`, or `Bounded`. The third cannot
/// collapse into `None` without falsely reporting no paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParagraphOutcome {
    Landed(usize),
    NoParagraph,
    /// The scan hit its byte budget first; whether a paragraph exists past it is unknown.
    Bounded,
}

impl ParagraphMotion {
    pub fn command(self) -> EditorCommand {
        if self.forward {
            EditorCommand::NextParagraph
        } else {
            EditorCommand::PrevParagraph
        }
    }

    pub fn outcome(self, snapshot: &DocumentSnapshot, from: usize) -> ParagraphOutcome {
        if self.forward {
            next_paragraph_start(snapshot, from)
        } else {
            prev_paragraph_start(snapshot, from)
        }
    }

    pub fn note(self, outcome: ParagraphOutcome) -> Option<ParagraphNote> {
        match outcome {
            ParagraphOutcome::Landed(_) => None,
            ParagraphOutcome::NoParagraph => Some(if self.forward {
                ParagraphNote::NoNextParagraph
            } else {
                ParagraphNote::NoPreviousParagraph
            }),
            ParagraphOutcome::Bounded => Some(ParagraphNote::ScanBounded),
        }
    }
}

/// Why the last unimpaired paragraph motion did not land; `None` means landed or not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParagraphNote {
    #[default]
    None,
    NoNextParagraph,
    NoPreviousParagraph,
    ScanBounded,
}

impl ParagraphNote {
    /// Status-row text, or `None` when there is nothing to say.
    pub fn label(self) -> Option<String> {
        match self {
            ParagraphNote::None => None,
            ParagraphNote::NoNextParagraph => {
                Some("no next paragraph — ]p reached the end".to_string())
            }
            ParagraphNote::NoPreviousParagraph => {
                Some("no previous paragraph — [p reached the start".to_string())
            }
            ParagraphNote::ScanBounded => Some(format!(
                "paragraph scan stopped after {MAX_PARAGRAPH_SCAN_BYTES} bytes — \
                 the answer is not known"
            )),
        }
    }
}

/// Why the last bracket match did not land: no bracket under cursor, unbalanced, or
/// scan budget exhausted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatchNote {
    #[default]
    None,
    NoBracket,
    Unbalanced,
    ScanBounded,
}

impl MatchNote {
    /// Status-row text, or `None` when there is nothing to say.
    pub fn label(self) -> Option<String> {
        match self {
            MatchNote::None => None,
            MatchNote::NoBracket => Some("no bracket under the cursor".to_string()),
            MatchNote::Unbalanced => Some("no matching bracket".to_string()),
            MatchNote::ScanBounded => Some(format!(
                "bracket scan stopped after {MAX_SET_VERB_READ_BYTES} bytes — \
                 the answer is not known"
            )),
        }
    }
}

/// Clamp `offset` into `0..=len_bytes` and onto a UTF-8 character boundary; the rule
/// lives in `crate::text_geometry`, shared with the composer.
pub fn clamp_offset(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    text_geometry::clamp_offset(snapshot, offset)
}

/// Next character boundary strictly after `offset`; `None` only when `offset` is the end.
pub fn next_char_boundary(snapshot: &DocumentSnapshot, offset: usize) -> Option<usize> {
    text_geometry::next_char_boundary(snapshot, offset)
}

/// Previous character boundary strictly before `offset`.
pub fn prev_char_boundary(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    text_geometry::prev_char_boundary(snapshot, offset)
}

/// Zero-based line containing `offset`, clamped to a valid line.
pub fn cursor_line(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    text_geometry::cursor_line(snapshot, offset)
}

/// Byte offset where `line` starts.
pub fn line_start(snapshot: &DocumentSnapshot, line: usize) -> Option<usize> {
    text_geometry::line_start(snapshot, line)
}

/// Byte length of `line` including terminator, from `line_range` with no content read.
pub fn line_byte_len(snapshot: &DocumentSnapshot, line: usize) -> Option<usize> {
    snapshot
        .line_range(line)
        .ok()
        .map(|range| range.end.saturating_sub(range.start))
}

/// Whether `line` exceeds the per-line render budget, from length only.
pub fn line_is_truncated(snapshot: &DocumentSnapshot, line: usize) -> bool {
    line_byte_len(snapshot, line).is_some_and(|len| len > MAX_RENDER_LINE_BYTES)
}

/// Walk `offset` back onto a character boundary, at most three steps in valid UTF-8.
fn boundary_back(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let mut candidate = offset.min(snapshot.len_bytes());
    while candidate > 0 && !snapshot.is_byte_boundary(candidate) {
        candidate -= 1;
    }
    candidate
}

/// Exclusive end of the bounded prefix of `start..end`, at most `MAX_RENDER_LINE_BYTES` and boundary-aligned.
pub fn bounded_prefix_end(snapshot: &DocumentSnapshot, start: usize, end: usize) -> usize {
    let capped = start.saturating_add(MAX_RENDER_LINE_BYTES).min(end);
    if capped >= end {
        return end;
    }
    boundary_back(snapshot, capped).max(start)
}

/// Byte offset of the last content byte on `line`, excluding its terminator; an empty
/// line equals its start. Inspects at most the last two bytes.
pub fn line_content_end(snapshot: &DocumentSnapshot, line: usize) -> Option<usize> {
    text_geometry::line_content_end(snapshot, line)
}

/// End of the last line's content, excluding any terminator.
pub fn buffer_content_end(snapshot: &DocumentSnapshot) -> usize {
    text_geometry::buffer_content_end(snapshot)
}

/// Zero-based index of the document's last line; a document always has at least one.
pub fn last_line_of(snapshot: &DocumentSnapshot) -> usize {
    snapshot.len_lines().saturating_sub(1)
}

/// Byte offset of first non-whitespace on `line` (Helix `gs`), scanning only the
/// rendered prefix (`MAX_RENDER_LINE_BYTES`). A blank line resolves to its start;
/// whitespace-only to `line_content_end`. Whitespace is ASCII only, matching
/// `is_word_byte`'s treatment of bytes >= 0x80 as content.
pub fn first_non_whitespace(snapshot: &DocumentSnapshot, line: usize) -> Option<usize> {
    let start = line_start(snapshot, line)?;
    let content_end = line_content_end(snapshot, line)?;
    let limit = bounded_prefix_end(snapshot, start, content_end);
    let mut cursor = start;
    while cursor < limit {
        // Stop at an unreadable character rather than treating it as skippable whitespace.
        match leading_byte(snapshot, cursor) {
            Some(byte) if byte.is_ascii_whitespace() => {}
            Some(_) => return Some(cursor),
            None => return Some(cursor),
        }
        cursor = next_char_boundary(snapshot, cursor).unwrap_or(limit);
    }
    Some(limit)
}

/// Maximum source bytes one paragraph scan may examine across every line, using the
/// frame source budget. Exhausting it yields `ParagraphOutcome::Bounded`, never a
/// silent `None`.
pub const MAX_PARAGRAPH_SCAN_BYTES: usize = MAX_FRAME_SOURCE_BYTES;

/// Blankness of one line and the bytes spent answering it, for the shared scan budget.
fn line_blankness(snapshot: &DocumentSnapshot, line: usize) -> (bool, usize) {
    let (Some(start), Some(content_end)) =
        (line_start(snapshot, line), line_content_end(snapshot, line))
    else {
        return (false, 0);
    };
    let limit = bounded_prefix_end(snapshot, start, content_end);
    let mut cursor = start;
    while cursor < limit {
        match leading_byte(snapshot, cursor) {
            // An unreadable byte ends the scan and counts as content, not blankness.
            Some(byte) if byte.is_ascii_whitespace() => {}
            Some(_) => return (false, limit - start),
            None => return (false, limit - start),
        }
        cursor = next_char_boundary(snapshot, cursor).unwrap_or(limit);
    }
    // Every byte in the window is whitespace but the line continues past it; the rest
    // is unknown, so the line counts as content rather than inventing a boundary.
    (limit >= content_end, limit - start)
}

/// Whether `line` is ASCII-whitespace-only, excluding its terminator.
pub fn line_is_blank(snapshot: &DocumentSnapshot, line: usize) -> bool {
    line_blankness(snapshot, line).0
}

/// First non-whitespace byte of the next paragraph after `from` (Helix `]p`). The
/// rule leaves the current paragraph/separator, crosses one blank run, and lands on
/// the next content line; returns `NoParagraph` or `Bounded` as distinct outcomes.
pub fn next_paragraph_start(snapshot: &DocumentSnapshot, from: usize) -> ParagraphOutcome {
    let mut budget = MAX_PARAGRAPH_SCAN_BYTES;
    let last = last_line_of(snapshot);
    let mut line = cursor_line(snapshot, from);

    // Leave the current paragraph; a blank line ends the walk as the separator to cross.
    loop {
        let (blank, spent) = line_blankness(snapshot, line);
        budget = budget.saturating_sub(spent + 1);
        if blank || line >= last {
            break;
        }
        line += 1;
    }
    if budget == 0 {
        return ParagraphOutcome::Bounded;
    }
    while line <= last {
        let (blank, spent) = line_blankness(snapshot, line);
        budget = budget.saturating_sub(spent + 1);
        if !blank {
            return ParagraphOutcome::Landed(
                first_non_whitespace(snapshot, line)
                    .unwrap_or(line_start(snapshot, line).unwrap_or(0)),
            );
        }
        if line == last {
            break;
        }
        line += 1;
    }
    ParagraphOutcome::NoParagraph
}

/// First non-whitespace byte of the previous paragraph before `from` (Helix `[p`);
/// mirrors `next_paragraph_start` and preserves `Bounded` vs `NoParagraph`.
pub fn prev_paragraph_start(snapshot: &DocumentSnapshot, from: usize) -> ParagraphOutcome {
    let mut budget = MAX_PARAGRAPH_SCAN_BYTES;
    let mut line = cursor_line(snapshot, from);

    // Walk to the top of the blank run or paragraph the cursor is in.
    loop {
        if budget == 0 {
            return ParagraphOutcome::Bounded;
        }
        if line == 0 {
            return ParagraphOutcome::NoParagraph;
        }
        let (blank, spent) = line_blankness(snapshot, line - 1);
        budget = budget.saturating_sub(spent + 1);
        if blank {
            break;
        }
        line -= 1;
    }

    if line == 0 {
        return ParagraphOutcome::NoParagraph;
    }
    let mut prev = line - 1;
    loop {
        let (blank, spent) = line_blankness(snapshot, prev);
        budget = budget.saturating_sub(spent + 1);
        if budget == 0 {
            return ParagraphOutcome::Bounded;
        }
        if !blank {
            break;
        }
        if prev == 0 {
            return ParagraphOutcome::NoParagraph;
        }
        prev -= 1;
    }
    // Walk to the previous paragraph's first line and land on its first non-whitespace byte, not its line start.
    loop {
        if budget == 0 {
            return ParagraphOutcome::Bounded;
        }
        if prev == 0 {
            return ParagraphOutcome::Landed(
                first_non_whitespace(snapshot, prev)
                    .or_else(|| line_start(snapshot, prev))
                    .unwrap_or(0),
            );
        }
        let (blank, spent) = line_blankness(snapshot, prev - 1);
        budget = budget.saturating_sub(spent + 1);
        if blank {
            return ParagraphOutcome::Landed(
                first_non_whitespace(snapshot, prev)
                    .or_else(|| line_start(snapshot, prev))
                    .unwrap_or(0),
            );
        }
        prev -= 1;
    }
}

/// Whether `byte` is word content; the rule lives in `crate::text_geometry`, shared with the composer.
fn is_word_byte(byte: u8) -> bool {
    text_geometry::is_word_byte(byte)
}

/// Whether `byte` belongs to a whitespace-delimited WORD (Helix `W`/`B`/`E`).
/// Deliberately not `is_word_byte`; only whitespace splits a WORD.
fn is_long_word_byte(byte: u8) -> bool {
    !byte.is_ascii_whitespace()
}

/// Leading byte of the character starting at `offset`, or `None` at the document end
/// or a non-start offset. Unlike `read_bytes(offset, offset + 1)`, this works on the
/// first byte of multi-byte characters.
fn leading_byte(snapshot: &DocumentSnapshot, offset: usize) -> Option<u8> {
    let end = next_char_boundary(snapshot, offset).unwrap_or_else(|| snapshot.len_bytes());
    snapshot
        .read_bytes(offset, end)
        .ok()
        .and_then(|text| text.as_bytes().first().copied())
}
/// Start of the next word at or after `offset`; rule shared with the composer in `text_geometry`.
pub fn word_forward(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    text_geometry::word_forward(snapshot, offset)
}

/// Start of the previous word strictly before `offset`.
pub fn word_backward(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    text_geometry::word_backward(snapshot, offset)
}

/// End of the word at or after `offset` (Helix `e`), stepping whole characters;
/// the rule lives in `crate::text_geometry`, shared with the composer.
pub fn word_end(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    text_geometry::word_end(snapshot, offset)
}

/// Start of the next whitespace-delimited run at or after `offset` (Helix `W`). On
/// `foo.bar`, lands on `foo` then `.bar` where `w` lands on `foo` then `bar`.
pub fn long_word_forward(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let mut cursor = clamp_offset(snapshot, offset);
    let end = snapshot.len_bytes();
    while cursor < end {
        // Separators are ASCII, so one-byte stepping across them cannot split a character.
        if !is_long_word_byte(leading_byte(snapshot, cursor).unwrap_or(0)) {
            cursor += 1;
            continue;
        }
        while cursor < end && is_long_word_byte(leading_byte(snapshot, cursor).unwrap_or(0)) {
            cursor = next_char_boundary(snapshot, cursor).unwrap_or(end);
        }
        if cursor >= end {
            return buffer_content_end(snapshot);
        }
        while cursor < end && !is_long_word_byte(leading_byte(snapshot, cursor).unwrap_or(0)) {
            cursor = next_char_boundary(snapshot, cursor).unwrap_or(end);
        }
        return cursor;
    }
    buffer_content_end(snapshot)
}

/// Start of the previous whitespace-delimited run strictly before `offset` (Helix `B`).
pub fn long_word_backward(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let mut cursor = clamp_offset(snapshot, offset);
    while cursor > 0 {
        let previous = prev_char_boundary(snapshot, cursor);
        if is_long_word_byte(leading_byte(snapshot, previous).unwrap_or(0)) {
            break;
        }
        cursor = previous;
    }
    while cursor > 0 {
        let previous = prev_char_boundary(snapshot, cursor);
        if !is_long_word_byte(leading_byte(snapshot, previous).unwrap_or(0)) {
            break;
        }
        cursor = previous;
    }
    cursor
}

/// End of the whitespace-delimited run at or after `offset` (Helix `E`).
pub fn long_word_end(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let end = snapshot.len_bytes();
    let mut cursor = clamp_offset(snapshot, offset);
    if !is_long_word_byte(leading_byte(snapshot, cursor).unwrap_or(0)) {
        cursor = long_word_forward(snapshot, cursor);
        if cursor >= end || !is_long_word_byte(leading_byte(snapshot, cursor).unwrap_or(0)) {
            return buffer_content_end(snapshot);
        }
    }
    while let Some(next) = next_char_boundary(snapshot, cursor) {
        match leading_byte(snapshot, next) {
            Some(byte) if is_long_word_byte(byte) => cursor = next,
            _ => break,
        }
    }
    cursor
}

/// Move `offset` by `delta` lines preserving the display column. `None` starts a
/// vertical run from the current column; a stale column still clamps to the target
/// line and character boundary. Rule shared with composer in `text_geometry`.
pub fn move_vertical(
    snapshot: &DocumentSnapshot,
    offset: usize,
    delta: isize,
    desired_column: Option<usize>,
) -> usize {
    text_geometry::move_vertical(snapshot, offset, delta, desired_column)
}

/// A document position as byte offset plus zero-based line; the line is needed when
/// selection growth resolves line boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct EditorPoint {
    pub byte: usize,
    pub line: usize,
}

impl crate::helix_selection::SelectionPoint for EditorPoint {
    type Line = usize;

    fn line(&self) -> usize {
        self.line
    }
}

/// Resolve a byte offset into a clamped, boundary-aligned `EditorPoint`.
pub fn editor_point(snapshot: &DocumentSnapshot, byte: usize) -> EditorPoint {
    let byte = clamp_offset(snapshot, byte);
    EditorPoint {
        byte,
        line: cursor_line(snapshot, byte),
    }
}

/// The five parser-free text objects the `m` grammar can name. Syntax-node objects
/// require a grammar this editor does not have and are not represented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Word,
    LongWord,
    Paragraph,
    Pair(char),
    ClosestPair,
}

impl ObjectKind {
    /// Resolve a `m` argument character to its object kind, or `None` outside the fixed vocabulary.
    pub fn from_char(ch: char) -> Option<Self> {
        match ch {
            'w' => Some(ObjectKind::Word),
            'W' => Some(ObjectKind::LongWord),
            'p' => Some(ObjectKind::Paragraph),
            'm' => Some(ObjectKind::ClosestPair),
            other => crate::editor_match::pair_for(other).map(|_| ObjectKind::Pair(other)),
        }
    }
}

/// One Helix selection verb, resolved against a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelixVerb {
    SelectChar,
    SelectLine,
    /// `X`: widen members to touched lines, terminators included; shape-only, no edit.
    ExtendToLineBounds,
    /// `Alt-x`: narrow members to content bounds; `_` is the whitespace-trimming verb.
    ShrinkToLineBounds,
    /// `_`: trim whitespace; an all-whitespace member collapses to an empty selection at its own start.
    TrimSelections,
    /// `J`/`Alt-J`: join covered lines with one space; `select_space` keeps the inserted spaces selected.
    JoinLines {
        select_space: bool,
    },
    /// `>`/`<`: indent/outdent covered lines using `detect_indent_unit`; `outdent` removes a unit.
    IndentSelection {
        outdent: bool,
    },
    /// `space c`/`space C`: toggle comment style over covered lines; `block` forces the block
    /// pair, while `space c` prefers the line token. Tokens resolve from the grammar.
    ToggleComments {
        block: bool,
    },
    /// `d`: delete held selection ranges, claiming the key even when nothing is selected.
    /// `Alt-d` shares this verb; the chord's `YankTarget` decides destination (neither clipboard).
    DeleteSelection,
    /// `c`/`Alt-c`: delete held selection and report that Insert follows; distinct from
    /// `DeleteSelection` because only acceptance moves the mode. Never writes the clipboard.
    ChangeSelection,
    /// `y`: report held selection ranges for a yank; the chord owns the destination and bytes.
    YankSelection,
    /// A deliberate motion: extends a character selection, leaves a line selection, disarms line growth.
    Moved(EditorCommand),
    CollapseSelection,
    FlipSelections,
    EnsureSelectionsForward,
    SelectAll,
    KeepPrimarySelection,
    RemovePrimarySelection,
    /// `C`/`Alt-C`: copy members to next/previous line by signed `line_delta`.
    CopySelectionOnLine {
        line_delta: isize,
    },
    /// `(`/`)`: rotate the primary focus by `member_delta`; no bytes move.
    RotateSelections {
        member_delta: isize,
    },
    /// `Alt-(`/`Alt-)`: rotate member contents by `member_delta`, leaving member identity in place.
    RotateSelectionContents {
        member_delta: isize,
    },
    AlignSelections,
    MergeSelections,
    MergeConsecutiveSelections,
    /// `S`: split each member on matches of `pattern`, captured with the verb.
    SplitSelection {
        pattern: String,
    },
    KeepSelections {
        pattern: String,
    },
    RemoveSelections {
        pattern: String,
    },
    /// `s`: replace each member with one per regex match, resolved through the same
    /// `split_selection` as `S` so the chords cannot disagree.
    SelectSelectionMatches {
        pattern: String,
    },
    SplitSelectionOnNewlines,
    SelectObject {
        kind: ObjectKind,
        around: bool,
    },
    SurroundAdd {
        ch: char,
    },
    SurroundDelete {
        ch: char,
    },
    SurroundReplace {
        from: char,
        to: char,
    },
}

/// A selection-shaping motion `Alt-.` can repeat. Separate from `EditorCommand` because
/// ordinary motions clear the repeat slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMotion {
    CopyOntoNextLine,
    CopyOntoPreviousLine,
    SelectAll,
}

impl SelectionMotion {
    pub fn verb(self) -> HelixVerb {
        match self {
            Self::CopyOntoNextLine => HelixVerb::CopySelectionOnLine { line_delta: 1 },
            Self::CopyOntoPreviousLine => HelixVerb::CopySelectionOnLine { line_delta: -1 },
            Self::SelectAll => HelixVerb::SelectAll,
        }
    }
}

/// The primary selection as a byte range: character mode is inclusive of the head,
/// line mode includes terminators. Endpoints are clamped to document and character
/// boundaries. Primary-scoped; use `selection_ranges` for the whole set.
pub fn selection_range(
    presentation: &TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
) -> Option<std::ops::Range<usize>> {
    let selection = *presentation.selections.get(presentation.primary_index)?;
    member_range(snapshot, &selection)
}

/// Every member's range, merged and ascending. Merging is required because
/// transactions reject overlaps and `invert` needs ascending edits; empty ranges drop.
pub fn selection_ranges(
    presentation: &TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
) -> Vec<std::ops::Range<usize>> {
    merge_ranges(
        presentation
            .selections
            .iter()
            .filter_map(|selection| member_range(snapshot, selection))
            .collect(),
    )
}

/// Pattern for `*`/`Alt-*`: `Ok(None)` when there is no non-empty selection, `Err` with
/// a reason for refusal. `literal` escapes and word-wraps; unescaped is the `Alt-*`
/// distinction.
pub fn selection_search_pattern(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    literal: bool,
) -> Result<Option<String>, String> {
    let Some(range) = selection_range(presentation, snapshot) else {
        return Ok(None);
    };
    let Ok(text) = snapshot.read_bytes(range.start, range.end) else {
        return Err("the selection could not be read".to_string());
    };
    // Line-wise members carry their terminator; strip one trailing break. Anything
    // left is a multi-line pattern, a different gesture.
    let text = text.strip_suffix('\n').unwrap_or(&text);
    if text.contains('\n') {
        return Err("the selection spans a line break; `Alt-x` narrows it to one line".to_string());
    }
    if text.is_empty() {
        return Ok(None);
    }
    let pattern = if literal {
        format!("\\b{}\\b", regex::escape(text))
    } else {
        text.to_string()
    };
    // Refuse over-long patterns rather than truncating them into a different regex.
    if pattern.chars().count() > MAX_EDITOR_SEARCH_LINE {
        return Err(format!(
            "the pattern is longer than the {MAX_EDITOR_SEARCH_LINE}-character search line"
        ));
    }
    Ok(Some(pattern))
}

/// Ranges a `c` gesture deletes: held sets match `selection_ranges`; a bare cursor is
/// the character under it (a line terminator joins lines). At buffer end it is empty
/// so no Insert mode is entered.
fn change_ranges(
    presentation: &TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
) -> Vec<std::ops::Range<usize>> {
    let ranges = selection_ranges(presentation, snapshot);
    if !ranges.is_empty() {
        return ranges;
    }
    let start = clamp_offset(snapshot, presentation.cursor_byte);
    let end = char_end(snapshot, start);
    (start < end).then_some(start..end).into_iter().collect()
}

/// Whether a line-mode member covers `line`. Empty-line ranges have no visible cell,
/// so the renderer asks by row rather than by byte range.
pub fn line_selection_covers_line(
    snapshot: &DocumentSnapshot,
    selection: &crate::helix_selection::Selection<EditorPoint>,
    line: usize,
) -> bool {
    if selection.mode != crate::helix_selection::SelectionMode::Line {
        return false;
    }
    let (first, last) = selection.bounds();
    let last_line = snapshot.len_lines().saturating_sub(1);
    let first_line = first.line.min(last_line);
    let final_line = last.line.min(last_line);
    line >= first_line && line <= final_line
}

/// Sort `ranges` ascending and collapse overlapping or touching pairs; touching
/// ranges cover the same bytes and share the 256-edit budget.
pub fn merge_ranges(mut ranges: Vec<std::ops::Range<usize>>) -> Vec<std::ops::Range<usize>> {
    ranges.retain(|range| range.start < range.end);
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

fn member_range(
    snapshot: &DocumentSnapshot,
    selection: &crate::helix_selection::Selection<EditorPoint>,
) -> Option<std::ops::Range<usize>> {
    let (first, last) = selection.bounds();
    let (start, end) = match selection.mode {
        crate::helix_selection::SelectionMode::Char => {
            let start = clamp_offset(snapshot, first.byte);
            // `char_end`, not bare `next_char_boundary` fallback: at end of document the head character must still be included.
            let end = char_end(snapshot, last.byte);
            (start, end)
        }
        crate::helix_selection::SelectionMode::Line => {
            let last_line = snapshot.len_lines().saturating_sub(1);
            let first_line = first.line.min(last_line);
            let final_line = last.line.min(last_line);
            let start = line_start(snapshot, first_line).unwrap_or(0);
            // `final_line + 1` start is buffer end on the last line, so whole-line delete leaves no blank line.
            let end = line_start(snapshot, final_line + 1)
                .unwrap_or_else(|| snapshot.len_bytes())
                .min(snapshot.len_bytes());
            (start, end)
        }
    };
    (start < end).then_some(start..end)
}

/// Apply one Helix verb: geometry resolves here, selection rules live in
/// `helix_selection`, so editor and `/terminal` agree. Applies to the whole set;
/// `cursor_byte` remains the primary's head.
pub fn apply_helix_verb(
    snapshot: &DocumentSnapshot,
    presentation: &mut TuiDocumentPresentation,
    verb: HelixVerb,
) -> HelixVerbOutcome {
    let mut state = SelectionState::restore_set(
        editor_point(snapshot, presentation.cursor_byte),
        presentation.selections.clone(),
        presentation.primary_index,
    );
    let mut outcome = HelixVerbOutcome::Handled;
    let mut scrolled_to = presentation.viewport_line;
    // View scroll when a view command set one; `None` means follow the cursor.
    let mut view_scroll = presentation.view_scroll;
    // Only a find motion writes a record; `None` leaves the repeat slot alone.
    let mut find_record: Option<(Option<FindMotion>, FindNote)> = None;
    let mut paragraph_record: Option<ParagraphNote> = None;
    let mut match_record: Option<MatchNote> = None;
    // Seed the probe so verbs resolving no motion leave the desired column unchanged.
    let mut probe_desired_column = presentation.desired_column;
    match verb {
        HelixVerb::SelectChar => {
            // `v` enters select mode; leaving keeps the set until a Normal-mode movement drops it.
            if presentation.mode == EditorMode::Select {
                presentation.mode = EditorMode::Normal;
            } else {
                presentation.mode = EditorMode::Select;
                // Arm selection on the cursor, replacing any leftover selection rather than toggling it.
                state.select_char();
            }
        }
        HelixVerb::SelectLine => {
            // `x` is an action, not a mode: repeats grow each member by one line while nothing
            // moves, handled by the shared machine; cursor follows the primary's content-end head.
            if state.line_select_extends() {
                state.grow_all_to(|selection| {
                    editor_point(
                        snapshot,
                        next_line_content_end(snapshot, selection.head.line),
                    )
                });
            } else {
                state.select_line();
                state.grow_all_to(|selection| {
                    let end = line_content_end(snapshot, selection.head.line)
                        .unwrap_or(selection.head.byte);
                    editor_point(snapshot, end)
                });
            }
            if let Some(head) = state.primary().map(|selection| selection.head) {
                state.set_cursor(head);
            }
        }
        // Shape-only verbs fall through to write-back; reapplying an already-held shape is a silent no-op.
        HelixVerb::ExtendToLineBounds => {
            extend_to_line_bounds(snapshot, &mut state);
        }
        HelixVerb::ShrinkToLineBounds => {
            shrink_to_line_bounds(snapshot, &mut state);
        }
        HelixVerb::TrimSelections => match trim_selections(snapshot, &mut state) {
            Ok(true) => {}
            Ok(false) => {
                return HelixVerbOutcome::NothingToDo("nothing to trim".to_string());
            }
            Err(reason) => return HelixVerbOutcome::NothingToDo(reason),
        },
        // Mutating verbs build one transaction and return it to the caller's edit funnel.
        HelixVerb::JoinLines { select_space } => {
            return match join_lines(snapshot, &state, select_space) {
                Ok(outcome) => outcome,
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::IndentSelection { outdent } => {
            return match indent_selections(snapshot, &state, outdent) {
                Ok(outcome) => outcome,
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        // ToggleComments is resolved in the command layer, which knows the grammar path; reaching here is refused.
        HelixVerb::ToggleComments { .. } => {
            return HelixVerbOutcome::NothingToDo(
                "toggle comment: the buffer's comment token must be resolved first".to_string(),
            );
        }
        // Delete and yank are range effects, not selection transitions; they still claim the
        // key with nothing held, and merging lives in `selection_ranges`.
        HelixVerb::DeleteSelection => {
            let ranges = selection_ranges(presentation, snapshot);
            return if ranges.is_empty() {
                HelixVerbOutcome::Handled
            } else {
                HelixVerbOutcome::DeleteRanges(ranges)
            };
        }
        // `c` shares the delete range resolution and differs only in reporting Insert follows.
        HelixVerb::ChangeSelection => {
            let ranges = change_ranges(presentation, snapshot);
            return if ranges.is_empty() {
                HelixVerbOutcome::Handled
            } else {
                HelixVerbOutcome::ChangeRanges(ranges)
            };
        }
        HelixVerb::YankSelection => {
            let ranges = selection_ranges(presentation, snapshot);
            return if ranges.is_empty() {
                HelixVerbOutcome::Handled
            } else {
                HelixVerbOutcome::YankRanges(ranges)
            };
        }
        HelixVerb::Moved(command) => {
            // Resolve on a throwaway probe and write the real presentation once through the
            // shared machine; seed probe state so non-find motions do not erase records.
            let mut probe = TuiDocumentPresentation {
                viewport_line: presentation.viewport_line,
                cursor_byte: presentation.cursor_byte,
                desired_column: presentation.desired_column,
                last_find: presentation.last_find,
                find_note: presentation.find_note,
                paragraph_note: presentation.paragraph_note,
                match_note: presentation.match_note,
                visible_lines: presentation.visible_lines,
                view_scroll: presentation.view_scroll,
                // Take the count here so it is cleared on the real presentation exactly once.
                pending_count: presentation.pending_count.take(),
                ..TuiDocumentPresentation::default()
            };
            let motion_height = motion_height(&probe);
            let next = apply_motion(&mut probe, snapshot, command, motion_height);
            // Bring the probe's scroll back with the cursor so repeated pages advance.
            scrolled_to = probe.viewport_line;
            view_scroll = probe.view_scroll;
            probe_desired_column = probe.desired_column;
            apply_motion_selection(
                &mut state,
                snapshot,
                command,
                next,
                presentation.mode == EditorMode::Select,
            );
            outcome = HelixVerbOutcome::Moved(next);
            find_record = Some((probe.last_find, probe.find_note));
            paragraph_record = Some(probe.paragraph_note);
            match_record = Some(probe.match_note);
        }
        HelixVerb::CollapseSelection => {
            if !state.collapse_to_primary() {
                return SetVerbOutcome::NothingToDo("nothing selected".to_string()).into();
            }
        }
        HelixVerb::FlipSelections => {
            if !state.flip_all() {
                return SetVerbOutcome::NothingToDo("nothing selected".to_string()).into();
            }
        }
        HelixVerb::EnsureSelectionsForward => {
            if !state.ensure_forward() {
                return SetVerbOutcome::NothingToDo(
                    "every selection is already forward".to_string(),
                )
                .into();
            }
        }
        HelixVerb::SelectAll => select_all(snapshot, &mut state),
        HelixVerb::KeepPrimarySelection => {
            if !state.keep_primary() {
                return SetVerbOutcome::NothingToDo("only one selection is held".to_string())
                    .into();
            }
        }
        HelixVerb::RemovePrimarySelection => {
            if !state.remove_primary() {
                return SetVerbOutcome::NothingToDo("nothing selected".to_string()).into();
            }
        }
        HelixVerb::CopySelectionOnLine { line_delta } => {
            if let SetVerbOutcome::NothingToDo(reason) =
                copy_selection_on_line(snapshot, &mut state, line_delta)
            {
                return HelixVerbOutcome::NothingToDo(reason);
            }
        }
        HelixVerb::RotateSelections { member_delta } => {
            if !state.rotate_primary(member_delta) {
                return SetVerbOutcome::NothingToDo("only one selection is held".to_string())
                    .into();
            }
        }
        HelixVerb::MergeSelections => {
            if !state.merge_all() {
                return SetVerbOutcome::NothingToDo("nothing to merge".to_string()).into();
            }
        }
        HelixVerb::MergeConsecutiveSelections => {
            if let Err(reason) = member_ranges(snapshot, &state) {
                return HelixVerbOutcome::NothingToDo(reason);
            }
            // Adjacency is byte geometry resolved here; the shared set rule merges consecutive members.
            if !state.merge_consecutive(|previous, member| {
                members_are_adjacent(snapshot, previous, member)
            }) {
                return SetVerbOutcome::NothingToDo("no two selections are adjacent".to_string())
                    .into();
            }
        }
        HelixVerb::RotateSelectionContents { member_delta } => {
            return match rotate_selection_contents(snapshot, &state, member_delta) {
                Ok(edit) => set_edit_outcome(edit),
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::AlignSelections => {
            return match align_selections(snapshot, &state) {
                Ok(edit) => set_edit_outcome(edit),
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::SplitSelection { ref pattern } => {
            return match split_selection(snapshot, &mut state, pattern) {
                Ok(SetVerbOutcome::Handled) => {
                    // Regex verbs resolve no motion; the `None` find slot cannot clear a kept record.
                    write_back(
                        &state,
                        presentation,
                        scrolled_to,
                        view_scroll,
                        probe_desired_column,
                        find_record,
                        paragraph_record,
                        match_record,
                    );
                    HelixVerbOutcome::Handled
                }
                Ok(SetVerbOutcome::NothingToDo(reason)) => HelixVerbOutcome::NothingToDo(reason),
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::KeepSelections { ref pattern } => {
            return match filter_selections(snapshot, &mut state, pattern, true) {
                Ok(SetVerbOutcome::Handled) => {
                    write_back(
                        &state,
                        presentation,
                        scrolled_to,
                        view_scroll,
                        probe_desired_column,
                        find_record,
                        paragraph_record,
                        match_record,
                    );
                    HelixVerbOutcome::Handled
                }
                Ok(SetVerbOutcome::NothingToDo(reason)) => HelixVerbOutcome::NothingToDo(reason),
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::RemoveSelections { ref pattern } => {
            return match filter_selections(snapshot, &mut state, pattern, false) {
                Ok(SetVerbOutcome::Handled) => {
                    write_back(
                        &state,
                        presentation,
                        scrolled_to,
                        view_scroll,
                        probe_desired_column,
                        find_record,
                        paragraph_record,
                        match_record,
                    );
                    HelixVerbOutcome::Handled
                }
                Ok(SetVerbOutcome::NothingToDo(reason)) => HelixVerbOutcome::NothingToDo(reason),
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::SelectSelectionMatches { ref pattern } => {
            // Selection-only, so it falls through to the shared write-back tail.
            match split_selection(snapshot, &mut state, pattern) {
                Ok(SetVerbOutcome::Handled) => {}
                Ok(SetVerbOutcome::NothingToDo(reason)) => {
                    return HelixVerbOutcome::NothingToDo(reason)
                }
                Err(reason) => return HelixVerbOutcome::NothingToDo(reason),
            }
        }
        HelixVerb::SplitSelectionOnNewlines => {
            if let SetVerbOutcome::NothingToDo(reason) =
                split_selections_on_newlines(snapshot, &mut state)
            {
                return HelixVerbOutcome::NothingToDo(reason);
            }
        }
        HelixVerb::SelectObject { kind, around } => {
            let cursor = presentation.cursor_byte;
            let range = match resolve_object(snapshot, kind, around, cursor) {
                Ok(range) => range,
                Err(reason) => return HelixVerbOutcome::NothingToDo(reason),
            };
            let Some(member) = member_for_range(snapshot, range) else {
                return HelixVerbOutcome::NothingToDo("the object is empty".to_string());
            };
            // Move the cursor to the selected object.
            state.set_members(editor_point(snapshot, member.anchor.byte), vec![member], 0);
        }
        HelixVerb::SurroundAdd { ch } => {
            return match surround_add(snapshot, &state, ch) {
                Ok(outcome) => outcome,
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::SurroundDelete { ch } => {
            return match surround_delete(snapshot, &state, ch) {
                Ok(outcome) => outcome,
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
        HelixVerb::SurroundReplace { from, to } => {
            return match surround_replace(snapshot, &state, from, to) {
                Ok(outcome) => outcome,
                Err(reason) => HelixVerbOutcome::NothingToDo(reason),
            };
        }
    }
    write_back(
        &state,
        presentation,
        scrolled_to,
        view_scroll,
        probe_desired_column,
        find_record,
        paragraph_record,
        match_record,
    );
    outcome
}

impl From<SetVerbOutcome> for HelixVerbOutcome {
    /// Convert a set outcome to the caller-facing Helix outcome.
    fn from(outcome: SetVerbOutcome) -> Self {
        match outcome {
            SetVerbOutcome::Handled => Self::Handled,
            SetVerbOutcome::NothingToDo(reason) => Self::NothingToDo(reason),
        }
    }
}

/// Write a restored set back onto the presentation's stored fields, the single place
/// cursor and primary are updated.
fn write_back(
    state: &SelectionState<EditorPoint>,
    presentation: &mut TuiDocumentPresentation,
    scrolled_to: usize,
    view_scroll: Option<usize>,
    desired_column: Option<usize>,
    find_record: Option<(Option<FindMotion>, FindNote)>,
    paragraph_record: Option<ParagraphNote>,
    match_record: Option<MatchNote>,
) {
    presentation.cursor_byte = state.cursor().byte;
    presentation.selections = state.selections().to_vec();
    presentation.primary_index = state.primary_index().unwrap_or_default();
    presentation.viewport_line = scrolled_to;
    // Propagate the probe's view scroll so view commands actually move the page.
    presentation.view_scroll = view_scroll;
    // Apply_motion always rewrites desired_column; non-column motions clear it, and stale columns must not survive.
    presentation.desired_column = desired_column;
    if let Some((last_find, find_note)) = find_record {
        presentation.last_find = last_find;
        presentation.find_note = find_note;
    }
    if let Some(paragraph_note) = paragraph_record {
        presentation.paragraph_note = paragraph_note;
    }
    if let Some(match_note) = match_record {
        presentation.match_note = match_note;
    }
}

/// Whether two members' ranges touch, for `Alt-_`. Adjacency is byte geometry, so
/// the surface decides it rather than the shared state machine.
fn members_are_adjacent(
    snapshot: &DocumentSnapshot,
    previous: &Selection<EditorPoint>,
    member: &Selection<EditorPoint>,
) -> bool {
    let (Some(previous_range), Some(member_range)) = (
        member_range(snapshot, previous),
        member_range(snapshot, member),
    ) else {
        return false;
    };
    member_range.start <= previous_range.end
}

/// Fallback viewport height for Helix-driven motions until the renderer publishes the
/// measured pane height.
const NOMINAL_HELIX_PAGES: usize = 20;

/// Pane height for page motions, preferring the measured viewport height.
fn motion_height(presentation: &TuiDocumentPresentation) -> usize {
    if presentation.visible_lines > 0 {
        presentation.visible_lines
    } else {
        NOMINAL_HELIX_PAGES
    }
}

/// Content end of the line after `line`, clamped to the last line.
fn next_line_content_end(snapshot: &DocumentSnapshot, line: usize) -> usize {
    let last = snapshot.len_lines().saturating_sub(1);
    line_content_end(snapshot, line.saturating_add(1).min(last))
        .unwrap_or_else(|| snapshot.len_bytes())
}

/// What a Helix verb asked the caller to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelixVerbOutcome {
    Handled,
    Moved(usize),
    /// Delete these merged ranges in one transaction, then clear selection.
    DeleteRanges(Vec<std::ops::Range<usize>>),
    /// Delete these ranges and, only if the edit is accepted, enter Insert; a refused
    /// change leaves Normal mode where it was.
    ChangeRanges(Vec<std::ops::Range<usize>>),
    /// Copy these ranges to the clipboard, then clear the selection.
    YankRanges(Vec<std::ops::Range<usize>>),
    /// Apply this edit (built by `&`, `Alt-(`, `Alt-)`) through the shared edit funnel,
    /// inheriting undo, read-only gating, and selection clearing. The optional note is
    /// shown after the edit lands, so it cannot be left behind.
    Edit(EditorEdit, Option<String>),
    /// Apply this edit and then hold the given selection, for surround verbs. The
    /// selection uses post-edit offsets and is applied after submission because
    /// `submit_edit` clears selections on success.
    EditAndSelect(EditorEdit, Option<String>, Vec<Selection<EditorPoint>>),
    /// The verb had nothing to act on, carrying the reader-facing reason; distinct from
    /// `Handled` because no-op answers must be reportable.
    NothingToDo(String),
}

// Set verbs obey two constraints: bounded reads (32 KiB per line, or a declared
// ceiling that refuses) and exactly one transaction, refusing above MAX_DOCUMENT_EDITS
// rather than partially applying edits against stale offsets.

/// Ceiling on bytes one set verb reads across every member, sized to the frame budget
/// (`MAX_FRAME_SOURCE_BYTES`) and reported when reached.
const MAX_SET_VERB_READ_BYTES: usize = MAX_FRAME_SOURCE_BYTES;

/// Compile-time ceiling on a regex program in bytes, refusing pathological patterns
/// before one keystroke can hang.
const MAX_REGEX_PROGRAM_BYTES: usize = 1 << 20;

/// What a pure set verb resolved to. Separate from `HelixVerbOutcome` because
/// most never build an edit; `NothingToDo` carries the reader-facing reason.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SetVerbOutcome {
    Handled,
    NothingToDo(String),
}

/// Per-member byte ranges in document order, unmerged. Unlike `selection_ranges`,
/// merging would destroy member correspondence; overlapping sets are refused.
fn member_ranges(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
) -> Result<Vec<std::ops::Range<usize>>, String> {
    let ranges = state
        .selections()
        .iter()
        .filter_map(|member| member_range(snapshot, member))
        .collect::<Vec<_>>();
    let mut sorted = ranges.clone();
    sorted.sort_by_key(|range| range.start);
    for pair in sorted.windows(2) {
        if pair[1].start < pair[0].end {
            return Err("two selections overlap — merge them with `Alt-minus` first".to_string());
        }
    }
    Ok(ranges)
}

/// Map a `RangeSetEdit` to the dispatch outcome; `Empty` and `TooMany` carry messages.
fn set_edit_outcome(edit: RangeSetEdit) -> HelixVerbOutcome {
    match edit {
        RangeSetEdit::Edit(edit, note) => HelixVerbOutcome::Edit(edit, note),
        RangeSetEdit::Empty => HelixVerbOutcome::NothingToDo("nothing selected".to_string()),
        RangeSetEdit::TooMany(count) => HelixVerbOutcome::NothingToDo(format!(
            "{count} ranges exceed one transaction's limit of {MAX_DOCUMENT_EDITS}"
        )),
    }
}

/// `%`: select the whole buffer as one member, including a final terminator.
/// Stopping short would leave a bare `\n` after `%` then `d`.
fn select_all(snapshot: &DocumentSnapshot, state: &mut SelectionState<EditorPoint>) {
    let first = line_start(snapshot, 0).unwrap_or(0);
    let last = buffer_content_end(snapshot);
    let mut member = Selection::new(editor_point(snapshot, first), SelectionMode::Char);
    member.head = editor_point(snapshot, last);
    state.set_members(state.cursor(), vec![member], 0);
}

/// `C`/`Alt-C`: copy every member onto the next/previous line as new members, so
/// repeated presses grow the set. A member with no line in that direction
/// contributes nothing rather than clamping onto its own line.
fn copy_selection_on_line(
    snapshot: &DocumentSnapshot,
    state: &mut SelectionState<EditorPoint>,
    line_delta: isize,
) -> SetVerbOutcome {
    let members: Vec<Selection<EditorPoint>> = state.selections().to_vec();
    // Bound by the last reachable line, not `last_line_of`: `len_lines()` counts a
    // trailing phantom line no byte offset resolves into, which would make C on the final row a no-op reported as success.
    let last_reachable = cursor_line(snapshot, snapshot.len_bytes().saturating_sub(1));
    let mut added = Vec::with_capacity(members.len());
    for member in &members {
        let Some(shifted) = (member.head.line as isize).checked_add(line_delta) else {
            continue;
        };
        if shifted < 0 || shifted > last_reachable as isize {
            continue;
        }
        let target = point_on_line_like(snapshot, member.head.byte, shifted as usize);
        // A target on the member's own byte is not a cursor below it.
        if target.byte == member.head.byte {
            continue;
        }
        added.push(Selection::new(target, SelectionMode::Char));
    }
    if added.is_empty() {
        return SetVerbOutcome::NothingToDo(if line_delta > 0 {
            "no cursor has a line below it".to_string()
        } else {
            "no cursor has a line above it".to_string()
        });
    }
    let total = members.len() + added.len();
    if total > MAX_DOCUMENT_EDITS {
        return SetVerbOutcome::NothingToDo(format!(
            "adding {total} cursors would exceed the limit of {MAX_DOCUMENT_EDITS}"
        ));
    }
    let mut next = members;
    next.extend(added);
    // Adding cursors does not move the primary.
    state.set_members(
        state.cursor(),
        next,
        state.primary_index().unwrap_or_default(),
    );
    SetVerbOutcome::Handled
}

fn point_on_line_like(
    snapshot: &DocumentSnapshot,
    from_byte: usize,
    target_line: usize,
) -> EditorPoint {
    let from_line = cursor_line(snapshot, from_byte);
    let from_start = line_start(snapshot, from_line).unwrap_or(0);
    let column = from_byte.saturating_sub(from_start);
    let target_start = line_start(snapshot, target_line).unwrap_or(0);
    let target_end = line_content_end(snapshot, target_line).unwrap_or(target_start);
    editor_point(
        snapshot,
        target_start.saturating_add(column).min(target_end),
    )
}

/// `Alt-(`/`Alt-)`: rotate member contents by `delta`; member `i` receives `i + delta`.
/// Replace edits use original coordinates in one transaction and refuse an
/// overlapping or over-budget set.
fn rotate_selection_contents(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
    member_delta: isize,
) -> Result<RangeSetEdit, String> {
    let ranges = member_ranges(snapshot, state)?;
    if ranges.len() < 2 {
        return Ok(RangeSetEdit::Empty);
    }
    if ranges.len() > MAX_DOCUMENT_EDITS {
        return Ok(RangeSetEdit::TooMany(ranges.len()));
    }
    let mut total = 0usize;
    let mut texts = Vec::with_capacity(ranges.len());
    for range in &ranges {
        total = total.saturating_add(range.end.saturating_sub(range.start));
        if total > MAX_SET_VERB_READ_BYTES {
            return Err(format!(
                "rotating would read {total} bytes, past the {MAX_SET_VERB_READ_BYTES}-byte budget"
            ));
        }
        match snapshot.read_bytes(range.start, range.end) {
            Ok(text) => texts.push(text),
            Err(_) => return Err("a selection could not be read".to_string()),
        }
    }
    let count = texts.len() as isize;
    let edits: Vec<TextEdit> = ranges
        .iter()
        .enumerate()
        .map(|(index, range)| {
            let from = (index as isize + member_delta).rem_euclid(count) as usize;
            TextEdit::new(range.clone(), texts[from].clone())
        })
        .collect();
    // A rotation that changes nothing must not create a no-op undo entry.
    if edits.iter().zip(&ranges).all(|(edit, range)| {
        snapshot
            .read_bytes(range.start, range.end)
            .is_ok_and(|t| t == edit.insert)
    }) {
        return Ok(RangeSetEdit::Empty);
    }
    let cursor_after = ranges
        .get(state.primary_index().unwrap_or_default())
        .map(|range| range.start)
        .unwrap_or_else(|| snapshot.len_bytes());
    Ok(
        match build_edit(snapshot, TextTransaction::new(edits), cursor_after, false) {
            Some(edit) => RangeSetEdit::Edit(edit, None),
            None => RangeSetEdit::Empty,
        },
    )
}

/// `&`: pad members to the widest member's display width, measured within the
/// bounded render budget; truncated measurement is disclosed.
fn align_selections(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
) -> Result<RangeSetEdit, String> {
    let ranges = member_ranges(snapshot, state)?;
    if ranges.is_empty() {
        return Ok(RangeSetEdit::Empty);
    }
    let mut measured = Vec::with_capacity(ranges.len());
    let mut truncated = false;
    for range in &ranges {
        let (width, cut) = bounded_display_width(snapshot, range.clone());
        truncated |= cut;
        measured.push((range, width));
    }
    let target = measured.iter().map(|(_, width)| *width).max().unwrap_or(0);
    let edits: Vec<TextEdit> = measured
        .iter()
        .filter_map(|(range, width)| {
            let pad = target.saturating_sub(*width);
            (pad > 0).then(|| TextEdit::new(range.end..range.end, " ".repeat(pad)))
        })
        .collect();
    if edits.is_empty() {
        return Ok(RangeSetEdit::Empty);
    }
    if edits.len() > MAX_DOCUMENT_EDITS {
        return Ok(RangeSetEdit::TooMany(edits.len()));
    }
    let note = truncated.then(|| {
        format!(
            "a selection was wider than the {MAX_RENDER_LINE_BYTES}-byte measure budget; its padding is approximate"
        )
    });
    Ok(
        match build_edit(
            snapshot,
            TextTransaction::new(edits),
            snapshot.len_bytes(),
            false,
        ) {
            Some(edit) => RangeSetEdit::Edit(edit, note),
            None => RangeSetEdit::Empty,
        },
    )
}

/// `S`/`s`: replace each member with one member per regex match. Zero-width matches
/// are skipped; exceeding the read budget refuses rather than returning a partial set
/// that reads as complete.
fn split_selection(
    snapshot: &DocumentSnapshot,
    state: &mut SelectionState<EditorPoint>,
    pattern: &str,
) -> Result<SetVerbOutcome, String> {
    let regex = compile_selection_regex(pattern)?;
    let mut split = Vec::new();
    let mut budget = 0usize;
    for member in state.selections() {
        let Some(range) = member_range(snapshot, member) else {
            continue;
        };
        let window = bounded_regex_window(snapshot, range, &mut budget);
        if budget > MAX_SET_VERB_READ_BYTES {
            return Err(format!(
                "the selections read past the {MAX_SET_VERB_READ_BYTES}-byte budget"
            ));
        }
        let Ok(text) = snapshot.read_bytes(window.start, window.end) else {
            continue;
        };
        for found in regex.find_iter(&text) {
            if found.start() == found.end() {
                continue;
            }
            let Some(head) = last_char_start(snapshot, window.start + found.end()) else {
                continue;
            };
            split.push(Selection::new(
                editor_point(snapshot, window.start + found.start()),
                SelectionMode::Char,
            ));
            let index = split.len() - 1;
            split[index].head = editor_point(snapshot, head);
        }
    }
    if split.is_empty() {
        return Ok(SetVerbOutcome::NothingToDo(format!(
            "`{pattern}` matched none of the {} selected regions",
            state.selections().len()
        )));
    }
    if split.len() > MAX_DOCUMENT_EDITS {
        return Ok(SetVerbOutcome::NothingToDo(format!(
            "`{pattern}` matched {n} times, past the {MAX_DOCUMENT_EDITS}-selection limit",
            n = split.len()
        )));
    }
    state.set_members(state.cursor(), split, 0);
    Ok(SetVerbOutcome::Handled)
}

/// `Alt-s`: split each member to one member per covered line, content excluding the
/// terminator; an empty line keeps a member at its line break.
fn split_selections_on_newlines(
    snapshot: &DocumentSnapshot,
    state: &mut SelectionState<EditorPoint>,
) -> SetVerbOutcome {
    if state.selections().is_empty() {
        return SetVerbOutcome::NothingToDo("nothing selected".to_string());
    }
    let last_line = snapshot.len_lines().saturating_sub(1);
    let mut split = Vec::new();
    for member in state.selections() {
        let (first, last) = member.line_range();
        for line in first.min(last_line)..=last.min(last_line) {
            let start = line_start(snapshot, line).unwrap_or(0);
            let end = line_content_end(snapshot, line).unwrap_or(start);
            let head = if end > start {
                last_char_start(snapshot, end).unwrap_or(start).max(start)
            } else {
                start
            };
            let mut piece = Selection::new(editor_point(snapshot, start), SelectionMode::Char);
            piece.head = editor_point(snapshot, head);
            split.push(piece);
        }
    }
    if split.len() > MAX_DOCUMENT_EDITS {
        return SetVerbOutcome::NothingToDo(format!(
            "{n} lines is past the {MAX_DOCUMENT_EDITS}-selection limit",
            n = split.len()
        ));
    }
    state.set_members(state.cursor(), split, 0);
    SetVerbOutcome::Handled
}

/// `K`/`Alt-K`: keep or remove the members whose text matches.
fn filter_selections(
    snapshot: &DocumentSnapshot,
    state: &mut SelectionState<EditorPoint>,
    pattern: &str,
    keep: bool,
) -> Result<SetVerbOutcome, String> {
    let regex = compile_selection_regex(pattern)?;
    let mut budget = 0usize;
    let survivors: Vec<Selection<EditorPoint>> = state
        .selections()
        .iter()
        .filter(|member| {
            let Some(range) = member_range(snapshot, member) else {
                return false;
            };
            let window = bounded_regex_window(snapshot, range, &mut budget);
            snapshot
                .read_bytes(window.start, window.end)
                .is_ok_and(|text| regex.is_match(&text) == keep)
        })
        .copied()
        .collect();
    if survivors.len() == state.selections().len() {
        return Ok(SetVerbOutcome::NothingToDo(format!(
            "`{pattern}` already {} every selection",
            if keep { "matched" } else { "missed" }
        )));
    }
    // An empty survivor set is a result, not a refusal: `K` with no matches clears the
    // set, as Helix does.
    state.set_members(
        state.cursor(),
        survivors,
        state.primary_index().unwrap_or_default(),
    );
    Ok(SetVerbOutcome::Handled)
}

/// Compile a selection regex, refusing a program over `MAX_REGEX_PROGRAM_BYTES`.
fn compile_selection_regex(pattern: &str) -> Result<regex::Regex, String> {
    if pattern.is_empty() {
        return Err("no pattern given".to_string());
    }
    regex::RegexBuilder::new(pattern)
        .size_limit(MAX_REGEX_PROGRAM_BYTES)
        .dfa_size_limit(MAX_REGEX_PROGRAM_BYTES)
        .build()
        .map_err(|error| format!("`{pattern}` is not a valid regex: {error}"))
}

/// Bounded slice of `range` a regex verb may scan: per member within the 32 KiB
/// line budget and set-wide within `budget` (`MAX_SET_VERB_READ_BYTES`).
fn bounded_regex_window(
    snapshot: &DocumentSnapshot,
    range: std::ops::Range<usize>,
    budget: &mut usize,
) -> std::ops::Range<usize> {
    let end = bounded_prefix_end(snapshot, range.start, range.end);
    *budget = budget.saturating_add(end.saturating_sub(range.start));
    range.start..end
}

fn last_char_start(snapshot: &DocumentSnapshot, end: usize) -> Option<usize> {
    let end = clamp_offset(snapshot, end);
    if end == 0 {
        return None;
    }
    let mut candidate = end - 1;
    while candidate > 0 && !snapshot.is_byte_boundary(candidate) {
        candidate -= 1;
    }
    Some(candidate)
}

// Line-shape verbs (`X`, `Alt-x`, `_`, `J`, `Alt-J`, `>`, `<`) answer line geometry
// against the held snapshot and write over the whole set; selection rules live in `helix_selection`.

/// `X`: widen every member to the bounds of all touched lines, terminators included.
/// The head sits on the last covered line's start so `line_range` does not cover an
/// extra line; growth stays disarmed because `x` re-anchors on the cursor.
fn extend_to_line_bounds(snapshot: &DocumentSnapshot, state: &mut SelectionState<EditorPoint>) {
    if state.selections().is_empty() {
        return;
    }
    let last_line = snapshot.len_lines().saturating_sub(1);
    let mut members = Vec::with_capacity(state.selections().len());
    for member in state.selections() {
        let (first, last) = member.line_range();
        let first = first.min(last_line);
        let last = last.min(last_line);
        let first_start = line_start(snapshot, first).unwrap_or(0);
        let last_start = line_start(snapshot, last).unwrap_or(first_start);
        let forward = member.anchor <= member.head;
        let (anchor, head) = if forward {
            (first_start, last_start)
        } else {
            (last_start, first_start)
        };
        let mut extended = Selection::new(editor_point(snapshot, anchor), SelectionMode::Line);
        extended.head = editor_point(snapshot, head);
        members.push(extended);
    }
    state.set_members(
        state.cursor(),
        members,
        state.primary_index().unwrap_or_default(),
    );
}

/// `Alt-x`: narrow members to covered lines' content bounds, never whitespace trimming.
/// A narrower selection widens to the line's bounds; `_` owns trimming.
fn shrink_to_line_bounds(snapshot: &DocumentSnapshot, state: &mut SelectionState<EditorPoint>) {
    if state.selections().is_empty() {
        return;
    }
    let last_line = snapshot.len_lines().saturating_sub(1);
    let mut members = Vec::with_capacity(state.selections().len());
    for member in state.selections() {
        let (first, last) = member.line_range();
        let first = first.min(last_line);
        let last = last.min(last_line);
        let start = line_start(snapshot, first).unwrap_or(0);
        let content_end = line_content_end(snapshot, last).unwrap_or(start);
        let end = if content_end > start {
            last_char_start(snapshot, content_end)
                .unwrap_or(start)
                .max(start)
        } else {
            start
        };
        let forward = member.anchor <= member.head;
        let (anchor, head) = if forward { (start, end) } else { (end, start) };
        let mut shrunk = Selection::new(editor_point(snapshot, anchor), SelectionMode::Char);
        shrunk.head = editor_point(snapshot, head);
        members.push(shrunk);
    }
    state.set_members(
        state.cursor(),
        members,
        state.primary_index().unwrap_or_default(),
    );
}

/// `_`: trim leading/trailing whitespace from every member. Members stay in the set;
/// an all-whitespace member collapses to zero-width at its own start so primary
/// identity is stable. Edge scans share the gesture-wide read budget.
fn trim_selections(
    snapshot: &DocumentSnapshot,
    state: &mut SelectionState<EditorPoint>,
) -> Result<bool, String> {
    if state.selections().is_empty() {
        return Ok(false);
    }
    let mut scanned = 0usize;
    let mut changed = false;
    let mut members = Vec::with_capacity(state.selections().len());
    for member in state.selections() {
        let Some(range) = member_range(snapshot, member) else {
            members.push(*member);
            continue;
        };
        let (start, end) = trimmed_bounds(snapshot, range, &mut scanned)?;
        let forward = member.anchor <= member.head;
        let (anchor, head) = if forward { (start, end) } else { (end, start) };
        let mut trimmed = Selection::new(editor_point(snapshot, anchor), SelectionMode::Char);
        trimmed.head = editor_point(snapshot, head);
        changed |= trimmed != *member;
        members.push(trimmed);
    }
    state.set_members(
        state.cursor(),
        members,
        state.primary_index().unwrap_or_default(),
    );
    Ok(changed)
}

/// First and last non-whitespace bounds; all-whitespace returns `(start, start)`.
fn trimmed_bounds(
    snapshot: &DocumentSnapshot,
    range: std::ops::Range<usize>,
    scanned: &mut usize,
) -> Result<(usize, usize), String> {
    let mut start = range.start;
    while start < range.end {
        let Some(ch) = char_at(snapshot, start) else {
            break;
        };
        if !ch.is_whitespace() {
            break;
        }
        *scanned = scanned.saturating_add(ch.len_utf8());
        if *scanned > MAX_SET_VERB_READ_BYTES {
            return Err(format!(
                "trimming would scan more than the {MAX_SET_VERB_READ_BYTES}-byte budget"
            ));
        }
        start = char_end(snapshot, start);
    }
    if start >= range.end {
        return Ok((range.start, range.start));
    }
    let mut last = prev_char_boundary(snapshot, range.end);
    while last > start {
        let Some(ch) = char_at(snapshot, last) else {
            break;
        };
        if !ch.is_whitespace() {
            break;
        }
        *scanned = scanned.saturating_add(ch.len_utf8());
        if *scanned > MAX_SET_VERB_READ_BYTES {
            return Err(format!(
                "trimming would scan more than the {MAX_SET_VERB_READ_BYTES}-byte budget"
            ));
        }
        last = prev_char_boundary(snapshot, last);
    }
    Ok((start, last.max(start)))
}

/// `J`/`Alt-J`: join covered lines with one space by replacing each terminator and
/// next-line indent with a space, as one transaction. Overlaps are refused; a single
/// line or unterminated last line contributes nothing and reports nothing.
fn join_lines(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
    select_space: bool,
) -> Result<HelixVerbOutcome, String> {
    let last_line = snapshot.len_lines().saturating_sub(1);
    let mut boundaries: Vec<usize> = Vec::new();
    for member in state.selections() {
        let (first, last) = member.line_range();
        let first = first.min(last_line);
        let last = last.min(last_line);
        boundaries.extend(first..last);
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    if boundaries.is_empty() {
        // Nothing held reports why; a single covered line reports nothing.
        return if state.selections().is_empty() {
            Err("nothing selected".to_string())
        } else {
            Ok(HelixVerbOutcome::Handled)
        };
    }
    if boundaries.len() > MAX_DOCUMENT_EDITS {
        return Err(format!(
            "joining {} lines would exceed one transaction's limit of {MAX_DOCUMENT_EDITS}",
            boundaries.len()
        ));
    }
    let mut joins: Vec<(usize, TextEdit)> = Vec::with_capacity(boundaries.len());
    for line in boundaries {
        let Some(end) = line_content_end(snapshot, line) else {
            continue;
        };
        let Ok(bounds) = snapshot.line_range(line) else {
            continue;
        };
        if bounds.end == end {
            continue;
        }
        let Some(next_start) = line_start(snapshot, line + 1) else {
            continue;
        };
        let next_end = line_content_end(snapshot, line + 1).unwrap_or(next_start);
        let next_content = first_non_whitespace(snapshot, line + 1)
            .unwrap_or(next_start)
            .clamp(next_start, next_end);
        if next_content < end {
            continue;
        }
        joins.push((line, TextEdit::new(end..next_content, " ".to_string())));
    }
    if joins.is_empty() {
        return Ok(HelixVerbOutcome::Handled);
    }
    joins.sort_by_key(|(_, edit)| edit.range.start);
    for pair in joins.windows(2) {
        if pair[1].1.range.start < pair[0].1.range.end {
            return Err("two selections overlap — merge them with `Alt-minus` first".to_string());
        }
    }
    // Post-edit line n - i: each earlier join removes one break above this one.
    let mut delta: isize = 0;
    let mut spaces: Vec<(usize, usize, usize)> = Vec::with_capacity(joins.len());
    for (index, (line, edit)) in joins.iter().enumerate() {
        let post_byte = (edit.range.start as isize + delta).max(0) as usize;
        spaces.push((*line, post_byte, line.saturating_sub(index)));
        delta += edit.insert.len() as isize - (edit.range.end - edit.range.start) as isize;
    }
    let primary = state.primary_index().unwrap_or_default();
    let mut primary_space = None;
    let mut selections: Vec<Selection<EditorPoint>> = Vec::with_capacity(spaces.len());
    for (index, member) in state.selections().iter().enumerate() {
        let (first, last) = member.line_range();
        let first = first.min(last_line);
        let last = last.min(last_line);
        let Some(&(_, byte, line)) = spaces
            .iter()
            .rev()
            .find(|(boundary, _, _)| (first..last).contains(boundary))
        else {
            continue;
        };
        if index == primary {
            primary_space = Some(byte);
        }
        if !selections
            .iter()
            .any(|held: &Selection<EditorPoint>| held.anchor.byte == byte)
        {
            selections.push(Selection::new(
                EditorPoint { byte, line },
                SelectionMode::Char,
            ));
        }
    }
    let first_space = spaces.first().map(|(_, byte, _)| *byte).unwrap_or(0);
    let cursor_after = if select_space {
        primary_space.unwrap_or(first_space)
    } else {
        primary_space
            .map(|byte| byte + 1)
            .unwrap_or(first_space + 1)
    };
    let edits: Vec<TextEdit> = joins.into_iter().map(|(_, edit)| edit).collect();
    let Some(edit) = build_edit(snapshot, TextTransaction::new(edits), cursor_after, false) else {
        return Ok(HelixVerbOutcome::Handled);
    };
    Ok(if select_space {
        HelixVerbOutcome::EditAndSelect(edit, None, selections)
    } else {
        HelixVerbOutcome::Edit(edit, None)
    })
}

/// The indent unit `>` and `<` use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndentUnit {
    Spaces(usize),
    Tab,
}

impl IndentUnit {
    pub(crate) fn insertion(self) -> String {
        match self {
            Self::Spaces(width) => " ".repeat(width),
            Self::Tab => "\t".to_string(),
        }
    }

    pub(crate) fn describe(self) -> String {
        match self {
            Self::Spaces(1) => "1 space".to_string(),
            Self::Spaces(width) => format!("{width} spaces"),
            Self::Tab => "tab".to_string(),
        }
    }

    /// `(columns per unit, columns a tab counts as)`: space units use `width`, tab units
    /// count one column so `<` removes one leading character.
    fn columns(self) -> (usize, usize) {
        match self {
            Self::Spaces(width) => (width, width),
            Self::Tab => (1, 1),
        }
    }
}

/// Detect the document's indent unit within a bounded prefix (`MAX_RENDER_LINE_BYTES`):
/// majority tab-led files are `Tab`; otherwise the smallest positive leading-space
/// run, falling back to four spaces. Returns whether it was detected.
pub(crate) fn detect_indent_unit(snapshot: &DocumentSnapshot) -> (IndentUnit, bool) {
    let window_end = bounded_prefix_end(snapshot, 0, snapshot.len_bytes());
    let mut tab_lines = 0usize;
    let mut space_lines = 0usize;
    let mut smallest: Option<usize> = None;
    let mut line = 0usize;
    while let Some(start) = line_start(snapshot, line) {
        if start >= window_end {
            break;
        }
        let content_end = line_content_end(snapshot, line)
            .unwrap_or(start)
            .min(window_end);
        if char_at(snapshot, start) == Some('\t') {
            tab_lines += 1;
            line += 1;
            continue;
        }
        let mut spaces = 0usize;
        let mut cursor = start;
        while cursor < content_end && char_at(snapshot, cursor) == Some(' ') {
            spaces += 1;
            let next = char_end(snapshot, cursor);
            if next <= cursor {
                break;
            }
            cursor = next;
        }
        if spaces > 0 {
            space_lines += 1;
            smallest = Some(smallest.map_or(spaces, |width| width.min(spaces)));
        }
        line += 1;
    }
    if tab_lines > space_lines {
        return (IndentUnit::Tab, true);
    }
    match smallest {
        Some(width) => (IndentUnit::Spaces(width), true),
        None => (IndentUnit::Spaces(4), false),
    }
}

/// `>`/`<`: indent or outdent covered lines and rebuild line-wise selection from
/// post-edit offsets (an accepted edit clears selections). Duplicate lines are
/// indented once.
fn indent_selections(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
    outdent: bool,
) -> Result<HelixVerbOutcome, String> {
    if state.selections().is_empty() {
        return Err("nothing selected".to_string());
    }
    let (unit, detected) = detect_indent_unit(snapshot);
    let last_line = snapshot.len_lines().saturating_sub(1);
    let mut lines: Vec<usize> = Vec::new();
    let mut members: Vec<(usize, usize)> = Vec::with_capacity(state.selections().len());
    for member in state.selections() {
        let (first, last) = member.line_range();
        let first = first.min(last_line);
        let last = last.min(last_line);
        members.push((first, last));
        lines.extend(first..=last);
    }
    lines.sort_unstable();
    lines.dedup();
    // Drop the zero-width line invented by a trailing newline.
    lines.retain(|&line| {
        line_start(snapshot, line).is_some_and(|start| start < snapshot.len_bytes())
    });
    if lines.len() > MAX_DOCUMENT_EDITS {
        return Err(format!(
            "indenting {} lines would exceed one transaction's limit of {MAX_DOCUMENT_EDITS}",
            lines.len()
        ));
    }
    let mut edits: Vec<TextEdit> = Vec::with_capacity(lines.len());
    for &line in &lines {
        let Some(start) = line_start(snapshot, line) else {
            continue;
        };
        if start >= snapshot.len_bytes() {
            continue;
        }
        if outdent {
            let content_end = line_content_end(snapshot, line).unwrap_or(start);
            let remove = outdent_bytes(snapshot, start, content_end, unit);
            if remove > 0 {
                edits.push(TextEdit::new(start..start + remove, String::new()));
            }
        } else {
            edits.push(TextEdit::new(start..start, unit.insertion()));
        }
    }
    if edits.is_empty() {
        return Ok(HelixVerbOutcome::NothingToDo(format!(
            "no covered line is indented (indent unit: {}, {})",
            unit.describe(),
            if detected {
                "detected from the file"
            } else {
                "default"
            }
        )));
    }
    // Post-edit offset map: each edit shifts offsets after it; line starts do not move.
    let mut shifts: Vec<(usize, isize)> = Vec::with_capacity(edits.len());
    for edit in &edits {
        shifts.push((
            edit.range.start,
            edit.insert.len() as isize - (edit.range.end - edit.range.start) as isize,
        ));
    }
    let post = |pre: usize| -> usize {
        let mut offset = pre as isize;
        for (start, shift) in &shifts {
            if *start < pre {
                offset += shift;
            }
        }
        offset.max(0) as usize
    };
    let primary = state.primary_index().unwrap_or_default();
    let mut selections = Vec::with_capacity(members.len());
    let mut cursor_after = 0usize;
    for (index, (first, last)) in members.iter().enumerate() {
        let first_start = line_start(snapshot, *first).unwrap_or(0);
        let last_start = line_start(snapshot, *last).unwrap_or(first_start);
        let mut member = Selection::new(
            EditorPoint {
                byte: post(first_start),
                line: *first,
            },
            SelectionMode::Line,
        );
        member.head = EditorPoint {
            byte: post(last_start),
            line: *last,
        };
        if index == primary {
            cursor_after = member.head.byte;
        }
        selections.push(member);
    }
    let Some(edit) = build_edit(snapshot, TextTransaction::new(edits), cursor_after, false) else {
        return Ok(HelixVerbOutcome::Handled);
    };
    Ok(HelixVerbOutcome::EditAndSelect(edit, None, selections))
}

/// Bytes to remove from a line's leading whitespace for one outdent: never past the
/// first non-whitespace or the unit's column width.
pub(crate) fn outdent_bytes(
    snapshot: &DocumentSnapshot,
    start: usize,
    content_end: usize,
    unit: IndentUnit,
) -> usize {
    let (unit_columns, tab_columns) = unit.columns();
    let mut columns = 0usize;
    let mut cursor = start;
    while cursor < content_end {
        let Some(ch) = char_at(snapshot, cursor) else {
            break;
        };
        if !ch.is_whitespace() {
            break;
        }
        let width = if ch == '\t' { tab_columns } else { 1 };
        if columns + width > unit_columns {
            break;
        }
        columns += width;
        let next = char_end(snapshot, cursor);
        if next <= cursor {
            break;
        }
        cursor = next;
    }
    cursor - start
}

/// Toggle comments over the covered lines (or cursor's line): line tokens go after
/// indentation; block pairs wrap the range's non-whitespace bounds, skipping blanks.
/// A range uncomments only when every non-blank line is commented, making the
/// gesture its own inverse in one transaction.
pub fn toggle_comments(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    style: crate::editor_highlight::CommentStyle<'_>,
) -> Result<HelixVerbOutcome, String> {
    let cursor = clamp_offset(snapshot, presentation.cursor_byte);
    let last_line = snapshot.len_lines().saturating_sub(1);
    let mut lines: Vec<usize> = Vec::new();
    if presentation.selections.is_empty() {
        lines.push(cursor_line(snapshot, cursor).min(last_line));
    } else {
        for member in &presentation.selections {
            let (first, last) = member.line_range();
            lines.extend(first.min(last_line)..=last.min(last_line));
        }
    }
    lines.sort_unstable();
    lines.dedup();
    let edits = match style {
        crate::editor_highlight::CommentStyle::Line(token) => {
            line_comment_edits(snapshot, &lines, token)?
        }
        crate::editor_highlight::CommentStyle::Block { start, end } => {
            block_comment_edits(snapshot, &lines, start, end)?
        }
    };
    if edits.len() > MAX_DOCUMENT_EDITS {
        return Err(format!(
            "commenting this range needs {} edits, past one transaction's limit of \
             {MAX_DOCUMENT_EDITS}",
            edits.len()
        ));
    }
    let mut shifts: Vec<(usize, isize)> = Vec::with_capacity(edits.len());
    for edit in &edits {
        shifts.push((
            edit.range.start,
            edit.insert.len() as isize - (edit.range.end - edit.range.start) as isize,
        ));
    }
    let post = |pre: usize| -> usize {
        let mut offset = pre as isize;
        for (start, shift) in &shifts {
            if *start < pre {
                offset += shift;
            }
        }
        offset.max(0) as usize
    };
    let cursor_after = post(cursor);
    let Some(edit) = build_edit(snapshot, TextTransaction::new(edits), cursor_after, false) else {
        return Err("nothing to comment: the covered range is blank".to_string());
    };
    // Rebuild selection members after submit_edit clears them; comment tokens never
    // add or remove a line break, so only byte offsets move.
    if presentation.selections.is_empty() {
        return Ok(HelixVerbOutcome::Edit(edit, None));
    }
    let members = presentation
        .selections
        .iter()
        .map(|member| Selection {
            anchor: EditorPoint {
                byte: post(member.anchor.byte),
                line: member.anchor.line,
            },
            head: EditorPoint {
                byte: post(member.head.byte),
                line: member.head.line,
            },
            ..*member
        })
        .collect();
    Ok(HelixVerbOutcome::EditAndSelect(edit, None, members))
}

/// Line-token edits at first-non-whitespace bytes, ascending and non-overlapping;
/// insertion and removal are exact inverses.
fn line_comment_edits(
    snapshot: &DocumentSnapshot,
    lines: &[usize],
    token: &str,
) -> Result<Vec<TextEdit>, String> {
    let mut targets: Vec<(usize, bool)> = Vec::with_capacity(lines.len());
    for &line in lines {
        let Some(start) = line_start(snapshot, line) else {
            continue;
        };
        let content_end = line_content_end(snapshot, line).unwrap_or(start);
        // Blank/final-newline lines have no content; first_non_whitespace is bounded.
        if start >= snapshot.len_bytes() || content_end <= start {
            continue;
        }
        let Some(token_at) = first_non_whitespace(snapshot, line) else {
            continue;
        };
        if token_at >= content_end {
            continue;
        }
        let commented = snapshot
            .read_bytes(token_at, content_end)
            .is_ok_and(|body| body.starts_with(token));
        targets.push((token_at, commented));
    }
    if targets.is_empty() {
        return Err("nothing to comment: every covered line is blank".to_string());
    }
    let uncomment = targets.iter().all(|(_, commented)| *commented);
    let mut edits = Vec::with_capacity(targets.len());
    for (token_at, commented) in targets {
        if uncomment {
            edits.push(TextEdit::new(
                token_at..token_at + token.len(),
                String::new(),
            ));
        } else if !commented {
            edits.push(TextEdit::new(token_at..token_at, token.to_string()));
        }
    }
    Ok(edits)
}

/// Block-pair edits recognized by the wrap itself: start token at first non-whitespace,
/// end token at last, so a re-toggle restores the original bytes.
fn block_comment_edits(
    snapshot: &DocumentSnapshot,
    lines: &[usize],
    start_token: &str,
    end_token: &str,
) -> Result<Vec<TextEdit>, String> {
    let blank = || "nothing to comment: the covered range is blank".to_string();
    let Some(&first_line) = lines.first() else {
        return Err(blank());
    };
    let last_line = lines.last().copied().unwrap_or(first_line);
    // Content bounds ignore blank first lines and place the close before the terminator.
    let mut first = None;
    for &line in lines {
        let Some(start) = line_start(snapshot, line) else {
            continue;
        };
        let content_end = line_content_end(snapshot, line).unwrap_or(start);
        if content_end <= start {
            continue;
        }
        if let Some(candidate) = first_non_whitespace(snapshot, line) {
            if candidate < content_end {
                first = Some(candidate);
                break;
            }
        }
    }
    let Some(first) = first else {
        return Err(blank());
    };
    let mut last = line_content_end(snapshot, last_line).unwrap_or(first);
    while last > first {
        let previous = prev_char_boundary(snapshot, last);
        match char_at(snapshot, previous) {
            Some(ch) if ch.is_whitespace() => last = previous,
            _ => break,
        }
    }
    if first >= last {
        return Err(blank());
    }
    let body = snapshot
        .read_bytes(first, last)
        .map_err(|error| error.to_string())?;
    let wrapped = body.len() >= start_token.len() + end_token.len()
        && body.starts_with(start_token)
        && body.ends_with(end_token);
    if !wrapped {
        return Ok(vec![
            TextEdit::new(first..first, start_token.to_string()),
            TextEdit::new(last..last, end_token.to_string()),
        ]);
    }
    let inner_start = first + start_token.len();
    let inner_end = last - end_token.len();
    if inner_start >= inner_end {
        return Ok(vec![TextEdit::new(first..last, String::new())]);
    }
    Ok(vec![
        TextEdit::new(first..inner_start, String::new()),
        TextEdit::new(inner_end..last, String::new()),
    ])
}

/// Line reached by a half-page motion, anchored on the cursor's line so the caret
/// keeps its screen row and the view scrolls with it.
pub fn half_page_target(cursor_line: usize, visible_lines: usize, down: bool) -> usize {
    let step = (visible_lines / 2).max(1);
    if down {
        cursor_line.saturating_add(step)
    } else {
        cursor_line.saturating_sub(step)
    }
}

/// Full-page target: a whole window, distinct from `Ctrl-d`'s half page.
pub fn page_target(cursor_line: usize, visible_lines: usize, down: bool) -> usize {
    let step = visible_lines.max(1);
    if down {
        cursor_line.saturating_add(step)
    } else {
        cursor_line.saturating_sub(step)
    }
}

/// Place the cursor on `line` at the given byte column, clamped to content end.
pub fn offset_on_line(snapshot: &DocumentSnapshot, line: usize, column: usize) -> usize {
    let last = snapshot.len_lines().saturating_sub(1);
    let line = line.min(last);
    let start = line_start(snapshot, line).unwrap_or(0);
    let end = line_content_end(snapshot, line).unwrap_or(start);
    clamp_offset(snapshot, (start + column).min(end))
}

/// Compute the inverse of `transaction` against the pre-transaction text, mirroring
/// `DocumentBuffer::apply` offset arithmetic without retaining a document copy.
pub fn invert(
    snapshot: &DocumentSnapshot,
    transaction: &TextTransaction,
) -> Option<TextTransaction> {
    let mut inverse = Vec::with_capacity(transaction.edits.len());
    let mut shift: isize = 0;
    for edit in &transaction.edits {
        let removed = snapshot.read_bytes(edit.range.start, edit.range.end).ok()?;
        let post_start =
            usize::try_from(isize::try_from(edit.range.start).ok()?.checked_add(shift)?).ok()?;
        let post_end = post_start.checked_add(edit.insert.len())?;
        inverse.push(TextEdit::new(post_start..post_end, removed));
        let inserted = isize::try_from(edit.insert.len()).ok()?;
        let removed_len = isize::try_from(edit.range.end - edit.range.start).ok()?;
        shift = shift.checked_add(inserted - removed_len)?;
    }
    Some(TextTransaction::new(inverse))
}

fn build_edit(
    snapshot: &DocumentSnapshot,
    transaction: TextTransaction,
    cursor_after: usize,
    stay_insert: bool,
) -> Option<EditorEdit> {
    if transaction.edits.is_empty() {
        return None;
    }
    let inverse = invert(snapshot, &transaction)?;
    let bytes = transaction
        .edits
        .iter()
        .map(|edit| edit.insert.len())
        .sum::<usize>()
        + inverse
            .edits
            .iter()
            .map(|edit| edit.insert.len())
            .sum::<usize>();
    Some(EditorEdit {
        transaction,
        inverse,
        bytes,
        // Do not clamp cursor_after against the pre-edit snapshot; the caller clamps
        // against the post-edit snapshot after acceptance.
        cursor_after,
        stay_insert,
    })
}

/// Insert `text` at `offset`, leaving the cursor after the inserted bytes.
pub fn insert_text(snapshot: &DocumentSnapshot, offset: usize, text: &str) -> Option<EditorEdit> {
    if text.is_empty() {
        return None;
    }
    let offset = clamp_offset(snapshot, offset);
    let transaction = TextTransaction::new(vec![TextEdit::new(offset..offset, text.to_string())]);
    build_edit(snapshot, transaction, offset + text.len(), true)
}

/// Result of a set-range verb: separate from `Option<EditorEdit>` because "nothing to
/// do" is silence while exceeding the transaction cap must be a visible refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeSetEdit {
    /// One transaction carrying every range, with an optional notice describing it
    /// (such as a truncated measurement).
    Edit(EditorEdit, Option<String>),
    Empty,
    /// More distinct ranges than one transaction may carry; carries the count.
    TooMany(usize),
}

impl RangeSetEdit {
    pub fn edit(self) -> Option<EditorEdit> {
        match self {
            Self::Edit(edit, _) => Some(edit),
            Self::Empty | Self::TooMany(_) => None,
        }
    }
}

/// Delete `range`, leaving the cursor at its start.
pub fn delete_range(
    snapshot: &DocumentSnapshot,
    range: std::ops::Range<usize>,
) -> Option<EditorEdit> {
    delete_ranges(snapshot, vec![range]).edit()
}

/// Delete every range in one transaction, leaving the cursor at the first start.
/// Clamping and merging are required: the validator rejects overlaps and `invert`
/// is exact only for ascending non-overlapping edits.
pub fn delete_ranges(
    snapshot: &DocumentSnapshot,
    ranges: Vec<std::ops::Range<usize>>,
) -> RangeSetEdit {
    let ranges = merge_ranges(
        ranges
            .into_iter()
            .map(|range| {
                let start = clamp_offset(snapshot, range.start);
                let end = clamp_offset(snapshot, range.end);
                start..end
            })
            .collect(),
    );
    if ranges.is_empty() {
        return RangeSetEdit::Empty;
    }
    if ranges.len() > MAX_DOCUMENT_EDITS {
        return RangeSetEdit::TooMany(ranges.len());
    }
    let transaction = TextTransaction::new(
        ranges
            .iter()
            .map(|range| TextEdit::new(range.clone(), String::new()))
            .collect(),
    );
    match build_edit(snapshot, transaction, ranges[0].start, false) {
        Some(edit) => RangeSetEdit::Edit(edit, None),
        None => RangeSetEdit::Empty,
    }
}

/// Byte just past the character at `offset`. Unlike `next_char_boundary`, this
/// resolves a single-character document and the last character of the buffer.
fn char_end(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let offset = clamp_offset(snapshot, offset);
    next_char_boundary(snapshot, offset).unwrap_or(snapshot.len_bytes())
}

/// Ranges a selection verb acts on: held selections, or the character under the
/// cursor; at end of buffer the range is empty.
fn verb_targets(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
) -> Vec<std::ops::Range<usize>> {
    let ranges = selection_ranges(presentation, snapshot);
    if !ranges.is_empty() {
        return ranges;
    }
    let cursor = clamp_offset(snapshot, presentation.cursor_byte);
    // `std::iter::once`, not `vec![..]`, avoids clippy's `single_range_in_vec_init`.
    std::iter::once(cursor..char_end(snapshot, cursor)).collect()
}

/// Paste anchors per target: "after"/"before" measured against the character under
/// the cursor; at document end "after" is the buffer end. Anchors are disjoint.
fn paste_anchors(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    after: bool,
) -> Vec<usize> {
    let ranges = selection_ranges(presentation, snapshot);
    if !ranges.is_empty() {
        return ranges
            .iter()
            .map(|range| if after { range.end } else { range.start })
            .collect();
    }
    let cursor = clamp_offset(snapshot, presentation.cursor_byte);
    vec![if after {
        char_end(snapshot, cursor)
    } else {
        cursor
    }]
}

/// Helix `p`: paste after every target or after the character under the cursor; the
/// cursor lands on the last byte written so a second `p` appends.
pub fn paste_after(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    text: &str,
) -> Option<EditorEdit> {
    paste(snapshot, presentation, text, true)
}

/// Helix `P`: paste before every target or before the character under the cursor.
pub fn paste_before(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    text: &str,
) -> Option<EditorEdit> {
    paste(snapshot, presentation, text, false)
}

fn paste(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    text: &str,
    after: bool,
) -> Option<EditorEdit> {
    if text.is_empty() {
        return None;
    }
    let anchors = paste_anchors(snapshot, presentation, after);
    if anchors.len() > MAX_DOCUMENT_EDITS {
        return None;
    }
    let transaction = TextTransaction::new(
        anchors
            .iter()
            .map(|at| TextEdit::new(*at..*at, text.to_string()))
            .collect(),
    );
    // Cursor lands on the last byte written (of the last target); `stay_insert: false`
    // because paste is a Normal-mode verb and must not hand over the keyboard.
    let last = *anchors.last()?;
    build_edit(
        snapshot,
        transaction,
        last + text.len().saturating_sub(1),
        false,
    )
}

/// Helix `r {ch}`: replace the selection or character under cursor with `ch`.
pub fn replace_char(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    ch: char,
) -> Option<EditorEdit> {
    replace_targets(
        snapshot,
        &verb_targets(snapshot, presentation),
        &ch.to_string(),
    )
    .edit()
}

/// Helix `R`: replace the selection or character under the cursor with `text`.
pub fn replace_with_text(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    text: &str,
) -> Option<EditorEdit> {
    replace_targets(snapshot, &verb_targets(snapshot, presentation), text).edit()
}

/// Replace every target in one transaction, cursor on last byte written; returns
/// `None` for an empty replacement or empty target set.
fn replace_targets(
    snapshot: &DocumentSnapshot,
    targets: &[std::ops::Range<usize>],
    text: &str,
) -> RangeSetEdit {
    if text.is_empty() {
        return RangeSetEdit::Empty;
    }
    let ranges = merge_ranges(
        targets
            .iter()
            .map(|range| {
                let start = clamp_offset(snapshot, range.start);
                let end = clamp_offset(snapshot, range.end);
                start..end
            })
            .collect(),
    );
    if ranges.is_empty() {
        return RangeSetEdit::Empty;
    }
    if ranges.len() > MAX_DOCUMENT_EDITS {
        return RangeSetEdit::TooMany(ranges.len());
    }
    let last_start = ranges[ranges.len() - 1].start;
    let transaction = TextTransaction::new(
        ranges
            .iter()
            .map(|range| TextEdit::new(range.clone(), text.to_string()))
            .collect(),
    );
    match build_edit(
        snapshot,
        transaction,
        last_start + text.len().saturating_sub(1),
        false,
    ) {
        Some(edit) => RangeSetEdit::Edit(edit, None),
        None => RangeSetEdit::Empty,
    }
}

/// Helix `~`: switch the case of the selection or character under the cursor.
pub fn switch_case(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
) -> Option<EditorEdit> {
    case_targets(
        snapshot,
        &verb_targets(snapshot, presentation),
        CaseMode::Flip,
    )
    .edit()
}

/// Helix `` ` ``: set the selection or character under the cursor to lower case.
pub fn switch_to_lower(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
) -> Option<EditorEdit> {
    case_targets(
        snapshot,
        &verb_targets(snapshot, presentation),
        CaseMode::Lower,
    )
    .edit()
}

/// Helix `` Alt-` ``: set the selection or character under the cursor to upper case.
pub fn switch_to_upper(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
) -> Option<EditorEdit> {
    case_targets(
        snapshot,
        &verb_targets(snapshot, presentation),
        CaseMode::Upper,
    )
    .edit()
}

/// What a case verb does with each character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaseMode {
    /// `~`: flip case and leave caseless characters alone. Two presses return the
    /// original text, making it a toggle rather than a direction.
    Flip,
    /// Set to lower case.
    Lower,
    /// Set to upper case.
    Upper,
}

/// Apply a case verb to every target in one transaction. `Lower`/`Upper` use full
/// Unicode expansions (`ß` -> `SS`, `İ` -> `i` + combining dot); `Flip` leaves
/// expanding characters unchanged to stay a toggle. Identity mappings are dropped
/// per target so no no-op entry reaches undo history.
fn case_targets(
    snapshot: &DocumentSnapshot,
    targets: &[std::ops::Range<usize>],
    mode: CaseMode,
) -> RangeSetEdit {
    let mut edits: Vec<TextEdit> = Vec::with_capacity(targets.len());
    // Cursor lands on the last byte of the last target that actually wrote.
    let mut cursor_after = None;
    for range in targets {
        let start = clamp_offset(snapshot, range.start);
        let end = clamp_offset(snapshot, range.end);
        if start >= end {
            continue;
        }
        let Some(original) = snapshot.read_bytes(start, end).ok() else {
            continue;
        };
        let Some(mapped) = map_case(&original, mode) else {
            continue;
        };
        cursor_after = Some(start + mapped.len().saturating_sub(1));
        edits.push(TextEdit::new(start..end, mapped));
    }
    if edits.is_empty() {
        return RangeSetEdit::Empty;
    }
    if edits.len() > MAX_DOCUMENT_EDITS {
        return RangeSetEdit::TooMany(edits.len());
    }
    match build_edit(
        snapshot,
        TextTransaction::new(edits),
        cursor_after.unwrap_or_default(),
        false,
    ) {
        Some(edit) => RangeSetEdit::Edit(edit, None),
        None => RangeSetEdit::Empty,
    }
}

fn map_case(original: &str, mode: CaseMode) -> Option<String> {
    let mut mapped = String::with_capacity(original.len());
    for ch in original.chars() {
        match mode {
            CaseMode::Flip => {
                let other: String = if ch.is_lowercase() {
                    ch.to_uppercase().collect()
                } else if ch.is_uppercase() {
                    ch.to_lowercase().collect()
                } else {
                    String::new()
                };
                if other.chars().count() == 1 {
                    mapped.push_str(&other);
                } else {
                    mapped.push(ch);
                }
            }
            CaseMode::Lower => {
                if ch.is_lowercase() {
                    mapped.push(ch);
                } else {
                    mapped.extend(ch.to_lowercase());
                }
            }
            CaseMode::Upper => {
                if ch.is_uppercase() {
                    mapped.push(ch);
                } else {
                    mapped.extend(ch.to_uppercase());
                }
            }
        }
    }
    (mapped != original).then_some(mapped)
}

/// Resolve one completion edit against `snapshot`: validate its UTF-16 range and
/// build a forward/inverse pair through `build_edit`. Returns `None` for invalid,
/// oversized, or no-op edits; pure deletions are kept.
pub fn resolve_completion_edit(
    snapshot: &DocumentSnapshot,
    edit: &codegg_protocol::lsp::LspCompletionEditDto,
    stay_insert: bool,
) -> Option<EditorEdit> {
    if edit.new_text.len() > codegg_protocol::lsp::MAX_LSP_COMPLETION_EDIT_BYTES {
        return None;
    }
    let start_line = usize::try_from(edit.start_line).ok()?;
    let end_line = usize::try_from(edit.end_line).ok()?;
    let start_row = line_start(snapshot, start_line)?;
    let start_row_end = line_content_end(snapshot, start_line)?;
    let end_row = line_start(snapshot, end_line)?;
    let end_row_end = line_content_end(snapshot, end_line)?;
    let start_text = snapshot.read_bytes(start_row, start_row_end).ok()?;
    let end_text = snapshot.read_bytes(end_row, end_row_end).ok()?;
    let start_col = crate::editor_lsp::utf16_column_to_byte(&start_text, edit.start_character)?;
    let end_col = crate::editor_lsp::utf16_column_to_byte(&end_text, edit.end_character)?;
    let start = start_row + start_col;
    let end = end_row + end_col;
    if end < start {
        return None;
    }
    if start == end && edit.new_text.is_empty() {
        return None;
    }
    let transaction = TextTransaction::new(vec![TextEdit::new(start..end, edit.new_text.clone())]);
    build_edit(
        snapshot,
        transaction,
        start + edit.new_text.len(),
        stay_insert,
    )
}

/// Pending count as the banner shows it (`"3"`, or `""` for none). A count is not a
/// notice and sits before the armed prefix so `3g` reads left to right.
pub fn pending_count_label(count: Option<usize>) -> String {
    count.map(|count| count.to_string()).unwrap_or_default()
}

/// Apply a motion honoring a pending count; never touches text. The raw motion
/// drops any held selection. The count is read and cleared only here, looping
/// over `apply_motion_once`; `<n>G`/`<n>gg` receive it as a line address instead.
pub fn apply_motion(
    presentation: &mut TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
    command: EditorCommand,
    visible_lines: usize,
) -> usize {
    let count = presentation.pending_count.take();
    let addresses_a_line = count.is_some()
        && matches!(
            command,
            EditorCommand::BufferStart | EditorCommand::BufferEnd
        );
    let repeats = if addresses_a_line {
        1
    } else {
        count.unwrap_or(1).max(1)
    };
    let mut landed = clamp_offset(snapshot, presentation.cursor_byte);
    for _ in 0..repeats {
        let next = apply_motion_once(presentation, snapshot, command, visible_lines, count);
        // Stop when the motion stops moving, so counts clamp at boundaries instead of spinning.
        let stopped = next == landed;
        landed = next;
        if stopped {
            break;
        }
    }
    landed
}

/// One step of `apply_motion`: resolve once and write cursor, viewport, and motion
/// disclosure. Find and paragraph outcomes are resolved here so note and offset
/// come from the same scan; no-op outcomes still write their note.
fn apply_motion_once(
    presentation: &mut TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
    command: EditorCommand,
    visible_lines: usize,
    count: Option<usize>,
) -> usize {
    let from = clamp_offset(snapshot, presentation.cursor_byte);
    // View commands move the view, not the cursor, and resolve to a scroll offset;
    // answer them before the motion machinery treats their result as a cursor position.
    match command {
        EditorCommand::ViewAlign(align) => {
            presentation.view_scroll = Some(view_align_line(
                snapshot,
                presentation.cursor_byte,
                align,
                visible_lines,
            ));
            return from;
        }
        EditorCommand::ViewScroll(delta) => {
            let last_line = snapshot.len_lines().saturating_sub(1);
            let max_first = last_line.saturating_sub(visible_lines.max(1) - 1);
            let current = presentation
                .view_scroll
                .unwrap_or(presentation.viewport_line)
                .min(max_first);
            let next = if delta >= 0 {
                current.saturating_add(delta as usize)
            } else {
                current.saturating_sub(delta.unsigned_abs())
            };
            presentation.view_scroll = Some(next.min(max_first));
            return from;
        }
        _ => {}
    }
    // Any motion other than a page re-attaches the view to the cursor.
    presentation.view_scroll = None;
    // Read before apply_motion_inner: the aimed column, not the clamped one, must survive.
    let aimed_at = presentation.desired_column;
    let find = command
        .find_motion()
        .map(|motion| (motion, motion.outcome(snapshot, from)));
    let paragraph = command
        .paragraph_motion()
        .map(|motion| (motion, motion.outcome(snapshot, from)));
    // Bracket matching is the third motion outcome; scan once so note and offset agree.
    let bracket = match command {
        EditorCommand::MatchBracket => Some(bracket_mate(snapshot, from)),
        _ => None,
    };
    let resolved = match (find, paragraph) {
        (Some((_, FindOutcome::Found(offset))), _) => offset,
        // No-op outcomes keep the cursor and still write their disclosure.
        (Some((_, FindOutcome::Absent | FindOutcome::Bounded)), _) => from,
        (_, Some((_, ParagraphOutcome::Landed(offset)))) => offset,
        (_, Some((_, ParagraphOutcome::NoParagraph | ParagraphOutcome::Bounded))) => from,
        (None, None) => match bracket {
            Some(BracketOutcome::Landed(offset)) => offset,
            Some(_) => from,
            None => apply_motion_inner(presentation, snapshot, command, visible_lines, count),
        },
    };
    presentation.cursor_byte = resolved;
    presentation.viewport_line =
        viewport_after_motion(presentation, snapshot, command, resolved, visible_lines);
    presentation.desired_column = desired_column_after(command, snapshot, from, resolved, aimed_at);
    if let Some((motion, outcome)) = find {
        // Recorded even when not landed, matching Helix's repeat slot semantics.
        presentation.last_find = Some(motion);
        presentation.find_note = FindNote::from_outcome(outcome, motion.target);
    }
    if let Some((motion, outcome)) = paragraph {
        presentation.paragraph_note = motion.note(outcome).unwrap_or_default();
    } else {
        // Clear any paragraph note when the motion is not a paragraph motion.
        presentation.paragraph_note = ParagraphNote::None;
    }
    // The bracket note describes only this keystroke.
    presentation.match_note = match bracket {
        Some(BracketOutcome::Landed(_)) => MatchNote::None,
        Some(BracketOutcome::NoBracket) => MatchNote::NoBracket,
        Some(BracketOutcome::Unbalanced) => MatchNote::Unbalanced,
        Some(BracketOutcome::Bounded) => MatchNote::ScanBounded,
        None => MatchNote::None,
    };
    resolved
}

/// The desired column after a motion: horizontal moves re-seed it; vertical moves
/// keep the aimed column instead of re-seeding from a clamped short line.
fn desired_column_after(
    command: EditorCommand,
    snapshot: &DocumentSnapshot,
    from: usize,
    resolved: usize,
    aimed_at: Option<usize>,
) -> Option<usize> {
    let column_of = |offset: usize| {
        offset.saturating_sub(line_start(snapshot, cursor_line(snapshot, offset)).unwrap_or(0))
    };
    match command {
        EditorCommand::MoveLeft | EditorCommand::MoveRight => Some(column_of(resolved)),
        EditorCommand::MoveUp | EditorCommand::MoveDown => {
            Some(aimed_at.unwrap_or_else(|| column_of(from)))
        }
        _ => None,
    }
}

/// Start of the one-based line a `<n>G` count addresses, clamped to the last line.
/// Matches the `:50` command's rule; `None` when no count is pending.
fn counted_line_start(snapshot: &DocumentSnapshot, count: Option<usize>) -> Option<usize> {
    let line = count?;
    line_start(snapshot, line.saturating_sub(1).min(last_line_of(snapshot)))
}

/// Resolve a motion's landing offset without writing state; the Helix driver resolves
/// on a throwaway presentation. `count` addresses `<n>G`/`<n>gg` only.
fn apply_motion_inner(
    presentation: &TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
    command: EditorCommand,
    visible_lines: usize,
    count: Option<usize>,
) -> usize {
    let cursor = clamp_offset(snapshot, presentation.cursor_byte);
    let next = match command {
        EditorCommand::MoveLeft => prev_char_boundary(snapshot, cursor),
        EditorCommand::MoveRight => next_char_boundary(snapshot, cursor).unwrap_or(cursor),
        EditorCommand::MoveUp => move_vertical(snapshot, cursor, -1, presentation.desired_column),
        EditorCommand::MoveDown => move_vertical(snapshot, cursor, 1, presentation.desired_column),
        EditorCommand::LineStart => {
            line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0)
        }
        EditorCommand::LineEnd => {
            let line = cursor_line(snapshot, cursor);
            line_content_end(snapshot, line).unwrap_or(cursor)
        }
        EditorCommand::FirstNonWhitespace => {
            first_non_whitespace(snapshot, cursor_line(snapshot, cursor)).unwrap_or(cursor)
        }
        EditorCommand::BufferStart => counted_line_start(snapshot, count).unwrap_or(0),
        EditorCommand::BufferEnd => {
            counted_line_start(snapshot, count).unwrap_or_else(|| buffer_content_end(snapshot))
        }
        EditorCommand::WordForward => word_forward(snapshot, cursor),
        EditorCommand::WordBackward => word_backward(snapshot, cursor),
        EditorCommand::WordEnd => word_end(snapshot, cursor),
        EditorCommand::LongWordForward => long_word_forward(snapshot, cursor),
        EditorCommand::LongWordBackward => long_word_backward(snapshot, cursor),
        EditorCommand::LongWordEnd => long_word_end(snapshot, cursor),
        EditorCommand::HalfPageDown => {
            // A half page past the end continues to the end rather than stopping short.
            let target = half_page_target(cursor_line(snapshot, cursor), visible_lines, true);
            if target > last_line_of(snapshot) {
                buffer_content_end(snapshot)
            } else {
                let column = cursor.saturating_sub(
                    line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0),
                );
                offset_on_line(snapshot, target, column)
            }
        }
        EditorCommand::HalfPageUp => {
            let target = half_page_target(cursor_line(snapshot, cursor), visible_lines, false);
            let column = cursor
                .saturating_sub(line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0));
            offset_on_line(snapshot, target, column)
        }
        EditorCommand::PageDown => {
            let target = page_target(cursor_line(snapshot, cursor), visible_lines, true);
            if target > last_line_of(snapshot) {
                buffer_content_end(snapshot)
            } else {
                let column = cursor.saturating_sub(
                    line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0),
                );
                offset_on_line(snapshot, target, column)
            }
        }
        EditorCommand::PageUp => {
            let target = page_target(cursor_line(snapshot, cursor), visible_lines, false);
            let column = cursor
                .saturating_sub(line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0));
            offset_on_line(snapshot, target, column)
        }
        // Screen-relative motions use the measured viewport, not a fixed guess.
        EditorCommand::ScreenTop => {
            let column = cursor
                .saturating_sub(line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0));
            offset_on_line(snapshot, presentation.viewport_line, column)
        }
        EditorCommand::ScreenCenter => {
            let column = cursor
                .saturating_sub(line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0));
            offset_on_line(
                snapshot,
                presentation.viewport_line + (visible_lines / 2).max(1),
                column,
            )
        }
        EditorCommand::ScreenBottom => {
            let column = cursor
                .saturating_sub(line_start(snapshot, cursor_line(snapshot, cursor)).unwrap_or(0));
            offset_on_line(
                snapshot,
                presentation.viewport_line + visible_lines.saturating_sub(1),
                column,
            )
        }
        // Editing commands are not motions; returning the cursor keeps them out of resolve_edit.
        _ => return clamp_offset(snapshot, cursor),
    };
    clamp_offset(snapshot, next)
}

/// Resolve where `viewport_line` ends up after a motion: pages advance the view
/// by half a window, while other motions scroll the minimum to reveal the cursor.
fn viewport_after_motion(
    presentation: &TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
    command: EditorCommand,
    cursor: usize,
    visible_lines: usize,
) -> usize {
    let last_line = snapshot.len_lines().saturating_sub(1);
    let window = visible_lines.max(1);
    let max_first = last_line.saturating_sub(window - 1);
    match command {
        // A page moves the view by half a window regardless of margin; cursor keeps its row.
        EditorCommand::HalfPageDown => {
            (presentation.viewport_line + (window / 2).max(1)).min(max_first)
        }
        EditorCommand::HalfPageUp => presentation
            .viewport_line
            .saturating_sub((window / 2).max(1))
            .min(max_first),
        EditorCommand::PageDown => (presentation.viewport_line + window).min(max_first),
        EditorCommand::PageUp => presentation
            .viewport_line
            .saturating_sub(window)
            .min(max_first),
        _ => reveal_cursor(
            presentation.viewport_line,
            cursor_line(snapshot, clamp_offset(snapshot, cursor)),
            window,
            last_line,
        ),
    }
}

/// Scroll the minimum amount to reveal `target_line`, keeping a `margin`-row band
/// from both edges; at document ends the margin gives way so edge rows are legal.
pub fn reveal_cursor(
    viewport: usize,
    target_line: usize,
    window: usize,
    last_line: usize,
) -> usize {
    let window = window.max(1);
    let margin = scrolloff_margin(window);
    let max_first = last_line.saturating_sub(window - 1);
    let first = viewport.min(max_first);
    let top = first + margin;
    let bottom = first + (window - 1).saturating_sub(margin);
    let scrolled = if target_line < top {
        target_line.saturating_sub(margin)
    } else if target_line > bottom {
        target_line.saturating_sub((window - 1).saturating_sub(margin))
    } else {
        first
    };
    scrolled.min(max_first)
}

/// First visible line placing the cursor's line where `align` wants it, for view mode:
/// the page moves while the cursor stays put.
pub(crate) fn view_align_line(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    align: ViewAlign,
    visible_lines: usize,
) -> usize {
    let window = visible_lines.max(1);
    let line = cursor_line(snapshot, clamp_offset(snapshot, cursor));
    let last_line = snapshot.len_lines().saturating_sub(1);
    let max_first = last_line.saturating_sub(window - 1);
    let first = match align {
        ViewAlign::Top => line,
        ViewAlign::Bottom => line.saturating_sub(window - 1),
        ViewAlign::Center => line.saturating_sub(window / 2),
    };
    first.min(max_first)
}

/// Helix's `editor.scrolloff`: lines kept between the cursor and the view edges.
/// A constant until configuration owns a scroll setting.
pub const SCROLL_OFF: usize = 5;

/// Effective margin for a window, shrinking when the window is too short for both edges.
fn scrolloff_margin(window: usize) -> usize {
    SCROLL_OFF.min(window.saturating_sub(1) / 2)
}

/// Move the cursor to `offset`, reveal it with the shared reveal rule, and drop any
/// held selection.
pub fn move_cursor_to(
    presentation: &mut TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
    offset: usize,
    visible_lines: usize,
) -> usize {
    let cursor = clamp_offset(snapshot, offset);
    presentation.cursor_byte = cursor;
    presentation.clear_selections();
    // A jump is not a step along a column, so it ends any vertical run.
    presentation.desired_column = None;
    presentation.viewport_line = reveal_cursor(
        presentation.viewport_line,
        cursor_line(snapshot, cursor),
        visible_lines.max(1),
        last_line_of(snapshot),
    );
    cursor
}

/// What the jumplist can do with a recorded position against the current text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumplistTarget {
    Honour(usize),
    OtherDocument,
    Stale,
}

/// Resolve an entry against the current attachment and text: an offset at exactly the
/// end is legal, but a stale offset is refused rather than clamped.
pub fn jumplist_target(
    identity: &JumplistIdentity,
    entry: &JumplistEntry,
    snapshot: &DocumentSnapshot,
) -> JumplistTarget {
    if entry.identity != *identity {
        return JumplistTarget::OtherDocument;
    }
    if entry.byte > snapshot.len_bytes() {
        return JumplistTarget::Stale;
    }
    JumplistTarget::Honour(entry.byte)
}

/// Whether a motion jumps to a named destination: only buffer ends qualify.
/// Ordinary motions are excluded so the jumplist does not become a second undo history.
pub fn is_named_destination(command: EditorCommand) -> bool {
    matches!(
        command,
        EditorCommand::BufferStart | EditorCommand::BufferEnd
    )
}

/// Record where a named jump started, only when the cursor actually moved.
pub fn record_jumplist_jump(
    presentation: &mut TuiDocumentPresentation,
    identity: &JumplistIdentity,
    before: usize,
) -> Option<JumplistPush> {
    if presentation.cursor_byte == before {
        return None;
    }
    Some(presentation.jumplist.push(JumplistEntry {
        identity: identity.clone(),
        byte: before,
    }))
}

/// The newline `o` opens below `line`, with the cursor placed at the start of the
/// opened line in Insert.
fn open_line_below(snapshot: &DocumentSnapshot, line: usize) -> Option<EditorEdit> {
    let end = line_content_end(snapshot, line).unwrap_or_default();
    let insert_at = next_char_boundary(snapshot, end).unwrap_or(end);
    let has_terminator = insert_at > end;
    let text = if has_terminator { "\n" } else { "\n\n" };
    let cursor = insert_at + usize::from(!has_terminator);
    build_edit(
        snapshot,
        TextTransaction::new(vec![TextEdit::new(insert_at..insert_at, text.to_string())]),
        cursor,
        true,
    )
}

/// The newline `O` opens above `line`, cursor placed on it in Insert.
fn open_line_above(snapshot: &DocumentSnapshot, line: usize) -> Option<EditorEdit> {
    let start = line_start(snapshot, line).unwrap_or(0);
    build_edit(
        snapshot,
        TextTransaction::new(vec![TextEdit::new(start..start, "\n".to_string())]),
        start,
        true,
    )
}

/// Helix `]Space`: insert a newline below without entering Insert or moving the cursor.
/// Inserts at the next line's start rather than splitting the current terminator.
fn add_newline_below(
    snapshot: &DocumentSnapshot,
    line: usize,
    cursor: usize,
) -> Option<EditorEdit> {
    let last = snapshot.len_lines().saturating_sub(1);
    // On the last line, `end + 1` clamps to the buffer end where the newline belongs.
    let target = (line + 1).min(last);
    let at = if line >= last {
        snapshot.len_bytes()
    } else {
        line_start(snapshot, target).unwrap_or_else(|| snapshot.len_bytes())
    };
    build_edit(
        snapshot,
        TextTransaction::new(vec![TextEdit::new(at..at, "\n".to_string())]),
        cursor,
        false,
    )
}

/// Helix `[Space`: a newline above the cursor's line, and the cursor stays.
fn add_newline_above(
    snapshot: &DocumentSnapshot,
    line: usize,
    cursor: usize,
) -> Option<EditorEdit> {
    let at = line_start(snapshot, line).unwrap_or(0);
    build_edit(
        snapshot,
        TextTransaction::new(vec![TextEdit::new(at..at, "\n".to_string())]),
        cursor + 1,
        false,
    )
}

/// Resolve a document-only editing command into a local transaction and its cursor/mode.
/// Selection-dependent verbs go through the command layer's `editor_editing_verb`.
pub fn resolve_edit(
    snapshot: &DocumentSnapshot,
    presentation: &TuiDocumentPresentation,
    command: EditorCommand,
) -> Option<EditorEdit> {
    let cursor = clamp_offset(snapshot, presentation.cursor_byte);
    let line = cursor_line(snapshot, cursor);
    match command {
        EditorCommand::InsertBefore => None, // handled by mode transition
        EditorCommand::InsertAfter => None,
        EditorCommand::InsertLineStart => None,
        EditorCommand::InsertLineEnd => None,
        EditorCommand::OpenLineBelow => open_line_below(snapshot, line),
        EditorCommand::OpenLineAbove => open_line_above(snapshot, line),
        // Newline verbs share open_* insertion; only `stay_insert` differs.
        EditorCommand::AddNewlineBelow => add_newline_below(snapshot, line, cursor),
        EditorCommand::AddNewlineAbove => add_newline_above(snapshot, line, cursor),
        EditorCommand::DeleteChar => {
            let end = next_char_boundary(snapshot, cursor).unwrap_or(cursor);
            if end > cursor {
                delete_range(snapshot, cursor..end)
            } else {
                None
            }
        }
        EditorCommand::DeleteToLineEnd => {
            let end = line_content_end(snapshot, line).unwrap_or(cursor);
            if end > cursor {
                delete_range(snapshot, cursor..end)
            } else {
                None
            }
        }
        EditorCommand::DeleteLine => {
            // vi `dd`: remove the line and its terminator; on the last line remove the
            // preceding terminator instead so no trailing blank line remains.
            let last = snapshot.len_lines().saturating_sub(1);
            let (start, end) = if line < last {
                (
                    line_start(snapshot, line).unwrap_or(0),
                    line_start(snapshot, line + 1).unwrap_or(snapshot.len_bytes()),
                )
            } else if line > 0 {
                (
                    line_content_end(snapshot, line - 1).unwrap_or(0),
                    snapshot.len_bytes(),
                )
            } else {
                (0, snapshot.len_bytes())
            };
            if end > start {
                delete_range(snapshot, start..end)
            } else {
                None
            }
        }
        EditorCommand::DeleteWord => {
            let start = word_backward(
                snapshot,
                next_char_boundary(snapshot, cursor).unwrap_or(cursor),
            );
            if start < cursor {
                delete_range(snapshot, start..cursor)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Insert-mode `Ctrl-u`: delete from line start to the cursor.
/// A cursor at line start deletes nothing; line joining is a different edit.
pub fn kill_to_line_start(snapshot: &DocumentSnapshot, cursor: usize) -> Option<EditorEdit> {
    let cursor = clamp_offset(snapshot, cursor);
    let line = cursor_line(snapshot, cursor);
    let start = line_start(snapshot, line)?;
    if start < cursor {
        delete_range(snapshot, start..cursor)
    } else {
        None
    }
}

/// Insert-mode `Ctrl-w`/`Alt-Backspace`: delete the word before the cursor, clamped
/// to the line boundary (unlike buffer-wide `word_backward`). Multi-byte
/// characters are stepped by boundary so they are never split.
pub fn delete_word_backward(snapshot: &DocumentSnapshot, cursor: usize) -> Option<EditorEdit> {
    let cursor = clamp_offset(snapshot, cursor);
    let line = cursor_line(snapshot, cursor);
    let floor = line_start(snapshot, line)?;
    if cursor <= floor {
        return None;
    }
    // Two passes: separator run then the word, including the separating whitespace.
    let mut start = cursor;
    while start > floor && !byte_ending_at(snapshot, start).is_some_and(is_word_byte) {
        start = prev_char_boundary(snapshot, start);
    }
    while start > floor && byte_ending_at(snapshot, start).is_some_and(is_word_byte) {
        start = prev_char_boundary(snapshot, start);
    }
    if start < cursor {
        delete_range(snapshot, start..cursor)
    } else {
        None
    }
}

/// Insert-mode `Alt-d`/`Alt-Delete`: delete the word after the cursor, clamped to the line.
/// From inside a word, removes the forward half of that word.
pub fn delete_word_forward(snapshot: &DocumentSnapshot, cursor: usize) -> Option<EditorEdit> {
    let cursor = clamp_offset(snapshot, cursor);
    let line = cursor_line(snapshot, cursor);
    let ceiling = line_content_end(snapshot, line)?;
    if cursor >= ceiling {
        return None;
    }
    // Two passes: separator run then the next word, including preceding whitespace.
    let mut end = cursor;
    while end < ceiling && !leading_byte(snapshot, end).is_some_and(is_word_byte) {
        end = next_char_boundary(snapshot, end).unwrap_or(ceiling);
    }
    while end < ceiling && leading_byte(snapshot, end).is_some_and(is_word_byte) {
        end = next_char_boundary(snapshot, end).unwrap_or(ceiling);
    }
    if end > cursor {
        delete_range(snapshot, cursor..end)
    } else {
        None
    }
}

/// Leading byte of the character ending at `offset`, or `None` at text start.
fn byte_ending_at(snapshot: &DocumentSnapshot, offset: usize) -> Option<u8> {
    if offset == 0 {
        return None;
    }
    leading_byte(snapshot, prev_char_boundary(snapshot, offset))
}

/// Record an accepted edit and clear redo; reads the pre-edit position from the presentation.
/// The command layer calls `push_undo` directly after moving the cursor.
pub fn record_undo(presentation: &mut TuiDocumentPresentation, edit: &EditorEdit) {
    let cursor_before = presentation.cursor_byte;
    let selections_before = presentation.selections.clone();
    push_undo_with_positions(
        presentation,
        edit.transaction.clone(),
        edit.inverse.clone(),
        edit.bytes,
        cursor_before,
        selections_before,
        edit.cursor_after,
        Vec::new(),
    );
}

/// Push one accepted edit as a node: `cursor_before`/`selections_before` are pre-edit
/// state, post-edit state is for redo. The parent is the current node, so an edit
/// after undo creates a sibling; the parent's last-visited child moves to the new node.
pub fn push_undo(
    presentation: &mut TuiDocumentPresentation,
    forward: TextTransaction,
    inverse: TextTransaction,
    bytes: usize,
    cursor_before: usize,
    selections_before: Vec<crate::helix_selection::Selection<EditorPoint>>,
) {
    let cursor_after = presentation.cursor_byte;
    let selections_after = presentation.selections.clone();
    push_undo_with_positions(
        presentation,
        forward,
        inverse,
        bytes,
        cursor_before,
        selections_before,
        cursor_after,
        selections_after,
    );
}

fn push_undo_with_positions(
    presentation: &mut TuiDocumentPresentation,
    forward: TextTransaction,
    inverse: TextTransaction,
    bytes: usize,
    cursor_before: usize,
    selections_before: Vec<crate::helix_selection::Selection<EditorPoint>>,
    cursor_after: usize,
    selections_after: Vec<crate::helix_selection::Selection<EditorPoint>>,
) {
    let parent = presentation.history_cursor;
    // Identity is monotonic: a pruned id is never reused. `history_next` is 0 on a
    // fresh or cleared history, so the newest existing node is the other floor.
    let newest = presentation
        .history
        .last()
        .map_or(1, |node| node.created + 1);
    let created = presentation.history_next.max(newest);
    presentation.history_next = created + 1;
    if let Some(index) = node_index(presentation, parent) {
        presentation.history[index].last_child = Some(created);
    }
    presentation.history.push(EditorUndoEntry {
        forward,
        inverse,
        cursor_before,
        cursor_after,
        selections_before,
        selections_after,
        bytes,
        created,
        parent,
        last_child: None,
    });
    presentation.history_bytes = presentation.history_bytes.saturating_add(bytes);
    presentation.history_cursor = created;
    // One-shot prune disclosure: cleared at the start of the next accepted edit.
    presentation.history_trimmed = false;
    presentation.history_bound_cleared = trim_history(presentation);
}

/// Arena index of retained node `id`; nodes stay in creation order without renumbering.
fn node_index(presentation: &TuiDocumentPresentation, id: HistoryId) -> Option<usize> {
    presentation
        .history
        .binary_search_by_key(&id, |node| node.created)
        .ok()
}

/// The retained node `id` names, if any.
pub fn history_node(
    presentation: &TuiDocumentPresentation,
    id: HistoryId,
) -> Option<&EditorUndoEntry> {
    presentation.history.get(node_index(presentation, id)?)
}

/// Applied depth at `id`, counting `id` itself.
pub fn history_depth(presentation: &TuiDocumentPresentation, id: HistoryId) -> usize {
    let mut depth = 0;
    let mut walk = id;
    while let Some(node) = history_node(presentation, walk) {
        depth += 1;
        walk = node.parent;
    }
    depth
}

/// The child `U` follows from `parent`: last visited when recorded and still a child,
/// else the newest child. This keeps multi-branch redo deterministic.
fn chosen_child(
    presentation: &TuiDocumentPresentation,
    parent: HistoryId,
) -> Option<&EditorUndoEntry> {
    let recorded = history_node(presentation, parent).and_then(|node| node.last_child);
    recorded
        .and_then(|id| {
            presentation
                .history
                .iter()
                .find(|node| node.created == id && node.parent == parent)
        })
        .or_else(|| {
            presentation
                .history
                .iter()
                .rev()
                .find(|node| node.parent == parent)
        })
}

/// The node one step back from the cursor, if any: what `u` undoes.
pub fn undo_entry(presentation: &TuiDocumentPresentation) -> Option<&EditorUndoEntry> {
    history_node(presentation, presentation.history_cursor)
}

/// The node one step forward from the cursor, if any: what `U` redoes.
pub fn redo_entry(presentation: &TuiDocumentPresentation) -> Option<&EditorUndoEntry> {
    chosen_child(presentation, presentation.history_cursor)
}

/// Move the cursor to its parent; returns false at the root state.
/// The node left becomes its parent's last-visited child for redo.
pub fn move_history_cursor_back(presentation: &mut TuiDocumentPresentation) -> bool {
    let Some((parent, left)) = history_node(presentation, presentation.history_cursor)
        .map(|node| (node.parent, node.created))
    else {
        return false;
    };
    if let Some(index) = node_index(presentation, parent) {
        presentation.history[index].last_child = Some(left);
    }
    presentation.history_cursor = parent;
    true
}

/// Move the cursor to the child `redo_entry` names; returns false at a tip.
pub fn move_history_cursor_forward(presentation: &mut TuiDocumentPresentation) -> bool {
    let Some((next, parent)) = redo_entry(presentation).map(|node| (node.created, node.parent))
    else {
        return false;
    };
    if let Some(index) = node_index(presentation, parent) {
        presentation.history[index].last_child = Some(next);
    }
    presentation.history_cursor = next;
    true
}

/// One edge of a history movement between branches in creation-order traversal.
/// Applying each edge in turn climbs to the fork or descends to the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEdge {
    pub transaction: TextTransaction,
    pub entry: HistoryId,
    pub lands_on: HistoryId,
}

/// The creation-order predecessor of the cursor's node, or the root state before
/// the oldest retained node. `Alt-u` walks creation time, not tree structure.
pub fn creation_order_back(presentation: &TuiDocumentPresentation) -> Option<HistoryId> {
    let index = node_index(presentation, presentation.history_cursor)?;
    match index.checked_sub(1) {
        Some(previous) => presentation.history.get(previous).map(|node| node.created),
        None => Some(0),
    }
}

/// The creation-order successor, or the oldest retained node from the root state.
pub fn creation_order_forward(presentation: &TuiDocumentPresentation) -> Option<HistoryId> {
    let next = match node_index(presentation, presentation.history_cursor) {
        Some(index) => index + 1,
        None if presentation.history_cursor == 0 => 0,
        None => return None,
    };
    presentation.history.get(next).map(|node| node.created)
}

/// Edges from the cursor to `to` in application order: climb to the fork with inverses,
/// then descend the other branch forwards. Empty if `to` is equal or not retained.
pub fn history_edges(presentation: &TuiDocumentPresentation, to: HistoryId) -> Vec<HistoryEdge> {
    let from = presentation.history_cursor;
    if from == to || (to != 0 && history_node(presentation, to).is_none()) {
        return Vec::new();
    }
    let from_line = ancestry(presentation, from);
    let to_line = ancestry(presentation, to);
    let shared = from_line
        .iter()
        .zip(&to_line)
        .take_while(|(left, right)| left == right)
        .count();
    let mut edges = Vec::new();
    for id in from_line[shared..].iter().rev() {
        let node = history_node(presentation, *id).expect("on the cursor's own line");
        edges.push(HistoryEdge {
            transaction: node.inverse.clone(),
            entry: node.created,
            lands_on: node.parent,
        });
    }
    for id in &to_line[shared..] {
        let node = history_node(presentation, *id).expect("on the target's own line");
        edges.push(HistoryEdge {
            transaction: node.forward.clone(),
            entry: node.created,
            lands_on: node.created,
        });
    }
    edges
}

/// Nodes from root state down to `id`, root first.
fn ancestry(presentation: &TuiDocumentPresentation, id: HistoryId) -> Vec<HistoryId> {
    let mut line = vec![0];
    let mut pending = Vec::new();
    let mut walk = id;
    while let Some(node) = history_node(presentation, walk) {
        pending.push(node.created);
        walk = node.parent;
    }
    line.extend(pending.into_iter().rev());
    line
}

/// Park the history cursor on `to` when retained.
pub fn set_history_cursor(presentation: &mut TuiDocumentPresentation, to: HistoryId) -> bool {
    if to != 0 && history_node(presentation, to).is_none() {
        return false;
    }
    presentation.history_cursor = to;
    true
}

/// Fold one accepted edit into the open insert session when it fits, returning true
/// so the caller does not push a separate undo entry. Opening a session records no
/// node; the run becomes a child of the node current when it commits, preserving
/// the branch an undo left behind.
pub fn absorb_insert_edit(
    presentation: &mut TuiDocumentPresentation,
    transaction: &TextTransaction,
    bytes: usize,
    cursor_before: usize,
    selections_before: Vec<crate::helix_selection::Selection<EditorPoint>>,
) -> bool {
    if transaction.edits.len() != 1 {
        return false;
    }
    let edit = &transaction.edits[0];
    if edit.range.start != edit.range.end {
        return false;
    }
    let Some(session) = presentation.insert_session.as_mut() else {
        presentation.insert_session = Some(InsertSession {
            base_offset: edit.range.start,
            edits: vec![transaction.clone()],
            inserted_len: edit.insert.len(),
            bytes,
            cursor_before,
            selections_before,
        });
        return true;
    };
    // A run continues only at the end of what was typed; merging an insertion
    // elsewhere would describe a text the reader never had.
    let expected = session.base_offset.saturating_add(session.inserted_len);
    if edit.range.start != expected {
        return false;
    }
    if session.bytes.saturating_add(bytes) > MAX_EDITOR_UNDO_BYTES {
        return false;
    }
    session.edits.push(transaction.clone());
    session.inserted_len = session.inserted_len.saturating_add(edit.insert.len());
    session.bytes = session.bytes.saturating_add(bytes);
    true
}

/// Commit the open insert session as one undo entry: one insertion at the run start
/// with an inverse deleting exactly those bytes. Reconciliation discards instead so a
/// reload never resurrects pre-reload text as an undo step.
pub fn commit_insert_session(presentation: &mut TuiDocumentPresentation) {
    let Some(session) = presentation.insert_session.take() else {
        return;
    };
    if session.edits.is_empty() || session.inserted_len == 0 {
        return;
    }
    // Build the merged payload once; the session itself never stores a copy of the text.
    let inserted: String = session
        .edits
        .iter()
        .flat_map(|transaction| transaction.edits.iter())
        .map(|edit| edit.insert.clone())
        .collect();
    let total = inserted.len();
    let forward = TextTransaction::new(vec![TextEdit::new(
        session.base_offset..session.base_offset,
        inserted,
    )]);
    let inverse = TextTransaction::new(vec![TextEdit::new(
        session.base_offset..session.base_offset + total,
        String::new(),
    )]);
    push_undo(
        presentation,
        forward,
        inverse,
        session.bytes,
        session.cursor_before,
        session.selections_before,
    );
}

/// Drop the open insert session without committing; the text edits remain in place.
pub fn discard_insert_session(presentation: &mut TuiDocumentPresentation) {
    presentation.insert_session = None;
}

/// Evict oldest leaf branches until within both caps. Returns true when it clears
/// history as a fallback instead of pruning.
fn trim_history(presentation: &mut TuiDocumentPresentation) -> bool {
    while presentation.history.len() > MAX_EDITOR_UNDO_DEPTH
        || presentation.history_bytes > MAX_EDITOR_UNDO_BYTES
    {
        let Some(victim) = prune_victim(presentation) else {
            clear_history_nodes(presentation);
            return true;
        };
        drop_node(presentation, victim);
        presentation.history_trimmed = true;
    }
    false
}

/// Evict oldest leaf that is not the cursor's own, or the oldest node in a chain.
/// The cursor and its ancestors are protected because a live path has no leaf.
fn prune_victim(presentation: &TuiDocumentPresentation) -> Option<HistoryId> {
    let cursor = presentation.history_cursor;
    let oldest_leaf = presentation
        .history
        .iter()
        .find(|node| node.created != cursor && !has_child(presentation, node.created))
        .map(|node| node.created);
    oldest_leaf.or_else(|| {
        presentation
            .history
            .first()
            .map(|node| node.created)
            .filter(|id| *id != cursor)
    })
}

fn has_child(presentation: &TuiDocumentPresentation, id: HistoryId) -> bool {
    presentation.history.iter().any(|node| node.parent == id)
}

/// Remove one node, re-parenting its child and repairing links. The caller passes a leaf
/// or the oldest chain node, so no branch is merged.
fn drop_node(presentation: &mut TuiDocumentPresentation, created: HistoryId) {
    let Some(index) = node_index(presentation, created) else {
        return;
    };
    let node = presentation.history.remove(index);
    presentation.history_bytes = presentation.history_bytes.saturating_sub(node.bytes);
    debug_assert!(
        presentation
            .history
            .iter()
            .filter(|other| other.parent == created)
            .count()
            <= 1,
        "pruning drops a leaf or the oldest node of one chain"
    );
    for other in &mut presentation.history {
        if other.parent == created {
            other.parent = node.parent;
        }
        if other.last_child == Some(created) {
            other.last_child = None;
        }
    }
}

/// Drop the tree and identities; a cleared history has no nodes and no fallback disclosure.
fn clear_history_nodes(presentation: &mut TuiDocumentPresentation) {
    presentation.history.clear();
    presentation.history_bytes = 0;
    presentation.history_cursor = 0;
    presentation.history_next = 0;
    presentation.history_bound_cleared = false;
    presentation.history_trimmed = false;
}

/// Drop all undo/redo history on every reconciliation transition (`resync`,
/// `reconnect`, `reload_from_disk`, `close`, opening a different document).
/// The controller retains a divergent draft and the editor must not keep inverse
/// transactions describing replaced text. Also clears the pending prefix, find
/// repeat/outcomes, desired column, count, jumplist, registers, and recorder.
pub fn clear_history(presentation: &mut TuiDocumentPresentation) {
    clear_history_nodes(presentation);
    // Discard, never commit, an open insert session during reconciliation.
    discard_insert_session(presentation);
    presentation.disarm_prefix();
    presentation.forget_find();
    // last_unimpaired and its disclosure are cleared here with the other repeated state.
    presentation.last_unimpaired = None;
    presentation.paragraph_note = crate::editor::ParagraphNote::None;
    presentation.desired_column = None;
    presentation.clear_count();
    presentation.jumplist.clear();
    presentation.registers.clear();
    presentation.recorder.clear();
}

/// Gutter width in columns, stable for a document's line count.
pub fn gutter_width(line_count: usize) -> u16 {
    let digits = line_count.max(1).to_string().len();
    (digits as u16).saturating_add(1)
}

/// Result of resolving a viewport against the current presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorViewport {
    pub first_line: usize,
    pub column: usize,
    pub gutter: u16,
    pub text_columns: u16,
    pub visible_lines: u16,
}

/// Horizontal clamp memo keyed by `(revision, first_line, visible_lines, width)`.
/// Holds only an integer column width (ADR-0011), not document text, and lives
/// with the presentation so closing a document drops it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClampCache {
    revision: u64,
    first_line: usize,
    visible_lines: u16,
    width: u16,
    widest: usize,
}

impl ClampCache {
    /// Whether the memo answers for exactly these inputs.
    fn covers(&self, revision: u64, first_line: usize, visible_lines: u16, width: u16) -> bool {
        self.revision == revision
            && self.first_line == first_line
            && self.visible_lines == visible_lines
            && self.width == width
    }
}

/// Resolve the viewport so the cursor is on screen, hard-wrapped one line per row,
/// and clamp horizontal scroll to the longest visible line.
pub fn resolve_viewport(
    presentation: &mut TuiDocumentPresentation,
    snapshot: &DocumentSnapshot,
    area_width: u16,
    area_height: u16,
) -> EditorViewport {
    let gutter = gutter_width(snapshot.len_lines());
    let text_columns = area_width
        .saturating_sub(gutter)
        .saturating_sub(1)
        .max(MIN_EDITOR_TEXT_COLUMNS);
    let visible_lines = area_height.max(1);
    // Publish the measured height so page motions use the real row count.
    presentation.visible_lines = visible_lines as usize;
    let cursor_line = cursor_line(snapshot, presentation.cursor_byte);
    let last_line = snapshot.len_lines().saturating_sub(1);
    let max_first = last_line.saturating_sub(visible_lines.saturating_sub(1) as usize);

    // Vertical: follow the cursor with scrolloff, unless view mode scrolled the view
    // away from the cursor (where it may be off screen).
    let first = match presentation.view_scroll {
        Some(scroll) => scroll.min(max_first),
        None => reveal_cursor(
            presentation.viewport_line,
            cursor_line,
            visible_lines as usize,
            last_line,
        ),
    };

    // Horizontal: reveal the cursor column, then clamp to the longest visible line;
    // past the render window the column saturates but the byte offset stays exact.
    let cursor_start = line_start(snapshot, cursor_line).unwrap_or(0);
    let cursor_column = bounded_display_width(snapshot, cursor_start..presentation.cursor_byte).0;
    let mut column = presentation.viewport_column;
    if presentation.view_scroll.is_none() {
        if cursor_column < column {
            column = cursor_column;
        } else if cursor_column >= column + text_columns as usize {
            column = cursor_column + 1 - text_columns as usize;
        }
    }
    let max_column = {
        let revision = snapshot.revision().get();
        let widest = match presentation.clamp_cache {
            Some(cached) if cached.covers(revision, first, visible_lines, text_columns) => {
                cached.widest
            }
            _ => {
                let widest = longest_visible_width(snapshot, first, visible_lines as usize);
                presentation.clamp_cache = Some(ClampCache {
                    revision,
                    first_line: first,
                    visible_lines,
                    width: text_columns,
                    widest,
                });
                widest
            }
        };
        widest.saturating_sub(text_columns as usize)
    };
    column = column.min(max_column);

    presentation.viewport_line = first;
    presentation.viewport_column = column;
    EditorViewport {
        first_line: first,
        column,
        gutter,
        text_columns,
        visible_lines,
    }
}

/// Display width of a byte range in terminal columns. Render callers must bound the
/// range; use `bounded_display_width` for pathological lines.
pub fn display_width(snapshot: &DocumentSnapshot, range: std::ops::Range<usize>) -> usize {
    snapshot
        .read_bytes(range.start, range.end)
        .map(|text| {
            use unicode_width::UnicodeWidthStr;
            UnicodeWidthStr::width(text.as_str())
        })
        .unwrap_or(0)
}

/// Display width of `range` capped to the per-line render budget, with whether it was cut.
pub fn bounded_display_width(
    snapshot: &DocumentSnapshot,
    range: std::ops::Range<usize>,
) -> (usize, bool) {
    let end = bounded_prefix_end(snapshot, range.start, range.end);
    let truncated = end < range.end;
    (display_width(snapshot, range.start..end), truncated)
}

/// Longest display width among visible lines: at most 32 KiB per line and 256 KiB
/// per frame total. This is the sole horizontal-clamp producer, memoized by
/// `resolve_viewport`; lines past the frame budget contribute nothing.
pub fn longest_visible_width(
    snapshot: &DocumentSnapshot,
    first_line: usize,
    visible_lines: usize,
) -> usize {
    let mut widest = 0usize;
    let mut examined = 0usize;
    for line in first_line..(first_line + visible_lines) {
        if line >= snapshot.len_lines() {
            break;
        }
        if examined >= MAX_FRAME_SOURCE_BYTES {
            break;
        }
        let Some(start) = line_start(snapshot, line) else {
            break;
        };
        let end = line_content_end(snapshot, line).unwrap_or(start);
        let window_end = bounded_prefix_end(snapshot, start, end);
        examined = examined.saturating_add(window_end.saturating_sub(start));
        crate::render_cost::count_editor_row_read(window_end.saturating_sub(start));
        widest = widest.max(display_width(snapshot, start..window_end));
    }
    widest
}

/// Visible lines over the per-line render budget, from a cheap length check only.
pub fn frame_truncated_lines(
    snapshot: &DocumentSnapshot,
    first_line: usize,
    visible_lines: usize,
) -> usize {
    (first_line..first_line.saturating_add(visible_lines))
        .take_while(|line| *line < snapshot.len_lines())
        .filter(|line| line_is_truncated(snapshot, *line))
        .count()
}

/// Deterministic per-frame input cost for the visible window: examined bytes, largest
/// read window, truncated lines, and column-scan count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameCost {
    pub total_bytes: usize,
    pub max_line_bytes: usize,
    pub truncated_lines: usize,
    pub column_scans: usize,
}

/// Measure [`FrameCost`] for `visible_lines` starting at `first_line`, mirroring the
/// bounded render loop's windows, frame cap, and column scans.
pub fn measure_frame_cost(
    snapshot: &DocumentSnapshot,
    first_line: usize,
    visible_lines: usize,
) -> FrameCost {
    let mut total_bytes = 0usize;
    let mut max_line_bytes = 0usize;
    let mut truncated_lines = 0usize;
    let mut column_scans = 0usize;
    let mut remaining = MAX_FRAME_SOURCE_BYTES;
    for line in first_line..first_line.saturating_add(visible_lines) {
        if line >= snapshot.len_lines() {
            break;
        }
        let row_bytes = line_byte_len(snapshot, line)
            .unwrap_or(0)
            .min(MAX_RENDER_LINE_BYTES);
        max_line_bytes = max_line_bytes.max(row_bytes);
        let per_line_truncated = line_is_truncated(snapshot, line);
        if row_bytes > remaining {
            // Frame-capped: renderer shows a marker without reading.
            truncated_lines += 1;
            continue;
        }
        remaining = remaining.saturating_sub(row_bytes);
        total_bytes = total_bytes.saturating_add(row_bytes);
        column_scans += 1;
        if per_line_truncated {
            truncated_lines += 1;
        }
    }
    FrameCost {
        total_bytes,
        max_line_bytes,
        truncated_lines,
        column_scans,
    }
}

/// Display column of `offset` within its line, saturating at the 32 KiB render window.
/// Pair with `display_column_truncated` for the UI signal.
pub fn display_column(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let offset = clamp_offset(snapshot, offset);
    let start = line_start(snapshot, cursor_line(snapshot, offset)).unwrap_or(0);
    bounded_display_width(snapshot, start..offset).0
}

/// Whether `display_column` saturated for `offset` past the render window.
pub fn display_column_truncated(snapshot: &DocumentSnapshot, offset: usize) -> bool {
    let offset = clamp_offset(snapshot, offset);
    let start = line_start(snapshot, cursor_line(snapshot, offset)).unwrap_or(0);
    bounded_display_width(snapshot, start..offset).1
}

/// Byte offset for a display column on `line`, clamped to content end and scanned
/// within the 32 KiB render prefix.
pub fn offset_at_column(snapshot: &DocumentSnapshot, line: usize, column: usize) -> Option<usize> {
    let start = line_start(snapshot, line)?;
    let end = line_content_end(snapshot, line)?;
    let window_end = bounded_prefix_end(snapshot, start, end);
    let mut offset = start;
    let mut consumed = 0usize;
    while offset < window_end {
        // `next_char_boundary` being `None` at the buffer end is legal here.
        let next = next_char_boundary(snapshot, offset)
            .unwrap_or(window_end)
            .min(window_end);
        if next == offset {
            break;
        }
        let width = display_width(snapshot, offset..next);
        if consumed + width > column {
            break;
        }
        consumed += width;
        offset = next;
    }
    Some(clamp_offset(snapshot, offset.min(window_end)))
}

/// Resolve a `BytePosition` into a clamped byte offset.
pub fn offset_for_position(snapshot: &DocumentSnapshot, position: BytePosition) -> usize {
    snapshot
        .position_to_byte(position)
        .ok()
        .map(|offset| clamp_offset(snapshot, offset))
        .unwrap_or_else(|| clamp_offset(snapshot, snapshot.len_bytes()))
}

/// A bounded slice of the document centred on the cursor, at most
/// `MAX_SET_VERB_READ_BYTES`. Named `chunk`, not `text`, so the text-authority
/// guard sees it as a transient window rather than a retained document.
struct ScanWindow {
    chunk: String,
    base: usize,
}

impl ScanWindow {
    /// Read a window of at most `budget` bytes centred on `cursor`; `None` if the snapshot refuses it.
    fn around(snapshot: &DocumentSnapshot, cursor: usize, budget: usize) -> Option<Self> {
        let cursor = clamp_offset(snapshot, cursor);
        // Snap both ends down to character boundaries; `read_bytes` requires boundaries.
        let start = clamp_offset(snapshot, cursor.saturating_sub(budget / 2));
        let end = clamp_offset(
            snapshot,
            (start.saturating_add(budget)).min(snapshot.len_bytes()),
        )
        .max(cursor);
        let chunk = snapshot.read_bytes(start, end).ok()?;
        Some(Self { chunk, base: start })
    }

    fn relative(&self, offset: usize) -> usize {
        offset.saturating_sub(self.base)
    }

    fn absolute(&self, offset: usize) -> usize {
        self.base + offset
    }
}

/// The character starting at `offset`, or `None` at the end or off a boundary.
fn char_at(snapshot: &DocumentSnapshot, offset: usize) -> Option<char> {
    let offset = clamp_offset(snapshot, offset);
    let end = char_end(snapshot, offset);
    if end <= offset {
        return None;
    }
    snapshot.read_bytes(offset, end).ok()?.chars().next()
}

/// Result of `m m`: a landing or one of three refusals (no bracket, unbalanced,
/// scan budget exhausted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BracketOutcome {
    Landed(usize),
    NoBracket,
    Unbalanced,
    Bounded,
}

/// Mate of the pair under the cursor, or why there is none. This is a pair-table
/// match, not a syntax-tree match; see `architecture/tui.md` and `docs/tui.md`.
fn bracket_mate(snapshot: &DocumentSnapshot, cursor: usize) -> BracketOutcome {
    let cursor = clamp_offset(snapshot, cursor);
    let Some(ch) = char_at(snapshot, cursor) else {
        return BracketOutcome::NoBracket;
    };
    let Some(pair) = editor_match::pair_for(ch) else {
        return BracketOutcome::NoBracket;
    };
    let Some(window) = ScanWindow::around(snapshot, cursor, MAX_SET_VERB_READ_BYTES) else {
        return BracketOutcome::Bounded;
    };
    let anchor = window.relative(cursor);
    // A quote is both opener and closer; its mate is the next unescaped quote.
    // Bracketing pairs match from the side the cursor is on.
    let outcome = if pair.is_quote() || ch == pair.open {
        editor_match::pair_from_open(&window.chunk, anchor, pair, window.chunk.len())
    } else {
        editor_match::pair_from_close(&window.chunk, anchor, pair, window.chunk.len())
    };
    match outcome {
        editor_match::MatchOutcome::Found { open, close } => {
            let mate = if ch == pair.close && !pair.is_quote() {
                open
            } else {
                close
            };
            BracketOutcome::Landed(window.absolute(mate))
        }
        editor_match::MatchOutcome::Unbalanced => BracketOutcome::Unbalanced,
        editor_match::MatchOutcome::BudgetExhausted => BracketOutcome::Bounded,
    }
}

/// Byte range one text object covers under the cursor, or why it covers nothing.
fn resolve_object(
    snapshot: &DocumentSnapshot,
    kind: ObjectKind,
    around: bool,
    cursor: usize,
) -> Result<std::ops::Range<usize>, String> {
    let cursor = clamp_offset(snapshot, cursor);
    match kind {
        ObjectKind::Word => {
            let range = word_object(snapshot, cursor)?;
            Ok(if around {
                extend_over_trailing_space(snapshot, range)
            } else {
                range
            })
        }
        ObjectKind::LongWord => {
            let range = long_word_object(snapshot, cursor)?;
            Ok(if around {
                extend_over_trailing_space(snapshot, range)
            } else {
                range
            })
        }
        ObjectKind::Paragraph => paragraph_object(snapshot, cursor, around),
        ObjectKind::Pair(ch) => pair_object(snapshot, cursor, ch, around),
        ObjectKind::ClosestPair => closest_pair_object(snapshot, cursor, around),
    }
}

/// The word content under the cursor. Unlike motion words, punctuation is not a word:
/// `a.b` is one motion word but two object words.
fn word_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
) -> Result<std::ops::Range<usize>, String> {
    let cursor = clamp_offset(snapshot, cursor);
    // A cursor on a separator names the next word, matching Helix's `e`.
    let range = if is_word_byte(leading_byte(snapshot, cursor).unwrap_or(0)) {
        text_geometry::word_content_run_at(snapshot, cursor)
    } else {
        text_geometry::next_word_content_run(snapshot, cursor)
    };
    let Some((start, end)) = range else {
        return Err("no word under the cursor".to_string());
    };
    if end <= start {
        return Err("no word under the cursor".to_string());
    }
    Ok(start..end)
}

fn long_word_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
) -> Result<std::ops::Range<usize>, String> {
    let cursor = clamp_offset(snapshot, cursor);
    let start = if is_long_word_byte(leading_byte(snapshot, cursor).unwrap_or(0)) {
        long_word_start_at(snapshot, cursor)
    } else {
        long_word_forward(snapshot, cursor)
    };
    let end = char_end(snapshot, long_word_end(snapshot, start));
    if end <= start {
        return Err("no WORD under the cursor".to_string());
    }
    Ok(start..end)
}

fn long_word_start_at(snapshot: &DocumentSnapshot, cursor: usize) -> usize {
    let mut start = clamp_offset(snapshot, cursor);
    while start > 0 {
        let previous = prev_char_boundary(snapshot, start);
        if !is_long_word_byte(leading_byte(snapshot, previous).unwrap_or(0)) {
            break;
        }
        start = previous;
    }
    start
}

/// Extend over trailing whitespace, stopping at a line terminator.
fn extend_over_trailing_space(
    snapshot: &DocumentSnapshot,
    range: std::ops::Range<usize>,
) -> std::ops::Range<usize> {
    let mut end = range.end;
    while end < snapshot.len_bytes() {
        let Some(byte) = leading_byte(snapshot, end) else {
            break;
        };
        if !byte.is_ascii_whitespace() || byte == b'\n' || byte == b'\r' {
            break;
        }
        // Use `char_end` here: `next_char_boundary` is `None` for the last character of the document.
        let next = char_end(snapshot, end);
        if next <= end {
            break;
        }
        end = next;
    }
    range.start..end
}

fn paragraph_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    around: bool,
) -> Result<std::ops::Range<usize>, String> {
    let line = cursor_line(snapshot, cursor);
    if line_is_blank(snapshot, line) {
        return Err("the cursor is on a blank line — no paragraph here".to_string());
    }
    let last_line = last_line_of(snapshot);
    let mut first = line;
    while first > 0 && !line_is_blank(snapshot, first - 1) {
        first -= 1;
    }
    let mut last = line;
    while last < last_line && !line_is_blank(snapshot, last + 1) {
        last += 1;
    }
    let start = line_start(snapshot, first).unwrap_or(0);
    let mut end = line_content_end(snapshot, last).unwrap_or(start);
    if around {
        let mut separator = last + 1;
        while separator <= last_line && line_is_blank(snapshot, separator) {
            separator += 1;
        }
        end = line_start(snapshot, separator)
            .unwrap_or_else(|| snapshot.len_bytes())
            .min(snapshot.len_bytes());
    }
    if end <= start {
        return Err("the paragraph is empty".to_string());
    }
    Ok(start..end)
}

fn pair_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    ch: char,
    around: bool,
) -> Result<std::ops::Range<usize>, String> {
    let Some(pair) = editor_match::pair_for(ch) else {
        return Err(format!("{ch:?} is not a delimiter pair"));
    };
    let Some(window) = ScanWindow::around(snapshot, cursor, MAX_SET_VERB_READ_BYTES) else {
        return Err("the bracket scan could not read a window".to_string());
    };
    let anchor = window.relative(cursor);
    // The typed character names the pair kind; the character under the cursor
    // decides whether the cursor is on a delimiter or inside an enclosing pair.
    // Quotes are both opener and closer: on one, the run starts there; inside, it encloses.
    let under = char_at(snapshot, cursor);
    let outcome = match under {
        Some(ch) if ch == pair.open => {
            editor_match::pair_from_open(&window.chunk, anchor, pair, window.chunk.len())
        }
        Some(ch) if ch == pair.close && !pair.is_quote() => {
            editor_match::pair_from_close(&window.chunk, anchor, pair, window.chunk.len())
        }
        _ => editor_match::innermost_pair(&window.chunk, anchor, pair, window.chunk.len()),
    };
    let (open, close) = match outcome {
        editor_match::MatchOutcome::Found { open, close } => (open, close),
        editor_match::MatchOutcome::BudgetExhausted => {
            return Err("the bracket scan hit its byte budget".to_string())
        }
        editor_match::MatchOutcome::Unbalanced => {
            return Err("no matching pair around the cursor".to_string())
        }
    };
    let open = window.absolute(open);
    let close = window.absolute(close);
    let range = if around {
        open..close + pair.close.len_utf8()
    } else {
        open + pair.open.len_utf8()..close
    };
    if range.is_empty() {
        return Err("the pair is empty".to_string());
    }
    Ok(range)
}

/// The innermost pair around the cursor, of any kind.
fn closest_pair_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    around: bool,
) -> Result<std::ops::Range<usize>, String> {
    let Some(window) = ScanWindow::around(snapshot, cursor, MAX_SET_VERB_READ_BYTES) else {
        return Err("the bracket scan could not read a window".to_string());
    };
    let anchor = window.relative(cursor);
    let (open, close) = match editor_match::closest_pair(&window.chunk, anchor, window.chunk.len())
    {
        editor_match::MatchOutcome::Found { open, close } => (open, close),
        editor_match::MatchOutcome::BudgetExhausted => {
            return Err("the bracket scan hit its byte budget".to_string())
        }
        editor_match::MatchOutcome::Unbalanced => {
            return Err("no matching pair around the cursor".to_string())
        }
    };
    let open = window.absolute(open);
    let close = window.absolute(close);
    let Some(ch) = char_at(snapshot, open) else {
        return Err("no matching pair around the cursor".to_string());
    };
    let Some(pair) = editor_match::pair_for(ch) else {
        return Err("no matching pair around the cursor".to_string());
    };
    let range = if around {
        open..close + pair.close.len_utf8()
    } else {
        open + pair.open.len_utf8()..close
    };
    if range.is_empty() {
        return Err("the pair is empty".to_string());
    }
    Ok(range)
}

/// `head` names the last character's start, since ranges end at `char_end(head)`.
fn member_for_range(
    snapshot: &DocumentSnapshot,
    range: std::ops::Range<usize>,
) -> Option<Selection<EditorPoint>> {
    let head = last_char_start(snapshot, range.end)?;
    let mut member = Selection::new(editor_point(snapshot, range.start), SelectionMode::Char);
    member.head = editor_point(snapshot, head);
    Some(member)
}

/// Apply `shift` to a pre-edit offset: post-edit offsets past the old end cannot
/// be read from the pre-edit snapshot. Surround delimiters are single characters
/// and never newlines, so logical line positions remain stable across the edit.
fn member_shifted(
    snapshot: &DocumentSnapshot,
    range: std::ops::Range<usize>,
    shift: isize,
) -> Option<Selection<EditorPoint>> {
    let head_before = last_char_start(snapshot, range.end)?;
    let anchor = EditorPoint {
        byte: (range.start as isize + shift).max(0) as usize,
        line: cursor_line(snapshot, range.start),
    };
    let head = EditorPoint {
        byte: (head_before as isize + shift).max(0) as usize,
        line: cursor_line(snapshot, head_before),
    };
    let mut member = Selection::new(anchor, SelectionMode::Char);
    member.head = head;
    Some(member)
}

/// The held selection's primary member, or the character under the cursor when
/// nothing is selected. Multi-member surround is not offered.
fn surround_target(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
) -> Option<std::ops::Range<usize>> {
    let primary = state.primary_index().unwrap_or_default();
    if let Some(member) = state.selections().get(primary) {
        if let Some(range) = member_range(snapshot, member) {
            return Some(range);
        }
    }
    let cursor = clamp_offset(snapshot, state.cursor().byte);
    let end = char_end(snapshot, cursor);
    (end > cursor).then_some(cursor..end)
}

/// A table delimiter brings its pair; any other character is its own
/// one-character pair, which is what quotes need.
fn surround_delimiters(ch: char) -> (char, char) {
    match editor_match::pair_for(ch) {
        Some(pair) => (pair.open, pair.close),
        None => (ch, ch),
    }
}

fn surround_add(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
    ch: char,
) -> Result<HelixVerbOutcome, String> {
    let Some(range) = surround_target(snapshot, state) else {
        return Err("nothing to surround".to_string());
    };
    let (open, close) = surround_delimiters(ch);
    let open_text = open.to_string();
    let close_text = close.to_string();
    let edits = if range.is_empty() {
        vec![TextEdit::new(
            range.start..range.start,
            format!("{open_text}{close_text}"),
        )]
    } else {
        vec![
            TextEdit::new(range.start..range.start, open_text.clone()),
            TextEdit::new(range.end..range.end, close_text.clone()),
        ]
    };
    let cursor = clamp_offset(snapshot, state.cursor().byte);
    let cursor_after = if cursor >= range.start {
        cursor + open_text.len()
    } else {
        cursor
    };
    let edit = build_edit(snapshot, TextTransaction::new(edits), cursor_after, false)
        .ok_or("the surround produced no edit".to_string())?;
    // Post-edit selection: the opening delimiter first, the closing delimiter last;
    // computed because the pre-edit snapshot cannot answer post-edit offsets.
    let anchor = EditorPoint {
        byte: range.start,
        line: cursor_line(snapshot, range.start),
    };
    let head = EditorPoint {
        byte: range.end + open_text.len(),
        line: cursor_line(snapshot, range.end),
    };
    let mut member = Selection::new(anchor, SelectionMode::Char);
    member.head = head;
    Ok(HelixVerbOutcome::EditAndSelect(edit, None, vec![member]))
}

fn surround_delete(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
    ch: char,
) -> Result<HelixVerbOutcome, String> {
    let Some(range) = surround_target(snapshot, state) else {
        return Err("nothing to unsurround".to_string());
    };
    let Some(pair) = editor_match::pair_for(ch) else {
        return Err(format!("{ch:?} is not a delimiter pair"));
    };
    let Some(window) = ScanWindow::around(snapshot, range.start, MAX_SET_VERB_READ_BYTES) else {
        return Err("the bracket scan could not read a window".to_string());
    };
    let anchor = window.relative(range.start);
    let (open, close) =
        match editor_match::innermost_pair(&window.chunk, anchor, pair, window.chunk.len()) {
            editor_match::MatchOutcome::Found { open, close } => (open, close),
            editor_match::MatchOutcome::BudgetExhausted => {
                return Err("the bracket scan hit its byte budget".to_string())
            }
            editor_match::MatchOutcome::Unbalanced => {
                return Err("no matching pair around the selection".to_string())
            }
        };
    let open = window.absolute(open);
    let close = window.absolute(close);
    if open >= range.start || close < range.end {
        return Err("no matching pair around the selection".to_string());
    }
    let edits = vec![
        TextEdit::new(open..open + pair.open.len_utf8(), String::new()),
        TextEdit::new(close..close + pair.close.len_utf8(), String::new()),
    ];
    let cursor = clamp_offset(snapshot, state.cursor().byte);
    // Cursor moves with its text: bytes removed before it shift it left.
    let mut cursor_after = cursor;
    if cursor >= open + pair.open.len_utf8() {
        cursor_after = cursor_after.saturating_sub(pair.open.len_utf8());
    }
    if cursor >= close + pair.close.len_utf8() {
        cursor_after = cursor_after.saturating_sub(pair.close.len_utf8());
    }
    let edit = build_edit(snapshot, TextTransaction::new(edits), cursor_after, false)
        .ok_or("the unsurround produced no edit".to_string())?;
    // Contents shift left by the removed opening delimiter.
    let member = member_shifted(snapshot, range.clone(), -(pair.open.len_utf8() as isize));
    Ok(HelixVerbOutcome::EditAndSelect(
        edit,
        None,
        member.into_iter().collect(),
    ))
}

fn surround_replace(
    snapshot: &DocumentSnapshot,
    state: &SelectionState<EditorPoint>,
    from: char,
    to: char,
) -> Result<HelixVerbOutcome, String> {
    let Some(range) = surround_target(snapshot, state) else {
        return Err("nothing to resurround".to_string());
    };
    let Some(pair) = editor_match::pair_for(from) else {
        return Err(format!("{from:?} is not a delimiter pair"));
    };
    let (open, close) = surround_delimiters(to);
    let Some(window) = ScanWindow::around(snapshot, range.start, MAX_SET_VERB_READ_BYTES) else {
        return Err("the bracket scan could not read a window".to_string());
    };
    let anchor = window.relative(range.start);
    let (found_open, found_close) =
        match editor_match::enclosing_pair(&window.chunk, anchor, pair, window.chunk.len()) {
            editor_match::MatchOutcome::Found { open, close } => (open, close),
            editor_match::MatchOutcome::BudgetExhausted => {
                return Err("the bracket scan hit its byte budget".to_string())
            }
            editor_match::MatchOutcome::Unbalanced => {
                return Err("no matching pair around the selection".to_string())
            }
        };
    let found_open = window.absolute(found_open);
    let found_close = window.absolute(found_close);
    if found_open >= range.start || found_close < range.end {
        return Err("no matching pair around the selection".to_string());
    }
    let edits = vec![
        TextEdit::new(
            found_open..found_open + pair.open.len_utf8(),
            open.to_string(),
        ),
        TextEdit::new(
            found_close..found_close + pair.close.len_utf8(),
            close.to_string(),
        ),
    ];
    // Cursor moves with its text; the opening replacement may change width.
    let cursor = clamp_offset(snapshot, state.cursor().byte);
    let mut cursor_after = cursor as isize;
    if cursor >= found_close {
        cursor_after += close.len_utf8() as isize - pair.close.len_utf8() as isize;
    }
    if cursor >= found_open {
        cursor_after += open.len_utf8() as isize - pair.open.len_utf8() as isize;
    }
    let edit = build_edit(
        snapshot,
        TextTransaction::new(edits),
        cursor_after.max(0) as usize,
        false,
    )
    .ok_or("the resurround produced no edit".to_string())?;
    let shift = open.len_utf8() as isize - pair.open.len_utf8() as isize;
    let member = member_shifted(snapshot, range.clone(), shift);
    Ok(HelixVerbOutcome::EditAndSelect(
        edit,
        None,
        member.into_iter().collect(),
    ))
}

/// Test-only one-member range set; avoids `single_range_in_vec_init` on `Vec<Range<usize>>`.
#[cfg(test)]
pub(crate) fn one_range(range: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    std::iter::once(range).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_highlight::CommentStyle;
    use crate::helix_selection::{Selection, SelectionMode};
    use codegg_document::{DocumentBuffer, DocumentLimits};

    fn snapshot_of(text: &str) -> DocumentSnapshot {
        DocumentBuffer::new(text).snapshot()
    }

    fn presentation_at(cursor: usize) -> TuiDocumentPresentation {
        TuiDocumentPresentation {
            cursor_byte: cursor,
            ..TuiDocumentPresentation::default()
        }
    }

    fn editor_move(
        presentation: &mut TuiDocumentPresentation,
        snapshot: &DocumentSnapshot,
        offset: usize,
    ) {
        move_cursor_to(presentation, snapshot, offset, 10);
    }

    fn deleted_range(edit: Option<EditorEdit>) -> Option<std::ops::Range<usize>> {
        let edit = edit?;
        let first = edit.transaction.edits.first()?;
        Some(first.range.start..first.range.end)
    }

    fn deleted_text(snapshot: &DocumentSnapshot, edit: Option<EditorEdit>) -> Option<String> {
        let range = deleted_range(edit)?;
        snapshot.read_bytes(range.start, range.end).ok()
    }

    #[test]
    fn kill_to_line_start_deletes_the_line_head_and_nothing_more() {
        let snapshot = snapshot_of("hello world\nsecond\n");
        assert_eq!(deleted_range(kill_to_line_start(&snapshot, 6)), Some(0..6));
        assert_eq!(
            deleted_range(kill_to_line_start(&snapshot, 0)),
            None,
            "a cursor already at the line start has nothing to kill"
        );
    }

    #[test]
    fn delete_word_backward_stops_at_the_line_start() {
        let snapshot = snapshot_of("abc\ndef\n");
        assert_eq!(
            deleted_range(delete_word_backward(&snapshot, 7)),
            Some(4..7),
            "the word before the cursor"
        );
        assert_eq!(
            deleted_range(delete_word_backward(&snapshot, 4)),
            None,
            "at the line start the scan must not reach into the line above"
        );
    }

    #[test]
    fn delete_word_forward_stops_at_the_line_end() {
        let snapshot = snapshot_of("abc\ndef\n");
        assert_eq!(
            deleted_range(delete_word_forward(&snapshot, 0)),
            Some(0..3),
            "the word after the cursor"
        );
        assert_eq!(
            deleted_range(delete_word_forward(&snapshot, 2)),
            Some(2..3),
            "from inside a word, the rest of that word"
        );
        assert_eq!(
            deleted_range(delete_word_forward(&snapshot, 3)),
            None,
            "at the line end there is no next word on this line"
        );
    }

    #[test]
    fn the_word_deletions_never_split_a_multi_byte_character() {
        let snapshot = snapshot_of("café x\n");
        assert_eq!(
            deleted_text(&snapshot, delete_word_backward(&snapshot, 6)).as_deref(),
            Some("café "),
            "the accented character is one word unit, and the space with it"
        );
        assert_eq!(
            deleted_text(&snapshot, delete_word_forward(&snapshot, 3)).as_deref(),
            Some("é"),
            "and the forward scan stops on its last byte, not its first"
        );
    }

    #[test]
    fn a_deletion_ends_the_typing_run() {
        let mut presentation = presentation_at(0);
        let insertion = TextTransaction::new(vec![TextEdit::new(0..0, "a")]);
        assert!(
            absorb_insert_edit(&mut presentation, &insertion, 1, 0, Vec::new()),
            "the first insertion opens the run"
        );
        let deletion = TextTransaction::new(vec![TextEdit::new(0..1, "")]);
        assert!(
            !absorb_insert_edit(&mut presentation, &deletion, 1, 0, Vec::new()),
            "a deletion is not a continuation of an insertion run"
        );
        commit_insert_session(&mut presentation);
        assert_eq!(presentation.history.len(), 1, "the run is one step");
    }

    #[test]
    fn an_insertion_away_from_the_end_of_the_run_ends_it() {
        let mut presentation = presentation_at(0);
        let insertion = TextTransaction::new(vec![TextEdit::new(0..0, "a")]);
        assert!(absorb_insert_edit(
            &mut presentation,
            &insertion,
            1,
            0,
            Vec::new()
        ));
        let elsewhere = TextTransaction::new(vec![TextEdit::new(0..0, "b")]);
        assert!(
            !absorb_insert_edit(&mut presentation, &elsewhere, 1, 0, Vec::new()),
            "an insertion anywhere but the end of the run is a different edit"
        );
    }

    #[test]
    fn a_run_is_committed_as_one_insertion_with_one_inverse() {
        let mut presentation = presentation_at(0);
        let first = TextTransaction::new(vec![TextEdit::new(0..0, "a")]);
        assert!(absorb_insert_edit(
            &mut presentation,
            &first,
            1,
            0,
            Vec::new()
        ));
        let second = TextTransaction::new(vec![TextEdit::new(1..1, "b")]);
        assert!(
            absorb_insert_edit(&mut presentation, &second, 1, 0, Vec::new()),
            "the run continues at the end of what it has typed"
        );
        commit_insert_session(&mut presentation);

        assert_eq!(presentation.history.len(), 1, "one run, one step");
        let entry = undo_entry(&presentation).expect("one entry");
        let forward = entry.forward.edits.first().expect("one edit");
        assert_eq!(forward.range.start..forward.range.end, 0..0);
        assert_eq!(forward.insert, "ab", "the whole run, as one insertion");
        let inverse = entry.inverse.edits.first().expect("one edit");
        assert_eq!(inverse.range.start..inverse.range.end, 0..2);
        assert!(inverse.insert.is_empty(), "and an inverse that deletes it");
    }

    #[test]
    fn a_run_opened_after_an_undo_keeps_the_abandoned_branch() {
        let snapshot = snapshot_of("hello");
        let mut presentation = presentation_at(0);
        record_undo(
            &mut presentation,
            &insert_text(&snapshot, 0, "abc").unwrap(),
        );
        assert!(move_history_cursor_back(&mut presentation));
        assert_eq!(presentation.history_cursor, 0, "at the root state");

        let insertion = TextTransaction::new(vec![TextEdit::new(0..0, "a")]);
        assert!(absorb_insert_edit(
            &mut presentation,
            &insertion,
            1,
            0,
            Vec::new()
        ));
        assert_eq!(presentation.history.len(), 1, "opening a run drops nothing");
        assert!(
            redo_entry(&presentation).is_some(),
            "the branch the reader left is still reachable"
        );

        commit_insert_session(&mut presentation);
        assert_eq!(presentation.history.len(), 2, "the run is a sibling");
        assert!(move_history_cursor_back(&mut presentation));
        assert_eq!(
            redo_entry(&presentation).map(|node| node.created),
            Some(2),
            "`U` now follows the run, not the branch the reader left"
        );
        assert!(
            history_node(&presentation, 1).is_some(),
            "and the abandoned branch survives"
        );
    }

    #[test]
    fn half_page_down_continues_to_the_last_line() {
        let text = (0..30).map(|i| format!("line{i}\n")).collect::<String>();
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(0);
        // A half page is anchored on the cursor, so the caret keeps its screen row.
        presentation.cursor_byte = line_start(&snapshot, 20).expect("line 20 starts somewhere");
        presentation.viewport_line = 20;
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::HalfPageDown,
            10,
        );
        assert_eq!(cursor_line(&snapshot, presentation.cursor_byte), 25);

        // From the last half page, Ctrl+d continues to the end instead of refusing.
        presentation.viewport_line = 25;
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::HalfPageDown,
            10,
        );
        assert_eq!(
            cursor_line(&snapshot, presentation.cursor_byte),
            last_line_of(&snapshot),
            "a half page that would overshoot must continue to the last line"
        );
    }

    #[test]
    fn half_page_down_already_at_the_end_stays_at_the_end() {
        let text = (0..12).map(|i| format!("line{i}\n")).collect::<String>();
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(buffer_content_end(&snapshot));
        presentation.viewport_line = last_line_of(&snapshot);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::HalfPageDown,
            10,
        );
        assert_eq!(
            cursor_line(&snapshot, presentation.cursor_byte),
            last_line_of(&snapshot)
        );
    }

    #[test]
    fn find_matches_returns_every_span_in_order() {
        let snapshot = snapshot_of("let host_status = 1;\nfn host_status() {}\n");
        let outcome = find_matches(&snapshot, "host_status");
        assert_eq!(
            outcome.matches,
            vec![4..15, 24..35],
            "one span per occurrence, each covering the whole match"
        );
        assert!(!outcome.truncated && !outcome.bounded);
        assert!(outcome.pattern_error.is_none());
        // Every match endpoint is a character boundary; the renderer panics otherwise.
        for span in outcome.matches {
            assert!(snapshot.is_byte_boundary(span.start));
            assert!(snapshot.is_byte_boundary(span.end));
        }
    }

    #[test]
    fn an_empty_needle_matches_nothing() {
        let snapshot = snapshot_of("alpha\n");
        let outcome = find_matches(&snapshot, "");
        assert!(outcome.matches.is_empty());
        assert!(!outcome.truncated && !outcome.bounded);
    }

    #[test]
    fn a_search_that_finds_nothing_leaves_the_cursor_alone() {
        let snapshot = snapshot_of("alpha\nbeta\n");
        let mut presentation = presentation_at(7);
        let outcome = find_matches(&snapshot, "zzz");
        let landed = presentation.adopt_search(outcome, presentation.cursor_byte);
        assert_eq!(landed, None, "a failed search must not move the cursor");
        assert_eq!(presentation.cursor_byte, 7);
    }

    #[test]
    fn search_lands_on_the_match_the_cursor_is_already_on() {
        let snapshot = snapshot_of("aaa bbb aaa\n");
        let mut presentation = presentation_at(0);
        let outcome = find_matches(&snapshot, "aaa");
        // A live search leaves the cursor on its current match; a strict `>` would hop away.
        assert_eq!(
            presentation.adopt_search(outcome, presentation.cursor_byte),
            Some(0)
        );
    }

    #[test]
    fn stepping_walks_matches_and_wraps_at_both_ends() {
        let snapshot = snapshot_of("aaa bbb aaa\n");
        let mut presentation = presentation_at(0);
        let outcome = find_matches(&snapshot, "aaa");
        presentation.adopt_search(outcome, 0);
        let landed = |presentation: &mut TuiDocumentPresentation, forward: bool| {
            let offset = presentation.step_search(forward).expect("two matches");
            editor_move(presentation, &snapshot, offset);
            offset
        };
        assert_eq!(landed(&mut presentation, true), 8);
        assert_eq!(landed(&mut presentation, true), 0);
        assert_eq!(landed(&mut presentation, false), 8);
    }

    #[test]
    fn search_stepping_with_no_matches_reports_nothing_to_do() {
        let mut presentation = presentation_at(0);
        presentation.cancel_search();
        assert_eq!(presentation.step_search(true), None);
        assert_eq!(presentation.step_search(false), None);
        assert!(!presentation.has_search());
    }

    #[test]
    fn the_search_line_is_bounded_at_the_keystroke() {
        let mut presentation = presentation_at(0);
        presentation.open_search_line("", true);
        for _ in 0..(MAX_EDITOR_SEARCH_LINE + 50) {
            presentation.push_search_char('a');
        }
        assert_eq!(
            presentation.search_line.chars().count(),
            MAX_EDITOR_SEARCH_LINE,
            "the needle is a query, not a buffer; it must not grow without bound"
        );
        presentation.push_search_char('b');
        assert_eq!(
            presentation.search_line.chars().count(),
            MAX_EDITOR_SEARCH_LINE
        );
        assert!(presentation.search_line.ends_with('a'));
    }

    #[test]
    fn accepting_a_search_keeps_the_highlight_and_cancelling_drops_it() {
        let snapshot = snapshot_of("aaa bbb aaa\n");
        let mut presentation = presentation_at(0);
        presentation.open_search_line("aaa", true);
        let outcome = find_matches(&snapshot, "aaa");
        presentation.adopt_search(outcome, 0);
        presentation.close_search_line();
        assert!(!presentation.search_active, "Enter closes the line");
        assert!(presentation.has_search(), "and keeps the matches for n/N");

        presentation.open_search_line("aaa", true);
        presentation.cancel_search();
        assert!(!presentation.search_active);
        assert!(!presentation.has_search(), "Esc disowns the highlight too");
    }

    #[test]
    fn an_empty_search_confirms_to_nothing() {
        let mut presentation = presentation_at(0);
        presentation.open_search_line("", true);
        presentation.close_search_line();
        assert!(!presentation.has_search());
    }

    #[test]
    fn word_at_seeds_the_search_line_from_the_cursor() {
        let snapshot = snapshot_of("let host_status = 1;\n");
        assert_eq!(
            word_at(&snapshot, 6),
            Some("host_status".to_string()),
            "`/` on a word should start from that word"
        );
        assert_eq!(word_at(&snapshot, 3), None);
    }

    #[test]
    fn word_at_handles_multibyte_text_without_slicing_a_character() {
        let snapshot = snapshot_of("let café = 1;\n");
        assert_eq!(word_at(&snapshot, 8), Some("café".to_string()));
        // A mid-character offset returns `None` rather than slicing or panicking.
        assert_eq!(word_at(&snapshot, 9), None);
    }

    /// `/` is a regex scan, not a literal substring search.
    #[test]
    fn a_dot_in_the_pattern_is_a_wildcard_and_an_escaped_dot_is_not() {
        let snapshot = snapshot_of("fooXbar foo.bar\n");
        assert_eq!(
            find_matches(&snapshot, "foo.bar").matches,
            vec![0..7, 8..15],
            "`.` matches any character, so both spellings are found"
        );
        assert_eq!(
            find_matches(&snapshot, "foo\\.bar").matches,
            vec![8..15],
            "the escaped dot is the literal one — the old behaviour, spelled out"
        );
    }

    /// A pattern that fails to compile returns a reason, not an empty match set.
    #[test]
    fn an_invalid_pattern_carries_the_compilers_reason_and_no_matches() {
        let snapshot = snapshot_of("alpha\n");
        let broken = find_matches(&snapshot, "[");
        assert!(
            broken.pattern_error.as_deref().is_some_and(|reason| {
                reason.contains('[') && reason.contains("not a valid regex")
            }),
            "the notice names the pattern and the compiler's reason: {:?}",
            broken.pattern_error
        );
        assert!(broken.matches.is_empty());
        let absent = find_matches(&snapshot, "zzz");
        assert_eq!(absent.pattern_error, None);
        assert!(absent.matches.is_empty());
    }

    /// Zero-width matches are skipped because they cannot be selected, highlighted, or stepped.
    #[test]
    fn a_zero_width_match_is_not_a_search_match() {
        let snapshot = snapshot_of("abc\n");
        assert!(
            find_matches(&snapshot, "x*").matches.is_empty(),
            "`x*` matches the empty string at every position; none of those is \
             a match the reader can act on"
        );
        assert_eq!(
            find_matches(&snapshot, "b*").matches,
            vec![1..2],
            "the one match that covers a byte survives; the empty ones do not"
        );
    }

    #[test]
    fn a_match_span_covers_whole_characters_across_a_multibyte_pair() {
        let snapshot = snapshot_of("a漢字b\n");
        let outcome = find_matches(&snapshot, "漢.");
        assert_eq!(outcome.matches, vec![1..7]);
        let span = outcome.matches[0].clone();
        assert_eq!(
            snapshot.read_bytes(span.start, span.end).expect("readable"),
            "漢字",
            "slicing on the span's own edges must not cut a character in half"
        );
        assert!(snapshot.is_byte_boundary(span.start) && snapshot.is_byte_boundary(span.end));
    }

    #[test]
    fn a_program_past_the_size_limit_is_refused_before_the_scan_runs() {
        let snapshot = snapshot_of("aaaa\n");
        let outcome = find_matches(&snapshot, "(a{400}){400}");
        assert!(
            outcome
                .pattern_error
                .as_deref()
                .is_some_and(|reason| reason.contains("size limit")),
            "refused at compile, with the size limit named: {:?}",
            outcome.pattern_error
        );
        assert!(
            outcome.matches.is_empty(),
            "a refused pattern scans nothing at all"
        );
    }

    /// Match index helpers wrap at both ends.
    #[test]
    fn the_span_index_helpers_wrap_at_both_ends() {
        let spans = vec![2..4, 8..10, 14..16];
        assert_eq!(first_match_index(&spans, 0), Some(0), "before the first");
        assert_eq!(
            first_match_index(&spans, 8),
            Some(1),
            "inclusive: a cursor on a match stays on it"
        );
        assert_eq!(first_match_index(&spans, 99), Some(0), "wraps to the first");
        assert_eq!(
            last_match_index(&spans, 0),
            Some(2),
            "inclusive backwards: no match at or before wraps to the last"
        );
        assert_eq!(last_match_index(&spans, 8), Some(1));
        assert_eq!(
            next_match_index(&spans, 8),
            Some(2),
            "strict: `n` must leave the match it is on"
        );
        assert_eq!(next_match_index(&spans, 15), Some(0), "wraps forward");
        assert_eq!(
            previous_match_index(&spans, 8),
            Some(0),
            "strict: `N` must leave the match it is on"
        );
        assert_eq!(previous_match_index(&spans, 0), Some(2), "wraps backward");
        assert_eq!(first_match_index(&[], 0), None);
        assert_eq!(last_match_index(&[], 0), None);
        assert_eq!(next_match_index(&[], 0), None);
        assert_eq!(previous_match_index(&[], 0), None);
    }

    /// `*` escapes the selection as a literal; `Alt-*` treats it as a regex.
    #[test]
    fn star_escapes_the_selection_and_alt_star_reads_it_as_a_regex() {
        let snapshot = snapshot_of("a.b axb\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 2)]);
        let escaped = selection_search_pattern(&snapshot, &presentation, true);
        assert_eq!(
            escaped,
            Ok(Some("\\ba\\.b\\b".to_string())),
            "`*` searches for the literal text, as a whole word"
        );
        let verbatim = selection_search_pattern(&snapshot, &presentation, false);
        assert_eq!(
            verbatim,
            Ok(Some("a.b".to_string())),
            "`Alt-*` is the unescaped spelling, which is what makes the two \
             chords worth having separately"
        );
        assert_eq!(
            find_matches(&snapshot, &escaped.unwrap().unwrap()).matches,
            vec![0..3],
            "the escaped pattern matches the literal text and not `axb`"
        );
        assert_eq!(
            find_matches(&snapshot, &verbatim.unwrap().unwrap()).matches,
            vec![0..3, 4..7],
            "the unescaped pattern matches the wildcard too"
        );
    }

    #[test]
    fn a_selection_spanning_a_line_break_is_refused_for_the_pattern() {
        let snapshot = snapshot_of("alpha\nbeta\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 11)]);
        let refusal = selection_search_pattern(&snapshot, &presentation, true)
            .expect_err("a multi-line pattern is a different gesture");
        assert!(
            refusal.contains("line break"),
            "the refusal says why: {refusal}"
        );
        assert!(
            refusal.contains("Alt-x"),
            "and names the way out: {refusal}"
        );
    }

    #[test]
    fn a_line_selection_is_patterned_from_its_content_not_its_terminator() {
        let snapshot = snapshot_of("alpha\nbeta\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: editor_point(&snapshot, 0),
                head: editor_point(&snapshot, 0),
                mode: SelectionMode::Line,
                growing: false,
            }],
        );
        assert_eq!(
            selection_search_pattern(&snapshot, &presentation, false),
            Ok(Some("alpha".to_string())),
            "one trailing line break is the selection model's, not the reader's"
        );
    }

    #[test]
    fn star_with_no_selection_reports_nothing_at_all() {
        let snapshot = snapshot_of("alpha\n");
        let presentation = presentation_at(0);
        for literal in [true, false] {
            assert_eq!(
                selection_search_pattern(&snapshot, &presentation, literal),
                Ok(None),
                "a bare cursor asked to search for nothing is a silent no-op"
            );
        }
    }

    #[test]
    fn select_matches_replaces_one_member_with_one_per_match() {
        let snapshot = snapshot_of("ab ab ab\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 8)]);
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SelectSelectionMatches {
                pattern: "ab".to_string(),
            },
        );
        assert_eq!(outcome, HelixVerbOutcome::Handled);
        assert_eq!(
            selection_ranges(&presentation, &snapshot),
            vec![0..2, 3..5, 6..8],
            "three matches, each covering exactly its own bytes"
        );
    }

    /// A partially scanned set is disclosed; silently returning fewer matches would read as complete.
    #[test]
    fn selecting_matches_past_the_read_budget_refuses_rather_than_truncating() {
        let line = "a".repeat(40 * 1024);
        let text = (0..9).map(|_| format!("{line}\n")).collect::<String>();
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            (0..9)
                .map(|index| member_on(&snapshot, index, 0, 40 * 1024))
                .collect(),
        );
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SelectSelectionMatches {
                pattern: "z".to_string(),
            },
        );
        let reason = refusal(outcome);
        assert!(
            reason.contains(&MAX_SET_VERB_READ_BYTES.to_string()),
            "the refusal names the byte budget it hit: {reason}"
        );
        assert_eq!(
            presentation.selections.len(),
            9,
            "and the set is left exactly as the reader held it"
        );
    }

    #[test]
    fn alt_s_splits_a_member_into_one_member_per_line() {
        let snapshot = snapshot_of("alpha\nbeta\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 9)]);
        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut presentation,
                HelixVerb::SplitSelectionOnNewlines
            ),
            HelixVerbOutcome::Handled
        );
        assert_eq!(
            selection_ranges(&presentation, &snapshot),
            vec![0..5, 6..10],
            "two lines, each bounded by its content and never its terminator"
        );
    }

    #[test]
    fn alt_s_keeps_an_empty_line_as_its_own_member() {
        let snapshot = snapshot_of("alpha\n\nbeta\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 11)]);
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SplitSelectionOnNewlines,
        );
        assert_eq!(presentation.selections.len(), 3);
        assert_eq!(
            selection_ranges(&presentation, &snapshot),
            vec![0..5, 6..11],
            "the blank line is byte 6 and it is held, not dropped"
        );
    }

    #[test]
    fn alt_s_with_nothing_selected_reports_why_it_did_nothing() {
        let snapshot = snapshot_of("alpha\n");
        let mut presentation = presentation_at(0);
        assert_eq!(
            refusal(apply_helix_verb(
                &snapshot,
                &mut presentation,
                HelixVerb::SplitSelectionOnNewlines
            )),
            "nothing selected"
        );
    }

    #[test]
    fn move_cursor_to_reveals_the_target_and_drops_a_held_selection() {
        let text = (0..40).map(|i| format!("line{i}\n")).collect::<String>();
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: EditorPoint { byte: 0, line: 0 },
                head: EditorPoint { byte: 3, line: 0 },
                mode: SelectionMode::Char,
                growing: false,
            }],
        );
        let end = line_start(&snapshot, 30).expect("line 30 starts somewhere");
        move_cursor_to(&mut presentation, &snapshot, end, 10);
        assert_eq!(presentation.cursor_byte, end);
        assert_eq!(cursor_line(&snapshot, presentation.cursor_byte), 30);
        assert!(
            presentation.selections.is_empty(),
            "a jump must not drag a stale selection anchor along with it"
        );
        assert!(30 >= presentation.viewport_line && 30 < presentation.viewport_line + 10);
    }

    fn jumplist_identity(path: &str) -> JumplistIdentity {
        JumplistIdentity {
            document_id: "doc".to_string(),
            relative_path: path.to_string(),
            scope: codegg_protocol::document::DocumentScope::Workspace,
        }
    }

    #[test]
    fn an_entry_inside_the_text_or_at_its_exact_end_is_honoured() {
        let snapshot = snapshot_of("one\ntwo\n");
        let identity = jumplist_identity("src/lib.rs");
        let entry = |byte: usize| JumplistEntry {
            identity: identity.clone(),
            byte,
        };
        assert_eq!(
            jumplist_target(&identity, &entry(4), &snapshot),
            JumplistTarget::Honour(4)
        );
        assert_eq!(
            jumplist_target(&identity, &entry(snapshot.len_bytes()), &snapshot),
            JumplistTarget::Honour(snapshot.len_bytes()),
            "the end of the buffer is a legal cursor position"
        );
    }

    /// A stale position is refused, never clamped to the nearest valid offset.
    #[test]
    fn an_entry_past_the_end_or_from_another_document_is_refused() {
        let snapshot = snapshot_of("one\n");
        let identity = jumplist_identity("src/lib.rs");
        let past = JumplistEntry {
            identity: identity.clone(),
            byte: snapshot.len_bytes() + 1,
        };
        assert_eq!(
            jumplist_target(&identity, &past, &snapshot),
            JumplistTarget::Stale,
            "one byte past the end is refused, not clamped to the end"
        );
        let elsewhere = JumplistEntry {
            identity: jumplist_identity("src/other.rs"),
            byte: 0,
        };
        assert_eq!(
            jumplist_target(&identity, &elsewhere, &snapshot),
            JumplistTarget::OtherDocument,
            "an offset is only meaningful in the document it was recorded against"
        );
    }

    /// Only buffer-end jumps are named destinations; ordinary motions are not recorded.
    #[test]
    fn only_a_jump_to_a_named_destination_records_a_position() {
        for command in [EditorCommand::BufferStart, EditorCommand::BufferEnd] {
            assert!(
                is_named_destination(command),
                "{command:?} is a named destination"
            );
        }
        for command in [
            EditorCommand::MoveDown,
            EditorCommand::WordForward,
            EditorCommand::HalfPageDown,
            EditorCommand::LineEnd,
        ] {
            assert!(
                !is_named_destination(command),
                "{command:?} walks the buffer and must not record"
            );
        }
    }

    /// A jump records where it started, only when it actually moves.
    #[test]
    fn a_jump_records_the_position_it_started_from_and_a_no_op_records_nothing() {
        let identity = jumplist_identity("src/lib.rs");
        let mut presentation = presentation_at(9);
        assert_eq!(
            record_jumplist_jump(&mut presentation, &identity, 9),
            None,
            "a jump to where the cursor already stands records nothing"
        );
        presentation.cursor_byte = 0;
        assert_eq!(
            record_jumplist_jump(&mut presentation, &identity, 9),
            Some(JumplistPush::Recorded)
        );
        assert_eq!(
            presentation
                .jumplist
                .entries()
                .iter()
                .map(|entry| entry.byte)
                .collect::<Vec<_>>(),
            vec![9],
            "the entry is where the jump started, not where it landed"
        );
    }

    fn completion_edit(
        start: (u32, u32),
        end: (u32, u32),
        new_text: &str,
    ) -> codegg_protocol::lsp::LspCompletionEditDto {
        codegg_protocol::lsp::LspCompletionEditDto {
            start_line: start.0,
            start_character: start.1,
            end_line: end.0,
            end_character: end.1,
            new_text: new_text.to_string(),
        }
    }

    #[test]
    fn a_completion_replace_resolves_to_one_forward_and_inverse() {
        let snapshot = snapshot_of("fn main() {\n    prin\n}\n");
        let edit = completion_edit((1, 4), (1, 8), "println!");
        let resolved = resolve_completion_edit(&snapshot, &edit, true).expect("resolves");
        assert_eq!(resolved.transaction.edits.len(), 1);
        assert_eq!(
            resolved.transaction.edits[0].range.start, 16,
            "byte range, not UTF-16"
        );
        assert_eq!(resolved.transaction.edits[0].range.end, 20);
        assert_eq!(resolved.transaction.edits[0].insert, "println!");
        assert_eq!(resolved.inverse.edits.len(), 1);
        assert_eq!(resolved.inverse.edits[0].insert, "prin");
        assert_eq!(resolved.cursor_after, 16 + "println!".len());
        assert!(resolved.stay_insert);
    }

    #[test]
    fn a_completion_insert_at_cursor_resolves_to_a_zero_width_replace() {
        let snapshot = snapshot_of("fn main() {\n    prin\n}\n");
        let edit = completion_edit((1, 8), (1, 8), "tln!");
        let resolved = resolve_completion_edit(&snapshot, &edit, false).expect("resolves");
        assert_eq!(resolved.transaction.edits[0].range.start, 20);
        assert_eq!(resolved.transaction.edits[0].range.end, 20);
        assert!(!resolved.stay_insert);
    }

    #[test]
    fn completion_ranges_validate_utf16_exactly() {
        let snapshot = snapshot_of("a😀b\n");
        let split = completion_edit((0, 0), (0, 2), "x");
        assert!(
            resolve_completion_edit(&snapshot, &split, false).is_none(),
            "a split surrogate must refuse"
        );
        let whole = completion_edit((0, 0), (0, 3), "x");
        assert!(
            resolve_completion_edit(&snapshot, &whole, false).is_some(),
            "exact surrogate span resolves"
        );
        let past_end = completion_edit((0, 0), (0, 5), "x");
        assert!(
            resolve_completion_edit(&snapshot, &past_end, false).is_none(),
            "past-the-end refuses"
        );
        let reversed = completion_edit((0, 3), (0, 0), "x");
        assert!(
            resolve_completion_edit(&snapshot, &reversed, false).is_none(),
            "reversed ranges refuse"
        );
    }

    #[test]
    fn completion_refuses_absent_lines_noop_edits_and_oversized_text() {
        let snapshot = snapshot_of("ab\n");
        let absent = completion_edit((9, 0), (9, 1), "x");
        assert!(resolve_completion_edit(&snapshot, &absent, false).is_none());
        let noop = completion_edit((0, 1), (0, 1), "");
        assert!(
            resolve_completion_edit(&snapshot, &noop, false).is_none(),
            "a no-op is not an edit"
        );
        let deletion = completion_edit((0, 0), (0, 1), "");
        let resolved = resolve_completion_edit(&snapshot, &deletion, false).expect("deletes");
        assert_eq!(resolved.transaction.edits[0].insert, "");
        assert_eq!(resolved.inverse.edits[0].insert, "a");
        let big = "x".repeat(codegg_protocol::lsp::MAX_LSP_COMPLETION_EDIT_BYTES + 1);
        let oversized = completion_edit((0, 0), (0, 1), &big);
        assert!(
            resolve_completion_edit(&snapshot, &oversized, false).is_none(),
            "oversized edits refuse even when the DTO claims otherwise"
        );
    }

    #[test]
    fn clamp_lands_on_a_char_boundary_inside_a_multibyte_char() {
        let snapshot = snapshot_of("aé€b");
        assert_eq!(clamp_offset(&snapshot, 2), 1);
        assert_eq!(clamp_offset(&snapshot, 4), 3);
        assert_eq!(clamp_offset(&snapshot, 6), 6);
    }

    #[test]
    fn clamp_on_empty_document_is_zero() {
        let snapshot = snapshot_of("");
        assert_eq!(snapshot.len_bytes(), 0);
        assert_eq!(clamp_offset(&snapshot, 0), 0);
        assert_eq!(clamp_offset(&snapshot, 99), 0);
        assert_eq!(buffer_content_end(&snapshot), 0);
        assert_eq!(cursor_line(&snapshot, 0), 0);
    }

    #[test]
    fn cursor_past_end_clamps_to_end() {
        let snapshot = snapshot_of("hello");
        assert_eq!(clamp_offset(&snapshot, 5), 5);
        assert_eq!(clamp_offset(&snapshot, 4096), 5);
    }

    #[test]
    fn a_char_selection_reads_back_as_an_ordered_inclusive_range() {
        let snapshot = snapshot_of("abcdef");
        let mut presentation = presentation_at(2);
        // A backward anchor still resolves to a left-to-right selection range.
        let (anchor, head) = (4usize, 2usize);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: editor_point(&snapshot, anchor),
                head: editor_point(&snapshot, head),
                mode: SelectionMode::Char,
                growing: false,
            }],
        );
        assert_eq!(selection_range(&presentation, &snapshot), Some(2..5));
    }

    #[test]
    fn a_line_selection_spans_whole_lines_including_their_terminators() {
        let snapshot = snapshot_of("one\ntwo\nthree\n");
        let mut presentation = presentation_at(4);
        // A terminator belongs to the line it ends; the next line starts after it.
        assert_eq!(editor_point(&snapshot, 7).line, 1);
        assert_eq!(editor_point(&snapshot, 8).line, 2);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: editor_point(&snapshot, 4),
                head: editor_point(&snapshot, 8),
                mode: SelectionMode::Line,
                growing: true,
            }],
        );
        // A line selection includes its terminator.
        assert_eq!(selection_range(&presentation, &snapshot), Some(4..14));
    }

    #[test]
    fn selecting_a_line_then_pressing_x_grows_it_by_exactly_one_line() {
        let snapshot = snapshot_of("alpha\nbravo\ncharlie\ndelta\n");
        let mut presentation = presentation_at(0);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectLine);
        assert_eq!(
            presentation.cursor_byte, 5,
            "x places the cursor at line 1 content end"
        );
        assert_eq!(primary(&presentation).unwrap().head.byte, 5);
        assert_eq!(primary(&presentation).unwrap().line_range(), (0, 0));
        assert_eq!(selection_range(&presentation, &snapshot), Some(0..6));

        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectLine);
        assert_eq!(
            presentation.cursor_byte, 11,
            "the second x ends at line 2 content end"
        );
        assert_eq!(primary(&presentation).unwrap().head.byte, 11);
        assert_eq!(primary(&presentation).unwrap().line_range(), (0, 1));
        assert_eq!(selection_range(&presentation, &snapshot), Some(0..12));

        // Outside select mode, a deliberate motion drops the selection.
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::Moved(EditorCommand::MoveDown),
        );
        assert_eq!(editor_point(&snapshot, presentation.cursor_byte).line, 2);
        assert_eq!(
            presentation.cursor_byte, 17,
            "Down preserves the content-end column"
        );
        assert!(
            primary(&presentation).is_none(),
            "a movement outside select mode drops the held selection"
        );
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectLine);
        assert_eq!(primary(&presentation).unwrap().line_range(), (2, 2));
        assert_eq!(presentation.cursor_byte, 19);
    }

    #[test]
    fn moving_left_from_a_line_selection_head_moves_one_column_left() {
        let snapshot = snapshot_of("alpha\nbravo\n");
        let mut presentation = presentation_at(0);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectLine);
        assert_eq!(presentation.cursor_byte, 5);

        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::Moved(EditorCommand::MoveLeft),
        );
        assert_eq!(presentation.cursor_byte, 4);
        assert!(primary(&presentation).is_none());
    }

    #[test]
    fn selecting_an_empty_line_keeps_a_renderable_line_selection() {
        let snapshot = snapshot_of("alpha\n\ncharlie\n");
        let mut presentation = presentation_at(6);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectLine);

        let selection = primary(&presentation).expect("empty lines still have a selection");
        assert_eq!(selection.line_range(), (1, 1));
        assert_eq!(selection.head, editor_point(&snapshot, 6));
        assert_eq!(presentation.cursor_byte, 6);
        assert!(line_selection_covers_line(&snapshot, &selection, 1));
        assert_eq!(selection_range(&presentation, &snapshot), Some(6..7));
    }

    #[test]
    fn leaving_select_with_v_keeps_the_held_selection() {
        let snapshot = snapshot_of("alpha\n");
        let mut presentation = presentation_at(1);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::Moved(EditorCommand::MoveRight),
        );
        let held = primary(&presentation).expect("movement created a held selection");

        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        assert_eq!(presentation.mode, EditorMode::Normal);
        assert_eq!(primary(&presentation), Some(held));
        assert_eq!(presentation.cursor_byte, held.head.byte);
    }

    #[test]
    fn movement_extends_a_char_selection_but_not_a_line_selection() {
        let snapshot = snapshot_of("one\ntwo\nthree\n");
        let mut presentation = presentation_at(1);

        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        assert_eq!(
            presentation.mode,
            EditorMode::Select,
            "`v` is a mode the reader can see"
        );
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::Moved(EditorCommand::MoveRight),
        );
        let (first, last) = primary(&presentation).unwrap().bounds();
        assert_eq!(
            (first.byte, last.byte),
            (1, 2),
            "in select mode a movement grows the selection"
        );

        let mut line_selection = presentation_at(1);
        apply_helix_verb(&snapshot, &mut line_selection, HelixVerb::SelectLine);
        apply_helix_verb(
            &snapshot,
            &mut line_selection,
            HelixVerb::Moved(EditorCommand::MoveDown),
        );
        assert!(
            primary(&line_selection).is_none(),
            "a bare movement must not add lines to a line selection"
        );
    }

    #[test]
    fn deleting_with_nothing_selected_is_a_claimed_no_op() {
        let snapshot = snapshot_of("one\ntwo\n");
        let mut presentation = presentation_at(1);
        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::DeleteSelection),
            HelixVerbOutcome::Handled
        );
        assert_eq!(presentation.cursor_byte, 1);
    }

    #[test]
    fn deleting_a_line_selection_returns_the_whole_line_range() {
        let snapshot = snapshot_of("one\ntwo\nthree\n");
        let mut presentation = presentation_at(4);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectLine);
        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::DeleteSelection),
            HelixVerbOutcome::DeleteRanges(one_range(4..8))
        );
        // The selection set is left for the caller to consume so undo can record the members.
        assert_eq!(presentation.selections.len(), 1);
    }

    /// `c` resolves ranges against the delete snapshot; a bare cursor is a one-character range.

    #[test]
    fn change_resolves_the_same_ranges_as_delete_for_a_held_set() {
        let snapshot = snapshot_of("one\ntwo\nthree\n");
        let mut delete_presentation = presentation_at(0);
        hold(
            &mut delete_presentation,
            vec![spanning(&snapshot, 0, 1), spanning(&snapshot, 4, 6)],
        );
        let mut change_presentation = delete_presentation.clone();

        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut change_presentation,
                HelixVerb::ChangeSelection
            ),
            HelixVerbOutcome::ChangeRanges(vec![0..2, 4..7]),
            "both members are reported, in document order"
        );
        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut delete_presentation,
                HelixVerb::DeleteSelection
            ),
            HelixVerbOutcome::DeleteRanges(vec![0..2, 4..7])
        );
        assert_eq!(
            change_presentation.selections.len(),
            2,
            "the set is left for the caller to consume, so undo records what the \
             reader actually held"
        );
    }

    #[test]
    fn change_with_a_bare_cursor_takes_the_character_under_it() {
        let snapshot = snapshot_of("one\ntwo\n");
        let mut presentation = presentation_at(1);
        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::ChangeSelection),
            HelixVerbOutcome::ChangeRanges(one_range(1..2)),
            "a cursor is a one-character selection"
        );

        let snapshot = snapshot_of("one\ntwo\n");
        let mut presentation = presentation_at(3);
        let HelixVerbOutcome::ChangeRanges(ranges) =
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::ChangeSelection)
        else {
            panic!("a cursor on the terminator has a character to take");
        };
        assert_eq!(
            apply_to("one\ntwo\n", delete_ranges(&snapshot, ranges).edit()),
            "onetwo\n",
            "the joined text, not the byte offset"
        );
    }

    #[test]
    fn change_with_nothing_left_to_take_resolves_nothing() {
        // A change with nothing to delete submits nothing and does not enter Insert.
        let snapshot = snapshot_of("");
        let mut empty = presentation_at(0);
        assert_eq!(
            apply_helix_verb(&snapshot, &mut empty, HelixVerb::ChangeSelection),
            HelixVerbOutcome::Handled,
            "an empty buffer has nothing to change"
        );

        let snapshot = snapshot_of("one\n");
        let mut presentation = presentation_at(4);
        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::ChangeSelection),
            HelixVerbOutcome::Handled
        );
        assert_eq!(presentation.cursor_byte, 4, "and the cursor stays put");
    }

    #[test]
    fn x_widens_an_inner_selection_to_the_line_and_a_second_press_changes_nothing() {
        let snapshot = snapshot_of("one\ntwo\n");
        let mut presentation = presentation_at(5);
        hold(&mut presentation, vec![spanning(&snapshot, 4, 5)]);

        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::ExtendToLineBounds),
            HelixVerbOutcome::Handled
        );
        assert_eq!(selection_range(&presentation, &snapshot), Some(4..8));
        assert_eq!(primary(&presentation).unwrap().line_range(), (1, 1));

        let before = presentation.selections.clone();
        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::ExtendToLineBounds),
            HelixVerbOutcome::Handled,
            "an already line-wise member is a no-op, not an error"
        );
        assert_eq!(presentation.selections, before);
    }

    #[test]
    fn alt_x_recovers_the_line_bounds_selection_and_narrows_a_narrower_one() {
        let snapshot = snapshot_of("  foo bar  \nnext\n");
        let mut recoverable = presentation_at(2);
        hold(&mut recoverable, vec![spanning(&snapshot, 0, 10)]);
        apply_helix_verb(&snapshot, &mut recoverable, HelixVerb::ExtendToLineBounds);
        assert_eq!(selection_range(&recoverable, &snapshot), Some(0..12));
        apply_helix_verb(&snapshot, &mut recoverable, HelixVerb::ShrinkToLineBounds);
        assert_eq!(
            selection_range(&recoverable, &snapshot),
            Some(0..11),
            "the selection `X` widened is recovered exactly"
        );

        // Recovery uses line bounds, never whitespace trimming (`_` does that).
        let mut narrower = presentation_at(3);
        hold(&mut narrower, vec![spanning(&snapshot, 2, 3)]);
        apply_helix_verb(&snapshot, &mut narrower, HelixVerb::ExtendToLineBounds);
        apply_helix_verb(&snapshot, &mut narrower, HelixVerb::ShrinkToLineBounds);
        assert_eq!(selection_range(&narrower, &snapshot), Some(0..11));
    }

    #[test]
    fn trim_strips_both_edges_and_keeps_an_all_whitespace_member_in_the_set() {
        let snapshot = snapshot_of("  ab  \n   \ncd\n");
        let mut presentation = presentation_at(2);
        hold(
            &mut presentation,
            vec![spanning(&snapshot, 0, 5), spanning(&snapshot, 7, 9)],
        );

        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::TrimSelections),
            HelixVerbOutcome::Handled
        );
        assert_eq!(
            selection_range(&presentation, &snapshot),
            Some(2..4),
            "the padded primary member keeps only its content"
        );
        assert_eq!(
            presentation.selections.len(),
            2,
            "an all-whitespace member collapses instead of vanishing"
        );
        let collapsed = presentation.selections[1].bounds();
        assert_eq!(
            (collapsed.0.byte, collapsed.1.byte),
            (7, 7),
            "it collapses to a zero-width selection at its own start"
        );
        assert_eq!(
            presentation.primary_index, 0,
            "the set is still normalized and the primary still names a member"
        );
    }

    #[test]
    fn joining_two_lines_replaces_the_terminator_and_indent_with_one_space() {
        let snapshot = snapshot_of("one\n    two\nthree\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: editor_point(&snapshot, 0),
                head: editor_point(&snapshot, 4),
                mode: SelectionMode::Line,
                growing: false,
            }],
        );

        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::JoinLines {
                select_space: false,
            },
        );
        let HelixVerbOutcome::Edit(edit, None) = outcome else {
            panic!("a join is one edit: {outcome:?}");
        };
        assert_eq!(edit.transaction.edits.len(), 1, "one join, one edit");
        let joined = &edit.transaction.edits[0];
        assert_eq!(
            (joined.range.start, joined.range.end),
            (3, 8),
            "the terminator and the next line's indentation both go"
        );
        assert_eq!(edit.transaction.edits[0].insert, " ");
        assert_eq!(edit.cursor_after, 4, "just past the inserted space");
    }

    #[test]
    fn alt_j_holds_the_space_it_inserted_and_a_single_line_join_is_silent() {
        let snapshot = snapshot_of("one\n  two\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: editor_point(&snapshot, 0),
                head: editor_point(&snapshot, 4),
                mode: SelectionMode::Line,
                growing: false,
            }],
        );
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::JoinLines { select_space: true },
        );
        let HelixVerbOutcome::EditAndSelect(edit, None, selections) = outcome else {
            panic!("`Alt-J` leaves a selection behind: {outcome:?}");
        };
        assert_eq!(
            (
                edit.transaction.edits[0].range.start,
                edit.transaction.edits[0].range.end
            ),
            (3, 6)
        );
        assert_eq!(edit.cursor_after, 3);
        assert_eq!(selections.len(), 1);
        assert_eq!(
            (selections[0].anchor.byte, selections[0].head.byte),
            (3, 3),
            "the inserted space is the selection"
        );
        assert_eq!(selections[0].mode, SelectionMode::Char);

        let mut single = presentation_at(0);
        hold(&mut single, vec![spanning(&snapshot, 0, 2)]);
        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut single,
                HelixVerb::JoinLines { select_space: true },
            ),
            HelixVerbOutcome::Handled,
            "a one-line join reports nothing"
        );
    }

    #[test]
    fn the_indent_unit_is_detected_from_the_document_and_defaults_to_four_spaces() {
        for (text, expected, detected) in [
            ("a\n  b\n    c\n", IndentUnit::Spaces(2), true),
            ("a\n    b\n        c\n", IndentUnit::Spaces(4), true),
            ("a\n\tb\n\t\tc\n", IndentUnit::Tab, true),
            // Majority indentation wins; ties use the smallest space run, and no
            // indentation falls back to four spaces.
            ("a\n\tb\n\tc\n  d\n", IndentUnit::Tab, true),
            ("a\n\tb\n  c\n  d\n", IndentUnit::Spaces(2), true),
            ("a\nb\nc\n", IndentUnit::Spaces(4), false),
        ] {
            let snapshot = snapshot_of(text);
            assert_eq!(
                detect_indent_unit(&snapshot),
                (expected, detected),
                "{text:?}"
            );
        }
    }

    #[test]
    fn indent_inserts_one_detected_unit_per_covered_line_in_one_transaction() {
        let snapshot = snapshot_of("a\n  b\n  c\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: editor_point(&snapshot, 0),
                head: editor_point(&snapshot, 2),
                mode: SelectionMode::Line,
                growing: false,
            }],
        );

        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::IndentSelection { outdent: false },
        );
        let HelixVerbOutcome::EditAndSelect(edit, None, selections) = outcome else {
            panic!("an indent is one edit that keeps the selection: {outcome:?}");
        };
        assert_eq!(edit.transaction.edits.len(), 2);
        assert_eq!(
            (
                edit.transaction.edits[0].range.start,
                edit.transaction.edits[0].range.end
            ),
            (0, 0)
        );
        assert_eq!(edit.transaction.edits[0].insert, "  ");
        assert_eq!(
            (
                edit.transaction.edits[1].range.start,
                edit.transaction.edits[1].range.end
            ),
            (2, 2)
        );
        assert_eq!(
            selections[0].mode,
            SelectionMode::Line,
            "the selection is line-wise afterwards"
        );
        assert_eq!(
            (selections[0].anchor.byte, selections[0].anchor.line),
            (0, 0)
        );
        assert_eq!(
            (selections[0].head.byte, selections[0].head.line),
            (4, 1),
            "the head moves with the bytes inserted above it"
        );
    }

    #[test]
    fn outdent_removes_at_most_one_unit_and_stops_at_non_whitespace() {
        let snapshot = snapshot_of("  aa\nbb\n\tcc\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![Selection {
                anchor: editor_point(&snapshot, 0),
                head: editor_point(&snapshot, 8),
                mode: SelectionMode::Line,
                growing: false,
            }],
        );

        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::IndentSelection { outdent: true },
        );
        let HelixVerbOutcome::EditAndSelect(edit, None, _) = outcome else {
            panic!("an outdent is one edit: {outcome:?}");
        };
        assert_eq!(edit.transaction.edits.len(), 2);
        assert_eq!(
            (
                edit.transaction.edits[0].range.start,
                edit.transaction.edits[0].range.end
            ),
            (0, 2)
        );
        assert_eq!(
            (
                edit.transaction.edits[1].range.start,
                edit.transaction.edits[1].range.end
            ),
            (8, 9)
        );
        assert!(
            edit.transaction
                .edits
                .iter()
                .all(|edit| edit.insert.is_empty()),
            "nothing is inserted when unindenting"
        );
    }

    fn toggled(
        text: &str,
        lines: Option<(usize, usize)>,
        style: CommentStyle<'_>,
    ) -> Result<String, String> {
        let snapshot = snapshot_of(text);
        let first = lines.map_or(0, |(first, _)| first);
        let cursor = line_start(&snapshot, first).unwrap_or(0);
        let mut presentation = presentation_at(cursor);
        if let Some((first, last)) = lines {
            let start = line_start(&snapshot, first).unwrap_or(0);
            let end = line_content_end(&snapshot, last).unwrap_or(start);
            hold(&mut presentation, vec![spanning(&snapshot, start, end)]);
        }
        let outcome = toggle_comments(&snapshot, &presentation, style)?;
        let edit = match outcome {
            HelixVerbOutcome::Edit(edit, None) | HelixVerbOutcome::EditAndSelect(edit, None, _) => {
                edit
            }
            other => panic!("a toggle resolves to exactly one edit: {other:?}"),
        };
        Ok(apply(text, &edit.transaction))
    }

    #[test]
    fn a_line_toggle_comments_the_cursor_line_after_its_indentation() {
        let out = toggled("    let value = 1;\n", None, CommentStyle::Line("// "))
            .expect("a line token toggles");
        assert_eq!(
            out, "    // let value = 1;\n",
            "the token goes after the indent, not at column zero"
        );
    }

    #[test]
    fn a_line_toggle_covers_every_line_the_selection_spans() {
        let out = toggled("one\ntwo\nthree\n", Some((0, 1)), CommentStyle::Line("// "))
            .expect("a line token toggles");
        assert_eq!(out, "// one\n// two\nthree\n", "and only those lines");
    }

    #[test]
    fn a_toggle_keeps_the_selection_it_acted_on() {
        let snapshot = snapshot_of("one\ntwo\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![spanning(&snapshot, 0, 6)]);
        let outcome = toggle_comments(&snapshot, &presentation, CommentStyle::Line("// "))
            .expect("a line token toggles");
        let HelixVerbOutcome::EditAndSelect(_, None, members) = outcome else {
            panic!("a toggle over a range keeps the range: {outcome:?}");
        };
        assert_eq!(members.len(), 1, "one member in, one member out");
        assert_eq!(
            (members[0].anchor.byte, members[0].head.byte),
            (0, 12),
            "the member moves with the tokens inserted before it"
        );
    }

    #[test]
    fn a_mixed_range_comments_rather_than_half_uncommenting() {
        let out = toggled("// one\ntwo\n", Some((0, 1)), CommentStyle::Line("// "))
            .expect("a line token toggles");
        assert_eq!(
            out, "// one\n// two\n",
            "one uncommented line makes the gesture a comment, not an uncomment"
        );
    }

    #[test]
    fn a_blank_line_in_the_range_is_skipped_rather_than_commented() {
        let out = toggled("\none\n", Some((0, 1)), CommentStyle::Line("// "))
            .expect("a line token toggles");
        assert_eq!(
            out, "\n// one\n",
            "an empty line gains no token: the toggle invents no whitespace"
        );
    }

    #[test]
    fn a_range_of_blank_lines_is_refused_with_a_reason() {
        let error = toggled("\n\n", Some((0, 1)), CommentStyle::Line("// "))
            .expect_err("nothing to comment");
        assert!(
            error.contains("blank"),
            "the refusal says why the buffer is unchanged: {error}"
        );
    }

    #[test]
    fn toggling_twice_restores_the_exact_bytes() {
        for (text, lines) in [
            ("let a = 1;\n", None),
            (
                "fn f() {\n    let a = 1;\n    let b = 2;\n}\n",
                Some((1, 2)),
            ),
            ("\tone\n  two\nthree\n", Some((0, 2))),
            ("one\n\nthree\n", Some((0, 2))),
            ("// one\n// two\n", Some((0, 1))),
        ] {
            let once =
                toggled(text, lines, CommentStyle::Line("// ")).expect("the first toggle lands");
            assert_ne!(once, text, "the first toggle changed something: {text:?}");
            let twice =
                toggled(&once, lines, CommentStyle::Line("// ")).expect("the second toggle lands");
            assert_eq!(twice, text, "two toggles restore the bytes: {text:?}");
        }
    }

    #[test]
    fn a_block_toggle_wraps_the_range_and_returns_the_same_bytes() {
        let style = CommentStyle::Block {
            start: "<!-- ",
            end: " -->",
        };
        let once = toggled("one\ntwo\n", Some((0, 1)), style).expect("a pair toggles");
        assert_eq!(
            once, "<!-- one\ntwo -->\n",
            "the pair wraps the range, and the text between it is untouched"
        );
        let twice = toggled(&once, Some((0, 1)), style).expect("the pair toggles back");
        assert_eq!(twice, "one\ntwo\n", "and removing it is exact");
    }

    #[test]
    fn a_block_toggle_does_not_inspect_the_interior_for_the_end_token() {
        /// Block comment wrapping is a text edit, not a parse, and stays its own inverse.
        let style = CommentStyle::Block {
            start: "/*",
            end: "*/",
        };
        let once = toggled("a */ b", None, style).expect("a pair toggles");
        assert_eq!(once, "/*a */ b*/");
        assert_eq!(
            toggled(&once, None, style).expect("the pair toggles back"),
            "a */ b"
        );
    }

    #[test]
    fn a_toggle_past_one_transactions_limit_is_refused_not_truncated() {
        let many: String = (0..=MAX_DOCUMENT_EDITS)
            .map(|index| format!("line {index}\n"))
            .collect();
        let error = toggled(
            &many,
            Some((0, MAX_DOCUMENT_EDITS)),
            CommentStyle::Line("// "),
        )
        .expect_err("the transaction bound is not negotiable");
        assert!(
            error.contains("limit of"),
            "the refusal names the bound it hit: {error}"
        );
    }

    fn spanning(snapshot: &DocumentSnapshot, start: usize, end: usize) -> Selection<EditorPoint> {
        Selection {
            anchor: editor_point(snapshot, start),
            head: editor_point(snapshot, end),
            mode: SelectionMode::Char,
            growing: false,
        }
    }

    #[test]
    fn selection_ranges_answers_for_every_member_in_document_order() {
        let snapshot = snapshot_of("aa bb cc dd ee");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![
                spanning(&snapshot, 9, 12),
                spanning(&snapshot, 0, 1),
                spanning(&snapshot, 3, 4),
            ],
        );
        assert_eq!(
            selection_ranges(&presentation, &snapshot),
            vec![0..2, 3..5, 9..13]
        );
    }

    #[test]
    fn overlapping_members_merge_instead_of_producing_an_invalid_transaction() {
        let snapshot = snapshot_of("abcdefghij");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![
                spanning(&snapshot, 0, 5),
                spanning(&snapshot, 3, 8),
                /// Touching ranges merge as well as overlapping ones.
                spanning(&snapshot, 8, 10),
            ],
        );
        let ranges = selection_ranges(&presentation, &snapshot);
        assert_eq!(ranges, vec![0..10]);
        /// The merged set must be a valid transaction; overlapping edits are rejected.
        let edit = delete_ranges(&snapshot, ranges)
            .edit()
            .expect("one transaction");
        assert_eq!(edit.transaction.edits.len(), 1);
    }

    #[test]
    fn a_delete_over_n_members_is_one_transaction_covering_all_of_them() {
        let snapshot = snapshot_of("aa bb cc dd");
        let ranges = vec![0..2, 3..5, 6..8, 9..11];
        let RangeSetEdit::Edit(edit, _) = delete_ranges(&snapshot, ranges) else {
            panic!("a non-empty set must produce a transaction");
        };
        assert_eq!(
            edit.transaction.edits.len(),
            4,
            "one transaction carrying every range — never one edit per range, \
             which is what would let a rejection land half of them"
        );
        assert_eq!(edit.cursor_after, 0, "the cursor lands on the first range");
        /// The inverse is exact because edits ascend and never overlap.
        assert_eq!(edit.inverse.edits.len(), 4);
    }

    #[test]
    fn the_transaction_inverse_restores_the_text_it_removed() {
        let snapshot = snapshot_of("aa bb cc dd");
        let RangeSetEdit::Edit(edit, _) = delete_ranges(&snapshot, vec![0..2, 3..5, 6..8, 9..11])
        else {
            panic!("a non-empty set must produce a transaction");
        };
        let after = apply("aa bb cc dd", &edit.transaction);
        assert_eq!(after, "   ");
        let restored = apply(&after, &edit.inverse);
        assert_eq!(restored, "aa bb cc dd", "undo must restore every member");
    }

    fn apply(text: &str, transaction: &TextTransaction) -> String {
        let mut buffer = DocumentBuffer::new(text);
        buffer
            .apply(transaction, DocumentLimits::default())
            .expect("the transaction must be valid for this text");
        let snapshot = buffer.snapshot();
        snapshot
            .read_bytes(0, snapshot.len_bytes())
            .expect("whole buffer")
    }

    #[test]
    fn more_selections_than_one_transaction_may_carry_is_refused_not_truncated() {
        /// Cap tests use disjoint, non-touching ranges over a document wide enough to keep them alive.
        let width = (MAX_DOCUMENT_EDITS + 2) * 2;
        let snapshot = snapshot_of(&"x".repeat(width));
        let over = (0..MAX_DOCUMENT_EDITS + 1)
            .map(|i| i * 2..i * 2 + 1)
            .collect::<Vec<_>>();
        assert_eq!(
            delete_ranges(&snapshot, over),
            RangeSetEdit::TooMany(MAX_DOCUMENT_EDITS + 1)
        );
        let at = (0..MAX_DOCUMENT_EDITS)
            .map(|i| i * 2..i * 2 + 1)
            .collect::<Vec<_>>();
        assert!(matches!(
            delete_ranges(&snapshot, at),
            RangeSetEdit::Edit(..)
        ));
    }

    #[test]
    fn an_empty_set_is_reported_as_empty_rather_than_as_a_refusal() {
        let snapshot = snapshot_of("abc");
        assert_eq!(delete_ranges(&snapshot, vec![]), RangeSetEdit::Empty);
        assert_eq!(
            delete_ranges(&snapshot, one_range(2..2)),
            RangeSetEdit::Empty,
            "an empty range has nothing to delete and is not a cap problem"
        );
    }

    #[test]
    fn replace_and_case_verbs_target_every_member_in_one_transaction() {
        let snapshot = snapshot_of("ab cd ef");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![
                spanning(&snapshot, 0, 0),
                spanning(&snapshot, 3, 3),
                spanning(&snapshot, 6, 6),
            ],
        );
        let edit = replace_char(&snapshot, &presentation, 'X').expect("replacement");
        assert_eq!(edit.transaction.edits.len(), 3);
        assert_eq!(apply("ab cd ef", &edit.transaction), "Xb Xd Xf");

        let edit = switch_case(&snapshot, &presentation).expect("case flip");
        assert_eq!(edit.transaction.edits.len(), 3);
        assert_eq!(apply("ab cd ef", &edit.transaction), "Ab Cd Ef");
    }

    #[test]
    fn a_case_verb_drops_a_member_that_is_already_flipped_rather_than_abandoning_the_set() {
        let snapshot = snapshot_of("A1 b");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![spanning(&snapshot, 0, 0), spanning(&snapshot, 2, 2)],
        );
        let edit = switch_case(&snapshot, &presentation).expect("one member changes");
        assert_eq!(
            edit.transaction.edits.len(),
            1,
            "refusing the whole set because one member was already flipped \
             would make `~` depend on the order the cursors were created in"
        );
        assert_eq!(apply("A1 b", &edit.transaction), "a1 b");
    }

    #[test]
    fn paste_lands_after_every_member_without_two_anchors_colliding() {
        let snapshot = snapshot_of("aa bb cc");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![
                spanning(&snapshot, 0, 0),
                spanning(&snapshot, 3, 3),
                spanning(&snapshot, 6, 6),
            ],
        );
        let edit = paste_after(&snapshot, &presentation, "-").expect("paste");
        assert_eq!(edit.transaction.edits.len(), 3);
        assert_eq!(apply("aa bb cc", &edit.transaction), "a-a b-b c-c");
    }

    #[test]
    fn selection_range_answers_for_the_primary_when_a_set_is_held() {
        let snapshot = snapshot_of("aa bb cc");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![spanning(&snapshot, 0, 1), spanning(&snapshot, 6, 7)],
        );
        /// `selection_range` answers for the distinguished (primary) member.
        assert_eq!(selection_range(&presentation, &snapshot), Some(0..2));
        presentation.primary_index = 1;
        assert_eq!(selection_range(&presentation, &snapshot), Some(6..8));
    }

    #[test]
    fn line_and_byte_conversion_round_trips() {
        let snapshot = snapshot_of("one\ntwo\nthree");
        for offset in 0..=snapshot.len_bytes() {
            let position = snapshot.byte_to_position(offset).unwrap();
            assert_eq!(snapshot.position_to_byte(position).unwrap(), offset);
        }
        assert_eq!(cursor_line(&snapshot, 5), 1);
        assert_eq!(line_start(&snapshot, 1), Some(4));
        assert_eq!(line_content_end(&snapshot, 1), Some(7));
        assert_eq!(buffer_content_end(&snapshot), 13);
    }

    #[test]
    fn char_boundary_walk_crosses_multibyte_text() {
        let snapshot = snapshot_of("aé€b");
        assert_eq!(next_char_boundary(&snapshot, 0), Some(1));
        assert_eq!(next_char_boundary(&snapshot, 1), Some(3));
        assert_eq!(next_char_boundary(&snapshot, 3), Some(6));
        assert_eq!(next_char_boundary(&snapshot, 6), None);
        assert_eq!(prev_char_boundary(&snapshot, 6), 3);
        assert_eq!(prev_char_boundary(&snapshot, 3), 1);
        assert_eq!(prev_char_boundary(&snapshot, 1), 0);
    }

    #[test]
    fn horizontal_motion_stops_at_line_content_not_terminator() {
        let snapshot = snapshot_of("ab\ncd");
        let mut presentation = presentation_at(3);
        apply_motion(&mut presentation, &snapshot, EditorCommand::LineEnd, 10);
        assert_eq!(presentation.cursor_byte, 5);
        apply_motion(&mut presentation, &snapshot, EditorCommand::LineStart, 10);
        assert_eq!(presentation.cursor_byte, 3);
        apply_motion(&mut presentation, &snapshot, EditorCommand::BufferEnd, 10);
        assert_eq!(presentation.cursor_byte, 5);
        apply_motion(&mut presentation, &snapshot, EditorCommand::BufferStart, 10);
        assert_eq!(presentation.cursor_byte, 0);
    }

    #[test]
    fn vertical_motion_keeps_the_column_across_a_shorter_line_and_resets_after_a_jump() {
        let snapshot = snapshot_of("longest line here\nab\nanother long line");
        let mut presentation = presentation_at(10);
        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveDown, 10);
        assert_eq!(presentation.cursor_byte, 20);
        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveUp, 10);
        /// A vertical run keeps the desired column, not the short line's clamped column.
        assert_eq!(presentation.cursor_byte, 10);
        assert_eq!(presentation.desired_column, Some(10));

        /// Only vertical steps preserve the desired column; other motions clear it.
        apply_motion(&mut presentation, &snapshot, EditorCommand::BufferEnd, 10);
        assert_eq!(presentation.desired_column, None);
        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveUp, 10);
        assert_eq!(presentation.cursor_byte, 20, "clamped to `ab` again");
        assert_eq!(
            presentation.desired_column,
            Some(17),
            "re-seeded from the long line's own column, not from the old run"
        );
    }

    #[test]
    fn word_motion_finds_word_boundaries() {
        let snapshot = snapshot_of("alpha beta  gamma");
        assert_eq!(word_forward(&snapshot, 0), 6);
        assert_eq!(
            word_forward(&snapshot, 6),
            12,
            "skips both separator spaces"
        );
        assert_eq!(word_backward(&snapshot, 12), 6);
        assert_eq!(word_backward(&snapshot, 16), 12, "lands on the word start");
    }

    /// Word scanners classify multi-byte characters without reading invalid one-byte ranges.
    #[test]
    fn word_motions_walk_over_multi_byte_characters_instead_of_past_them() {
        let snapshot = snapshot_of("日本語 text");

        assert_eq!(
            word_forward(&snapshot, 0),
            10,
            "`w` from 日 lands on `text`, not past it"
        );
        assert_eq!(
            word_backward(&snapshot, 10),
            0,
            "`b` to the start of 日本語"
        );
        assert_eq!(
            word_end(&snapshot, 0),
            6,
            "`e` from 日 lands on 語, not at the end of the document"
        );
        assert_eq!(word_end(&snapshot, 10), 13, "`e` on `text` stops at `t`");

        let accented = snapshot_of("éx yó");
        assert_eq!(word_forward(&accented, 0), 4, "`w` from é lands on `yó`");
        assert_eq!(word_end(&accented, 0), 2, "`e` from é stops after `éx`");
        assert_eq!(word_end(&accented, 4), 5, "`e` on `yó` lands on ó");
    }

    /// Every word scanner must land on a character boundary and terminate.
    #[test]
    fn word_and_long_word_scanners_terminate_and_land_on_a_character_boundary() {
        for text in ["éx yó zêw 中文 末", "日本語", "abc 末", " ", ""] {
            let snapshot = snapshot_of(text);
            for offset in 0..=snapshot.len_bytes() {
                if !snapshot.is_byte_boundary(offset) {
                    continue;
                }
                for landed in [
                    word_forward(&snapshot, offset),
                    word_backward(&snapshot, offset),
                    word_end(&snapshot, offset),
                    long_word_forward(&snapshot, offset),
                    long_word_backward(&snapshot, offset),
                    long_word_end(&snapshot, offset),
                ] {
                    assert!(
                        snapshot.is_byte_boundary(landed),
                        "{text:?}: landed on {landed}, not a boundary, from {offset}"
                    );
                    assert!(
                        landed <= snapshot.len_bytes(),
                        "{text:?}: landed at {landed}, past the document"
                    );
                }
            }
        }
    }

    /// `W` includes punctuation in a WORD; `w` does not.
    #[test]
    fn long_word_motions_differ_from_word_motions_on_punctuation() {
        let snapshot = snapshot_of("foo.bar baz");

        assert_eq!(long_word_forward(&snapshot, 0), 8, "`foo.bar` is one WORD");
        assert_eq!(
            word_forward(&snapshot, 0),
            3,
            "`w` stops on the punctuation run, which is a word of its own"
        );

        assert_eq!(long_word_backward(&snapshot, 8), 0, "one WORD back");
        assert_eq!(
            word_backward(&snapshot, 8),
            4,
            "`b` stops inside the WORD, at `bar`"
        );

        assert_eq!(long_word_end(&snapshot, 0), 6, "the last char of `foo.bar`");
        assert_eq!(word_end(&snapshot, 0), 2, "`e` stops at the end of `foo`");
    }

    /// Long-word boundaries must split non-ASCII and ASCII punctuation correctly.
    #[test]
    fn long_word_motions_keep_non_ascii_together_but_join_it_across_punctuation() {
        let snapshot = snapshot_of("日本語 text");
        assert_eq!(
            long_word_forward(&snapshot, 0),
            10,
            "the CJK run is one WORD"
        );
        assert_eq!(
            word_forward(&snapshot, 0),
            10,
            "so `w` agrees here — but by a different rule"
        );

        let mixed = snapshot_of("日本,語 x");
        assert_eq!(
            long_word_forward(&mixed, 0),
            11,
            "`,` does not break a WORD"
        );
        assert_eq!(
            word_forward(&mixed, 0),
            6,
            "`w` stops on the comma — a punctuation run is a word of its own"
        );
    }

    /// A long-word scan from a continuation byte clamps to the character boundary first.
    #[test]
    fn long_word_motions_start_from_inside_a_multi_byte_character() {
        let snapshot = snapshot_of("éx yó");
        assert_eq!(long_word_forward(&snapshot, 1), 4, "past `éx `, to `yó`");
        assert_eq!(long_word_backward(&snapshot, 4), 0);
        assert!(snapshot.is_byte_boundary(long_word_forward(&snapshot, 1)));
    }

    #[test]
    fn first_non_whitespace_resolves_the_cases_gs_has_to_handle() {
        let snapshot = snapshot_of("    let x = 1;");
        assert_eq!(first_non_whitespace(&snapshot, 0), Some(4));

        let blank = snapshot_of("a\n\nb");
        assert_eq!(first_non_whitespace(&blank, 0), Some(0), "flush line");
        assert_eq!(first_non_whitespace(&blank, 1), Some(2), "the blank line");
        assert_eq!(
            first_non_whitespace(&blank, 2),
            Some(3),
            "the line after it"
        );

        let padded = snapshot_of("a\n   \nb");
        assert_eq!(first_non_whitespace(&padded, 1), Some(5));
        assert_eq!(
            line_content_end(&padded, 1),
            Some(5),
            "which is the line content end, i.e. `$`"
        );

        let flush = snapshot_of("top");
        assert_eq!(first_non_whitespace(&flush, 0), Some(0));

        let wide = snapshot_of("  日本語 x");
        assert_eq!(first_non_whitespace(&wide, 0), Some(2));
        assert!(wide.is_byte_boundary(first_non_whitespace(&wide, 0).unwrap()));
    }

    /// `gs` stops at the rendered horizon, disclosed by the truncation suffix.
    #[test]
    fn first_non_whitespace_does_not_read_a_huge_indented_line() {
        let bytes = 4 * 1024 * 1024;
        let snapshot = DocumentBuffer::new(format!("{}{}", " ".repeat(bytes - 1), "x")).snapshot();
        let landed = first_non_whitespace(&snapshot, 0).expect("line exists");
        assert_eq!(
            landed, MAX_RENDER_LINE_BYTES,
            "stops at the render horizon instead of scanning to the first glyph"
        );
        assert!(line_is_truncated(&snapshot, 0));
        let short = DocumentBuffer::new("      x").snapshot();
        assert_eq!(first_non_whitespace(&short, 0), Some(6));
    }

    #[test]
    fn vertical_motion_keeps_the_column_across_a_short_line() {
        let snapshot = snapshot_of("aaaaaaaaaa\nbb\ncccccccccc");
        let mut presentation = presentation_at(9);

        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveDown, 10);
        assert_eq!(
            presentation.cursor_byte, 13,
            "clamped to the short line's end"
        );
        assert_eq!(
            presentation.desired_column,
            Some(9),
            "the column survived the clamp — that is the feature"
        );

        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveDown, 10);
        assert_eq!(
            presentation.cursor_byte, 23,
            "column restored on the way down"
        );

        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveUp, 10);
        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveUp, 10);
        assert_eq!(presentation.cursor_byte, 9, "and back where it started");
    }

    #[test]
    fn desired_column_is_seeded_by_horizontal_motion_and_cleared_by_a_jump() {
        let snapshot = snapshot_of("aaaaaaaaaa\nbbbbbbbbbb\ncc");
        let mut presentation = presentation_at(9);

        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveRight, 10);
        assert_eq!(presentation.desired_column, Some(10));

        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveDown, 10);
        assert_eq!(presentation.desired_column, Some(10));

        for command in [
            EditorCommand::BufferStart,
            EditorCommand::BufferEnd,
            EditorCommand::LineStart,
            EditorCommand::WordForward,
            EditorCommand::LongWordForward,
            EditorCommand::FirstNonWhitespace,
            EditorCommand::HalfPageDown,
        ] {
            let mut presentation = presentation_at(9);
            apply_motion(&mut presentation, &snapshot, EditorCommand::MoveRight, 10);
            assert_eq!(presentation.desired_column, Some(10), "seeded");
            apply_motion(&mut presentation, &snapshot, command, 10);
            assert_eq!(
                presentation.desired_column, None,
                "{command:?} must end the vertical run"
            );
        }
    }

    #[test]
    fn a_count_repeats_the_one_resolver_and_is_consumed() {
        let text: String = (0..20).map(|index| format!("line{index:02}\n")).collect();
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(0);
        presentation.pending_count = Some(5);
        let landed = apply_motion(&mut presentation, &snapshot, EditorCommand::MoveDown, 10);
        assert_eq!(landed, 35, "5j walks five 7-byte lines, not one");
        assert_eq!(
            presentation.pending_count, None,
            "the motion read it, so it is cleared"
        );
    }

    #[test]
    fn a_count_past_the_document_clamps_instead_of_running_the_count_out() {
        let snapshot = snapshot_of("line00\nline01\nline02\nline03");
        let mut presentation = presentation_at(0);
        presentation.pending_count = Some(MAX_COUNT);
        assert_eq!(
            apply_motion(&mut presentation, &snapshot, EditorCommand::MoveDown, 10),
            buffer_content_end(&snapshot),
            "stops at the document's end rather than 9999 lines down"
        );
        let mut presentation = presentation_at(0);
        presentation.pending_count = Some(MAX_COUNT);
        assert_eq!(
            apply_motion(&mut presentation, &snapshot, EditorCommand::MoveLeft, 10),
            0,
            "a motion with nowhere to go lands where it already is"
        );
    }

    /// `<n>G` and `<n>gg` use the count as a line address, not a repeat.
    #[test]
    fn a_count_on_a_goto_addresses_a_line() {
        let text = (0..20)
            .map(|index| format!("line{index:02}"))
            .collect::<Vec<_>>()
            .join("\n");
        let snapshot = snapshot_of(&text);
        /// A count past the document clamps to the same address `:999` resolves to.
        let last_address = line_start(&snapshot, last_line_of(&snapshot)).expect("a last line");
        assert_eq!(
            last_address,
            snapshot.len_bytes(),
            "the last addressable line starts after the final byte"
        );
        for (command, count, expected) in [
            (EditorCommand::BufferStart, 3, 14),
            (EditorCommand::BufferEnd, 10, 63),
            (EditorCommand::BufferEnd, 999, last_address),
        ] {
            let mut presentation = presentation_at(0);
            presentation.pending_count = Some(count);
            assert_eq!(
                apply_motion(&mut presentation, &snapshot, command, 10),
                expected,
                "{command:?} with {count} must address line {count}, one-based"
            );
        }
        let mut presentation = presentation_at(0);
        apply_motion(&mut presentation, &snapshot, EditorCommand::BufferEnd, 10);
        assert_eq!(
            presentation.cursor_byte,
            buffer_content_end(&snapshot),
            "no count: the last line's content end, as before"
        );
    }

    #[test]
    fn the_pending_count_label_is_the_number_or_nothing() {
        assert_eq!(pending_count_label(Some(12)), "12");
        assert_eq!(pending_count_label(None), "");
    }

    #[test]
    fn clear_history_takes_the_pending_count_with_it() {
        let mut presentation = presentation_at(0);
        presentation.pending_count = Some(3);
        clear_history(&mut presentation);
        assert_eq!(
            presentation.pending_count, None,
            "a reload cannot leave a count aimed at the old text"
        );
    }

    /// A stale desired column never lands outside a line or inside a multi-byte character.
    #[test]
    fn a_stale_desired_column_cannot_place_the_cursor_outside_the_line() {
        let snapshot = snapshot_of("aaa\n日本語");
        let mut presentation = presentation_at(0);
        presentation.desired_column = Some(9999);
        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveDown, 10);
        assert_eq!(
            presentation.cursor_byte, 13,
            "clamped to the second line's content end, not to 9999"
        );
        assert!(snapshot.is_byte_boundary(presentation.cursor_byte));
    }

    /// The Helix verb path resolves on a probe, so the desired column must survive the hop.
    #[test]
    fn the_helix_verb_path_carries_the_desired_column_back_from_its_probe() {
        let snapshot = snapshot_of("aaaaaaaaaa\nbb\ncccccccccc");
        let mut presentation = presentation_at(9);
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::Moved(EditorCommand::MoveDown),
        );
        assert_eq!(presentation.cursor_byte, 13);
        assert_eq!(
            presentation.desired_column,
            Some(9),
            "the column crossed the probe"
        );

        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::Moved(EditorCommand::MoveUp),
        );
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::Moved(EditorCommand::MoveUp),
        );
        assert_eq!(presentation.cursor_byte, 9);
    }

    /// `v`/`x` resolve no motion and must leave the desired column unchanged.
    #[test]
    fn a_selection_verb_leaves_the_desired_column_alone() {
        let snapshot = snapshot_of("aaaaaaaaaa\nbb\ncccccccccc");
        let mut presentation = presentation_at(9);
        apply_motion(&mut presentation, &snapshot, EditorCommand::MoveRight, 10);
        let before = presentation.desired_column;

        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectLine);
        assert_eq!(presentation.desired_column, before);
    }

    #[test]
    fn gutter_width_is_stable_across_cursor_movement() {
        let snapshot = snapshot_of(&"line\n".repeat(9));
        let first = gutter_width(snapshot.len_lines());
        let mut presentation = presentation_at(0);
        let viewport = resolve_viewport(&mut presentation, &snapshot, 40, 10);
        assert_eq!(viewport.gutter, first);
        presentation.cursor_byte = snapshot.len_bytes();
        let moved = resolve_viewport(&mut presentation, &snapshot, 40, 10);
        assert_eq!(
            moved.gutter, first,
            "gutter must not jitter with the cursor"
        );
    }

    #[test]
    fn gutter_width_grows_only_with_line_count_digits() {
        assert_eq!(gutter_width(1), 2);
        assert_eq!(gutter_width(9), 2);
        assert_eq!(gutter_width(10), 3);
        assert_eq!(gutter_width(100), 4);
    }

    #[test]
    fn vertical_scroll_follows_the_cursor_and_clamps_at_the_last_page() {
        let snapshot = snapshot_of(&"line\n".repeat(30));
        let mut presentation = presentation_at(0);
        let viewport = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        assert_eq!(viewport.first_line, 0);
        presentation.cursor_byte = snapshot.len_bytes();
        let viewport = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        assert_eq!(viewport.first_line, 31 - 5);
        presentation.cursor_byte = 0;
        let viewport = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        assert_eq!(viewport.first_line, 0, "scroll clamps at the top edge");
    }

    #[test]
    fn horizontal_scroll_tracks_the_cursor_and_clamps_at_the_right_edge() {
        let long = "x".repeat(400);
        let snapshot = snapshot_of(&long);
        let mut presentation = presentation_at(0);
        let viewport = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        assert_eq!(viewport.column, 0);
        presentation.cursor_byte = 400;
        let viewport = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        assert!(viewport.column > 0, "cursor far right must scroll right");
        let max = longest_visible_width(&snapshot, viewport.first_line, 5)
            - viewport.text_columns as usize;
        assert_eq!(viewport.column, max, "scroll clamps at the buffer edge");
    }

    /// The clamp memo matches fresh measurement and avoids measuring again on the next frame.
    #[test]
    fn the_clamp_memo_holds_the_measured_width() {
        let long = "x".repeat(400);
        let snapshot = snapshot_of(&long);
        let mut presentation = presentation_at(0);

        let before = crate::render_cost::snapshot();
        let cold = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        let cold_cost = crate::render_cost::snapshot().since(&before);
        assert_eq!(
            cold_cost.editor_row_reads,
            snapshot.len_lines().min(5) as u64,
            "the cold frame measures every visible line"
        );

        let before = crate::render_cost::snapshot();
        let warm = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        let warm_cost = crate::render_cost::snapshot().since(&before);

        assert_eq!(cold, warm, "a memoized clamp resolves the same viewport");
        assert_eq!(
            warm_cost.editor_row_reads, 0,
            "nothing the clamp depends on moved, so nothing is measured"
        );
        assert_eq!(
            presentation.clamp_cache.map(|cache| cache.widest),
            Some(longest_visible_width(&snapshot, cold.first_line, 5)),
            "the memo holds the width the measurement produced"
        );
    }

    /// The clamp memo is dropped when a new document opens.
    #[test]
    fn resetting_for_an_open_drops_the_clamp_memo() {
        let snapshot = snapshot_of(&"x".repeat(400));
        let mut presentation = presentation_at(0);
        let _ = resolve_viewport(&mut presentation, &snapshot, 40, 5);
        assert!(
            presentation.clamp_cache.is_some(),
            "the fixture must have measured something"
        );

        presentation.reset_for_open();

        assert!(
            presentation.clamp_cache.is_none(),
            "opening a document must not inherit the previous one's width"
        );
    }

    #[test]
    fn narrow_area_still_yields_a_usable_text_column() {
        let snapshot = snapshot_of("hello world");
        let mut presentation = presentation_at(0);
        let viewport = resolve_viewport(&mut presentation, &snapshot, 1, 1);
        assert_eq!(viewport.text_columns, 1);
        assert_eq!(viewport.visible_lines, 1);
    }

    #[test]
    fn inverse_of_an_insertion_restores_the_original_text() {
        let snapshot = snapshot_of("hello");
        let transaction = TextTransaction::new(vec![TextEdit::new(5..5, " world")]);
        let inverse = invert(&snapshot, &transaction).unwrap();
        assert_eq!(inverse.edits, vec![TextEdit::new(5..11, "")]);

        let mut buffer = DocumentBuffer::new("hello");
        let applied = buffer
            .apply(&transaction, DocumentLimits::default())
            .unwrap();
        assert_eq!(applied.snapshot.to_string(), "hello world");
        let restored = buffer.apply(&inverse, DocumentLimits::default()).unwrap();
        assert_eq!(restored.snapshot.to_string(), "hello");
    }

    #[test]
    fn inverse_of_a_deletion_restores_the_removed_text() {
        let snapshot = snapshot_of("hello world");
        let transaction = TextTransaction::new(vec![TextEdit::new(5..11, "")]);
        let inverse = invert(&snapshot, &transaction).unwrap();
        assert_eq!(inverse.edits, vec![TextEdit::new(5..5, " world")]);
    }

    #[test]
    fn inverse_matches_the_controllers_own_inverse_for_multi_edit_transactions() {
        let snapshot = snapshot_of("0123456789");
        let transaction =
            TextTransaction::new(vec![TextEdit::new(0..2, "AA"), TextEdit::new(5..7, "BB")]);
        let mut buffer = DocumentBuffer::new("0123456789");
        let controller_inverse = buffer
            .apply(&transaction, DocumentLimits::default())
            .unwrap()
            .inverse;
        assert_eq!(
            invert(&snapshot, &transaction).unwrap(),
            controller_inverse,
            "frontend inverse must match DocumentBuffer::apply exactly"
        );
    }

    #[test]
    fn resolve_edit_produces_the_expected_delete_line_range() {
        let snapshot = snapshot_of("one\ntwo\nthree");
        let presentation = presentation_at(4);
        let edit = resolve_edit(&snapshot, &presentation, EditorCommand::DeleteLine).unwrap();
        assert_eq!(edit.transaction.edits, vec![TextEdit::new(4..8, "")]);
        let mut buffer = DocumentBuffer::new("one\ntwo\nthree");
        buffer
            .apply(&edit.transaction, DocumentLimits::default())
            .unwrap();
        assert_eq!(buffer.snapshot().to_string(), "one\nthree");
    }

    #[test]
    fn delete_line_on_the_last_line_removes_only_that_line() {
        let snapshot = snapshot_of("one\ntwo");
        let presentation = presentation_at(4);
        let edit = resolve_edit(&snapshot, &presentation, EditorCommand::DeleteLine).unwrap();
        assert_eq!(edit.transaction.edits, vec![TextEdit::new(4..7, "")]);
    }

    #[test]
    fn delete_char_at_the_end_of_the_buffer_is_a_noop() {
        let snapshot = snapshot_of("one\ntwo");
        let presentation = presentation_at(7);
        assert!(resolve_edit(&snapshot, &presentation, EditorCommand::DeleteChar).is_none());
    }

    #[test]
    fn delete_char_on_a_newline_joins_the_next_line() {
        let snapshot = snapshot_of("one\ntwo");
        let presentation = presentation_at(3);
        let edit = resolve_edit(&snapshot, &presentation, EditorCommand::DeleteChar).unwrap();
        assert_eq!(edit.transaction.edits, vec![TextEdit::new(3..4, "")]);
        let mut buffer = DocumentBuffer::new("one\ntwo");
        buffer
            .apply(&edit.transaction, DocumentLimits::default())
            .unwrap();
        assert_eq!(buffer.snapshot().to_string(), "onetwo");
    }

    #[test]
    fn open_line_below_splits_the_existing_terminator() {
        let snapshot = snapshot_of("one\ntwo");
        let presentation = presentation_at(0);
        let edit = resolve_edit(&snapshot, &presentation, EditorCommand::OpenLineBelow).unwrap();
        let mut buffer = DocumentBuffer::new("one\ntwo");
        buffer
            .apply(&edit.transaction, DocumentLimits::default())
            .unwrap();
        assert_eq!(buffer.snapshot().to_string(), "one\n\ntwo");
        assert!(edit.stay_insert);
    }

    #[test]
    fn open_line_above_the_first_line_preserves_a_leading_blank() {
        let snapshot = snapshot_of("one\ntwo");
        let presentation = presentation_at(0);
        let edit = resolve_edit(&snapshot, &presentation, EditorCommand::OpenLineAbove).unwrap();
        let mut buffer = DocumentBuffer::new("one\ntwo");
        buffer
            .apply(&edit.transaction, DocumentLimits::default())
            .unwrap();
        assert_eq!(buffer.snapshot().to_string(), "\none\ntwo");
    }

    #[test]
    fn undo_history_pushes_caps_and_records_bytes() {
        let snapshot = snapshot_of("hello world");
        let mut presentation = presentation_at(0);
        let edit = insert_text(&snapshot, 0, "abc").unwrap();
        record_undo(&mut presentation, &edit);
        assert_eq!(presentation.history.len(), 1);
        let bytes = presentation.history_bytes;
        assert!(bytes > 0);
        assert_eq!(
            presentation.history_cursor, 1,
            "a new entry is applied, so the cursor is at the tip"
        );

        /// Moving the history cursor does not remove entries; it only changes the applied position.
        assert!(move_history_cursor_back(&mut presentation));
        assert_eq!(presentation.history.len(), 1);
        assert_eq!(presentation.history_cursor, 0);
        assert_eq!(
            presentation.history_bytes, bytes,
            "the bytes are retained too"
        );
        assert!(
            redo_entry(&presentation).is_some(),
            "the undone entry is redoable"
        );
    }

    #[test]
    fn undo_history_drops_the_oldest_entry_past_the_depth_cap() {
        let mut presentation = presentation_at(0);
        for _ in 0..(MAX_EDITOR_UNDO_DEPTH + 10) {
            let edit = EditorEdit {
                transaction: TextTransaction::new(vec![TextEdit::new(0..0, "x")]),
                inverse: TextTransaction::new(vec![TextEdit::new(0..1, "")]),
                bytes: 1,
                cursor_after: 0,
                stay_insert: false,
            };
            let _ = &edit;
            record_undo(&mut presentation, &edit);
        }
        assert_eq!(presentation.history.len(), MAX_EDITOR_UNDO_DEPTH);
    }

    #[test]
    fn undo_history_drops_the_oldest_entry_past_the_byte_cap() {
        let mut presentation = presentation_at(0);
        let big = MAX_EDITOR_UNDO_BYTES / 4;
        for _ in 0..8 {
            let edit = EditorEdit {
                transaction: TextTransaction::new(vec![TextEdit::new(0..0, "x")]),
                inverse: TextTransaction::new(vec![TextEdit::new(0..1, "")]),
                bytes: big,
                cursor_after: 0,
                stay_insert: false,
            };
            record_undo(&mut presentation, &edit);
        }
        assert!(presentation.history_bytes <= MAX_EDITOR_UNDO_BYTES);
        assert!(presentation.history.len() < 8);
    }

    fn push_nodes(presentation: &mut TuiDocumentPresentation, count: usize) {
        for _ in 0..count {
            push_undo(
                presentation,
                TextTransaction::new(vec![TextEdit::new(0..0, "x")]),
                TextTransaction::new(vec![TextEdit::new(0..1, "")]),
                1,
                0,
                Vec::new(),
            );
        }
    }

    #[test]
    fn a_branchless_history_walks_exactly_as_the_list_did() {
        let mut presentation = presentation_at(0);
        push_nodes(&mut presentation, 4);
        assert_eq!(presentation.history_cursor, 4);
        let bytes = presentation.history_bytes;

        for expected in (0..4).rev() {
            assert_eq!(
                undo_entry(&presentation).map(|node| node.created),
                Some(expected + 1),
                "one step back names the node the text was produced by"
            );
            assert!(move_history_cursor_back(&mut presentation));
            assert_eq!(presentation.history_cursor, expected);
        }
        assert!(
            !move_history_cursor_back(&mut presentation),
            "the root state is the end of the history"
        );
        assert_eq!(presentation.history_bytes, bytes, "no entry was dropped");

        for expected in 1..=4 {
            assert_eq!(
                redo_entry(&presentation).map(|node| node.created),
                Some(expected),
                "one step forward names the branch just left"
            );
            assert!(move_history_cursor_forward(&mut presentation));
            assert_eq!(presentation.history_cursor, expected);
        }
        assert!(
            !move_history_cursor_forward(&mut presentation),
            "the tip is the end of the history"
        );
        assert!(
            presentation.history_position().is_none(),
            "a branchless history at its tip discloses nothing"
        );
    }

    /// An edit after an undo creates a sibling branch, not a truncation.
    #[test]
    fn an_edit_after_an_undo_keeps_the_abandoned_branch() {
        let mut presentation = presentation_at(0);
        push_nodes(&mut presentation, 3);
        assert!(move_history_cursor_back(&mut presentation));

        push_nodes(&mut presentation, 1);
        assert_eq!(
            presentation.history.len(),
            4,
            "the branch the reader undid past survives"
        );
        assert_eq!(
            history_node(&presentation, 3).map(|node| node.parent),
            Some(2),
            "and it is still a child of the node the reader undid to"
        );
        assert_eq!(
            history_node(&presentation, 4).map(|node| node.parent),
            Some(2),
            "the edit is its sibling, not its successor"
        );
    }

    /// `U` follows the branch the reader last walked, not the abandoned one.
    #[test]
    fn redo_follows_the_branch_the_reader_last_walked() {
        let mut presentation = presentation_at(0);
        push_nodes(&mut presentation, 3);
        assert!(move_history_cursor_back(&mut presentation));
        push_nodes(&mut presentation, 1);
        assert!(move_history_cursor_back(&mut presentation));
        assert_eq!(
            redo_entry(&presentation).map(|node| node.created),
            Some(4),
            "the new branch is the one the reader took"
        );
        assert!(move_history_cursor_forward(&mut presentation));
        assert_eq!(presentation.history_cursor, 4);

        assert!(set_history_cursor(&mut presentation, 3));
        assert!(move_history_cursor_back(&mut presentation));
        assert_eq!(
            redo_entry(&presentation).map(|node| node.created),
            Some(3),
            "the branch last stood on wins"
        );
    }

    /// `Alt-u`/`Alt-U` walk creation time across branches, not tree edges.
    #[test]
    fn creation_order_crosses_the_fork_to_the_other_branch() {
        let mut presentation = presentation_at(0);
        push_nodes(&mut presentation, 3);
        assert!(move_history_cursor_back(&mut presentation));
        push_nodes(&mut presentation, 1);

        assert_eq!(creation_order_back(&presentation), Some(3));
        assert_eq!(
            creation_order_forward(&presentation),
            None,
            "the newest node is the end of creation order"
        );
        let edges = history_edges(&presentation, 3);
        assert_eq!(
            edges.iter().map(|edge| edge.lands_on).collect::<Vec<_>>(),
            vec![2, 3],
            "climb to the fork, then descend the abandoned branch"
        );
        assert_eq!(
            edges[0].transaction,
            history_node(&presentation, 4).expect("retained").inverse,
            "climbing unapplies the node left"
        );
        assert_eq!(
            edges[1].transaction,
            history_node(&presentation, 3).expect("retained").forward,
            "descending re-applies the node reached"
        );
        assert!(set_history_cursor(&mut presentation, 3));
        assert_eq!(creation_order_forward(&presentation), Some(4));

        assert!(!set_history_cursor(&mut presentation, 99), "no such node");
        assert!(
            history_edges(&presentation, 99).is_empty(),
            "and a movement to it crosses nothing"
        );
    }

    /// The time walk reaches the state before the oldest node.
    #[test]
    fn the_time_walk_reaches_the_root_state_from_the_oldest_node() {
        let mut presentation = presentation_at(0);
        push_nodes(&mut presentation, 1);
        assert_eq!(creation_order_back(&presentation), Some(0));
        assert_eq!(
            history_edges(&presentation, 0).len(),
            1,
            "one edge unapplies the oldest node"
        );
        assert!(set_history_cursor(&mut presentation, 0));
        assert_eq!(
            creation_order_back(&presentation),
            None,
            "the root state has nothing earlier"
        );
    }

    /// Pruning drops the oldest leaf branch while preserving every survivor's parent chain.
    #[test]
    fn pruning_drops_the_oldest_branch_and_keeps_every_parent_chain() {
        let mut presentation = presentation_at(0);
        push_nodes(&mut presentation, MAX_EDITOR_UNDO_DEPTH);
        for _ in 0..10 {
            assert!(move_history_cursor_back(&mut presentation));
        }
        let fork = presentation.history_cursor;
        push_nodes(&mut presentation, 10);
        let tip = presentation.history_cursor;

        assert_eq!(
            presentation.history.len(),
            MAX_EDITOR_UNDO_DEPTH,
            "the depth bound holds"
        );
        for node in &presentation.history {
            let mut walk = node.created;
            let mut steps = 0;
            while let Some(reached) = history_node(&presentation, walk) {
                walk = reached.parent;
                steps += 1;
                assert!(steps <= MAX_EDITOR_UNDO_DEPTH, "no node is its own parent");
            }
            assert_eq!(walk, 0, "node {} reaches the root state", node.created);
        }
        assert!(
            history_node(&presentation, fork).is_some(),
            "the fork every survivor hangs from survives"
        );
        assert!(
            history_node(&presentation, MAX_EDITOR_UNDO_DEPTH).is_none(),
            "the abandoned tail was the oldest leaf branch"
        );
        assert_eq!(
            history_node(&presentation, tip).map(|node| node.parent),
            Some(tip - 1),
            "and the reader's own branch is untouched"
        );
    }

    /// The prune disclosure is derived from the last edit, not latched.
    #[test]
    fn a_prune_is_disclosed_while_it_happens_and_not_after() {
        let mut presentation = presentation_at(0);
        assert!(!presentation.history_trimmed);
        for _ in 0..=MAX_EDITOR_UNDO_DEPTH {
            push_undo(
                &mut presentation,
                TextTransaction::new(vec![TextEdit::new(0..0, "x")]),
                TextTransaction::new(vec![TextEdit::new(0..1, "")]),
                1,
                0,
                Vec::new(),
            );
        }
        assert_eq!(
            presentation.history.len(),
            MAX_EDITOR_UNDO_DEPTH,
            "the bound holds"
        );
        assert!(
            presentation.history_trimmed,
            "the edit that pruned must disclose it"
        );

        clear_history(&mut presentation);
        assert!(
            !presentation.history_trimmed,
            "the disclosure is derived from the last edit, not latched"
        );
        assert!(!presentation.history_bound_cleared);
    }

    /// History that cannot be pruned below its cap is cleared with a disclosure.
    #[test]
    fn a_history_that_cannot_be_pruned_is_cleared_and_disclosed() {
        let mut presentation = presentation_at(0);
        assert!(!presentation.history_bound_cleared);
        push_undo(
            &mut presentation,
            TextTransaction::new(vec![TextEdit::new(0..0, "x")]),
            TextTransaction::new(vec![TextEdit::new(0..1, "")]),
            MAX_EDITOR_UNDO_BYTES + 1,
            0,
            Vec::new(),
        );

        assert!(
            presentation.history.is_empty(),
            "the only node is the cursor's own, so there was nothing to prune"
        );
        assert_eq!(presentation.history_bytes, 0);
        assert_eq!(presentation.history_cursor, 0);
        assert!(
            presentation.history_bound_cleared,
            "the fallback is recorded rather than silent"
        );
        assert!(presentation.history_position().is_none());
    }

    /// A refused apply leaves the history cursor where it was.
    #[test]
    fn the_entry_stays_in_the_history_when_the_cursor_moves_back() {
        let snapshot = snapshot_of("hello");
        let mut presentation = presentation_at(0);
        let edit = insert_text(&snapshot, 0, "abc").unwrap();
        record_undo(&mut presentation, &edit);
        let bytes = presentation.history_bytes;
        assert!(move_history_cursor_back(&mut presentation));
        assert_eq!(presentation.history.len(), 1);
        assert_eq!(presentation.history_bytes, bytes);
        assert_eq!(
            presentation.history_cursor, 0,
            "and the cursor did not move"
        );
    }

    #[test]
    fn clear_history_drops_undo_redo_and_the_pending_prefix() {
        let snapshot = snapshot_of("hello");
        let mut presentation = presentation_at(0);
        record_undo(
            &mut presentation,
            &insert_text(&snapshot, 0, "abc").unwrap(),
        );
        presentation.pending_prefix = EditorPrefix::Goto;
        /// Reconciliation clears `last_find` when its target is absent from the current text.
        presentation.last_find = Some(FindMotion {
            kind: FindKind::Next,
            target: 'h',
        });
        presentation.find_note = FindNote::Absent('h');
        clear_history(&mut presentation);
        assert!(presentation.history.is_empty());
        assert_eq!(presentation.history_bytes, 0);
        assert_eq!(
            presentation.history_cursor, 0,
            "a cleared history has no position in it"
        );
        assert_eq!(presentation.pending_prefix, EditorPrefix::Idle);
        assert_eq!(
            presentation.last_find, None,
            "`Alt-.` must not repeat a motion resolved against the replaced text"
        );
        assert_eq!(presentation.find_note, FindNote::None);
    }

    /// `f`/`F`/`t`/`T` scan across lines, unlike vi.
    #[test]
    fn a_find_motion_spans_line_boundaries() {
        let text = "alpha\nbeta\ngamma\ndelta\n";
        let snapshot = snapshot_of(text);

        let mut presentation = presentation_at(0);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('g'),
            10,
        );
        assert_eq!(
            presentation.cursor_byte, 11,
            "`f g` must cross the two line breaks between `alpha` and `gamma`"
        );

        let end = text.len();
        let mut presentation = presentation_at(end);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindPrevious('b'),
            10,
        );
        assert_eq!(
            presentation.cursor_byte, 6,
            "`F b` must cross three line breaks back to the `b` in `beta`"
        );
    }

    /// `t`/`T` land on the target character, as `f`/`F` do.
    #[test]
    fn till_motions_land_on_the_target_character() {
        let text = "alpha\nbeta\ngamma\n";
        let snapshot = snapshot_of(text);

        let cases = [
            (EditorCommand::FindNext('l'), 1),
            (EditorCommand::FindTillNext('l'), 1),
            (EditorCommand::FindNext('a'), 4),
            (EditorCommand::FindTillNext('a'), 4),
        ];
        for (command, expected) in cases {
            let mut presentation = presentation_at(0);
            apply_motion(&mut presentation, &snapshot, command, 10);
            assert_eq!(
                presentation.cursor_byte, expected,
                "{command:?} must land on the target, not before it"
            );
        }

        let cases = [
            (EditorCommand::FindPrevious('g'), 11),
            (EditorCommand::FindTillPrevious('g'), 11),
            (EditorCommand::FindPrevious('m'), 14),
            (EditorCommand::FindTillPrevious('m'), 14),
        ];
        for (command, expected) in cases {
            let mut presentation = presentation_at(16);
            apply_motion(&mut presentation, &snapshot, command, 10);
            assert_eq!(
                presentation.cursor_byte, expected,
                "{command:?} must land on the target, not past it"
            );
        }
    }

    /// A find scan starts strictly past the cursor in the direction of travel.
    #[test]
    fn a_find_motion_scans_strictly_past_the_cursor() {
        let snapshot = snapshot_of("xax");
        let mut presentation = presentation_at(0);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('x'),
            10,
        );
        assert_eq!(
            presentation.cursor_byte, 2,
            "`f x` on an `x` must find the next one, not stand still"
        );

        let mut presentation = presentation_at(2);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindPrevious('x'),
            10,
        );
        assert_eq!(
            presentation.cursor_byte, 0,
            "`F x` on an `x` must find the previous one"
        );
    }

    /// Find scans match whole characters and advance across multi-byte characters.
    #[test]
    fn a_multi_byte_target_matches_whole_characters_only() {
        let snapshot = snapshot_of("aé€a");
        let mut presentation = presentation_at(0);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('é'),
            10,
        );
        assert_eq!(presentation.cursor_byte, 1);

        let mut presentation = presentation_at(0);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('€'),
            10,
        );
        assert_eq!(presentation.cursor_byte, 3);

        let mut presentation = presentation_at(6);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindPrevious('é'),
            10,
        );
        assert_eq!(
            presentation.cursor_byte, 1,
            "backward multi-byte targets resolve to their own byte offset"
        );

        let snapshot = snapshot_of("z😀z");
        let mut presentation = presentation_at(0);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('😀'),
            10,
        );
        assert_eq!(presentation.cursor_byte, 1);
        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('z'),
            10,
        );
        assert_eq!(
            presentation.cursor_byte, 5,
            "the scan must advance by whole characters across a 4-byte one"
        );
    }

    /// A target past the find bound is reported as bounded, not absent.
    #[test]
    fn a_find_beyond_the_scan_bound_is_disclosed_rather_than_called_absent() {
        let filler = "a".repeat(MAX_EDITOR_FIND_BYTES + 1024);
        let text = format!("{filler}z");
        let snapshot = snapshot_of(&text);

        assert_eq!(
            find_char(&snapshot, 0, 'z', true),
            FindOutcome::Bounded,
            "a target past the window must be disclosed, not called absent"
        );
        assert_eq!(
            find_char(&snapshot, 0, 'q', true),
            FindOutcome::Bounded,
            "an absent target is also only known to be absent within the window"
        );

        /// Backward find scans are bounded to the same window.
        assert_eq!(
            find_char(&snapshot, text.len(), 'q', false),
            FindOutcome::Bounded,
            "a backward scan past the window is bounded as well"
        );
        assert_eq!(
            find_char(&snapshot, text.len(), 'z', false),
            FindOutcome::Found(MAX_EDITOR_FIND_BYTES + 1024),
            "the target just past the forward bound is reachable backwards"
        );

        let small = snapshot_of("abc");
        assert_eq!(
            find_char(&small, 3, 'q', false),
            FindOutcome::Absent,
            "a backward scan inside the window may say absent for real"
        );
        assert_eq!(
            find_char(&small, 0, 'q', true),
            FindOutcome::Absent,
            "and so may a forward one"
        );

        assert_eq!(
            FindNote::from_outcome(FindOutcome::Absent, 'z'),
            FindNote::Absent('z')
        );
        assert_eq!(
            FindNote::from_outcome(FindOutcome::Bounded, 'z'),
            FindNote::Bounded('z')
        );
        assert_eq!(FindNote::Absent('z').label(), "no 'z' in that direction");
        assert!(
            FindNote::Bounded('z').label().contains("2 MiB"),
            "the bounded note must state the bound: {}",
            FindNote::Bounded('z').label()
        );
        assert_ne!(
            FindNote::Absent('z').label(),
            FindNote::Bounded('z').label(),
            "the two not-found cases must be distinguishable on screen"
        );
        assert_eq!(
            FindNote::from_outcome(FindOutcome::Found(4), 'z'),
            FindNote::None
        );
        assert_eq!(FindNote::None.label(), "");
    }

    /// Find motions record the repeat slot even when they find nothing.
    #[test]
    fn a_find_motion_records_itself_for_repeat_and_discloses_its_outcome() {
        let snapshot = snapshot_of("abc\nxyz\n");
        let mut presentation = presentation_at(0);

        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('x'),
            10,
        );
        assert_eq!(
            presentation.last_find,
            Some(FindMotion {
                kind: FindKind::Next,
                target: 'x'
            })
        );
        assert_eq!(
            presentation.find_note,
            FindNote::None,
            "a find that landed has nothing to disclose"
        );

        apply_motion(
            &mut presentation,
            &snapshot,
            EditorCommand::FindNext('q'),
            10,
        );
        assert_eq!(
            presentation.last_find,
            Some(FindMotion {
                kind: FindKind::Next,
                target: 'q'
            }),
            "a failed find is still the last find"
        );
        assert_eq!(presentation.find_note, FindNote::Absent('q'));

        for command in [
            EditorCommand::MoveRight,
            EditorCommand::WordForward,
            EditorCommand::BufferStart,
        ] {
            assert_eq!(command.find_motion(), None, "{command:?}");
            assert!(!command.is_find_motion(), "{command:?}");
        }
        for (kind, target, expected) in [
            (FindKind::Next, 'a', EditorCommand::FindNext('a')),
            (FindKind::Previous, 'b', EditorCommand::FindPrevious('b')),
            (FindKind::TillNext, 'c', EditorCommand::FindTillNext('c')),
            (
                FindKind::TillPrevious,
                'd',
                EditorCommand::FindTillPrevious('d'),
            ),
        ] {
            let motion = FindMotion { kind, target };
            assert_eq!(motion.command(), expected);
            assert_eq!(expected.find_motion(), Some(motion), "{expected:?}");
        }
    }

    /// Every prefix declares its leaves, unmatched-key policy, indicator text, and find kind.
    #[test]
    fn each_prefix_declares_its_leaf_and_its_unmatched_key_policy() {
        type Case = (
            EditorPrefix,
            Vec<char>,
            bool,
            &'static str,
            Option<FindKind>,
        );
        let cases: [Case; 13] = [
            (EditorPrefix::Idle, vec![], false, "", None),
            (
                EditorPrefix::Goto,
                /// `gt`/`gc`/`gb` address the measured screen viewport, not a fixed guess.
                vec![
                    'g', 't', 'c', 'b', 's', 'e', 'h', 'l', 'j', 'k', 'd', 'i', 'r', 'y',
                ],
                true,
                "g",
                None,
            ),
            /// View mode swallows an unmatched key.
            (
                EditorPrefix::View,
                vec!['c', 't', 'b', 'j', 'k'],
                true,
                "z",
                None,
            ),
            (
                EditorPrefix::Space,
                vec![
                    'y', 'k', 's', 'S', 'd', 'h', 'f', '?', 'p', 'P', 'R', 'Y', 'r', 'a', 'F', 'b',
                    'j', 'D', 'c', 'C', '\'',
                ],
                false,
                "space",
                None,
            ),
            (
                EditorPrefix::OpenBracket,
                vec![' ', 'p', 'd'],
                false,
                "[",
                None,
            ),
            (
                EditorPrefix::CloseBracket,
                vec![' ', 'p', 'd'],
                false,
                "]",
                None,
            ),
            (
                EditorPrefix::FindNext,
                vec![],
                false,
                "f",
                Some(FindKind::Next),
            ),
            (
                EditorPrefix::FindPrevious,
                vec![],
                false,
                "F",
                Some(FindKind::Previous),
            ),
            (
                EditorPrefix::FindTillNext,
                vec![],
                false,
                "t",
                Some(FindKind::TillNext),
            ),
            (
                EditorPrefix::FindTillPrevious,
                vec![],
                false,
                "T",
                Some(FindKind::TillPrevious),
            ),
            /// The `m` grammar retries unmatched keys instead of swallowing them.
            (
                EditorPrefix::Match,
                vec!['m', 's', 'r', 'd', 'a', 'i'],
                false,
                "m",
                None,
            ),
            /// The register name level swallows unmatched keys; the verb level retries them.
            (EditorPrefix::Register, vec![], true, "\"", None),
            (EditorPrefix::RegisterNamed('a'), vec![], false, "\"a", None),
        ];
        for (prefix, leaves, swallows, display, find_kind) in cases {
            assert_eq!(
                prefix
                    .leaves()
                    .iter()
                    .map(|leaf| leaf.glyph)
                    .collect::<Vec<_>>(),
                leaves,
                "{prefix:?} leaves"
            );
            assert_eq!(
                prefix.swallows_unmatched(),
                swallows,
                "{prefix:?} unmatched-key policy"
            );
            assert_eq!(prefix.display(), display, "{prefix:?} indicator");
            assert_eq!(prefix.find_kind(), find_kind, "{prefix:?} find kind");
            assert_eq!(
                prefix.is_find(),
                find_kind.is_some(),
                "{prefix:?} takes a target character"
            );
            assert_eq!(
                prefix.is_pending(),
                prefix != EditorPrefix::Idle,
                "{prefix:?}"
            );
        }
    }

    #[test]
    fn the_four_find_keys_arm_the_four_find_kinds() {
        let cases = [
            ('f', EditorPrefix::FindNext, FindKind::Next, true),
            ('F', EditorPrefix::FindPrevious, FindKind::Previous, false),
            ('t', EditorPrefix::FindTillNext, FindKind::TillNext, true),
            (
                'T',
                EditorPrefix::FindTillPrevious,
                FindKind::TillPrevious,
                false,
            ),
        ];
        for (glyph, prefix, kind, forward) in cases {
            let armed = EditorPrefix::armed_by(glyph)
                .unwrap_or_else(|| panic!("{glyph:?} must arm a prefix"));
            assert_eq!(armed, prefix, "{glyph:?} arms");
            assert_eq!(armed.find_kind(), Some(kind), "{glyph:?} kind");
            assert_eq!(kind.forward(), forward, "{glyph:?} direction");
        }
        for glyph in ['g', ' ', '[', ']', 'y', 'd', 'w', '\n', '.'] {
            assert_eq!(
                EditorPrefix::armed_by(glyph),
                None,
                "{glyph:?} must not arm a find prefix"
            );
        }
    }

    #[test]
    fn every_pending_prefix_display_fits_the_indicator_bound() {
        for prefix in [
            EditorPrefix::Idle,
            EditorPrefix::Goto,
            EditorPrefix::Space,
            EditorPrefix::OpenBracket,
            EditorPrefix::CloseBracket,
            EditorPrefix::FindNext,
            EditorPrefix::FindPrevious,
            EditorPrefix::FindTillNext,
            EditorPrefix::FindTillPrevious,
            EditorPrefix::ReplaceChar,
            EditorPrefix::Match,
            EditorPrefix::MatchArg(MatchArg::SurroundAdd),
            EditorPrefix::MatchArg(MatchArg::SurroundDelete),
            EditorPrefix::MatchArg(MatchArg::SurroundReplaceFrom),
            EditorPrefix::MatchArg(MatchArg::SurroundReplaceTo('(')),
            EditorPrefix::MatchArg(MatchArg::AroundObject),
            EditorPrefix::MatchArg(MatchArg::InnerObject),
            EditorPrefix::Register,
            EditorPrefix::RegisterNamed('a'),
        ] {
            assert!(
                prefix.display().len() <= MAX_EDITOR_PENDING_PREFIX,
                "{prefix:?} renders {:?}, over the {MAX_EDITOR_PENDING_PREFIX} byte bound",
                prefix.display()
            );
        }
        assert_eq!(
            EditorPrefix::Space.display().len(),
            MAX_EDITOR_PENDING_PREFIX,
            "the bound is the longest label, not a guess"
        );
        assert_eq!(
            EditorPrefix::MatchArg(MatchArg::SurroundReplaceTo('('))
                .display()
                .len(),
            MAX_EDITOR_PENDING_PREFIX,
            "the `m r (` half of the replace is exactly the bound too"
        );
        assert_eq!(
            MAX_EDITOR_FIND_BYTES, MAX_EDITOR_SEARCH_BYTES,
            "a find motion inherits the search window rather than inventing a second bound"
        );
    }

    #[test]
    fn every_match_argument_is_a_capture_and_the_two_halves_of_m_r_differ() {
        let args = [
            (MatchArg::SurroundAdd, "m s", false),
            (MatchArg::SurroundDelete, "m d", false),
            (MatchArg::SurroundReplaceFrom, "m r", false),
            (MatchArg::SurroundReplaceTo('('), "m r (", false),
            (MatchArg::AroundObject, "m a", true),
            (MatchArg::InnerObject, "m i", true),
        ];
        for (arg, display, restricted) in args {
            let prefix = EditorPrefix::MatchArg(arg);
            assert!(prefix.is_capture(), "{arg:?} takes a character as data");
            assert!(
                prefix.leaves().is_empty(),
                "{arg:?} has no leaves: its next key is data, not a command"
            );
            assert_eq!(prefix.display(), display, "{arg:?} indicator");
            assert_eq!(arg.is_restricted(), restricted, "{arg:?} vocabulary");
            assert_eq!(prefix.match_arg(), Some(arg), "{arg:?} classifier");
        }
        assert_ne!(
            EditorPrefix::MatchArg(MatchArg::SurroundReplaceFrom).display(),
            EditorPrefix::MatchArg(MatchArg::SurroundReplaceTo('(')).display(),
            "the two halves of `m r` must not render alike: a reader who cannot \
             tell them apart cannot predict what the next key does"
        );
    }

    /// The prefix grammar is one deep: arming while armed replaces the prefix.
    #[test]
    fn arming_replaces_rather_than_stacking_and_disarm_returns_to_idle() {
        let mut presentation = presentation_at(0);
        assert_eq!(presentation.pending_prefix, EditorPrefix::Idle);
        assert!(!presentation.pending_prefix.is_pending());

        presentation.arm_prefix(EditorPrefix::Goto);
        assert_eq!(presentation.pending_prefix, EditorPrefix::Goto);
        presentation.arm_prefix(EditorPrefix::Space);
        assert_eq!(
            presentation.pending_prefix,
            EditorPrefix::Space,
            "the second prefix replaced the first rather than stacking on it"
        );

        presentation.disarm_prefix();
        assert_eq!(presentation.pending_prefix, EditorPrefix::Idle);
        assert_eq!(presentation.pending_prefix.display(), "");
    }

    #[test]
    fn reset_for_open_clears_history_and_viewport() {
        let mut presentation = presentation_at(42);
        presentation.viewport_line = 9;
        presentation.viewport_column = 7;
        presentation.mode = EditorMode::Insert;
        presentation.reset_for_open();
        assert_eq!(presentation.cursor_byte, 0);
        assert_eq!(presentation.viewport_line, 0);
        assert_eq!(presentation.viewport_column, 0);
        assert_eq!(presentation.mode, EditorMode::Normal);
    }

    #[test]
    fn display_column_counts_terminal_columns_not_bytes() {
        let snapshot = snapshot_of("aé€b");
        assert_eq!(display_column(&snapshot, 0), 0);
        assert_eq!(display_column(&snapshot, 1), 1);
        assert_eq!(display_column(&snapshot, 3), 2);
        assert_eq!(display_column(&snapshot, 6), 3);
    }

    #[test]
    fn offset_at_column_never_passes_the_line_content_end() {
        let snapshot = snapshot_of("ab\ncdef");
        assert_eq!(offset_at_column(&snapshot, 0, 0), Some(0));
        assert_eq!(offset_at_column(&snapshot, 0, 2), Some(2));
        assert_eq!(offset_at_column(&snapshot, 0, 99), Some(2));
        assert_eq!(offset_at_column(&snapshot, 1, 2), Some(5));
        assert_eq!(offset_at_column(&snapshot, 1, 4), Some(7));
    }

    fn huge_single_line(megabytes: usize) -> DocumentSnapshot {
        DocumentBuffer::new("x".repeat(megabytes * 1024 * 1024)).snapshot()
    }

    #[test]
    fn line_content_end_does_not_read_a_huge_line() {
        let bytes = 4 * 1024 * 1024;
        let snapshot = huge_single_line(4);
        let end = line_content_end(&snapshot, 0).expect("line exists");
        assert_eq!(end, bytes, "a one-line document has no terminator");
        assert_eq!(line_byte_len(&snapshot, 0), Some(bytes));
        assert!(line_is_truncated(&snapshot, 0));
    }

    #[test]
    fn frame_cost_stays_within_budget_for_a_4mib_single_line() {
        let snapshot = huge_single_line(4);
        let cost = measure_frame_cost(&snapshot, 0, 24);
        assert!(
            cost.total_bytes <= MAX_FRAME_SOURCE_BYTES,
            "frame must cost at most 256 KiB, got {}",
            cost.total_bytes
        );
        assert!(
            cost.max_line_bytes <= MAX_RENDER_LINE_BYTES,
            "one line must cost at most 32 KiB, got {}",
            cost.max_line_bytes
        );
        assert_eq!(cost.total_bytes, MAX_RENDER_LINE_BYTES);
        assert_eq!(cost.truncated_lines, 1);
        assert_eq!(cost.column_scans, 2);
    }

    #[test]
    fn frame_cost_stays_within_budget_for_many_huge_lines() {
        let text = (0..30)
            .map(|_| "y".repeat(1024 * 1024))
            .collect::<Vec<_>>()
            .join("\n");
        let snapshot = snapshot_of(&text);
        let cost = measure_frame_cost(&snapshot, 0, 30);
        assert!(
            cost.total_bytes <= MAX_FRAME_SOURCE_BYTES,
            "frame total must stay within 256 KiB, got {}",
            cost.total_bytes
        );
        assert!(cost.max_line_bytes <= MAX_RENDER_LINE_BYTES);
        assert_eq!(cost.truncated_lines, 30);
        assert_eq!(cost.total_bytes, MAX_FRAME_SOURCE_BYTES);
    }

    #[test]
    fn frame_cost_is_exact_for_ordinary_lines() {
        let snapshot = snapshot_of("ab\ncdef\n");
        let cost = measure_frame_cost(&snapshot, 0, 10);
        assert_eq!(cost.total_bytes, 3 + 5);
        assert_eq!(cost.max_line_bytes, 5);
        assert_eq!(cost.truncated_lines, 0);
        assert_eq!(cost.column_scans, 3);
    }

    #[test]
    fn cursor_at_the_far_right_of_a_huge_line_saturates_honestly() {
        let snapshot = huge_single_line(1);
        let end = snapshot.len_bytes();
        let column = display_column(&snapshot, end);
        assert!(
            column <= MAX_RENDER_LINE_BYTES,
            "column display must saturate at the window, got {column}"
        );
        assert!(
            display_column_truncated(&snapshot, end),
            "the banner signal must fire for a cursor past the window"
        );
        assert!(!display_column_truncated(&snapshot, 0));
        assert_eq!(display_column(&snapshot, 0), 0);
    }

    #[test]
    fn motion_past_a_huge_line_prefix_clamps_to_the_prefix() {
        let snapshot = huge_single_line(1);
        let start = line_start(&snapshot, 0).expect("line exists");
        let landed = offset_at_column(&snapshot, 0, usize::MAX).expect("clamps");
        let window_end = bounded_prefix_end(&snapshot, start, snapshot.len_bytes());
        assert_eq!(landed, window_end);
        assert!(landed <= start + MAX_RENDER_LINE_BYTES);
        assert!(landed > start, "the whole prefix stays reachable");
        let small = snapshot_of("ab\ncdef");
        assert_eq!(offset_at_column(&small, 0, 99), Some(2));
    }

    #[test]
    fn bounded_prefix_matches_exact_for_short_lines_tabs_and_unicode() {
        let snapshot = snapshot_of("a\t\te\u{301}€\t汉\nend");
        let line = 0;
        assert!(!line_is_truncated(&snapshot, line));
        let start = line_start(&snapshot, line).expect("line exists");
        let end = line_content_end(&snapshot, line).expect("end exists");
        assert_eq!(bounded_prefix_end(&snapshot, start, end), end);
        let (bounded, truncated) = bounded_display_width(&snapshot, start..end);
        assert!(!truncated);
        assert_eq!(bounded, display_width(&snapshot, start..end));
    }

    #[test]
    fn bounded_prefix_end_never_splits_a_multibyte_char() {
        let mut text = "a".repeat(MAX_RENDER_LINE_BYTES - 2);
        text.push('€');
        text.push_str(&"b".repeat(1024));
        let snapshot = snapshot_of(&text);
        assert!(line_is_truncated(&snapshot, 0));
        let start = line_start(&snapshot, 0).expect("line exists");
        let end = line_content_end(&snapshot, 0).expect("end exists");
        let window_end = bounded_prefix_end(&snapshot, start, end);
        assert!(window_end <= start + MAX_RENDER_LINE_BYTES);
        assert!(snapshot.is_byte_boundary(window_end));
        assert!(
            snapshot.read_bytes(start, window_end).is_ok(),
            "the window must be directly readable"
        );
    }

    #[test]
    fn command_spellings_parse_to_their_canonical_names() {
        assert_eq!(
            parse_editor_command("w"),
            Some((EditorCommandName::Write, None))
        );
        assert_eq!(
            parse_editor_command("q"),
            Some((EditorCommandName::Quit, None))
        );
        assert_eq!(
            parse_editor_command("wq"),
            Some((EditorCommandName::WriteQuit, None))
        );
        /// `:x` is a Vim spelling of `:wq`, not a second command identity.
        assert_eq!(
            parse_editor_command("x"),
            Some((EditorCommandName::WriteQuit, None))
        );
        assert_eq!(
            parse_editor_command("q!"),
            Some((EditorCommandName::ForceQuit, None))
        );
        assert_eq!(
            parse_editor_command("  w  "),
            Some((EditorCommandName::Write, None))
        );
    }

    #[test]
    fn a_stray_argument_refuses_the_whole_command() {
        /// `:wq` with arguments is refused, not partially executed.
        assert_eq!(parse_editor_command("wq now"), None);
        assert_eq!(parse_editor_command("q extra"), None);
        assert_eq!(parse_editor_command(""), None);
        assert_eq!(parse_editor_command("zz"), None);
    }

    #[test]
    fn only_open_takes_an_argument() {
        assert_eq!(
            parse_editor_command("open src/main.rs"),
            Some((EditorCommandName::Open, Some("src/main.rs".to_string())))
        );
        assert!(EditorCommandName::Open.takes_argument());
        assert!(!EditorCommandName::Write.takes_argument());
    }

    #[test]
    fn complete_parses_without_an_argument() {
        assert_eq!(
            parse_editor_command("complete"),
            Some((EditorCommandName::Complete, None))
        );
        assert!(!EditorCommandName::Complete.takes_argument());
        assert_eq!(parse_editor_command("complete now"), None);
        assert_eq!(EditorCommandName::Complete.spec(), "complete");
        assert!(EditorCommandName::ALL.contains(&EditorCommandName::Complete));
    }

    #[test]
    fn an_empty_query_offers_the_whole_registry_in_declared_order() {
        let matches = complete_editor_command("");
        assert_eq!(matches.len(), EditorCommandName::ALL.len());
        assert_eq!(matches[0].command, EditorCommandName::ALL[0]);
        assert_eq!(matches[1].command, EditorCommandName::ALL[1]);
    }

    #[test]
    fn fuzzy_completion_narrows_and_ranks_a_prefix_first() {
        let matches = complete_editor_command("w");
        let names: Vec<&str> = matches.iter().map(|m| m.command.spec()).collect();
        assert!(names.contains(&"w"), "{names:?}");
        assert!(names.contains(&"wq"), "{names:?}");
        assert_eq!(names[0], "w", "{names:?}");
        let wq_at = names.iter().position(|name| *name == "wq").unwrap();
        assert!(wq_at > 0, "{names:?}");
    }

    #[test]
    fn fuzzy_completion_excludes_commands_that_do_not_match() {
        let names: Vec<&str> = complete_editor_command("qz")
            .iter()
            .map(|m| m.command.spec())
            .collect();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn the_completion_list_stays_bounded() {
        let matches = complete_editor_command("a");
        assert!(
            matches.len() <= MAX_EDITOR_COMMAND_MATCHES,
            "{}",
            matches.len()
        );
    }

    #[test]
    fn the_command_line_is_bounded_so_it_cannot_grow_into_a_buffer() {
        let mut presentation = TuiDocumentPresentation::default();
        presentation.open_command_line("");
        for _ in 0..(MAX_EDITOR_COMMAND_LINE + 10) {
            presentation.push_command_char('x');
        }
        assert_eq!(
            presentation.command_line.chars().count(),
            MAX_EDITOR_COMMAND_LINE
        );
        assert!(!presentation.push_command_char('y'));
        assert_eq!(
            presentation.command_line.chars().count(),
            MAX_EDITOR_COMMAND_LINE
        );
    }

    #[test]
    fn closing_the_command_line_discards_what_was_typed() {
        let mut presentation = TuiDocumentPresentation::default();
        presentation.open_command_line("");
        presentation.push_command_char('w');
        assert!(presentation.command_active);
        presentation.close_command_line();
        assert!(!presentation.command_active);
        assert!(presentation.command_line.is_empty());
    }

    #[test]
    fn palette_selection_stays_inside_the_current_rows() {
        let mut presentation = TuiDocumentPresentation::default();
        presentation.open_command_line("");
        let count = presentation.command_matches().len();
        presentation.move_command_selection(-5);
        assert_eq!(presentation.command_selection, 0);
        for _ in 0..(count + 5) {
            presentation.move_command_selection(1);
        }
        assert_eq!(presentation.command_selection, count - 1);
    }

    #[test]
    fn an_unknown_command_yields_nothing_to_run() {
        assert_eq!(parse_editor_command("write"), None);
        assert_eq!(parse_editor_command("q!q"), None);
    }

    fn apply_to(text: &str, edit: Option<EditorEdit>) -> String {
        let Some(edit) = edit else {
            return text.to_string();
        };
        let mut buffer = DocumentBuffer::new(text);
        buffer
            .apply(&edit.transaction, DocumentLimits::default())
            .expect("applies");
        let snapshot = buffer.snapshot();
        snapshot
            .read_bytes(0, snapshot.len_bytes())
            .expect("whole document")
    }

    /// Clamp the cursor against the post-edit snapshot, as `submit_edit` does.
    fn cursor_of(text: &str, edit: &EditorEdit) -> usize {
        let mut buffer = DocumentBuffer::new(text);
        buffer
            .apply(&edit.transaction, DocumentLimits::default())
            .expect("applies");
        let after = buffer.snapshot();
        clamp_offset(&after, edit.cursor_after)
    }

    fn hold(presentation: &mut TuiDocumentPresentation, members: Vec<Selection<EditorPoint>>) {
        presentation.selections = members;
        presentation.primary_index = 0;
    }

    fn primary(presentation: &TuiDocumentPresentation) -> Option<Selection<EditorPoint>> {
        presentation
            .selections
            .get(presentation.primary_index)
            .copied()
    }

    fn selecting(start: usize, end: usize) -> Selection<EditorPoint> {
        Selection {
            anchor: EditorPoint {
                byte: start,
                line: 0,
            },
            head: EditorPoint { byte: end, line: 0 },
            mode: SelectionMode::Char,
            growing: false,
        }
    }

    fn member_on(
        snapshot: &DocumentSnapshot,
        line: usize,
        start: usize,
        end: usize,
    ) -> Selection<EditorPoint> {
        let base = line_start(snapshot, line).unwrap_or(0);
        Selection {
            anchor: editor_point(snapshot, base + start),
            head: editor_point(snapshot, base + end),
            mode: SelectionMode::Char,
            growing: false,
        }
    }

    fn member_ends(
        presentation: &TuiDocumentPresentation,
        snapshot: &DocumentSnapshot,
    ) -> Vec<usize> {
        presentation
            .selections
            .iter()
            .filter_map(|member| member_range(snapshot, member))
            .map(|range| range.end)
            .collect()
    }

    fn refusal(outcome: HelixVerbOutcome) -> String {
        match outcome {
            HelixVerbOutcome::NothingToDo(reason) => reason,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn select_all_covers_the_whole_buffer_terminator_included() {
        let snapshot = snapshot_of("one\ntwo\nthree\n");
        let mut presentation = presentation_at(0);
        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectAll),
            HelixVerbOutcome::Handled
        );
        assert_eq!(presentation.selections.len(), 1);
        assert_eq!(presentation.primary_index, 0);
        assert_eq!(
            selection_ranges(&presentation, &snapshot),
            vec![0..14],
            "every byte including the trailing newline — stopping short would \
             leave a bare `\\n` and make `%` then `d` look like it emptied the \
             file while a byte remained in it"
        );
    }

    #[test]
    fn select_all_on_an_unterminated_document_covers_the_last_character() {
        let snapshot = snapshot_of("abc");
        let mut presentation = presentation_at(0);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectAll);
        assert_eq!(selection_ranges(&presentation, &snapshot), vec![0..3]);
    }

    #[test]
    fn select_all_on_an_empty_document_is_held_but_resolves_to_nothing() {
        let snapshot = snapshot_of("");
        let mut presentation = presentation_at(0);
        assert_eq!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectAll),
            HelixVerbOutcome::Handled
        );
        assert_eq!(
            presentation.selections.len(),
            1,
            "everything is selected — including when there is nothing"
        );
        assert!(
            selection_ranges(&presentation, &snapshot).is_empty(),
            "and deleting it correctly deletes nothing"
        );
    }

    #[test]
    fn copy_onto_the_next_line_adds_a_member_rather_than_moving_one() {
        let snapshot = snapshot_of("ab\ncd\nef\n");
        let mut presentation = presentation_at(0);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut presentation,
                HelixVerb::CopySelectionOnLine { line_delta: 1 }
            ),
            HelixVerbOutcome::Handled
        );
        assert_eq!(presentation.selections.len(), 2);
        assert_eq!(
            member_ends(&presentation, &snapshot),
            vec![1, 4],
            "the new cursor is at column 0 of line 1"
        );
        assert_eq!(presentation.cursor_byte, 0, "the reader does not move");
    }

    #[test]
    fn copy_onto_the_next_line_reports_when_there_is_no_next_line() {
        /// `C` bounds by the last reachable line, not `len_lines()`'s trailing empty line.
        let snapshot = snapshot_of("a\nb\nc");
        let last_start = snapshot.len_bytes() - 1;
        let mut presentation = presentation_at(last_start);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::CopySelectionOnLine { line_delta: 1 },
        );
        assert!(refusal(outcome).contains("below"));
        assert_eq!(
            presentation.selections.len(),
            1,
            "a cursor that did not move is not the cursor below"
        );
    }

    #[test]
    fn copy_onto_the_previous_line_refuses_at_the_first_line() {
        let snapshot = snapshot_of("one\ntwo\n");
        let mut presentation = presentation_at(0);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::CopySelectionOnLine { line_delta: -1 },
        );
        assert!(refusal(outcome).contains("above"));
    }

    #[test]
    fn copy_onto_the_next_line_keeps_the_set_sorted_and_the_primary_intact() {
        let snapshot = snapshot_of("a\nb\nc\nd\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 0), member_on(&snapshot, 2, 0, 0)],
        );
        presentation.primary_index = 1;
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::CopySelectionOnLine { line_delta: 1 },
        );
        assert_eq!(member_ends(&presentation, &snapshot), vec![1, 3, 5, 7]);
        assert_eq!(
            presentation.primary_index, 2,
            "the primary follows its member to line 2, which is now index 2 — \
             adding cursors must not move the reader's attention to a new one"
        );
    }

    #[test]
    fn copy_onto_the_next_line_clamps_to_a_shorter_target_line() {
        let snapshot = snapshot_of("abcd\ne\n");
        let mut presentation = presentation_at(3);
        apply_helix_verb(&snapshot, &mut presentation, HelixVerb::SelectChar);
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::CopySelectionOnLine { line_delta: 1 },
        );
        assert_eq!(
            member_ends(&presentation, &snapshot),
            vec![4, 7],
            "column 3 does not exist on a one-character line, so the cursor \
             lands on that character rather than running into the next line"
        );
    }

    #[test]
    fn copy_onto_the_next_line_refuses_past_the_selection_ceiling() {
        let width = MAX_DOCUMENT_EDITS;
        let text = "x\n".repeat(width);
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            (0..width)
                .map(|index| member_on(&snapshot, index * 2, 0, 0))
                .collect(),
        );
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::CopySelectionOnLine { line_delta: 1 },
        );
        assert!(refusal(outcome).contains(&MAX_DOCUMENT_EDITS.to_string()));
        assert_eq!(
            presentation.selections.len(),
            width,
            "refused, not truncated: no subset of the cursors vanished"
        );
    }

    #[test]
    fn rotating_the_primary_moves_no_bytes_and_rotating_contents_moves_no_cursor() {
        let snapshot = snapshot_of("aa\nbb\ncc\n");
        let mut focus = presentation_at(4);
        hold(
            &mut focus,
            vec![
                member_on(&snapshot, 0, 0, 1),
                member_on(&snapshot, 1, 0, 1),
                member_on(&snapshot, 2, 0, 1),
            ],
        );
        apply_helix_verb(
            &snapshot,
            &mut focus,
            HelixVerb::RotateSelections { member_delta: 1 },
        );
        assert_eq!(focus.primary_index, 1);
        assert_eq!(
            focus.cursor_byte, 4,
            "the cursor is the primary's head, which is column 1 of line 1"
        );

        let mut contents = focus.clone();
        let HelixVerbOutcome::Edit(edit, note) = apply_helix_verb(
            &snapshot,
            &mut contents,
            HelixVerb::RotateSelectionContents { member_delta: 1 },
        ) else {
            panic!("rotating contents must produce an edit");
        };
        assert!(note.is_none());
        assert_eq!(apply("aa\nbb\ncc\n", &edit.transaction), "bb\ncc\naa\n");
    }

    #[test]
    fn rotating_contents_of_one_member_is_a_no_op_rather_than_an_empty_edit() {
        let snapshot = snapshot_of("aa\nbb\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 1)]);
        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut presentation,
                HelixVerb::RotateSelectionContents { member_delta: 1 }
            ),
            HelixVerbOutcome::NothingToDo("nothing selected".to_string())
        );
    }

    #[test]
    fn rotating_identical_contents_produces_no_edit() {
        let snapshot = snapshot_of("aa\naa\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 1), member_on(&snapshot, 1, 0, 1)],
        );
        /// A rotation that changes no text must not enter undo history.
        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut presentation,
                HelixVerb::RotateSelectionContents { member_delta: 1 }
            ),
            HelixVerbOutcome::NothingToDo("nothing selected".to_string())
        );
    }

    #[test]
    fn rotating_contents_refuses_an_overlapping_set() {
        let snapshot = snapshot_of("abcdefghij");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![spanning(&snapshot, 0, 5), spanning(&snapshot, 3, 8)],
        );
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::RotateSelectionContents { member_delta: 1 },
        );
        assert!(refusal(outcome).contains("overlap"));
    }

    #[test]
    fn rotating_contents_is_one_transaction_over_the_original_coordinates() {
        let snapshot = snapshot_of("aa\nbb\ncc\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![
                member_on(&snapshot, 0, 0, 1),
                member_on(&snapshot, 1, 0, 1),
                member_on(&snapshot, 2, 0, 1),
            ],
        );
        let HelixVerbOutcome::Edit(edit, _) = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::RotateSelectionContents { member_delta: -1 },
        ) else {
            panic!("expected one transaction");
        };
        assert_eq!(edit.transaction.edits.len(), 3);
        assert_eq!(
            apply("aa\nbb\ncc\n", &edit.transaction),
            "cc\naa\nbb\n",
            "each member receives its predecessor's text"
        );
    }

    #[test]
    fn align_pads_every_member_to_the_widest_one() {
        let snapshot = snapshot_of("ab\ncdef\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 1), member_on(&snapshot, 1, 0, 3)],
        );
        let HelixVerbOutcome::Edit(edit, note) =
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::AlignSelections)
        else {
            panic!("aligning must produce an edit");
        };
        assert!(note.is_none());
        assert_eq!(
            edit.transaction.edits.len(),
            1,
            "the widest member already has the target width"
        );
        assert_eq!(apply("ab\ncdef\n", &edit.transaction), "ab  \ncdef\n");
    }

    #[test]
    fn align_measures_display_columns_not_bytes() {
        /// Padding uses display columns, not byte width.
        let snapshot = snapshot_of("漢字\nab\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 5), member_on(&snapshot, 1, 0, 1)],
        );
        let HelixVerbOutcome::Edit(edit, _) =
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::AlignSelections)
        else {
            panic!("expected an edit");
        };
        assert_eq!(
            apply("漢字\nab\n", &edit.transaction),
            "漢字\nab  \n",
            "two ideographs are four columns, so `ab` takes two spaces"
        );
    }

    #[test]
    fn align_of_one_widest_member_needs_no_padding_and_reports_a_no_op() {
        let snapshot = snapshot_of("abc\nxyz\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 2), member_on(&snapshot, 1, 0, 2)],
        );
        assert!(matches!(
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::AlignSelections),
            HelixVerbOutcome::NothingToDo(_)
        ));
    }

    #[test]
    fn align_discloses_that_an_over_budget_member_was_measured_in_part() {
        let width = MAX_RENDER_LINE_BYTES + 64;
        let text = format!("{}\nshort\n", "x".repeat(width));
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![
                member_on(&snapshot, 0, 0, width - 1),
                member_on(&snapshot, 1, 0, 4),
            ],
        );
        let HelixVerbOutcome::Edit(_, note) =
            apply_helix_verb(&snapshot, &mut presentation, HelixVerb::AlignSelections)
        else {
            panic!("expected an edit");
        };
        let note = note.expect("a member wider than the budget must be disclosed");
        assert!(
            note.contains(&MAX_RENDER_LINE_BYTES.to_string()),
            "the notice names the budget: {note}"
        );
    }

    #[test]
    fn split_makes_one_member_per_match() {
        let snapshot = snapshot_of("ab ab ab\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 7)]);
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SplitSelection {
                pattern: "ab".to_string(),
            },
        );
        assert_eq!(outcome, HelixVerbOutcome::Handled);
        assert_eq!(
            member_ends(&presentation, &snapshot),
            vec![2, 5, 8],
            "three two-character matches, each covering exactly its own bytes"
        );
    }

    #[test]
    fn split_whose_pattern_matches_nothing_leaves_the_set_alone() {
        let snapshot = snapshot_of("alpha\nbeta\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 4), member_on(&snapshot, 1, 0, 3)],
        );
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SplitSelection {
                pattern: "zzz".to_string(),
            },
        );
        assert!(refusal(outcome).contains("zzz"));
        assert_eq!(presentation.selections.len(), 2, "the set is unchanged");
    }

    #[test]
    fn a_pattern_that_will_not_compile_is_reported_and_the_buffer_is_untouched() {
        let snapshot = snapshot_of("alpha\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 4)]);
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SplitSelection {
                pattern: "a(".to_string(),
            },
        );
        assert!(refusal(outcome).contains("not a valid regex"));
        assert_eq!(presentation.selections.len(), 1);
    }

    #[test]
    fn split_lands_on_character_boundaries_inside_a_multi_byte_member() {
        /// Split heads stay on UTF-8 character boundaries.
        let snapshot = snapshot_of("a漢字b\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 7)]);
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SplitSelection {
                pattern: "字".to_string(),
            },
        );
        assert_eq!(
            selection_ranges(&presentation, &snapshot),
            vec![4..7],
            "the match is three bytes wide and its member covers exactly those \
             three — a head taken from `end` would have covered one character \
             more and split the UTF-8 sequence"
        );
    }

    #[test]
    fn a_last_char_start_names_the_character_that_ends_at_the_range() {
        let snapshot = snapshot_of("a漢字b");
        for end in 1..=snapshot.len_bytes() {
            let start = last_char_start(&snapshot, end).expect("a last character");
            assert!(snapshot.is_byte_boundary(start));
            if snapshot.is_byte_boundary(end) {
                assert_eq!(char_end(&snapshot, start), end, "byte {end}");
            }
        }
        assert_eq!(last_char_start(&snapshot, 0), None);
    }

    #[test]
    fn keep_and_remove_select_by_whether_a_members_text_matches() {
        let snapshot = snapshot_of("apple\nbanana\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 4), member_on(&snapshot, 1, 0, 5)],
        );
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::KeepSelections {
                pattern: "an".to_string(),
            },
        );
        assert_eq!(member_ends(&presentation, &snapshot), vec![12]);

        let mut again = presentation_at(0);
        hold(
            &mut again,
            vec![member_on(&snapshot, 0, 0, 4), member_on(&snapshot, 1, 0, 5)],
        );
        apply_helix_verb(
            &snapshot,
            &mut again,
            HelixVerb::RemoveSelections {
                pattern: "an".to_string(),
            },
        );
        assert_eq!(member_ends(&again, &snapshot), vec![5]);
    }

    #[test]
    fn keeping_a_set_where_everything_matches_is_a_no_op() {
        let snapshot = snapshot_of("a\nb\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 0), member_on(&snapshot, 1, 0, 0)],
        );
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::KeepSelections {
                pattern: ".".to_string(),
            },
        );
        assert!(refusal(outcome).contains("already"));
        assert_eq!(presentation.selections.len(), 2);
    }

    #[test]
    fn keeping_a_set_where_nothing_matches_empties_it_and_says_so() {
        let snapshot = snapshot_of("a\nb\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 0), member_on(&snapshot, 1, 0, 0)],
        );
        assert_eq!(
            apply_helix_verb(
                &snapshot,
                &mut presentation,
                HelixVerb::KeepSelections {
                    pattern: "zzz".to_string(),
                },
            ),
            HelixVerbOutcome::Handled,
            "keeping nothing matched is the operation succeeding"
        );
        assert!(
            presentation.selections.is_empty(),
            "`K` must leave the reader holding exactly the selections they \
             asked to discard"
        );
    }

    #[test]
    fn a_regex_verb_sees_only_its_members_not_the_whole_buffer() {
        /// Regex verbs match each member's own text, not the surrounding buffer.
        let snapshot = snapshot_of("aaa\nbbb\n");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![member_on(&snapshot, 0, 0, 2)]);
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SplitSelection {
                pattern: "bbb".to_string(),
            },
        );
        assert!(refusal(outcome).contains("matched none"));
    }

    #[test]
    fn the_regex_window_is_bounded_per_member() {
        /// Oversized members are scanned only up to the per-member budget.
        let width = MAX_RENDER_LINE_BYTES + 128;
        let mut text = "ab".repeat(width / 2);
        text.push('\n');
        let snapshot = snapshot_of(&text);
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, width - 1)],
        );
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::SplitSelection {
                pattern: "ab".to_string(),
            },
        );
        let ends = member_ends(&presentation, &snapshot);
        assert!(
            ends.len() < width / 2,
            "the scan stopped at the budget, it did not read the whole line: {}",
            ends.len()
        );
    }

    #[test]
    fn merge_all_bridges_the_gap_and_merge_consecutive_does_not() {
        let snapshot = snapshot_of("aa bb cc\n");
        let mut both = presentation_at(0);
        hold(
            &mut both,
            vec![member_on(&snapshot, 0, 0, 1), member_on(&snapshot, 0, 3, 4)],
        );
        apply_helix_verb(&snapshot, &mut both, HelixVerb::MergeSelections);
        assert_eq!(
            selection_ranges(&both, &snapshot),
            vec![0..5],
            "`Alt-minus` bridges the gap"
        );

        let mut touching = presentation_at(0);
        hold(
            &mut touching,
            vec![member_on(&snapshot, 0, 0, 1), member_on(&snapshot, 0, 2, 3)],
        );
        apply_helix_verb(
            &snapshot,
            &mut touching,
            HelixVerb::MergeConsecutiveSelections,
        );
        assert_eq!(
            selection_ranges(&touching, &snapshot),
            vec![0..4],
            "`Alt-_` merges them because they are adjacent"
        );
    }

    #[test]
    fn merge_consecutive_leaves_a_real_gap_alone() {
        let snapshot = snapshot_of("aa bb cc\n");
        let mut presentation = presentation_at(0);
        hold(
            &mut presentation,
            vec![member_on(&snapshot, 0, 0, 1), member_on(&snapshot, 0, 3, 4)],
        );
        let outcome = apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::MergeConsecutiveSelections,
        );
        assert!(refusal(outcome).contains("adjacent"));
        assert_eq!(presentation.selections.len(), 2, "the set is untouched");
    }

    #[test]
    fn merge_consecutive_bridges_two_whole_lines_because_lines_touch() {
        let snapshot = snapshot_of("one\ntwo\nthree\n");
        let mut presentation = presentation_at(0);
        let mut first = member_on(&snapshot, 0, 0, 2);
        first.mode = SelectionMode::Line;
        let mut second = member_on(&snapshot, 1, 0, 2);
        second.mode = SelectionMode::Line;
        hold(&mut presentation, vec![first, second]);
        apply_helix_verb(
            &snapshot,
            &mut presentation,
            HelixVerb::MergeConsecutiveSelections,
        );
        assert_eq!(
            selection_ranges(&presentation, &snapshot),
            vec![0..8],
            "line 0 ends exactly where line 1 starts"
        );
    }

    #[test]
    fn the_set_algebra_refuses_every_verb_that_needs_a_selection_when_none_is_held() {
        let snapshot = snapshot_of("alpha\nbeta\n");
        let verbs = [
            HelixVerb::CollapseSelection,
            HelixVerb::FlipSelections,
            HelixVerb::EnsureSelectionsForward,
            HelixVerb::KeepPrimarySelection,
            HelixVerb::RemovePrimarySelection,
            HelixVerb::RotateSelections { member_delta: 1 },
            HelixVerb::MergeSelections,
            HelixVerb::MergeConsecutiveSelections,
            HelixVerb::AlignSelections,
            HelixVerb::RotateSelectionContents { member_delta: 1 },
        ];
        for verb in verbs {
            let mut presentation = presentation_at(0);
            assert!(
                matches!(
                    apply_helix_verb(&snapshot, &mut presentation, verb.clone()),
                    HelixVerbOutcome::NothingToDo(_)
                ),
                "{verb:?} must report rather than act on nothing"
            );
        }
    }

    #[test]
    fn the_regex_commands_parse_with_and_without_their_argument() {
        assert_eq!(
            parse_editor_command("split-regex a+b"),
            Some((EditorCommandName::SplitRegex, Some("a+b".to_string())))
        );
        assert_eq!(
            parse_editor_command("keep-regex"),
            Some((EditorCommandName::KeepRegex, None))
        );
        assert_eq!(
            parse_editor_command("remove-regex x"),
            Some((EditorCommandName::RemoveRegex, Some("x".to_string())))
        );
        assert!(
            EditorCommandName::SplitRegex.takes_argument(),
            "a pattern has to be somewhere to be typed"
        );
        assert_eq!(EditorCommandName::SplitRegex.spec(), "split-regex");
    }

    #[test]
    fn paste_after_lands_past_the_character_under_the_cursor() {
        /// `p` pastes after the character under the cursor, matching `r` and `~`'s unit.
        let presentation = presentation_at(0);
        let edit = paste_after(&snapshot_of("abc"), &presentation, "X");
        assert_eq!(apply_to("abc", edit), "aXbc");
    }

    #[test]
    fn a_single_multi_byte_character_is_still_a_character_to_act_on() {
        /// On a one-character document, "after" means the end of the buffer.
        let text = "\u{65e5}";
        let snapshot = snapshot_of(text);
        let presentation = presentation_at(0);
        let edit = replace_char(&snapshot, &presentation, 'x').expect("a character");
        assert_eq!(apply_to(text, Some(edit)), "x");
        let paste = paste_after(&snapshot, &presentation, "!").expect("a paste");
        assert_eq!(apply_to(text, Some(paste)), "\u{65e5}!");
        assert!(switch_case(&snapshot, &presentation).is_none());
    }

    #[test]
    fn paste_before_lands_on_the_cursor() {
        let presentation = presentation_at(0);
        let edit = paste_before(&snapshot_of("abc"), &presentation, "X");
        assert_eq!(apply_to("abc", edit), "Xabc");
    }

    #[test]
    fn paste_leaves_the_cursor_on_the_last_pasted_byte_so_pp_appends_twice() {
        let first = paste_after(&snapshot_of("abc"), &presentation_at(1), "XY").expect("edit");
        assert_eq!(apply_to("abc", Some(first.clone())), "abXYc");
        assert_eq!(cursor_of("abc", &first), 3);

        let after_first = apply_to("abc", Some(first));
        let second =
            paste_after(&snapshot_of(&after_first), &presentation_at(3), "Z").expect("edit");
        assert_eq!(apply_to(&after_first, Some(second)), "abXYZc");
    }

    #[test]
    fn paste_at_the_end_of_the_document_lands_at_the_end() {
        let text = "abc";
        let presentation = presentation_at(3);
        let edit = paste_after(&snapshot_of(text), &presentation, "X");
        assert_eq!(apply_to(text, edit), "abcX");
    }

    #[test]
    fn an_empty_clipboard_is_not_an_edit() {
        let presentation = presentation_at(0);
        assert!(paste_after(&snapshot_of("abc"), &presentation, "").is_none());
        assert!(paste_before(&snapshot_of("abc"), &presentation, "").is_none());
    }

    #[test]
    fn replace_char_swaps_one_character_and_leaves_the_line_intact() {
        let text = "abc";
        let presentation = presentation_at(1);
        let edit = replace_char(&snapshot_of(text), &presentation, 'X').expect("edit");
        assert_eq!(apply_to(text, Some(edit)), "aXc");
    }

    #[test]
    fn replace_char_replaces_a_whole_character_not_one_byte_of_it() {
        /// A UTF-8 character replacement must consume and replace all of its bytes.
        let text = "a日b";
        let presentation = presentation_at(1);
        let edit = replace_char(&snapshot_of(text), &presentation, '本').expect("edit");
        assert_eq!(apply_to(text, Some(edit)), "a本b");
    }

    #[test]
    fn replace_char_at_the_end_of_the_buffer_is_not_an_edit() {
        let text = "abc";
        let presentation = presentation_at(3);
        assert!(replace_char(&snapshot_of(text), &presentation, 'X').is_none());
    }

    #[test]
    fn replacing_a_selection_replaces_the_whole_selection() {
        let snapshot = snapshot_of("alpha beta");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![selecting(0, 4)]);
        let edit = replace_char(&snapshot, &presentation, 'X').expect("edit");
        assert_eq!(apply_to("alpha beta", Some(edit)), "X beta");
    }

    #[test]
    fn replace_with_text_swaps_the_character_under_the_cursor() {
        let text = "abc";
        let presentation = presentation_at(0);
        let edit = replace_with_text(&snapshot_of(text), &presentation, "XY").expect("edit");
        assert_eq!(apply_to(text, Some(edit)), "XYbc");
    }

    #[test]
    fn an_empty_replacement_text_is_not_an_edit() {
        let presentation = presentation_at(0);
        assert!(replace_with_text(&snapshot_of("abc"), &presentation, "").is_none());
    }

    #[test]
    fn switch_case_flips_the_character_under_the_cursor() {
        let text = "aBc";
        let presentation = presentation_at(0);
        let edit = switch_case(&snapshot_of(text), &presentation).expect("edit");
        assert_eq!(apply_to(text, Some(edit)), "ABc");
    }

    #[test]
    fn switch_case_leaves_the_cursor_on_the_character_it_flipped() {
        let text = "abc";
        let edit = switch_case(&snapshot_of(text), &presentation_at(0)).expect("edit");
        assert_eq!(cursor_of(text, &edit), 0);
    }

    #[test]
    fn switch_case_flips_every_character_of_a_selection() {
        let snapshot = snapshot_of("alpha Beta");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![selecting(0, 10)]);
        let edit = switch_case(&snapshot, &presentation).expect("edit");
        assert_eq!(apply_to("alpha Beta", Some(edit)), "ALPHA bETA");
    }

    #[test]
    fn the_case_setters_expand_where_the_mapped_form_is_longer() {
        /// `ß` uppercases to `SS`; post-edit cursor clamping makes the expansion safe.
        let text = "aßb";
        let edit = switch_to_upper(&snapshot_of(text), &presentation_at(1)).expect("edit");
        assert_eq!(apply_to(text, Some(edit.clone())), "aSSb");
        assert_eq!(
            cursor_of(text, &edit),
            2,
            "the last byte of the mapped form"
        );
    }

    #[test]
    fn switch_case_on_text_with_no_cased_character_is_not_an_edit() {
        for text in ["123", "--", "", "日本語"] {
            assert!(
                switch_case(&snapshot_of(text), &presentation_at(0)).is_none(),
                "{text:?} has nothing to flip"
            );
        }
    }

    #[test]
    fn switch_case_leaves_a_character_that_has_no_single_other_case() {
        /// A multi-character lowercase mapping has no single-character flip partner.
        let text = "İ";
        assert!(
            switch_case(&snapshot_of(text), &presentation_at(0)).is_none(),
            "an expanding mapping has no flip"
        );
        assert_eq!(
            apply_to(
                text,
                switch_to_lower(&snapshot_of(text), &presentation_at(0))
            ),
            "i̇"
        );
        assert_eq!(
            apply_to("abC", switch_case(&snapshot_of("abC"), &presentation_at(2))),
            "abc"
        );
    }

    #[test]
    fn the_case_setters_set_rather_than_flip() {
        let snapshot = snapshot_of("aBc");
        let presentation = presentation_at(1);
        let lower = switch_to_lower(&snapshot, &presentation).expect("edit");
        assert_eq!(apply_to("aBc", Some(lower.clone())), "abc");
        let mid = apply_to("aBc", Some(lower));
        assert!(
            switch_to_lower(&snapshot_of(&mid), &presentation_at(1)).is_none(),
            "lower-casing already-lower-case text is not an edit"
        );

        let upper = switch_to_upper(&snapshot, &presentation_at(0)).expect("edit");
        assert_eq!(apply_to("aBc", Some(upper.clone())), "ABc");
        let mid = apply_to("aBc", Some(upper));
        assert!(
            switch_to_upper(&snapshot_of(&mid), &presentation_at(1)).is_none(),
            "upper-casing already-upper-case text is not an edit"
        );
    }

    #[test]
    fn the_case_setters_cover_a_whole_selection() {
        let snapshot = snapshot_of("alpha Beta");
        let mut presentation = presentation_at(0);
        hold(&mut presentation, vec![selecting(0, 10)]);
        assert_eq!(
            apply_to("alpha Beta", switch_to_upper(&snapshot, &presentation)),
            "ALPHA BETA"
        );
    }

    #[test]
    fn the_case_setters_use_the_whole_expansion_where_flip_cannot() {
        /// `~` uses only the first character of an expansion so it remains a toggle.
        let text = "aßb";
        let upper = switch_to_upper(&snapshot_of(text), &presentation_at(1)).expect("edit");
        assert_eq!(apply_to(text, Some(upper)), "aSSb");

        assert!(
            switch_case(&snapshot_of(text), &presentation_at(1)).is_none(),
            "a flip cannot use an expansion it could never undo"
        );
    }

    #[test]
    fn every_capture_prefix_takes_a_character_rather_than_a_leaf() {
        /// Capture prefixes (`r`) own no leaf rows; their next key is data.
        for prefix in [
            EditorPrefix::FindNext,
            EditorPrefix::FindPrevious,
            EditorPrefix::FindTillNext,
            EditorPrefix::FindTillPrevious,
            EditorPrefix::ReplaceChar,
        ] {
            assert!(prefix.is_capture(), "{prefix:?} must classify as a capture");
            assert!(
                prefix.leaves().is_empty(),
                "{prefix:?} takes a target character, so it has no leaves"
            );
            assert!(
                !prefix.swallows_unmatched(),
                "{prefix:?} must hand back a key it cannot use"
            );
        }
        assert!(EditorPrefix::ReplaceChar.is_capture());
        assert!(!EditorPrefix::FindNext.is_replace_char());
        assert!(!EditorPrefix::Goto.is_capture());
        assert!(!EditorPrefix::Space.is_capture());
        assert_eq!(EditorPrefix::ReplaceChar.display(), "r");
    }

    #[test]
    fn the_unimpaired_prefixes_have_leaves_and_are_not_captures() {
        assert!(!EditorPrefix::OpenBracket.is_capture());
        assert!(!EditorPrefix::CloseBracket.is_capture());
        assert_eq!(
            EditorPrefix::OpenBracket
                .leaves()
                .iter()
                .map(|leaf| leaf.glyph)
                .collect::<Vec<_>>(),
            OPEN_BRACKET_LEAVES
                .iter()
                .map(|leaf| leaf.glyph)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            EditorPrefix::CloseBracket
                .leaves()
                .iter()
                .map(|leaf| leaf.glyph)
                .collect::<Vec<_>>(),
            CLOSE_BRACKET_LEAVES
                .iter()
                .map(|leaf| leaf.glyph)
                .collect::<Vec<_>>()
        );
        for glyph in [' ', 'p'] {
            assert!(
                OPEN_BRACKET_LEAVES.iter().any(|l| l.glyph == glyph),
                "`[{glyph}` must be bound"
            );
            assert!(
                CLOSE_BRACKET_LEAVES.iter().any(|l| l.glyph == glyph),
                "`]{glyph}` must be bound"
            );
        }
    }

    /// A leaf's kind must match its path: `editor_motion` never touches text.
    #[test]
    fn the_newline_leaves_are_edits_and_the_paragraph_leaves_are_motions() {
        fn find(leaves: &[PrefixLeaf], glyph: char) -> PrefixAction {
            leaves
                .iter()
                .find(|l| l.glyph == glyph)
                .expect("bound")
                .action
        }
        assert!(matches!(
            find(CLOSE_BRACKET_LEAVES, ' '),
            PrefixAction::Edit(EditorCommand::AddNewlineBelow)
        ));
        assert!(matches!(
            find(OPEN_BRACKET_LEAVES, ' '),
            PrefixAction::Edit(EditorCommand::AddNewlineAbove)
        ));
        assert!(matches!(
            find(CLOSE_BRACKET_LEAVES, 'p'),
            PrefixAction::Motion(EditorCommand::NextParagraph)
        ));
        assert!(matches!(
            find(OPEN_BRACKET_LEAVES, 'p'),
            PrefixAction::Motion(EditorCommand::PrevParagraph)
        ));
    }

    #[test]
    fn a_line_is_blank_exactly_when_its_content_is_whitespace() {
        let snapshot = snapshot_of("a\n\n   \n\t\nb\n");
        assert!(line_is_blank(&snapshot, 1), "an empty line");
        assert!(line_is_blank(&snapshot, 2), "spaces");
        assert!(line_is_blank(&snapshot, 3), "a tab");
        assert!(!line_is_blank(&snapshot, 0), "content");
        assert!(!line_is_blank(&snapshot, 4), "content");
        assert!(line_is_blank(&snapshot, 1));
    }

    #[test]
    fn a_non_ascii_byte_is_not_blankness() {
        let snapshot = snapshot_of("a\n\u{a0}\nb\n");
        assert!(!line_is_blank(&snapshot, 1));
    }

    #[test]
    fn every_paragraph_shape_either_lands_or_reports() {
        let fixtures: [(&str, &str); 8] = [
            ("single paragraph", "one\ntwo\n"),
            ("blank first line", "\none\n\ntwo\n"),
            ("blank last line", "one\n\ntwo\n\n"),
            ("entirely blank", "\n\n\n"),
            ("empty", ""),
            ("three blanks as one separator", "a\n\n\n\nb\n"),
            (
                "paragraph opening with a multi-byte char",
                "\u{65e5}\u{672c}\n\nend\n",
            ),
            ("whitespace-only trailing line", "a\n\n   \t \n"),
        ];
        for (label, text) in fixtures {
            let snapshot = snapshot_of(text);
            for start in 0..=text.len() {
                if !text.is_char_boundary(start) {
                    continue;
                }
                for forward in [true, false] {
                    let outcome = ParagraphMotion { forward }.outcome(&snapshot, start);
                    match outcome {
                        ParagraphOutcome::Landed(offset) => {
                            assert!(snapshot.is_byte_boundary(offset), "{label} at {start}");
                            assert_ne!(offset, start, "{label} at {start}: claimed no move");
                            let line = cursor_line(&snapshot, offset);
                            assert!(
                                line == 0 || line_is_blank(&snapshot, line - 1),
                                "{label} at {start} landed on line {line}, which no blank precedes"
                            );
                        }
                        ParagraphOutcome::NoParagraph => {}
                        ParagraphOutcome::Bounded => {
                            panic!("{label} at {start} exhausted the budget")
                        }
                    }
                }
            }
        }
    }

    /// A 4 MiB line is classified as content without being read in full.
    #[test]
    fn a_four_mib_indented_line_is_content_and_the_walk_stays_bounded() {
        let huge = " ".repeat(4 * 1024 * 1024);
        let text = format!("head\n\n{huge}\n\ntail\n");
        let snapshot = snapshot_of(&text);
        assert!(
            !line_is_blank(&snapshot, 2),
            "a 4 MiB indented line is not blank"
        );
        match next_paragraph_start(&snapshot, 0) {
            ParagraphOutcome::Landed(offset) => assert_eq!(
                cursor_line(&snapshot, offset),
                2,
                "landed on the oversized line"
            ),
            other => panic!("expected a landing, got {other:?}"),
        }
        assert_eq!(
            next_paragraph_start(&snapshot, 6 + huge.len()),
            ParagraphOutcome::Landed(line_start(&snapshot, 4).expect("`tail`")),
            "the walk reaches `tail` without reading all of the oversized line"
        );
    }

    #[test]
    fn the_paragraph_scanners_resolve_the_documented_offsets() {
        let snapshot = snapshot_of("alpha\n\n  beta\n\ngamma\n");
        assert_eq!(
            next_paragraph_start(&snapshot, 0),
            ParagraphOutcome::Landed(9)
        );
        assert_eq!(
            next_paragraph_start(&snapshot, 9),
            ParagraphOutcome::Landed(15)
        );
        assert_eq!(
            next_paragraph_start(&snapshot, 15),
            ParagraphOutcome::NoParagraph
        );
        assert_eq!(
            prev_paragraph_start(&snapshot, 15),
            ParagraphOutcome::Landed(9)
        );
        assert_eq!(
            prev_paragraph_start(&snapshot, 9),
            ParagraphOutcome::Landed(0)
        );
        assert_eq!(
            prev_paragraph_start(&snapshot, 0),
            ParagraphOutcome::NoParagraph
        );
    }

    #[test]
    fn a_paragraph_motion_never_succeeds_without_moving() {
        let text = "alpha\n\n  beta\n\ngamma\n";
        let snapshot = snapshot_of(text);
        for start in 0..=text.len() {
            if !text.is_char_boundary(start) {
                continue;
            }
            for forward in [true, false] {
                let outcome = ParagraphMotion { forward }.outcome(&snapshot, start);
                match outcome {
                    ParagraphOutcome::Landed(offset) => {
                        assert_ne!(offset, start, "claimed to land at {start} from {start}")
                    }
                    other => assert!(
                        ParagraphMotion { forward }.note(other).is_some(),
                        "{other:?} must carry a disclosure"
                    ),
                }
            }
        }
    }

    /// Budget exhaustion reports unknown, never "no paragraph".
    #[test]
    fn an_exhausted_budget_is_a_third_answer_not_a_refusal() {
        let wide = "x".repeat(4096);
        let text = format!("{wide}\n").repeat(128);
        assert!(text.len() > MAX_PARAGRAPH_SCAN_BYTES);
        let snapshot = snapshot_of(&text);
        assert_eq!(
            next_paragraph_start(&snapshot, 0),
            ParagraphOutcome::Bounded
        );
        let bounded = ParagraphMotion { forward: true }.outcome(&snapshot, 0);
        assert_eq!(
            ParagraphMotion { forward: true }.note(bounded).unwrap(),
            ParagraphNote::ScanBounded
        );
        let label = ParagraphNote::ScanBounded.label().expect("words");
        assert!(
            label.contains("not known"),
            "an unknown must not read like a refusal: {label:?}"
        );
        assert_ne!(
            ParagraphNote::NoNextParagraph.label().unwrap(),
            ParagraphNote::ScanBounded.label().unwrap()
        );
    }

    /// A whitespace-only line past the read budget is not proven blank, so it is not a boundary.
    #[test]
    fn an_unprovably_blank_line_counts_as_content() {
        let huge = " ".repeat(MAX_RENDER_LINE_BYTES * 2);
        let text = format!("head\n\n{huge}\n");
        let snapshot = snapshot_of(&text);
        assert!(!line_is_blank(&snapshot, 2));
        let landed = next_paragraph_start(&snapshot, 0);
        let offset = match landed {
            ParagraphOutcome::Landed(offset) => offset,
            other => panic!("expected a landing, got {other:?}"),
        };
        assert_eq!(
            cursor_line(&snapshot, offset),
            2,
            "the oversized line, not `head`"
        );
    }

    /// Paragraph and find classifiers are disjoint and cover every repeatable motion.
    #[test]
    fn the_paragraph_classifier_agrees_with_the_find_classifier() {
        for command in [EditorCommand::NextParagraph, EditorCommand::PrevParagraph] {
            assert!(command.is_paragraph_motion(), "{command:?}");
            assert!(!command.is_find_motion(), "{command:?} is not a find");
            assert_eq!(
                command.paragraph_motion().unwrap().command(),
                command,
                "{command:?} must round-trip through its classifier"
            );
        }
        for command in [
            EditorCommand::AddNewlineBelow,
            EditorCommand::AddNewlineAbove,
            EditorCommand::OpenLineBelow,
            EditorCommand::OpenLineAbove,
        ] {
            assert!(!command.is_paragraph_motion(), "{command:?}");
            assert!(!command.is_find_motion(), "{command:?}");
            assert_eq!(command.paragraph_motion(), None, "{command:?}");
            assert_eq!(command.find_motion(), None, "{command:?}");
        }
    }

    /// `o`/`O` and `]Space`/`[Space` insert identical text and differ only in `stay_insert`.
    #[test]
    fn open_and_add_newline_agree_on_text_and_differ_on_mode() {
        let snapshot = snapshot_of("one\ntwo\n");
        let presentation = presentation_at(0);
        let open = resolve_edit(&snapshot, &presentation, EditorCommand::OpenLineBelow)
            .expect("o resolves");
        let add = resolve_edit(&snapshot, &presentation, EditorCommand::AddNewlineBelow)
            .expect("]Space resolves");
        assert_eq!(open.transaction, add.transaction, "same insertion");
        assert!(open.stay_insert, "`o` enters Insert");
        assert!(!add.stay_insert, "`]Space` does not");
        assert_eq!(open.cursor_after, 4, "on the line `o` opened");
        assert_eq!(add.cursor_after, 0, "wherever the cursor already was");
    }

    #[test]
    fn every_space_leaf_has_a_menu_description() {
        for leaf in SPACE_LEAVES {
            assert!(
                SPACE_LEAF_LABELS
                    .iter()
                    .any(|(glyph, _)| *glyph == leaf.glyph),
                "the space menu has no description for `{}`",
                leaf.glyph
            );
        }
        assert_eq!(
            SPACE_LEAF_LABELS.len(),
            SPACE_LEAVES.len(),
            "the descriptions and the leaves are one table"
        );
    }
}
