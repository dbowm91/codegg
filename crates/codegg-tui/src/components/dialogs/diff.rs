use std::sync::Arc;

use crossterm::event::KeyEvent;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::prelude::Widget;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::section::{Section, SectionFrame};
use crate::app::TuiMsg;
use crate::components::diff::{DiffMode, DiffViewer};
use crate::components::hint_line::HintLine;

/// The verbs this box implements, for the panel host to reuse verbatim.
///
/// `handle_key` below is the implementation and this is the advertisement.
/// `↑/↓` are deliberately absent even though `handle_key` answers them: a
/// focused panel never sees them, because `SidePanelHost::handle_key` answers
/// the arrow keys as panel directions before consulting the widget. `Esc` is
/// absent for a different reason — it is the mode switch, so it means "close"
/// in the modal box and something else in a column. `Enter` is absent for a
/// second reason — it returns `TuiMsg::CloseDialog`, and docking popped this
/// box off the modal stack before the panel adopted it, so that close has an
/// empty stack to run against and does nothing. `Home`, `End` and
/// `PgUp`/`PgDn` survive: none of them is a panel direction.
///
/// The page verb is spelled with the keys `handle_key` answers. It used to be
/// spelled `^d/^u`, which no arm of `handle_key` has ever seen — `CONTROL` is
/// not matched at all — while the footer a few rows below this hint already
/// named `PgUp/PgDn`. Two advertisements on one surface disagreeing about one
/// verb is the defect this spelling removes. Adding `CONTROL` arms instead
/// would have been a new binding on a box whose footer already named the keys
/// that work.
/// The modal footer for the current mode.
///
/// `s` is the mode toggle, so its item names the mode the press lands in rather
/// than carrying a sentence in the item slot. The exit leads because the footer
/// is clipped by the box's width.
fn diff_footer(mode: &DiffMode, budget: usize) -> String {
    let target = match mode {
        DiffMode::Inline => "side-by-side",
        DiffMode::SideBySide => "inline",
    };
    HintLine::from_items(&[
        ("Esc", "close"),
        ("j/k/↑/↓", "scroll"),
        ("PgUp/PgDn", "page"),
        ("s", target),
    ])
    .render(budget)
}

fn hint() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "scroll")
        .push("PgUp/PgDn", "page")
        .push("s", "side-by-side")
        .push("Home/End", "jump");
    hint
}

#[derive(Clone)]
pub struct DiffDialog {
    pub viewer: DiffViewer,
}

impl DiffDialog {
    pub fn new(old_content: Box<str>, new_content: Box<str>, title: Box<str>) -> Self {
        Self {
            viewer: DiffViewer::new(old_content, new_content, title),
        }
    }

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> bool {
        match key.code {
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k')
                if key.modifiers.is_empty() =>
            {
                self.viewer.handle_scroll(-1);
                true
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j')
                if key.modifiers.is_empty() =>
            {
                self.viewer.handle_scroll(1);
                true
            }
            crossterm::event::KeyCode::Char('s') if key.modifiers.is_empty() => {
                self.viewer.toggle_mode();
                true
            }
            crossterm::event::KeyCode::PageUp => {
                self.viewer.handle_scroll(-10);
                true
            }
            crossterm::event::KeyCode::PageDown => {
                self.viewer.handle_scroll(10);
                true
            }
            crossterm::event::KeyCode::Home => {
                self.viewer.scroll.reset();
                true
            }
            crossterm::event::KeyCode::End => {
                self.viewer.scroll_to_bottom();
                true
            }
            _ => false,
        }
    }

    /// A third, chrome-owning render path, kept exactly as it was.
    ///
    /// Nothing in this crate calls it — `crates/codegg-tui/src/app/modal.rs` hands the dialog
    /// to the focus manager as a `Box<dyn Component>`, so the modal and the
    /// panel both go through [`Component::render`] / [`Component::render_in_panel`]
    /// and therefore both go through [`Self::render_body`]. It is left alone
    /// rather than folded in, because folding paths is de-duplication and this
    /// milestone only owns the chrome split; whoever does that work will find
    /// it here and delete it.
    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.height < 7 {
            return;
        }

        let hint = diff_footer(&self.viewer.mode, usize::from(area.width.saturating_sub(4)));
        let inner = Section::new("Diff Viewer", theme)
            .focused(true)
            .hint(&hint)
            .draw(area, frame.buffer_mut());

        let content_height = inner.height.saturating_sub(1);
        if content_height == 0 {
            return;
        }

        let chunks =
            Layout::vertical([Constraint::Length(1), Constraint::Min(content_height)]).split(inner);

        let mode_str = match self.viewer.mode {
            DiffMode::Inline => "Inline",
            DiffMode::SideBySide => "Side-by-Side",
        };

        let title_line = Line::from(vec![
            Span::styled("Diff: ", Style::default().fg(theme.primary)),
            Span::styled(&self.viewer.title, Style::default().fg(theme.foreground)),
            Span::raw(" | "),
            Span::styled(mode_str, Style::default().fg(theme.secondary)),
        ]);

        let header = ratatui::widgets::Paragraph::new(title_line);
        frame.render_widget(header, chunks[0]);

        self.viewer
            .render_content_in(&self.viewer.hunks, chunks[1], frame.buffer_mut(), theme);
    }

    /// One diff routine for both render paths.
    ///
    /// `visible_lines` below is derived from the rect this routine is handed
    /// and `scroll_offset` from the same `CenteredScroll` the key arms move, so
    /// the window the pass paints and the window `j`/`k`/`^d`/`^u`/`Home`/`End`
    /// clamp against cannot disagree. That is why this is one routine and not
    /// two: a hosted path computing its own viewport from a different rect is
    /// how a docked box ends up with an unreachable tail and no error anywhere.
    ///
    /// Only the chrome differs. The header line — `Diff: <file> | <mode>` — is
    /// content rather than chrome, and it stays in both: the host's panel title
    /// names the panel, not the file or the mode, so a hosted column that
    /// dropped it would say neither which file it is nor which way it is laid
    /// out.
    fn render_body(&self, frame: &mut Frame, area: Rect, theme: &Theme, chrome: SectionFrame) {
        if area.height < 7 {
            return;
        }

        // The footer is a keymap, and this box's modal keymap is a lie in a
        // column: `↑/↓` and `Esc close` are the host's to answer, and `Enter`'s
        // `CloseDialog` has an empty modal stack to run against. So the owned
        // path puts the row on the bottom border, where the frame paints it and
        // it costs no body row, and the hosted path spends none of its height on
        // it at all — the verbs move to `keymap_hint`, where the host reads
        // them once for the whole panel rather than burning one row of a narrow
        // column per box.
        let hint = diff_footer(&self.viewer.mode, usize::from(area.width.saturating_sub(4)));
        let inner = match chrome {
            SectionFrame::Owned => Section::new("Diff Viewer", theme)
                .focused(true)
                .hint(&hint)
                .draw(area, frame.buffer_mut()),
            // The host owns the border, the title and the `●` in this rect
            // already, and `render_in_panel` is handed the full rect rather
            // than the interior, so a second block would overwrite all three
            // instead of stacking on them.
            SectionFrame::Hosted => area,
        };

        let content_height = inner.height.saturating_sub(1);
        if content_height == 0 {
            return;
        }

        let chunks =
            Layout::vertical([Constraint::Length(1), Constraint::Min(content_height)]).split(inner);

        let mode_str = match self.viewer.mode {
            DiffMode::Inline => "Inline",
            DiffMode::SideBySide => "Side-by-Side",
        };

        let title_line = Line::from(vec![
            Span::styled("Diff: ", Style::default().fg(theme.primary)),
            Span::styled(&self.viewer.title, Style::default().fg(theme.foreground)),
            Span::raw(" | "),
            Span::styled(mode_str, Style::default().fg(theme.secondary)),
        ]);

        let header = ratatui::widgets::Paragraph::new(title_line);
        frame.render_widget(header, chunks[0]);

        self.viewer
            .render_content_in(&self.viewer.hunks, chunks[1], frame.buffer_mut(), theme);
    }
}

/// The aggregate working-tree diff, one file at a time.
///
/// The daemon sends the change set already split into per-file sections, so
/// this surface is an index plus one patch: choose a file with `j`/`k`, take
/// the patch with `l`/`Enter`, and leave with `Esc`. It never reads the
/// working tree and never calls git; a binary section is announced rather than
/// decoded.
///
/// The panel adopts this component, so there is no modal-only path to keep in
/// sync: the same keys and the same render serve the column.
pub struct DiffBrowserDialog {
    files: Vec<codegg::protocol::git::GitDiffFileDto>,
    selected: usize,
    /// True when the change set hit the daemon's bound.
    truncated: bool,
    /// Whether keys scroll the patch instead of moving the file index.
    focus_patch: bool,
    viewer: DiffViewer,
    title: String,
    return_to_git: bool,
    message: Option<String>,
}

impl DiffBrowserDialog {
    /// Build the browser from the daemon's per-file sections.
    ///
    /// An empty list is not an error: the caller renders the explicit empty
    /// state, and this type is only constructed for a non-empty answer.
    pub fn new(files: Vec<codegg::protocol::git::GitDiffFileDto>, truncated: bool) -> Self {
        let viewer = viewer_for(&files, 0);
        let truncated = truncated || files.iter().any(|file| file.truncated);
        Self {
            files,
            selected: 0,
            truncated,
            focus_patch: false,
            viewer,
            title: String::new(),
            return_to_git: false,
            message: None,
        }
    }

    /// Build the read-only surface from one daemon diff answer.
    pub fn from_result(
        result: codegg::protocol::git::GitDiffResultDto,
        return_to_git: bool,
    ) -> Self {
        let title = result.title.clone();
        let truncated = result.truncated || result.files.iter().any(|file| file.truncated);
        if result.files.is_empty() {
            let viewer = DiffViewer::new(
                result.old_content.into_boxed_str(),
                result.new_content.into_boxed_str(),
                result.title.into_boxed_str(),
            );
            return Self {
                files: Vec::new(),
                selected: 0,
                truncated,
                focus_patch: false,
                viewer,
                title,
                return_to_git,
                message: None,
            };
        }
        let viewer = viewer_for(&result.files, 0);
        Self {
            files: result.files,
            selected: 0,
            truncated,
            focus_patch: false,
            viewer,
            title,
            return_to_git,
            message: None,
        }
    }

    /// Build an explicit empty or failed read surface.
    pub fn from_message(
        title: impl Into<String>,
        message: impl Into<String>,
        return_to_git: bool,
    ) -> Self {
        let title = title.into();
        let viewer = DiffViewer::from_hunks(title.clone().into_boxed_str(), Vec::new());
        Self {
            files: Vec::new(),
            selected: 0,
            truncated: false,
            focus_patch: false,
            viewer,
            title,
            return_to_git,
            message: Some(message.into()),
        }
    }

    /// Number of files in the change set.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Index of the file the patch pane is showing.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The surface's header title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The explicit empty or error message, if one is shown.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// The read-only viewer the patch pane renders.
    pub fn viewer(&self) -> &DiffViewer {
        &self.viewer
    }

    /// Whether leaving this surface returns to the Git panel.
    pub fn return_to_git(&self) -> bool {
        self.return_to_git
    }

    fn select(&mut self, index: usize) {
        let Some(last) = self.files.len().checked_sub(1) else {
            return;
        };
        self.selected = index.min(last);
        self.viewer = viewer_for(&self.files, self.selected);
    }

    fn selected_file(&self) -> Option<&codegg::protocol::git::GitDiffFileDto> {
        self.files.get(self.selected)
    }

    fn hint_line(&self) -> HintLine {
        let mut hint = HintLine::new();
        if self.focus_patch {
            hint.push("j/k", "scroll")
                .push("PgUp/PgDn", "page")
                .push("h", "files")
                .push("s", "layout");
        } else {
            hint.push("j/k", "file")
                .push("l", "patch")
                .push("s", "layout")
                .push("Esc", "close");
        }
        hint
    }

    /// Paint the patch pane: header, then the visible rows.
    fn render_patch(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.height == 0 || area.width == 0 {
            return;
        }
        if let Some(message) = &self.message {
            let mut lines = Vec::new();
            if !self.title.is_empty() {
                lines.push(Line::from(Span::styled(
                    self.title.clone(),
                    Style::default().fg(theme.foreground),
                )));
                lines.push(Line::from(""));
            }
            lines.push(Line::from(Span::styled(
                message.clone(),
                Style::default().fg(theme.muted),
            )));
            frame.render_widget(
                ratatui::widgets::Paragraph::new(lines)
                    .alignment(ratatui::layout::Alignment::Center)
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                area,
            );
            return;
        }
        let chunks = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).split(area);
        frame.render_widget(
            ratatui::widgets::Paragraph::new(self.header_line(theme)),
            chunks[0],
        );
        if let Some(file) = self.selected_file() {
            if file.binary {
                frame.render_widget(
                    ratatui::widgets::Paragraph::new(Line::from(Span::styled(
                        " binary file — no textual patch",
                        Style::default().fg(theme.muted),
                    ))),
                    chunks[1],
                );
                return;
            }
        }
        self.viewer
            .render_content_in(&self.viewer.hunks, chunks[1], frame.buffer_mut(), theme);
    }

    /// The one header line: title, selected file, mode, and truncation.
    fn header_line(&self, theme: &Theme) -> Line<'static> {
        let mode_str = match self.viewer.mode {
            DiffMode::Inline => "Inline",
            DiffMode::SideBySide => "Side-by-Side",
        };
        let primary = if self.title.is_empty() {
            self.viewer.title.clone()
        } else {
            self.title.clone()
        };
        let mut spans = vec![
            Span::styled("Diff: ", Style::default().fg(theme.primary)),
            Span::styled(primary, Style::default().fg(theme.foreground)),
        ];
        if !self.title.is_empty()
            && !self.viewer.title.is_empty()
            && self.viewer.title != self.title
        {
            spans.push(Span::raw(" · "));
            spans.push(Span::styled(
                self.viewer.title.clone(),
                Style::default().fg(theme.foreground),
            ));
        }
        spans.push(Span::raw(" | "));
        spans.push(Span::styled(mode_str, Style::default().fg(theme.secondary)));
        if self.truncated || self.viewer.truncated {
            spans.push(Span::raw(" | "));
            spans.push(Span::styled(
                "truncated",
                Style::default().fg(theme.warning),
            ));
        }
        Line::from(spans)
    }

    /// Paint the file index.
    fn render_index(&self, frame: &mut Frame, area: Rect, theme: &Theme, focused: bool) {
        if area.height == 0 {
            return;
        }
        let visible = area.height as usize;
        let offset = self.selected.saturating_sub(visible.saturating_sub(1));
        for (row, (index, file)) in self
            .files
            .iter()
            .enumerate()
            .skip(offset)
            .take(visible)
            .enumerate()
        {
            let selected = index == self.selected;
            let marker = if selected { ">" } else { " " };
            let suffix = if file.binary {
                " [bin]"
            } else if file.truncated {
                " [cut]"
            } else {
                ""
            };
            let style = if selected && focused {
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(ratatui::style::Modifier::BOLD)
            } else if selected {
                Style::default().fg(theme.foreground)
            } else {
                Style::default().fg(theme.muted)
            };
            let line = format!("{}{}{}", marker, file.path, suffix);
            frame.render_widget(
                ratatui::widgets::Paragraph::new(Line::from(Span::styled(line, style))),
                Rect::new(area.x, area.y + row as u16, area.width, 1),
            );
        }
        if self.truncated {
            // The bound is the daemon's; the reader is told rather than shown
            // a list that silently ends early.
            let row = area.y + area.height.saturating_sub(1);
            frame.render_widget(
                ratatui::widgets::Paragraph::new(Line::from(Span::styled(
                    " change set truncated",
                    Style::default().fg(theme.warning),
                ))),
                Rect::new(area.x, row, area.width, 1),
            );
        }
    }
}

/// Build the patch viewer for one file in the change set.
fn viewer_for(files: &[codegg::protocol::git::GitDiffFileDto], index: usize) -> DiffViewer {
    let file = files.get(index);
    let title: Box<str> = file
        .map(|file| file.path.clone())
        .unwrap_or_else(|| "Diff".to_string())
        .into_boxed_str();
    let patch = file.map(|file| file.patch.as_str()).unwrap_or("");
    let mut viewer = DiffViewer::from_patch(title, patch);
    if file.is_some_and(|file| file.truncated) {
        viewer.truncated = true;
    }
    viewer
}

impl Component for DiffBrowserDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        use crossterm::event::KeyCode;
        match key.code {
            KeyCode::Esc => Some(if self.return_to_git {
                TuiMsg::GitDiffReturnToPanel
            } else {
                TuiMsg::CloseDialog
            }),
            KeyCode::Char('s') if key.modifiers.is_empty() => {
                self.viewer.toggle_mode();
                None
            }
            KeyCode::Char('h') | KeyCode::Left if self.focus_patch => {
                self.focus_patch = false;
                None
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right if !self.focus_patch => {
                self.focus_patch = true;
                None
            }
            _ if self.focus_patch => match key.code {
                KeyCode::Up | KeyCode::Char('k') if key.modifiers.is_empty() => {
                    self.viewer.handle_scroll(-1);
                    None
                }
                KeyCode::Down | KeyCode::Char('j') if key.modifiers.is_empty() => {
                    self.viewer.handle_scroll(1);
                    None
                }
                KeyCode::PageUp => {
                    self.viewer.handle_scroll(-10);
                    None
                }
                KeyCode::PageDown => {
                    self.viewer.handle_scroll(10);
                    None
                }
                KeyCode::Home => {
                    self.viewer.scroll.reset();
                    None
                }
                KeyCode::End => {
                    self.viewer.scroll_to_bottom();
                    None
                }
                _ => None,
            },
            _ => match key.code {
                KeyCode::Up | KeyCode::Char('k') if key.modifiers.is_empty() => {
                    self.select(self.selected.saturating_sub(1));
                    None
                }
                KeyCode::Down | KeyCode::Char('j') if key.modifiers.is_empty() => {
                    self.select(self.selected + 1);
                    None
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.select(0);
                    None
                }
                KeyCode::End | KeyCode::Char('G') => {
                    let last = self.files.len().saturating_sub(1);
                    self.select(last);
                    None
                }
                _ => None,
            },
        }
    }

    fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
        None
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.height < 5 || area.width < 20 {
            return;
        }
        let hint = self
            .hint_line()
            .render(usize::from(area.width.saturating_sub(4)));
        let inner = Section::new("Diff Browser", theme)
            .focused(true)
            .hint(&hint)
            .draw(area, frame.buffer_mut());
        let body_height = inner.height;
        if body_height == 0 {
            return;
        }
        if self.files.len() <= 1 {
            self.render_patch(
                frame,
                Rect::new(inner.x, inner.y, inner.width, body_height),
                theme,
            );
            return;
        }
        let list_width = (inner.width / 3).clamp(16, 40);
        let chunks = Layout::horizontal([
            Constraint::Length(list_width),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(Rect::new(inner.x, inner.y, inner.width, body_height));
        self.render_index(frame, chunks[0], theme, !self.focus_patch);
        self.render_patch(frame, chunks[2], theme);
    }

    /// The host has already drawn the column's border and title, and hands
    /// over the whole column; inset through the hosted section before
    /// painting the index and the patch.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        if inner.height == 0 || inner.width < 16 {
            return;
        }
        if self.files.len() <= 1 {
            self.render_patch(frame, inner, theme);
            return;
        }
        let list_width = (inner.width / 3).clamp(14, 36);
        let chunks = Layout::horizontal([
            Constraint::Length(list_width),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(inner);
        self.render_index(frame, chunks[0], theme, !self.focus_patch);
        self.render_patch(frame, chunks[2], theme);
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(self.hint_line())
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Diff
    }

    fn docks_as_viewer(&self) -> bool {
        false
    }
}

/// The legacy single-border layout.
///
/// Converted from `impl Widget for &DiffDialog` because a trait cannot carry a
/// theme: with the viewer's cache gone there is no other way for this path to
/// reach one. It is still dead code (nothing renders a `DiffDialog` as a bare
/// `Widget`), and deleting it belongs to the separate legacy-path cleanup — so
/// it is given a parameter rather than removed. Its one change is the footer,
/// which every path shares: the verb row is the frame's bottom edge, not a
/// body row.
impl DiffDialog {
    pub fn render_legacy(&self, area: Rect, buf: &mut ratatui::prelude::Buffer, theme: &Theme) {
        let hint = diff_footer(&self.viewer.mode, usize::from(area.width.saturating_sub(4)));
        let inner = Section::new("Diff Viewer", theme)
            .focused(true)
            .hint(&hint)
            .draw(area, buf);

        let content_height = inner.height.saturating_sub(1);
        if content_height == 0 {
            return;
        }

        let chunks =
            Layout::vertical([Constraint::Length(1), Constraint::Min(content_height)]).split(inner);

        let mode_str = match self.viewer.mode {
            DiffMode::Inline => "Inline",
            DiffMode::SideBySide => "Side-by-Side",
        };

        let title_line = Line::from(vec![
            Span::styled("Diff: ", Style::default().fg(theme.primary)),
            Span::styled(&self.viewer.title, Style::default().fg(theme.foreground)),
            Span::raw(" | "),
            Span::styled(mode_str, Style::default().fg(theme.secondary)),
        ]);

        let header = ratatui::widgets::Paragraph::new(title_line);
        header.render(chunks[0], buf);

        self.viewer
            .render_content_in(&self.viewer.hunks, chunks[1], buf, theme);
    }
}

impl Component for DiffDialog {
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
        use crossterm::event::KeyCode;

        match key.code {
            KeyCode::Up | KeyCode::Char('k') if key.modifiers.is_empty() => {
                self.viewer.handle_scroll(-1);
                None
            }
            KeyCode::Down | KeyCode::Char('j') if key.modifiers.is_empty() => {
                self.viewer.handle_scroll(1);
                None
            }
            KeyCode::Char('s') if key.modifiers.is_empty() => {
                self.viewer.toggle_mode();
                None
            }
            KeyCode::PageUp => {
                self.viewer.handle_scroll(-10);
                None
            }
            KeyCode::PageDown => {
                self.viewer.handle_scroll(10);
                None
            }
            KeyCode::Home => {
                self.viewer.scroll.reset();
                None
            }
            KeyCode::End => {
                self.viewer.scroll_to_bottom();
                None
            }
            KeyCode::Enter | KeyCode::Esc => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    /// The verbs this box owns, spelled the way this box spells them.
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint())
    }

    /// The hunks alone: no border, no title, no footer.
    ///
    /// The host has already painted a border, a ` ● Diff ` title and the `●`
    /// focus marker into this same rect, and `render_in_panel` is handed the
    /// full rect rather than the interior, so a second block does not stack —
    /// it overwrites all three, and a focused column renders exactly like an
    /// unfocused one. The box's own ` Diff Viewer ` title goes with it for the
    /// same reason; the header line inside the body still names the file and
    /// the mode, which the host's title does not. `area` is the host's full
    /// rect, so inset by its border first.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        self.render_body(frame, inner, theme, SectionFrame::Hosted);
    }

    /// The modal box: border, title and footer, all of which are correct here
    /// and only here.
    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Diff
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::{Block, Borders};
    use ratatui::Terminal;

    fn dialog() -> DiffDialog {
        DiffDialog::new(
            "one\ntwo\nthree\nfour\nfive\n".into(),
            "one\ntwo changed\nthree\nfour\nfive\n".into(),
            "src/main.rs".into(),
        )
    }

    /// Render through the panel host: host chrome first, then
    /// `render_in_panel` over the *same* rect, exactly as `render_hosted` does.
    fn hosted_rows(dialog: &mut DiffDialog, width: u16, height: u16) -> Vec<String> {
        let theme = Arc::new(Theme::dark());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| {
                frame.render_widget(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Diff ● ")
                        .border_style(Style::default().fg(theme.border)),
                    frame.area(),
                );
                dialog.render_in_panel(frame, frame.area(), &theme);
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

    fn modal_rows(dialog: &mut DiffDialog, width: u16, height: u16) -> Vec<String> {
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

    /// The verbs belong to the frame, on its bottom edge.
    ///
    /// The viewer painted them as the last body row, so it both cost a content
    /// row and scrolled with the hunk — a reader deep in a long diff could not
    /// see the key that leaves. The edge is the one place they cannot scroll.
    #[test]
    fn the_verbs_sit_on_the_bottom_edge_and_not_on_a_body_row() {
        let mut d = dialog();
        let rows = modal_rows(&mut d, 80, 16);
        let hint = diff_footer(&d.viewer.mode, 0);
        let bottom = rows.last().expect("a bottom edge").clone();
        assert!(
            bottom.contains(&hint),
            "the verbs must be painted on the bottom edge: {bottom:?}"
        );
        assert!(
            !rows[1..rows.len() - 1]
                .iter()
                .any(|row| row.contains(&hint)),
            "the same verbs must not also be a body row: {rows:?}"
        );
    }

    /// `/review-change patch` has three entry points into the same body — `render_in_panel`,
    /// `Component::render`, and the public `render` kept for its modal callers —
    /// and its body has two more layout branches on top of those. Missing one
    /// is the most likely way this milestone ships half-done, so this sweeps
    /// the sizes that make each branch take a different shape: tall, short
    /// enough to fail `height < 7`, and wide.
    #[test]
    fn no_hosted_size_lets_the_body_paint_its_own_chrome() {
        for (width, height) in [(40u16, 16u16), (40, 8), (80, 24), (20, 7), (12, 6)] {
            let mut d = dialog();
            let rows = hosted_rows(&mut d, width, height);
            assert!(
                rows[0].contains("Diff ●"),
                "{width}x{height}: the host's title and focus marker were \
                 overwritten — row 0 is {:?}",
                rows[0]
            );
            let h = rows.len();
            for (y, row) in rows.iter().enumerate().take(h.saturating_sub(1)).skip(1) {
                let interior: String = row
                    .trim_start_matches('│')
                    .trim_end_matches('│')
                    .to_string();
                for corner in ['┌', '┐', '└', '┘'] {
                    assert!(
                        !interior.contains(corner),
                        "{width}x{height}: a second box appeared at row {y} — {row:?}"
                    );
                }
            }
        }
    }

    /// The other direction, and what makes the test above non-vacuous: the
    /// modal really does keep a titled border and its keymap footer, which is
    /// precisely why the hosted path needs its own override.
    #[test]
    fn the_modal_keeps_its_border_and_its_footer() {
        let mut d = dialog();
        let rows = modal_rows(&mut d, 40, 16);
        assert!(
            rows[0].contains("Diff Viewer"),
            "the modal keeps its own titled border — row 0 is {:?}",
            rows[0]
        );
        // The footer is one row wide and wraps, so only its first visual line is
        // on screen — `Esc close` lives past the cut. What is being checked is
        // that a keymap is painted at all, and `scroll` is its first word.
        assert!(
            rows.join("\n").contains("scroll"),
            "the modal keeps its own keymap footer"
        );
    }

    /// The modal footer is a keymap, and in a column it is false: `↑/↓` and
    /// `Esc` are the host's to answer and `Enter`'s `CloseDialog` runs against
    /// an empty modal stack. So the hosted path must not repeat any of it.
    #[test]
    fn the_hosted_path_advertises_no_key_the_host_answers() {
        let mut d = dialog();
        let text = hosted_rows(&mut d, 40, 16).join("\n");
        for dead in ["Esc close", "↑/↓"] {
            assert!(
                !text.contains(dead),
                "the hosted path still advertises {dead:?}, which it cannot \
                 deliver from a column — {text}"
            );
        }
    }

    /// A column with no interior renders nothing rather than panicking on a
    /// zero-sized rect; the host's chrome is already painted, so the panel shows
    /// an empty column.
    #[test]
    fn a_column_with_no_interior_paints_nothing_and_does_not_panic() {
        let mut d = dialog();
        let rows = hosted_rows(&mut d, 2, 2);
        // At width 2 the host's border has no room for a rule, so these rows
        // are the corners themselves. That is the whole claim: the widget
        // returned before painting, so the column is the host's and nothing else.
        assert_eq!(
            rows,
            vec!["┌┐".to_string(), "└┘".to_string()],
            "a 2x2 column has no interior, so only the host's border should remain"
        );
    }

    #[test]
    fn keymap_hint_names_no_key_the_host_answers_first() {
        let d = dialog();
        let hint = d.keymap_hint().expect("diff owns real verbs");
        for dead in ["esc", "Esc", "↑", "↓", "←", "→", "enter", "Enter"] {
            assert!(!hint.contains(dead), "the hint teaches {dead:?}: {hint:?}");
        }
        // The page verb is spelled with the keys `handle_key` answers. The
        // footer already named them, so a `^d`/`^u` hint contradicted the same
        // surface's other advertisement.
        for dead in ["^d", "^u"] {
            assert!(
                !hint.contains(dead),
                "the hint teaches {dead:?}, which no arm answers: {hint:?}"
            );
        }
        assert_eq!(
            d.keymap_hint().as_deref(),
            Some("j/k scroll · PgUp/PgDn page · s side-by-side · Home/End jump")
        );
    }

    /// `End` reaches the paint through the modal path: `total_lines() - 1` only
    /// means "the last line" if the offset is consumed once across the hunks.
    #[test]
    fn end_paints_the_tail_of_a_two_hunk_diff_in_the_modal() {
        let mut d = DiffDialog::new(
            "one\ntwo\nthree\nfour\nfive\n".into(),
            "one\nTWO\nthree\nfour\nFIVE\n".into(),
            "src/main.rs".into(),
        );
        assert_eq!(d.viewer.hunks.len(), 2, "the fixture must have two hunks");

        assert_eq!(
            Component::handle_key(&mut d, KeyEvent::from(crossterm::event::KeyCode::End)),
            None,
            "End scrolls rather than closing the box"
        );
        assert_eq!(
            d.viewer.scroll.get(),
            d.viewer.total_lines() - 1,
            "End means the last line"
        );

        let rows = modal_rows(&mut d, 80, 24).join("\n");
        assert!(
            rows.contains("FIVE"),
            "End blanked a two-hunk diff instead of painting its tail: {rows:?}"
        );
    }

    #[test]
    fn pressing_s_on_the_diff_dialog_paints_real_side_by_side_columns() {
        let mut d = dialog();
        assert_eq!(
            Component::handle_key(&mut d, KeyEvent::from(crossterm::event::KeyCode::Char('s'))),
            None
        );
        assert_eq!(d.viewer.mode, DiffMode::SideBySide);
        let rows = modal_rows(&mut d, 80, 16);
        let all = rows.join("\n");
        assert!(
            all.contains("Side-by-Side"),
            "the header names the mode: {all:?}"
        );
        let split_row = rows
            .iter()
            .find(|row| row.contains("two changed"))
            .expect("the new side is painted");
        let parts: Vec<&str> = split_row.split('│').collect();
        assert!(parts.len() >= 6, "bordered split row: {split_row:?}");
        assert!(
            parts[1].contains("-    2"),
            "left gutter marks the removed line: {:?}",
            parts[1]
        );
        assert!(
            parts[2].contains("two") && !parts[2].contains("two changed"),
            "left pane shows the old line: {:?}",
            parts[2]
        );
        assert!(
            parts[3].contains("+    2"),
            "right gutter marks the changed line: {:?}",
            parts[3]
        );
        assert!(
            parts[4].contains("two changed"),
            "right pane shows the changed line: {:?}",
            parts[4]
        );
    }

    fn browser_rows(dialog: &mut DiffBrowserDialog, width: u16, height: u16) -> Vec<String> {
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

    /// Render through the panel host: host chrome first, then
    /// `render_in_panel` over the *same* rect, as `render_hosted` does.
    fn hosted_browser_rows(dialog: &mut DiffBrowserDialog, width: u16, height: u16) -> Vec<String> {
        let theme = Arc::new(Theme::dark());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| {
                frame.render_widget(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Diff ● ")
                        .border_style(Style::default().fg(theme.border)),
                    frame.area(),
                );
                dialog.render_in_panel(frame, frame.area(), &theme);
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

    /// The hosted browser receives the host's whole column. It must keep the
    /// host's edge and paint the index and patch inside it, in every branch:
    /// multi-file, single-file and the explicit message.
    #[test]
    fn a_hosted_browser_keeps_the_host_title_and_paints_inside_its_edge() {
        let patch_one = "@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n";
        let patch_two = "@@ -1,1 +1,1 @@\n-a\n+b\n";
        let files = || {
            vec![
                file("src/lib.rs", patch_one, false, false),
                file("README.md", patch_two, false, false),
            ]
        };
        for (width, height) in [(90u16, 20u16), (50, 12), (24, 8)] {
            let mut browser = DiffBrowserDialog::new(files(), false);
            let rows = hosted_browser_rows(&mut browser, width, height);
            assert!(
                rows[0].contains("Diff ●"),
                "{width}x{height}: the host's title was overwritten — row 0 is {:?}",
                rows[0]
            );
            assert!(
                rows[1].trim_start_matches('│').starts_with(">src/lib.rs"),
                "{width}x{height}: the index must start inside the host — row 1 is {:?}",
                rows[1]
            );
            let interior = rows[1].trim_start_matches('│').trim_end_matches('│');
            for corner in ['┌', '┐', '└', '┘'] {
                assert!(
                    !interior.contains(corner),
                    "{width}x{height}: a second box appeared — row 1 is {:?}",
                    rows[1]
                );
            }
        }
        let mut single = DiffBrowserDialog::new(vec![files()[0].clone()], false);
        let rows = hosted_browser_rows(&mut single, 60, 12);
        assert!(rows[0].contains("Diff ●"), "single: {:?}", rows[0]);
        assert!(
            rows[1].contains("Diff: src/lib.rs"),
            "single file: the header must sit inside the host — row 1 is {:?}",
            rows[1]
        );
        let mut message =
            DiffBrowserDialog::from_message("Commit abc", "No changes in this diff.", true);
        let rows = hosted_browser_rows(&mut message, 60, 12);
        assert!(rows[0].contains("Diff ●"), "message: {:?}", rows[0]);
    }

    fn file(
        path: &str,
        patch: &str,
        binary: bool,
        truncated: bool,
    ) -> codegg::protocol::git::GitDiffFileDto {
        codegg::protocol::git::GitDiffFileDto {
            path: path.to_string(),
            patch: patch.to_string(),
            binary,
            truncated,
        }
    }

    #[test]
    fn a_browser_parses_each_file_patch_and_merges_the_file_with_the_set_truncation() {
        let result = codegg::protocol::git::GitDiffResultDto {
            project_id: "p".into(),
            workspace_id: "w".into(),
            path: None,
            old_content: String::new(),
            new_content: String::new(),
            title: "Repository Diff".into(),
            files: vec![
                file(
                    "src/lib.rs",
                    "@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n",
                    false,
                    true,
                ),
                file("assets/logo.png", "", true, false),
            ],
            truncated: true,
        };
        let mut browser = DiffBrowserDialog::from_result(result, true);
        assert_eq!(browser.len(), 2);
        assert_eq!(browser.title(), "Repository Diff");
        assert!(
            browser.viewer().hunks.len() == 1,
            "the first file patch was parsed"
        );
        let rows = browser_rows(&mut browser, 90, 14).join("\n");
        assert!(rows.contains("Repository Diff"), "{rows:?}");
        assert!(rows.contains("src/lib.rs"), "selected file name: {rows:?}");
        assert!(rows.contains("truncated"), "truncation disclosed: {rows:?}");
        assert!(
            rows.contains("TWO"),
            "the patch content is painted: {rows:?}"
        );
        assert!(
            rows.contains("assets/logo.png"),
            "the index lists every file"
        );
    }

    #[test]
    fn a_browser_renders_binary_files_as_an_explicit_notice() {
        let mut browser =
            DiffBrowserDialog::new(vec![file("assets/logo.png", "", true, false)], false);
        let rows = browser_rows(&mut browser, 60, 10).join("\n");
        assert!(
            rows.contains("binary file — no textual patch"),
            "binary files must say so: {rows:?}"
        );
    }

    #[test]
    fn a_browser_with_one_file_skips_the_index() {
        let patch = "@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n";
        let mut browser =
            DiffBrowserDialog::new(vec![file("src/lib.rs", patch, false, false)], false);
        let rows = browser_rows(&mut browser, 70, 12);
        let first_body = rows.get(1).cloned().unwrap_or_default();
        assert!(
            first_body.contains("Diff: src/lib.rs"),
            "the single file's diff spans the full body: {rows:?}"
        );
    }

    #[test]
    fn a_message_state_renders_the_title_and_the_message() {
        let mut browser =
            DiffBrowserDialog::from_message("Commit abc", "No changes in this diff.", true);
        assert_eq!(browser.message(), Some("No changes in this diff."));
        assert_eq!(browser.title(), "Commit abc");
        let rows = browser_rows(&mut browser, 60, 10).join("\n");
        assert!(rows.contains("Commit abc"), "{rows:?}");
        assert!(rows.contains("No changes in this diff."), "{rows:?}");
    }

    #[test]
    fn esc_returns_to_the_git_panel_only_when_asked() {
        let mut from_git = DiffBrowserDialog::from_message("Commit abc", "none", true);
        assert_eq!(
            Component::handle_key(
                &mut from_git,
                KeyEvent::from(crossterm::event::KeyCode::Esc)
            ),
            Some(TuiMsg::GitDiffReturnToPanel)
        );
        let mut standalone = DiffBrowserDialog::new(
            vec![file(
                "src/lib.rs",
                "@@ -1,1 +1,1 @@\n-a\n+b\n",
                false,
                false,
            )],
            false,
        );
        assert_eq!(
            Component::handle_key(
                &mut standalone,
                KeyEvent::from(crossterm::event::KeyCode::Esc)
            ),
            Some(TuiMsg::CloseDialog)
        );
    }

    #[test]
    fn s_toggles_the_browser_to_side_by_side() {
        let patch = "@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n";
        let mut browser =
            DiffBrowserDialog::new(vec![file("src/lib.rs", patch, false, false)], false);
        assert_eq!(
            Component::handle_key(
                &mut browser,
                KeyEvent::from(crossterm::event::KeyCode::Char('s'))
            ),
            None
        );
        assert_eq!(browser.viewer().mode, DiffMode::SideBySide);
        let rows = browser_rows(&mut browser, 80, 12).join("\n");
        assert!(rows.contains("Side-by-Side"), "{rows:?}");
    }
}
