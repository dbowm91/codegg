//! VIM profile grammar for the editor: Normal, Visual, and insert entry.
//!
//! This module owns the VIM motion layer. It lives beside the Helix dispatch in
//! `commands/editor.rs` and is selected by `EditorState::vim_mode`. Every edit
//! goes through the same `submit_edit` funnel, undo tree, and register store the
//! Helix path uses; the state here is only the pending gesture (operator,
//! counts, register, visual anchor, last find).

use std::ops::Range;

use codegg_document::{DocumentSnapshot, TextEdit, TextTransaction};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthChar;

use crate::app::state::editor::{EditorNotice, EditorState};
use crate::app::App;
use crate::document_session::{RegisterName, RegisterWrite};
use crate::editor::{self, EditorCommand, EditorEdit, EditorMode};
use crate::editor_match;
use crate::helix_selection::{self, Selection, SelectionMode};
use crate::input::{HelpMode, HelpRoute, InputMode};
use crate::text_geometry;

use super::editor::BufferKey;

/// One pending multi-key VIM gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VimPending {
    #[default]
    None,
    Goto,
    View,
    TextObject {
        around: bool,
    },
    Find {
        forward: bool,
        till: bool,
    },
    ReplaceChar,
    Register,
}

/// The operator waiting for a motion, text object, or doubled key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimOperator {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    CaseFlip,
    CaseLower,
    CaseUpper,
}

/// Visual selection granularity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VimVisual {
    #[default]
    None,
    Char,
    Line,
    Block,
}

/// The last `f`/`F`/`t`/`T` target, repeated by `;` and `,`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VimFind {
    pub ch: char,
    pub forward: bool,
    pub till: bool,
}

/// VIM gesture state carried on `EditorState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VimState {
    pub pending: VimPending,
    pub operator: Option<VimOperator>,
    pub operator_count: Option<usize>,
    pub count: Option<usize>,
    pub register: Option<RegisterName>,
    pub visual: VimVisual,
    pub visual_anchor: Option<usize>,
    pub visual_col: Option<usize>,
    pub last_find: Option<VimFind>,
}

impl VimState {
    pub(crate) fn clear_pending_only(&mut self) {
        self.pending = VimPending::None;
        self.operator = None;
        self.operator_count = None;
        self.count = None;
        self.register = None;
    }

    pub(crate) fn clear_gesture_keep_find(&mut self) {
        self.clear_pending_only();
    }

    pub(crate) fn clear_gesture(&mut self) {
        self.clear_pending_only();
        self.last_find = None;
    }

    pub(crate) fn clear_visual(&mut self) {
        self.visual = VimVisual::None;
        self.visual_anchor = None;
        self.visual_col = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VimKey {
    Char(char),
    Ctrl(char),
    Esc,
    Enter,
    Backspace,
    Tab,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Other,
}

fn classify_key(key: KeyEvent) -> Option<VimKey> {
    if key.modifiers == KeyModifiers::CONTROL {
        return match key.code {
            KeyCode::Char(ch) => Some(VimKey::Ctrl(ch.to_ascii_lowercase())),
            _ => None,
        };
    }
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
    {
        return None;
    }
    Some(match key.code {
        KeyCode::Char(ch) => VimKey::Char(ch),
        KeyCode::Esc => VimKey::Esc,
        KeyCode::Enter => VimKey::Enter,
        KeyCode::Backspace => VimKey::Backspace,
        KeyCode::Tab => VimKey::Tab,
        KeyCode::Delete => VimKey::Delete,
        KeyCode::Left => VimKey::Left,
        KeyCode::Right => VimKey::Right,
        KeyCode::Up => VimKey::Up,
        KeyCode::Down => VimKey::Down,
        KeyCode::Home => VimKey::Home,
        KeyCode::End => VimKey::End,
        KeyCode::PageUp => VimKey::PageUp,
        KeyCode::PageDown => VimKey::PageDown,
        _ => VimKey::Other,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VimMotion {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    FirstNonBlank,
    LineEnd,
    WordForward { big: bool },
    WordBackward { big: bool },
    WordEnd { big: bool },
    GotoFirst,
    GotoLast,
    GotoPercent,
    ScreenHigh,
    ScreenMiddle,
    ScreenLow,
    NextParagraph,
    PrevParagraph,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    LineDown,
    LineUp,
    PreviousWordEnd {
        big: bool,
    },
    Underline,
    LastNonBlank,
    NextSentence,
    PrevSentence,
}

#[derive(Debug, Clone, Copy)]
enum MotionLanding {
    Offset(usize),
    Line(usize),
}

#[derive(Debug, Clone)]
struct MotionOutcome {
    landing: MotionLanding,
    desired: Option<usize>,
    charwise: Option<Range<usize>>,
    linewise: Option<(usize, usize)>,
}

struct MotionCtx<'a> {
    snapshot: &'a DocumentSnapshot,
    cursor: usize,
    viewport_line: usize,
    window: usize,
    desired_column: Option<usize>,
}

fn snapshot_of(state: &EditorState) -> Option<DocumentSnapshot> {
    state
        .session
        .as_ref()
        .and_then(|session| session.try_snapshot())
}

fn window_of(state: &EditorState, fallback: usize) -> usize {
    state
        .session
        .as_ref()
        .map(|session| session.presentation().visible_lines)
        .filter(|visible| *visible > 0)
        .unwrap_or(fallback)
        .max(1)
}

fn cursor_of(state: &EditorState) -> usize {
    state
        .session
        .as_ref()
        .map(|session| session.presentation().cursor_byte)
        .unwrap_or(0)
}

fn clamp(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    editor::clamp_offset(snapshot, offset)
}

fn char_after(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let offset = clamp(snapshot, offset);
    if offset >= snapshot.len_bytes() {
        return offset;
    }
    editor::next_char_boundary(snapshot, offset).unwrap_or(snapshot.len_bytes())
}

fn normal_cursor(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let offset = clamp(snapshot, offset);
    let line = editor::cursor_line(snapshot, offset);
    let start = editor::line_start(snapshot, line).unwrap_or(0);
    let end = editor::line_content_end(snapshot, line).unwrap_or(start);
    let clamped = offset.min(end).max(start);
    if end > start && clamped >= end {
        editor::prev_char_boundary(snapshot, end)
    } else {
        clamped
    }
}

fn next_char_in_line(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let offset = clamp(snapshot, offset);
    let line = editor::cursor_line(snapshot, offset);
    let end = editor::line_content_end(snapshot, line).unwrap_or(offset);
    match editor::next_char_boundary(snapshot, offset) {
        Some(next) if next <= end => next,
        _ => end,
    }
}

fn line_first_nonblank(snapshot: &DocumentSnapshot, line: usize) -> usize {
    let line = line.min(editor::last_line_of(snapshot));
    let start = editor::line_start(snapshot, line).unwrap_or(0);
    editor::first_non_whitespace(snapshot, line).unwrap_or(start)
}

/// Zero-based last line the cursor can sit on.
///
/// `len_lines()` counts the empty line a trailing newline opens; byte
/// offsets never resolve into it, so line motions clamp here instead of
/// landing past the terminator.
fn last_reachable_line(snapshot: &DocumentSnapshot) -> usize {
    let bytes = snapshot.len_bytes();
    if bytes == 0 {
        0
    } else {
        editor::cursor_line(snapshot, bytes - 1)
    }
}

fn previous_word_end(snapshot: &DocumentSnapshot, cursor: usize, big: bool) -> usize {
    let cursor = normal_cursor(snapshot, cursor);
    if cursor == 0 {
        return 0;
    }
    let mut pos = cursor;
    if is_wn_char(snapshot, cursor) {
        let previous = editor::prev_char_boundary(snapshot, pos);
        if is_wn_char(snapshot, previous) && word_same_class(snapshot, previous, cursor, big) {
            while pos > 0 {
                let candidate = editor::prev_char_boundary(snapshot, pos);
                if !is_wn_char(snapshot, candidate)
                    || !word_same_class(snapshot, candidate, cursor, big)
                {
                    break;
                }
                pos = candidate;
            }
            if pos == 0 {
                return 0;
            }
            pos = editor::prev_char_boundary(snapshot, pos);
        } else {
            pos = previous;
        }
    } else {
        pos = editor::prev_char_boundary(snapshot, pos);
    }
    while pos > 0 && !is_wn_char(snapshot, pos) {
        pos = editor::prev_char_boundary(snapshot, pos);
    }
    if is_wn_char(snapshot, pos) {
        pos
    } else {
        0
    }
}

fn line_count_chars(snapshot: &DocumentSnapshot, mut offset: usize, count: usize) -> usize {
    let end =
        editor::line_content_end(snapshot, editor::cursor_line(snapshot, offset)).unwrap_or(offset);
    let mut remaining = count;
    while remaining > 0 && offset < end {
        match editor::next_char_boundary(snapshot, offset) {
            Some(next) => {
                offset = next.min(end);
                remaining -= 1;
            }
            None => break,
        }
    }
    offset
}

fn line_back_chars(snapshot: &DocumentSnapshot, mut offset: usize, count: usize) -> usize {
    let start = editor::line_start(snapshot, editor::cursor_line(snapshot, offset)).unwrap_or(0);
    let mut remaining = count;
    while remaining > 0 && offset > start {
        offset = editor::prev_char_boundary(snapshot, offset).max(start);
        remaining -= 1;
    }
    offset
}

fn line_chars_available(snapshot: &DocumentSnapshot, offset: usize) -> usize {
    let line = editor::cursor_line(snapshot, offset);
    let end = editor::line_content_end(snapshot, line).unwrap_or(offset);
    let mut pos = clamp(snapshot, offset);
    let mut chars = 0;
    while pos < end {
        match editor::next_char_boundary(snapshot, pos) {
            Some(next) => {
                pos = next.min(end);
                chars += 1;
            }
            None => break,
        }
    }
    chars
}

fn byte_class(snapshot: &DocumentSnapshot, offset: usize) -> Option<text_geometry::WordClass> {
    snapshot.byte_at(offset).map(text_geometry::classify_byte)
}

fn is_wn_char(snapshot: &DocumentSnapshot, offset: usize) -> bool {
    match byte_class(snapshot, offset) {
        Some(text_geometry::WordClass::Whitespace) | None => false,
        _ => true,
    }
}

fn word_next_same_class(
    snapshot: &DocumentSnapshot,
    mut pos: usize,
    class: text_geometry::WordClass,
) -> usize {
    let end = snapshot.len_bytes();
    while pos < end {
        if byte_class(snapshot, pos) != Some(class) {
            break;
        }
        match editor::next_char_boundary(snapshot, pos) {
            Some(next) => pos = next,
            None => break,
        }
    }
    pos
}

fn word_forward_one(snapshot: &DocumentSnapshot, offset: usize, big: bool) -> Option<usize> {
    let end = snapshot.len_bytes();
    let mut pos = clamp(snapshot, offset);
    if pos >= end {
        return None;
    }
    if big {
        if is_wn_char(snapshot, pos) {
            while pos < end && is_wn_char(snapshot, pos) {
                pos = editor::next_char_boundary(snapshot, pos).unwrap_or(end);
            }
        }
        while pos < end && !is_wn_char(snapshot, pos) {
            pos = editor::next_char_boundary(snapshot, pos).unwrap_or(end);
        }
    } else {
        let class = byte_class(snapshot, pos)?;
        if class != text_geometry::WordClass::Whitespace {
            pos = word_next_same_class(snapshot, pos, class);
        }
        while pos < end && byte_class(snapshot, pos) == Some(text_geometry::WordClass::Whitespace) {
            pos = editor::next_char_boundary(snapshot, pos).unwrap_or(end);
        }
    }
    (pos < end).then_some(pos)
}

fn word_backward_one(snapshot: &DocumentSnapshot, offset: usize, big: bool) -> Option<usize> {
    let mut pos = clamp(snapshot, offset);
    if pos == 0 {
        return None;
    }
    pos = editor::prev_char_boundary(snapshot, pos);
    let is_space = |snapshot: &DocumentSnapshot, offset: usize| {
        if big {
            !is_wn_char(snapshot, offset)
        } else {
            byte_class(snapshot, offset) == Some(text_geometry::WordClass::Whitespace)
        }
    };
    while pos > 0 && is_space(snapshot, pos) {
        pos = editor::prev_char_boundary(snapshot, pos);
    }
    if is_space(snapshot, pos) {
        return Some(0);
    }
    if big {
        while pos > 0 && is_wn_char(snapshot, editor::prev_char_boundary(snapshot, pos)) {
            pos = editor::prev_char_boundary(snapshot, pos);
        }
    } else {
        let class = byte_class(snapshot, pos)?;
        while pos > 0 {
            let previous = editor::prev_char_boundary(snapshot, pos);
            if byte_class(snapshot, previous) != Some(class) {
                break;
            }
            pos = previous;
        }
    }
    Some(pos)
}

fn word_end_one(snapshot: &DocumentSnapshot, offset: usize, big: bool) -> Option<usize> {
    let end = snapshot.len_bytes();
    let mut pos = clamp(snapshot, offset);
    if pos >= end {
        return None;
    }
    pos = match editor::next_char_boundary(snapshot, pos) {
        Some(next) => next,
        None => return None,
    };
    while pos < end {
        if big {
            if !is_wn_char(snapshot, pos) {
                pos = editor::next_char_boundary(snapshot, pos).unwrap_or(end);
                continue;
            }
            let mut last = pos;
            while let Some(next) = editor::next_char_boundary(snapshot, last) {
                if !is_wn_char(snapshot, next) {
                    break;
                }
                last = next;
            }
            return Some(last);
        }
        let Some(class) = byte_class(snapshot, pos) else {
            break;
        };
        if class == text_geometry::WordClass::Whitespace {
            pos = editor::next_char_boundary(snapshot, pos).unwrap_or(end);
            continue;
        }
        let mut last = pos;
        let mut cursor = pos;
        while let Some(next) = editor::next_char_boundary(snapshot, cursor) {
            if byte_class(snapshot, next) != Some(class) {
                break;
            }
            last = next;
            cursor = next;
        }
        return Some(last);
    }
    None
}

fn repeat_word_step(
    snapshot: &DocumentSnapshot,
    start: usize,
    count: usize,
    step: impl Fn(&DocumentSnapshot, usize) -> Option<usize>,
) -> Option<usize> {
    let mut pos = start;
    let mut moved = false;
    for _ in 0..count.max(1) {
        match step(snapshot, pos) {
            Some(next) => {
                if next != pos {
                    moved = true;
                }
                pos = next;
            }
            None => break,
        }
    }
    moved.then_some(pos)
}

fn settle_cursor(state: &mut EditorState, offset: usize, desired: Option<usize>, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let cursor = normal_cursor(&snapshot, offset);
    let line = editor::cursor_line(&snapshot, cursor);
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.cursor_byte = cursor;
        presentation.desired_column = desired;
        presentation.view_scroll = None;
        presentation.viewport_line = editor::reveal_cursor(
            presentation.viewport_line,
            line,
            window.max(1),
            editor::last_line_of(&snapshot),
        );
        if presentation.mode != EditorMode::Insert {
            presentation.mode = EditorMode::Normal;
            presentation.clear_selections();
        }
    }
}

fn settle_at_line(state: &mut EditorState, line: usize, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let line = line.min(editor::last_line_of(&snapshot));
    let offset = line_first_nonblank(&snapshot, line);
    let line = editor::cursor_line(&snapshot, offset);
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.cursor_byte = offset;
        presentation.desired_column = None;
        presentation.view_scroll = None;
        presentation.viewport_line = editor::reveal_cursor(
            presentation.viewport_line,
            line,
            window.max(1),
            editor::last_line_of(&snapshot),
        );
        if presentation.mode != EditorMode::Insert {
            presentation.mode = EditorMode::Normal;
            presentation.clear_selections();
        }
    }
}

fn start_insert_at(state: &mut EditorState, offset: usize, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let pos = editor::clamp_offset(&snapshot, offset);
    let line = editor::cursor_line(&snapshot, pos);
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.cursor_byte = pos;
        presentation.desired_column = None;
        presentation.view_scroll = None;
        presentation.clear_selections();
        presentation.mode = EditorMode::Insert;
        presentation.viewport_line = editor::reveal_cursor(
            presentation.viewport_line,
            line,
            window.max(1),
            editor::last_line_of(&snapshot),
        );
    }
}

fn build_custom_edit(
    snapshot: &DocumentSnapshot,
    edits: Vec<TextEdit>,
    cursor_after: usize,
    stay_insert: bool,
) -> Option<EditorEdit> {
    if edits.is_empty() {
        return None;
    }
    let transaction = TextTransaction::new(edits);
    let inverse = editor::invert(snapshot, &transaction)?;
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
        cursor_after,
        stay_insert,
    })
}

fn register_refused(state: &mut EditorState, register: RegisterName) -> bool {
    if register == RegisterName::Search {
        state.set_notice(EditorNotice::Note(
            "the search register is read-only — it holds the last search pattern".to_string(),
        ));
        true
    } else {
        false
    }
}

fn write_register_text(
    state: &mut EditorState,
    register: RegisterName,
    text: &str,
) -> Option<String> {
    if text.is_empty() || register == RegisterName::Search {
        return None;
    }
    let names: Vec<RegisterName> = match register {
        RegisterName::Named(name) => vec![RegisterName::Named(name), RegisterName::Unnamed],
        RegisterName::Unnamed => vec![RegisterName::Unnamed],
        RegisterName::Blackhole | RegisterName::Search => Vec::new(),
    };
    let mut notice = None;
    if let Some(session) = state.session.as_mut() {
        for name in names {
            if let RegisterWrite::Truncated { stored, requested } =
                session.presentation_mut().write_register(name, text)
            {
                notice = Some(format!(
                    "{} kept the first {stored} of {requested} bytes",
                    name.label()
                ));
            }
        }
    }
    notice
}

fn block_yank_text(snapshot: &DocumentSnapshot, ranges: &[Range<usize>]) -> String {
    ranges
        .iter()
        .filter(|range| range.start < range.end)
        .map(|range| {
            snapshot
                .read_bytes(range.start, range.end)
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn not_editable_notice(state: &mut EditorState) {
    let notice = if state.is_writer() {
        EditorNotice::Note("the editor cannot accept edits right now".to_string())
    } else {
        EditorNotice::ReadOnly
    };
    state.set_notice(notice);
}

fn transform_case(operator: VimOperator, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match operator {
            VimOperator::CaseFlip => {
                if ch.is_lowercase() {
                    out.extend(ch.to_uppercase());
                } else if ch.is_uppercase() {
                    out.extend(ch.to_lowercase());
                } else {
                    out.push(ch);
                }
            }
            VimOperator::CaseLower => out.extend(ch.to_lowercase()),
            VimOperator::CaseUpper => out.extend(ch.to_uppercase()),
            _ => out.push(ch),
        }
    }
    out
}

fn ranges_covered_lines(
    snapshot: &DocumentSnapshot,
    ranges: &[Range<usize>],
) -> Option<(usize, usize)> {
    let len = snapshot.len_bytes();
    if len == 0 {
        return None;
    }
    let last_line = editor::last_line_of(snapshot);
    let mut covered: Option<(usize, usize)> = None;
    for range in ranges {
        if range.start >= range.end {
            continue;
        }
        let start = editor::clamp_offset(snapshot, range.start.min(len));
        let end = editor::clamp_offset(snapshot, (range.end - 1).min(len - 1));
        let first = editor::cursor_line(snapshot, start).min(last_line);
        let last = editor::cursor_line(snapshot, end).min(last_line);
        covered = Some(match covered {
            Some((f, l)) => (f.min(first), l.max(last)),
            None => (first, last),
        });
    }
    covered
}

fn apply_char_case(
    state: &mut EditorState,
    snapshot: &DocumentSnapshot,
    operator: VimOperator,
    ranges: &[Range<usize>],
    _fallback_cursor: usize,
    window: usize,
) -> BufferKey {
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return BufferKey::Consumed;
    }
    let ranges: Vec<Range<usize>> = ranges
        .iter()
        .filter(|range| range.start < range.end)
        .cloned()
        .collect();
    if ranges.is_empty() {
        return BufferKey::Consumed;
    }
    let first = ranges[0].start;
    let mut edits: Vec<TextEdit> = Vec::new();
    for range in &ranges {
        let Ok(original) = snapshot.read_bytes(range.start, range.end) else {
            continue;
        };
        let transformed = transform_case(operator, &original);
        if transformed != original {
            edits.push(TextEdit::new(range.clone(), transformed));
        }
    }
    if edits.is_empty() {
        settle_cursor(state, first, None, window);
        return BufferKey::Consumed;
    }
    if let Some(edit) = build_custom_edit(snapshot, edits, first, false) {
        if super::editor::submit_edit(state, edit) {
            settle_cursor(state, first, None, window);
        }
    }
    BufferKey::Consumed
}

fn apply_line_case(
    state: &mut EditorState,
    snapshot: &DocumentSnapshot,
    operator: VimOperator,
    first: usize,
    last: usize,
    collapsed: bool,
    window: usize,
) -> BufferKey {
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return BufferKey::Consumed;
    }
    let last_line = editor::last_line_of(snapshot);
    let first = first.min(last_line);
    let last = last.min(last_line);
    let (first, last) = if first <= last {
        (first, last)
    } else {
        (last, first)
    };
    let old_cursor = normal_cursor(snapshot, cursor_of(state));
    let old_line = editor::cursor_line(snapshot, old_cursor);
    let mut edits: Vec<TextEdit> = Vec::new();
    for line in first..=last {
        let Some(start) = editor::line_start(snapshot, line) else {
            continue;
        };
        let end = editor::line_content_end(snapshot, line).unwrap_or(start);
        if end <= start {
            continue;
        }
        let original = snapshot.read_bytes(start, end).unwrap_or_default();
        let transformed = transform_case(operator, &original);
        if transformed != original {
            edits.push(TextEdit::new(start..end, transformed));
        }
    }
    let mut applied = edits.is_empty();
    if !edits.is_empty() {
        if let Some(edit) = build_custom_edit(snapshot, edits, old_cursor, false) {
            if super::editor::submit_edit(state, edit) {
                applied = true;
            }
        }
    }
    if applied {
        if collapsed || old_line != first {
            settle_at_line(state, first, window);
        } else {
            settle_cursor(state, old_cursor, None, window);
        }
    }
    BufferKey::Consumed
}

fn apply_line_indent(
    state: &mut EditorState,
    first: usize,
    last: usize,
    outdent: bool,
    window: usize,
) -> BufferKey {
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return BufferKey::Consumed;
    }
    let Some(snapshot) = snapshot_of(state) else {
        return BufferKey::Consumed;
    };
    let last_line = editor::last_line_of(&snapshot);
    let first = first.min(last_line);
    let last = last.min(last_line);
    let (first, last) = if first <= last {
        (first, last)
    } else {
        (last, first)
    };
    let (unit, detected) = editor::detect_indent_unit(&snapshot);
    let mut edits: Vec<TextEdit> = Vec::new();
    let mut first_edited: Option<(usize, usize, isize)> = None;
    for line in first..=last {
        let Some(start) = editor::line_start(&snapshot, line) else {
            continue;
        };
        if start >= snapshot.len_bytes() {
            continue;
        }
        let content_end = editor::line_content_end(&snapshot, line).unwrap_or(start);
        if outdent {
            let remove = editor::outdent_bytes(&snapshot, start, content_end, unit);
            if remove > 0 {
                if first_edited.is_none() {
                    first_edited = Some((line, start, -(remove as isize)));
                }
                edits.push(TextEdit::new(start..start + remove, String::new()));
            }
        } else {
            if content_end <= start {
                continue;
            }
            let insertion = unit.insertion();
            if first_edited.is_none() {
                first_edited = Some((line, start, insertion.len() as isize));
            }
            edits.push(TextEdit::new(start..start, insertion));
        }
    }
    if edits.is_empty() {
        if !outdent {
            state.set_notice(EditorNotice::Note(format!(
                "no line to indent (indent unit: {}, {})",
                unit.describe(),
                if detected {
                    "detected from the file"
                } else {
                    "default"
                }
            )));
        }
        return BufferKey::Consumed;
    }
    let (cursor_line, first_line_start, delta) = first_edited.unwrap_or((first, 0, 0));
    let old_nb = line_first_nonblank(&snapshot, cursor_line);
    let cursor_after = if delta >= 0 {
        old_nb.saturating_add(delta as usize)
    } else {
        old_nb
            .saturating_sub((-delta) as usize)
            .max(first_line_start)
    };
    if let Some(edit) = build_custom_edit(&snapshot, edits, cursor_after, false) {
        if super::editor::submit_edit(state, edit) {
            settle_cursor(state, cursor_after, None, window);
        }
    }
    BufferKey::Consumed
}

fn line_last_nonblank(snapshot: &DocumentSnapshot, line: usize) -> usize {
    let line = line.min(editor::last_line_of(snapshot));
    let start = editor::line_start(snapshot, line).unwrap_or(0);
    let end = editor::line_content_end(snapshot, line).unwrap_or(start);
    let mut pos = end;
    while pos > start {
        let prev = editor::prev_char_boundary(snapshot, pos).max(start);
        let next = editor::next_char_boundary(snapshot, prev)
            .unwrap_or(pos)
            .min(end);
        let ch = snapshot
            .read_bytes(prev, next)
            .ok()
            .and_then(|text| text.chars().next());
        match ch {
            Some(c) if c == ' ' || c == '\t' => pos = prev,
            Some(_) => return prev,
            None => return prev,
        }
    }
    start
}

fn sentence_boundaries(snapshot: &DocumentSnapshot) -> Vec<usize> {
    let mut boundaries: Vec<usize> = Vec::new();
    let last_line = last_reachable_line(snapshot);
    let budget = editor::MAX_PARAGRAPH_SCAN_BYTES;
    let mut next_line_starts = true;
    for line in 0..=last_line {
        let Some(start) = editor::line_start(snapshot, line) else {
            break;
        };
        if start > budget {
            break;
        }
        let end = editor::line_content_end(snapshot, line).unwrap_or(start);
        let text = snapshot.read_bytes(start, end).unwrap_or_default();
        let bytes = text.as_bytes();
        let blank = bytes.iter().all(|byte| byte.is_ascii_whitespace());
        if blank {
            if boundaries.last().copied() != Some(start) {
                boundaries.push(start);
            }
            next_line_starts = true;
            continue;
        }
        let first_nb = bytes
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .unwrap_or(0);
        if next_line_starts {
            let boundary = start + first_nb;
            if boundaries.last().copied() != Some(boundary) {
                boundaries.push(boundary);
            }
        }
        let mut i = 0usize;
        let mut ends_line = false;
        while i < bytes.len() {
            let byte = bytes[i];
            if matches!(byte, b'.' | b'!' | b'?') {
                let mut j = i + 1;
                while j < bytes.len() && matches!(bytes[j], b')' | b']' | b'"' | b'\'') {
                    j += 1;
                }
                if j >= bytes.len() || bytes[j].is_ascii_whitespace() {
                    let mut k = j;
                    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if k < bytes.len() {
                        let boundary = start + k;
                        if boundaries.last().copied() != Some(boundary) {
                            boundaries.push(boundary);
                        }
                        ends_line = false;
                    } else {
                        ends_line = true;
                    }
                    i = j.max(i + 1);
                    continue;
                }
                i = j.max(i + 1);
                continue;
            }
            i += 1;
        }
        next_line_starts = ends_line;
    }
    boundaries
}

fn doc_last_offset(snapshot: &DocumentSnapshot) -> usize {
    let line = last_reachable_line(snapshot);
    let start = editor::line_start(snapshot, line).unwrap_or(0);
    let end = editor::line_content_end(snapshot, line).unwrap_or(start);
    if end > start {
        editor::prev_char_boundary(snapshot, end)
    } else {
        start
    }
}

pub(super) fn increment_number_at_cursor(
    state: &mut EditorState,
    delta: i64,
    count: usize,
    window: usize,
) -> bool {
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return false;
    }
    let Some(snapshot) = snapshot_of(state) else {
        return false;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let line = editor::cursor_line(&snapshot, cursor);
    let start = editor::line_start(&snapshot, line).unwrap_or(0);
    let end = editor::line_content_end(&snapshot, line).unwrap_or(start);
    let text = snapshot.read_bytes(start, end).unwrap_or_default();
    let bytes = text.as_bytes();
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        let signed_hex = byte == b'-'
            && i + 3 < bytes.len()
            && bytes[i + 1] == b'0'
            && matches!(bytes[i + 2], b'x' | b'X')
            && bytes[i + 3].is_ascii_hexdigit();
        let starts_number = if byte == b'-' {
            (i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()) || signed_hex
        } else if byte == b'0'
            && i + 2 < bytes.len()
            && matches!(bytes[i + 1], b'x' | b'X')
            && bytes[i + 2].is_ascii_hexdigit()
        {
            true
        } else {
            byte.is_ascii_digit()
        };
        if !starts_number {
            i += 1;
            continue;
        }
        let token_start = i;
        if byte == b'-' {
            i += 1;
        }
        if i + 2 < bytes.len()
            && bytes[i] == b'0'
            && matches!(bytes[i + 1], b'x' | b'X')
            && bytes[i + 2].is_ascii_hexdigit()
        {
            i += 2;
            while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
        } else if i < bytes.len() && bytes[i].is_ascii_digit() {
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        } else {
            i = token_start + 1;
            continue;
        }
        tokens.push((token_start, i));
        i += 1;
    }
    if tokens.is_empty() {
        return false;
    }
    let cursor_local = cursor.saturating_sub(start);
    let chosen = tokens
        .iter()
        .copied()
        .find(|(token_start, token_end)| {
            cursor_local >= *token_start && cursor_local < *token_end
        })
        .or_else(|| {
            tokens
                .iter()
                .copied()
                .find(|(token_start, _)| *token_start >= cursor_local)
        })
        .unwrap_or(tokens[0]);
    let (token_start, token_end) = chosen;
    let raw = &text[token_start..token_end];
    let negative = raw.starts_with('-');
    let body = if negative { &raw[1..] } else { raw };
    // Vim preserves the digit width of hex and octal tokens (0x10 -> 0x0f,
    // 010 -> 011) while decimal output is unpadded (009 -> 10).
    let (prefix, magnitude, radix, width) = if body.len() >= 3
        && (body.starts_with("0x") || body.starts_with("0X"))
        && body[2..].chars().all(|ch| ch.is_ascii_hexdigit())
    {
        let prefix = &body[..2];
        let parsed = i128::from_str_radix(&body[2..], 16).unwrap_or(0);
        (prefix.to_string(), parsed, 16u32, body.len() - 2)
    } else if body.len() > 1
        && body.starts_with('0')
        && body.bytes().all(|byte| (b'0'..=b'7').contains(&byte))
    {
        let parsed = i128::from_str_radix(body, 8).unwrap_or(0);
        (String::new(), parsed, 8u32, body.len())
    } else {
        (String::new(), body.parse::<i128>().unwrap_or(0), 10u32, 0)
    };
    let value = if negative { -magnitude } else { magnitude };
    let step = (delta as i128).saturating_mul(count.max(1) as i128);
    let next = value.saturating_add(step);
    let replacement = match radix {
        16 => {
            let digits = next.unsigned_abs();
            let body = format!("{digits:0width$x}", width = width);
            if next < 0 {
                format!("-{prefix}{body}")
            } else {
                format!("{prefix}{body}")
            }
        }
        8 => {
            let digits = next.unsigned_abs();
            let body = format!("{digits:0width$o}", width = width);
            if next < 0 {
                format!("-{body}")
            } else {
                body
            }
        }
        _ => next.to_string(),
    };
    if replacement == raw {
        return false;
    }
    let edit_start = start + token_start;
    let edit_end = start + token_end;
    let last_len = replacement
        .chars()
        .last()
        .map(char::len_utf8)
        .unwrap_or(1);
    let cursor_after = edit_start + replacement.len().saturating_sub(last_len);
    let Some(edit) = build_custom_edit(
        &snapshot,
        vec![TextEdit::new(edit_start..edit_end, replacement)],
        cursor_after,
        false,
    ) else {
        return false;
    };
    if super::editor::submit_edit(state, edit) {
        settle_cursor(state, cursor_after, None, window);
        true
    } else {
        false
    }
}

fn apply_char_operator(
    state: &mut EditorState,
    operator: VimOperator,
    ranges: Vec<Range<usize>>,
    fallback_cursor: usize,
    block: bool,
    register: Option<RegisterName>,
    window: usize,
    move_cursor_on_yank: bool,
) -> BufferKey {
    let Some(snapshot) = snapshot_of(state) else {
        return BufferKey::Consumed;
    };
    match operator {
        VimOperator::Indent | VimOperator::Outdent => {
            let outdent = operator == VimOperator::Outdent;
            return match ranges_covered_lines(&snapshot, &ranges) {
                Some((first, last)) => apply_line_indent(state, first, last, outdent, window),
                None => {
                    let cursor = normal_cursor(&snapshot, fallback_cursor);
                    let line = editor::cursor_line(&snapshot, cursor);
                    apply_line_indent(state, line, line, outdent, window)
                }
            };
        }
        VimOperator::CaseFlip | VimOperator::CaseLower | VimOperator::CaseUpper => {
            return apply_char_case(
                state,
                &snapshot,
                operator,
                &ranges,
                fallback_cursor,
                window,
            );
        }
        _ => {}
    }
    let target_register = register.unwrap_or(RegisterName::Unnamed);
    let text = if block {
        block_yank_text(&snapshot, &ranges)
    } else {
        super::editor::read_range_text(&snapshot, &ranges)
    };
    if !text.is_empty() && register_refused(state, target_register) {
        return BufferKey::Consumed;
    }
    match operator {
        VimOperator::Yank => {
            if let Some(note) = write_register_text(state, target_register, &text) {
                state.set_notice(EditorNotice::Note(note));
            }
            if move_cursor_on_yank {
                let target = ranges
                    .iter()
                    .map(|range| range.start)
                    .min()
                    .unwrap_or(fallback_cursor);
                settle_cursor(state, target, None, window);
            }
            BufferKey::Consumed
        }
        VimOperator::Delete => {
            let ranges: Vec<Range<usize>> = ranges
                .into_iter()
                .filter(|range| range.start < range.end)
                .collect();
            if ranges.is_empty() {
                return BufferKey::Consumed;
            }
            let first = ranges[0].start;
            let edit = match editor::delete_ranges(&snapshot, ranges) {
                editor::RangeSetEdit::Edit(mut edit, _) => {
                    edit.stay_insert = false;
                    edit
                }
                editor::RangeSetEdit::Empty => return BufferKey::Consumed,
                editor::RangeSetEdit::TooMany(count) => {
                    state.set_notice(EditorNotice::Rejected(format!(
                        "too many ranges to delete at once: {count} (limit {})",
                        codegg_protocol::document::MAX_DOCUMENT_EDITS
                    )));
                    return BufferKey::Consumed;
                }
            };
            if super::editor::submit_edit(state, edit) {
                if let Some(note) = write_register_text(state, target_register, &text) {
                    state.set_notice(EditorNotice::Note(note));
                }
                settle_cursor(state, first, None, window);
            }
            BufferKey::Consumed
        }
        VimOperator::Change => {
            if !super::editor::editable(state) {
                not_editable_notice(state);
                return BufferKey::Consumed;
            }
            let non_empty: Vec<Range<usize>> = ranges
                .iter()
                .filter(|range| range.start < range.end)
                .cloned()
                .collect();
            if non_empty.is_empty() {
                let pos = ranges
                    .first()
                    .map(|range| range.start)
                    .unwrap_or(fallback_cursor);
                start_insert_at(state, pos, window);
                return BufferKey::EnterInsert;
            }
            let first = non_empty[0].start;
            let mut edit = match editor::delete_ranges(&snapshot, non_empty) {
                editor::RangeSetEdit::Edit(edit, _) => edit,
                editor::RangeSetEdit::Empty => {
                    start_insert_at(state, first, window);
                    return BufferKey::EnterInsert;
                }
                editor::RangeSetEdit::TooMany(count) => {
                    state.set_notice(EditorNotice::Rejected(format!(
                        "too many ranges to change at once: {count} (limit {})",
                        codegg_protocol::document::MAX_DOCUMENT_EDITS
                    )));
                    return BufferKey::Consumed;
                }
            };
            edit.stay_insert = true;
            edit.cursor_after = first;
            if super::editor::submit_edit(state, edit) {
                if let Some(note) = write_register_text(state, target_register, &text) {
                    state.set_notice(EditorNotice::Note(note));
                }
                start_insert_at(state, first, window);
                BufferKey::EnterInsert
            } else {
                BufferKey::Consumed
            }
        }
        VimOperator::Indent
        | VimOperator::Outdent
        | VimOperator::CaseFlip
        | VimOperator::CaseLower
        | VimOperator::CaseUpper => BufferKey::Consumed,
    }
}

fn linewise_text(snapshot: &DocumentSnapshot, first: usize, last: usize) -> String {
    let last_line = editor::last_line_of(snapshot);
    let first = first.min(last_line);
    let last = last.min(last_line);
    let start = editor::line_start(snapshot, first).unwrap_or(0);
    let end = if last < last_line {
        editor::line_start(snapshot, last + 1).unwrap_or_else(|| snapshot.len_bytes())
    } else {
        editor::line_content_end(snapshot, last).unwrap_or_else(|| snapshot.len_bytes())
    };
    let mut text = snapshot.read_bytes(start, end).unwrap_or_default();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn apply_line_operator(
    state: &mut EditorState,
    operator: VimOperator,
    first: usize,
    last: usize,
    register: Option<RegisterName>,
    window: usize,
    move_cursor_on_yank: bool,
) -> BufferKey {
    let Some(snapshot) = snapshot_of(state) else {
        return BufferKey::Consumed;
    };
    let last_line = editor::last_line_of(&snapshot);
    let first = first.min(last_line);
    let last = last.min(last_line);
    let (first, last) = if first <= last {
        (first, last)
    } else {
        (last, first)
    };
    match operator {
        VimOperator::Indent => {
            return apply_line_indent(state, first, last, false, window);
        }
        VimOperator::Outdent => {
            return apply_line_indent(state, first, last, true, window);
        }
        VimOperator::CaseFlip | VimOperator::CaseLower | VimOperator::CaseUpper => {
            return apply_line_case(state, &snapshot, operator, first, last, false, window);
        }
        _ => {}
    }
    let target_register = register.unwrap_or(RegisterName::Unnamed);
    let text = linewise_text(&snapshot, first, last);
    if register_refused(state, target_register) {
        return BufferKey::Consumed;
    }
    match operator {
        VimOperator::Yank => {
            if let Some(note) = write_register_text(state, target_register, &text) {
                state.set_notice(EditorNotice::Note(note));
            }
            if move_cursor_on_yank {
                settle_at_line(state, first, window);
            }
            BufferKey::Consumed
        }
        VimOperator::Delete => {
            let len = snapshot.len_bytes();
            let range = if last < last_line {
                let start = editor::line_start(&snapshot, first).unwrap_or(0);
                let end = editor::line_start(&snapshot, last + 1).unwrap_or(len);
                Some(start..end)
            } else if first > 0 {
                let start = editor::line_content_end(&snapshot, first - 1).unwrap_or(0);
                Some(start..len)
            } else {
                Some(0..len)
            };
            let mut changed = false;
            if let Some(range) = range {
                if range.start < range.end {
                    if let Some(mut edit) = editor::delete_range(&snapshot, range) {
                        edit.stay_insert = false;
                        if super::editor::submit_edit(state, edit) {
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                if let Some(note) = write_register_text(state, target_register, &text) {
                    state.set_notice(EditorNotice::Note(note));
                }
                settle_at_line(state, first, window);
            } else if range_is_empty_after_edit(&snapshot, first) {
                if let Some(note) = write_register_text(state, target_register, &text) {
                    state.set_notice(EditorNotice::Note(note));
                }
            }
            BufferKey::Consumed
        }
        VimOperator::Change => {
            if !super::editor::editable(state) {
                not_editable_notice(state);
                return BufferKey::Consumed;
            }
            let len = snapshot.len_bytes();
            let (range, replacement, cursor_after) = if first == 0 && last >= last_line {
                (0..len, String::new(), 0usize)
            } else if last < last_line {
                let start = editor::line_start(&snapshot, first).unwrap_or(0);
                let end = editor::line_start(&snapshot, last + 1).unwrap_or(len);
                (start..end, "\n".to_string(), start)
            } else {
                let start = editor::line_start(&snapshot, first).unwrap_or(0);
                (start..len, String::new(), start)
            };
            let edit = if range.start < range.end || !replacement.is_empty() {
                build_custom_edit(
                    &snapshot,
                    vec![TextEdit::new(range.clone(), replacement)],
                    cursor_after,
                    true,
                )
            } else {
                None
            };
            let Some(edit) = edit else {
                start_insert_at(state, cursor_after, window);
                return BufferKey::EnterInsert;
            };
            if super::editor::submit_edit(state, edit) {
                if let Some(note) = write_register_text(state, target_register, &text) {
                    state.set_notice(EditorNotice::Note(note));
                }
                start_insert_at(state, cursor_after, window);
                BufferKey::EnterInsert
            } else {
                BufferKey::Consumed
            }
        }
        VimOperator::Indent
        | VimOperator::Outdent
        | VimOperator::CaseFlip
        | VimOperator::CaseLower
        | VimOperator::CaseUpper => BufferKey::Consumed,
    }
}

fn range_is_empty_after_edit(snapshot: &DocumentSnapshot, first: usize) -> bool {
    snapshot.len_bytes() == 0 || first > editor::last_line_of(snapshot)
}

fn motion_result(
    ctx: &MotionCtx<'_>,
    motion: VimMotion,
    count: usize,
    line_count: Option<usize>,
    operator: Option<VimOperator>,
) -> Option<MotionOutcome> {
    let snapshot = ctx.snapshot;
    let cursor = normal_cursor(snapshot, ctx.cursor);
    let current_line = editor::cursor_line(snapshot, cursor);
    let last_line = last_reachable_line(snapshot);
    let count = count.max(1);
    match motion {
        VimMotion::Left => {
            let target = line_back_chars(snapshot, cursor, count);
            let range = if target < cursor {
                target..cursor
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::Right => {
            let content_end = editor::line_content_end(snapshot, current_line).unwrap_or(cursor);
            let after = line_count_chars(snapshot, cursor, count);
            let landing = if after >= content_end && content_end > cursor {
                editor::prev_char_boundary(snapshot, content_end)
            } else {
                after
            };
            let range = if after > cursor {
                cursor..after
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(landing),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::Up | VimMotion::Down => {
            let down = matches!(motion, VimMotion::Down);
            let target_line = if down {
                current_line.saturating_add(count).min(last_line)
            } else {
                current_line.saturating_sub(count)
            };
            let column = ctx
                .desired_column
                .unwrap_or_else(|| text_geometry::display_column_at(snapshot, cursor));
            let delta = target_line as isize - current_line as isize;
            let target = editor::move_vertical(snapshot, cursor, delta, Some(column));
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: Some(column),
                charwise: None,
                linewise: Some((current_line.min(target_line), current_line.max(target_line))),
            })
        }
        VimMotion::LineStart => {
            let target = editor::line_start(snapshot, current_line).unwrap_or(0);
            let range = if target < cursor {
                target..cursor
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::FirstNonBlank => {
            let target = line_first_nonblank(snapshot, current_line);
            let range = if target < cursor {
                target..cursor
            } else if target > cursor {
                cursor..target
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::LineEnd => {
            let target_line = current_line.saturating_add(count - 1).min(last_line);
            let end = editor::line_content_end(snapshot, target_line).unwrap_or(cursor);
            let range = if target_line == current_line {
                if end > cursor {
                    cursor..end
                } else {
                    cursor..cursor
                }
            } else if end > cursor {
                cursor..end
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(end),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::WordForward { big } => {
            if operator == Some(VimOperator::Change) && is_wn_char(snapshot, cursor) {
                let end = repeat_word_step(snapshot, cursor, count, |snap, pos| {
                    word_end_one(snap, pos, big)
                })
                .unwrap_or(cursor);
                let range = cursor..char_after(snapshot, end);
                return Some(MotionOutcome {
                    landing: MotionLanding::Offset(end),
                    desired: None,
                    charwise: Some(range),
                    linewise: None,
                });
            }
            let Some(target) = repeat_word_step(snapshot, cursor, count, |snap, pos| {
                word_forward_one(snap, pos, big)
            }) else {
                return Some(MotionOutcome {
                    landing: MotionLanding::Offset(cursor),
                    desired: None,
                    charwise: Some(cursor..cursor),
                    linewise: None,
                });
            };
            let content_end = editor::line_content_end(snapshot, current_line).unwrap_or(cursor);
            let end = if target > content_end {
                content_end
            } else {
                target
            };
            let range = if end > cursor {
                cursor..end
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::WordBackward { big } => {
            let target = repeat_word_step(snapshot, cursor, count, |snap, pos| {
                word_backward_one(snap, pos, big)
            })
            .unwrap_or(cursor);
            let range = if target < cursor {
                target..cursor
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::WordEnd { big } => {
            let target = repeat_word_step(snapshot, cursor, count, |snap, pos| {
                word_end_one(snap, pos, big)
            })
            .unwrap_or(cursor);
            let range = cursor..char_after(snapshot, target);
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::Underline => {
            let target_line = current_line
                .saturating_add(line_count.unwrap_or(1).max(1) - 1)
                .min(last_line);
            Some(MotionOutcome {
                landing: MotionLanding::Line(target_line),
                desired: None,
                charwise: None,
                linewise: Some((current_line.min(target_line), current_line.max(target_line))),
            })
        }
        VimMotion::LastNonBlank => {
            let target_line = current_line
                .saturating_add(line_count.unwrap_or(1).max(1) - 1)
                .min(last_line);
            let target = line_last_nonblank(snapshot, target_line);
            let range = if target > cursor {
                cursor..char_after(snapshot, target)
            } else if target < cursor {
                target..char_after(snapshot, cursor)
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::PreviousWordEnd { big } => {
            let target = repeat_word_step(snapshot, cursor, count, |snap, pos| {
                Some(previous_word_end(snap, pos, big))
            })
            .unwrap_or(cursor);
            let range = if target > cursor {
                cursor..char_after(snapshot, target)
            } else if target < cursor {
                target..char_after(snapshot, cursor)
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::NextSentence | VimMotion::PrevSentence => {
            let forward = matches!(motion, VimMotion::NextSentence);
            let boundaries = sentence_boundaries(snapshot);
            let mut pos = cursor;
            for _ in 0..count {
                if forward {
                    match boundaries
                        .iter()
                        .copied()
                        .filter(|boundary| *boundary > pos)
                        .min()
                    {
                        Some(next) => pos = next,
                        None => {
                            pos = doc_last_offset(snapshot);
                            break;
                        }
                    }
                } else {
                    match boundaries
                        .iter()
                        .copied()
                        .filter(|boundary| *boundary < pos)
                        .max()
                    {
                        Some(prev) => pos = prev,
                        None => {
                            pos = 0;
                            break;
                        }
                    }
                }
            }
            let target = normal_cursor(snapshot, pos);
            let range = if forward && target > cursor {
                cursor..target
            } else if !forward && target < cursor {
                target..cursor
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::GotoFirst => {
            let target = line_count
                .map(|line| line.saturating_sub(1))
                .unwrap_or(0)
                .min(last_line);
            Some(MotionOutcome {
                landing: MotionLanding::Line(target),
                desired: None,
                charwise: None,
                linewise: Some((current_line.min(target), current_line.max(target))),
            })
        }
        VimMotion::GotoLast => {
            let target = line_count
                .map(|line| line.saturating_sub(1))
                .unwrap_or(last_line)
                .min(last_line);
            Some(MotionOutcome {
                landing: MotionLanding::Line(target),
                desired: None,
                charwise: None,
                linewise: Some((current_line.min(target), current_line.max(target))),
            })
        }
        VimMotion::GotoPercent => {
            let total = last_line + 1;
            let percent = line_count.unwrap_or(100);
            let target = ((percent * total + 99) / 100)
                .saturating_sub(1)
                .min(last_line);
            Some(MotionOutcome {
                landing: MotionLanding::Line(target),
                desired: None,
                charwise: None,
                linewise: Some((current_line.min(target), current_line.max(target))),
            })
        }
        VimMotion::ScreenHigh | VimMotion::ScreenMiddle | VimMotion::ScreenLow => {
            let top = ctx.viewport_line.min(last_line);
            let target = match motion {
                VimMotion::ScreenHigh => top.saturating_add(count - 1),
                VimMotion::ScreenMiddle => top.saturating_add(ctx.window / 2),
                _ => top
                    .saturating_add(ctx.window.saturating_sub(1))
                    .saturating_sub(count - 1),
            }
            .min(last_line);
            Some(MotionOutcome {
                landing: MotionLanding::Line(target),
                desired: None,
                charwise: None,
                linewise: Some((current_line.min(target), current_line.max(target))),
            })
        }
        VimMotion::NextParagraph | VimMotion::PrevParagraph => {
            let forward = matches!(motion, VimMotion::NextParagraph);
            let outcome = if forward {
                editor::next_paragraph_start(snapshot, cursor)
            } else {
                editor::prev_paragraph_start(snapshot, cursor)
            };
            let target = match outcome {
                editor::ParagraphOutcome::Landed(offset) => offset,
                _ => return None,
            };
            let range = if forward && target > cursor {
                cursor..target
            } else if !forward && target < cursor {
                target..cursor
            } else {
                cursor..cursor
            };
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: None,
                charwise: Some(range),
                linewise: None,
            })
        }
        VimMotion::HalfPageDown | VimMotion::HalfPageUp => {
            let down = matches!(motion, VimMotion::HalfPageDown);
            let target_line =
                editor::half_page_target(current_line, ctx.window, down).min(last_line);
            let column = ctx
                .desired_column
                .unwrap_or_else(|| text_geometry::display_column_at(snapshot, cursor));
            let delta = target_line as isize - current_line as isize;
            let target = editor::move_vertical(snapshot, cursor, delta, Some(column));
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: Some(column),
                charwise: None,
                linewise: Some((current_line.min(target_line), current_line.max(target_line))),
            })
        }
        VimMotion::PageDown | VimMotion::PageUp => {
            let down = matches!(motion, VimMotion::PageDown);
            let target_line = editor::page_target(current_line, ctx.window, down).min(last_line);
            let column = ctx
                .desired_column
                .unwrap_or_else(|| text_geometry::display_column_at(snapshot, cursor));
            let delta = target_line as isize - current_line as isize;
            let target = editor::move_vertical(snapshot, cursor, delta, Some(column));
            Some(MotionOutcome {
                landing: MotionLanding::Offset(target),
                desired: Some(column),
                charwise: None,
                linewise: Some((current_line.min(target_line), current_line.max(target_line))),
            })
        }
        VimMotion::LineDown | VimMotion::LineUp => {
            let down = matches!(motion, VimMotion::LineDown);
            let target_line = if down {
                current_line.saturating_add(count).min(last_line)
            } else {
                current_line.saturating_sub(count)
            };
            Some(MotionOutcome {
                landing: MotionLanding::Line(target_line),
                desired: None,
                charwise: None,
                linewise: Some((current_line.min(target_line), current_line.max(target_line))),
            })
        }
    }
}

fn apply_motion_outcome(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    outcome: Option<MotionOutcome>,
    window: usize,
) -> BufferKey {
    let Some(outcome) = outcome else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    if let Some(operator) = vim.operator.take() {
        let register = vim.register.take();
        vim.operator_count = None;
        vim.count = None;
        vim.pending = VimPending::None;
        if let Some((first, last)) = outcome.linewise {
            return apply_line_operator(state, operator, first, last, register, window, false);
        }
        if let Some(range) = outcome.charwise {
            let cursor = cursor_of(state);
            return apply_char_operator(
                state,
                operator,
                vec![range],
                cursor,
                false,
                register,
                window,
                false,
            );
        }
        return BufferKey::Consumed;
    }
    let cursor_before = cursor_of(state);
    let raw = match outcome.landing {
        MotionLanding::Line(line) => line_first_nonblank(snapshot, line),
        MotionLanding::Offset(offset) => offset,
    };
    let cursor = match outcome.landing {
        MotionLanding::Line(_) => raw,
        MotionLanding::Offset(_) => normal_cursor(snapshot, raw),
    };
    let line = editor::cursor_line(snapshot, cursor);
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.cursor_byte = cursor;
        presentation.desired_column = outcome.desired;
        presentation.view_scroll = None;
        presentation.viewport_line = editor::reveal_cursor(
            presentation.viewport_line,
            line,
            window.max(1),
            editor::last_line_of(snapshot),
        );
    }
    let _ = cursor_before;
    vim.pending = VimPending::None;
    vim.count = None;
    vim.operator = None;
    vim.operator_count = None;
    vim.register = None;
    BufferKey::Consumed
}

fn count_mode_for(motion: VimMotion) -> u8 {
    match motion {
        VimMotion::GotoFirst | VimMotion::GotoLast => 1,
        VimMotion::Underline | VimMotion::LastNonBlank => 1,
        VimMotion::GotoPercent => 2,
        VimMotion::ScreenHigh | VimMotion::ScreenMiddle | VimMotion::ScreenLow => 0,
        VimMotion::HalfPageDown
        | VimMotion::HalfPageUp
        | VimMotion::PageDown
        | VimMotion::PageUp
        | VimMotion::NextParagraph
        | VimMotion::PrevParagraph => 0,
        _ => 0,
    }
}

fn motion_for_key(key: VimKey) -> Option<VimMotion> {
    Some(match key {
        VimKey::Left => VimMotion::Left,
        VimKey::Right => VimMotion::Right,
        VimKey::Up => VimMotion::Up,
        VimKey::Down => VimMotion::Down,
        VimKey::Home => VimMotion::LineStart,
        VimKey::End => VimMotion::LineEnd,
        VimKey::Backspace => VimMotion::Left,
        VimKey::Enter => VimMotion::LineDown,
        VimKey::PageDown => VimMotion::PageDown,
        VimKey::PageUp => VimMotion::PageUp,
        VimKey::Char('h') => VimMotion::Left,
        VimKey::Char('j') => VimMotion::Down,
        VimKey::Char('k') => VimMotion::Up,
        VimKey::Char('l') | VimKey::Char(' ') => VimMotion::Right,
        VimKey::Char('0') => VimMotion::LineStart,
        VimKey::Char('^') => VimMotion::FirstNonBlank,
        VimKey::Char('$') => VimMotion::LineEnd,
        VimKey::Char('w') => VimMotion::WordForward { big: false },
        VimKey::Char('W') => VimMotion::WordForward { big: true },
        VimKey::Char('b') => VimMotion::WordBackward { big: false },
        VimKey::Char('B') => VimMotion::WordBackward { big: true },
        VimKey::Char('e') => VimMotion::WordEnd { big: false },
        VimKey::Char('E') => VimMotion::WordEnd { big: true },
        VimKey::Char('G') => VimMotion::GotoLast,
        VimKey::Char('%') => VimMotion::GotoPercent,
        VimKey::Char('H') => VimMotion::ScreenHigh,
        VimKey::Char('M') => VimMotion::ScreenMiddle,
        VimKey::Char('L') => VimMotion::ScreenLow,
        VimKey::Char('{') => VimMotion::PrevParagraph,
        VimKey::Char('}') => VimMotion::NextParagraph,
        VimKey::Char('_') => VimMotion::Underline,
        VimKey::Char('(') => VimMotion::PrevSentence,
        VimKey::Char(')') => VimMotion::NextSentence,
        VimKey::Char('+') => VimMotion::LineDown,
        VimKey::Char('-') => VimMotion::LineUp,
        _ => return None,
    })
}

fn run_motion(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    motion: VimMotion,
    window: usize,
) -> BufferKey {
    let mode = count_mode_for(motion);
    let after = vim.count.unwrap_or(1);
    let op_count = vim.operator_count.unwrap_or(1);
    let (count, line_count) = match mode {
        1 => (1, vim.count.or(vim.operator_count)),
        2 => (1, vim.count.or(vim.operator_count)),
        _ => (
            (op_count.saturating_mul(after)).min(editor::MAX_COUNT),
            None,
        ),
    };
    let (viewport_line, desired_column) = state
        .session
        .as_ref()
        .map(|session| {
            let presentation = session.presentation();
            (presentation.viewport_line, presentation.desired_column)
        })
        .unwrap_or((0, None));
    let ctx = MotionCtx {
        snapshot,
        cursor: cursor_of(state),
        viewport_line,
        window,
        desired_column,
    };
    let outcome = motion_result(&ctx, motion, count, line_count, vim.operator);
    apply_motion_outcome(state, vim, snapshot, outcome, window)
}

fn run_motion_key(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    key: VimKey,
    window: usize,
) -> Option<BufferKey> {
    let motion = motion_for_key(key)?;
    Some(run_motion(state, vim, snapshot, motion, window))
}

fn find_char_in_line(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    target: char,
    forward: bool,
    count: usize,
) -> Option<usize> {
    let start = editor::line_start(snapshot, editor::cursor_line(snapshot, cursor))?;
    let end = editor::line_content_end(snapshot, editor::cursor_line(snapshot, cursor))?;
    let mut remaining = count.max(1);
    if forward {
        let mut pos = editor::next_char_boundary(snapshot, cursor).unwrap_or(cursor);
        while pos < end {
            let next = editor::next_char_boundary(snapshot, pos)
                .unwrap_or(end)
                .min(end);
            let ch = snapshot
                .read_bytes(pos, next)
                .ok()
                .and_then(|text| text.chars().next());
            if ch == Some(target) {
                remaining -= 1;
                if remaining == 0 {
                    return Some(pos);
                }
            }
            pos = next;
        }
        None
    } else {
        if cursor <= start {
            return None;
        }
        let mut pos = editor::prev_char_boundary(snapshot, cursor);
        loop {
            let next = editor::next_char_boundary(snapshot, pos).unwrap_or(cursor);
            let ch = snapshot
                .read_bytes(pos, next.min(cursor))
                .ok()
                .and_then(|text| text.chars().next());
            if ch == Some(target) {
                remaining -= 1;
                if remaining == 0 {
                    return Some(pos);
                }
            }
            if pos <= start {
                break;
            }
            let previous = editor::prev_char_boundary(snapshot, pos);
            if previous == pos {
                break;
            }
            pos = previous;
        }
        None
    }
}

fn run_find(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    find: VimFind,
    count: usize,
    record: bool,
    window: usize,
) -> BufferKey {
    let cursor = normal_cursor(snapshot, cursor_of(state));
    // `t`/`T` stopping on the character before an adjacent target would leave
    // `;` stalled at the same spot; step past that match so a repeat advances.
    let mut search_from = cursor;
    let (found, landing) = loop {
        let Some(found) = find_char_in_line(snapshot, search_from, find.ch, find.forward, count)
        else {
            vim.clear_pending_only();
            return BufferKey::Consumed;
        };
        let landing = match (find.forward, find.till) {
            (true, false) => found,
            (true, true) => editor::prev_char_boundary(snapshot, found).max(cursor),
            (false, false) => found,
            (false, true) => char_after(snapshot, found),
        };
        if find.till && landing == cursor && found != search_from {
            search_from = found;
            continue;
        }
        break (found, landing);
    };
    if record {
        vim.last_find = Some(find);
    }
    let range = match (find.forward, find.till) {
        (true, false) => cursor..char_after(snapshot, found),
        (true, true) => cursor..found,
        (false, false) => found..cursor,
        (false, true) => landing..cursor,
    };
    let range = if range.start <= range.end {
        range
    } else {
        range.end..range.start
    };
    if let Some(operator) = vim.operator.take() {
        let register = vim.register.take();
        vim.pending = VimPending::None;
        vim.operator_count = None;
        vim.count = None;
        if range.start >= range.end {
            return BufferKey::Consumed;
        }
        return apply_char_operator(
            state,
            operator,
            vec![range],
            landing,
            false,
            register,
            window,
            false,
        );
    }
    vim.pending = VimPending::None;
    vim.operator_count = None;
    vim.count = None;
    settle_cursor(state, landing, None, window);
    BufferKey::Consumed
}

fn run_repeat_find(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    reverse: bool,
    window: usize,
) -> BufferKey {
    let Some(mut find) = vim.last_find else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    if reverse {
        find.forward = !find.forward;
    }
    let after = vim.count.unwrap_or(1);
    let op_count = vim.operator_count.unwrap_or(1);
    let count = (op_count.saturating_mul(after)).min(editor::MAX_COUNT);
    run_find(state, vim, snapshot, find, count, false, window)
}

fn replace_char_at_cursor(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    ch: char,
    window: usize,
) {
    let count = vim.count.take().unwrap_or(1);
    vim.clear_pending_only();
    let cursor = normal_cursor(snapshot, cursor_of(state));
    if line_chars_available(snapshot, cursor) < count {
        return;
    }
    let end = line_count_chars(snapshot, cursor, count);
    let replacement = ch.to_string().repeat(count);
    let cursor_after = cursor + (count.saturating_sub(1)).saturating_mul(ch.len_utf8());
    let Some(edit) = build_custom_edit(
        snapshot,
        vec![TextEdit::new(cursor..end, replacement)],
        cursor_after,
        false,
    ) else {
        return;
    };
    if super::editor::submit_edit(state, edit) {
        settle_cursor(state, cursor_after, None, window);
    }
}

fn join_lines(
    state: &mut EditorState,
    vim: &mut VimState,
    count: usize,
    no_space: bool,
    window: usize,
) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let start_line = editor::cursor_line(&snapshot, cursor);
    let last_line = editor::last_line_of(&snapshot);
    let end_line = start_line.saturating_add(count.max(2) - 1).min(last_line);
    vim.clear_pending_only();
    if end_line <= start_line {
        return;
    }
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return;
    }
    let line_content = |line: usize| -> String {
        let start = editor::line_start(&snapshot, line).unwrap_or(0);
        let end = editor::line_content_end(&snapshot, line).unwrap_or(start);
        snapshot.read_bytes(start, end).unwrap_or_default()
    };
    let first_content = line_content(start_line);
    let first_len = first_content.len();
    let mut joined = first_content;
    if no_space {
        for line in (start_line + 1)..=end_line {
            joined.push_str(&line_content(line));
        }
    } else {
        for line in (start_line + 1)..=end_line {
            let next = line_content(line);
            let trimmed = next.trim_start_matches([' ', '\t']);
            if trimmed.is_empty() {
                continue;
            }
            let needs_space = !joined.is_empty()
                && !joined.ends_with([' ', '\t'])
                && !trimmed.starts_with([')', ']', '}', ',', '.', ';', ':']);
            if needs_space {
                joined.push(' ');
            }
            joined.push_str(trimmed);
        }
    }
    let start = editor::line_start(&snapshot, start_line).unwrap_or(0);
    let end = editor::line_content_end(&snapshot, end_line).unwrap_or(start);
    let cursor_after = start + first_len;
    let Some(edit) = build_custom_edit(
        &snapshot,
        vec![TextEdit::new(start..end, joined)],
        cursor_after,
        false,
    ) else {
        return;
    };
    if super::editor::submit_edit(state, edit) {
        settle_cursor(state, cursor_after, None, window);
    }
}

fn tilde_case(state: &mut EditorState, vim: &mut VimState, count: usize, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    vim.clear_pending_only();
    let end = line_count_chars(&snapshot, cursor, count);
    if end <= cursor {
        return;
    }
    let original = snapshot.read_bytes(cursor, end).unwrap_or_default();
    let mut flipped = String::new();
    for ch in original.chars() {
        if ch.is_lowercase() {
            flipped.extend(ch.to_uppercase());
        } else if ch.is_uppercase() {
            flipped.extend(ch.to_lowercase());
        } else {
            flipped.push(ch);
        }
    }
    if flipped == original {
        return;
    }
    let cursor_after = flipped
        .char_indices()
        .last()
        .map(|(index, _)| cursor + index)
        .unwrap_or(cursor);
    let Some(edit) = build_custom_edit(
        &snapshot,
        vec![TextEdit::new(cursor..end, flipped)],
        cursor_after,
        false,
    ) else {
        return;
    };
    if super::editor::submit_edit(state, edit) {
        settle_cursor(state, cursor_after, None, window);
    }
}

fn paste_register(state: &mut EditorState, vim: &mut VimState, before: bool, window: usize) {
    let target_register = vim.register.take().unwrap_or(RegisterName::Unnamed);
    let repeats = vim.count.take().unwrap_or(1).min(100);
    vim.clear_pending_only();
    let read = {
        let Some(session) = state.session.as_ref() else {
            return;
        };
        match session.presentation().read_register(target_register) {
            Ok(text) => Ok(text.to_string()),
            Err(refusal) => Err(refusal.message()),
        }
    };
    let text = match read {
        Ok(text) => text,
        Err(message) => {
            state.set_notice(EditorNotice::Note(message));
            return;
        }
    };
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    if text.ends_with('\n') {
        let payload = text.repeat(repeats);
        if snapshot.len_bytes() == 0 {
            // An empty buffer has one empty line; pasting after it must not
            // leave a blank line above the pasted text.
            let Some(edit) =
                build_custom_edit(&snapshot, vec![TextEdit::new(0..0, payload)], 0, false)
            else {
                return;
            };
            if super::editor::submit_edit(state, edit) {
                settle_at_line(state, 0, window);
            }
            return;
        }
        let current_line =
            editor::cursor_line(&snapshot, normal_cursor(&snapshot, cursor_of(state)));
        let last_line = editor::last_line_of(&snapshot);
        let (insert_at, target_line, insert_text) = if before {
            let at = editor::line_start(&snapshot, current_line).unwrap_or(0);
            (at, current_line, payload.clone())
        } else if current_line < last_line {
            let at = editor::line_start(&snapshot, current_line + 1)
                .unwrap_or_else(|| snapshot.len_bytes());
            (at, current_line + 1, payload.clone())
        } else {
            let at = editor::line_content_end(&snapshot, current_line)
                .unwrap_or_else(|| snapshot.len_bytes());
            let trimmed = payload.trim_end_matches('\n');
            (at, current_line + 1, format!("\n{trimmed}"))
        };
        let Some(edit) = build_custom_edit(
            &snapshot,
            vec![TextEdit::new(insert_at..insert_at, insert_text)],
            insert_at,
            false,
        ) else {
            return;
        };
        if super::editor::submit_edit(state, edit) {
            settle_at_line(state, target_line, window);
        }
    } else {
        let cursor = normal_cursor(&snapshot, cursor_of(state));
        let insert_at = if before {
            cursor
        } else {
            next_char_in_line(&snapshot, cursor)
        };
        let content = text.repeat(repeats);
        let last_len = content.chars().last().map(char::len_utf8).unwrap_or(1);
        let cursor_after = insert_at + content.len().saturating_sub(last_len);
        let Some(edit) = build_custom_edit(
            &snapshot,
            vec![TextEdit::new(insert_at..insert_at, content)],
            cursor_after,
            false,
        ) else {
            return;
        };
        if super::editor::submit_edit(state, edit) {
            settle_cursor(state, cursor_after, None, window);
        }
    }
}

// ── Text objects, visual mode, and the profile ───────────────────────────────

const NOMINAL_VISIBLE_LINES: usize = 20;

/// A bounded window around the cursor for pair scans.
struct PairWindow {
    chunk: String,
    base: usize,
}

impl PairWindow {
    fn around(snapshot: &DocumentSnapshot, cursor: usize, budget: usize) -> Option<Self> {
        let cursor = editor::clamp_offset(snapshot, cursor);
        let start = editor::clamp_offset(snapshot, cursor.saturating_sub(budget / 2));
        let end = editor::clamp_offset(
            snapshot,
            start.saturating_add(budget).min(snapshot.len_bytes()),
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

fn char_at(snapshot: &DocumentSnapshot, offset: usize) -> Option<char> {
    let offset = editor::clamp_offset(snapshot, offset);
    let end = char_after(snapshot, offset);
    if end <= offset {
        return None;
    }
    snapshot.read_bytes(offset, end).ok()?.chars().next()
}

fn unescaped_quote_parity(text: &str, offset: usize, quote: char) -> bool {
    let mut escaped = false;
    let mut count = 0usize;
    for (index, ch) in text.char_indices() {
        if index >= offset {
            break;
        }
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            count += 1;
        }
    }
    count % 2 == 1
}

/// (open, close, mate) for the pair under the cursor, in document offsets.
fn bracket_match(snapshot: &DocumentSnapshot, cursor: usize) -> Option<(usize, usize, usize)> {
    let cursor = normal_cursor(snapshot, cursor);
    let ch = char_at(snapshot, cursor)?;
    let pair = editor_match::pair_for(ch)?;
    let window = PairWindow::around(snapshot, cursor, editor::MAX_PARAGRAPH_SCAN_BYTES)?;
    let anchor = window.relative(cursor);
    let outcome = if pair.is_quote() || ch == pair.open {
        editor_match::pair_from_open(&window.chunk, anchor, pair, window.chunk.len())
    } else {
        editor_match::pair_from_close(&window.chunk, anchor, pair, window.chunk.len())
    };
    let (open, close) = outcome.offsets()?;
    let open = window.absolute(open);
    let close = window.absolute(close);
    let at = if ch == pair.close && !pair.is_quote() {
        open
    } else {
        close
    };
    Some((open, close, at))
}

fn run_bracket_motion(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    window: usize,
) -> BufferKey {
    let cursor = normal_cursor(snapshot, cursor_of(state));
    let Some((_open, _close, at)) = bracket_match(snapshot, cursor) else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    let at = normal_cursor(snapshot, at);
    if let Some(operator) = vim.operator.take() {
        let register = vim.register.take();
        vim.operator_count = None;
        vim.count = None;
        vim.pending = VimPending::None;
        let range = if at > cursor {
            cursor..char_after(snapshot, at)
        } else if at < cursor {
            at..char_after(snapshot, cursor)
        } else {
            cursor..cursor
        };
        if range.start >= range.end {
            return BufferKey::Consumed;
        }
        return apply_char_operator(
            state,
            operator,
            vec![range],
            cursor,
            false,
            register,
            window,
            false,
        );
    }
    vim.clear_pending_only();
    settle_cursor(state, at, None, window);
    BufferKey::Consumed
}

fn word_same_class(snapshot: &DocumentSnapshot, a: usize, b: usize, big: bool) -> bool {
    if big {
        is_wn_char(snapshot, a) == is_wn_char(snapshot, b)
    } else {
        byte_class(snapshot, a) == byte_class(snapshot, b)
    }
}

fn word_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    big: bool,
    around: bool,
) -> Option<Range<usize>> {
    let cursor = normal_cursor(snapshot, cursor);
    if cursor >= snapshot.len_bytes() {
        return None;
    }
    let mut start = cursor;
    while start > 0 {
        let previous = editor::prev_char_boundary(snapshot, start);
        if previous >= start || !word_same_class(snapshot, previous, cursor, big) {
            break;
        }
        start = previous;
    }
    let mut end = char_after(snapshot, cursor);
    while end < snapshot.len_bytes() && word_same_class(snapshot, end, cursor, big) {
        end = char_after(snapshot, end);
    }
    if !around {
        return Some(start..end);
    }
    if is_wn_char(snapshot, cursor) {
        let mut extended = end;
        while extended < snapshot.len_bytes() && !is_wn_char(snapshot, extended) {
            extended = char_after(snapshot, extended);
        }
        Some(start..extended)
    } else if end < snapshot.len_bytes() {
        let extended_start = end;
        let mut extended = char_after(snapshot, extended_start);
        while extended < snapshot.len_bytes()
            && word_same_class(snapshot, extended, extended_start, big)
        {
            extended = char_after(snapshot, extended);
        }
        Some(start..extended)
    } else {
        let mut leading = start;
        while leading > 0 {
            let previous = editor::prev_char_boundary(snapshot, leading);
            if previous >= leading || !is_wn_char(snapshot, previous) {
                break;
            }
            leading = previous;
        }
        Some(leading..end)
    }
}

fn paragraph_object(snapshot: &DocumentSnapshot, cursor: usize, around: bool) -> (usize, usize) {
    let line = editor::cursor_line(snapshot, cursor);
    let last_line = editor::last_line_of(snapshot);
    if editor::line_is_blank(snapshot, line) {
        let mut first = line;
        while first > 0 && editor::line_is_blank(snapshot, first - 1) {
            first -= 1;
        }
        let mut last = line;
        while last < last_line && editor::line_is_blank(snapshot, last + 1) {
            last += 1;
        }
        return (first, last);
    }
    let mut first = line;
    while first > 0 && !editor::line_is_blank(snapshot, first - 1) {
        first -= 1;
    }
    let mut last = line;
    while last < last_line && !editor::line_is_blank(snapshot, last + 1) {
        last += 1;
    }
    if around {
        if last < last_line {
            let mut next = last + 1;
            while next <= last_line && editor::line_is_blank(snapshot, next) {
                last = next;
                next += 1;
            }
        } else if first > 0 {
            let mut previous = first - 1;
            loop {
                if !editor::line_is_blank(snapshot, previous) {
                    break;
                }
                first = previous;
                if previous == 0 {
                    break;
                }
                previous -= 1;
            }
        }
    }
    (first, last)
}

fn sentence_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    around: bool,
) -> Option<Range<usize>> {
    let line = editor::cursor_line(snapshot, cursor);
    let start = editor::line_start(snapshot, line)?;
    let end = editor::line_content_end(snapshot, line)?;
    if end <= start {
        return None;
    }
    let line_text = snapshot.read_bytes(start, end).ok()?;
    let rel = cursor.saturating_sub(start).min(line_text.len());
    let chars: Vec<(usize, char)> = line_text.char_indices().collect();
    let mut boundaries: Vec<usize> = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let (byte, ch) = chars[index];
        if matches!(ch, '.' | '!' | '?') {
            let mut look = index + 1;
            let mut end_byte = byte + ch.len_utf8();
            while look < chars.len() && matches!(chars[look].1, ')' | ']' | '"' | '\'') {
                end_byte = chars[look].0 + chars[look].1.len_utf8();
                look += 1;
            }
            if look >= chars.len() || chars[look].1.is_whitespace() {
                boundaries.push(end_byte);
            }
            index = look;
            continue;
        }
        index += 1;
    }
    boundaries.push(line_text.len());
    let mut previous = 0usize;
    let mut chosen: Option<(usize, usize)> = None;
    for boundary in &boundaries {
        let boundary = *boundary;
        if boundary <= previous {
            continue;
        }
        if rel < boundary || boundary == line_text.len() {
            chosen = Some((previous, boundary));
            break;
        }
        previous = boundary;
    }
    let (mut s, mut e) = chosen?;
    let text_bytes = line_text.as_bytes();
    while s < e && text_bytes[s].is_ascii_whitespace() {
        s += 1;
    }
    if around {
        while e < text_bytes.len() && text_bytes[e].is_ascii_whitespace() {
            e += 1;
        }
    }
    if e <= s {
        return None;
    }
    Some(start + s..start + e)
}

fn pair_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    ch: char,
    around: bool,
) -> Option<Range<usize>> {
    let pair = editor_match::pair_for(ch)?;
    let cursor = normal_cursor(snapshot, cursor);
    let window = PairWindow::around(snapshot, cursor, editor::MAX_PARAGRAPH_SCAN_BYTES)?;
    let anchor = window.relative(cursor);
    let under = char_at(snapshot, cursor);
    let outcome = if pair.is_quote() {
        let inside = unescaped_quote_parity(&window.chunk, anchor, pair.open);
        if under == Some(pair.open) {
            if inside {
                editor_match::pair_from_close(&window.chunk, anchor, pair, window.chunk.len())
            } else {
                editor_match::pair_from_open(&window.chunk, anchor, pair, window.chunk.len())
            }
        } else {
            editor_match::innermost_pair(&window.chunk, anchor, pair, window.chunk.len())
        }
    } else {
        match under {
            Some(under) if under == pair.open => {
                editor_match::pair_from_open(&window.chunk, anchor, pair, window.chunk.len())
            }
            Some(under) if under == pair.close => {
                editor_match::pair_from_close(&window.chunk, anchor, pair, window.chunk.len())
            }
            _ => editor_match::innermost_pair(&window.chunk, anchor, pair, window.chunk.len()),
        }
    };
    let (open, close) = outcome.offsets()?;
    let open = window.absolute(open);
    let close = window.absolute(close);
    Some(if around {
        pair.full_range(open, close)
    } else {
        pair.content_range(open, close)
    })
}

#[derive(Debug, Clone)]
enum ResolvedObject {
    Char(Range<usize>),
    Line(usize, usize),
}

fn resolve_text_object(
    snapshot: &DocumentSnapshot,
    cursor: usize,
    key: char,
    around: bool,
) -> Option<ResolvedObject> {
    let cursor = normal_cursor(snapshot, cursor);
    match key {
        'w' => word_object(snapshot, cursor, false, around).map(ResolvedObject::Char),
        'W' => word_object(snapshot, cursor, true, around).map(ResolvedObject::Char),
        '(' | ')' | 'b' => pair_object(snapshot, cursor, '(', around).map(ResolvedObject::Char),
        '[' | ']' => pair_object(snapshot, cursor, '[', around).map(ResolvedObject::Char),
        '{' | '}' | 'B' => pair_object(snapshot, cursor, '{', around).map(ResolvedObject::Char),
        '<' | '>' => pair_object(snapshot, cursor, '<', around).map(ResolvedObject::Char),
        '"' | '\'' | '\u{60}' => {
            pair_object(snapshot, cursor, key, around).map(ResolvedObject::Char)
        }
        'p' => {
            let (first, last) = paragraph_object(snapshot, cursor, around);
            Some(ResolvedObject::Line(first, last))
        }
        's' => sentence_object(snapshot, cursor, around).map(ResolvedObject::Char),
        _ => None,
    }
}

fn offset_at_display_column(snapshot: &DocumentSnapshot, line: usize, column: usize) -> usize {
    let start = editor::line_start(snapshot, line).unwrap_or(0);
    let end = editor::line_content_end(snapshot, line).unwrap_or(start);
    let Ok(content) = snapshot.read_bytes(start, end) else {
        return start;
    };
    let mut display = 0usize;
    let mut offset = start;
    for ch in content.chars() {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if display.saturating_add(width) > column {
            break;
        }
        display = display.saturating_add(width);
        offset += ch.len_utf8();
    }
    offset.min(end)
}

fn block_ranges(
    snapshot: &DocumentSnapshot,
    anchor_line: usize,
    head_line: usize,
    anchor_col: usize,
    head_col: usize,
) -> Vec<Range<usize>> {
    let first_line = anchor_line.min(head_line);
    let last_line = anchor_line
        .max(head_line)
        .min(editor::last_line_of(snapshot));
    let first_line = first_line.min(last_line);
    let low = anchor_col.min(head_col);
    let high = anchor_col.max(head_col);
    let mut ranges = Vec::new();
    for line in first_line..=last_line {
        let line_start = editor::line_start(snapshot, line).unwrap_or(0);
        let line_end = editor::line_content_end(snapshot, line).unwrap_or(line_start);
        if line_end <= line_start {
            continue;
        }
        let start = offset_at_display_column(snapshot, line, low);
        let last_char = offset_at_display_column(snapshot, line, high);
        let end = if last_char < line_end {
            next_char_in_line(snapshot, last_char)
        } else {
            line_end
        };
        if start < end {
            ranges.push(start..end);
        }
    }
    ranges
}

fn visual_selections(
    snapshot: &DocumentSnapshot,
    vim: &VimState,
    cursor: usize,
) -> Vec<Selection<editor::EditorPoint>> {
    let anchor = vim.visual_anchor.unwrap_or(cursor);
    match vim.visual {
        VimVisual::None => Vec::new(),
        VimVisual::Char => {
            let a = editor::editor_point(snapshot, normal_cursor(snapshot, anchor));
            let h = editor::editor_point(snapshot, normal_cursor(snapshot, cursor));
            vec![Selection {
                anchor: a,
                head: h,
                mode: SelectionMode::Char,
                growing: false,
            }]
        }
        VimVisual::Line => {
            let a_line = editor::cursor_line(snapshot, anchor);
            let h_line = editor::cursor_line(snapshot, cursor);
            let a =
                editor::editor_point(snapshot, editor::line_start(snapshot, a_line).unwrap_or(0));
            let h =
                editor::editor_point(snapshot, editor::line_start(snapshot, h_line).unwrap_or(0));
            vec![Selection {
                anchor: a,
                head: h,
                mode: SelectionMode::Line,
                growing: false,
            }]
        }
        VimVisual::Block => {
            let a_line = editor::cursor_line(snapshot, anchor);
            let h_line = editor::cursor_line(snapshot, cursor);
            let a_col = vim
                .visual_col
                .unwrap_or_else(|| text_geometry::display_column_at(snapshot, anchor));
            let h_col = text_geometry::display_column_at(snapshot, cursor);
            let ranges = block_ranges(snapshot, a_line, h_line, a_col, h_col);
            ranges
                .into_iter()
                .map(|range| {
                    let start = range.start;
                    let end = if range.end > range.start {
                        editor::prev_char_boundary(snapshot, range.end).max(range.start)
                    } else {
                        range.start
                    };
                    Selection {
                        anchor: editor::editor_point(snapshot, start),
                        head: editor::editor_point(snapshot, end),
                        mode: SelectionMode::Char,
                        growing: false,
                    }
                })
                .collect()
        }
    }
}

fn sync_visual(state: &mut EditorState, vim: &VimState) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let selections: Vec<Selection<editor::EditorPoint>> = visual_selections(&snapshot, vim, cursor);
    let (selections, primary) = helix_selection::normalize_set(selections, 0);
    let Some(session) = state.session.as_mut() else {
        return;
    };
    let presentation = session.presentation_mut();
    if vim.visual == VimVisual::None {
        presentation.clear_selections();
        if presentation.mode == EditorMode::Select {
            presentation.mode = EditorMode::Normal;
        }
        return;
    }
    presentation.selections = selections;
    presentation.primary_index = primary;
    presentation.mode = EditorMode::Select;
}

enum VisualTarget {
    Char {
        ranges: Vec<Range<usize>>,
        cursor: usize,
        block: bool,
    },
    Line {
        first: usize,
        last: usize,
    },
}

fn visual_target(
    snapshot: &DocumentSnapshot,
    vim: &VimState,
    cursor: usize,
) -> Option<VisualTarget> {
    let anchor = vim.visual_anchor?;
    let cursor = normal_cursor(snapshot, cursor);
    match vim.visual {
        VimVisual::None => None,
        VimVisual::Char => {
            let start = normal_cursor(snapshot, anchor.min(cursor));
            let end = normal_cursor(snapshot, anchor.max(cursor));
            let line = editor::cursor_line(snapshot, end);
            let content_end = editor::line_content_end(snapshot, line).unwrap_or(end);
            let range_end = if end < content_end {
                char_after(snapshot, end)
            } else {
                end
            };
            let ranges = if range_end > start {
                vec![start..range_end]
            } else {
                Vec::new()
            };
            Some(VisualTarget::Char {
                ranges,
                cursor: start,
                block: false,
            })
        }
        VimVisual::Line => {
            let a = editor::cursor_line(snapshot, anchor);
            let h = editor::cursor_line(snapshot, cursor);
            Some(VisualTarget::Line {
                first: a.min(h),
                last: a.max(h),
            })
        }
        VimVisual::Block => {
            let a_line = editor::cursor_line(snapshot, anchor);
            let h_line = editor::cursor_line(snapshot, cursor);
            let a_col = vim
                .visual_col
                .unwrap_or_else(|| text_geometry::display_column_at(snapshot, anchor));
            let h_col = text_geometry::display_column_at(snapshot, cursor);
            let ranges = block_ranges(snapshot, a_line, h_line, a_col, h_col);
            let first = ranges
                .iter()
                .map(|range| range.start)
                .min()
                .unwrap_or(cursor);
            Some(VisualTarget::Char {
                ranges,
                cursor: first,
                block: true,
            })
        }
    }
}

fn move_head(
    state: &mut EditorState,
    vim: &mut VimState,
    outcome: Option<MotionOutcome>,
    window: usize,
) -> BufferKey {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    let Some(outcome) = outcome else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    let cursor = match outcome.landing {
        MotionLanding::Line(line) => {
            let line = line.min(editor::last_line_of(&snapshot));
            if vim.visual == VimVisual::Line {
                editor::line_start(&snapshot, line).unwrap_or(0)
            } else {
                line_first_nonblank(&snapshot, line)
            }
        }
        MotionLanding::Offset(offset) => {
            if vim.visual == VimVisual::Line {
                let line = editor::cursor_line(&snapshot, offset);
                editor::line_start(&snapshot, line).unwrap_or(0)
            } else {
                normal_cursor(&snapshot, offset)
            }
        }
    };
    let line = editor::cursor_line(&snapshot, cursor);
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.cursor_byte = cursor;
        presentation.desired_column = outcome.desired;
        presentation.view_scroll = None;
        presentation.viewport_line = editor::reveal_cursor(
            presentation.viewport_line,
            line,
            window.max(1),
            editor::last_line_of(&snapshot),
        );
    }
    vim.pending = VimPending::None;
    vim.count = None;
    sync_visual(state, vim);
    BufferKey::Consumed
}

fn leave_visual(state: &mut EditorState, vim: &mut VimState, collapse_to_min: bool, window: usize) {
    let cursor = cursor_of(state);
    let anchor = vim.visual_anchor.unwrap_or(cursor);
    let target = if collapse_to_min {
        cursor.min(anchor)
    } else {
        cursor
    };
    vim.clear_visual();
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.clear_selections();
        if presentation.mode == EditorMode::Select {
            presentation.mode = EditorMode::Normal;
        }
    }
    settle_cursor(state, target, None, window);
}

fn exit_visual(state: &mut EditorState, vim: &mut VimState, window: usize) {
    leave_visual(state, vim, true, window);
}

fn toggle_visual_kind(state: &mut EditorState, vim: &mut VimState, kind: VimVisual, window: usize) {
    if vim.visual == kind {
        leave_visual(state, vim, false, window);
        return;
    }
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    if vim.visual == VimVisual::None {
        vim.visual_anchor = Some(cursor);
    }
    vim.visual = kind;
    vim.visual_col = if kind == VimVisual::Block {
        let anchor = vim.visual_anchor.unwrap_or(cursor);
        Some(text_geometry::display_column_at(&snapshot, anchor))
    } else {
        None
    };
    vim.pending = VimPending::None;
    sync_visual(state, vim);
}

fn swap_visual_ends(state: &mut EditorState, vim: &mut VimState, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let old_cursor = normal_cursor(&snapshot, cursor_of(state));
    let Some(anchor) = vim.visual_anchor else {
        return;
    };
    let old_cursor_col = text_geometry::display_column_at(&snapshot, old_cursor);
    vim.visual_anchor = Some(old_cursor);
    let new_cursor = if vim.visual == VimVisual::Line {
        let line = editor::cursor_line(&snapshot, anchor);
        editor::line_start(&snapshot, line).unwrap_or(anchor)
    } else {
        normal_cursor(&snapshot, anchor)
    };
    if vim.visual == VimVisual::Block {
        vim.visual_col = Some(old_cursor_col);
    }
    let line = editor::cursor_line(&snapshot, new_cursor);
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.cursor_byte = new_cursor;
        presentation.desired_column = None;
        presentation.view_scroll = None;
        presentation.viewport_line = editor::reveal_cursor(
            presentation.viewport_line,
            line,
            window.max(1),
            editor::last_line_of(&snapshot),
        );
    }
    sync_visual(state, vim);
}

fn clear_visual_presentation(state: &mut EditorState) {
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.clear_selections();
        if presentation.mode == EditorMode::Select {
            presentation.mode = EditorMode::Normal;
        }
    }
}

fn apply_visual_operator(
    state: &mut EditorState,
    vim: &mut VimState,
    operator: VimOperator,
    window: usize,
) -> BufferKey {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_visual();
        return BufferKey::Consumed;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let register = vim.register.take();
    let target = visual_target(&snapshot, vim, cursor);
    vim.clear_visual();
    clear_visual_presentation(state);
    let Some(target) = target else {
        return BufferKey::Consumed;
    };
    let key = match target {
        VisualTarget::Char {
            ranges,
            cursor,
            block,
        } => {
            let ranges = if ranges.is_empty() && operator == VimOperator::Change {
                vec![cursor..cursor]
            } else {
                ranges
            };
            apply_char_operator(
                state,
                operator,
                ranges,
                cursor,
                block,
                register,
                window,
                operator == VimOperator::Yank,
            )
        }
        VisualTarget::Line { first, last } => apply_line_operator(
            state,
            operator,
            first,
            last,
            register,
            window,
            operator == VimOperator::Yank,
        ),
    };
    if key != BufferKey::EnterInsert {
        clear_visual_presentation(state);
    }
    key
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisualCase {
    Flip,
    Lower,
    Upper,
}

fn apply_visual_case(state: &mut EditorState, vim: &mut VimState, mode: VisualCase, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_visual();
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let target = visual_target(&snapshot, vim, cursor);
    vim.clear_visual();
    clear_visual_presentation(state);
    let Some(target) = target else {
        return;
    };
    let ranges: Vec<Range<usize>> = match target {
        VisualTarget::Char { ranges, .. } => ranges,
        VisualTarget::Line { first, last } => {
            let last_line = editor::last_line_of(&snapshot);
            let mut ranges = Vec::new();
            for line in first.min(last_line)..=last.min(last_line) {
                let start = editor::line_start(&snapshot, line).unwrap_or(0);
                let end = editor::line_content_end(&snapshot, line).unwrap_or(start);
                if end > start {
                    ranges.push(start..end);
                }
            }
            ranges
        }
    };
    if ranges.is_empty() {
        return;
    }
    let mut edits: Vec<TextEdit> = Vec::new();
    let mut first_start: Option<usize> = None;
    for range in ranges {
        let Ok(original) = snapshot.read_bytes(range.start, range.end) else {
            continue;
        };
        let mut transformed = String::new();
        for ch in original.chars() {
            match mode {
                VisualCase::Flip => {
                    if ch.is_lowercase() {
                        transformed.extend(ch.to_uppercase());
                    } else if ch.is_uppercase() {
                        transformed.extend(ch.to_lowercase());
                    } else {
                        transformed.push(ch);
                    }
                }
                VisualCase::Lower => transformed.extend(ch.to_lowercase()),
                VisualCase::Upper => transformed.extend(ch.to_uppercase()),
            }
        }
        if transformed != original {
            if first_start.is_none() {
                first_start = Some(range.start);
            }
            edits.push(TextEdit::new(range, transformed));
        }
    }
    if edits.is_empty() {
        return;
    }
    let cursor_after = first_start.unwrap_or(cursor);
    if let Some(edit) = build_custom_edit(&snapshot, edits, cursor_after, false) {
        if super::editor::submit_edit(state, edit) {
            settle_cursor(state, cursor_after, None, window);
        }
    }
}

fn visual_covered_lines(
    snapshot: &DocumentSnapshot,
    vim: &VimState,
    cursor: usize,
) -> Option<(usize, usize)> {
    let anchor = vim.visual_anchor?;
    let last_line = editor::last_line_of(snapshot);
    let anchor_line = editor::cursor_line(snapshot, normal_cursor(snapshot, anchor));
    let cursor_line = editor::cursor_line(snapshot, normal_cursor(snapshot, cursor));
    Some((
        anchor_line.min(cursor_line).min(last_line),
        anchor_line.max(cursor_line).min(last_line),
    ))
}

fn apply_visual_line_delete(state: &mut EditorState, vim: &mut VimState, window: usize) -> BufferKey {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_visual();
        return BufferKey::Consumed;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let register = vim.register.take();
    let lines = visual_covered_lines(&snapshot, vim, cursor);
    vim.clear_visual();
    clear_visual_presentation(state);
    let Some((first, last)) = lines else {
        return BufferKey::Consumed;
    };
    apply_line_operator(
        state,
        VimOperator::Delete,
        first,
        last,
        register,
        window,
        false,
    )
}

fn apply_visual_indent(
    state: &mut EditorState,
    vim: &mut VimState,
    outdent: bool,
    window: usize,
) {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_visual();
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let lines = visual_covered_lines(&snapshot, vim, cursor);
    vim.clear_visual();
    clear_visual_presentation(state);
    if let Some((first, last)) = lines {
        let _ = apply_line_indent(state, first, last, outdent, window);
    }
}

fn replace_visual_char(
    state: &mut EditorState,
    vim: &mut VimState,
    snapshot: &DocumentSnapshot,
    ch: char,
    window: usize,
) {
    let cursor = normal_cursor(snapshot, cursor_of(state));
    let target = visual_target(snapshot, vim, cursor);
    vim.clear_visual();
    clear_visual_presentation(state);
    let Some(target) = target else {
        return;
    };
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return;
    }
    let ranges: Vec<Range<usize>> = match target {
        VisualTarget::Char { ranges, .. } => ranges,
        VisualTarget::Line { first, last } => {
            let last_line = editor::last_line_of(snapshot);
            let mut ranges = Vec::new();
            for line in first.min(last_line)..=last.min(last_line) {
                let start = editor::line_start(snapshot, line).unwrap_or(0);
                let end = editor::line_content_end(snapshot, line).unwrap_or(start);
                if end > start {
                    ranges.push(start..end);
                }
            }
            ranges
        }
    };
    if ranges.is_empty() {
        return;
    }
    let mut edits: Vec<TextEdit> = Vec::new();
    let mut first_start: Option<usize> = None;
    for range in ranges {
        if range.start >= range.end {
            continue;
        }
        let Ok(original) = snapshot.read_bytes(range.start, range.end) else {
            continue;
        };
        let mut transformed = String::new();
        let mut changed = false;
        for current in original.chars() {
            if current == '\n' || current == '\r' {
                transformed.push(current);
            } else {
                transformed.push(ch);
                changed = changed || current != ch;
            }
        }
        if changed {
            if first_start.is_none() {
                first_start = Some(range.start);
            }
            edits.push(TextEdit::new(range, transformed));
        }
    }
    let cursor_after = first_start.unwrap_or(cursor);
    if edits.is_empty() {
        settle_cursor(state, cursor_after, None, window);
        return;
    }
    if let Some(edit) = build_custom_edit(snapshot, edits, cursor_after, false) {
        if super::editor::submit_edit(state, edit) {
            settle_cursor(state, cursor_after, None, window);
        }
    }
}

fn visual_paste_register(state: &mut EditorState, vim: &mut VimState, window: usize) {
    let target_register = vim.register.take().unwrap_or(RegisterName::Unnamed);
    let read = {
        let Some(session) = state.session.as_ref() else {
            return;
        };
        match session.presentation().read_register(target_register) {
            Ok(text) => Ok(text.to_string()),
            Err(refusal) => Err(refusal.message()),
        }
    };
    let text = match read {
        Ok(text) => text,
        Err(message) => {
            state.set_notice(EditorNotice::Note(message));
            return;
        }
    };
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let target = visual_target(&snapshot, vim, cursor);
    let repeats = vim.count.take().unwrap_or(1).min(100);
    vim.clear_visual();
    clear_visual_presentation(state);
    let Some(target) = target else {
        return;
    };
    if text.is_empty() {
        return;
    }
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return;
    }
    match target {
        VisualTarget::Line { first, last } => {
            let len = snapshot.len_bytes();
            let last_line = editor::last_line_of(&snapshot);
            let start = editor::line_start(&snapshot, first.min(last_line)).unwrap_or(0);
            let end = if last < last_line {
                editor::line_start(&snapshot, last + 1).unwrap_or(len)
            } else {
                len
            };
            let mut payload = text.repeat(repeats);
            if !payload.ends_with('\n') {
                payload.push('\n');
            }
            let Some(edit) = build_custom_edit(
                &snapshot,
                vec![TextEdit::new(start..end, payload)],
                start,
                false,
            ) else {
                return;
            };
            if super::editor::submit_edit(state, edit) {
                settle_at_line(state, first.min(last_line), window);
            }
        }
        VisualTarget::Char {
            mut ranges,
            cursor,
            block: _,
        } => {
            if ranges.is_empty() {
                ranges.push(cursor..cursor);
            }
            let content = text.repeat(repeats);
            let first = ranges[0].clone();
            let last_len = content.chars().last().map(char::len_utf8).unwrap_or(1);
            let cursor_after = first.start + content.len().saturating_sub(last_len);
            let mut edits: Vec<TextEdit> = Vec::new();
            edits.push(TextEdit::new(first.clone(), content));
            for range in ranges.iter().skip(1) {
                edits.push(TextEdit::new(range.clone(), String::new()));
            }
            let Some(edit) = build_custom_edit(&snapshot, edits, cursor_after, false) else {
                return;
            };
            if super::editor::submit_edit(state, edit) {
                settle_cursor(state, cursor_after, None, window);
            }
        }
    }
}

/// Reset gesture state, normalize the cursor, and return to Normal after a
/// history step.
fn after_history_move(state: &mut EditorState, vim: &mut VimState, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_gesture();
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    vim.clear_visual();
    vim.clear_gesture();
    if let Some(session) = state.session.as_mut() {
        let presentation = session.presentation_mut();
        presentation.clear_selections();
        presentation.clear_count();
        presentation.disarm_prefix();
        if presentation.mode != EditorMode::Insert {
            presentation.mode = EditorMode::Normal;
        }
    }
    settle_cursor(state, cursor, None, window);
}

fn vim_redo(state: &mut EditorState, vim: &mut VimState, window: usize) {
    super::editor::editor_redo(state);
    after_history_move(state, vim, window);
}

fn search_open(state: &mut EditorState, vim: &mut VimState, forward: bool) {
    if vim.visual != VimVisual::None {
        exit_visual(state, vim, window_of(state, NOMINAL_VISIBLE_LINES));
    }
    vim.clear_gesture_keep_find();
    let seed = if forward {
        String::new()
    } else {
        state
            .session
            .as_ref()
            .map(|session| session.presentation().search_line.clone())
            .unwrap_or_default()
    };
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().open_search_line(&seed, forward);
    }
}

fn search_step(state: &mut EditorState, vim: &mut VimState, forward_key: bool, window: usize) {
    vim.clear_pending_only();
    let direction = state
        .session
        .as_ref()
        .map(|session| session.presentation().search_forward)
        .unwrap_or(true);
    let forward = if forward_key { direction } else { !direction };
    let moved = super::editor::step_editor_search(state, forward, window);
    if moved && vim.visual != VimVisual::None {
        sync_visual(state, vim);
    }
}

fn regex_escape(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        if matches!(
            ch,
            '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' | '\\'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn search_word(state: &mut EditorState, vim: &mut VimState, forward: bool, window: usize) {
    let Some(snapshot) = snapshot_of(state) else {
        return;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let Some(word) = editor::word_at(&snapshot, cursor) else {
        vim.clear_pending_only();
        return;
    };
    let pattern = format!("\\b{}\\b", regex_escape(&word));
    if let Some(session) = state.session.as_mut() {
        session
            .presentation_mut()
            .open_search_line(&pattern, forward);
    }
    super::editor::run_editor_search(state, window);
    super::editor::step_editor_search(state, forward, window);
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().close_search_line();
    }
    vim.clear_pending_only();
}

fn open_command_line(state: &mut EditorState, vim: &mut VimState) {
    if vim.visual != VimVisual::None {
        exit_visual(state, vim, window_of(state, NOMINAL_VISIBLE_LINES));
    }
    vim.clear_gesture_keep_find();
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().open_command_line("");
    }
}

fn enter_vim_insert(
    state: &mut EditorState,
    vim: &mut VimState,
    offset: usize,
    window: usize,
) -> BufferKey {
    vim.clear_pending_only();
    vim.clear_visual();
    if !super::editor::editable(state) {
        not_editable_notice(state);
        return BufferKey::Consumed;
    }
    start_insert_at(state, offset, window);
    BufferKey::EnterInsert
}

pub(crate) fn finish_insert(state: &mut EditorState) {
    state.vim.clear_pending_only();
    state.vim.clear_visual();
    if let Some(snapshot) = snapshot_of(state) {
        let offset = clamp(&snapshot, cursor_of(state));
        let line = editor::cursor_line(&snapshot, offset);
        let start = editor::line_start(&snapshot, line).unwrap_or(0);
        // Leaving Insert steps back onto the character just typed, as Vim
        // does, instead of parking on the next one.
        let stepped = if offset > start {
            editor::prev_char_boundary(&snapshot, offset)
        } else {
            offset
        };
        let cursor = normal_cursor(&snapshot, stepped);
        settle_cursor(state, cursor, None, window_of(state, NOMINAL_VISIBLE_LINES));
    }
}

pub(crate) fn escape_normal(state: &mut EditorState) -> bool {
    let window = window_of(state, NOMINAL_VISIBLE_LINES);
    let mut vim = state.vim;
    let had_visual = vim.visual != VimVisual::None;
    let had_gesture = vim.pending != VimPending::None
        || vim.operator.is_some()
        || vim.count.is_some()
        || vim.register.is_some();
    if had_visual {
        exit_visual(state, &mut vim, window);
    } else {
        vim.clear_pending_only();
    }
    if state.mode() == EditorMode::Select {
        vim.clear_visual();
        clear_visual_presentation(state);
    }
    state.vim = vim;
    had_visual || had_gesture
}

fn refresh_profile_bindings(app: &mut App) {
    let keybinds = app.ui_state.keybinds.clone();
    let vim_mode = app.ui_state.vim_mode;
    let mut bindings = crate::input::build_bindings(keybinds.as_ref(), vim_mode);
    app.editor_state.keymap.apply_global(&mut bindings);
    app.editor_state.keymap.apply_composer(&mut bindings);
    app.ui_state.bindings = bindings;
    let mut panel_bindings = crate::input::build_bindings(keybinds.as_ref(), vim_mode);
    app.editor_state.keymap.apply_global(&mut panel_bindings);
    app.editor_state.keymap.apply_panel(&mut panel_bindings);
    app.ui_state.panel_bindings = panel_bindings;
    app.ui_state.help_lines =
        crate::input::build_help_lines(vim_mode, HelpMode::Insert, HelpRoute::Command);
}

/// Switch the editor keymap profile and optionally persist the choice.
pub(crate) fn apply_vim_profile_with<F>(app: &mut App, enabled: bool, persist: bool, save: F)
where
    F: FnOnce(bool) -> Result<(), String>,
{
    app.ui_state.vim_mode = enabled;
    app.editor_state.vim_mode = enabled;
    app.editor_state.vim = VimState::default();
    if app.editor_state.is_open() {
        if enabled && app.ui_state.input_mode == InputMode::Insert {
            super::editor::enter_editor_normal(app);
            finish_insert(&mut app.editor_state);
        }
        if app.editor_state.mode() == EditorMode::Select {
            clear_visual_presentation(&mut app.editor_state);
        }
    }
    refresh_profile_bindings(app);
    let label = if enabled { "VIM" } else { "Helix" };
    let switched = format!("Editor profile switched to {label}");
    if app.editor_state.is_open() {
        app.editor_state.set_notice(EditorNotice::Note(switched));
    }
    if persist {
        if let Err(error) = save(enabled) {
            let failure =
                format!("Editor profile switched to {label}, but failed to save config: {error}");
            app.messages_state.toasts.error(&failure);
            if app.editor_state.is_open() {
                app.editor_state.set_notice(EditorNotice::Note(failure));
            }
        }
    }
}

pub(crate) fn switch_vim_profile(app: &mut App, enabled: bool) {
    let persist = app.persist_vim_mode_to_config;
    apply_vim_profile_with(app, enabled, persist, |flag| {
        let delta = codegg::config::config_write::ConfigDelta::new(
            "vim_mode",
            serde_json::Value::Bool(flag),
        );
        codegg::config::config_write::apply_delta(
            codegg::config::paths::ConfigLayerKind::Global,
            &delta,
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
    });
}

// ── Dispatch ─────────────────────────────────────────────────────────────────

fn extend_count(vim: &mut VimState, digit: char) {
    let Some(value) = digit.to_digit(10) else {
        return;
    };
    let next = vim
        .count
        .unwrap_or(0)
        .saturating_mul(10)
        .saturating_add(value as usize);
    vim.count = Some(next.min(editor::MAX_COUNT));
}

fn history_step(state: &mut EditorState, vim: &mut VimState, redo: bool, window: usize) {
    if redo {
        vim_redo(state, vim, window);
    } else {
        super::editor::editor_undo(state);
        after_history_move(state, vim, window);
    }
}

fn step_text_object(
    state: &mut EditorState,
    vim: &mut VimState,
    key: VimKey,
    window: usize,
) -> BufferKey {
    let VimPending::TextObject { around } = vim.pending else {
        return BufferKey::Consumed;
    };
    let VimKey::Char(ch) = key else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    let Some(object) = resolve_text_object(&snapshot, cursor, ch, around) else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    if let Some(operator) = vim.operator.take() {
        let register = vim.register.take();
        vim.operator_count = None;
        vim.count = None;
        vim.pending = VimPending::None;
        return match object {
            ResolvedObject::Char(range) => {
                let start = range.start;
                apply_char_operator(
                    state,
                    operator,
                    vec![range],
                    start,
                    false,
                    register,
                    window,
                    false,
                )
            }
            ResolvedObject::Line(first, last) => {
                apply_line_operator(state, operator, first, last, register, window, false)
            }
        };
    }
    if vim.visual != VimVisual::None {
        vim.pending = VimPending::None;
        match object {
            ResolvedObject::Char(range) => {
                let start = normal_cursor(&snapshot, range.start);
                let end = if range.end > range.start {
                    normal_cursor(&snapshot, editor::prev_char_boundary(&snapshot, range.end))
                } else {
                    start
                };
                vim.visual = VimVisual::Char;
                vim.visual_col = None;
                vim.visual_anchor = Some(start);
                if let Some(session) = state.session.as_mut() {
                    let presentation = session.presentation_mut();
                    presentation.cursor_byte = end;
                    presentation.desired_column = None;
                    presentation.viewport_line = editor::reveal_cursor(
                        presentation.viewport_line,
                        editor::cursor_line(&snapshot, end),
                        window.max(1),
                        editor::last_line_of(&snapshot),
                    );
                }
                sync_visual(state, vim);
            }
            ResolvedObject::Line(first, last) => {
                vim.visual = VimVisual::Line;
                vim.visual_col = None;
                vim.visual_anchor = Some(editor::line_start(&snapshot, first).unwrap_or(0));
                let target = editor::line_start(&snapshot, last).unwrap_or(0);
                if let Some(session) = state.session.as_mut() {
                    let presentation = session.presentation_mut();
                    presentation.cursor_byte = target;
                    presentation.desired_column = None;
                    presentation.viewport_line = editor::reveal_cursor(
                        presentation.viewport_line,
                        editor::cursor_line(&snapshot, target),
                        window.max(1),
                        editor::last_line_of(&snapshot),
                    );
                }
                sync_visual(state, vim);
            }
        }
        return BufferKey::Consumed;
    }
    vim.clear_pending_only();
    BufferKey::Consumed
}

fn step_operator_pending(
    state: &mut EditorState,
    vim: &mut VimState,
    key: VimKey,
    window: usize,
) -> BufferKey {
    let Some(operator) = vim.operator else {
        return step_normal(state, vim, key, window);
    };
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    if let VimKey::Char(ch @ '1'..='9') = key {
        extend_count(vim, ch);
        return BufferKey::Consumed;
    }
    if key == VimKey::Char('0') && vim.count.is_some() {
        extend_count(vim, '0');
        return BufferKey::Consumed;
    }
    match key {
        VimKey::Char('"') => {
            vim.pending = VimPending::Register;
            return BufferKey::Consumed;
        }
        VimKey::Char('i') => {
            vim.pending = VimPending::TextObject { around: false };
            return BufferKey::Consumed;
        }
        VimKey::Char('a') => {
            vim.pending = VimPending::TextObject { around: true };
            return BufferKey::Consumed;
        }
        VimKey::Char('f') => {
            vim.pending = VimPending::Find {
                forward: true,
                till: false,
            };
            return BufferKey::Consumed;
        }
        VimKey::Char('F') => {
            vim.pending = VimPending::Find {
                forward: false,
                till: false,
            };
            return BufferKey::Consumed;
        }
        VimKey::Char('t') => {
            vim.pending = VimPending::Find {
                forward: true,
                till: true,
            };
            return BufferKey::Consumed;
        }
        VimKey::Char('T') => {
            vim.pending = VimPending::Find {
                forward: false,
                till: true,
            };
            return BufferKey::Consumed;
        }
        VimKey::Char('g') => {
            vim.pending = VimPending::Goto;
            return BufferKey::Consumed;
        }
        VimKey::Char('%') => {
            if vim.count.is_some() || vim.operator_count.is_some() {
                return run_motion_key(state, vim, &snapshot, key, window)
                    .unwrap_or(BufferKey::Consumed);
            }
            return run_bracket_motion(state, vim, &snapshot, window);
        }
        VimKey::Char(ch) if matches!(ch, 'd' | 'c' | 'y' | '>' | '<' | '~' | 'u' | 'U') => {
            let same = matches!(
                (operator, ch),
                (VimOperator::Delete, 'd')
                    | (VimOperator::Change, 'c')
                    | (VimOperator::Yank, 'y')
                    | (VimOperator::Indent, '>')
                    | (VimOperator::Outdent, '<')
                    | (VimOperator::CaseFlip, '~')
                    | (VimOperator::CaseLower, 'u')
                    | (VimOperator::CaseUpper, 'U')
            );
            if !same {
                vim.clear_pending_only();
                return BufferKey::Consumed;
            }
            let after = vim.count.take().unwrap_or(1);
            let op_count = vim.operator_count.take().unwrap_or(1);
            let total = after.saturating_mul(op_count).clamp(1, editor::MAX_COUNT);
            let register = vim.register.take();
            let cursor = normal_cursor(&snapshot, cursor_of(state));
            let line = editor::cursor_line(&snapshot, cursor);
            let last_line = editor::last_line_of(&snapshot);
            let last = line.saturating_add(total.saturating_sub(1)).min(last_line);
            vim.operator = None;
            vim.pending = VimPending::None;
            if matches!(
                operator,
                VimOperator::CaseFlip | VimOperator::CaseLower | VimOperator::CaseUpper
            ) {
                return apply_line_case(state, &snapshot, operator, line, last, true, window);
            }
            return apply_line_operator(state, operator, line, last, register, window, false);
        }
        _ => {}
    }
    if let Some(_motion) = motion_for_key(key) {
        return run_motion_key(state, vim, &snapshot, key, window).unwrap_or(BufferKey::Consumed);
    }
    vim.clear_pending_only();
    BufferKey::Consumed
}

fn step_visual(
    state: &mut EditorState,
    vim: &mut VimState,
    key: VimKey,
    window: usize,
) -> BufferKey {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_visual();
        return BufferKey::Consumed;
    };
    if let VimKey::Char(ch @ '1'..='9') = key {
        extend_count(vim, ch);
        return BufferKey::Consumed;
    }
    if key == VimKey::Char('0') && vim.count.is_some() {
        extend_count(vim, '0');
        return BufferKey::Consumed;
    }
    match key {
        VimKey::Esc => {
            exit_visual(state, vim, window);
            BufferKey::Consumed
        }
        VimKey::Char('v') => {
            toggle_visual_kind(state, vim, VimVisual::Char, window);
            BufferKey::Consumed
        }
        VimKey::Char('V') => {
            toggle_visual_kind(state, vim, VimVisual::Line, window);
            BufferKey::Consumed
        }
        VimKey::Ctrl('v') => {
            toggle_visual_kind(state, vim, VimVisual::Block, window);
            BufferKey::Consumed
        }
        VimKey::Char('o') | VimKey::Char('O') => {
            swap_visual_ends(state, vim, window);
            BufferKey::Consumed
        }
        VimKey::Char('d') | VimKey::Char('x') => {
            apply_visual_operator(state, vim, VimOperator::Delete, window)
        }
        VimKey::Char('D') | VimKey::Char('X') => {
            apply_visual_line_delete(state, vim, window)
        }
        VimKey::Char('c') | VimKey::Char('s') | VimKey::Char('C') | VimKey::Char('S') => {
            apply_visual_operator(state, vim, VimOperator::Change, window)
        }
        VimKey::Char('y') | VimKey::Char('Y') => {
            apply_visual_operator(state, vim, VimOperator::Yank, window)
        }
        VimKey::Char('>') => {
            apply_visual_indent(state, vim, false, window);
            BufferKey::Consumed
        }
        VimKey::Char('<') => {
            apply_visual_indent(state, vim, true, window);
            BufferKey::Consumed
        }
        VimKey::Char('r') => {
            vim.pending = VimPending::ReplaceChar;
            BufferKey::Consumed
        }
        VimKey::Char('~') => {
            apply_visual_case(state, vim, VisualCase::Flip, window);
            BufferKey::Consumed
        }
        VimKey::Char('u') => {
            apply_visual_case(state, vim, VisualCase::Lower, window);
            BufferKey::Consumed
        }
        VimKey::Char('U') => {
            apply_visual_case(state, vim, VisualCase::Upper, window);
            BufferKey::Consumed
        }
        VimKey::Char('p') | VimKey::Char('P') => {
            visual_paste_register(state, vim, window);
            BufferKey::Consumed
        }
        VimKey::Char('i') => {
            vim.pending = VimPending::TextObject { around: false };
            BufferKey::Consumed
        }
        VimKey::Char('a') => {
            vim.pending = VimPending::TextObject { around: true };
            BufferKey::Consumed
        }
        VimKey::Char('"') => {
            vim.pending = VimPending::Register;
            BufferKey::Consumed
        }
        VimKey::Char(':') => {
            open_command_line(state, vim);
            BufferKey::Consumed
        }
        VimKey::Char('/') => {
            search_open(state, vim, true);
            BufferKey::Consumed
        }
        VimKey::Char('?') => {
            search_open(state, vim, false);
            BufferKey::Consumed
        }
        VimKey::Char('n') => {
            search_step(state, vim, true, window);
            BufferKey::Consumed
        }
        VimKey::Char('N') => {
            search_step(state, vim, false, window);
            BufferKey::Consumed
        }
        VimKey::Char('%') if vim.count.is_none() => {
            run_bracket_motion(state, vim, &snapshot, window)
        }
        _ => {
            let Some(motion) = motion_for_key(key) else {
                vim.clear_pending_only();
                return BufferKey::Consumed;
            };
            let mode = count_mode_for(motion);
            let after = vim.count.unwrap_or(1);
            let (count, line_count) = if mode == 0 {
                (after.min(editor::MAX_COUNT), None)
            } else {
                (1, vim.count)
            };
            let (viewport_line, desired_column) = state
                .session
                .as_ref()
                .map(|session| {
                    let presentation = session.presentation();
                    (presentation.viewport_line, presentation.desired_column)
                })
                .unwrap_or((0, None));
            let ctx = MotionCtx {
                snapshot: &snapshot,
                cursor: cursor_of(state),
                viewport_line,
                window,
                desired_column,
            };
            let outcome = motion_result(&ctx, motion, count, line_count, None);
            move_head(state, vim, outcome, window)
        }
    }
}

fn step_normal(
    state: &mut EditorState,
    vim: &mut VimState,
    key: VimKey,
    window: usize,
) -> BufferKey {
    let Some(snapshot) = snapshot_of(state) else {
        vim.clear_pending_only();
        return BufferKey::Consumed;
    };
    if let VimKey::Char(ch @ '1'..='9') = key {
        extend_count(vim, ch);
        return BufferKey::Consumed;
    }
    if key == VimKey::Char('0') {
        if vim.count.is_some() {
            extend_count(vim, '0');
            return BufferKey::Consumed;
        }
        return run_motion_key(state, vim, &snapshot, key, window).unwrap_or(BufferKey::Consumed);
    }
    let cursor = normal_cursor(&snapshot, cursor_of(state));
    match key {
        VimKey::Ctrl('r') => {
            history_step(state, vim, true, window);
            BufferKey::Consumed
        }
        VimKey::Ctrl('a') | VimKey::Ctrl('x') => {
            let delta = if key == VimKey::Ctrl('a') { 1 } else { -1 };
            let after = vim.count.take().unwrap_or(1);
            let op_count = vim.operator_count.unwrap_or(1);
            vim.clear_pending_only();
            let count = after.saturating_mul(op_count).clamp(1, editor::MAX_COUNT);
            increment_number_at_cursor(state, delta, count, window);
            BufferKey::Consumed
        }
        VimKey::Ctrl('d') | VimKey::Ctrl('u') | VimKey::Ctrl('f') | VimKey::Ctrl('b') => {
            let motion = match key {
                VimKey::Ctrl('d') => VimMotion::HalfPageDown,
                VimKey::Ctrl('u') => VimMotion::HalfPageUp,
                VimKey::Ctrl('f') => VimMotion::PageDown,
                _ => VimMotion::PageUp,
            };
            let (viewport_line, desired_column) = state
                .session
                .as_ref()
                .map(|session| {
                    let presentation = session.presentation();
                    (presentation.viewport_line, presentation.desired_column)
                })
                .unwrap_or((0, None));
            let ctx = MotionCtx {
                snapshot: &snapshot,
                cursor: cursor_of(state),
                viewport_line,
                window,
                desired_column,
            };
            let outcome = motion_result(&ctx, motion, 1, None, vim.operator);
            apply_motion_outcome(state, vim, &snapshot, outcome, window)
        }
        VimKey::Ctrl('v') => {
            toggle_visual_kind(state, vim, VimVisual::Block, window);
            BufferKey::Consumed
        }
        VimKey::Ctrl(_) => {
            vim.clear_pending_only();
            BufferKey::Consumed
        }
        VimKey::Char('i') => enter_vim_insert(state, vim, cursor, window),
        VimKey::Char('I') => {
            let line = editor::cursor_line(&snapshot, cursor);
            let target = line_first_nonblank(&snapshot, line);
            enter_vim_insert(state, vim, target, window)
        }
        VimKey::Char('a') => {
            let target = next_char_in_line(&snapshot, cursor);
            enter_vim_insert(state, vim, target, window)
        }
        VimKey::Char('A') => {
            let line = editor::cursor_line(&snapshot, cursor);
            let target = editor::line_content_end(&snapshot, line).unwrap_or(cursor);
            enter_vim_insert(state, vim, target, window)
        }
        VimKey::Char('o') | VimKey::Char('O') => {
            vim.clear_pending_only();
            vim.clear_visual();
            if !super::editor::editable(state) {
                not_editable_notice(state);
                return BufferKey::Consumed;
            }
            let command = if key == VimKey::Char('o') {
                EditorCommand::OpenLineBelow
            } else {
                EditorCommand::OpenLineAbove
            };
            super::editor::editor_open_line(state, command)
        }
        VimKey::Char(ch @ ('d' | 'c' | 'y')) => {
            vim.operator = Some(match ch {
                'd' => VimOperator::Delete,
                'c' => VimOperator::Change,
                _ => VimOperator::Yank,
            });
            vim.operator_count = vim.count.take();
            vim.pending = VimPending::None;
            BufferKey::Consumed
        }
        VimKey::Char('>') | VimKey::Char('<') => {
            vim.operator = Some(if key == VimKey::Char('>') {
                VimOperator::Indent
            } else {
                VimOperator::Outdent
            });
            vim.operator_count = vim.count.take();
            vim.pending = VimPending::None;
            BufferKey::Consumed
        }
        VimKey::Char('v') => {
            toggle_visual_kind(state, vim, VimVisual::Char, window);
            BufferKey::Consumed
        }
        VimKey::Char('V') => {
            toggle_visual_kind(state, vim, VimVisual::Line, window);
            BufferKey::Consumed
        }
        VimKey::Char('"') => {
            vim.pending = VimPending::Register;
            BufferKey::Consumed
        }
        VimKey::Char('r') => {
            vim.pending = VimPending::ReplaceChar;
            BufferKey::Consumed
        }
        VimKey::Char('f') => {
            vim.pending = VimPending::Find {
                forward: true,
                till: false,
            };
            BufferKey::Consumed
        }
        VimKey::Char('F') => {
            vim.pending = VimPending::Find {
                forward: false,
                till: false,
            };
            BufferKey::Consumed
        }
        VimKey::Char('t') => {
            vim.pending = VimPending::Find {
                forward: true,
                till: true,
            };
            BufferKey::Consumed
        }
        VimKey::Char('T') => {
            vim.pending = VimPending::Find {
                forward: false,
                till: true,
            };
            BufferKey::Consumed
        }
        VimKey::Char(';') => run_repeat_find(state, vim, &snapshot, false, window),
        VimKey::Char(',') => run_repeat_find(state, vim, &snapshot, true, window),
        VimKey::Char('g') => {
            vim.pending = VimPending::Goto;
            BufferKey::Consumed
        }
        VimKey::Char('z') => {
            vim.pending = VimPending::View;
            BufferKey::Consumed
        }
        VimKey::Char('%') => {
            if vim.count.is_some() {
                return run_motion_key(state, vim, &snapshot, key, window)
                    .unwrap_or(BufferKey::Consumed);
            }
            run_bracket_motion(state, vim, &snapshot, window)
        }
        VimKey::Char('n') => {
            search_step(state, vim, true, window);
            BufferKey::Consumed
        }
        VimKey::Char('N') => {
            search_step(state, vim, false, window);
            BufferKey::Consumed
        }
        VimKey::Char('*') => {
            search_word(state, vim, true, window);
            BufferKey::Consumed
        }
        VimKey::Char('#') => {
            search_word(state, vim, false, window);
            BufferKey::Consumed
        }
        VimKey::Char('/') => {
            search_open(state, vim, true);
            BufferKey::Consumed
        }
        VimKey::Char('?') => {
            search_open(state, vim, false);
            BufferKey::Consumed
        }
        VimKey::Char(':') => {
            open_command_line(state, vim);
            BufferKey::Consumed
        }
        VimKey::Char('u') => {
            history_step(state, vim, false, window);
            BufferKey::Consumed
        }
        VimKey::Char('.') => {
            vim.clear_pending_only();
            BufferKey::RepeatInsert
        }
        VimKey::Char('J') => {
            let count = vim.count.take().unwrap_or(1);
            join_lines(state, vim, count, false, window);
            BufferKey::Consumed
        }
        VimKey::Char('~') => {
            let count = vim.count.take().unwrap_or(1);
            tilde_case(state, vim, count, window);
            BufferKey::Consumed
        }
        VimKey::Char('p') | VimKey::Char('P') => {
            paste_register(state, vim, key == VimKey::Char('P'), window);
            BufferKey::Consumed
        }
        VimKey::Char('x') | VimKey::Delete => {
            let count = vim.count.take().unwrap_or(1);
            let register = vim.register.take();
            vim.clear_pending_only();
            let end = line_count_chars(&snapshot, cursor, count);
            if end <= cursor {
                return BufferKey::Consumed;
            }
            apply_char_operator(
                state,
                VimOperator::Delete,
                vec![cursor..end],
                cursor,
                false,
                register,
                window,
                false,
            )
        }
        VimKey::Char('X') => {
            let count = vim.count.take().unwrap_or(1);
            let register = vim.register.take();
            vim.clear_pending_only();
            let start = line_back_chars(&snapshot, cursor, count);
            if start >= cursor {
                return BufferKey::Consumed;
            }
            apply_char_operator(
                state,
                VimOperator::Delete,
                vec![start..cursor],
                start,
                false,
                register,
                window,
                false,
            )
        }
        VimKey::Char('D') => {
            let register = vim.register.take();
            vim.clear_pending_only();
            let line = editor::cursor_line(&snapshot, cursor);
            let end = editor::line_content_end(&snapshot, line).unwrap_or(cursor);
            apply_char_operator(
                state,
                VimOperator::Delete,
                vec![cursor..end.max(cursor)],
                cursor,
                false,
                register,
                window,
                false,
            )
        }
        VimKey::Char('C') => {
            let register = vim.register.take();
            vim.clear_pending_only();
            let line = editor::cursor_line(&snapshot, cursor);
            let end = editor::line_content_end(&snapshot, line).unwrap_or(cursor);
            apply_char_operator(
                state,
                VimOperator::Change,
                vec![cursor..end.max(cursor)],
                cursor,
                false,
                register,
                window,
                false,
            )
        }
        VimKey::Char('Y') => {
            let register = vim.register.take();
            vim.clear_pending_only();
            let line = editor::cursor_line(&snapshot, cursor);
            apply_line_operator(
                state,
                VimOperator::Yank,
                line,
                line,
                register,
                window,
                false,
            )
        }
        VimKey::Char('S') => {
            let count = vim.count.take().unwrap_or(1);
            let register = vim.register.take();
            vim.clear_pending_only();
            let line = editor::cursor_line(&snapshot, cursor);
            let last_line = editor::last_line_of(&snapshot);
            let last = line.saturating_add(count.saturating_sub(1)).min(last_line);
            apply_line_operator(
                state,
                VimOperator::Change,
                line,
                last,
                register,
                window,
                false,
            )
        }
        VimKey::Char('s') => {
            let count = vim.count.take().unwrap_or(1);
            let register = vim.register.take();
            vim.clear_pending_only();
            let end = line_count_chars(&snapshot, cursor, count);
            apply_char_operator(
                state,
                VimOperator::Change,
                vec![cursor..end.max(cursor)],
                cursor,
                false,
                register,
                window,
                false,
            )
        }
        _ => {
            if let Some(_motion) = motion_for_key(key) {
                return run_motion_key(state, vim, &snapshot, key, window)
                    .unwrap_or(BufferKey::Consumed);
            }
            vim.clear_pending_only();
            BufferKey::Consumed
        }
    }
}

fn step_key(state: &mut EditorState, vim: &mut VimState, key: VimKey, window: usize) -> BufferKey {
    if key == VimKey::Other {
        return BufferKey::Unhandled;
    }
    if key == VimKey::Esc {
        if vim.visual != VimVisual::None {
            exit_visual(state, vim, window);
        } else {
            vim.clear_pending_only();
        }
        return BufferKey::Consumed;
    }
    if vim.pending != VimPending::None {
        match vim.pending {
            VimPending::Find { forward, till } => {
                let VimKey::Char(ch) = key else {
                    vim.clear_pending_only();
                    return BufferKey::Consumed;
                };
                let find = VimFind { ch, forward, till };
                let after = vim.count.unwrap_or(1);
                let op_count = vim.operator_count.unwrap_or(1);
                let count = after.saturating_mul(op_count).min(editor::MAX_COUNT);
                let Some(snapshot) = snapshot_of(state) else {
                    vim.clear_pending_only();
                    return BufferKey::Consumed;
                };
                return run_find(state, vim, &snapshot, find, count, true, window);
            }
            VimPending::ReplaceChar => {
                let VimKey::Char(ch) = key else {
                    vim.clear_pending_only();
                    return BufferKey::Consumed;
                };
                let Some(snapshot) = snapshot_of(state) else {
                    vim.clear_pending_only();
                    return BufferKey::Consumed;
                };
                vim.pending = VimPending::None;
                if vim.visual != VimVisual::None {
                    replace_visual_char(state, vim, &snapshot, ch, window);
                } else {
                    replace_char_at_cursor(state, vim, &snapshot, ch, window);
                }
                return BufferKey::Consumed;
            }
            VimPending::Register => {
                let VimKey::Char(ch) = key else {
                    vim.pending = VimPending::None;
                    return BufferKey::Consumed;
                };
                match RegisterName::parse(ch) {
                    Some(name) => {
                        vim.register = Some(name);
                        vim.pending = VimPending::None;
                    }
                    None => {
                        vim.pending = VimPending::None;
                        state.set_notice(EditorNotice::Rejected(format!(
                            "{ch:?} is not a register name"
                        )));
                    }
                }
                return BufferKey::Consumed;
            }
            VimPending::Goto => {
                let VimKey::Char(ch) = key else {
                    vim.pending = VimPending::None;
                    return BufferKey::Consumed;
                };
                let Some(snapshot) = snapshot_of(state) else {
                    vim.pending = VimPending::None;
                    return BufferKey::Consumed;
                };
                return match ch {
                    'g' | 'e' | 'E' | '_' | 'j' | 'k' | '0' | '$' => {
                        let motion = match ch {
                            'g' => VimMotion::GotoFirst,
                            'e' => VimMotion::PreviousWordEnd { big: false },
                            'E' => VimMotion::PreviousWordEnd { big: true },
                            '_' => VimMotion::LastNonBlank,
                            'j' => VimMotion::Down,
                            'k' => VimMotion::Up,
                            '0' => VimMotion::LineStart,
                            _ => VimMotion::LineEnd,
                        };
                        vim.pending = VimPending::None;
                        run_motion(state, vim, &snapshot, motion, window)
                    }
                    'J' => {
                        if vim.operator.is_some() {
                            vim.clear_pending_only();
                            return BufferKey::Consumed;
                        }
                        let count = vim.count.take().unwrap_or(1);
                        vim.pending = VimPending::None;
                        join_lines(state, vim, count, true, window);
                        BufferKey::Consumed
                    }
                    '~' | 'u' | 'U' if vim.operator.is_none() => {
                        vim.operator = Some(match ch {
                            '~' => VimOperator::CaseFlip,
                            'u' => VimOperator::CaseLower,
                            _ => VimOperator::CaseUpper,
                        });
                        vim.operator_count = vim.count.take();
                        vim.pending = VimPending::None;
                        BufferKey::Consumed
                    }
                    _ => {
                        vim.clear_pending_only();
                        BufferKey::Consumed
                    }
                };
            }
            VimPending::View => {
                let VimKey::Char(ch) = key else {
                    vim.pending = VimPending::None;
                    return BufferKey::Consumed;
                };
                let Some(snapshot) = snapshot_of(state) else {
                    vim.pending = VimPending::None;
                    return BufferKey::Consumed;
                };
                let align = match ch {
                    'z' => editor::ViewAlign::Center,
                    't' => editor::ViewAlign::Top,
                    'b' => editor::ViewAlign::Bottom,
                    _ => {
                        vim.clear_pending_only();
                        return BufferKey::Consumed;
                    }
                };
                let cursor = normal_cursor(&snapshot, cursor_of(state));
                let target = editor::view_align_line(&snapshot, cursor, align, window);
                if let Some(session) = state.session.as_mut() {
                    session.presentation_mut().view_scroll = Some(target);
                }
                vim.clear_pending_only();
                return BufferKey::Consumed;
            }
            VimPending::TextObject { .. } => return step_text_object(state, vim, key, window),
            VimPending::None => {}
        }
    }
    if vim.visual != VimVisual::None {
        return step_visual(state, vim, key, window);
    }
    if vim.operator.is_some() {
        return step_operator_pending(state, vim, key, window);
    }
    step_normal(state, vim, key, window)
}

/// The VIM profile's key entry point. Every key while vim_mode is active and
/// the buffer mode is not Insert lands here.
pub(super) fn vim_buffer_key(
    state: &mut EditorState,
    key: KeyEvent,
    visible_lines: usize,
) -> BufferKey {
    if !state.is_open() {
        return BufferKey::Unhandled;
    }
    let Some(classified) = classify_key(key) else {
        return BufferKey::Unhandled;
    };
    let window = window_of(
        state,
        if visible_lines > 0 {
            visible_lines
        } else {
            NOMINAL_VISIBLE_LINES
        },
    );
    let mut vim = state.vim;
    let result = step_key(state, &mut vim, classified, window);
    state.vim = vim;
    result
}
