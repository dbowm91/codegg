use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogEscDisposition, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::list_filter::{KeyOutcome, ListFilter};
use crate::components::section::{Section, SectionFrame};
use crate::input::InputMode;
use crate::theme::Theme;

/// The verbs a **hosted** box dispatches, by mode: `a` is armed only by
/// `ProjectInit` and the filter ladder only by the Logs viewer. Insert is the
/// filter's mode, so its row names the mode step and the text keys instead of
/// movement: `j`/`k` are query characters there.
fn hint(info_type: &InfoType, mode: InputMode) -> HintLine {
    let mut hint = HintLine::new();
    if *info_type == InfoType::Logs && mode == InputMode::Insert {
        hint.push_required("Esc", "normal")
            .push("type", "filter")
            .push("Bksp", "edit");
        return hint;
    }
    hint.push("j/k", "scroll");
    if *info_type == InfoType::Logs {
        hint.push("i", "filter");
    }
    if *info_type == InfoType::ProjectInit {
        hint.push("a", "publish");
    }
    hint
}

/// The content rows of the title box. The verbs are the content edge's hint,
/// so they cost no row of their own.
const TITLE_ROWS: u16 = 1;

#[derive(Debug, Clone, PartialEq)]
pub enum InfoType {
    Context,
    Cost,
    Usage,
    ShellShow,
    TerminalShow,
    Stats,
    TaskList,
    GoalShow,
    MemoryResults,
    DoctorReport,
    Agents,
    Collaborators,
    Team,
    Control,
    /// `/logs`: recent daemon log tail plus the in-memory toast history.
    Logs,
    ProjectInit,
}

#[derive(Clone)]
pub struct InfoDialog {
    info_type: InfoType,
    lines: Vec<String>,
    styled_lines: Option<Vec<Line<'static>>>,
    theme: Arc<Theme>,
    scroll: usize,
    last_max_scroll: usize,
    /// Body rows the last paint had, so a page key moves by one window.
    last_visible_rows: usize,
    custom_footer: Option<HintLine>,
    /// A caller-named report label; the plumbing type names it otherwise.
    custom_title: Option<String>,
    /// The shared filter. It is live only on the Logs viewer, whose rows are
    /// lines a reader searches; every other InfoType is a report.
    filter: ListFilter,
}

impl InfoDialog {
    pub fn new(theme: Arc<Theme>, info_type: InfoType, lines: Vec<String>) -> Self {
        Self {
            info_type,
            lines,
            styled_lines: None,
            theme,
            scroll: 0,
            last_max_scroll: 0,
            last_visible_rows: 0,
            custom_footer: None,
            custom_title: None,
            filter: ListFilter::new(),
        }
    }

    pub fn set_content(&mut self, lines: Vec<String>) {
        self.lines = lines;
        self.styled_lines = None;
        self.scroll = 0;
        self.last_max_scroll = 0;
    }

    /// Set trusted presentation lines such as the local VT screen: ratatui
    /// styles, never raw terminal escapes. The scroll offset is preserved
    /// rather than reset, so a completing refresh cannot undo the reader's
    /// scrolling. No clamp either — the render pass owns it.
    pub fn set_styled_content_preserving_scroll(&mut self, lines: Vec<Line<'static>>) {
        let scroll = self.scroll;
        self.set_styled_content(lines);
        // Keep the raw offset: `usize::MAX` is the "as far down as possible"
        // sentinel, and the render pass clamps it to the true maximum.
        self.scroll = scroll;
    }

    pub fn set_styled_content(&mut self, lines: Vec<Line<'static>>) {
        self.lines.clear();
        self.styled_lines = Some(lines);
        self.scroll = 0;
        self.last_max_scroll = 0;
    }

    pub fn set_info_type(&mut self, info_type: InfoType) {
        if self.info_type != info_type {
            // A query names rows of one body. A different body would be
            // filtered by a query its reader never typed for it.
            self.filter = ListFilter::new();
        }
        self.info_type = info_type;
        self.scroll = 0;
        self.last_max_scroll = 0;
    }

    pub(crate) fn title(&self) -> &str {
        if let Some(title) = self.custom_title.as_deref() {
            return title;
        }
        match self.info_type {
            InfoType::Context => " Context ",
            InfoType::Cost => " Cost ",
            InfoType::Usage => " Usage ",
            InfoType::ShellShow => " Shell Command ",
            InfoType::TerminalShow => " Interactive Terminal ",
            InfoType::Stats => " TUI Stats ",
            InfoType::TaskList => " Tasks ",
            InfoType::GoalShow => " Goal ",
            InfoType::MemoryResults => " Memory ",
            InfoType::DoctorReport => " Doctor ",
            InfoType::Agents => " Agents ",
            InfoType::Collaborators => " Collaborators ",
            InfoType::Team => " Team ",
            InfoType::Control => " Control ",
            InfoType::Logs => " Logs ",
            InfoType::ProjectInit => " Initialize Project ",
        }
    }

    pub fn dialog_type_for_info_type(&self) -> DialogType {
        match self.info_type {
            InfoType::Context => DialogType::Context,
            InfoType::Cost => DialogType::Cost,
            InfoType::Usage => DialogType::Usage,
            InfoType::ShellShow => DialogType::ShellShow,
            InfoType::TerminalShow => DialogType::Terminal,
            InfoType::Stats => DialogType::Stats,
            InfoType::TaskList => DialogType::TaskList,
            InfoType::GoalShow => DialogType::GoalShow,
            InfoType::MemoryResults => DialogType::MemoryResults,
            InfoType::DoctorReport => DialogType::DoctorReport,
            InfoType::Agents => DialogType::Agent,
            InfoType::Collaborators => DialogType::Collaborators,
            InfoType::Team => DialogType::Team,
            InfoType::Control => DialogType::Control,
            InfoType::Logs => DialogType::Logs,
            InfoType::ProjectInit => DialogType::Team,
        }
    }

    /// Scroll to the last content line. Used by append-only windows
    /// (`/logs`) whose newest entry is at the bottom.
    pub fn scroll_to_end(&mut self) {
        // Counted in *wrapped rows*, so the end is not derivable from
        // `lines.len()`; the render pass clamps this sentinel to the real
        // maximum, which is what keeps the final wrapped row reachable.
        self.scroll = usize::MAX;
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn set_custom_footer(&mut self, footer: HintLine) {
        self.custom_footer = Some(footer);
    }

    /// The reader-facing name of the report. The plumbing type decides where
    /// the box docks; this decides what its top edge calls it.
    pub fn set_custom_title(&mut self, title: Option<String>) {
        self.custom_title = title;
    }

    pub fn custom_title(&self) -> Option<&str> {
        self.custom_title.as_deref()
    }

    /// False for `/shell show`: its caller row names five keys whose verbs no
    /// arm of `handle_key` dispatches — four need a shell-detail id this widget
    /// is never handed, and `k` only reaches the scroll arm.
    fn renders_caller_footer(&self) -> bool {
        self.info_type != InfoType::ShellShow
    }

    pub fn content_lines(&self) -> &[String] {
        &self.lines
    }

    /// The Logs viewer filters its own lines; every other InfoType is a
    /// report, and a query over one is a different capability.
    fn filterable(&self) -> bool {
        self.info_type == InfoType::Logs
    }

    /// The query and the mode, so a caller can prove both survived a move.
    pub fn filter_query(&self) -> &str {
        self.filter.query()
    }

    pub fn filter_mode(&self) -> InputMode {
        self.filter.mode()
    }

    /// True while the filter owns the keyboard.
    fn filter_insert(&self) -> bool {
        self.filterable() && self.filter.mode() == InputMode::Insert
    }

    /// Whether the query keeps one line. With no query the answer is `true`
    /// without reading it, so an unfiltered box pays nothing per row.
    fn keeps(&self, text: &str) -> bool {
        !self.filter.filtering() || self.filter.matches(&[text])
    }

    /// The searchable text of a styled line: its spans, in order.
    fn styled_text(line: &Line<'static>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    /// The logical lines, and how many of them the query keeps.
    ///
    /// The second number counts *authored* lines, not wrapped rows, because a
    /// query matches a line: "n rows match" would name a unit nobody sees.
    fn line_counts(&self) -> (usize, usize) {
        match &self.styled_lines {
            Some(lines) => (
                lines.len(),
                lines
                    .iter()
                    .filter(|line| self.keeps(&Self::styled_text(line)))
                    .count(),
            ),
            None => (
                self.lines.len(),
                self.lines
                    .iter()
                    .filter(|line| self.keeps(line.as_str()))
                    .count(),
            ),
        }
    }

    /// Move the viewport by `delta` wrapped rows, from the end sentinel when
    /// one is stored. `j`/`k`, the arrows and the page keys share it so the
    /// three cannot disagree about where "up from the end" is.
    fn scroll_rows(&mut self, delta: isize) {
        let amount = delta.unsigned_abs();
        if delta < 0 {
            self.scroll = if self.scroll == usize::MAX {
                self.last_max_scroll.saturating_sub(amount)
            } else {
                self.scroll.saturating_sub(amount)
            };
        } else {
            self.scroll = self.scroll.saturating_add(amount);
        }
    }

    /// The rows this box's content asks for, before wrapping.
    ///
    /// A styled line is already a row and a plain line is one row, so this
    /// under-counts a wrapping body rather than over-claiming the frame. It
    /// deliberately does not wrap: a second measure of the content per frame
    /// is what the render-cost contract forbids.
    fn content_rows(&self) -> u16 {
        let mut rows = match &self.styled_lines {
            Some(lines) => lines.len(),
            None => self.lines.len(),
        };
        // The filter row is chrome this body draws for itself.
        rows += usize::from(self.filterable());
        if rows == 0 && self.empty_context_cost_usage() {
            1
        } else {
            u16::try_from(rows).unwrap_or(u16::MAX)
        }
    }

    fn empty_context_cost_usage(&self) -> bool {
        matches!(
            self.info_type,
            InfoType::Context | InfoType::Cost | InfoType::Usage
        ) && match &self.styled_lines {
            Some(lines) => lines.is_empty(),
            None => self.lines.is_empty(),
        }
    }

    pub fn info_type(&self) -> InfoType {
        self.info_type.clone()
    }

    /// Draw the body, with or without the chrome around it: the **only** place
    /// the viewport is computed, and both paths go through it. `Down`/`j`
    /// leaves `scroll` unbounded because a wrapped line costs several rows, so
    /// the maximum is not `lines.len()`. The clamp is applied to the start
    /// index and never written back, because `scroll_to_end`'s sentinel has to
    /// outlive the call.
    fn render_body(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        // `para_area` is what the paragraph is handed and what it paints text
        // into: the content box's section answers exactly the rect inside its
        // edge, so there is one rect here and not two.
        let (para_area, status_area) = match chrome {
            SectionFrame::Owned => {
                let chunks = Layout::vertical([
                    Constraint::Length(Section::owned_height(TITLE_ROWS)),
                    Constraint::Min(1),
                ])
                .split(area);

                Section::new(self.title(), theme)
                    .focused(true)
                    .draw(chunks[0], frame.buffer_mut());

                // The content box is a content group, so it keeps its own
                // edge; the primitive supplies the edge and answers the exact
                // rect inside it, which is what the paragraph is handed. The
                // edge is drawn below, once the hint knows whether there is a
                // scroll position to report.
                let text = Section::plain(theme).inner(chunks[1]);
                (text, Some(chunks[1]))
            }
            SectionFrame::Hosted => {
                // `area` is the host's **full** rect, so the body is inset by
                // the hosted frame, which writes no cell: the host's edge is
                // untouched. A zero-sized interior paints nothing rather than
                // panicking; the host's chrome is already on screen.
                let inner = Section::plain(theme)
                    .frame(SectionFrame::Hosted)
                    .draw(area, frame.buffer_mut());
                if inner.width == 0 || inner.height == 0 {
                    return;
                }
                // One row is held back for the scroll indicator even when
                // there is nothing to report, so the viewport does not depend
                // on its own output.
                if inner.height >= 2 {
                    let body = Rect {
                        height: inner.height - 1,
                        ..inner
                    };
                    let status = Rect {
                        y: inner.y.saturating_add(body.height),
                        height: 1,
                        ..inner
                    };
                    (body, Some(status))
                } else {
                    (inner, None)
                }
            }
        };

        // The filter row is the filterable viewer's own: `i`, the query and
        // the INS/NOR badge live there, and it costs one body row.
        let (para_area, filter_area) = if self.filterable() && para_area.height > 0 {
            let filter = Rect {
                height: 1,
                ..para_area
            };
            let body = Rect {
                y: para_area.y.saturating_add(1),
                height: para_area.height - 1,
                ..para_area
            };
            (body, Some(filter))
        } else {
            (para_area, None)
        };
        let visible_lines = para_area.height as usize;
        // Long log lines must wrap rather than run off the right edge. The
        // rows are produced here instead of by `Paragraph::wrap` because
        // `line_count` is behind ratatui's unstable `rendered-line-info`
        // feature, so the scroll offset has to be counted against the same
        // wrapping this code performs — otherwise a wrapped line occupies
        // several rows while the offset advances by one.
        let inner_width = para_area.width;
        let (all_lines, matched_lines) = self.line_counts();
        let display_lines: Vec<Line<'static>> = if self.empty_context_cost_usage() {
            vec![Line::from(Span::styled(
                "—",
                Style::default().fg(theme.muted).add_modifier(Modifier::DIM),
            ))]
        } else if self.filter.filtering() && matched_lines == 0 {
            // A filtered body with no match is not an empty body: the
            // sentence says what was searched for and found none.
            vec![Line::from(Span::styled(
                format!("no lines match \"{}\"", self.filter.query().trim()),
                Style::default().fg(theme.muted),
            ))]
        } else if let Some(styled_lines) = &self.styled_lines {
            styled_lines
                .iter()
                .filter(|line| self.keeps(&Self::styled_text(line)))
                .cloned()
                .collect()
        } else {
            self.lines
                .iter()
                .filter(|line| self.keeps(line.as_str()))
                .flat_map(|s| crate::wrap::wrap_to_strings(s, inner_width))
                .map(|row| Line::from(Span::styled(row, Style::default().fg(theme.foreground))))
                .collect()
        };
        let total_lines = display_lines.len();
        let max_scroll = total_lines.saturating_sub(visible_lines);
        self.last_max_scroll = max_scroll;
        self.last_visible_rows = visible_lines;

        let start_idx = self.scroll.min(max_scroll);
        let end_idx = (start_idx + visible_lines).min(total_lines);

        let visible: Vec<Line> = display_lines[start_idx..end_idx].to_vec();
        let content_para = Paragraph::new(visible).style(Style::default().fg(theme.foreground));

        // A filtered body is not the whole body, so the indicator names both
        // units: wrapped rows for the position, authored lines for the match.
        let scroll_indicator = if self.filter.filtering() {
            let mut indicator = String::new();
            if total_lines > visible_lines {
                indicator.push_str(&format!(
                    "Showing {}-{} of {} · ",
                    start_idx + 1,
                    end_idx,
                    total_lines
                ));
            }
            let noun = if all_lines == 1 { "line" } else { "lines" };
            indicator.push_str(&format!(
                "filtered: {} of {} {noun}",
                matched_lines, all_lines
            ));
            Some(indicator)
        } else if total_lines > visible_lines {
            Some(format!(
                "Showing {}-{} of {}",
                start_idx + 1,
                end_idx,
                total_lines
            ))
        } else {
            None
        };

        if let Some(filter_area) = filter_area {
            let row = match chrome {
                SectionFrame::Owned => {
                    self.filter
                        .filter_row_with_badge_foreground(theme, "lines", theme.foreground)
                }
                SectionFrame::Hosted => self.filter.filter_row(theme, "lines"),
            };
            frame.render_widget(Paragraph::new(Line::from(row)), filter_area);
        }
        match chrome {
            SectionFrame::Owned => {
                let custom = if self.renders_caller_footer() {
                    self.custom_footer.as_ref()
                } else {
                    None
                };
                let edge = status_area.expect("modal always has a content edge");
                // One row, one producer, and the edge's **real** width is the
                // budget: the exit first, then the position (the documented
                // must-show), then the verbs; `fit_parts` drops whole items
                // from the end, so the order is the priority.
                let budget = usize::from(edge.width.saturating_sub(4)).max(1);
                let mut hint = HintLine::new();
                match custom {
                    Some(custom) => {
                        hint.push_line(custom);
                        if let Some(indicator) = &scroll_indicator {
                            hint.push(indicator, "");
                        }
                    }
                    // Typing: the exit rung is the mode step, `j`/`k` are
                    // text, and `Enter` still closes.
                    None if self.filter_insert() => {
                        hint.push_required("Esc", "normal")
                            .push("Enter", "close")
                            .push("Bksp", "edit");
                        if let Some(indicator) = &scroll_indicator {
                            hint.push_required(indicator, "");
                        }
                    }
                    None => {
                        hint.push_required("Esc/Enter", "close");
                        if self.filterable() {
                            hint.push("i", "filter");
                        }
                        if let Some(indicator) = &scroll_indicator {
                            hint.push_required(indicator, "");
                        }
                        hint.push("j/k", "scroll");
                    }
                }
                let hint_text = hint.render(budget);
                frame.render_widget(content_para, para_area);
                Section::plain(theme)
                    .hint(&hint_text)
                    .draw(edge, frame.buffer_mut());
            }
            SectionFrame::Hosted => {
                frame.render_widget(content_para, para_area);
                // The indicator is a status affordance rather than a verb, and
                // the verbs moved to `keymap_hint`. It is kept, on the row
                // reserved above: `Down`/`j` is unbounded by design, so without
                // it a reader who scrolled into the middle of wrapped content
                // has nothing on screen telling them they are not seeing the
                // end.
                if let (Some(status_area), Some(indicator)) = (status_area, scroll_indicator) {
                    let style = Style::default().fg(theme.secondary);
                    frame
                        .render_widget(Paragraph::new(Span::styled(indicator, style)), status_area);
                }
            }
        }
    }
}

impl Component for InfoDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        match self.info_type {
            // Both states resolve Esc in the box's own reader: focused it
            // leaves insert, viewing it closes or drops a selection. The host's
            // close runs first otherwise; see `architecture/tui.md`.
            InfoType::TerminalShow => DialogEscDisposition::PreserveInsert,
            // The filter ladder owns the first Esc; the host's close owns the
            // second, which is why the disposition follows the mode.
            InfoType::Logs => {
                if self.filter_insert() {
                    DialogEscDisposition::PreserveInsert
                } else {
                    DialogEscDisposition::CloseInNormal
                }
            }
            InfoType::Context
            | InfoType::Cost
            | InfoType::Usage
            | InfoType::ShellShow
            | InfoType::Stats
            | InfoType::TaskList
            | InfoType::GoalShow
            | InfoType::MemoryResults
            | InfoType::DoctorReport
            | InfoType::Agents
            | InfoType::Collaborators
            | InfoType::Team
            | InfoType::Control
            | InfoType::ProjectInit => DialogEscDisposition::CloseInNormal,
        }
    }
    /// A viewer box states its line count, and never less than the legacy
    /// popup: its content changes while it is open, and a box that resized on
    /// every refresh would move under the reader's cursor.
    fn preferred_area(&self, available: Rect) -> Rect {
        let rows = Section::owned_height(TITLE_ROWS) + Section::owned_height(self.content_rows());
        let rows = rows.max(crate::components::dialog_size::legacy_height(available));
        crate::components::dialog_size::preferred_rows(available, rows)
    }

    /// The Logs viewer owns a filter buffer, so it answers the docking
    /// gesture itself in Normal mode; every other InfoType owns no buffer and
    /// lets the host resolve the gesture for it.
    fn docks_as_viewer(&self) -> bool {
        !self.filterable()
    }
    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        if self.filterable() {
            // The gesture is the box's while it can be typed into: `Shift+L`
            // is the letter `L` in Insert, and Normal is where it becomes the
            // placement again.
            if self.filter.mode() == InputMode::Normal {
                if let Some(dir) = crate::panels::direction_of(key) {
                    return Some(TuiMsg::MoveDirection(dir));
                }
            }
            let before = self.filter.query().len();
            let outcome = self.filter.handle_key(key);
            if self.filter.query().len() != before {
                // A new query is a new list: show it from its first row.
                self.scroll = 0;
                self.last_max_scroll = 0;
            }
            return match outcome {
                // The ladder fell through Normal: the box's close.
                KeyOutcome::Exit => Some(TuiMsg::CloseDialog),
                KeyOutcome::Step(delta) => {
                    self.scroll_rows(delta);
                    None
                }
                KeyOutcome::Page(delta) => {
                    let page = self.last_visible_rows as isize;
                    self.scroll_rows(delta.saturating_mul(page));
                    None
                }
                KeyOutcome::Handled if key.code == crossterm::event::KeyCode::Enter => {
                    Some(TuiMsg::CloseDialog)
                }
                KeyOutcome::Handled => None,
            };
        }
        match key.code {
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                self.scroll_rows(-1);
                None
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                // No logical-line bound here: a line that wraps occupies
                // several rows, so the reachable maximum is larger than
                // `lines.len()` and clamping against it made the tail of
                // wrapped content unreachable. The render pass clamps
                // `scroll` to the true maximum, and `saturating_add` keeps
                // the `usize::MAX` sentinel from wrapping on repeat.
                self.scroll_rows(1);
                None
            }
            crossterm::event::KeyCode::Char('a') if self.info_type == InfoType::ProjectInit => {
                Some(TuiMsg::ProjectInitApprove)
            }
            crossterm::event::KeyCode::Enter => Some(TuiMsg::CloseDialog),
            crossterm::event::KeyCode::Esc => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }
    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    /// The verbs this box dispatches, for the panel host's status line: a
    /// claim about a **hosted** box. `Esc` is named only in Insert, where it is
    /// the mode step; Normal-mode `Esc` closes modally and does nothing in a
    /// column. `Enter` is never named, because docking pops the box off the
    /// modal stack. Per `InfoType`, not `DialogType`: `ProjectInit` and `Team`
    /// share one panel and only the first arms `a`.
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint(&self.info_type, self.filter.mode()))
    }
    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    /// The body alone, inside the frame the host already drew: `render`'s three
    /// stacked bordered boxes would overwrite the host's border, title and `●`
    /// focus marker. Deliberately the *same* routine the modal path uses, so
    /// there is one viewport computation rather than two.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Hosted);
    }

    fn dialog_type(&self) -> DialogType {
        self.dialog_type_for_info_type()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn render_lines(dialog: &InfoDialog, width: u16, height: u16) -> Vec<String> {
        let theme = Arc::new(Theme::dark());
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| {
                let mut d = dialog.clone();
                d.render(frame, frame.area(), &theme);
            })
            .expect("draw");
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<Vec<_>>()
            .chunks(width as usize)
            .map(|row| row.concat())
            .collect()
    }

    #[test]
    fn empty_context_cost_and_usage_marker_is_dimmed() {
        let theme = Arc::new(Theme::dark());
        for info_type in [InfoType::Context, InfoType::Cost, InfoType::Usage] {
            let mut dialog = InfoDialog::new(Arc::clone(&theme), info_type, Vec::new());
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).expect("test terminal");
            terminal
                .draw(|frame| dialog.render(frame, frame.area(), &theme))
                .expect("draw");
            let marker = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .find(|cell| cell.symbol() == "—")
                .expect("the empty body marker is present");
            assert_eq!(marker.fg, theme.muted);
            assert!(marker.modifier.contains(Modifier::DIM));
        }
    }

    #[test]
    fn long_log_line_wraps_instead_of_running_off_the_right_edge() {
        // A single unbroken token wider than the dialog is the worst case:
        // without wrapping it is clipped at the border and every row stops
        // short of the right edge.
        let (w, h) = (40u16, 12u16);
        // Geometry: the title box takes three rows and the content box the rest
        // of them, of which its border spends two. The verbs ride that border
        // and the filter row costs one more, so the body is what is left.
        let inner_width = (w - 2) as usize;
        let visible_rows = (h - 3 - 2 - 1) as usize;
        // One token longer than every visible row together: clipping would
        // leave the tail rows empty, so a filled view is proof of wrapping
        // rather than of a token that happened to fit.
        let dialog = InfoDialog::new(
            Arc::new(Theme::dark()),
            InfoType::Logs,
            vec!["x".repeat(inner_width * visible_rows + 10)],
        );
        let rows = render_lines(&dialog, w, h);

        // Wrapping, not clipping: every visible content row is filled edge to
        // edge. Without wrapping only the first row would carry text.
        let filled: usize = rows
            .iter()
            .map(|r| r.chars().filter(|c| *c == 'x').count())
            .sum();
        assert_eq!(
            filled,
            inner_width * visible_rows,
            "content did not fill every visible row to the wrap width"
        );

        // No row may overflow the dialog.
        for row in &rows {
            assert!(
                row.chars().count() <= w as usize,
                "row overflowed the dialog: {row:?}"
            );
        }
    }

    #[test]
    fn scrolling_reaches_the_tail_after_wrapping() {
        let lines = vec!["first".to_string(), "y".repeat(200), "last".to_string()];
        let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, lines);
        dialog.scroll = usize::MAX;
        let rows = render_lines(&dialog, 40, 10);
        assert!(
            rows.concat().contains("last"),
            "scrolled view must end at the last logical line"
        );
    }

    #[test]
    fn upward_scroll_moves_back_from_the_end_sentinel() {
        let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, wrapped_body());
        dialog.scroll_to_end();
        let at_end = draw(&mut dialog, 44, 16, true).concat();
        assert!(at_end.contains("LASTLINE"), "the reader starts at the tail");

        let max_scroll = dialog.last_max_scroll;
        assert!(max_scroll > 0, "the wrapped body has a scrollable extent");
        dialog.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));

        assert_eq!(dialog.scroll, max_scroll - 1);
        let one_row_up = draw(&mut dialog, 44, 16, true).concat();
        assert!(
            !one_row_up.contains("LASTLINE"),
            "one upward move leaves the last wrapped row behind"
        );
    }

    #[test]
    fn project_init_dialog_requires_explicit_approval_and_escape_cancels() {
        let theme = Arc::new(Theme::default());
        let mut dialog = InfoDialog::new(theme, InfoType::ProjectInit, vec!["candidate".into()]);
        let approve = dialog.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert_eq!(approve, Some(TuiMsg::ProjectInitApprove));
        let cancel = dialog.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(cancel, Some(TuiMsg::CloseDialog));
    }

    /// Draw through one of the two seams and return the rows.
    fn draw(dialog: &mut InfoDialog, width: u16, height: u16, hosted: bool) -> Vec<String> {
        let theme = Arc::new(Theme::dark());
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| {
                let area = frame.area();
                if hosted {
                    dialog.render_in_panel(frame, area, &theme);
                } else {
                    dialog.render(frame, area, &theme);
                }
            })
            .expect("draw");
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<Vec<_>>()
            .chunks(width as usize)
            .map(|row| row.concat())
            .collect()
    }

    /// Content long enough that the wrap width, not `lines.len()`, decides how
    /// many rows there are.
    fn wrapped_body() -> Vec<String> {
        let mut lines = vec!["FIRST".to_string()];
        lines.extend(std::iter::repeat_n(
            "the quick brown fox jumps over the lazy dog".to_string(),
            30,
        ));
        lines.push("LASTLINE".to_string());
        lines
    }

    #[test]
    fn the_hosted_path_draws_no_border_of_its_own() {
        // `Component::render` is the modal path and a border is correct there,
        // which is why no static check can separate the two. This is the
        // behavioural form of the claim: in chrome-free mode the buffer holds
        // no box-drawing character at all.
        let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, wrapped_body());
        let rows = draw(&mut dialog, 44, 16, true);
        let joined = rows.concat();
        assert!(
            !joined
                .chars()
                .any(|c| matches!(c, '─' | '│' | '┌' | '┐' | '└' | '┘')),
            "the hosted body drew chrome:\n{}",
            rows.join("\n")
        );
    }

    #[test]
    fn the_hosted_path_shows_the_last_wrapped_row_and_keeps_the_sentinel() {
        // `scroll_to_end` stores `usize::MAX` precisely because this pass owns
        // the clamp, and a line that wraps occupies several rows so the
        // maximum is not `lines.len()`. Two things have to hold, and they pull
        // in opposite directions:
        //
        //  - the effective start must be the real maximum, or the slice begins
        //    at `usize::MAX` and an append-only window like `/logs` renders an
        //    empty body with no error anywhere;
        //  - and the stored sentinel must **survive** the pass, because
        //    `set_styled_content_preserving_scroll` restores it on every
        //    refresh and consumes the offset the reader set.
        let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, wrapped_body());
        dialog.scroll_to_end();
        assert_eq!(dialog.scroll, usize::MAX, "premise: the sentinel is stored");

        let rows = draw(&mut dialog, 44, 16, true);
        let joined = rows.concat();

        assert!(
            joined.contains("LASTLINE"),
            "the last wrapped row is unreachable when hosted:\n{}",
            rows.join("\n")
        );
        assert!(
            !joined.contains("FIRST"),
            "a scrolled-to-end window must not still be showing its head:\n{}",
            rows.join("\n")
        );
        assert!(
            joined.contains("Showing"),
            "the hosted body dropped the scroll indicator, leaving a reader \
             scrolled into the middle of wrapped content with nothing on \
             screen saying they are not seeing the end:\n{}",
            rows.join("\n")
        );
        let at = joined.find("Showing ").unwrap() + "Showing ".len();
        let rest = &joined[at..];
        let of = rest.find(" of ").expect("a total");
        let end: usize = rest[rest.find('-').unwrap() + 1..of]
            .trim()
            .parse()
            .expect("an end");
        let total: usize = rest[of + 4..]
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap()
            .parse()
            .expect("a total");
        assert_eq!(
            end, total,
            "the indicator says the view ends at {end} of {total}: the clamp \
             and the painted body disagree"
        );
        assert_eq!(
            dialog.scroll,
            usize::MAX,
            "the render consumed the sentinel, so the next refresh loses the \
             reader's position"
        );
    }

    #[test]
    fn both_paths_reach_the_same_last_wrapped_row() {
        // Same content, same `usize::MAX` sentinel, two seams. The host's
        // column is a different size from a modal box so the two may disagree
        // about how many rows fit — they may not disagree about which wrapped
        // row is the last one, nor about how many wrapped rows there are in
        // total.
        let rendered = |hosted: bool| {
            let mut dialog =
                InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, wrapped_body());
            dialog.scroll_to_end();
            let rows = draw(&mut dialog, 44, 16, hosted);
            let joined = rows.concat();
            assert!(
                joined.contains("LASTLINE"),
                "the last wrapped row is unreachable (hosted={hosted}):\n{}",
                rows.join("\n")
            );
            assert_eq!(
                dialog.scroll,
                usize::MAX,
                "the sentinel did not survive (hosted={hosted})"
            );
            let at = joined.find("Showing ").expect("an indicator") + "Showing ".len();
            let rest = &joined[at..];
            let end = rest.find('-').unwrap();
            let of = rest.find(" of ").expect("a total");
            (
                rest[end + 1..of]
                    .trim()
                    .parse::<usize>()
                    .expect("an end row"),
                rest[of + 4..]
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
                    .unwrap()
                    .parse::<usize>()
                    .expect("a total"),
            )
        };

        let (modal_end, modal_total) = rendered(false);
        let (hosted_end, hosted_total) = rendered(true);
        assert_eq!(
            modal_total, hosted_total,
            "the two paths disagree on how many wrapped rows there are"
        );
        assert_eq!(
            modal_end, modal_total,
            "the modal view does not end on the last wrapped row"
        );
        assert_eq!(
            hosted_end, hosted_total,
            "the hosted view stops at {hosted_end} of {hosted_total}: the tail \
             of wrapped content is unreachable"
        );
    }

    #[test]
    fn keymap_hint_names_publish_only_for_the_content_type_that_arms_it() {
        // Per `InfoType`, never per `DialogType`: `ProjectInit` and `Team` share
        // `DialogType::Team` and therefore one panel, and only the first arms
        // `a`.
        let hint = |info_type| {
            InfoDialog::new(Arc::new(Theme::dark()), info_type, vec!["x".into()])
                .keymap_hint()
                .expect("every InfoType advertises its verbs")
        };

        assert_eq!(hint(InfoType::ProjectInit), "j/k scroll · a publish");
        assert_eq!(hint(InfoType::Team), "j/k scroll");
        assert_eq!(hint(InfoType::Logs), "j/k scroll · i filter");
        assert_ne!(hint(InfoType::ProjectInit), hint(InfoType::Team));
    }

    #[test]
    fn keymap_hint_never_names_a_verb_the_hosted_path_cannot_deliver() {
        // `Enter`/`Esc` reach this widget modally and are dispatched here, but
        // neither belongs in the panel status line: `Esc` is the mode switch, so
        // it means "close" modally and something else in a column, and
        // `Enter`'s `CloseDialog` runs against an empty modal stack because
        // docking popped the box off it.
        let hint = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, vec!["x".into()])
            .keymap_hint()
            .expect("a hint");
        assert!(
            !hint.contains("esc"),
            "{hint:?} advertises a key the host takes"
        );
        assert!(
            !hint.contains("enter"),
            "{hint:?} advertises a key that closes nothing"
        );
        // The fallback this replaced named an `i` no arm ever dispatched.
        assert!(!hint.contains("i act"), "{hint:?}");
    }

    #[test]
    fn a_caller_footer_wider_than_the_box_paints_whole_items_exit_first() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = InfoDialog::new(
            Arc::clone(&theme),
            InfoType::TerminalShow,
            (0..60).map(|n| format!("line {n:02}")).collect(),
        );
        let mut footer = HintLine::new();
        footer
            .push_required("Esc", "close")
            .push("j/k", "scroll")
            .push("^-u/^-d", "page")
            .push("e/b", "word")
            .push("v", "select chars")
            .push("x", "select lines")
            .push("d", "delete")
            .push("space+y", "copy")
            .push("C", "clear")
            .push("i", "focus")
            .push("^-]", "unfocus")
            .push("D", "diagnostics");
        dialog.set_custom_footer(footer);

        let rows = render_lines(&dialog, 60, 15);
        let painted = rows
            .iter()
            .find(|row| row.contains("Esc close"))
            .unwrap_or_else(|| {
                panic!(
                    "the caller footer is not painted at all:\n{}",
                    rows.join("\n")
                )
            });
        assert!(
            painted.contains("Esc close · j/k scroll · ^-u/^-d page · e/b word"),
            "the row must open with the exit item and keep whole items, got {painted:?}"
        );
        assert!(
            !painted.contains("v select"),
            "the row was clipped mid-item rather than dropped whole: {painted:?}"
        );
    }

    #[test]
    fn a_short_caller_footer_paints_in_the_one_dialect() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = InfoDialog::new(
            Arc::clone(&theme),
            InfoType::ProjectInit,
            vec!["candidate".to_string()],
        );
        dialog.set_custom_footer(HintLine::from_items(&[("a", "publish"), ("Esc", "cancel")]));

        let rows = render_lines(&dialog, 60, 15);
        let painted = rows
            .iter()
            .find(|row| row.contains("a publish"))
            .unwrap_or_else(|| panic!("no caller row painted:\n{}", rows.join("\n")));
        assert!(
            painted.contains("a publish · Esc cancel"),
            "the row must use the one separator, got {painted:?}"
        );
    }
    #[test]
    fn a_caller_title_replaces_the_shared_type_label() {
        let theme = Arc::new(Theme::dark());
        let mut dialog =
            InfoDialog::new(Arc::clone(&theme), InfoType::Stats, vec!["row".to_string()]);
        assert_eq!(dialog.title(), " TUI Stats ");

        dialog.set_custom_title(Some(" Skills ".to_string()));
        assert_eq!(dialog.title(), " Skills ");

        dialog.set_custom_title(None);
        assert_eq!(dialog.title(), " TUI Stats ");
    }

    /// Type `text` into the filter from Normal and leave Insert again.
    fn filter_to(dialog: &mut InfoDialog, text: &str) {
        dialog.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        for ch in text.chars() {
            dialog.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        dialog.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    }

    #[test]
    fn the_logs_viewer_filters_its_lines_and_says_how_many_it_kept() {
        let lines = vec![
            "alpha kept".to_string(),
            "zulu dropped".to_string(),
            "alpha also kept".to_string(),
        ];
        let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, lines);
        filter_to(&mut dialog, "alpha");
        assert_eq!(dialog.filter_query(), "alpha");
        assert_eq!(dialog.filter_mode(), InputMode::Normal);

        let joined = draw(&mut dialog, 60, 14, true).concat();
        assert!(joined.contains("alpha kept"), "{joined:?}");
        assert!(joined.contains("alpha also kept"), "{joined:?}");
        assert!(
            !joined.contains("zulu dropped"),
            "a filtered body must not paint the rows the query dropped: {joined:?}"
        );
        assert!(
            joined.contains("filtered: 2 of 3 lines"),
            "a filtered body must say how much of the body it is showing: {joined:?}"
        );
        assert!(
            joined.contains("search alpha_"),
            "the filter row must name the query: {joined:?}"
        );
    }

    #[test]
    fn escape_leaves_insert_before_it_exits_the_box() {
        let mut dialog = InfoDialog::new(
            Arc::new(Theme::dark()),
            InfoType::Logs,
            vec!["alpha".into()],
        );
        dialog.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        assert_eq!(
            dialog.dialog_esc_disposition(),
            crate::components::component::DialogEscDisposition::PreserveInsert,
            "the filter ladder owns the first Esc"
        );
        assert_eq!(
            dialog.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            None,
            "the first Esc steps the mode; it must not close the box"
        );
        assert_eq!(dialog.filter_mode(), InputMode::Normal);
        assert_eq!(
            dialog.dialog_esc_disposition(),
            crate::components::component::DialogEscDisposition::CloseInNormal,
            "the second Esc is the host's close"
        );
        assert_eq!(
            dialog.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(TuiMsg::CloseDialog),
            "the ladder fell through to the close it reports"
        );
    }

    #[test]
    fn the_terminal_box_yields_escape_to_its_own_reader_instead_of_the_host() {
        // Neither of its two states is a filter mode, so the answer cannot vary.
        let theme = Arc::new(Theme::dark());
        let dialog = InfoDialog::new(
            Arc::clone(&theme),
            InfoType::TerminalShow,
            vec!["pid 42 bash".into()],
        );
        assert_eq!(
            dialog.dialog_esc_disposition(),
            crate::components::component::DialogEscDisposition::PreserveInsert,
            "the box's own reader resolves Esc, so the host must not close it"
        );
        let report = InfoDialog::new(Arc::clone(&theme), InfoType::Cost, vec!["$0.00".into()]);
        assert_eq!(
            report.dialog_esc_disposition(),
            crate::components::component::DialogEscDisposition::CloseInNormal,
            "a report is not a live reader and keeps the host's close"
        );
    }

    #[test]
    fn a_filter_that_matches_nothing_says_so() {
        let mut dialog = InfoDialog::new(
            Arc::new(Theme::dark()),
            InfoType::Logs,
            vec!["alpha".into()],
        );
        filter_to(&mut dialog, "nothing");
        let joined = draw(&mut dialog, 60, 14, true).concat();
        assert!(
            joined.contains("no lines match \"nothing\""),
            "an empty filtered body states what it looked for: {joined:?}"
        );
        assert!(
            joined.contains("filtered: 0 of 1 line"),
            "the indicator must not present an empty filter result as the body: {joined:?}"
        );
    }

    #[test]
    fn the_filter_row_and_the_footer_report_the_mode() {
        let mut dialog = InfoDialog::new(
            Arc::new(Theme::dark()),
            InfoType::Logs,
            vec!["alpha".into()],
        );
        let normal = draw(&mut dialog, 60, 14, false).concat();
        assert!(
            normal.contains("i to filter lines"),
            "the box must say how to reach its filter: {normal:?}"
        );
        assert!(normal.contains("NOR"), "{normal:?}");
        assert!(
            normal.contains("i filter"),
            "the footer must name the filter verb it dispatches: {normal:?}"
        );
        assert!(normal.contains("Esc/Enter close"), "{normal:?}");

        dialog.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        let insert = draw(&mut dialog, 60, 14, false).concat();
        assert!(insert.contains("INS"), "{insert:?}");
        assert!(insert.contains("type to filter lines"), "{insert:?}");
        assert!(insert.contains("Esc normal"), "{insert:?}");
        assert!(
            !insert.contains("j/k scroll"),
            "movement keys are text in Insert and must not be offered: {insert:?}"
        );
    }

    #[test]
    fn both_render_seams_paint_one_filtered_view_from_the_same_state() {
        // A placement does not rebuild the box: the host adopts this instance
        // and paints it through `render_in_panel`. One filtered body from one
        // state is therefore what the move cannot change.
        let filtered = || {
            let lines = vec![
                "(no notifications yet this session)".to_string(),
                "kilo ONE".to_string(),
                "zulu DROPPED".to_string(),
                "kilo TWO".to_string(),
            ];
            let mut dialog = InfoDialog::new(Arc::new(Theme::dark()), InfoType::Logs, lines);
            filter_to(&mut dialog, "kilo");
            dialog
        };
        let kept = |rows: &[String]| -> Vec<String> {
            rows.iter()
                .filter_map(|row| {
                    row.find("kilo ").map(|at| {
                        row[at..]
                            .trim_end_matches(|c: char| c == '│' || c.is_whitespace())
                            .to_string()
                    })
                })
                .collect()
        };

        let mut modal = filtered();
        let mut hosted = filtered();
        let modal_rows = draw(&mut modal, 60, 14, false);
        let hosted_rows = draw(&mut hosted, 60, 14, true);

        assert_eq!(
            kept(&modal_rows),
            kept(&hosted_rows),
            "the two seams paint different kept rows:\n{}\n---\n{}",
            modal_rows.join("\n"),
            hosted_rows.join("\n")
        );
        assert_eq!(
            kept(&modal_rows),
            vec!["kilo ONE".to_string(), "kilo TWO".to_string()],
            "the kept rows are the query's matches, in body order"
        );
        for (seam, rows) in [("modal", modal_rows), ("hosted", hosted_rows)] {
            let joined = rows.concat();
            assert!(joined.contains("search kilo_"), "{seam}: {joined:?}");
            assert!(
                !joined.contains("zulu DROPPED"),
                "{seam} painted a dropped row: {joined:?}"
            );
            assert!(
                joined.contains("filtered: 2 of 4 lines"),
                "{seam}: {joined:?}"
            );
        }
    }
}
#[cfg(test)]
mod dialog_frame {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// The box's own rows, painted into exactly the rect the host places it in.
    fn rows(dialog: &mut InfoDialog, rect: Rect, theme: &Arc<Theme>) -> Vec<String> {
        // Paint at the origin: `rect` arrives centred, so a buffer of its own
        // size plus its own `x`/`y` would clip the box it is meant to hold.
        let placed = Rect::new(0, 0, rect.width, rect.height);
        let mut terminal =
            Terminal::new(TestBackend::new(placed.width, placed.height)).expect("test terminal");
        terminal
            .draw(|frame| Component::render(dialog, frame, placed, theme))
            .expect("draw");
        (0..rect.height)
            .map(|y| {
                (0..rect.width)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn the_info_verbs_ride_the_content_edges_bottom_border() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = InfoDialog::new(
            Arc::clone(&theme),
            InfoType::Logs,
            vec!["one line".to_string()],
        );
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let rows = rows(&mut dialog, rect, &theme);

        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc/Enter close"),
            "the info box's verbs must be on the bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the content box's bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Esc/Enter close")),
            "a body row still carries the verbs: {rows:#?}"
        );
    }
}
