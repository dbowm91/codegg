//! The /statusline box: what the bottom row shows, in the order it shows it.
//!
//! The box is a picker over the segment registry, not a second footer. It holds
//! the App's facts (so every row can show the value the row would actually
//! paint), a copy of the selection, and nothing else: toggling a row edits the
//! copy, and only Enter writes it back. That is why Esc is a real cancel and
//! not a restore path that has to remember anything - the footer never moved.
//!
//! Four gestures, three of them already the application's:
//!
//! - space toggles the highlighted element; a pinned row shows a dot and
//!   refuses the key, because the row's identity and its undo handle are not
//!   options;
//! - J/K move the highlighted element within its own slot, the same pair
//!   TaskView and TaskSchedule use to reorder;
//! - Enter commits and closes, Esc cancels, and i/a enter the shared filter
//!   grammar rather than a fourth spelling of it.
//!
//! The preview is the point of the whole box: the composed line, wrapped at the
//! box width, updated by every gesture, so a user sees the result before saving
//! it rather than after.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use ratatui::Frame;
use std::sync::Arc;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::dialog_size;
use super::super::hint_line::HintLine;
use super::super::list_filter::{KeyOutcome, ListFilter};
use super::super::section::{Section, SectionFrame};
use super::super::status_segments::{
    compose, SegmentId, Slot, StatusFacts, StatusLineSelection, SPECS,
};
use crate::app::TuiMsg;
use crate::input::InputMode;

/// Rows the preview may spend before the list starts: two lines of wrapped
/// composed text and the blank line under them.
const PREVIEW_ROWS: u16 = 3;

/// The list rows the box assumes before its first paint.
const DEFAULT_VISIBLE_ROWS: usize = 12;

/// The label column, so every value starts at the same place.
const LABEL_WIDTH: usize = 16;

/// The verbs this box owns.
fn hint_set(mode: InputMode) -> HintLine {
    let mut hint = HintLine::new();
    match mode {
        InputMode::Insert => {
            hint.push_required("Esc", "normal")
                .push("type", "filter")
                .push("Bksp", "edit")
                .push("Enter", "save");
        }
        InputMode::Normal => {
            hint.push("space", "toggle")
                .push("J/K", "move")
                .push("enter", "save")
                .push("esc", "cancel")
                .push("i", "filter");
        }
    }
    hint
}

pub struct StatusLineDialog {
    theme: Arc<Theme>,
    facts: StatusFacts,
    selection: StatusLineSelection,
    /// The selection the box opened with: Esc answers with it.
    original: StatusLineSelection,
    filter: ListFilter,
    /// The highlighted row, as a position within the filtered list.
    highlight: usize,
    /// The row budget the last paint used; a key can arrive before the box is
    /// painted, so the first paint replaces this with the height it used.
    visible_rows: usize,
    /// The first painted list row.
    offset: usize,
}

impl StatusLineDialog {
    pub fn new(theme: Arc<Theme>, facts: StatusFacts, selection: StatusLineSelection) -> Self {
        Self {
            theme,
            facts,
            original: selection.clone(),
            selection,
            filter: ListFilter::new(),
            highlight: 0,
            visible_rows: DEFAULT_VISIBLE_ROWS,
            offset: 0,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn selection(&self) -> &StatusLineSelection {
        &self.selection
    }

    /// The selection the box opened with.
    pub fn original_selection(&self) -> &StatusLineSelection {
        &self.original
    }

    /// The ids Esc sends back.
    pub fn revert_ids(&self) -> Vec<String> {
        self.original.to_ids()
    }

    /// The composed line, in selection order: the preview the box paints.
    pub fn preview_line(&self) -> String {
        let rendered = compose(&self.facts, self.selection.segments());
        if rendered.is_empty() {
            return "(no elements selected)".to_string();
        }
        rendered
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join("  ")
    }

    /// The specs the filter keeps, in table order.
    fn shown(&self) -> Vec<&'static super::super::status_segments::SegmentSpec> {
        SPECS
            .iter()
            .filter(|spec| self.filter.matches(&[spec.id, spec.label]))
            .collect()
    }

    /// The highlight, clamped to the filtered list: narrowing the filter must
    /// not leave the cursor on a row absent from the filtered list.
    fn current_highlight(&self) -> usize {
        let len = self.shown().len();
        if len == 0 {
            0
        } else {
            self.highlight.min(len - 1)
        }
    }

    fn highlighted(&self) -> Option<&'static super::super::status_segments::SegmentSpec> {
        self.shown().get(self.current_highlight()).copied()
    }

    fn step(&mut self, delta: isize) {
        let len = self.shown().len();
        if len == 0 {
            self.highlight = 0;
            return;
        }
        let next = self.highlight as isize + delta;
        self.highlight = next.clamp(0, len as isize - 1) as usize;
    }

    fn page(&mut self, delta: isize) {
        let amount = self.visible_rows.max(1) as isize;
        self.step(delta.saturating_mul(amount));
    }

    /// Toggle the highlighted element. Returns false when the row is pinned.
    fn toggle_highlighted(&mut self) -> bool {
        match self.highlighted() {
            Some(spec) => self.selection.toggle(spec.segment_id()),
            None => false,
        }
    }

    /// Move the highlighted element within its slot. Returns false at an edge.
    fn reorder(&mut self, forward: bool) -> bool {
        match self.highlighted() {
            Some(spec) => self.selection.move_within_slot(spec.segment_id(), forward),
            None => false,
        }
    }

    /// The live value for a row, or its dimmed sample when the fact is absent.
    fn value_for(&self, id: SegmentId) -> (String, bool) {
        match compose(&self.facts, &[id]).first() {
            Some(segment) => (segment.text.clone(), false),
            None => (id.spec().sample().to_string(), true),
        }
    }

    /// The rendered rows: a header per non-empty slot, then its elements.
    ///
    /// The index of each element row is returned beside the lines so the cursor
    /// window can be computed from the line a user actually sees.
    fn rows(&self) -> (Vec<Line<'static>>, Vec<usize>) {
        let shown = self.shown();
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut segment_lines: Vec<usize> = Vec::new();

        for slot in Slot::ALL {
            let members: Vec<&'static super::super::status_segments::SegmentSpec> = shown
                .iter()
                .copied()
                .filter(|spec| spec.slot == slot)
                .collect();
            if members.is_empty() {
                continue;
            }
            lines.push(Line::from(vec![Span::styled(
                slot.as_str().to_uppercase(),
                Style::default()
                    .fg(self.theme.muted)
                    .add_modifier(Modifier::BOLD),
            )]));
            for spec in members {
                segment_lines.push(lines.len());
                lines.push(self.segment_row(spec, shown.iter().position(|s| s.id == spec.id)));
            }
        }
        (lines, segment_lines)
    }

    fn segment_row(
        &self,
        spec: &'static super::super::status_segments::SegmentSpec,
        position: Option<usize>,
    ) -> Line<'static> {
        let highlighted = position == Some(self.current_highlight());
        let id = spec.segment_id();
        let selected = self.selection.contains(id);
        let (value, sample) = self.value_for(id);

        let marker = if highlighted { "\u{25b8} " } else { "  " };
        let box_cell = if spec.pinned {
            "\u{00b7} "
        } else if selected {
            "[x] "
        } else {
            "[ ] "
        };
        let label = format!("{:<width$}", spec.label, width = LABEL_WIDTH);
        let mut spans = vec![
            Span::styled(marker.to_string(), Style::default().fg(self.theme.primary)),
            Span::styled(
                box_cell.to_string(),
                Style::default().fg(if spec.pinned {
                    self.theme.muted
                } else if selected {
                    self.theme.primary
                } else {
                    self.theme.border
                }),
            ),
            Span::styled(
                label,
                if highlighted {
                    Style::default()
                        .fg(self.theme.selection_text)
                        .bg(self.theme.selection)
                } else if selected {
                    Style::default().fg(self.theme.foreground)
                } else {
                    Style::default().fg(self.theme.muted)
                },
            ),
            Span::styled(
                format!("  {value}"),
                Style::default().fg(if sample {
                    self.theme.muted
                } else {
                    self.theme.secondary
                }),
            ),
        ];
        if highlighted {
            // The row is a step, not a fill: the marker names the row and the
            // label carries the fill, so a long value stays readable.
            spans.push(Span::styled(" ", Style::default()));
        }
        Line::from(spans)
    }
}

impl Component for StatusLineDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::PreserveInsert
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        let code = key.code;
        match self.filter.handle_key(key) {
            // The Esc ladder fell all the way through: the box's cancel.
            KeyOutcome::Exit => Some(TuiMsg::StatusLineRevert {
                segments: self.revert_ids(),
            }),
            KeyOutcome::Step(delta) => {
                self.step(delta);
                None
            }
            KeyOutcome::Page(delta) => {
                self.page(delta);
                None
            }
            KeyOutcome::Handled => {
                // Enter means commit in both modes: the filter does not own it.
                if code == KeyCode::Enter {
                    return Some(TuiMsg::StatusLineCommit {
                        segments: self.selection.to_ids(),
                    });
                }
                // Insert mode owns every character, including space and the
                // reorder pair, because the user is typing a query.
                if self.filter.mode() == InputMode::Insert {
                    return None;
                }
                match code {
                    KeyCode::Char(' ') => {
                        self.toggle_highlighted();
                        None
                    }
                    KeyCode::Char('J') => {
                        self.reorder(true);
                        None
                    }
                    KeyCode::Char('K') => {
                        self.reorder(false);
                        None
                    }
                    _ => None,
                }
            }
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint_set(self.filter.mode()))
    }

    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Hosted);
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    fn preferred_area(&self, available: Rect) -> Rect {
        // The preview, the filter, three headers and one row per element, inside
        // the section's own edge, capped at 90% of the frame. The width stays the
        // legacy 60%, so the box is new in height only.
        let content = SPECS.len() as u16 + PREVIEW_ROWS + 1 + Slot::ALL.len() as u16;
        let wanted = Section::owned_height(content);
        let ceiling = (available.height as u32 * 90 / 100) as u16;
        dialog_size::preferred_rows(available, wanted.min(ceiling))
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::StatusLine
    }
}

impl StatusLineDialog {
    fn render_body(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        let hint = hint_set(self.filter.mode()).render(0);
        let inner = match chrome {
            SectionFrame::Owned => Section::new("Status line", theme)
                .focused(true)
                .hint(&hint)
                .draw(area, frame.buffer_mut()),
            SectionFrame::Hosted => Section::plain(theme)
                .frame(SectionFrame::Hosted)
                .draw(area, frame.buffer_mut()),
        };
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        let preview_height = PREVIEW_ROWS.min(inner.height);
        let preview_area = Rect {
            height: preview_height,
            ..inner
        };
        let list_area = Rect {
            y: inner.y.saturating_add(preview_height),
            height: inner.height.saturating_sub(preview_height),
            ..inner
        };

        // The preview: the composed line, wrapped so a long selection is still
        // readable before it is saved.
        let preview = Paragraph::new(Line::from(Span::styled(
            self.preview_line(),
            Style::default().fg(theme.foreground),
        )))
        .style(Style::default().bg(theme.background))
        .wrap(Wrap { trim: true });
        preview.render(preview_area, frame.buffer_mut());

        if list_area.height == 0 {
            return;
        }

        let (lines, segment_lines) = self.rows();
        let visible = list_area.height as usize;
        self.visible_rows = visible;

        // The window follows the highlighted row, which is a line in the
        // painted list rather than a position in the filtered list.
        let highlighted_line = segment_lines
            .get(self.current_highlight())
            .copied()
            .unwrap_or(0)
            .min(lines.len().saturating_sub(1));
        if highlighted_line < self.offset {
            self.offset = highlighted_line;
        } else if visible > 0 && highlighted_line >= self.offset + visible {
            self.offset = highlighted_line + 1 - visible;
        }
        let max_offset = lines.len().saturating_sub(visible);
        self.offset = self.offset.min(max_offset);

        let body: Vec<Line<'static>> = lines.into_iter().skip(self.offset).take(visible).collect();
        Paragraph::new(body)
            .style(Style::default().bg(theme.background))
            .render(list_area, frame.buffer_mut());

        // The filter row is the last line: it is the only place the box says how
        // to filter and which mode is live.
        let filter_area = Rect {
            y: inner.y.saturating_add(inner.height).saturating_sub(1),
            height: 1,
            ..inner
        };
        if filter_area.height > 0 && inner.height > preview_height {
            Paragraph::new(Line::from(self.filter.filter_row(theme, "elements")))
                .style(Style::default().bg(theme.background))
                .render(filter_area, frame.buffer_mut());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::status_segments::{default_selection, SegmentSpec};
    use crossterm::event::KeyModifiers;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::Terminal;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn facts() -> StatusFacts {
        StatusFacts {
            notices: Vec::new(),
            agent: Some("build".to_string()),
            reasoning: "minimal".to_string(),
            tasks: 3,
            tokens: "\u{2193}10 \u{2191}5".to_string(),
            context_pct: Some("75%".to_string()),
            ..StatusFacts::empty()
        }
    }

    fn dialog() -> StatusLineDialog {
        StatusLineDialog::new(
            Arc::new(Theme::dark()),
            facts(),
            StatusLineSelection::default(),
        )
    }

    fn spec(id: &str) -> &'static SegmentSpec {
        SPECS.iter().find(|spec| spec.id == id).expect("known id")
    }

    fn has(selection: &StatusLineSelection, id: &str) -> bool {
        selection.contains(SegmentId::parse(id).expect("known id"))
    }

    #[test]
    fn footer_follows_filter_mode() {
        let mut dialog = dialog();
        let normal = dialog.keymap_hint_line().expect("footer").render(0);
        assert!(normal.contains("space toggle") && normal.contains("J/K move"));

        dialog.handle_key(key(KeyCode::Char('i')));
        let insert = dialog.keymap_hint_line().expect("footer").render(0);
        assert!(insert.contains("Esc normal") && insert.contains("Bksp edit"));
        assert!(insert.contains("type filter"));
        assert!(!insert.contains("space toggle") && !insert.contains("J/K move"));
    }

    fn render(dialog: &mut StatusLineDialog, width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        let theme = Arc::clone(&dialog.theme);
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("a TestBackend draw cannot fail");
        terminal.backend().buffer().clone()
    }

    fn screen(buf: &Buffer) -> String {
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| {
                        buf.cell((x, y))
                            .map(|cell| cell.symbol().to_string())
                            .unwrap_or_default()
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn control_u_and_control_d_page_the_rendered_status_line_list() {
        let mut dialog = dialog();
        let _ = render(&mut dialog, 90, 18);

        dialog.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        let down = screen(&render(&mut dialog, 90, 18));
        assert!(
            !down.contains("▸ · Status"),
            "Ctrl+D must move the visible highlight past the first row: {down}"
        );

        dialog.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        let up = screen(&render(&mut dialog, 90, 18));
        assert!(
            up.contains("▸ · Status"),
            "Ctrl+U must page the visible highlight back to the first row: {up}"
        );
        assert_ne!(up, down, "Ctrl+U must move the visible list window");
    }

    #[test]
    fn space_toggles_the_highlighted_row() {
        let mut dialog = dialog();
        // Walk to the model row (off by default).
        let shown = dialog.shown();
        let position = shown
            .iter()
            .position(|spec| spec.id == "model")
            .expect("the model row is listed");
        dialog.highlight = position;
        assert!(!has(dialog.selection(), "model"));

        assert_eq!(dialog.handle_key(key(KeyCode::Char(' '))), None);
        assert!(has(dialog.selection(), "model"), "space must tick the row");

        assert_eq!(dialog.handle_key(key(KeyCode::Char(' '))), None);
        assert!(
            !has(dialog.selection(), "model"),
            "a second space must untick it"
        );
    }

    #[test]
    fn a_pinned_row_refuses_the_toggle_key() {
        let mut dialog = dialog();
        let shown = dialog.shown();
        let position = shown
            .iter()
            .position(|spec| spec.id == "status")
            .expect("the status row is listed");
        dialog.highlight = position;
        let before = dialog.selection().to_vec();

        assert_eq!(dialog.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(
            dialog.selection().to_vec(),
            before,
            "the pinned status element must not be removable"
        );

        dialog.highlight = shown
            .iter()
            .position(|spec| spec.id == "undo")
            .expect("the undo row is listed");
        assert_eq!(dialog.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(
            dialog.selection().to_vec(),
            before,
            "the pinned undo notice must not be removable"
        );
        assert!(spec("status").pinned && spec("undo").pinned);
    }

    #[test]
    fn the_reorder_pair_moves_the_row_inside_its_slot() {
        let mut dialog = dialog();
        let shown = dialog.shown();
        dialog.highlight = shown
            .iter()
            .position(|spec| spec.id == "agent")
            .expect("the agent row is listed");
        let before = dialog.selection().to_vec();

        assert_eq!(dialog.handle_key(key(KeyCode::Char('J'))), None);
        let after = dialog.selection().to_vec();
        assert_ne!(after, before, "J must move the element");
        assert_eq!(
            after.iter().position(|id| id.as_str() == "agent"),
            Some(
                before
                    .iter()
                    .position(|id| id.as_str() == "agent")
                    .unwrap_or(0)
                    + 1
            ),
            "agent moved one place later inside the middle slot"
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('K'))),
            None,
            "K is always consumed by the box"
        );
        assert_eq!(dialog.selection().to_vec(), before, "K must undo J's move");
    }

    #[test]
    fn enter_commits_the_selection_and_escape_returns_the_original() {
        let mut dialog = dialog();
        let original = dialog.selection().to_vec();

        let shown = dialog.shown();
        dialog.highlight = shown
            .iter()
            .position(|spec| spec.id == "cost")
            .expect("the cost row is listed");
        dialog.handle_key(key(KeyCode::Char(' ')));
        assert!(has(dialog.selection(), "cost"), "the row was ticked");

        let committed = dialog.handle_key(key(KeyCode::Enter));
        match committed {
            Some(TuiMsg::StatusLineCommit { segments }) => {
                assert!(
                    segments.iter().any(|id| id == "cost"),
                    "the commit must carry the ticked element: {segments:?}"
                );
            }
            other => panic!("Enter must commit, got {other:?}"),
        }

        // Esc answers with the selection the box opened with, not the edited one.
        let mut second = StatusLineDialog::new(
            Arc::new(Theme::dark()),
            facts(),
            StatusLineSelection::from_stored(Some(
                &StatusLineSelection::from_ids(
                    &original
                        .iter()
                        .map(|id| id.as_str().to_string())
                        .collect::<Vec<_>>(),
                )
                .stored(),
            )),
        );
        let shown = second.shown();
        second.highlight = shown
            .iter()
            .position(|spec| spec.id == "cost")
            .expect("the cost row is listed");
        second.handle_key(key(KeyCode::Char(' ')));
        assert!(has(second.selection(), "cost"));

        // The filter ladder: Insert to Normal keeps the query, Normal with a
        // query clears it, and only the third Esc is the box's cancel.
        let reverted = second.handle_key(key(KeyCode::Esc));
        assert_eq!(
            reverted,
            Some(TuiMsg::StatusLineRevert {
                segments: second.revert_ids()
            }),
            "Esc must cancel the box"
        );
        assert!(
            second.revert_ids() == second.original_selection().to_ids()
                && !second.revert_ids().iter().any(|id| id == "cost"),
            "the revert must not carry the element the box added"
        );
    }

    #[test]
    fn the_preview_updates_on_every_toggle() {
        let mut dialog = dialog();
        assert_eq!(
            dialog.preview_line(),
            "idle  build  minimal  tasks 3  \u{2193}10 \u{2191}5 75%",
            "the preview is the composed line, in selection order"
        );
        let shown = dialog.shown();
        dialog.highlight = shown
            .iter()
            .position(|spec| spec.id == "tasks")
            .expect("the tasks row is listed");
        dialog.handle_key(key(KeyCode::Char(' ')));
        assert_eq!(
            dialog.preview_line(),
            "idle  build  minimal  \u{2193}10 \u{2191}5 75%",
            "unticking an element must drop it from the preview immediately"
        );
    }

    #[test]
    fn the_filter_narrows_by_id_and_label_and_the_filter_keys_are_not_gestures() {
        let mut dialog = dialog();
        // i enters the filter and the next spaces are text, not toggles.
        dialog.handle_key(key(KeyCode::Char('i')));
        assert_eq!(dialog.filter.mode(), InputMode::Insert);
        let before = dialog.selection().to_vec();
        dialog.handle_key(key(KeyCode::Char(' ')));
        assert_eq!(
            dialog.selection().to_vec(),
            before,
            "a space typed into the filter must not toggle a row"
        );
        assert_eq!(dialog.filter.query(), " ");

        dialog.filter.clear();
        for ch in "rea".chars() {
            dialog.handle_key(key(KeyCode::Char(ch)));
        }
        let shown: Vec<&str> = dialog.shown().iter().map(|spec| spec.id).collect();
        assert_eq!(
            shown,
            vec!["reasoning"],
            "the filter narrows by id: {shown:?}"
        );
    }

    #[test]
    fn the_painted_box_lists_the_sections_the_values_and_the_preview() {
        let mut dialog = dialog();
        let buf = render(&mut dialog, 90, 30);
        let text = screen(&buf);

        assert!(text.contains("Status Line"), "the box names itself: {text}");
        assert!(text.contains("LEFT") && text.contains("MIDDLE") && text.contains("RIGHT"));
        assert!(text.contains("build"), "a live value is shown: {text}");
        assert!(
            text.contains("\u{00b7}"),
            "a pinned row shows the refusal marker: {text}"
        );
        assert!(text.contains("[x] "), "a selected row is ticked: {text}");
        assert!(
            text.contains("minimal"),
            "the preview and the reasoning row both carry the level: {text}"
        );
    }

    #[test]
    fn the_box_is_taller_than_the_legacy_default_but_respects_the_ceiling() {
        let dialog = dialog();
        let screen_rect = Rect::new(0, 0, 100, 40);
        let rect = dialog.preferred_area(screen_rect);
        assert_eq!(
            rect.width,
            dialog_size::preferred_rows(screen_rect, rect.height).width,
            "the box keeps the legacy 60% width"
        );
        assert!(
            rect.height > dialog_size::legacy_height(screen_rect),
            "the box sets its own height: {}",
            rect.height
        );
        assert!(
            rect.height <= 36,
            "the box may not claim more than 90% of the frame: {}",
            rect.height
        );
        let tiny = Rect::new(0, 0, 40, 8);
        assert!(
            dialog.preferred_area(tiny).height <= 7,
            "on a short frame the ceiling wins over the wanted height"
        );
    }

    #[test]
    fn a_hostile_height_still_paints_the_filter_row() {
        let mut dialog = dialog();
        let buf = render(&mut dialog, 60, 8);
        let text = screen(&buf);
        assert!(
            text.contains("NOR") || text.contains("INS"),
            "the mode badge must stay on screen at the shortest usable height: {text}"
        );
    }

    #[test]
    fn the_default_selection_is_what_the_box_opens_with() {
        let dialog = dialog();
        assert_eq!(
            dialog.selection().to_vec(),
            default_selection(),
            "the box opens on the selection the footer is painting"
        );
        assert!(has(dialog.selection(), "reasoning"));
    }
}
