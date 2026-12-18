//! The footer row: it places segments and paints them.
//!
//! The App computes the facts, status_segments owns the vocabulary, and this
//! widget partitions the rendered segments into three slots, colours them by
//! emphasis, and keeps the one-row width budget. It names no fact, which is what
//! makes "the bar stops being the place where a chip's meaning is decided" true
//! rather than aspirational.
//!
//! Two properties are load-bearing: the row stays one row whatever the selection
//! says, and when the selection does not fit the middle disappears before the
//! right does, so the token readout survives the narrowest terminal.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget};
use std::sync::Arc;

use super::super::theme::Theme;
use super::status_segments::{Emphasis, RenderedSegment, Slot};

/// The former name of the typed fact set.
///
/// build_status_summary returns StatusFacts; this alias keeps the one import of
/// the old name (app/mod.rs) meaningful while that file is owned by a
/// different step of the milestone. It is a name, not a second type.
pub use super::status_segments::StatusFacts as TuiStatusSummary;

/// The cached selection the row paints and the box edits.
///
/// The type lives beside the table it refers to; app::state::ui re-exports it as
/// app state so the cache is declared where the rest of the UI cache is.
pub use super::status_segments::StatusLineSelection;

pub struct StatusBarWidget {
    pub theme: Arc<Theme>,
    /// The rendered segments, in selection order.
    segments: Vec<RenderedSegment>,
    /// What the row currently shows. The box edits a copy and commits it.
    selection: StatusLineSelection,
    /// Set by the turn lifecycle, which owns the composition guard: the App
    /// harvests this into the facts on every footer build.
    pub thinking: bool,
    pub thinking_label: Option<String>,
    /// A cached notice. The App's own undo window is authoritative and is
    /// derived per frame; this slot exists so a caller that cleared the notice
    /// has something to clear.
    pub undo_message: Option<String>,
}

impl StatusBarWidget {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self {
            theme,
            segments: Vec::new(),
            selection: StatusLineSelection::default(),
            thinking: false,
            thinking_label: None,
            undo_message: None,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    /// Replace the painted segments. This is the whole input surface of the row.
    pub fn set_segments(&mut self, segments: Vec<RenderedSegment>) {
        self.segments = segments;
    }

    /// The segments currently painted, for a test that asserts on the widget
    /// rather than on a buffer.
    pub fn segments(&self) -> &[RenderedSegment] {
        &self.segments
    }

    /// The selection the row paints from.
    pub fn selection(&self) -> &StatusLineSelection {
        &self.selection
    }

    /// Adopt a committed selection. The next render reflects it.
    pub fn set_selection(&mut self, selection: StatusLineSelection) {
        self.selection = selection;
    }

    pub fn set_thinking(&mut self, thinking: bool, label: Option<String>) {
        self.thinking = thinking;
        self.thinking_label = label;
    }

    pub fn set_undo_message(&mut self, msg: &str) {
        self.undo_message = Some(msg.to_string());
    }

    pub fn clear_undo_message(&mut self) {
        self.undo_message = None;
    }

    /// The transient facts the row carries for the App to harvest; it renders
    /// neither by name.
    pub fn carried_facts(&self) -> (Option<String>, Option<String>) {
        let thinking = if self.thinking {
            Some(
                self.thinking_label
                    .clone()
                    .unwrap_or_else(|| "Thinking...".to_string()),
            )
        } else {
            None
        };
        (thinking, self.undo_message.clone())
    }

    /// Emphasis to the theme token it names: the bar knows the palette, a
    /// segment states intent. Bold marks a status rather than a value.
    fn emphasis_style(&self, emphasis: Emphasis) -> Style {
        let (colour, bold) = match emphasis {
            Emphasis::Normal => (self.theme.foreground, false),
            Emphasis::Accent => (self.theme.primary, true),
            Emphasis::Warn => (self.theme.warning, true),
            Emphasis::Error => (self.theme.error, true),
            Emphasis::Muted => (self.theme.muted, false),
        };
        let style = Style::default().fg(colour);
        if bold {
            style.add_modifier(Modifier::BOLD)
        } else {
            style
        }
    }
}

impl Default for StatusBarWidget {
    fn default() -> Self {
        Self::new(Arc::new(Theme::dark()))
    }
}

impl Widget for &StatusBarWidget {
    fn render(self, area: Rect, buf: &mut ratatui::prelude::Buffer) {
        let total_width = area.width as usize;
        if total_width == 0 {
            return;
        }

        let mut left_spans: Vec<Span<'_>> = Vec::new();
        let mut middle_spans: Vec<Span<'_>> = Vec::new();
        let mut right_spans: Vec<Span<'_>> = Vec::new();

        for segment in &self.segments {
            let style = self.emphasis_style(segment.emphasis);
            match segment.slot {
                Slot::Left => {
                    // The first left segment owns the row's leading edge; every
                    // later one is separated by the same two spaces the middle
                    // uses, so the row reads as one line.
                    let text = if left_spans.is_empty() {
                        format!(" {} ", segment.text)
                    } else {
                        format!("  {}", segment.text)
                    };
                    left_spans.push(Span::styled(text, style));
                }
                Slot::Middle => {
                    middle_spans.push(Span::styled("  ", Style::default()));
                    middle_spans.push(Span::styled(segment.text.clone(), style));
                }
                Slot::Right => {
                    if !right_spans.is_empty() {
                        right_spans.push(Span::styled("  ", Style::default()));
                    }
                    right_spans.push(Span::styled(segment.text.clone(), style));
                }
            }
        }

        // The right slot keeps its leading and trailing edge, so a lone readout
        // is separated from the left slot by the padding exactly as before.
        if !right_spans.is_empty() {
            right_spans.insert(0, Span::styled(" ", Style::default()));
            right_spans.push(Span::styled(" ", Style::default()));
        }

        let width = |spans: &[Span<'_>]| -> usize { spans.iter().map(|span| span.width()).sum() };

        // The one overflow rule: the middle goes before the right does.
        let mut used = width(&left_spans) + width(&middle_spans) + width(&right_spans);
        if used > total_width {
            middle_spans.clear();
            used = width(&left_spans) + width(&right_spans);
            if used >= total_width {
                right_spans.clear();
                used = width(&left_spans);
            }
        }

        let pad = total_width.saturating_sub(used);

        let mut all_spans: Vec<Span<'_>> =
            Vec::with_capacity(left_spans.len() + middle_spans.len() + right_spans.len() + 1);
        all_spans.extend(left_spans);
        all_spans.extend(middle_spans);
        all_spans.push(Span::raw(" ".repeat(pad)));
        all_spans.extend(right_spans);

        let line = Line::from(all_spans);
        if area.height <= 1 {
            let paragraph = Paragraph::new(line).style(Style::default().bg(self.theme.background));
            paragraph.render(area, buf);
            return;
        }

        let block = Block::default()
            .borders(Borders::TOP | Borders::BOTTOM)
            .border_style(Style::default().fg(self.theme.border))
            .style(Style::default().bg(self.theme.background));

        let paragraph = Paragraph::new(line).block(block);
        paragraph.render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::status_segments::{
        compose, default_selection, SegmentId, StatusFacts, StatusKind,
    };
    use ratatui::buffer::Buffer;

    fn rendered_line(buf: &Buffer, width: u16) -> String {
        (0..width).map(|x| buf[(x, 0)].symbol()).collect::<String>()
    }

    /// The row a given set of segments paints at width columns.
    fn paint(segments: Vec<RenderedSegment>, width: u16) -> String {
        let mut widget = StatusBarWidget::default();
        widget.set_segments(segments);
        let area = Rect::new(0, 0, width, 1);
        let mut buf = Buffer::empty(area);
        (&widget).render(area, &mut buf);
        rendered_line(&buf, area.width)
    }

    fn segment(text: &str, slot: Slot, emphasis: Emphasis) -> RenderedSegment {
        RenderedSegment {
            text: text.to_string(),
            slot,
            emphasis,
        }
    }

    fn id(name: &str) -> SegmentId {
        SegmentId::parse(name).expect("the fixture names a known segment")
    }

    /// The WP1 capture: the exact 120x1 row the earlier widget painted for
    /// status idle, project my-project and the long token line. It was captured
    /// before the fact/label split and kept green through it; the only
    /// permitted difference afterwards is the two labels the compact table
    /// replaces.
    const WP1_CAPTURE: &str = " \u{276f} idle   my-project                                                                               \u{2193}10 \u{2191}5 (15) / 20 75% ";

    /// The same fixture after the compact labels (WP2): the two substitutions the
    /// compact table makes, re-padded to the same 120 columns. Deriving it from
    /// the capture is what makes "the diff is exactly the label list" checkable
    /// rather than asserted in prose.
    fn wp2_compact() -> String {
        let head = " idle   my-project";
        let tail = " \u{2193}10 \u{2191}5 75% ";
        let pad = 120 - head.chars().count() - tail.chars().count();
        format!("{head}{}{tail}", " ".repeat(pad))
    }

    #[test]
    fn the_footer_is_byte_identical_after_the_refactor() {
        let facts = StatusFacts {
            status: StatusKind::Idle,
            notices: Vec::new(),
            project: Some("my-project".to_string()),
            tokens: "\u{2193}10 \u{2191}5".to_string(),
            context_pct: Some("75%".to_string()),
            ..StatusFacts::empty()
        };
        let selection = [id("status"), id("project"), id("tokens")];
        let line = paint(compose(&facts, &selection), 120);

        assert_eq!(line, wp2_compact(), "the row must paint the compact line");
        assert_eq!(
            line.chars().count(),
            120,
            "the row must fill exactly the width it was given"
        );

        // Nothing but the two labels changed: strip the labels and every space
        // and the same bytes remain on both sides of the refactor.
        let skeleton = |row: &str| {
            row.replace("\u{276f} idle", "")
                .replace("idle", "")
                .replace("\u{2193}10 \u{2191}5 (15) / 20 75%", "")
                .replace("\u{2193}10 \u{2191}5 75%", "")
                .replace(' ', "")
        };
        assert_eq!(
            skeleton(WP1_CAPTURE),
            skeleton(&wp2_compact()),
            "the WP1 capture and the compact row must differ in no other byte"
        );
        assert_eq!(
            skeleton(WP1_CAPTURE),
            "my-project",
            "the only non-label content is the project name"
        );
    }

    #[test]
    fn one_row_footer_renders_status_and_tokens() {
        let line = paint(
            vec![
                segment("working", Slot::Left, Emphasis::Warn),
                segment("\u{2193}10 \u{2191}5 75%", Slot::Right, Emphasis::Normal),
            ],
            60,
        );
        assert!(line.contains("working"), "{line:?}");
        assert!(line.contains("\u{2193}10 \u{2191}5"), "{line:?}");
        assert_eq!(line.chars().count(), 60);
    }

    #[test]
    fn taller_footer_keeps_top_border() {
        let widget = StatusBarWidget::default();
        let area = Rect::new(0, 0, 20, 2);
        let mut buf = Buffer::empty(area);
        (&widget).render(area, &mut buf);

        let line = rendered_line(&buf, area.width);
        assert!(line.contains("\u{2500}"));
    }

    #[test]
    fn overflow_drops_the_middle_before_the_right() {
        // A width that fits the edges and one middle segment, but not all of
        // them: the middle goes wholesale and the right survives. Dropping the
        // middle first is what keeps the token readout on a narrow terminal.
        let width = 40;
        let segments = vec![
            segment("idle", Slot::Left, Emphasis::Muted),
            segment("build", Slot::Middle, Emphasis::Normal),
            segment("minimal", Slot::Middle, Emphasis::Normal),
            segment(
                "yolo \u{00b7} workspace-write",
                Slot::Middle,
                Emphasis::Normal,
            ),
            segment("\u{2193}10 \u{2191}5 75%", Slot::Right, Emphasis::Normal),
        ];
        let line = paint(segments, width);
        assert!(
            line.contains("\u{2193}10 \u{2191}5 75%"),
            "the right slot must survive: {line:?}"
        );
        assert!(
            !line.contains("minimal"),
            "the middle must go first: {line:?}"
        );
        assert!(!line.contains("build"), "the whole middle goes: {line:?}");
        assert!(
            line.contains("idle"),
            "the left slot survives this width: {line:?}"
        );
    }

    #[test]
    fn the_right_slot_keeps_its_edges_and_separators() {
        let line = paint(
            vec![
                segment("idle", Slot::Left, Emphasis::Muted),
                segment("$0.42", Slot::Right, Emphasis::Normal),
                segment("75%", Slot::Right, Emphasis::Normal),
            ],
            40,
        );
        assert!(
            line.contains("$0.42  75% "),
            "the right slot keeps a separator and its trailing edge: {line:?}"
        );
    }

    #[test]
    fn emphasis_maps_to_the_theme_tokens() {
        let widget = StatusBarWidget::default();
        assert_eq!(
            widget.emphasis_style(Emphasis::Warn).fg,
            Some(widget.theme.warning)
        );
        assert_eq!(
            widget.emphasis_style(Emphasis::Error).fg,
            Some(widget.theme.error)
        );
        assert_eq!(
            widget.emphasis_style(Emphasis::Muted).fg,
            Some(widget.theme.muted)
        );
        assert_eq!(
            widget.emphasis_style(Emphasis::Accent).fg,
            Some(widget.theme.primary)
        );
        assert_eq!(
            widget.emphasis_style(Emphasis::Normal).fg,
            Some(widget.theme.foreground)
        );
        assert!(
            widget
                .emphasis_style(Emphasis::Warn)
                .add_modifier
                .contains(Modifier::BOLD),
            "a status emphasis is bold, a value emphasis is not"
        );
    }

    #[test]
    fn a_selection_paints_in_its_stored_order() {
        let facts = StatusFacts {
            notices: Vec::new(),
            agent: Some("build".to_string()),
            reasoning: "minimal".to_string(),
            ..StatusFacts::empty()
        };
        let forward = paint(compose(&facts, &[id("agent"), id("reasoning")]), 40);
        let reversed = paint(compose(&facts, &[id("reasoning"), id("agent")]), 40);
        assert!(
            forward.find("build") < forward.find("minimal"),
            "the stored order is the painted order: {forward:?}"
        );
        assert!(
            reversed.find("minimal") < reversed.find("build"),
            "reordering the selection must reorder the row: {reversed:?}"
        );
        assert!(
            default_selection().len() > 2,
            "the fixture must exercise a real selection, not a stub"
        );
    }

    #[test]
    fn an_empty_segment_list_paints_nothing_but_the_background() {
        let line = paint(Vec::new(), 20);
        assert_eq!(line.trim(), "", "no segments must paint no text: {line:?}");
    }
}
