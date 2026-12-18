use std::sync::Arc;

use crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::list_paint::{paint_list_rows, row_budget, ListPaint, RowStyles};
use super::super::scroll::ListCursor;
use super::super::section::{Section, SectionFrame};
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;

/// The verbs `ReviewMode::FileList` delivers, for the panel host to reuse.
///
/// `handle_key` also answers `↑/↓` and `Esc`; neither survives docking, so
/// neither is named. See [`HINTS_ARE_MODE_SCOPED`](ReviewMode) below for why
/// `j/k` appear here but not in [`DIFF_VIEW_HINT`].
fn file_list_hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "move").push("enter", "diff");
    hint
}

/// The key this box advertises to the panel host.
fn diff_view_hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("⌫", "back to list");
    hint
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReviewMode {
    FileList,
    DiffView,
}

#[derive(Debug, Clone)]
pub struct ReviewItem {
    pub path: String,
    pub kind: String,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Clone)]
pub struct ReviewDialog {
    pub items: Vec<ReviewItem>,
    /// One cursor for the file list: it owns both the highlighted row and the
    /// window, so the row a user sees and the row Enter opens cannot drift.
    pub cursor: ListCursor,
    pub mode: ReviewMode,
    pub diff_content: Option<(String, String)>,
    pub diff_scroll: usize,
    /// The list's painted height, read by the cursor's window arithmetic.
    visible_height: usize,
}

impl ReviewDialog {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            cursor: ListCursor::new(),
            mode: ReviewMode::FileList,
            diff_content: None,
            diff_scroll: 0,
            visible_height: 10,
        }
    }

    pub fn set_items(&mut self, items: Vec<ReviewItem>) {
        self.items = items;
        self.cursor.reset();
    }

    pub fn set_diff(&mut self, old: String, new: String) {
        self.diff_content = Some((old, new));
        self.mode = ReviewMode::DiffView;
        self.diff_scroll = 0;
    }

    pub fn selected_item(&self) -> Option<&ReviewItem> {
        self.items.get(self.cursor.index(self.items.len()))
    }

    /// Move the highlight one row. ListCursor clamps at both ends and follows
    /// with the window, so a move inside the fold never scrolls the list and a
    /// move past it never leaves the cursor off screen.
    fn select_up(&mut self) {
        self.cursor.up(self.items.len(), self.visible_height);
    }

    fn select_down(&mut self) {
        self.cursor.down(self.items.len(), self.visible_height);
    }
}

impl Component for ReviewDialog {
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
            ReviewMode::FileList => match key.code {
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
                    if let Some(item) = self.selected_item() {
                        let path = item.path.clone();
                        Some(TuiMsg::ReviewOpenDiff { path })
                    } else {
                        None
                    }
                }
                crossterm::event::KeyCode::Esc => Some(TuiMsg::CloseDialog),
                _ => None,
            },
            ReviewMode::DiffView => match key.code {
                crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k')
                    if key.modifiers.is_empty() =>
                {
                    self.diff_scroll = self.diff_scroll.saturating_sub(1);
                    None
                }
                crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j')
                    if key.modifiers.is_empty() =>
                {
                    self.diff_scroll = self.diff_scroll.saturating_add(1);
                    None
                }
                crossterm::event::KeyCode::Esc | crossterm::event::KeyCode::Backspace => {
                    self.mode = ReviewMode::FileList;
                    self.diff_content = None;
                    self.diff_scroll = 0;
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
    /// `handle_key` is mode-dispatched, so one hint cannot describe both
    /// modes: `enter` opens a diff in the file list and means nothing in the
    /// diff view, and `⌫` — the only way back that survives the host — means
    /// nothing in the file list. A single string would have to advertise one
    /// of them as dead.
    ///
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(match self.mode {
            ReviewMode::FileList => file_list_hint(),
            ReviewMode::DiffView => diff_view_hint(),
        })
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    /// The listing alone: no border, no title, no footer.
    ///
    /// The host has already painted a border, a ` Changed Files (n) ` title
    /// and the `●` focus marker into this same rect, and `render_in_panel` is
    /// handed the full rect rather than the interior, so a second border does
    /// not stack — it overwrites all three. `area` is the host's full rect, so
    /// inset by its border first.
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
        DialogType::Review
    }
}

impl ReviewDialog {
    /// The verbs this box paints on its own bottom edge: the hosted keymap
    /// plus the exit the modal owns, which leads because the edge drops whole
    /// items from its tail.
    fn footer_hint(&self) -> HintLine {
        let mut hint = HintLine::new();
        hint.push_required("Esc", "close");
        match self.mode {
            ReviewMode::FileList => {
                hint.push_line(&file_list_hint());
            }
            ReviewMode::DiffView => {
                hint.push("Esc/Backspace", "back to file list");
            }
        }
        hint
    }

    /// One body routine for both render paths, and both modes.
    ///
    /// The modal keeps its own edge; on the hosted path the host's border,
    /// title and focus marker replace a second copy, and the host's edge owns
    /// the docked column's verbs. `keymap_hint` says what a docked box does.
    ///
    /// Keeping the two modes in one routine is the point rather than tidiness:
    /// `FileList` and `DiffView` used to be two render functions with two
    /// footers between them, which is exactly the shape where one mode gets
    /// converted and the other does not.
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

        match self.mode {
            ReviewMode::FileList => {
                let inner = match chrome {
                    SectionFrame::Owned => {
                        let title = format!("Changed Files ({})", self.items.len());
                        let hint_text = self
                            .footer_hint()
                            .render(usize::from(area.width.saturating_sub(4)).max(1));
                        Section::new(&title, theme)
                            .focused(true)
                            .hint(&hint_text)
                            .draw(area, frame.buffer_mut())
                    }
                    SectionFrame::Hosted => area,
                };

                // The cursor's window is the height it was painted at, so a
                // resize cannot leave the highlighted file off the fold.
                self.visible_height = inner.height as usize;
                if self.items.is_empty() {
                    let empty = Line::from(Span::styled(
                        "No changed files",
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
                    self.items.len(),
                    ListPaint::new(
                        self.cursor.offset(),
                        self.cursor.index(self.items.len()),
                        row_budget(inner.height, 0),
                    ),
                    &styles,
                    |i, style, out| {
                        let item = &self.items[i];
                        let kind_char = match item.kind.as_str() {
                            "Created" | "Added" => "A",
                            "Deleted" => "D",
                            "Renamed" => "R",
                            _ => "M",
                        };

                        let kind_style = match item.kind.as_str() {
                            "Created" | "Added" => Style::default().fg(theme.success),
                            "Deleted" => Style::default().fg(theme.error),
                            "Renamed" => Style::default().fg(theme.warning),
                            _ => Style::default().fg(theme.foreground),
                        };

                        let stats = if item.additions > 0 || item.deletions > 0 {
                            format!(" +{}/-{}", item.additions, item.deletions)
                        } else {
                            String::new()
                        };

                        out.push(Line::from(vec![
                            Span::styled(format!("  {} ", kind_char), kind_style),
                            Span::styled(&item.path, style),
                            Span::styled(stats, Style::default().fg(theme.muted)),
                        ]));
                    },
                    &mut lines,
                );
                let items: Vec<ListItem> = lines.into_iter().map(ListItem::new).collect();
                let list = List::new(items);

                // Both paths paint the rows into the rect the frame left: the
                // modal's own edge owns the verbs, and the host's edge owns
                // the docked column's. Neither is a body row any more.
                frame.render_widget(list, inner);
            }
            ReviewMode::DiffView => {
                let inner = match chrome {
                    SectionFrame::Owned => {
                        let hint_text = self
                            .footer_hint()
                            .render(usize::from(area.width.saturating_sub(4)).max(1));
                        Section::new("Diff", theme)
                            .focused(true)
                            .hint(&hint_text)
                            .draw(area, frame.buffer_mut())
                    }
                    SectionFrame::Hosted => area,
                };

                let Some((old, new)) = &self.diff_content else {
                    let msg = Line::from(Span::styled(
                        "No diff content",
                        Style::default().fg(theme.muted),
                    ));
                    let msg_area = Rect::new(inner.x, inner.y, inner.width, 1);
                    frame.render_widget(msg, msg_area);
                    return;
                };

                let diff = similar::TextDiff::from_lines(old, new);
                let visible_lines = inner.height as usize;

                let changes: Vec<_> = diff.iter_all_changes().collect();
                self.diff_scroll = self
                    .diff_scroll
                    .min(changes.len().saturating_sub(visible_lines));
                for (y, change) in changes
                    .iter()
                    .skip(self.diff_scroll)
                    .take(visible_lines)
                    .enumerate()
                {
                    let (prefix, color) = match change.tag() {
                        similar::ChangeTag::Delete => ("-", theme.error),
                        similar::ChangeTag::Insert => ("+", theme.success),
                        similar::ChangeTag::Equal => (" ", theme.foreground),
                    };

                    let text = change.value();
                    let line_text = format!("{}{}", prefix, text);
                    let display_line = if line_text.ends_with('\n') {
                        &line_text[..line_text.len() - 1]
                    } else {
                        &line_text
                    };

                    let line = Line::from(Span::styled(
                        display_line.to_string(),
                        Style::default().fg(color),
                    ));

                    let line_area = Rect::new(inner.x, inner.y + y as u16, inner.width, 1);
                    frame.render_widget(line, line_area);
                }

                // The way back is on the box's bottom edge; the body keeps the
                // row it used to spend on it.
            }
        }
    }
}

/// These constructors lost their theme parameter when the render body stopped
/// caching one, which leaves `new()` shaped like `Default` — so it has one.
impl Default for ReviewDialog {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod dialog_frame {
    use super::*;

    fn painted(dialog: &mut ReviewDialog, width: u16, height: u16) -> Vec<String> {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Arc::new(Theme::default());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw");
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn diff_scroll_moves_both_directions_and_render_reads_a_clamped_offset() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut dialog = ReviewDialog::new();
        let new = (0..12)
            .map(|index| format!("new-{index:02}\n"))
            .collect::<String>();
        dialog.set_diff(String::new(), new);
        dialog.diff_scroll = 2;
        dialog.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert_eq!(dialog.diff_scroll, 1);
        dialog.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(dialog.diff_scroll, 2);

        let rows = painted(&mut dialog, 80, 8);
        assert!(
            rows.iter().any(|row| row.contains("new-02")),
            "the rendered window begins at its scroll offset: {rows:?}"
        );

        dialog.diff_scroll = usize::MAX;
        let rows = painted(&mut dialog, 80, 8);
        assert!(
            dialog.diff_scroll < 12 && rows.iter().any(|row| row.contains("new-11")),
            "the offset clamps to the enumerated diff rows: {rows:?}"
        );
    }

    #[test]
    fn the_list_and_diff_verbs_ride_their_bottom_edges() {
        let mut list = ReviewDialog::new();
        list.set_items(vec![ReviewItem {
            path: "src/main.rs".to_string(),
            kind: "Modified".to_string(),
            additions: 2,
            deletions: 1,
        }]);
        let rows = painted(&mut list, 80, 20);
        assert!(
            rows.iter()
                .any(|row| row.contains("src/main.rs") && row.contains("+2/-1")),
            "the review list must retain each file's diffstat: {rows:#?}"
        );
        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc close · j/k move · enter diff"),
            "the file list's verbs must ride its bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the file list's bottom border: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("enter diff")),
            "a body row still carries the file list's verbs: {rows:#?}"
        );

        let mut diff = ReviewDialog::new();
        diff.set_diff("old\n".to_string(), "new\n".to_string());
        let rows = painted(&mut diff, 80, 20);
        let last = rows.last().expect("the diff box paints at least one row");
        assert!(
            last.contains("Esc/Backspace back to file list"),
            "the diff view's only way back must ride the bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("back to file list")),
            "a body row still carries the way back: {rows:#?}"
        );
    }

    #[test]
    fn file_list_paints_the_cursor_window_within_the_row_budget() {
        use crossterm::event::{KeyCode, KeyModifiers};
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Arc::new(Theme::dark());
        for (width, height, expect_offset, expect_rows) in [
            (40u16, 8u16, 3usize, 6usize),
            (80u16, 14u16, 0usize, 12usize),
        ] {
            let mut dialog = ReviewDialog::new();
            dialog.set_items(
                (0..14)
                    .map(|i| ReviewItem {
                        path: format!("src/file-{i:02}.rs"),
                        kind: "Modified".to_string(),
                        additions: 1,
                        deletions: 1,
                    })
                    .collect(),
            );
            let _ = painted(&mut dialog, width, height);
            let key = crossterm::event::KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
            for _ in 0..8 {
                dialog.handle_key(key);
            }
            assert_eq!(dialog.cursor.index(dialog.items.len()), 8);
            assert_eq!(dialog.cursor.offset(), expect_offset);
            assert_eq!(dialog.visible_height, expect_rows);

            let mut terminal =
                Terminal::new(TestBackend::new(width, height)).expect("test terminal");
            terminal
                .draw(|frame| dialog.render(frame, frame.area(), &theme))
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
                .position(|row| row.contains("file-08.rs"))
                .unwrap_or_else(|| {
                    panic!("selected file missing at {width}x{height}: {text_rows:?}")
                });
            assert!(
                text_rows
                    .iter()
                    .any(|row| row.contains(&format!("file-{last:02}.rs"))),
                "the painted window must reach its budget at {width}x{height}: {text_rows:?}"
            );
            if first > 0 {
                assert!(
                    !text_rows.iter().any(|row| row.contains("file-00.rs")),
                    "files above the offset must stay unpainted at {width}x{height}: {text_rows:?}"
                );
            }
            let selected_x = text_rows[selected_y]
                .find("file-08.rs")
                .expect("selected file column") as u16;
            let selected = buf
                .cell((selected_x, selected_y as u16))
                .expect("selected cell");
            assert_eq!(selected.fg, theme.primary);
            assert_eq!(selected.bg, theme.selection);
            assert!(selected.modifier.contains(Modifier::BOLD));
            let plain_y = text_rows
                .iter()
                .position(|row| row.contains(&format!("file-{first:02}.rs")))
                .expect("first painted row");
            let plain_x = text_rows[plain_y]
                .find(&format!("file-{first:02}.rs"))
                .expect("plain file column") as u16;
            let plain = buf.cell((plain_x, plain_y as u16)).expect("plain cell");
            assert_eq!(plain.fg, theme.foreground);
            assert_ne!(plain.bg, theme.selection);
        }
    }
}
