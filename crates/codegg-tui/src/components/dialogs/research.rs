use std::sync::Arc;

use crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Paragraph, Wrap};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::list_paint::{paint_list_rows, row_budget, ListPaint, RowStyles};
use super::super::scroll::ListCursor;
use super::super::section::{Section, SectionFrame};
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;
use crate::wrap::wrap_count;
use codegg::util::truncate::truncate_prefix;

use codegg::research::service::ResearchRunSummary;
use codegg::research::types::{Confidence, ResearchBundle, RunStatus};

fn runs_list_hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "move")
        .push("enter", "open")
        .push("r", "refresh");
    hint
}

fn run_detail_hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "move").push("enter", "section");
    hint
}

/// The verbs `ResearchBrowserMode::ReportView` delivers.
///
/// `Home`/`End` are named because they are **not** panel directions and do
/// reach a widget from a column. `⌫` is named rather than `Esc` for the same
/// reason the review diff view names it: `Esc` is the host's, `⌫` is not.
fn report_view_hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "scroll")
        .push("^d/^u", "page")
        .push("Home/End", "jump")
        .push("⌫", "back");
    hint
}

/// The modal verb row, which carries the exit key the panel host answers.
///
/// It is a different row from the three panel hints on purpose: `Esc` closes the
/// modal box and means nothing in a docked column, and `⌫` is the report's way
/// back in a column. Painted on the frame's bottom edge, it costs no body row
/// and cannot scroll away.
fn modal_hint(mode: &ResearchBrowserMode) -> HintLine {
    match mode {
        ResearchBrowserMode::RunsList => HintLine::from_items(&[
            ("Esc", "close"),
            ("j/k", "move"),
            ("Enter", "open"),
            ("r", "refresh"),
        ]),
        ResearchBrowserMode::RunDetail => HintLine::from_items(&[
            ("Esc", "back to list"),
            ("j/k", "move"),
            ("Enter", "section"),
        ]),
        ResearchBrowserMode::ReportView => {
            HintLine::from_items(&[("Esc", "back"), ("j/k", "scroll"), ("PgUp/PgDn", "page")])
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResearchBrowserMode {
    RunsList,
    RunDetail,
    ReportView,
}

#[derive(Debug, Clone)]
pub enum ReportSection {
    Report,
    Brief,
    AgentAnswer,
    Handoff,
}

#[derive(Clone)]
pub struct ResearchBrowserDialog {
    pub runs: Vec<ResearchRunSummary>,
    /// One cursor for the run list: it owns the highlighted row and the
    /// window, so the run a user sees and the run Enter opens cannot drift.
    pub cursor: ListCursor,
    pub mode: ResearchBrowserMode,
    pub detail: Option<ResearchBundle>,
    pub detail_selected: usize,
    pub content_scroll: usize,
    pub report_content: Option<(ReportSection, String)>,
    pub loading: bool,
    /// The run list's painted height, read by the cursor's window arithmetic.
    visible_height: usize,
}

impl ResearchBrowserDialog {
    pub fn new() -> Self {
        Self {
            runs: Vec::new(),
            cursor: ListCursor::new(),
            mode: ResearchBrowserMode::RunsList,
            detail: None,
            detail_selected: 0,
            content_scroll: 0,
            report_content: None,
            loading: false,
            visible_height: 10,
        }
    }

    pub fn set_runs(&mut self, runs: Vec<ResearchRunSummary>) {
        self.runs = runs;
        self.cursor.reset();
        self.mode = ResearchBrowserMode::RunsList;
    }

    pub fn set_bundle(&mut self, bundle: ResearchBundle) {
        self.detail = Some(bundle);
        self.detail_selected = 0;
        self.mode = ResearchBrowserMode::RunDetail;
    }

    pub fn set_report_content(&mut self, section: ReportSection, content: String) {
        self.report_content = Some((section, content));
        self.content_scroll = 0;
        self.mode = ResearchBrowserMode::ReportView;
    }

    fn select_up(&mut self) {
        self.cursor.up(self.runs.len(), self.visible_height);
    }

    fn select_down(&mut self) {
        self.cursor.down(self.runs.len(), self.visible_height);
    }

    fn detail_select_up(&mut self) {
        if self.detail_selected > 0 {
            self.detail_selected -= 1;
        }
    }

    fn detail_select_down(&mut self, max: usize) {
        if max > 0 && self.detail_selected + 1 < max {
            self.detail_selected += 1;
        }
    }

    fn selected_run(&self) -> Option<&ResearchRunSummary> {
        self.runs.get(self.cursor.index(self.runs.len()))
    }

    fn available_report_sections(&self) -> Vec<(&'static str, ReportSection)> {
        let mut sections = Vec::new();
        if let Some(ref bundle) = self.detail {
            if let Some(ref plan) = bundle.plan {
                if !plan.scope.is_empty() {
                    sections.push(("Research Plan", ReportSection::Report));
                }
            }
            sections.push(("Sources", ReportSection::Brief));
            sections.push(("Claims", ReportSection::AgentAnswer));
            sections.push(("Contradictions", ReportSection::Handoff));
        }
        sections
    }
}

impl Component for ResearchBrowserDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    /// A plain viewer box: no composer, no live filter, no mode of its own,
    /// so the panel host may resolve `Shift+←/→/↑/↓` as the docking gesture
    /// before this dialog sees the key.
    fn docks_as_viewer(&self) -> bool {
        {
            true
        }
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match self.mode {
            ResearchBrowserMode::RunsList => match key.code {
                crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k')
                    if key.modifiers.is_empty() =>
                {
                    self.select_up();
                    None
                }
                crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j')
                    if key.modifiers.is_empty() =>
                {
                    self.select_down();
                    None
                }
                crossterm::event::KeyCode::Enter => {
                    if let Some(run) = self.selected_run() {
                        let run_id = run.run_id.clone();
                        self.loading = true;
                        Some(TuiMsg::ResearchOpenRun { run_id })
                    } else {
                        None
                    }
                }
                crossterm::event::KeyCode::Char('r') if key.modifiers.is_empty() => {
                    self.loading = true;
                    Some(TuiMsg::ResearchRefreshRuns)
                }
                crossterm::event::KeyCode::Esc => Some(TuiMsg::CloseDialog),
                _ => None,
            },
            ResearchBrowserMode::RunDetail => match key.code {
                crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k')
                    if key.modifiers.is_empty() =>
                {
                    self.detail_select_up();
                    None
                }
                crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j')
                    if key.modifiers.is_empty() =>
                {
                    let max = self.available_report_sections().len();
                    self.detail_select_down(max);
                    None
                }
                crossterm::event::KeyCode::Enter => {
                    let sections = self.available_report_sections();
                    if let Some((label, _section)) = sections.get(self.detail_selected) {
                        let section_label = label.to_string();
                        let bundle_run_id = self
                            .detail
                            .as_ref()
                            .map(|b| b.request.id.clone())
                            .unwrap_or_default();
                        Some(TuiMsg::ResearchLoadSection {
                            run_id: bundle_run_id,
                            section: section_label,
                        })
                    } else {
                        None
                    }
                }
                crossterm::event::KeyCode::Esc => {
                    self.mode = ResearchBrowserMode::RunsList;
                    self.detail = None;
                    None
                }
                _ => None,
            },
            ResearchBrowserMode::ReportView => match key.code {
                crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k')
                    if key.modifiers.is_empty() =>
                {
                    self.content_scroll = self.content_scroll.saturating_add(1);
                    None
                }
                crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j')
                    if key.modifiers.is_empty() =>
                {
                    self.content_scroll = self.content_scroll.saturating_sub(1);
                    None
                }
                crossterm::event::KeyCode::PageUp => {
                    self.content_scroll = self.content_scroll.saturating_add(10);
                    None
                }
                crossterm::event::KeyCode::PageDown => {
                    self.content_scroll = self.content_scroll.saturating_sub(10);
                    None
                }
                crossterm::event::KeyCode::Home => {
                    self.content_scroll = usize::MAX;
                    None
                }
                crossterm::event::KeyCode::End => {
                    self.content_scroll = 0;
                    None
                }
                crossterm::event::KeyCode::Esc | crossterm::event::KeyCode::Backspace => {
                    self.report_content = None;
                    self.mode = ResearchBrowserMode::RunDetail;
                    self.content_scroll = 0;
                    None
                }
                _ => None,
            },
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    /// The verbs this box owns **in the mode it is currently in**, spelled the
    /// way this box spells them.
    ///
    /// `handle_key` is mode-dispatched and the three modes share nothing: `r`
    /// refreshes the run list and means nothing in a report, `⌫` is the way
    /// back out of a report and means nothing anywhere else, and `Home`/`End`
    /// jump a report only. One string would have to describe keys that are
    /// dead in the mode on screen.
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(match self.mode {
            ResearchBrowserMode::RunsList => runs_list_hint(),
            ResearchBrowserMode::RunDetail => run_detail_hint(),
            ResearchBrowserMode::ReportView => report_view_hint(),
        })
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    /// The listing alone: no border, no title, no footer.
    ///
    /// The host has already painted a border, a title and the `●` focus marker
    /// into this same rect, and `render_in_panel` is handed the full rect
    /// rather than the interior, so a second border does not stack — it
    /// overwrites all three, in every mode, including the two early-return
    /// branches. `area` is the host's full rect, so inset by its border first.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        self.render_body(frame, inner, theme, SectionFrame::Hosted);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::ResearchBrowser
    }
}

impl ResearchBrowserDialog {
    /// One body routine for all three modes and both render paths: the verbs
    /// live in [`Component::keymap_hint`], and what stays behind — one border
    /// and one title per mode — the host owns on the docked path.
    ///
    /// The report's scroll clamp is the other thing this routine exists to
    /// own. `content_scroll` was passed to `Paragraph::scroll` unclamped, so
    /// `Home` — which stores `usize::MAX` — reached ratatui as `u16::MAX` and
    /// rendered the report blank, with an offset that only grows, leaving
    /// `j`/`k` no way back. **That is a deliberate behaviour change**, and the
    /// only one: `Home` now lands on the last row the rect can show instead of
    /// past it. It is applied here rather than in `handle_key` because only
    /// this routine can see the rect, and doing it here is what stops the
    /// modal and the column reaching different last rows.
    fn render_body(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        if area.height < 5 {
            return;
        }

        // One verb row for the whole body: the frame paints it on the bottom
        // border, so no mode spends a body row on it.
        let hint = modal_hint(&self.mode).render(usize::from(area.width.saturating_sub(4)));

        match self.mode {
            ResearchBrowserMode::RunsList => {
                let title = if self.loading {
                    " Research Runs (loading...) "
                } else {
                    " Research Runs "
                };

                let inner = match chrome {
                    SectionFrame::Owned => Section::verbatim(title.trim(), theme)
                        .focused(true)
                        .hint(&hint)
                        .draw(area, frame.buffer_mut()),
                    SectionFrame::Hosted => area,
                };

                if self.runs.is_empty() {
                    let empty_lines = vec![
                        Line::from(""),
                        Line::from(Span::styled(
                            "  No research runs found",
                            Style::default().fg(theme.muted),
                        )),
                        Line::from(""),
                        Line::from(Span::styled(
                            "  Run /research <question> to start one",
                            Style::default().fg(theme.muted),
                        )),
                    ];
                    let paragraph = Paragraph::new(empty_lines);
                    frame.render_widget(paragraph, inner);
                    return;
                }

                // The window belongs to the cursor: a box that re-derived its
                // own scroll from the selection could leave the highlighted run
                // off screen, with nothing to say why.
                self.visible_height = inner.height as usize;
                self.cursor.place(
                    self.cursor.index(self.runs.len()),
                    self.runs.len(),
                    self.visible_height,
                );

                let mut lines: Vec<Line> = Vec::new();
                let styles = RowStyles::new(theme).selected(
                    Style::default()
                        .bg(theme.selection)
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD),
                );
                paint_list_rows(
                    self.runs.len(),
                    ListPaint::new(
                        self.cursor.offset(),
                        self.cursor.index(self.runs.len()),
                        row_budget(inner.height, 0),
                    ),
                    &styles,
                    |i, style, out| {
                        let run = &self.runs[i];
                        let short_id: String = run.run_id.chars().take(8).collect();
                        let status_icon = match run.status {
                            RunStatus::Completed => ("done", theme.success),
                            RunStatus::Failed => ("FAIL", theme.error),
                            _ => ("run", theme.warning),
                        };

                        let question_display = if run.question.len() > 50 {
                            format!("{}...", truncate_prefix(&run.question, 50))
                        } else {
                            run.question.clone()
                        };

                        out.push(Line::from(vec![
                            Span::styled(
                                format!(" {} ", status_icon.0),
                                Style::default().fg(status_icon.1),
                            ),
                            Span::styled(short_id.clone(), Style::default().fg(theme.muted)),
                            Span::styled("  ", Style::default()),
                            Span::styled(question_display, style),
                        ]));
                    },
                    &mut lines,
                );
                let items: Vec<ListItem> = lines.into_iter().map(ListItem::new).collect();
                let list = List::new(items);
                frame.render_widget(list, inner);
            }
            ResearchBrowserMode::RunDetail => {
                let inner = match chrome {
                    SectionFrame::Owned => Section::new("Research Run Detail", theme)
                        .focused(true)
                        .hint(&hint)
                        .draw(area, frame.buffer_mut()),
                    SectionFrame::Hosted => area,
                };

                let Some(bundle) = &self.detail else {
                    if self.loading {
                        let msg = Line::from(Span::styled(
                            "  Loading...",
                            Style::default().fg(theme.muted),
                        ));
                        let msg_area = Rect::new(inner.x, inner.y, inner.width, 1);
                        frame.render_widget(msg, msg_area);
                    } else {
                        let msg = Line::from(Span::styled(
                            "  No run selected",
                            Style::default().fg(theme.muted),
                        ));
                        let msg_area = Rect::new(inner.x, inner.y, inner.width, 1);
                        frame.render_widget(msg, msg_area);
                    }
                    return;
                };

                let mut lines: Vec<Line> = Vec::new();

                // Header info
                lines.push(Line::from(vec![
                    Span::styled("Question: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        &bundle.request.question,
                        Style::default().fg(theme.foreground),
                    ),
                ]));
                lines.push(Line::from(vec![
                    Span::styled("Status: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        format!("{:?}", bundle.status.status),
                        Style::default().fg(match bundle.status.status {
                            RunStatus::Completed => theme.success,
                            RunStatus::Failed => theme.error,
                            _ => theme.warning,
                        }),
                    ),
                    Span::styled("  Mode: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        format!("{:?}", bundle.request.mode),
                        Style::default().fg(theme.foreground),
                    ),
                    Span::styled("  Depth: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        format!("{:?}", bundle.request.depth),
                        Style::default().fg(theme.foreground),
                    ),
                ]));
                lines.push(Line::from(vec![
                    Span::styled("Counts: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        format!(
                            "{} sources, {} evidence, {} claims, {} contradictions",
                            bundle.status.counts.sources,
                            bundle.status.counts.evidence_spans,
                            bundle.status.counts.claims,
                            bundle.status.counts.contradictions
                        ),
                        Style::default().fg(theme.foreground),
                    ),
                ]));

                if let Some(ref plan) = bundle.plan {
                    lines.push(Line::from(vec![
                        Span::styled("Plan: ", Style::default().fg(theme.muted)),
                        Span::styled(plan.scope.clone(), Style::default().fg(theme.foreground)),
                    ]));
                }

                lines.push(Line::from(""));

                // Sources summary
                if !bundle.sources.is_empty() {
                    lines.push(Line::from(Span::styled(
                        format!("  Sources ({})", bundle.sources.len()),
                        Style::default()
                            .fg(theme.primary)
                            .add_modifier(Modifier::BOLD),
                    )));
                    for src in bundle.sources.iter().take(3) {
                        let title = src.title.as_deref().unwrap_or(&src.uri);
                        let display = if title.len() > 60 {
                            format!("    {}...", truncate_prefix(title, 60))
                        } else {
                            format!("    {}", title)
                        };
                        lines.push(Line::from(Span::styled(
                            display,
                            Style::default().fg(theme.foreground),
                        )));
                    }
                    if bundle.sources.len() > 3 {
                        lines.push(Line::from(Span::styled(
                            format!("    ... and {} more", bundle.sources.len() - 3),
                            Style::default().fg(theme.muted),
                        )));
                    }
                }

                // Claims summary
                if !bundle.claims.is_empty() {
                    lines.push(Line::from(Span::styled(
                        format!("  Claims ({})", bundle.claims.len()),
                        Style::default()
                            .fg(theme.primary)
                            .add_modifier(Modifier::BOLD),
                    )));
                    for claim in bundle.claims.iter().take(3) {
                        let conf_color = match claim.confidence {
                            Confidence::High => theme.success,
                            Confidence::Medium => theme.warning,
                            Confidence::Low => theme.error,
                        };
                        let display = if claim.text.len() > 60 {
                            format!(
                                "    [{}] {}...",
                                claim.claim_type.as_str(),
                                truncate_prefix(&claim.text, 60)
                            )
                        } else {
                            format!("    [{}] {}", claim.claim_type.as_str(), claim.text)
                        };
                        lines.push(Line::from(vec![
                            Span::styled(display, Style::default().fg(theme.foreground)),
                            Span::styled(
                                format!(" ({:?})", claim.confidence),
                                Style::default().fg(conf_color),
                            ),
                        ]));
                    }
                }

                // Contradictions
                if !bundle.contradictions.is_empty() {
                    lines.push(Line::from(Span::styled(
                        format!("  Contradictions ({})", bundle.contradictions.len()),
                        Style::default()
                            .fg(theme.warning)
                            .add_modifier(Modifier::BOLD),
                    )));
                    for c in bundle.contradictions.iter().take(2) {
                        let display = if c.description.len() > 60 {
                            format!("    {}...", truncate_prefix(&c.description, 60))
                        } else {
                            format!("    {}", c.description)
                        };
                        lines.push(Line::from(Span::styled(
                            display,
                            Style::default().fg(theme.foreground),
                        )));
                    }
                }

                // Report sections (selectable)
                let sections = self.available_report_sections();
                if !sections.is_empty() {
                    lines.push(Line::from(""));
                    lines.push(Line::from(Span::styled(
                        "  Available Sections",
                        Style::default()
                            .fg(theme.primary)
                            .add_modifier(Modifier::BOLD),
                    )));
                    for (i, (label, _)) in sections.iter().enumerate() {
                        let is_sel = i == self.detail_selected;
                        let prefix = if is_sel { "> " } else { "  " };
                        let style = if is_sel {
                            Style::default()
                                .fg(theme.primary)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(theme.foreground)
                        };
                        lines.push(Line::from(Span::styled(
                            format!("{}{}", prefix, label),
                            style,
                        )));
                    }
                }

                let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
                frame.render_widget(paragraph, inner);
            }
            ResearchBrowserMode::ReportView => {
                let title = match &self.report_content {
                    Some((section, _)) => match section {
                        ReportSection::Report => " Research Plan ",
                        ReportSection::Brief => " Sources ",
                        ReportSection::AgentAnswer => " Claims ",
                        ReportSection::Handoff => " Contradictions ",
                    },
                    None => " Content ",
                };

                let inner = match chrome {
                    SectionFrame::Owned => Section::verbatim(title.trim(), theme)
                        .focused(true)
                        .hint(&hint)
                        .draw(area, frame.buffer_mut()),
                    SectionFrame::Hosted => area,
                };

                let Some((_, content)) = &self.report_content else {
                    let msg = Line::from(Span::styled(
                        "  No content to display",
                        Style::default().fg(theme.muted),
                    ));
                    let msg_area = Rect::new(inner.x, inner.y, inner.width, 1);
                    frame.render_widget(msg, msg_area);
                    return;
                };

                // The rows the paragraph is about to be handed, counted with
                // the same wrapper the chat viewport and `InfoDialog` use, and
                // against the width of the rect actually being filled. A line
                // that wraps occupies several rows while `content_scroll`
                // still advances by one, so counting logical lines here would
                // clamp against the wrong quantity and leave the tail of a
                // wrapped report below the fold.
                let mut total_rows = 0usize;
                let lines: Vec<Line> = content
                    .lines()
                    .map(|line| {
                        total_rows += wrap_count(line, inner.width);
                        Line::from(Span::styled(
                            line.to_string(),
                            Style::default().fg(theme.foreground),
                        ))
                    })
                    .collect();

                // The verb row is on the frame's border, not an interior row,
                // so both paths get every interior row for content. Deriving
                // this from `inner` in one place is what stops the two paths
                // reaching different last rows from one shared clamp.
                let visible_rows = inner.height as usize;
                // `.scroll()` consumes a `u16`, so the ceiling is capped there
                // too: a report of more than 65535 rows is unreachable rather
                // than wrapping the offset back to the top of the document.
                let max_scroll = total_rows
                    .saturating_sub(visible_rows)
                    .min(u16::MAX as usize);
                let scroll = self.content_scroll.min(max_scroll);

                let paragraph = Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .scroll((scroll as u16, 0));
                frame.render_widget(paragraph, inner);
            }
        }
    }
}

/// `new()` is shaped like `Default`, so the type has one.
impl Default for ResearchBrowserDialog {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// One modal render, as rows of text including both border rows.
    fn rows(dialog: &mut ResearchBrowserDialog, width: u16, height: u16) -> Vec<String> {
        let theme = Arc::new(Theme::dark());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| Component::render(dialog, frame, frame.area(), &theme))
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

    /// Every mode's verbs belong to the frame, on its bottom edge.
    ///
    /// Each mode painted its own footer into the last interior row and, in the
    /// report view, subtracted that row from the content clamp. The row is
    /// chrome now, so no mode spends a body row on it and the report gets the
    /// row back.
    #[test]
    fn every_modes_verbs_sit_on_the_bottom_edge_and_not_on_a_body_row() {
        let mut list = ResearchBrowserDialog::new();
        let mut detail = ResearchBrowserDialog::new();
        detail.mode = ResearchBrowserMode::RunDetail;
        let mut report = ResearchBrowserDialog::new();
        report.set_report_content(ReportSection::Report, "a report".to_string());

        for (mode, dialog) in [
            (ResearchBrowserMode::RunsList, &mut list),
            (ResearchBrowserMode::RunDetail, &mut detail),
            (ResearchBrowserMode::ReportView, &mut report),
        ] {
            let rows = rows(dialog, 80, 16);
            let hint = modal_hint(&mode).render(0);
            let bottom = rows.last().expect("a bottom edge").clone();
            assert!(
                bottom.contains(&hint),
                "{mode:?}: the verbs must be painted on the bottom edge: {bottom:?}"
            );
            assert!(
                !rows[1..rows.len() - 1]
                    .iter()
                    .any(|row| row.contains(&hint)),
                "{mode:?}: the same verbs must not also be a body row: {rows:?}"
            );
        }
    }

    #[test]
    fn runs_list_paints_the_cursor_window_within_the_row_budget() {
        use codegg::research::types::{ResearchDepth, ResearchMode, ResearchRunCounts};
        use crossterm::event::{KeyCode, KeyModifiers};

        let now = chrono::Utc::now();
        let theme = Arc::new(Theme::dark());
        for (width, height, expect_offset, expect_rows) in [
            (40u16, 8u16, 3usize, 6usize),
            (80u16, 14u16, 0usize, 12usize),
        ] {
            let mut dialog = ResearchBrowserDialog::new();
            dialog.set_runs(
                (0..14)
                    .map(|i| ResearchRunSummary {
                        run_id: format!("run-{i:02}-abcdefgh"),
                        status: RunStatus::Completed,
                        question: format!("question-{i:02}"),
                        mode: ResearchMode::Landscape,
                        depth: ResearchDepth::Medium,
                        started_at: now,
                        finished_at: Some(now),
                        artifact_dir: std::path::PathBuf::from("/tmp"),
                        counts: ResearchRunCounts::default(),
                    })
                    .collect(),
            );
            let _ = rows(&mut dialog, width, height);
            let key = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
            for _ in 0..8 {
                dialog.handle_key(key);
            }
            assert_eq!(dialog.cursor.index(dialog.runs.len()), 8);
            assert_eq!(dialog.cursor.offset(), expect_offset);
            assert_eq!(dialog.visible_height, expect_rows);

            let mut terminal =
                Terminal::new(TestBackend::new(width, height)).expect("test terminal");
            terminal
                .draw(|frame| Component::render(&mut dialog, frame, frame.area(), &theme))
                .expect("draw");
            let buf = terminal.backend().buffer().clone();
            let text_rows: Vec<String> = (0..height)
                .map(|y| {
                    (0..width)
                        .map(|x| buf[(x, y)].symbol().to_string())
                        .collect::<String>()
                })
                .collect();
            let first = expect_offset;
            let last = first + expect_rows - 1;
            let selected_y = text_rows
                .iter()
                .position(|row| row.contains("question-08"))
                .unwrap_or_else(|| {
                    panic!("selected run missing at {width}x{height}: {text_rows:?}")
                });
            assert!(
                text_rows
                    .iter()
                    .any(|row| row.contains(&format!("question-{last:02}"))),
                "the painted window must reach its budget at {width}x{height}: {text_rows:?}"
            );
            if first > 0 {
                assert!(
                    !text_rows.iter().any(|row| row.contains("question-00")),
                    "runs above the offset must stay unpainted at {width}x{height}: {text_rows:?}"
                );
            }
            let selected_x = text_rows[selected_y]
                .find("question-08")
                .expect("selected question column") as u16;
            let selected = buf
                .cell((selected_x, selected_y as u16))
                .expect("selected cell");
            assert_eq!(selected.fg, theme.primary);
            assert_eq!(selected.bg, theme.selection);
            assert!(selected.modifier.contains(Modifier::BOLD));
            let plain_y = text_rows
                .iter()
                .position(|row| row.contains(&format!("question-{first:02}")))
                .expect("first painted row");
            let plain_x = text_rows[plain_y]
                .find(&format!("question-{first:02}"))
                .expect("plain question column") as u16;
            let plain = buf.cell((plain_x, plain_y as u16)).expect("plain cell");
            assert_eq!(plain.fg, theme.foreground);
            assert_ne!(plain.bg, theme.selection);
        }
    }
}
