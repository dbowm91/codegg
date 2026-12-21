use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::prelude::Widget;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders};
use ratatui::Frame;
use similar::{ChangeTag, TextDiff};

use crate::components::hint_line::HintLine;
use crate::components::scroll::CenteredScroll;
use crate::theme::Theme;

#[derive(Debug, Clone, PartialEq)]
pub enum DiffMode {
    Inline,
    SideBySide,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub line_number_old: Option<usize>,
    pub line_number_new: Option<usize>,
    pub content: String,
    pub tag: ChangeTag,
}

#[derive(Debug)]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<DiffLine>,
}

/// Cloning a hunk is a **whole-patch copy**, which is the cost the change
/// review paid on every frame before the borrowed path existed.
///
/// The impl is written out rather than derived so the counter is attached to
/// the operation itself: a render path that reintroduces
/// `patch.hunks.clone()` is measured without a second call site anybody has
/// to remember, and a hunk list that is moved or borrowed — the shape the
/// review uses now — counts nothing. The change review borrows its state's
/// parsed patch through [`DiffViewer::render_hunks_in`].
impl Clone for DiffHunk {
    fn clone(&self) -> Self {
        crate::render_cost::count_review_hunk_copy();
        Self {
            old_start: self.old_start,
            old_count: self.old_count,
            new_start: self.new_start,
            new_count: self.new_count,
            lines: self.lines.clone(),
        }
    }
}

/// The one-row footer of the transcript's diff viewer.
///
/// `Scroll:`/`Mode:`/`Close:` were three labels, not three items; the mode is the
/// `s` item's verb because pressing `s` is what changes it.
fn viewer_footer(mode: &DiffMode) -> String {
    let target = match mode {
        DiffMode::Inline => "side-by-side",
        DiffMode::SideBySide => "inline",
    };
    HintLine::from_items(&[("Esc", "close"), ("↑↓/j/k", "scroll"), ("s", target)]).render(0)
}

/// The lines of `hunks` from `offset` onward, as one continuous sequence: the
/// offset addresses the whole diff, so `End`'s `total_lines() - 1` is the last line.
pub fn lines_from(hunks: &[DiffHunk], offset: usize) -> impl Iterator<Item = &DiffLine> {
    hunks.iter().flat_map(|hunk| hunk.lines.iter()).skip(offset)
}

#[derive(Clone)]
pub struct DiffViewer {
    pub old_content: String,
    pub new_content: String,
    pub hunks: Vec<DiffHunk>,
    pub scroll: CenteredScroll,
    pub mode: DiffMode,
    pub title: String,
    pub truncated: bool,
}

impl DiffViewer {
    pub fn new(old_content: Box<str>, new_content: Box<str>, title: Box<str>) -> Self {
        let hunks = Self::compute_diff(&old_content, &new_content);
        Self {
            old_content: old_content.to_string(),
            new_content: new_content.to_string(),
            hunks,
            scroll: CenteredScroll::new(),
            mode: DiffMode::Inline,
            title: title.to_string(),
            truncated: false,
        }
    }

    /// Build a read-only viewer from hunks that were already parsed.
    pub fn from_hunks(title: Box<str>, hunks: Vec<DiffHunk>) -> Self {
        Self {
            old_content: String::new(),
            new_content: String::new(),
            hunks,
            scroll: CenteredScroll::new(),
            mode: DiffMode::Inline,
            title: title.to_string(),
            truncated: false,
        }
    }

    /// Build a read-only viewer from one unified patch.
    pub fn from_patch(title: Box<str>, patch: &str) -> Self {
        let parsed = crate::unified_diff::parse_patch(&title, patch);
        Self {
            old_content: String::new(),
            new_content: String::new(),
            hunks: parsed.hunks,
            scroll: CenteredScroll::new(),
            mode: DiffMode::Inline,
            title: title.to_string(),
            truncated: parsed.truncated.is_some(),
        }
    }

    pub fn toggle_mode(&mut self) {
        self.mode = match self.mode {
            DiffMode::Inline => DiffMode::SideBySide,
            DiffMode::SideBySide => DiffMode::Inline,
        };
        self.scroll.reset();
    }

    fn compute_diff(old_content: &str, new_content: &str) -> Vec<DiffHunk> {
        let diff = TextDiff::from_lines(old_content, new_content);
        let mut hunks = Vec::new();
        let mut current_hunk: Option<DiffHunk> = None;
        let mut old_line = 0;
        let mut new_line = 0;

        for change in diff.iter_all_changes() {
            let tag = change.tag();
            match tag {
                ChangeTag::Delete => {
                    old_line += 1;
                    if current_hunk.is_none() {
                        current_hunk = Some(DiffHunk {
                            old_start: old_line,
                            old_count: 0,
                            new_start: new_line + 1,
                            new_count: 0,
                            lines: Vec::new(),
                        });
                    }
                    if let Some(ref mut hunk) = current_hunk {
                        hunk.old_count += 1;
                        hunk.lines.push(DiffLine {
                            line_number_old: Some(old_line),
                            line_number_new: None,
                            content: change.value().to_string(),
                            tag,
                        });
                    }
                }
                ChangeTag::Insert => {
                    new_line += 1;
                    if current_hunk.is_none() {
                        current_hunk = Some(DiffHunk {
                            old_start: old_line + 1,
                            old_count: 0,
                            new_start: new_line,
                            new_count: 0,
                            lines: Vec::new(),
                        });
                    }
                    if let Some(ref mut hunk) = current_hunk {
                        hunk.new_count += 1;
                        hunk.lines.push(DiffLine {
                            line_number_old: None,
                            line_number_new: Some(new_line),
                            content: change.value().to_string(),
                            tag,
                        });
                    }
                }
                ChangeTag::Equal => {
                    old_line += 1;
                    new_line += 1;
                    if let Some(hunk) = current_hunk.take() {
                        hunks.push(hunk);
                    }
                }
            }
        }

        if let Some(hunk) = current_hunk {
            hunks.push(hunk);
        }

        hunks
    }

    pub fn total_lines(&self) -> usize {
        self.hunks.iter().map(|h| h.lines.len()).sum()
    }

    /// Draw the viewer into `area`.
    ///
    /// `theme` is a parameter rather than a field this box refreshes when it is
    /// opened. `DiffViewer` used to cache an `Arc<Theme>` that was set once by
    /// its owner, so a `patch` view opened before a theme change kept drawing the old
    /// palette while the rest of the UI followed the new one. The owner already
    /// holds the live theme at every call site, so reading it is strictly less
    /// state — there is no path on which the value can be stale.
    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let chunks = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(3),
        ])
        .split(area);

        self.render_header(frame, chunks[0], theme);
        self.render_diff(frame, chunks[1], theme);
        self.render_footer(frame, chunks[2], theme);
    }

    fn render_header(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let mode_str = match self.mode {
            DiffMode::Inline => "Inline",
            DiffMode::SideBySide => "Side-by-Side",
        };

        let title_line = Line::from(vec![
            Span::styled("Diff: ", Style::default().fg(theme.primary)),
            Span::styled(&self.title, Style::default().fg(theme.foreground)),
            Span::raw(" | "),
            Span::styled(mode_str, Style::default().fg(theme.secondary)),
        ]);

        let header = ratatui::widgets::Paragraph::new(title_line).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Diff Viewer ")
                .border_style(Style::default().fg(theme.border)),
        );

        frame.render_widget(header, area);
    }

    fn render_diff(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.height < 1 {
            return;
        }

        let inner = area.intersection(Rect::new(
            area.x + 1,
            area.y + 1,
            area.width.saturating_sub(2),
            area.height.saturating_sub(2),
        ));

        self.render_content_in(&self.hunks, inner, frame.buffer_mut(), theme);
    }

    fn render_footer(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let info = viewer_footer(&self.mode);

        let footer = ratatui::widgets::Paragraph::new(Line::from(Span::styled(
            info,
            Style::default().fg(theme.muted),
        )))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.border)),
        );

        frame.render_widget(footer, area);
    }

    pub fn handle_scroll(&mut self, delta: isize) {
        let current = self.scroll.get() as isize;
        let new_scroll = current.saturating_add(delta).max(0) as usize;
        self.scroll.set(new_scroll);
    }

    pub fn scroll_to_bottom(&mut self) {
        let total = match self.mode {
            DiffMode::Inline => self.total_lines(),
            DiffMode::SideBySide => paired_row_count(&self.hunks),
        };
        self.scroll.set(total.saturating_sub(1));
    }
}

/// The single-border layout, as a method rather than a `Widget` impl.
///
/// It was `impl Widget for &DiffViewer` while the theme lived in a field. That
/// trait cannot carry a theme, so the only way to read the live one was to keep
/// the cache — which is the defect. An inherent method takes the theme it is
/// handed and renders byte-identically, so `ChangeReview` keeps its layout and
/// the cache goes away.
impl DiffViewer {
    /// Draw the viewer's own hunks into `area`.
    pub fn render_in(&self, area: Rect, buf: &mut ratatui::prelude::Buffer, theme: &Theme) {
        self.render_hunks_in(&self.hunks, area, buf, theme);
    }

    /// Draw `hunks` into `area` for **this viewer's** mode, scroll and title.
    ///
    /// The borrowed path exists so the change review stops cloning its
    /// parsed patch: the review state already owns the hunks, and a
    /// `Vec<DiffHunk>` built here would copy up to
    /// `MAX_REVIEW_PATCH_BYTES` on every frame. Scrolling, the side-by-side
    /// toggle and the theme are read exactly as [`Self::render_in`] reads
    /// them — that method delegates here with its own list — so the two paths
    /// cannot draw different pictures.
    pub fn render_hunks_in(
        &self,
        hunks: &[DiffHunk],
        area: Rect,
        buf: &mut ratatui::prelude::Buffer,
        theme: &Theme,
    ) {
        if area.height < 7 {
            return;
        }

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .title(" Diff Viewer ");

        let inner = block.inner(area);
        block.render(area, buf);

        let header_area = Rect::new(inner.x, inner.y, inner.width, 1);
        let mode_str = match self.mode {
            DiffMode::Inline => "Inline",
            DiffMode::SideBySide => "Side-by-Side",
        };

        let title_line = Line::from(vec![
            Span::styled("Diff: ", Style::default().fg(theme.primary)),
            Span::styled(&self.title, Style::default().fg(theme.foreground)),
            Span::raw(" | "),
            Span::styled(mode_str, Style::default().fg(theme.secondary)),
        ]);

        let header = ratatui::widgets::Paragraph::new(title_line);
        header.render(header_area, buf);

        let footer_area = Rect::new(
            inner.x,
            inner.y.saturating_add(inner.height).saturating_sub(1),
            inner.width,
            1,
        );

        let info = viewer_footer(&self.mode);

        let footer = ratatui::widgets::Paragraph::new(Line::from(Span::styled(
            info,
            Style::default().fg(theme.muted),
        )));

        footer.render(footer_area, buf);

        let content_height = inner.height.saturating_sub(2);
        if content_height == 0 {
            return;
        }

        let content_area = Rect::new(inner.x, inner.y + 1, inner.width, content_height);
        self.render_content_in(hunks, content_area, buf, theme);
    }

    /// Paint the hunk rows only, in the current mode, into `area`.
    pub fn render_content_in(
        &self,
        hunks: &[DiffHunk],
        area: Rect,
        buf: &mut ratatui::prelude::Buffer,
        theme: &Theme,
    ) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        match self.mode {
            DiffMode::Inline => {
                let visible = area.height as usize;
                for (y, line) in lines_from(hunks, self.scroll.get())
                    .take(visible)
                    .enumerate()
                {
                    let fg_color = match line.tag {
                        ChangeTag::Delete => theme.error,
                        ChangeTag::Insert => theme.success,
                        ChangeTag::Equal => theme.foreground,
                    };
                    let old_num = line
                        .line_number_old
                        .map(|n| format!("{:4}", n))
                        .unwrap_or_else(|| "    ".to_string());
                    let new_num = line
                        .line_number_new
                        .map(|n| format!("{:4}", n))
                        .unwrap_or_else(|| "    ".to_string());
                    let prefix = match line.tag {
                        ChangeTag::Delete => "-",
                        ChangeTag::Insert => "+",
                        ChangeTag::Equal => " ",
                    };
                    let content = format!("{}{} │ {}", old_num, new_num, line.content);
                    let full_line = format!("{}{}", prefix, &content[1..]);
                    let styled_line =
                        Line::from(vec![Span::styled(full_line, Style::default().fg(fg_color))]);
                    styled_line.render(Rect::new(area.x, area.y + y as u16, area.width, 1), buf);
                }
            }
            DiffMode::SideBySide => {
                if area.width < 8 {
                    return;
                }
                let left_width = area.width.saturating_sub(1) / 2;
                let sep_x = area.x + left_width;
                let right_x = sep_x + 1;
                let right_width = area.width.saturating_sub(left_width + 1);
                let offset = self.scroll.get();
                let visible = area.height as usize;
                let mut row = 0usize;
                let mut painted = 0usize;
                visit_paired_rows(hunks, |old, new| {
                    if row >= offset {
                        let y = area.y + painted as u16;
                        if let Some(line) = old {
                            paint_side_line(
                                line,
                                true,
                                Rect::new(area.x, y, left_width, 1),
                                buf,
                                theme,
                            );
                        }
                        Line::from(Span::styled("│", Style::default().fg(theme.border)))
                            .render(Rect::new(sep_x, y, 1, 1), buf);
                        if let Some(line) = new {
                            paint_side_line(
                                line,
                                false,
                                Rect::new(right_x, y, right_width, 1),
                                buf,
                                theme,
                            );
                        }
                        painted += 1;
                    }
                    row += 1;
                    painted < visible
                });
            }
        }
    }
}

fn paint_side_line(
    line: &DiffLine,
    old_side: bool,
    area: Rect,
    buf: &mut ratatui::prelude::Buffer,
    theme: &Theme,
) {
    let (number, marker, color) = if old_side {
        (
            line.line_number_old,
            if line.tag == ChangeTag::Delete {
                "-"
            } else {
                " "
            },
            if line.tag == ChangeTag::Delete {
                theme.error
            } else {
                theme.foreground
            },
        )
    } else {
        (
            line.line_number_new,
            if line.tag == ChangeTag::Insert {
                "+"
            } else {
                " "
            },
            if line.tag == ChangeTag::Insert {
                theme.success
            } else {
                theme.foreground
            },
        )
    };
    let number = number
        .map(|n| format!("{:4}", n))
        .unwrap_or_else(|| "    ".to_string());
    let text = format!("{} {} │ {}", marker, number, line.content);
    let styled = Line::from(vec![Span::styled(text, Style::default().fg(color))]);
    styled.render(area, buf);
}

fn visit_paired_rows<'a>(
    hunks: &'a [DiffHunk],
    mut visit: impl FnMut(Option<&'a DiffLine>, Option<&'a DiffLine>) -> bool,
) {
    for hunk in hunks {
        let lines = &hunk.lines;
        let mut index = 0usize;
        while index < lines.len() {
            match lines[index].tag {
                ChangeTag::Equal => {
                    if !visit(Some(&lines[index]), Some(&lines[index])) {
                        return;
                    }
                    index += 1;
                }
                ChangeTag::Delete => {
                    let start = index;
                    while index < lines.len() && lines[index].tag == ChangeTag::Delete {
                        index += 1;
                    }
                    let deletes = &lines[start..index];
                    let insert_start = index;
                    while index < lines.len() && lines[index].tag == ChangeTag::Insert {
                        index += 1;
                    }
                    let inserts = &lines[insert_start..index];
                    let count = deletes.len().max(inserts.len());
                    for row in 0..count {
                        if !visit(deletes.get(row), inserts.get(row)) {
                            return;
                        }
                    }
                }
                ChangeTag::Insert => {
                    let start = index;
                    while index < lines.len() && lines[index].tag == ChangeTag::Insert {
                        index += 1;
                    }
                    for line in &lines[start..index] {
                        if !visit(None, Some(line)) {
                            return;
                        }
                    }
                }
            }
        }
    }
}

fn paired_row_count(hunks: &[DiffHunk]) -> usize {
    let mut count = 0usize;
    visit_paired_rows(hunks, |_, _| {
        count += 1;
        true
    });
    count
}

/// Draw the read-only baseline pane beside the editable document.
///
/// `first_line` is the editor's resolved viewport top, so both panes scroll
/// together. The baseline text is owned by `DiffViewState`; the editable pane
/// never reads it.
pub fn render_baseline_pane(
    frame: &mut Frame,
    area: Rect,
    path: &str,
    baseline: &str,
    changed: &[codegg::protocol::git::GitLineRangeDto],
    first_line: usize,
    truncated: bool,
    no_changes: bool,
    theme: &Theme,
) {
    if area.width < 4 || area.height < 3 {
        return;
    }
    let title = if truncated {
        format!(" Baseline · {path} · truncated ")
    } else if no_changes {
        format!(" Baseline · {path} · no changes ")
    } else {
        format!(" Baseline · {path} (read-only) ")
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background))
        .title(title);
    let inner = block.inner(area);
    block.render(area, frame.buffer_mut());
    if inner.width == 0 || inner.height < 2 {
        return;
    }
    let content_height = inner.height.saturating_sub(1);
    let mut lines = baseline.lines().skip(first_line);
    for y in 0..content_height {
        let Some(text) = lines.next() else {
            break;
        };
        let number = first_line + y as usize + 1;
        let number_u32 = u32::try_from(number).unwrap_or(u32::MAX);
        let removed = changed
            .iter()
            .any(|range| number_u32 >= range.start && number_u32 <= range.end);
        let marker = if removed { "-" } else { " " };
        let style = Style::default().fg(if removed {
            theme.error
        } else {
            theme.foreground
        });
        let row = format!("{} {:4} │ {}", marker, number, text);
        Line::from(vec![Span::styled(row, style)]).render(
            Rect::new(inner.x, inner.y + y, inner.width, 1),
            frame.buffer_mut(),
        );
    }
    let hint_row = inner.y.saturating_add(inner.height).saturating_sub(1);
    Line::from(vec![Span::styled(
        " baseline is read-only — edit the right pane ",
        Style::default().fg(theme.muted),
    )])
    .render(
        Rect::new(inner.x, hint_row, inner.width, 1),
        frame.buffer_mut(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_cost;
    use ratatui::buffer::Buffer;

    fn area() -> Rect {
        Rect::new(0, 0, 60, 14)
    }

    /// A viewer over two hunks: an edit and an insertion.
    fn viewer() -> DiffViewer {
        DiffViewer::new(
            "alpha\nbravo\ncharlie\ndelta\n".into(),
            "alpha\nBRAVO\ncharlie\ninserted\ndelta\n".into(),
            "demo.rs".into(),
        )
    }

    fn draw(render: impl FnOnce(&mut Buffer)) -> Buffer {
        let mut buffer = Buffer::empty(area());
        render(&mut buffer);
        buffer
    }

    /// Every painted cell as one string, so a test can ask what is on screen.
    fn painted(buffer: &Buffer) -> String {
        buffer.content().iter().map(|cell| cell.symbol()).collect()
    }

    /// `End` addresses the diff, not each hunk: `total_lines() - 1` only means
    /// "the last line" if the offset is consumed once across the whole list.
    #[test]
    fn end_paints_the_tail_of_a_two_hunk_diff() {
        let theme = Theme::dark();
        let mut viewer = viewer();
        assert_eq!(viewer.hunks.len(), 2, "the fixture must have two hunks");
        let total = viewer.total_lines();
        assert_eq!(total, 3, "two lines in the first hunk, one in the second");

        viewer.scroll.set(1);
        let one = painted(&draw(|buffer| viewer.render_in(area(), buffer, &theme)));
        assert!(
            one.contains("BRAVO") && one.contains("inserted"),
            "one offset must address the whole diff, not each hunk: {one:?}"
        );

        viewer.scroll_to_bottom();
        assert_eq!(viewer.scroll.get(), total - 1, "End means the last line");
        let bottom = painted(&draw(|buffer| viewer.render_in(area(), buffer, &theme)));
        assert!(
            bottom.contains("inserted"),
            "End must paint the last line of the last hunk, not blank the pane: {bottom:?}"
        );
    }

    /// The borrowed path draws byte-identically to the owned one, in both
    /// modes and at every scroll offset the review can reach.
    ///
    /// This is the property the borrowed path must not trade away: the review
    /// copying its patch, not stopped rendering it.
    #[test]
    fn the_borrowed_render_draws_what_the_owned_one_draws() {
        let theme = Theme::dark();
        let source = viewer();
        assert!(!source.hunks.is_empty(), "the fixture must have hunks");

        for mode in [DiffMode::Inline, DiffMode::SideBySide] {
            for scroll in [0, 1, 3, 50] {
                let mut owned = source.clone();
                owned.mode = mode.clone();
                owned.scroll.set(scroll);
                let hunks: Vec<DiffHunk> = owned.hunks.clone();

                let mut borrowed = DiffViewer::new(
                    String::new().into_boxed_str(),
                    String::new().into_boxed_str(),
                    "demo.rs".into(),
                );
                borrowed.mode = mode.clone();
                borrowed.scroll.set(scroll);

                let expected = draw(|buffer| owned.render_in(area(), buffer, &theme));
                let actual =
                    draw(|buffer| borrowed.render_hunks_in(&hunks, area(), buffer, &theme));
                assert_eq!(
                    expected, actual,
                    "the borrowed render differs from the owned one in {mode:?} at scroll {scroll}"
                );
            }
        }
    }

    /// The borrowed render copies nothing: `review_hunk_copies` stays put.
    #[test]
    fn the_borrowed_render_copies_no_hunks() {
        let viewer = viewer();
        let before = render_cost::snapshot();
        let buffer = draw(|buffer| {
            viewer.render_hunks_in(&viewer.hunks, area(), buffer, &Theme::dark());
        });
        let cost = render_cost::snapshot().since(&before);
        assert!(buffer.area.width > 0, "the viewer drew something");
        assert_eq!(
            cost.review_hunk_copies, 0,
            "rendering a borrowed patch copied hunks"
        );
    }

    /// The counter is produced by the copy itself, so a reintroduced
    /// whole-patch clone cannot go unmeasured.
    #[test]
    fn copying_a_hunk_moves_the_review_copy_counter() {
        let viewer = viewer();
        let before = render_cost::snapshot();
        let copy = viewer.hunks.clone();
        let cost = render_cost::snapshot().since(&before);
        assert_eq!(
            cost.review_hunk_copies,
            copy.len() as u64,
            "one count per copied hunk"
        );
    }

    #[test]
    fn side_by_side_paints_old_on_the_left_and_new_on_the_right() {
        let theme = Theme::dark();
        let patch = "@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n";
        let mut viewer = DiffViewer::from_patch("demo.rs".into(), patch);
        viewer.mode = DiffMode::SideBySide;
        let buffer = draw(|buffer| {
            viewer.render_content_in(&viewer.hunks, area(), buffer, &theme);
        });
        let row = |y: u16| -> String {
            buffer
                .content()
                .iter()
                .skip((y as usize) * (area().width as usize))
                .take(area().width as usize)
                .map(|cell| cell.symbol())
                .collect()
        };
        let first = row(0);
        let second = row(1);
        assert!(
            first.contains("one"),
            "first row is equal context: {first:?}"
        );
        assert!(
            second.contains('│'),
            "the two panes have a separator: {second:?}"
        );
        let old_at = second.find("two").expect("old text is painted");
        let new_at = second.find("TWO").expect("new text is painted");
        assert!(old_at < new_at, "old text stays left of new: {second:?}");
        assert!(
            second[old_at + 3..new_at].contains('│'),
            "a pane separator stays between old and new: {second:?}"
        );
    }

    #[test]
    fn from_patch_builds_real_hunks_with_their_own_line_numbers() {
        let patch = "@@ -1,2 +1,3 @@\n one\n-two\n+TWO\n+THREE\n@@ -10,2 +11,2 @@\n ten\n-eleven\n+ELEVEN\n";
        let viewer = DiffViewer::from_patch("demo.rs".into(), patch);
        assert_eq!(viewer.hunks.len(), 2, "both parsed hunks are kept");
        assert_eq!(viewer.hunks[0].old_start, 1);
        assert_eq!(viewer.hunks[1].new_start, 11);
        let insert = viewer.hunks[1]
            .lines
            .iter()
            .find(|line| line.tag == ChangeTag::Insert)
            .expect("insert in the second hunk");
        assert_eq!(insert.line_number_new, Some(12));
        assert_eq!(insert.line_number_old, None);
    }

    #[test]
    fn the_baseline_pane_marks_removed_lines_and_says_it_is_read_only() {
        use codegg::protocol::git::GitLineRangeDto;
        let theme = Theme::dark();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(50, 7)).expect("terminal");
        terminal
            .draw(|frame| {
                render_baseline_pane(
                    frame,
                    frame.area(),
                    "src/lib.rs",
                    "one\ntwo\nthree\n",
                    &[GitLineRangeDto { start: 2, end: 2 }],
                    0,
                    false,
                    false,
                    &theme,
                );
            })
            .expect("draw");
        let rows: Vec<String> = terminal
            .backend()
            .buffer()
            .content()
            .chunks(50)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect();
        let all = rows.join("\n");
        assert!(rows[0].contains("Baseline"), "titled pane: {all:?}");
        assert!(rows[0].contains("src/lib.rs"));
        assert!(rows[0].contains("read-only"));
        assert!(
            rows[1].contains("     1 │ one"),
            "line 1 is unmarked: {all:?}"
        );
        assert!(
            rows[2].contains("-    2 │ two"),
            "line 2 is a removed baseline line: {all:?}"
        );
        assert!(rows[3].contains("     3 │ three"));
        assert!(all.contains("baseline is read-only"));
    }

    #[test]
    fn the_baseline_title_states_truncation_and_no_changes() {
        use codegg::protocol::git::GitLineRangeDto;
        let theme = Theme::dark();
        let rows_for = |truncated: bool, no_changes: bool| -> String {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(50, 5)).expect("term");
            terminal
                .draw(|frame| {
                    render_baseline_pane(
                        frame,
                        frame.area(),
                        "src/lib.rs",
                        "one\n",
                        &[GitLineRangeDto { start: 1, end: 1 }],
                        0,
                        truncated,
                        no_changes,
                        &theme,
                    );
                })
                .expect("draw");
            let first: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .take(50)
                .map(|cell| cell.symbol())
                .collect();
            first
        };
        assert!(rows_for(true, false).contains("truncated"));
        assert!(rows_for(false, true).contains("no changes"));
    }
}
