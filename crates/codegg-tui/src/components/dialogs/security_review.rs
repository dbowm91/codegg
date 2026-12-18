use std::sync::Arc;

use crossterm::event::KeyEvent;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Paragraph};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::list_paint::{paint_list_rows, row_budget, ListPaint, RowStyles};
use super::super::scroll::ListCursor;
use super::super::section::{Section, SectionFrame};
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;
use codegg::security::workflow::{
    filter_panel_items, project_receipt_to_panel_items, resolve_security_review_item_path,
    SecurityReviewFilter, SecurityReviewHunkLineKind, SecurityReviewPanelItem,
    SecurityReviewPanelItemKind, SecurityReviewReceipt,
};

/// The verbs this box implements, for the panel host to reuse verbatim.
///
/// `handle_key` is the implementation and this is the advertisement. Two of
/// the old footer's tokens are deliberately absent even though the arms exist:
///
/// - `Esc close` means two different things in the two surfaces: it closes the
///   modal box and it is the mode switch in a column, where
///   [`SidePanelHost::handle_key`](crate::panels::SidePanelHost) no
///   longer claims it at all. A hosted hint cannot promise either, so the pair
///   below `PgUp/PgDn` in the retired footer was teaching a docked box a key
///   whose meaning it could not fix.
/// - `H copy hunk` cannot fire at all. `handle_key` has a real `Char('H')`
///   arm, but `insert_panel_direction_bindings` binds **bare uppercase `H`** as
///   `InputAction::DirectionLeft`, unmodified and shifted, so the host claims
///   the keystroke first and the arm is unreachable from a column — dead code
///   that reads exactly like a working key. That is the reason this hint is
///   written next to the arms rather than next to the footer.
///
/// The page verb is spelled `PgUp/PgDn` because those are the keys
/// `handle_key` answers; no arm has ever seen `^d/^u`.
fn hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "move")
        .push("PgUp/PgDn", "page")
        .push("f", "filter")
        .push("n", "notes")
        .push("p", "prompts")
        .push("enter", "preview")
        .push("h", "jump hunk")
        .push("]/[", "hunk nav");
    hint
}

/// Which section of the detail pane is currently focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityReviewDetailSection {
    Summary,
    Hunk,
}

#[derive(Clone)]
pub struct SecurityReviewDialog {
    pub receipt: Box<Option<SecurityReviewReceipt>>,
    pub all_items: Vec<SecurityReviewPanelItem>,
    pub visible_items: Vec<SecurityReviewPanelItem>,
    /// One cursor for the finding list. The box renders every row and lets
    /// the list widget clip, so the window is the whole list; the cursor still
    /// owns the index because pressure to add a window later is what produced
    /// the hand-rolled clamps this replaces.
    pub cursor: ListCursor,
    pub detail_scroll: u16,
    pub detail_section: SecurityReviewDetailSection,
    pub filter: SecurityReviewFilter,
}

impl SecurityReviewDialog {
    pub fn new() -> Self {
        Self {
            receipt: Box::new(None),
            all_items: Vec::new(),
            visible_items: Vec::new(),
            cursor: ListCursor::new(),
            detail_scroll: 0,
            detail_section: SecurityReviewDetailSection::Summary,
            filter: SecurityReviewFilter::All,
        }
    }

    pub fn with_receipt(receipt: SecurityReviewReceipt) -> Self {
        let all_items = project_receipt_to_panel_items(&receipt);
        let visible_items = filter_panel_items(&all_items, SecurityReviewFilter::All);
        Self {
            receipt: Box::new(Some(receipt)),
            all_items,
            visible_items,
            cursor: ListCursor::new(),
            detail_scroll: 0,
            detail_section: SecurityReviewDetailSection::Summary,
            filter: SecurityReviewFilter::All,
        }
    }

    pub fn update_receipt(&mut self, receipt: SecurityReviewReceipt) {
        self.all_items = project_receipt_to_panel_items(&receipt);
        self.recompute_visible();
    }

    pub fn set_receipt(&mut self, receipt: Option<SecurityReviewReceipt>) {
        *self.receipt = receipt;
        self.all_items = match *self.receipt {
            Some(ref receipt) => project_receipt_to_panel_items(receipt),
            None => Vec::new(),
        };
        self.recompute_visible();
    }

    fn recompute_visible(&mut self) {
        self.visible_items = filter_panel_items(&self.all_items, self.filter);
        self.cursor.place(
            self.cursor.index(self.visible_items.len()),
            self.visible_items.len(),
            self.visible_items.len(),
        );
        self.detail_scroll = 0;
    }

    pub fn selected_item(&self) -> Option<&SecurityReviewPanelItem> {
        self.visible_items.get(self.selected_index())
    }

    pub fn selected_index(&self) -> usize {
        self.cursor.index(self.visible_items.len())
    }

    fn select_up(&mut self) {
        self.cursor
            .up(self.visible_items.len(), self.visible_items.len());
        self.detail_scroll = 0;
    }

    fn select_down(&mut self) {
        self.cursor
            .down(self.visible_items.len(), self.visible_items.len());
        self.detail_scroll = 0;
    }

    fn cycle_filter(&mut self) {
        self.filter = self.filter.next();
        self.recompute_visible();
    }

    /// Jump detail scroll to the first hunk line in the current detail rendering.
    fn jump_to_hunk(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        if item.hunk.is_none() {
            return;
        }
        // The hunk header appears after summary lines. Count lines to reach it.
        // Summary: prompt marker (0-1) + title + blank + location + summary + blank + details...
        // Hunk starts after a blank line following the last detail line.
        let mut line_count: u16 = 0;
        // prompt marker
        if item.kind == SecurityReviewPanelItemKind::Prompt {
            line_count += 1;
        }
        // title
        line_count += 1;
        // blank
        line_count += 1;
        // location (if present)
        if item.file_path.is_some() {
            line_count += 1;
        }
        // summary
        if !item.summary.is_empty() {
            line_count += 1;
        }
        // blank before details
        if !item.detail.is_empty() {
            line_count += 1;
        }
        // detail lines
        line_count += item.detail.len() as u16;
        // blank before hunk
        line_count += 1;
        // hunk header
        line_count += 1;
        // scroll to hunk header (first hunk line is at line_count - 1)
        self.detail_scroll = line_count.saturating_sub(1);
        self.detail_section = SecurityReviewDetailSection::Hunk;
    }

    /// Navigate to the next hunk-backed item (wraps around).
    fn select_next_hunk(&mut self) {
        if self.visible_items.is_empty() {
            return;
        }
        let start = self.selected_index();
        let mut idx = start;
        loop {
            idx = (idx + 1) % self.visible_items.len();
            if self.visible_items[idx].hunk.is_some() {
                self.cursor.set_index(idx);
                self.detail_scroll = 0;
                self.detail_section = SecurityReviewDetailSection::Summary;
                return;
            }
            if idx == start {
                return; // wrapped all the way around
            }
        }
    }

    /// Navigate to the previous hunk-backed item (wraps around).
    fn select_prev_hunk(&mut self) {
        if self.visible_items.is_empty() {
            return;
        }
        let start = self.selected_index();
        let mut idx = start;
        loop {
            idx = if idx == 0 {
                self.visible_items.len() - 1
            } else {
                idx - 1
            };
            if self.visible_items[idx].hunk.is_some() {
                self.cursor.set_index(idx);
                self.detail_scroll = 0;
                self.detail_section = SecurityReviewDetailSection::Summary;
                return;
            }
            if idx == start {
                return; // wrapped all the way around
            }
        }
    }

    fn counts(receipt: &SecurityReviewReceipt) -> (usize, usize, usize) {
        (
            receipt.output.findings.len(),
            receipt.output.review_prompts.len(),
            receipt.output.notes.len() + receipt.output.preflight_results.len(),
        )
    }
}

impl Component for SecurityReviewDialog {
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
        match key.code {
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
            crossterm::event::KeyCode::PageDown => {
                self.detail_scroll = self.detail_scroll.saturating_add(5);
                None
            }
            crossterm::event::KeyCode::PageUp => {
                self.detail_scroll = self.detail_scroll.saturating_sub(5);
                None
            }
            crossterm::event::KeyCode::Char('f') if key.modifiers.is_empty() => {
                self.cycle_filter();
                None
            }
            crossterm::event::KeyCode::Char('n') if key.modifiers.is_empty() => {
                // Toggle notes-only filter for backwards compatibility.
                self.filter = if self.filter == SecurityReviewFilter::Notes {
                    SecurityReviewFilter::All
                } else {
                    SecurityReviewFilter::Notes
                };
                self.recompute_visible();
                None
            }
            crossterm::event::KeyCode::Char('p') if key.modifiers.is_empty() => {
                self.filter = if self.filter == SecurityReviewFilter::Prompts {
                    SecurityReviewFilter::All
                } else {
                    SecurityReviewFilter::Prompts
                };
                self.recompute_visible();
                None
            }
            crossterm::event::KeyCode::Enter => {
                if let Some(item) = self.selected_item() {
                    if item.file_path.is_some() {
                        if let Some(ref receipt) = *self.receipt {
                            match resolve_security_review_item_path(receipt, item) {
                                Ok(resolved) => {
                                    let origin = match item.kind {
                                        SecurityReviewPanelItemKind::Finding => {
                                            Some("Security Review Finding".to_string())
                                        }
                                        SecurityReviewPanelItemKind::Prompt => {
                                            Some("Security Review Prompt".to_string())
                                        }
                                        _ => None,
                                    };
                                    return Some(TuiMsg::OpenSourcePreview {
                                        path: resolved,
                                        line: item.line,
                                        origin_label: origin,
                                    });
                                }
                                Err(_) => {
                                    return item.file_path.as_ref().map(|p| {
                                        TuiMsg::SecurityReviewJump {
                                            path: p.display().to_string(),
                                            line: item.line,
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
                None
            }
            // h: jump detail scroll to hunk section
            crossterm::event::KeyCode::Char('h') if key.modifiers.is_empty() => {
                self.jump_to_hunk();
                None
            }
            // H: copy hunk text to clipboard
            crossterm::event::KeyCode::Char('H') if key.modifiers.is_empty() => {
                if let Some(item) = self.selected_item() {
                    if let Some(ref hunk) = item.hunk {
                        let mut text = format!("{}\n", hunk.header);
                        for hl in &hunk.lines {
                            let prefix = match hl.kind {
                                SecurityReviewHunkLineKind::Added => "+",
                                SecurityReviewHunkLineKind::Removed => "-",
                                SecurityReviewHunkLineKind::Context => " ",
                            };
                            text.push_str(&format!("{}{}\n", prefix, hl.text));
                        }
                        if text.len() > 4096 {
                            text.truncate(4096);
                            text.push_str("\n... (truncated)");
                        }
                        let _ = codegg::util::clipboard::copy_to_clipboard(&text);
                        return Some(TuiMsg::SecurityReviewJump {
                            path: String::new(),
                            line: None,
                        });
                    }
                }
                None
            }
            // ]: next hunk-backed item
            crossterm::event::KeyCode::Char(']') if key.modifiers.is_empty() => {
                self.select_next_hunk();
                None
            }
            // [: previous hunk-backed item
            crossterm::event::KeyCode::Char('[') if key.modifiers.is_empty() => {
                self.select_prev_hunk();
                None
            }
            crossterm::event::KeyCode::Esc | crossterm::event::KeyCode::Char('q') => {
                Some(TuiMsg::CloseDialog)
            }
            _ => None,
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            TuiMsg::SecurityReviewJump { .. } => Some(msg),
            _ => None,
        }
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint())
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    /// The panes alone, inside the frame the host already drew.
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
        DialogType::SecurityReview
    }
}

impl SecurityReviewDialog {
    /// One body routine for both render paths, including the empty-receipt
    /// branch — which is a render path too, and the one most easily left
    /// behind: it has its own block and would otherwise have been the one
    /// corner of this box that still drew a box over the host's.
    fn render_body(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>, chrome: SectionFrame) {
        if area.height < 6 || area.width < 20 {
            return;
        }
        // One hint for every branch of this box, built once: the empty-receipt
        // branch is a render path too, and a box that drops its verbs when it
        // has nothing to show is the one state where the reader most needs
        // them. The edge's real width is the budget.
        let mut hint = HintLine::new();
        hint.push_required("Esc", "close")
            .push("j/k", "move")
            .push("PgUp/PgDn", "page")
            .push("f", &format!("filter ({})", self.filter.label()))
            .push("]/[", "hunk nav")
            .push("h", "jump hunk")
            .push("H", "copy hunk")
            .push("Enter", "preview");
        let budget = usize::from(area.width.saturating_sub(4)).max(1);
        let hint_text = hint.render(budget);

        let Some(ref receipt) = *self.receipt else {
            let message = Line::from(Span::styled(
                "No security review result available.",
                Style::default().fg(theme.muted),
            ));
            let inner = match chrome {
                SectionFrame::Owned => Section::new("Security Review", theme)
                    .focused(true)
                    .hint(&hint_text)
                    .draw(area, frame.buffer_mut()),
                SectionFrame::Hosted => area,
            };
            frame.render_widget(Paragraph::new(message), inner);
            return;
        };

        let (findings, prompts, notes) = Self::counts(receipt);
        let enrichment = if receipt.enriched {
            "local-lsp"
        } else if !receipt.lsp_available {
            "unavailable"
        } else {
            "off"
        };
        let header_text = format!(
            "Security Review — {} | Findings: {} | Prompts: {} | Notes: {} | Enrichment: {}",
            receipt.root.display(),
            findings,
            prompts,
            notes,
            enrichment,
        );

        let (body_area, status_area) = match chrome {
            SectionFrame::Owned => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(3), Constraint::Min(5)])
                    .split(area);

                let header_inner = Section::new("Security Review", theme)
                    .focused(true)
                    .draw(chunks[0], frame.buffer_mut());
                let header_para = Paragraph::new(Line::from(Span::styled(
                    header_text,
                    Style::default().fg(theme.foreground),
                )));
                frame.render_widget(header_para, header_inner);

                // The two panes now fill everything below the header, and the
                // verbs ride the edge of the box that holds them: the footer
                // box they used to sit in was a third frame around one row.
                (chunks[1], Some(chunks[1]))
            }
            SectionFrame::Hosted => {
                // The header is a count of findings, prompts and notes, so it
                // is content and stays — but the border it was drawn inside
                // does not, and with it the two rows it spent on one. The
                // footer rows go with it: the verbs they listed moved to
                // `keymap_hint`, and `Esc close` and `H copy hunk` in it
                // cannot fire from a column in any case.
                let header = Rect {
                    height: 1.min(area.height),
                    ..area
                };
                let body = Rect {
                    y: area.y.saturating_add(header.height),
                    height: area.height.saturating_sub(header.height),
                    ..area
                };
                let header_para = Paragraph::new(Line::from(Span::styled(
                    header_text,
                    Style::default().fg(theme.foreground),
                )));
                frame.render_widget(header_para, header);
                (body, None)
            }
        };

        // The modal's body is one box whose bottom edge is the dialog's bottom
        // edge; the hint is rendered against that edge's real width, so a
        // narrow frame drops whole items rather than half a key.
        let body_area = match status_area {
            Some(edge) => Section::plain(theme)
                .hint(&hint_text)
                .draw(edge, frame.buffer_mut()),
            None => body_area,
        };

        let split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
            .split(body_area);

        self.render_list(frame, split[0], theme, chrome);
        self.render_detail(frame, split[1], theme, chrome);
    }

    fn render_list(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>, chrome: SectionFrame) {
        let inner = match chrome {
            SectionFrame::Owned => {
                let title = format!("Items ({})", self.visible_items.len());
                Section::new(&title, theme)
                    .focused(true)
                    .draw(area, frame.buffer_mut())
            }
            SectionFrame::Hosted => area,
        };

        if self.visible_items.is_empty() {
            let empty = Line::from(Span::styled(
                "No items match the current filter",
                Style::default().fg(theme.muted),
            ));
            let empty_area = Rect::new(inner.x, inner.y, inner.width, 1);
            frame.render_widget(empty, empty_area);
            return;
        }

        let mut lines: Vec<Line> = Vec::new();
        let styles = RowStyles::new(theme).selected(
            Style::default()
                .bg(theme.selection)
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD),
        );
        paint_list_rows(
            self.visible_items.len(),
            ListPaint::new(
                self.cursor.offset(),
                self.selected_index(),
                row_budget(inner.height, 0),
            ),
            &styles,
            |i, style, out| {
                let item = &self.visible_items[i];
                let marker = match item.kind {
                    SecurityReviewPanelItemKind::Finding => {
                        let color = match item.severity {
                            Some(codegg::security::workflow::SecuritySeverity::Critical) => {
                                theme.error
                            }
                            Some(codegg::security::workflow::SecuritySeverity::High) => theme.error,
                            Some(codegg::security::workflow::SecuritySeverity::Medium) => {
                                theme.warning
                            }
                            Some(codegg::security::workflow::SecuritySeverity::Low) => {
                                theme.secondary
                            }
                            Some(codegg::security::workflow::SecuritySeverity::Info) => theme.muted,
                            None => theme.foreground,
                        };
                        Span::styled("[FINDING] ", Style::default().fg(color))
                    }
                    SecurityReviewPanelItemKind::Prompt => Span::styled(
                        "⚠ [PROMPT] ",
                        Style::default()
                            .fg(theme.warning)
                            .add_modifier(Modifier::BOLD),
                    ),
                    SecurityReviewPanelItemKind::Note => {
                        Span::styled("[NOTE] ", Style::default().fg(theme.muted))
                    }
                    SecurityReviewPanelItemKind::Preflight => {
                        Span::styled("[PREFLIGHT] ", Style::default().fg(theme.warning))
                    }
                };
                out.push(Line::from(vec![
                    marker,
                    Span::styled(item.title.clone(), style),
                ]));
            },
            &mut lines,
        );

        let items: Vec<ListItem> = lines.into_iter().map(ListItem::new).collect();
        let list = List::new(items);
        frame.render_widget(list, inner);
    }

    fn render_detail(
        &self,
        frame: &mut Frame,
        area: Rect,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        let inner = match chrome {
            SectionFrame::Owned => Section::new("Detail", theme)
                .focused(true)
                .draw(area, frame.buffer_mut()),
            SectionFrame::Hosted => area,
        };

        let Some(item) = self.selected_item() else {
            let empty = Line::from(Span::styled(
                "No item selected",
                Style::default().fg(theme.muted),
            ));
            let empty_area = Rect::new(inner.x, inner.y, inner.width, 1);
            frame.render_widget(empty, empty_area);
            return;
        };

        let mut lines: Vec<Line> = Vec::new();

        if item.kind == SecurityReviewPanelItemKind::Prompt {
            lines.push(Line::from(Span::styled(
                "⚠ Review prompt only — not a confirmed finding",
                Style::default()
                    .fg(theme.warning)
                    .add_modifier(Modifier::BOLD),
            )));
        }

        lines.push(Line::from(Span::styled(
            item.title.clone(),
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD),
        )));

        lines.push(Line::from(""));

        if let Some(path) = &item.file_path {
            let line_str = item.line.map(|l| format!(":{}", l)).unwrap_or_default();
            lines.push(Line::from(Span::styled(
                format!("Location: {}{}", path.display(), line_str),
                Style::default().fg(theme.muted),
            )));
        }
        if !item.summary.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("Summary: {}", item.summary),
                Style::default().fg(theme.foreground),
            )));
        }

        if !item.detail.is_empty() {
            lines.push(Line::from(""));
        }

        for d in &item.detail {
            let color = if d.starts_with("Severity:") || d.starts_with("Confidence:") {
                theme.secondary
            } else if d.starts_with("Category:") {
                theme.muted
            } else if d.starts_with("Recommendation:") {
                theme.success
            } else if d.starts_with("Evidence") {
                theme.secondary
            } else if d.starts_with("Not a confirmed finding") {
                theme.warning
            } else if d.starts_with("Preset:") || d.starts_with("Rationale:") {
                theme.muted
            } else {
                theme.foreground
            };
            lines.push(Line::from(Span::styled(
                d.clone(),
                Style::default().fg(color),
            )));
        }

        if let Some(hunk) = &item.hunk {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("Hunk: {}", hunk.header),
                Style::default()
                    .fg(theme.secondary)
                    .add_modifier(Modifier::BOLD),
            )));
            for hunk_line in &hunk.lines {
                let (prefix, color) = match hunk_line.kind {
                    SecurityReviewHunkLineKind::Added => ("+", theme.success),
                    SecurityReviewHunkLineKind::Removed => ("-", theme.error),
                    SecurityReviewHunkLineKind::Context => (" ", theme.muted),
                };
                let line_num = match (hunk_line.old_line, hunk_line.new_line) {
                    (Some(o), Some(n)) => format!("{:>4} {:>4}", o, n),
                    (Some(o), None) => format!("{:>4}     ", o),
                    (None, Some(n)) => format!("     {:>4}", n),
                    (None, None) => "         ".to_string(),
                };
                let is_focus = item
                    .line
                    .is_some_and(|line| hunk_line.new_line == Some(line));
                let style = if is_focus {
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(color)
                };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{line_num} {prefix} "),
                        Style::default().fg(theme.muted),
                    ),
                    Span::styled(hunk_line.text.clone(), style),
                ]));
            }
        }

        let visible_height = inner.height as usize;
        let scroll = self.detail_scroll as usize;
        let start = scroll.min(lines.len());
        let end = (start + visible_height).min(lines.len());
        let visible = if start < lines.len() {
            lines[start..end].to_vec()
        } else {
            Vec::new()
        };

        let para = Paragraph::new(visible);
        frame.render_widget(para, inner);
    }
}

/// `new()` is shaped like `Default`, so the type has one.
impl Default for SecurityReviewDialog {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::security::workflow::{SecurityReviewCommandArgs, SecurityReviewOutput};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::path::PathBuf;

    fn receipt() -> SecurityReviewReceipt {
        SecurityReviewReceipt {
            id: "receipt-1".to_string(),
            root: PathBuf::from("/workspace"),
            args: SecurityReviewCommandArgs::default(),
            output: SecurityReviewOutput {
                targets: Vec::new(),
                findings: Vec::new(),
                review_prompts: Vec::new(),
                preflight_results: Vec::new(),
                notes: Vec::new(),
                hunks: Vec::new(),
            },
            rendered_report: "security review".to_string(),
            completed_at_ms: 0,
            enriched: false,
            lsp_available: false,
            hunk_context_requested: false,
            hunk_context_available: false,
            hunk_context_executed: false,
            hunk_context_succeeded: false,
            hunk_context_requests_attempted: 0,
            hunk_context_requests_succeeded: 0,
        }
    }

    fn footer_row(width: u16, height: u16) -> String {
        let theme = Arc::new(Theme::dark());
        let mut dialog = SecurityReviewDialog::with_receipt(receipt());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw");
        let rows: Vec<String> = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol().to_string())
            .collect::<Vec<_>>()
            .chunks(width as usize)
            .map(|row| row.concat())
            .collect();
        rows.into_iter()
            .find(|row| row.contains("Esc close"))
            .unwrap_or_else(|| panic!("no footer row painted at {width}x{height}"))
    }

    #[test]
    fn the_row_is_clipped_at_an_item_boundary_not_mid_item() {
        assert!(
            footer_row(60, 15).contains("Esc close · j/k move · PgUp/PgDn page · f filter (all)"),
            "60x15 must show whole items only"
        );
        assert!(
            !footer_row(60, 15).contains("hunk nav"),
            "at a 56-column budget `]/[ hunk nav` does not fit and must be dropped whole"
        );
        let wide = footer_row(100, 30);
        assert!(
            wide.contains(
                "Esc close · j/k move · PgUp/PgDn page · f filter (all) · ]/[ hunk nav · h jump hunk"
            ),
            "100x30 must add whole items only, got {wide:?}"
        );
        assert!(
            !wide.contains("H copy hunk"),
            "at a 96-column budget `H copy hunk` no longer fits and must be dropped whole: \
             {wide:?}"
        );
        assert!(
            !wide.contains("Enter preview"),
            "`Enter preview` is the item after the one that did not fit"
        );
    }

    #[test]
    fn the_verbs_ride_the_boxes_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = SecurityReviewDialog::with_receipt(receipt());
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw");
        let rows: Vec<String> = (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect();
        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc close · j/k move · PgUp/PgDn page"),
            "the security review's verbs must ride the bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the body box's bottom border: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Esc close")),
            "a body row still carries the verbs: {rows:#?}"
        );
    }

    #[test]
    fn render_list_paints_the_cursor_window_within_the_row_budget() {
        let theme = Arc::new(Theme::dark());
        let items: Vec<SecurityReviewPanelItem> = (0..14)
            .map(|i| SecurityReviewPanelItem {
                kind: match i % 4 {
                    0 => SecurityReviewPanelItemKind::Finding,
                    1 => SecurityReviewPanelItemKind::Prompt,
                    2 => SecurityReviewPanelItemKind::Note,
                    _ => SecurityReviewPanelItemKind::Preflight,
                },
                file_path: None,
                line: None,
                title: format!("item-{i:02}"),
                severity: None,
                confidence: None,
                summary: String::new(),
                detail: Vec::new(),
                hunk: None,
            })
            .collect();
        for (width, height, selected, expect_rows) in [
            (30u16, 5u16, 1usize, 3usize),
            (60u16, 10u16, 3usize, 8usize),
        ] {
            let mut dialog = SecurityReviewDialog::new();
            dialog.all_items = items.clone();
            dialog.visible_items = items.clone();
            dialog.cursor.set_index(selected);
            assert_eq!(dialog.selected_index(), selected);
            assert_eq!(dialog.cursor.offset(), 0);

            let mut terminal =
                Terminal::new(TestBackend::new(width, height)).expect("test terminal");
            terminal
                .draw(|frame| {
                    dialog.render_list(frame, frame.area(), &theme, SectionFrame::Owned);
                })
                .expect("draw");
            let buf = terminal.backend().buffer().clone();
            let text_rows: Vec<String> = (0..height)
                .map(|y| {
                    (0..width)
                        .map(|x| buf[(x, y)].symbol().to_string())
                        .collect::<String>()
                })
                .collect();
            let selected_title = format!("item-{selected:02}");
            let selected_y = text_rows
                .iter()
                .position(|row| row.contains(&selected_title))
                .unwrap_or_else(|| {
                    panic!("selected item missing at {width}x{height}: {text_rows:?}")
                });
            let last = expect_rows - 1;
            assert!(
                text_rows
                    .iter()
                    .any(|row| row.contains(&format!("item-{last:02}"))),
                "the painted window must reach its budget at {width}x{height}: {text_rows:?}"
            );
            assert!(
                !text_rows
                    .iter()
                    .any(|row| row.contains(&format!("item-{expect_rows:02}"))),
                "a row beyond the budget must not be painted at {width}x{height}: {text_rows:?}"
            );
            let selected_x = text_rows[selected_y]
                .find(&selected_title)
                .expect("selected title column") as u16;
            let selected_cell = buf
                .cell((selected_x, selected_y as u16))
                .expect("selected title cell");
            assert_eq!(selected_cell.fg, theme.primary);
            assert_eq!(selected_cell.bg, theme.selection);
            assert!(selected_cell.modifier.contains(Modifier::BOLD));
            let plain_y = text_rows
                .iter()
                .rposition(|row| row.contains("item-00"))
                .expect("first item row");
            let plain_x = text_rows[plain_y]
                .find("item-00")
                .expect("first item column") as u16;
            let plain = buf
                .cell((plain_x, plain_y as u16))
                .expect("plain title cell");
            assert_eq!(plain.fg, theme.foreground);
            assert_ne!(plain.bg, theme.selection);
        }
    }
}
