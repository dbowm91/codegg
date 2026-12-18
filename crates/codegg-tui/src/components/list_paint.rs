//! One row painter and one row budget for every list box.
//!
//! A list box in this crate is three parts: a filter
//! (`components::list_filter::ListFilter`), a cursor
//! (`components::scroll::ListCursor`) and a row painter (this module). The
//! painter exists because every hand-written loop repeated the same two
//! things — the scroll skip and the selected-row style — and a box that
//! re-derived them could paint a window the cursor driving it did not agree
//! with.
//!
//! The painter composes the visible window; it does not write into a buffer.
//! That split is deliberate: a `Paragraph` owns wrapping, and painting spans
//! straight into a `Buffer` would clip a long line instead of wrapping it,
//! which is a rendering change rather than a refactor. Callers append the
//! rows to their own `Vec<Line>` and render that once.

use ratatui::style::Style;
use ratatui::text::Line;

use crate::theme::Theme;

/// The rows a list body may paint: its height less the chrome it draws.
///
/// Clamped at zero rather than wrapping: a docked panel can hand a box less
/// height than its fixed rows, and a budget that wrapped would paint a list
/// into every row of the screen.
pub(crate) fn row_budget(area_height: u16, chrome_rows: u16) -> usize {
    usize::from(area_height.saturating_sub(chrome_rows))
}

/// Where the visible window starts, which row is the cursor, and how many
/// lines the body may spend.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ListPaint {
    /// Rows above this index are scrolled out and never written.
    pub(crate) offset: usize,
    /// The cursor row, as an index into the whole list, not the window.
    pub(crate) selected: usize,
    /// Lines the body may spend. The painter stops before it paints past it.
    pub(crate) budget: usize,
}

impl ListPaint {
    pub(crate) fn new(offset: usize, selected: usize, budget: usize) -> Self {
        Self {
            offset,
            selected,
            budget,
        }
    }
}

/// The two styles a row can be painted with.
///
/// `selected` is a theme token, never a constant: a selected row is a filled
/// surface, so its foreground has to read against that fill.
pub(crate) struct RowStyles {
    selected: Style,
    plain: Style,
}

impl RowStyles {
    /// The theme's selection style over its foreground.
    pub(crate) fn new(theme: &Theme) -> Self {
        Self {
            selected: theme.selection_style(),
            plain: Style::default().fg(theme.foreground),
        }
    }

    pub(crate) fn selected(mut self, style: Style) -> Self {
        self.selected = style;
        self
    }

    /// The style for one row: the selection token when it is the cursor row,
    /// otherwise the plain style.
    pub(crate) fn style(&self, is_selected: bool) -> Style {
        if is_selected {
            self.selected
        } else {
            self.plain
        }
    }
}

/// Paint the visible window of a list: skip everything above `offset`, stop
/// before the budget, and tell the writer which row it is painting and how.
///
/// Returns the number of rows painted. It never reads past `rows` and never
/// starts a row once the budget is spent, so a shortened list (a roster
/// reloaded mid-render) cannot be indexed out of bounds.
pub(crate) fn paint_list_rows<'a, F>(
    rows: usize,
    paint: ListPaint,
    styles: &RowStyles,
    mut write: F,
    out: &mut Vec<Line<'a>>,
) -> usize
where
    F: FnMut(usize, Style, &mut Vec<Line<'a>>),
{
    let mut painted = 0;
    let mut index = paint.offset.min(rows);
    while index < rows && out.len() < paint.budget {
        let is_selected = index == paint.selected;
        write(index, styles.style(is_selected), out);
        index += 1;
        painted += 1;
    }
    painted
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    /// A row whose text is its index, so a painted window can be read back.
    fn rows(count: usize) -> Vec<Line<'static>> {
        (0..count)
            .map(|index| Line::from(format!("row{index}")))
            .collect()
    }

    fn style_of(theme: &Theme) -> RowStyles {
        RowStyles::new(theme).selected(Style::default().fg(Color::Red))
    }

    /// The painter over one `Line` per row.
    fn paint_lines<'a>(
        rows: &[Line<'a>],
        paint: ListPaint,
        styles: &RowStyles,
        out: &mut Vec<Line<'a>>,
    ) -> usize {
        paint_list_rows(
            rows.len(),
            paint,
            styles,
            |index, style, out| {
                let mut line = rows[index].clone();
                line.style = style;
                out.push(line);
            },
            out,
        )
    }

    #[test]
    fn the_painter_marks_the_cursor_row_once_and_stops_at_the_budget() {
        // Five rows, a three-line viewport, the cursor on the second: the
        // window is rows 0..3, and exactly one of them carries the selection
        // style. The two rows below the viewport are never written.
        let source = rows(5);
        let styles = style_of(&Theme::dark());
        let mut out = Vec::new();
        let painted = paint_lines(&source, ListPaint::new(0, 1, 3), &styles, &mut out);

        assert_eq!(
            painted, 3,
            "the viewport is three lines, not the whole list"
        );
        assert_eq!(out.len(), 3, "a row below the viewport was painted");
        let selected: Vec<usize> = out
            .iter()
            .enumerate()
            .filter(|(_, line)| line.style.fg == Some(Color::Red))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(selected, vec![1], "the cursor row is marked exactly once");
        assert!(
            out.iter().all(|line| line.spans[0].content != "row3"),
            "a row past the budget reached the output"
        );
    }

    #[test]
    fn the_painter_skips_rows_above_the_offset_and_clamps_a_stale_offset() {
        // The offset is where the window starts; an offset past the end paints
        // nothing rather than panicking, which is the state a list shortened
        // under a scrolled cursor leaves behind.
        let source = rows(4);
        let styles = style_of(&Theme::dark());

        let mut out = Vec::new();
        let painted = paint_lines(&source, ListPaint::new(2, 2, 10), &styles, &mut out);
        assert_eq!(painted, 2, "the window starts at the offset");
        assert_eq!(out[0].spans[0].content, "row2");
        assert_eq!(out[1].spans[0].content, "row3");

        let mut out = Vec::new();
        let painted = paint_lines(&source, ListPaint::new(9, 9, 10), &styles, &mut out);
        assert_eq!(painted, 0, "a stale offset must paint nothing");
        assert!(out.is_empty());
    }

    #[test]
    fn the_budget_is_the_authority_and_clamps_at_zero() {
        // The budget and the paint cannot disagree: once the budget is spent
        // the painter stops, so a box cannot render zero rows and no message
        // because two independent subtractions disagreed.
        let source = rows(6);
        let styles = style_of(&Theme::dark());
        let mut out = Vec::new();
        assert_eq!(
            paint_lines(&source, ListPaint::new(0, 0, 0), &styles, &mut out),
            0
        );
        assert!(out.is_empty());

        assert_eq!(row_budget(10, 3), 7);
        assert_eq!(row_budget(3, 3), 0);
        assert_eq!(
            row_budget(2, 5),
            0,
            "a box shorter than its chrome has no rows, not a wrapped count"
        );
    }

    /// The list boxes that moved onto the shared painter or cursor, with the
    /// source the assertion reads. A new box joins this table *and* names a
    /// helper; one that re-derives the loop fails here rather than drifting.
    const MIGRATED: &[(&str, &str)] = &[
        ("dialogs/template.rs", include_str!("dialogs/template.rs")),
        ("dialogs/review.rs", include_str!("dialogs/review.rs")),
        ("dialogs/research.rs", include_str!("dialogs/research.rs")),
        ("dialogs/queue.rs", include_str!("dialogs/queue.rs")),
        (
            "dialogs/security_review.rs",
            include_str!("dialogs/security_review.rs"),
        ),
        ("dialogs/tree.rs", include_str!("dialogs/tree.rs")),
        ("dialogs/keybind.rs", include_str!("dialogs/keybind.rs")),
        ("dialogs/theme.rs", include_str!("dialogs/theme.rs")),
    ];

    #[test]
    fn every_migrated_dialog_names_the_shared_cursor() {
        assert!(
            !MIGRATED.is_empty(),
            "an empty migration table would assert nothing"
        );
        for (path, source) in MIGRATED {
            assert!(
                source.contains("ListCursor"),
                "{path} no longer names ListCursor: a list box must not re-derive its own cursor"
            );
        }
    }

    /// Every dialog that paints its window through the shared painter.
    const PAINTED: &[(&str, &str)] = &[
        ("dialogs/template.rs", include_str!("dialogs/template.rs")),
        ("dialogs/queue.rs", include_str!("dialogs/queue.rs")),
        ("dialogs/research.rs", include_str!("dialogs/research.rs")),
        ("dialogs/review.rs", include_str!("dialogs/review.rs")),
        (
            "dialogs/security_review.rs",
            include_str!("dialogs/security_review.rs"),
        ),
    ];

    /// ListCursor dialogs whose row policy the shared painter cannot express,
    /// retained on purpose rather than forced through two styles.
    const RETAINED: &[(&str, &str)] = &[
        ("dialogs/keybind.rs", include_str!("dialogs/keybind.rs")),
        ("dialogs/tree.rs", include_str!("dialogs/tree.rs")),
        ("dialogs/theme.rs", include_str!("dialogs/theme.rs")),
    ];

    #[test]
    fn adopted_dialogs_paint_through_the_shared_painter() {
        for (path, source) in PAINTED {
            assert!(
                source.contains("paint_list_rows("),
                "{path} no longer paints through paint_list_rows"
            );
            assert!(
                !source.contains("skip(self.cursor.offset())"),
                "{path} carries a manual cursor skip beside the painter"
            );
        }
    }

    #[test]
    fn retained_dialogs_keep_their_custom_row_policy() {
        for (path, source) in RETAINED {
            assert!(
                !source.contains("paint_list_rows("),
                "{path} adopted the shared painter without updating its retention decision"
            );
        }
    }

    #[test]
    fn the_proving_dialog_paints_through_the_shared_painter() {
        // template.rs is the extraction's proof: both of its former loops are
        // one call now. The old shape is asserted absent so a later edit
        // cannot restore the scroll skip beside the painter.
        let source = MIGRATED
            .iter()
            .find(|(path, _)| *path == "dialogs/template.rs")
            .map(|(_, source)| *source)
            .expect("the proving dialog must be in the migration table");
        assert!(
            source.contains("paint_list_rows("),
            "template.rs no longer paints through paint_list_rows"
        );
        assert!(
            !source.contains("if i < scroll {"),
            "template.rs carries the scroll skip the painter replaced"
        );
    }

    #[test]
    fn every_row_shares_one_ground_and_the_cursor_keeps_the_selection_token() {
        let theme = Theme::dark();
        let styles = RowStyles::new(&theme);
        assert_eq!(
            styles.style(false),
            Style::default().fg(theme.foreground),
            "a non-cursor row is the theme foreground on the default ground"
        );
        assert_eq!(
            styles.style(true),
            theme.selection_style(),
            "the cursor row keeps the selection token"
        );
    }
}
