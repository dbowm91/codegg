use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use std::cell::{Ref, RefCell};
use std::sync::Arc;

use super::super::composer_claims::ComposerFit;
use super::super::composer_geometry::VisualLayout;
use super::super::render_cost;
use super::super::theme::Theme;
use super::super::wrap::{wrap_styled_spans_by_word_rows, WrappedRow};

/// How the composer draws its caret: `Block` in Normal mode, `None` when the
/// terminal positions its own cursor or the composer is unfocused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComposerCursor {
    /// The widget paints no caret.
    #[default]
    None,
    /// The widget paints a solid block at the caret.
    Block,
}

/// The composer's **surface-local** mode: Insert, Normal, or Select. The app's
/// `InputMode` is two-valued; Select belongs to the surface holding the
/// keyboard and makes movement grow a selection instead of dropping it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComposerMode {
    /// Typing; a movement behaves as before and an edit replaces the selection.
    Insert,
    /// Movement drops the held selection; word motions `e`/`b` select a word.
    #[default]
    Normal,
    /// Movement grows the held selection.
    Select,
}

/// Kind of movement; only edge-landing word motions `e` and `b` select a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComposerMotion {
    /// Plain movement: character, visual row, start or end.
    Plain,
    /// A word movement: `e` (the word's end) or `b` (the word's start).
    Word,
}

pub struct PromptWidget {
    /// The text model (buffer, caret, selection, undo); the widget owns only presentation.
    buffer: super::super::composer_text::ComposerText,
    /// Caret style set from derived keyboard ownership, never a stored focus flag.
    pub cursor_style: ComposerCursor,
    /// Surface-local mode; the app pushes Insert/Normal, Select is the composer's own.
    mode: ComposerMode,
    pub theme: Arc<Theme>,
    pub prefix: Span<'static>,
    pub mode_indicator: Line<'static>,
    pub placeholder: String,
    /// Vertical scroll in visual rows of the wrapped text.
    pub scroll: usize,
    /// Horizontal scroll for a character wider than the box; usually zero.
    pub horizontal_scroll: usize,
    /// Width the composer wraps at; zero means no wrap.
    pub wrap_width: u16,
    /// Cached fit from the last layout pass; `Unknown` until measured.
    fit: ComposerFit,
    pub command_mode: bool,
    pub waiting: bool,
    pub char_count: Option<usize>,
    /// Wrapped layout cache keyed on buffer revision and width.
    layout_cache: RefCell<Option<ComposerLayoutCache>>,
}

/// The composer's wrapped layout, and the key it was built for.
struct ComposerLayoutCache {
    /// The buffer revision the rows were wrapped from.
    revision: u64,
    /// The width the rows were wrapped at.
    width: u16,
    /// The wrapped rows.
    rows: Vec<WrappedRow>,
    /// The visual layout the rows describe.
    layout: VisualLayout,
}

impl PromptWidget {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self {
            buffer: super::super::composer_text::ComposerText::new(),
            cursor_style: ComposerCursor::None,
            mode: ComposerMode::default(),
            theme,
            prefix: Span::raw("❯ "),
            mode_indicator: Line::default(),
            placeholder: "Ask anything…".to_string(),
            scroll: 0,
            horizontal_scroll: 0,
            wrap_width: 0,
            fit: ComposerFit::Unknown,
            command_mode: false,
            waiting: false,
            char_count: None,
            layout_cache: RefCell::new(None),
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn set_prefix(&mut self, prefix: Span<'static>) {
        self.prefix = prefix;
    }

    /// Set the mode row indicator; takes a whole `Line` because send targets style differently.
    pub fn set_mode_indicator(&mut self, indicator: Line<'static>) {
        self.mode_indicator = indicator;
    }

    pub fn set_placeholder(&mut self, placeholder: String) {
        self.placeholder = placeholder;
    }

    /// Set the wrap width from the pane width; zero means no wrap.
    pub fn set_wrap_width(&mut self, width: u16) {
        self.wrap_width = width;
    }

    pub fn set_command_mode(&mut self, command_mode: bool) {
        self.command_mode = command_mode;
    }

    pub fn set_waiting(&mut self, waiting: bool) {
        self.waiting = waiting;
    }

    pub fn set_char_count(&mut self, count: Option<usize>) {
        self.char_count = count;
    }

    /// Set how the composer draws its caret.
    pub fn set_cursor_style(&mut self, style: ComposerCursor) {
        self.cursor_style = style;
    }

    /// The composer's mode, as the badge reads it.
    pub fn mode(&self) -> ComposerMode {
        self.mode
    }

    /// Whether the composer is in select mode, the half of the mode the app has no word for.
    pub fn is_selecting(&self) -> bool {
        self.mode == ComposerMode::Select
    }

    /// Push the app's Insert/Normal mode; the composer's select mode survives
    /// unless Insert ends it.
    pub fn set_app_mode(&mut self, mode: crate::input::InputMode) {
        use crate::input::InputMode;
        match mode {
            InputMode::Insert => self.mode = ComposerMode::Insert,
            InputMode::Normal => {
                if self.mode != ComposerMode::Select {
                    self.mode = ComposerMode::Normal;
                }
            }
        }
    }

    /// Leave select mode and drop the selection; a composer that was not
    /// selecting keeps its selection.
    pub fn leave_select_mode(&mut self) {
        if self.mode == ComposerMode::Select {
            self.mode = ComposerMode::Normal;
            self.buffer.clear_selection();
        }
    }

    /// End select mode; an edit destroys the selection and the mode with it.
    fn end_select_mode(&mut self) {
        if self.mode == ComposerMode::Select {
            self.mode = ComposerMode::Normal;
        }
    }

    pub fn get_text(&self) -> String {
        self.buffer.text().to_string()
    }

    /// The composer's text, borrowed without cloning.
    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn set_text(&mut self, text: String) {
        self.buffer.set_text(text);
        self.horizontal_scroll = 0;
        // Replacing text ends the stale selection and its select mode.
        self.end_select_mode();
    }

    pub fn set_cursor(&mut self, pos: usize) {
        self.buffer.set_caret(pos);
    }

    /// Place the caret at a display column on a visual row (or logical line
    /// when not wrapping), converting cells to a byte offset.
    pub fn set_cursor_at_column(&mut self, row: usize, column: usize) {
        if self.wrap_width == 0 {
            self.set_cursor_at_logical_column(row, column);
            return;
        }
        let byte = {
            let layout = self.layout_at(self.wrap_width);
            let cells = layout.row_cells(row);
            match cells.iter().find(|cell| cell.column == column) {
                Some(cell) => cell.byte_start,
                // Past the row's last cell: the insertion point at the row's end.
                None => match cells.last() {
                    Some(cell) => cell.byte_end,
                    // An empty row — a blank line — starts at its own offset.
                    None => layout
                        .row_source_start(row)
                        .unwrap_or_else(|| self.buffer.text().len()),
                },
            }
        };
        self.buffer.set_caret(byte);
    }

    /// Place the cursor at a display column on a logical line of the buffer.
    fn set_cursor_at_logical_column(&mut self, line_index: usize, column: usize) {
        let text = self.buffer.text();
        let mut line_start = 0;
        for (current_line, line) in text.split('\n').enumerate() {
            if current_line == line_index {
                let mut display_column: usize = 0;
                for (byte_offset, ch) in line.char_indices() {
                    let width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                    if column < display_column.saturating_add(width) {
                        self.buffer.set_caret(line_start + byte_offset);
                        return;
                    }
                    display_column = display_column.saturating_add(width);
                }
                self.buffer.set_caret(line_start + line.len());
                return;
            }
            line_start += line.len() + 1;
        }
        self.buffer.set_caret(text.len());
    }

    pub fn cursor_pos(&self) -> usize {
        self.buffer.caret()
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.scroll = 0;
        self.horizontal_scroll = 0;
        self.end_select_mode();
    }

    pub fn insert_char(&mut self, c: char) {
        let mut encoded = [0u8; 4];
        let text = c.encode_utf8(&mut encoded);
        self.buffer.insert(text);
        self.end_select_mode();
    }

    pub fn insert_newline(&mut self) {
        self.buffer.insert_newline();
        self.end_select_mode();
    }

    /// Move the caret after the character it sits on, for insert-after.
    pub fn insert_after(&mut self) {
        self.buffer.insert_after();
        self.end_select_mode();
    }

    /// Open an empty line below the caret's line.
    pub fn open_line_below(&mut self) {
        self.buffer.open_line_below();
        self.end_select_mode();
    }

    /// The composer's line count — an empty buffer is one line.
    pub fn line_count(&self) -> usize {
        self.buffer.line_count()
    }

    /// Undo the newest edit. Returns whether anything was undone.
    pub fn undo(&mut self) -> bool {
        let undone = self.buffer.undo();
        self.end_select_mode();
        undone
    }

    /// Redo the newest undone edit. Returns whether anything was redone.
    pub fn redo(&mut self) -> bool {
        let redone = self.buffer.redo();
        self.end_select_mode();
        redone
    }

    pub fn backspace(&mut self) {
        self.buffer.backspace();
        self.end_select_mode();
    }

    pub fn delete(&mut self) {
        self.buffer.delete_forward();
        self.end_select_mode();
    }

    pub fn cursor_left(&mut self) {
        let target = self.buffer.left_target();
        self.apply_motion(target, ComposerMotion::Plain);
    }

    pub fn cursor_right(&mut self) {
        let target = self.buffer.right_target();
        self.apply_motion(target, ComposerMotion::Plain);
    }

    pub fn cursor_home(&mut self) {
        self.apply_motion(0, ComposerMotion::Plain);
    }

    pub fn cursor_end(&mut self) {
        let target = self.buffer.text().len();
        self.apply_motion(target, ComposerMotion::Plain);
    }

    /// Move to the next word's start; `w` positions only and selects nothing.
    pub fn cursor_word_forward(&mut self) {
        let target = self.buffer.word_forward();
        self.apply_motion(target, ComposerMotion::Plain);
    }

    /// Move to the previous word's start; `b` selects that word.
    pub fn cursor_word_backward(&mut self) {
        let target = self.buffer.word_backward();
        self.apply_motion(target, ComposerMotion::Word);
    }

    /// Move to the current word's end; `e` selects that word.
    pub fn cursor_word_end(&mut self) {
        let target = self.buffer.word_end();
        self.apply_motion(target, ComposerMotion::Word);
    }

    /// Move the caret one line down.
    pub fn cursor_line_down(&mut self) {
        self.buffer.move_line_down();
    }

    /// Move the caret one line up.
    pub fn cursor_line_up(&mut self) {
        self.buffer.move_line_up();
    }

    /// Move the caret one visual row down; a clamped motion still clears a selection.
    pub fn cursor_visual_row_down(&mut self) {
        let target = self
            .visual_row_target(1)
            .unwrap_or_else(|| self.buffer.caret());
        self.apply_motion(target, ComposerMotion::Plain);
    }

    /// Move the caret one **visual row** up.
    pub fn cursor_visual_row_up(&mut self) {
        let target = self
            .visual_row_target(-1)
            .unwrap_or_else(|| self.buffer.caret());
        self.apply_motion(target, ComposerMotion::Plain);
    }

    /// Apply a deliberate movement's mode-dependent rule: Insert moves plainly;
    /// Select arms or grows a selection; Normal drops it, and edge word motions
    /// select the word.
    fn apply_motion(&mut self, target: usize, motion: ComposerMotion) {
        if self.mode == ComposerMode::Insert {
            // Insert mode: plain movement.
            self.buffer.move_caret(target);
            return;
        }
        let word = match motion {
            ComposerMotion::Word => {
                super::super::composer_text::selected_word_bounds(self.buffer.text(), target)
            }
            ComposerMotion::Plain => None,
        };
        if self.mode == ComposerMode::Select {
            // Select mode: the selection follows the caret.
            if !self.buffer.is_selected() {
                // Nothing held: arm at the caret, or at the word for a word motion.
                match word {
                    Some((start, last)) => {
                        self.buffer.select_char_range(start, last);
                        self.buffer.set_caret(target);
                        return;
                    }
                    None => self.buffer.select_char(),
                }
            }
            self.buffer.move_caret(target);
            return;
        }
        // Normal mode: drop selection, then let edge word motions select.
        self.buffer.clear_selection();
        match word {
            Some((start, last)) => {
                self.buffer.select_char_range(start, last);
                self.buffer.set_caret(target);
            }
            None => self.buffer.move_caret(target),
        }
    }

    /// Byte target after a visual-row move, or `None` when already at the edge.
    fn visual_row_target(&self, delta: isize) -> Option<usize> {
        if self.wrap_width == 0 {
            // No wrap: a row is a line of the buffer.
            let text = self.buffer.text();
            let caret = self.buffer.caret();
            let target = if delta.is_negative() {
                super::super::text_geometry::move_vertical(text, caret, -1, None)
            } else {
                super::super::text_geometry::move_vertical(text, caret, 1, None)
            };
            return Some(target);
        }
        let byte = {
            let layout = self.layout_at(self.wrap_width);
            let position = layout.caret_position(self.buffer.caret())?;
            let last_row = layout.row_count().saturating_sub(1);
            let target = if delta.is_negative() {
                position.row.saturating_sub(delta.unsigned_abs())
            } else {
                position.row.saturating_add(delta as usize).min(last_row)
            };
            if target == position.row {
                // Clamped at the first or last visual row.
                return None;
            }
            byte_at_visual(&layout, target, position.column)
        };
        Some(byte)
    }

    /// Page down; window and caret move together.
    pub fn page_down(&mut self) {
        self.page(1);
    }

    /// Page the composer up by one page of visual rows.
    pub fn page_up(&mut self) {
        self.page(-1);
    }

    /// `v` toggles select mode; armed at the caret and leaving drops the selection.
    pub fn toggle_select_chars(&mut self) {
        if self.mode == ComposerMode::Select {
            // Leaving the mode drops the selection — the editor's rule.
            self.mode = ComposerMode::Normal;
            self.buffer.clear_selection();
            return;
        }
        self.mode = ComposerMode::Select;
        self.buffer.select_char();
    }

    /// Select the caret's line, or extend the held line selection by one line.
    pub fn select_line(&mut self) {
        self.buffer.select_line();
    }

    /// Delete the held selection; returns whether anything was deleted.
    pub fn delete_selection(&mut self) -> bool {
        let deleted = self.buffer.delete_selection();
        // The deletion ends the selection and its select mode.
        self.end_select_mode();
        deleted
    }

    /// The held selection's byte range, shared by delete and render.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.buffer.selection_range()
    }

    /// The text the held selection covers, if there is one.
    pub fn selected_text(&self) -> Option<String> {
        self.buffer.selected_text()
    }

    pub fn paste(&mut self, text: String) {
        self.buffer.insert(&text);
        self.end_select_mode();
    }

    /// Logical line count, unaffected by wrapping.
    pub fn num_lines(&self) -> usize {
        self.buffer.text().split('\n').count()
    }

    /// The caret's **logical** line.
    pub fn cursor_line(&self) -> usize {
        self.buffer.caret_line()
    }

    /// The number of marker rows the composer draws below its text.
    fn marker_rows(&self) -> usize {
        let mut rows = 0;
        if self.char_count.unwrap_or(self.buffer.text().len()) > 500 {
            rows += 1;
        }
        if self.buffer.text().contains('\n') {
            rows += 1;
        }
        rows
    }

    /// Internal split into text-window height and marker rows; a short box
    /// keeps text and drops markers.
    fn box_split(&self, height: u16) -> (u16, u16) {
        let markers = self.marker_rows() as u16;
        let text = height.saturating_sub(1 + markers);
        if text == 0 && height > 1 {
            return (height - 1, 0);
        }
        (text, markers)
    }

    /// The number of text rows visible in a box `height` rows tall.
    pub fn visible_text_rows(&self, height: u16) -> usize {
        self.box_split(height).0 as usize
    }

    /// Cached fit measured by the last layout pass.
    pub fn content_fit(&self) -> ComposerFit {
        self.fit
    }

    /// Whether content spans more than one rendered row; unmeasured counts as false.
    pub fn is_multiline(&self) -> bool {
        self.fit.is_multiline()
    }

    /// Height needed: mode row + wrapped text + markers, capped at ten rows and
    /// by the pane budget.
    pub fn needed_height(&self, max_height: u16, width: u16) -> u16 {
        const MIN_HEIGHT: u16 = 3;
        const MAX_HEIGHT: u16 = 10;
        let marker_rows = self.marker_rows() as u16;
        let text_rows = self.layout_at(width).row_count() as u16;
        let text_budget = MAX_HEIGHT.saturating_sub(1 + marker_rows);
        let total = 1 + text_rows.min(text_budget) + marker_rows;
        total.clamp(MIN_HEIGHT, max_height.max(MIN_HEIGHT))
    }

    /// Clamp the scroll to the content the window can show.
    pub fn clamp_scroll(&mut self, visible_rows: usize, width: u16) {
        let total = self.layout_at(width).row_count();
        if total <= visible_rows {
            self.scroll = 0;
        } else {
            self.scroll = self.scroll.min(total - visible_rows);
        }
    }

    pub fn scroll_up(&mut self) {
        if self.scroll > 0 {
            self.scroll -= 1;
        }
    }

    pub fn scroll_down(&mut self) {
        self.scroll += 1;
    }

    /// Keep the caret's visual row inside the window, measuring and caching
    /// the fit and wrap width.
    pub fn ensure_cursor_visible_with_width(&mut self, visible_rows: usize, width: u16) {
        // Read layout in one scope, then adjust self.
        let (total, caret, caret_row, caret_row_width) = {
            let layout = self.layout_at(width);
            let total = layout.row_count();
            let caret = layout.caret_position(self.buffer.caret());
            let caret_row = caret.map(|position| position.row).unwrap_or(0);
            let caret_row_width = layout.row_width(caret_row);
            (total, caret, caret_row, caret_row_width)
        };
        self.wrap_width = width;
        // Measure fit once: wrapped rows against visible text rows.
        self.fit = ComposerFit::Measured {
            row_count: total,
            visible_rows,
        };
        if total <= visible_rows {
            self.scroll = 0;
        } else {
            let max_scroll = total - visible_rows;
            if caret_row < self.scroll {
                self.scroll = caret_row;
            } else if caret_row >= self.scroll + visible_rows {
                self.scroll = caret_row.saturating_sub(visible_rows.saturating_sub(1));
            }
            self.scroll = self.scroll.min(max_scroll);
        }

        // Only possible overflow is a single character wider than the whole row.
        let visible_width = width as usize;
        let column = caret.map(|position| position.column).unwrap_or(0);
        if visible_width > 0 && caret_row_width > visible_width {
            if column < self.horizontal_scroll {
                self.horizontal_scroll = column;
            } else if column >= self.horizontal_scroll.saturating_add(visible_width) {
                self.horizontal_scroll = column.saturating_sub(visible_width.saturating_sub(1));
            }
        } else {
            self.horizontal_scroll = 0;
        }
    }

    /// Caret cell inside `area`, or `None` when offscreen; shared by the
    /// painted block and the terminal cursor.
    pub fn caret_cell(&self, area: Rect) -> Option<(u16, u16)> {
        if area.width == 0 || area.height == 0 {
            return None;
        }
        let layout = self.layout_at(area.width);
        self.caret_cell_in(area, &layout)
    }

    /// Caret cell from an existing layout, avoiding a second wrap.
    fn caret_cell_in(&self, area: Rect, layout: &VisualLayout) -> Option<(u16, u16)> {
        if area.width == 0 || area.height == 0 {
            return None;
        }
        let (text_height, _) = self.box_split(area.height);
        let scroll = self.effective_scroll(layout, text_height as usize);
        let position = layout.caret_position(self.buffer.caret())?;
        if position.row < scroll {
            // The caret's row is above the visible window.
            return None;
        }
        let visible_row = position.row - scroll;
        if visible_row >= text_height as usize {
            return None;
        }
        let cursor_y = area
            .y
            .checked_add(1)?
            .checked_add(u16::try_from(visible_row).ok()?)?;
        if cursor_y >= area.bottom() {
            return None;
        }
        let col = position.column.saturating_sub(self.horizontal_scroll);
        let col = col.min(area.width.saturating_sub(1) as usize);
        let cursor_x = area.x.checked_add(u16::try_from(col).ok()?)?;
        if cursor_x >= area.right() {
            return None;
        }
        Some((cursor_x, cursor_y))
    }

    /// Whether the composer paints a solid block at the caret.
    pub fn paints_block_cursor(&self) -> bool {
        self.cursor_style == ComposerCursor::Block
    }

    /// Wrap the composer text into rows for the cache.
    fn wrapped_rows(&self, width: u16) -> Vec<WrappedRow> {
        render_cost::count_composer_wrap();
        wrap_styled_spans_by_word_rows(&[Span::raw(self.buffer.text().to_string())], width)
    }

    /// Visual layout at `width`, cached by revision and width.
    fn layout_at(&self, width: u16) -> Ref<'_, VisualLayout> {
        let revision = self.buffer.revision();
        let stale = match self.layout_cache.borrow().as_ref() {
            Some(cache) => cache.revision != revision || cache.width != width,
            None => true,
        };
        if stale {
            let text = self.buffer.text().to_string();
            let rows = self.wrapped_rows(width);
            let layout = VisualLayout::new(&text, &rows);
            *self.layout_cache.borrow_mut() = Some(ComposerLayoutCache {
                revision,
                width,
                rows,
                layout,
            });
        }
        Ref::map(self.layout_cache.borrow(), |cache| {
            &cache
                .as_ref()
                .expect("the layout cache is filled before it is read")
                .layout
        })
    }

    /// Wrapped rows at `width`, sharing the layout cache.
    fn rows_at(&self, width: u16) -> Ref<'_, Vec<WrappedRow>> {
        // Fill layout first so rows and layout share the cache entry.
        let _ = self.layout_at(width);
        Ref::map(self.layout_cache.borrow(), |cache| {
            &cache
                .as_ref()
                .expect("the layout cache is filled before it is read")
                .rows
        })
    }

    /// Move by visual rows, preserving the desired column where the target row
    /// allows; a non-wrapping composer uses logical lines.
    fn move_visual_row(&mut self, delta: isize) {
        if let Some(target) = self.visual_row_target(delta) {
            self.apply_motion(target, ComposerMotion::Plain);
        }
    }

    /// Page by visual rows, moving window and caret together.
    fn page(&mut self, direction: isize) {
        let Some(page) = self.page_size() else {
            // No measurement, no page.
            return;
        };
        if direction.is_negative() {
            self.scroll = self.scroll.saturating_sub(page);
            self.move_visual_row(-(page as isize));
        } else {
            self.scroll = self.scroll.saturating_add(page);
            self.move_visual_row(page as isize);
        }
        if let ComposerFit::Measured { visible_rows, .. } = self.fit {
            self.clamp_scroll(visible_rows, self.wrap_width);
        }
    }

    /// Page size: visible height minus two, floor one.
    fn page_size(&self) -> Option<usize> {
        match self.fit {
            ComposerFit::Measured { visible_rows, .. } => {
                Some(visible_rows.saturating_sub(2).max(1))
            }
            ComposerFit::Unknown => None,
        }
    }

    /// Requested scroll clamped so the window shows content.
    fn effective_scroll(&self, layout: &VisualLayout, text_height: usize) -> usize {
        let max_scroll = layout.row_count().saturating_sub(text_height);
        self.scroll.min(max_scroll)
    }

    /// Spans of one wrapped row with the selection painted as a background,
    /// preserving the source byte range.
    fn row_line(&self, row: &WrappedRow, selection: Option<(usize, usize)>) -> Line<'static> {
        let base = Style::default().fg(self.theme.foreground);
        let selected = Style::default()
            .fg(self.theme.selection_text)
            .bg(self.theme.selection);
        let mut spans: Vec<Span<'static>> = Vec::new();
        for slice in &row.slices {
            let Some((sel_start, sel_end)) = selection else {
                spans.push(Span::styled(slice.text.clone(), base));
                continue;
            };
            let lo = sel_start.max(slice.source_start);
            let hi = sel_end.min(slice.source_end);
            if lo >= hi {
                spans.push(Span::styled(slice.text.clone(), base));
                continue;
            }
            // A collapsed whitespace run is shorter than its source; paint it whole.
            if slice.text.len() != slice.source_end - slice.source_start {
                spans.push(Span::styled(slice.text.clone(), selected));
                continue;
            }
            let lo = lo - slice.source_start;
            let hi = hi - slice.source_start;
            if lo > 0 {
                spans.push(Span::styled(slice.text[..lo].to_string(), base));
            }
            spans.push(Span::styled(slice.text[lo..hi].to_string(), selected));
            if hi < slice.text.len() {
                spans.push(Span::styled(slice.text[hi..].to_string(), base));
            }
        }
        Line::from(spans)
    }
}

/// Byte at a visual row and column: the cell's first byte, or the row end
/// (or row offset) past the end.
fn byte_at_visual(layout: &VisualLayout, row: usize, column: usize) -> usize {
    let cells = layout.row_cells(row);
    if let Some(cell) = cells.iter().find(|cell| cell.column == column) {
        return cell.byte_start;
    }
    // A column inside a wide character is that character's cell.
    if let Some(cell) = cells
        .iter()
        .find(|cell| cell.column <= column && column < cell.column + cell.width)
    {
        return cell.byte_start;
    }
    match cells.last() {
        Some(cell) => cell.byte_end,
        None => layout.row_source_start(row).unwrap_or(0),
    }
}

impl Default for PromptWidget {
    fn default() -> Self {
        Self::new(Arc::new(Theme::dark()))
    }
}

impl Widget for &PromptWidget {
    fn render(self, area: Rect, buf: &mut ratatui::prelude::Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let (text_height, marker_height) = self.box_split(area.height);

        // Mode row: badge and prompt marker, never scrolled away.
        let prefix_text = if self.command_mode {
            "[cmd] ".to_string()
        } else if self.waiting {
            "[...] ".to_string()
        } else {
            String::new()
        };
        let mode_row = Line::from(
            std::iter::once(Span::styled(
                prefix_text,
                Style::default().fg(self.theme.primary),
            ))
            .chain(self.mode_indicator.spans.iter().cloned())
            .chain(std::iter::once(Span::styled(
                self.prefix.content.to_string(),
                Style::default().fg(self.theme.primary),
            )))
            .collect::<Vec<_>>(),
        );
        Paragraph::new(mode_row).render(
            Rect {
                x: area.x,
                y: area.y,
                width: area.width,
                height: 1,
            },
            buf,
        );

        // Text window: wrapped rows from the cache, laid out once for rows and caret.
        let layout = self.layout_at(area.width);
        let rows = self.rows_at(area.width);
        if text_height > 0 {
            let scroll = self.effective_scroll(&layout, text_height as usize);
            // Empty composer uses placeholder and has no selection.
            let selection = if self.buffer.text().is_empty() {
                None
            } else {
                self.buffer.selection_range()
            };
            let text_lines: Vec<Line> = if self.buffer.text().is_empty() {
                vec![Line::from(Span::styled(
                    self.placeholder.clone(),
                    Style::default().fg(self.theme.foreground),
                ))]
            } else {
                rows.iter()
                    .skip(scroll)
                    .take(text_height as usize)
                    .map(|row| self.row_line(row, selection))
                    .collect()
            };
            Paragraph::new(text_lines)
                .scroll((0, self.horizontal_scroll.min(u16::MAX as usize) as u16))
                .render(
                    Rect {
                        x: area.x,
                        y: area.y.saturating_add(1),
                        width: area.width,
                        height: text_height,
                    },
                    buf,
                );
        }

        // Marker rows stay at the bottom while text scrolls.
        if marker_height > 0 {
            let mut marker_lines: Vec<Line> = Vec::new();
            let char_count_to_show = self.char_count.unwrap_or(self.buffer.text().len());
            if char_count_to_show > 500 {
                marker_lines.push(Line::from(Span::styled(
                    format!("  [{char_count_to_show} chars]"),
                    Style::default().fg(self.theme.muted),
                )));
            }
            if self.buffer.text().contains('\n') {
                marker_lines.push(Line::from(Span::styled(
                    "  (multiline)",
                    Style::default().fg(self.theme.muted),
                )));
            }
            Paragraph::new(marker_lines).render(
                Rect {
                    x: area.x,
                    y: area
                        .y
                        .saturating_add(area.height.saturating_sub(marker_height)),
                    width: area.width,
                    height: marker_height,
                },
                buf,
            );
        }

        // Solid block is the Normal-mode caret; Insert uses the terminal cursor,
        // and the block carries no `REVERSED` modifier.
        if self.paints_block_cursor() {
            if let Some((cursor_x, cursor_y)) = self.caret_cell_in(area, &layout) {
                if let Some(cell) = buf.cell_mut((cursor_x, cursor_y)) {
                    cell.set_style(
                        Style::default()
                            .fg(self.theme.background)
                            .bg(self.theme.primary),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::style::{Color, Modifier};

    /// Render the composer into a buffer; row 0 is the mode/prefix row.
    fn render(widget: &PromptWidget, width: u16, height: u16) -> Buffer {
        let area = Rect::new(0, 0, width, height);
        let mut buffer = Buffer::empty(area);
        widget.render(area, &mut buffer);
        buffer
    }

    fn composer(text: &str) -> PromptWidget {
        let mut widget = PromptWidget::new(Arc::new(Theme::dark()));
        widget.set_text(text.to_string());
        widget
    }

    /// The drawn text of one row, without its trailing blanks.
    fn row_text(buffer: &Buffer, width: u16, row: u16) -> String {
        (0..width)
            .map(|column| buffer[(column, row)].symbol().to_string())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    /// An unselected composer renders text in the theme foreground with no background.
    #[test]
    fn an_unselected_composer_renders_as_before() {
        let widget = composer("hello");
        let buffer = render(&widget, 20, 4);

        let cell = &buffer[(0, 1)];
        assert_eq!(cell.symbol(), "h");
        assert_eq!(cell.fg, widget.theme.foreground);
        assert_eq!(cell.bg, Color::Reset, "no selection, no background");
    }

    /// A held selection is painted with the theme's selection colours.
    #[test]
    fn a_selected_range_is_painted_with_the_selection_colours() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.toggle_select_chars();
        widget.cursor_right();

        let buffer = render(&widget, 20, 4);

        for column in 0..2 {
            let cell = &buffer[(column, 1)];
            assert_eq!(cell.bg, widget.theme.selection, "column {column}");
            assert_eq!(cell.fg, widget.theme.selection_text, "column {column}");
        }
        let cell = &buffer[(2, 1)];
        assert_eq!(cell.symbol(), "l");
        assert_eq!(cell.bg, Color::Reset, "the text after the selection");
        assert_eq!(cell.fg, widget.theme.foreground);
    }

    /// A selection that spans a newline is painted on both lines.
    #[test]
    fn a_selection_spanning_a_newline_is_painted_on_both_lines() {
        let mut widget = composer("one\ntwo");
        widget.set_cursor(2);
        widget.toggle_select_chars();
        widget.cursor_right();
        widget.cursor_right();

        let buffer = render(&widget, 20, 4);

        assert_eq!(
            buffer[(2, 1)].bg,
            widget.theme.selection,
            "the first line's tail is selected"
        );
        assert_eq!(
            buffer[(0, 2)].bg,
            widget.theme.selection,
            "the second line's head is selected"
        );
    }

    /// An empty composer has no selection and renders the placeholder in muted colour.
    #[test]
    fn the_placeholder_path_is_unaffected() {
        let widget = PromptWidget::new(Arc::new(Theme::dark()));
        let buffer = render(&widget, 30, 4);

        assert_eq!(buffer[(0, 1)].symbol(), "A");
        assert_eq!(buffer[(0, 1)].bg, Color::Reset);
    }

    /// The selection's range is the same one the delete verb removes.
    #[test]
    fn the_widget_reports_the_selection_the_delete_verb_removes() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.toggle_select_chars();
        widget.cursor_right();

        assert_eq!(widget.selection_range(), Some((0, 2)));
        assert_eq!(widget.selected_text().as_deref(), Some("he"));
        assert!(widget.delete_selection());
        assert_eq!(widget.get_text(), "llo world");
    }

    /// A paste inserts the given text at the caret; clipboard I/O is outside this unit.
    #[test]
    fn a_paste_inserts_the_text_at_the_caret() {
        let mut widget = composer("hello");
        widget.set_cursor(5);
        widget.paste(" world".to_string());
        assert_eq!(widget.get_text(), "hello world");
        assert_eq!(widget.cursor_pos(), 11, "the caret follows the paste");
    }

    /// Box height is mode row + wrapped text rows + marker rows.
    #[test]
    fn one_row_of_text_is_one_row_of_the_box() {
        let widget = composer("hello");
        assert_eq!(widget.layout_at(80).row_count(), 1);
        assert_eq!(widget.needed_height(20, 80), 3);

        let widget = composer("hello\nworld");
        assert_eq!(widget.layout_at(80).row_count(), 2);
        assert_eq!(widget.needed_height(20, 80), 4);
    }

    /// The ten-row cap includes mode, text, and marker rows.
    #[test]
    fn the_marker_rows_are_inside_the_ten_row_cap() {
        let mut widget = composer("a\nb\nc\nd\ne\nf\ng");
        widget.set_char_count(Some(1000));
        assert_eq!(widget.marker_rows(), 2);
        assert_eq!(widget.needed_height(20, 80), 10);
        widget.set_char_count(None);
        assert_eq!(widget.marker_rows(), 1);
        assert_eq!(widget.needed_height(20, 80), 9);
    }

    /// The pane budget wins over the ten-row cap.
    #[test]
    fn the_pane_budget_wins_over_the_cap() {
        let widget = composer(&"x".repeat(200));
        assert_eq!(widget.needed_height(10, 10), 10);
        assert_eq!(widget.needed_height(6, 10), 6);
    }

    /// The composer wraps at word boundaries.
    #[test]
    fn a_word_that_does_not_fit_moves_to_the_next_row_whole() {
        let widget = composer("alpha beta gamma");
        let buffer = render(&widget, 11, 4);
        assert_eq!(row_text(&buffer, 11, 1), "alpha beta");
        assert_eq!(row_text(&buffer, 11, 2), "gamma");
    }

    /// A token wider than the row is hard-broken without losing characters.
    #[test]
    fn a_token_wider_than_the_row_is_hard_broken() {
        let widget = composer("abcdefghij");
        let buffer = render(&widget, 4, 4);
        assert_eq!(row_text(&buffer, 4, 1), "abcd");
        assert_eq!(row_text(&buffer, 4, 2), "efgh");
        assert_eq!(row_text(&buffer, 4, 3), "ij");
    }

    /// The caret's cell follows its byte in the wrapped layout.
    #[test]
    fn the_caret_cell_is_the_cell_of_its_byte() {
        for text in [
            "hello world",
            "one\ntwo three",
            "a longer prompt than the row",
        ] {
            for width in [6u16, 10, 20] {
                let mut widget = composer(text);
                let area = Rect::new(0, 0, width, 12);
                for byte in 0..=text.len() {
                    widget.set_cursor(byte);
                    let caret = widget.cursor_pos();
                    let layout = widget.layout_at(width);
                    let position = layout.caret_position(caret).expect("the caret has a cell");
                    let expected = Some((
                        position.column.min(width as usize - 1) as u16,
                        1 + position.row as u16,
                    ));
                    assert_eq!(
                        widget.caret_cell(area),
                        expected,
                        "text {text:?} at width {width}, byte {byte}"
                    );
                }
            }
        }
    }

    /// The Normal-mode block uses the theme's colours with no `REVERSED` modifier.
    #[test]
    fn the_composer_paints_a_block_in_normal_mode() {
        let mut widget = composer("hello");
        widget.set_cursor_style(ComposerCursor::Block);

        let buffer = render(&widget, 20, 4);

        let cell = &buffer[(5, 1)];
        assert_eq!(cell.symbol(), " ", "the block is on a blank cell");
        assert_eq!(cell.bg, widget.theme.primary, "the block's background");
        assert_eq!(cell.fg, widget.theme.background, "the block's foreground");
        assert!(
            !cell.modifier.contains(Modifier::REVERSED),
            "the block carries no REVERSED modifier: it would swap the colours"
        );
    }

    /// A space moves the caret one column even though the wrap drops it.
    #[test]
    fn the_caret_cell_moves_one_column_when_a_space_is_typed() {
        let mut widget = composer("hello");
        let area = Rect::new(0, 0, 20, 4);
        let before = widget.caret_cell(area).expect("the caret has a cell");

        widget.insert_char(' ');

        let after = widget.caret_cell(area).expect("the caret has a cell");
        assert_eq!(widget.get_text(), "hello ", "the space was typed");
        assert_eq!(after.0, before.0 + 1, "the caret moved one column right");
        assert_eq!(after.1, before.1, "the caret stayed on its row");
    }

    /// A text long enough to wrap onto more rows than a small box shows.
    fn long_text(words: usize) -> String {
        (0..words).map(|index| format!("w{index:02} ")).collect()
    }

    /// The fit is unknown until measured; an unmeasured composer is not multiline.
    #[test]
    fn the_fit_is_unknown_until_the_layout_measures_it() {
        let widget = composer("alpha beta gamma");

        assert_eq!(
            widget.content_fit(),
            ComposerFit::Unknown,
            "an unlaid-out composer has no measurement"
        );
        assert!(
            !widget.is_multiline(),
            "an unmeasured composer is not multiline"
        );
    }

    /// Content wrapping to exactly the box height is multiline; the rule is more than one row.
    #[test]
    fn a_composer_whose_content_wraps_to_exactly_the_box_height_is_multiline() {
        let mut widget = composer(&long_text(24));
        widget.set_wrap_width(10);
        let rows = widget.layout_at(10).row_count();
        assert!(rows > 1, "the text must wrap onto more than one row");

        widget.ensure_cursor_visible_with_width(rows, 10);

        assert!(
            widget.is_multiline(),
            "{rows} rows in a {rows}-row box spans more than one row"
        );
        assert_eq!(
            widget.content_fit(),
            ComposerFit::Measured {
                row_count: rows,
                visible_rows: rows,
            },
            "the fit still records that the content fits its box"
        );
    }

    /// One row more than the box shows is multiline too.
    #[test]
    fn a_composer_whose_content_overflows_its_box_is_multiline() {
        let mut widget = composer(&long_text(24));
        widget.set_wrap_width(10);
        let rows = widget.layout_at(10).row_count();

        widget.ensure_cursor_visible_with_width(rows - 1, 10);

        assert!(
            widget.is_multiline(),
            "{rows} rows in a {}-row box spans more than one row",
            rows - 1
        );
    }

    /// `j` moves one visual row down; wrapped rows are rows, not buffer lines.
    #[test]
    fn the_visual_row_motion_moves_the_caret_down_one_visual_row() {
        let mut widget = composer("alpha beta gamma delta epsilon zeta");
        widget.set_wrap_width(10);
        let layout = widget.layout_at(10).clone();
        assert!(
            layout.row_count() > 1,
            "the text must wrap onto more than one row"
        );
        widget.set_cursor(0);

        widget.cursor_visual_row_down();

        let position = layout
            .caret_position(widget.cursor_pos())
            .expect("the caret is on a row");
        assert_eq!(position.row, 1, "`j` moved the caret one visual row down");
        assert_eq!(
            widget.cursor_pos(),
            layout.byte_at(1, 0).expect("the second row has a cell"),
            "the caret lands on the byte the geometry names"
        );
    }

    /// The caret's drawn cell is the cell of the byte it names.
    #[test]
    fn the_visual_row_motion_leaves_the_caret_on_the_cell_it_names() {
        let mut widget = composer("alpha beta gamma delta epsilon zeta");
        widget.set_wrap_width(10);
        widget.set_cursor(0);
        let area = Rect::new(0, 0, 10, 6);

        widget.cursor_visual_row_down();

        let layout = widget.layout_at(10);
        let position = layout
            .caret_position(widget.cursor_pos())
            .expect("the caret is on a row");
        assert_eq!(
            widget.caret_cell(area),
            Some((
                area.x + position.column as u16,
                area.y + 1 + position.row as u16,
            )),
            "the caret is drawn on the cell of the byte it names"
        );
    }

    /// The motion clamps at the last visual row.
    #[test]
    fn the_visual_row_motion_clamps_at_the_last_visual_row() {
        let mut widget = composer("alpha beta gamma delta");
        widget.set_wrap_width(10);
        let layout = widget.layout_at(10).clone();
        let last_row = layout.row_count() - 1;
        widget.set_cursor(
            layout
                .byte_at(last_row, 0)
                .expect("the last row has a cell"),
        );
        let before = widget.cursor_pos();

        widget.cursor_visual_row_down();

        assert_eq!(
            widget.cursor_pos(),
            before,
            "the caret stays on the last visual row: there is nowhere to go"
        );
    }

    /// A clamped movement still resolves the rule and clears a held selection.
    #[test]
    fn a_clamped_vertical_motion_drops_the_held_selection() {
        let mut widget = composer("alpha beta");
        widget.set_wrap_width(10);
        let layout = widget.layout_at(10).clone();
        let last_row = layout.row_count() - 1;
        widget.set_cursor(
            layout
                .byte_at(last_row, 0)
                .expect("the last row has a cell"),
        );
        widget.cursor_word_end();
        assert!(
            widget.selection_range().is_some(),
            "the word motion did not select anything to drop"
        );

        widget.cursor_visual_row_down();

        assert_eq!(
            widget.selection_range(),
            None,
            "the clamped movement in Normal mode kept the selection"
        );
    }

    /// The motion clamps at the first visual row.
    #[test]
    fn the_visual_row_motion_clamps_at_the_first_visual_row() {
        let mut widget = composer("alpha beta gamma delta");
        widget.set_wrap_width(10);
        widget.set_cursor(0);
        let before = widget.cursor_pos();

        widget.cursor_visual_row_up();

        assert_eq!(
            widget.cursor_pos(),
            before,
            "the caret stays on the first visual row: there is nowhere to go"
        );
    }

    /// The motion matches the geometry's answer at every byte, including line breaks.
    #[test]
    fn the_visual_row_motion_lands_on_the_geometrys_answer_at_every_byte() {
        let text = "alpha beta\ngamma delta epsilon";
        for width in [8u16, 11, 20] {
            let mut widget = composer(text);
            widget.set_wrap_width(width);
            let layout = widget.layout_at(width).clone();
            assert!(
                layout.row_count() > 1,
                "the text must wrap onto more than one row at width {width}"
            );
            for byte in 0..=text.len() {
                widget.set_cursor(byte);
                widget.cursor_visual_row_down();

                let position = layout.caret_position(byte).expect("the caret is on a row");
                let target = (position.row + 1).min(layout.row_count() - 1);
                let expected = if target == position.row {
                    byte
                } else {
                    layout
                        .byte_at(target, position.column)
                        .or_else(|| layout.row_cells(target).last().map(|cell| cell.byte_end))
                        .unwrap_or_else(|| layout.row_source_start(target).unwrap_or(0))
                };
                assert_eq!(
                    widget.cursor_pos(),
                    expected,
                    "text {text:?} at width {width}, byte {byte}"
                );
            }
        }
    }

    /// Page size is visible height minus two, floor one.
    #[test]
    fn the_page_size_is_the_visible_height_minus_two() {
        let mut widget = composer("alpha beta");
        widget.set_wrap_width(10);

        widget.ensure_cursor_visible_with_width(6, 10);
        assert_eq!(
            widget.page_size(),
            Some(4),
            "the page is the visible height minus two"
        );

        widget.ensure_cursor_visible_with_width(2, 10);
        assert_eq!(widget.page_size(), Some(1), "the page has a floor of one");
    }

    /// The page moves window and caret together.
    #[test]
    fn the_page_motion_pages_the_window_and_the_caret_together() {
        let mut widget = composer(&long_text(24));
        widget.set_wrap_width(10);
        let rows = widget.layout_at(10).row_count();
        let visible_rows = 6;
        widget.ensure_cursor_visible_with_width(visible_rows, 10);
        assert!(
            widget.is_multiline(),
            "{rows} rows of content span more than one row"
        );
        let first_cell = widget.layout_at(10).byte_at(0, 0).expect("a first cell");
        widget.set_cursor(first_cell);
        widget.ensure_cursor_visible_with_width(visible_rows, 10);
        assert_eq!(widget.scroll, 0, "the window starts at the first row");

        widget.page_down();

        let page = visible_rows.saturating_sub(2).max(1);
        let position = widget
            .layout_at(10)
            .caret_position(widget.cursor_pos())
            .expect("the caret is on a row");
        assert_eq!(position.row, page, "the caret paged with the window");
        assert_eq!(widget.scroll, page, "the window paged by the same amount");
    }

    /// A composer that fits has nothing to page.
    #[test]
    fn the_page_motion_does_nothing_when_the_content_fits() {
        let mut widget = composer("alpha beta");
        widget.set_wrap_width(10);
        let rows = widget.layout_at(10).row_count();
        widget.ensure_cursor_visible_with_width(rows, 10);
        widget.set_cursor(0);

        widget.page_down();

        assert_eq!(widget.scroll, 0, "a composer that fits does not page");
        assert_eq!(
            widget.cursor_pos(),
            0,
            "a composer that fits does not move its caret"
        );
    }

    /// `e` in Normal mode selects the word it lands on.
    #[test]
    fn a_word_motion_in_normal_mode_selects_the_word_it_lands_on() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);

        widget.cursor_word_end();

        assert_eq!(
            widget.selected_text().as_deref(),
            Some("hello"),
            "`e` did not select the word it landed on"
        );
        assert_eq!(widget.cursor_pos(), 4, "`e` did not land on the word's end");
    }

    /// `b` in Normal mode selects the word it lands on.
    #[test]
    fn a_backward_word_motion_in_normal_mode_selects_the_word_it_lands_on() {
        let mut widget = composer("hello world");
        widget.set_cursor(7);

        widget.cursor_word_backward();

        assert_eq!(
            widget.selected_text().as_deref(),
            Some("world"),
            "`b` did not select the word it landed on"
        );
        assert_eq!(
            widget.cursor_pos(),
            6,
            "`b` did not land on the word's start"
        );
    }

    /// A word motion in select mode grows the held selection to the word's edge.
    #[test]
    fn a_word_motion_in_select_mode_grows_the_held_selection() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.toggle_select_chars();

        widget.cursor_word_end();

        assert_eq!(
            widget.selected_text().as_deref(),
            Some("hello"),
            "`e` did not grow the selection to the word's end"
        );
    }

    /// A movement in Normal mode drops the held selection.
    #[test]
    fn a_movement_in_normal_mode_drops_the_held_selection() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.cursor_word_end();
        assert!(
            widget.selection_range().is_some(),
            "the word motion did not select anything to drop"
        );

        widget.cursor_right();

        assert_eq!(
            widget.selection_range(),
            None,
            "the movement in Normal mode kept the selection"
        );
    }

    /// A movement in select mode grows the held selection.
    #[test]
    fn a_movement_in_select_mode_grows_the_held_selection() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.toggle_select_chars();

        widget.cursor_right();

        assert_eq!(
            widget.selection_range(),
            Some((0, 2)),
            "the movement in select mode did not grow the selection"
        );
    }

    /// `w` positions at the next word start and selects nothing.
    #[test]
    fn a_word_forward_motion_does_not_select_a_word() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);

        widget.cursor_word_forward();

        assert_eq!(widget.cursor_pos(), 6, "`w` did not reach the next word");
        assert_eq!(
            widget.selection_range(),
            None,
            "`w` selected a word, which only `e` and `b` do"
        );
    }

    /// `v` enters select mode and `v` again leaves it.
    #[test]
    fn the_select_verb_toggles_the_select_mode() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        assert!(!widget.is_selecting(), "the composer starts in Normal mode");

        widget.toggle_select_chars();
        assert!(widget.is_selecting(), "`v` did not enter the select mode");

        widget.toggle_select_chars();
        assert!(!widget.is_selecting(), "`v` did not leave the select mode");
        assert_eq!(
            widget.selection_range(),
            None,
            "leaving the select mode did not drop the selection"
        );
    }

    /// Losing the keyboard ends select mode before the composer gets it back.
    #[test]
    fn the_composer_returns_to_normal_mode_when_it_loses_the_keyboard() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.toggle_select_chars();
        assert!(widget.is_selecting(), "`v` did not enter the select mode");

        widget.leave_select_mode();

        assert_eq!(
            widget.mode(),
            ComposerMode::Normal,
            "the composer came back holding a select mode"
        );
        assert_eq!(
            widget.selection_range(),
            None,
            "the composer came back holding the selection"
        );
    }

    /// An edit ends select mode.
    #[test]
    fn an_edit_ends_the_select_mode() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.toggle_select_chars();

        widget.insert_char('x');

        assert_eq!(
            widget.mode(),
            ComposerMode::Normal,
            "the edit left the composer in the select mode"
        );
    }

    /// Insert mode ends select mode.
    #[test]
    fn the_apps_insert_mode_ends_the_select_mode() {
        let mut widget = composer("hello world");
        widget.set_cursor(0);
        widget.toggle_select_chars();

        widget.set_app_mode(crate::input::InputMode::Insert);

        assert_eq!(
            widget.mode(),
            ComposerMode::Insert,
            "the app's Insert mode did not reach the composer"
        );
    }
}
