use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::{Section, SectionFrame};
use crate::theme::Theme;

/// The verbs this box dispatches; `a` is armed only by `ProjectInit`.
fn hint(info_type: &InfoType) -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "scroll");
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
    custom_footer: Option<HintLine>,
}

impl InfoDialog {
    pub fn new(theme: Arc<Theme>, info_type: InfoType, lines: Vec<String>) -> Self {
        Self {
            info_type,
            lines,
            styled_lines: None,
            theme,
            scroll: 0,
            custom_footer: None,
        }
    }

    pub fn set_content(&mut self, lines: Vec<String>) {
        self.lines = lines;
        self.styled_lines = None;
        self.scroll = 0;
    }

    /// Set trusted, already interpreted presentation lines such as the local
    /// VT screen. This accepts ratatui styles, never raw terminal escapes.
    /// Replace the content without discarding the reader's position.
    ///
    /// The scroll offset is deliberately preserved and re-clamped rather than
    /// reset. This dialog is refreshed on every completion and on every
    /// forwarded keystroke, so a reset here means any scrolling a reader did
    /// is silently undone by whatever arrives next — the offset the reader set
    /// never survives to be used.
    pub fn set_styled_content_preserving_scroll(&mut self, lines: Vec<Line<'static>>) {
        let scroll = self.scroll;
        self.set_styled_content(lines);
        // No clamp here: `max_scroll` depends on the render width, which this
        // widget cannot see, and the render pass already clamps `scroll` to
        // the true maximum. Preserving the raw offset keeps `usize::MAX`, the
        // "as far down as possible" sentinel, meaningful.
        self.scroll = scroll;
    }

    pub fn set_styled_content(&mut self, lines: Vec<Line<'static>>) {
        self.lines.clear();
        self.styled_lines = Some(lines);
        self.scroll = 0;
    }

    pub fn set_info_type(&mut self, info_type: InfoType) {
        self.info_type = info_type;
        self.scroll = 0;
    }

    fn title(&self) -> &'static str {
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
        // Scroll offsets are counted in *wrapped rows*, so the end position is
        // not derivable from `lines.len()` without the render width. The
        // render pass clamps `scroll` to the real maximum, so the sentinel is
        // the correct way to express "as far down as possible"; clamping
        // against the logical line count here left the final line off-screen
        // whenever an earlier line wrapped.
        self.scroll = usize::MAX;
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn set_custom_footer(&mut self, footer: HintLine) {
        self.custom_footer = Some(footer);
    }

    /// False for `/shell show`: its caller row names five keys (`i`/`a`/`r`/`k`/`e`)
    /// whose **verbs** no arm of `handle_key` dispatches. `k` is not an
    /// exception to that — it reaches the scroll arm and scrolls, which is why
    /// the row was misleading rather than merely unsupported; the other four
    /// are app-layer intents needing a shell-detail id this widget is never
    /// handed.
    fn renders_caller_footer(&self) -> bool {
        self.info_type != InfoType::ShellShow
    }

    pub fn content_lines(&self) -> &[String] {
        &self.lines
    }

    /// The rows this box's content asks for, before wrapping.
    ///
    /// A styled line is already a row and a plain line is one row, so this
    /// under-counts a wrapping body rather than over-claiming the frame. It
    /// deliberately does not wrap: a second measure of the content per frame
    /// is what the render-cost contract forbids.
    fn content_rows(&self) -> u16 {
        let rows = match &self.styled_lines {
            Some(lines) => lines.len(),
            None => self.lines.len(),
        };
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

    /// Draw the body, with or without the chrome around it.
    ///
    /// This is the **only** place the viewport is computed, and both render
    /// paths go through it. That is structural rather than tidy, because the
    /// viewport cannot be derived twice without being derived differently:
    ///
    /// - `handle_key`'s `Down`/`j` arm deliberately does not bound `scroll`,
    ///   because a line that wraps occupies several rows and the reachable
    ///   maximum is larger than `lines.len()`.
    /// - `scroll_to_end` therefore stores a `usize::MAX` sentinel instead of an
    ///   offset, for the same reason.
    ///
    /// The clamp is applied to the start index, never written back to
    /// `self.scroll`: the sentinel has to outlive this call, because
    /// `set_styled_content_preserving_scroll` restores it on every refresh.
    fn render_body(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        // `para_area` is what the paragraph is handed; `text_area` is what it
        // paints text into. The content box's section answers exactly the rect
        // inside its edge, so the two are always the same rect.
        let (para_area, text_area, status_area) = match chrome {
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
                (text, text, Some(chunks[1]))
            }
            SectionFrame::Hosted => {
                // `area` is the host's **full** column rect, border cells
                // included, so the body has to be inset by the frame before
                // anything is drawn into it. The hosted arm of `Section` is
                // that inset, and it writes no cell, so the host's edge is
                // untouched. A zero-sized interior returns without painting:
                // the host's chrome is already on screen, so the honest result
                // is an empty column, not a panic.
                let inner = Section::plain(theme)
                    .frame(SectionFrame::Hosted)
                    .draw(area, frame.buffer_mut());
                if inner.width == 0 || inner.height == 0 {
                    return;
                }
                // One row is held back for the scroll indicator, and only when
                // there is room for content as well. Reserving it
                // unconditionally rather than only once there is something to
                // report is what keeps `visible_lines` independent of whether
                // the indicator renders — otherwise the viewport would depend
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
                    (body, body, Some(status))
                } else {
                    (inner, inner, None)
                }
            }
        };

        let visible_lines = text_area.height as usize;
        // Long log lines must wrap rather than run off the right edge. The
        // rows are produced here instead of by `Paragraph::wrap` because
        // `line_count` is behind ratatui's unstable `rendered-line-info`
        // feature, so the scroll offset has to be counted against the same
        // wrapping this code performs — otherwise a wrapped line occupies
        // several rows while the offset advances by one.
        let inner_width = text_area.width;
        let display_lines: Vec<Line<'static>> = if self.empty_context_cost_usage() {
            vec![Line::from(Span::styled(
                "—",
                Style::default().fg(theme.muted).add_modifier(Modifier::DIM),
            ))]
        } else if let Some(styled_lines) = &self.styled_lines {
            styled_lines.clone()
        } else {
            self.lines
                .iter()
                .flat_map(|s| crate::wrap::wrap_to_strings(s, inner_width))
                .map(|row| Line::from(Span::styled(row, Style::default().fg(theme.foreground))))
                .collect()
        };
        let total_lines = display_lines.len();
        let max_scroll = total_lines.saturating_sub(visible_lines);

        let start_idx = self.scroll.min(max_scroll);
        let end_idx = (start_idx + visible_lines).min(total_lines);

        let visible: Vec<Line> = display_lines[start_idx..end_idx].to_vec();
        let content_para = Paragraph::new(visible).style(Style::default().fg(theme.foreground));

        let scroll_indicator = if total_lines > visible_lines {
            Some(format!(
                "Showing {}-{} of {}",
                start_idx + 1,
                end_idx,
                total_lines
            ))
        } else {
            None
        };

        match chrome {
            SectionFrame::Owned => {
                let custom = if self.renders_caller_footer() {
                    self.custom_footer.as_ref()
                } else {
                    None
                };
                let edge = status_area.expect("modal always has a content edge");
                // One row, one producer, and the edge's **real** width is the
                // budget: three things want the front of one line, and rendering
                // unbounded let the frame clip mid-item instead, so the position
                // vanished at 44 columns. `fit_parts` drops whole items from the
                // end, so the order is the priority — the exit, then the
                // position (the surface's documented must-show), then the verbs.
                // The position and a caller footer are values, not verbs.
                let budget = usize::from(edge.width.saturating_sub(4)).max(1);
                let mut hint = HintLine::new();
                match (custom, &scroll_indicator) {
                    (Some(custom), Some(indicator)) => {
                        hint.push_line(custom).push(indicator, "");
                    }
                    (Some(custom), None) => {
                        hint.push_line(custom);
                    }
                    (None, Some(indicator)) => {
                        hint.push_required("Esc/Enter", "close")
                            .push(indicator, "")
                            .push("j/k", "scroll");
                    }
                    (None, None) => {
                        hint.push_required("Esc/Enter", "close")
                            .push("j/k", "scroll");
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
    /// A viewer box states its line count, and never less than the legacy
    /// popup: its content changes while it is open, and a box that resized on
    /// every refresh would move under the reader's cursor.
    fn preferred_area(&self, available: Rect) -> Rect {
        let rows = Section::owned_height(TITLE_ROWS) + Section::owned_height(self.content_rows());
        let rows = rows.max(crate::components::dialog_size::legacy_height(available));
        crate::components::dialog_size::preferred_rows(available, rows)
    }

    /// A plain viewer box: no composer, no live filter, no mode of its own,
    /// so the panel host may resolve `Shift+←/→/↑/↓` as the docking gesture
    /// before this dialog sees the key.
    fn docks_as_viewer(&self) -> bool {
        {
            true
        }
    }
    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                if self.scroll > 0 {
                    self.scroll -= 1;
                }
                None
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                // No logical-line bound here: a line that wraps occupies
                // several rows, so the reachable maximum is larger than
                // `lines.len()` and clamping against it made the tail of
                // wrapped content unreachable. The render pass clamps
                // `scroll` to the true maximum, and `saturating_add` keeps
                // the `usize::MAX` sentinel from wrapping on repeat.
                self.scroll = self.scroll.saturating_add(1);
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

    /// The verbs this box dispatches, for the panel host's status line.
    ///
    /// This is a claim about what a **hosted** box does, because the hosted
    /// panel is the only surface that reads it. `handle_key` has two further
    /// arms, and neither belongs here:
    ///
    /// - `Esc` means two different things in the two surfaces. It is the mode
    ///   switch now, so it reaches a hosted panel rather than being claimed by
    ///   the host, but in a column it leaves the widget's own mode instead of
    ///   closing the box. Naming it here would teach that `Esc` closes the
    ///   box, which is the one thing it does not do there.
    /// - `Enter` does arrive, and closes nothing: docking *pops* the box off
    ///   the modal stack, so `TuiMsg::CloseDialog` runs `close_dialog()` against
    ///   an empty stack. `Shift+←` is the way back to a modal, and the host
    ///   already says so next to this text.
    ///
    /// A caller-supplied footer is deliberately not reused: `/project-init`'s
    /// `"a: publish   Esc: cancel"` describes the **modal** box, where `Esc`
    /// really does close. `renders_caller_footer` covers `/shell show`.
    ///
    /// Per `InfoType` and not per `DialogType`: `ProjectInit` and `Team` share
    /// `DialogType::Team` and therefore one panel, and only the first of the
    /// two arms `a`.
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint(&self.info_type))
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    /// The body alone, inside the frame the host already drew.
    ///
    /// `Component::render`'s three stacked bordered boxes overwrote the host's
    /// border, its title and the `●` focus marker, which is why this seam
    /// exists. What is left here is deliberately the *same routine* the modal
    /// path uses rather than a second implementation of it: see
    /// [`InfoDialog::render_body`] for why two clamps would not be one
    /// implementation.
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
        // and cost no row, so every remaining row is a content row.
        let inner_width = (w - 2) as usize;
        let visible_rows = (h - 3 - 2) as usize;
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
        assert_eq!(hint(InfoType::Logs), "j/k scroll");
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
