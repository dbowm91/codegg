use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::list_filter::{KeyOutcome, ListFilter};
use super::super::scroll::{ListCursor, ScrollPolicy};
use super::super::section::{Section, SectionFrame};
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;

/// The row budget a picker assumes before its first render: a key can arrive
/// before the box is painted, and the first `render_body` then replaces this
/// with the height it paints. From then on the two are one number.
const DEFAULT_VISIBLE_ROWS: usize = 10;

/// The row the list spends before its first theme: the always-painted filter.
const FILTER_ROWS: u16 = 1;

/// State machine for the live-preview flow. The dialog starts `Inactive`
/// and the previewed theme equals the last committed theme. The first
/// navigation key flips it to `Previewing` and remembers the original so
/// we can revert on Esc or dialog close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewState {
    Inactive,
    Previewing { original_id: String },
}

/// The verbs before a navigation arms a live preview. `Esc` is absent: it is
/// the mode switch, and a hosted hint cannot promise a revert a panel cannot do.
fn hint_settled() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "navigate").push("enter", "apply");
    hint
}

/// The same verbs once a preview is live: `Enter` commits rather than applies.
fn hint_previewing() -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "preview").push("enter", "commit");
    hint
}

/// The modal footer: the preview/settled verbs plus the keys that leave. `Esc`
/// means revert while previewing and cancel otherwise, so the exit verb follows
/// the state; the rest are `hint_previewing`/`hint_settled`.
fn theme_footer(dialog: &ThemePickerDialog) -> String {
    let mut hint = HintLine::new();
    if dialog.is_previewing() {
        hint.push_required("Esc", "revert")
            .push("j/k/↑/↓", "preview")
            .push("Enter", "commit")
            .push("i", "filter");
    } else {
        hint.push_required("Esc", "cancel")
            .push("j/k/↑/↓", "navigate")
            .push("Enter", "apply")
            .push("i", "filter");
    }
    hint.render(0)
}

#[derive(Clone)]
pub struct ThemePickerDialog {
    pub theme: Arc<Theme>,
    pub themes: Vec<Theme>,
    pub selected: usize,
    pub preview_theme: Theme,
    /// The cursor over the *listed* rows and the window that shows them.
    /// `ScrollPolicy::Wrap` is the production caller of the wrap policy: a
    /// theme list is a ring. Paging uses the same cursor and clamps, because a
    /// page is a window rather than a step.
    cursor: ListCursor,
    filter: ListFilter,
    /// The row budget the last paint used; see `DEFAULT_VISIBLE_ROWS`.
    visible_rows: usize,
    pub preview_state: PreviewState,
}

impl ThemePickerDialog {
    /// Construct a picker over the registry's current built-ins.
    pub fn new(theme: Arc<Theme>) -> Self {
        let themes = super::super::super::theme::all_themes();
        let default_idx = themes
            .iter()
            .position(|t| t.id == codegg::theme::registry::DEFAULT_THEME_ID)
            .unwrap_or(0);
        Self {
            theme,
            themes,
            selected: default_idx,
            preview_theme: Theme::dark(),
            cursor: ListCursor::with_policy(ScrollPolicy::Wrap),
            filter: ListFilter::new(),
            visible_rows: DEFAULT_VISIBLE_ROWS,
            preview_state: PreviewState::Inactive,
        }
    }

    /// Construct a picker over a caller-supplied list, opening on the active
    /// theme so a revert can return to it.
    pub fn with_themes(theme: Arc<Theme>, themes: Vec<Theme>) -> Self {
        let default_idx = themes
            .iter()
            .position(|t| t.id == theme.id)
            .or_else(|| {
                themes
                    .iter()
                    .position(|t| t.id == codegg::theme::registry::DEFAULT_THEME_ID)
            })
            .unwrap_or(0);
        let preview = themes.get(default_idx).cloned().unwrap_or_else(Theme::dark);
        Self {
            theme: Arc::clone(&theme),
            themes,
            selected: default_idx,
            preview_theme: preview,
            cursor: ListCursor::with_policy(ScrollPolicy::Wrap),
            filter: ListFilter::new(),
            visible_rows: DEFAULT_VISIBLE_ROWS,
            preview_state: PreviewState::Inactive,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    /// The themes passing the filter, as indices into `themes`.
    /// A filter hides rows without renumbering them, which is what lets
    /// `Enter` commit the theme the user can see rather than a transient row.
    fn shown_indices(&self) -> Vec<usize> {
        (0..self.themes.len())
            .filter(|index| {
                let theme = &self.themes[*index];
                self.filter
                    .matches(&[theme.name.as_str(), theme.id.as_str()])
            })
            .collect()
    }

    /// The position within `shown` of the highlighted theme: the first listed
    /// index at or after it, wrapping to the front.
    fn position_of(&self, shown: &[usize]) -> usize {
        if shown.is_empty() {
            return 0;
        }
        shown
            .iter()
            .position(|index| *index >= self.selected)
            .unwrap_or(0)
    }

    /// The theme the highlight actually sits on, once the filter is applied.
    fn effective_index(&self) -> Option<usize> {
        let shown = self.shown_indices();
        shown.get(self.position_of(&shown)).copied()
    }

    pub fn initialize_selection(&mut self) {
        if let Some(idx) = self.themes.iter().position(|t| t.id == self.theme.id) {
            self.selected = idx;
            self.preview_theme = self.themes[idx].clone();
        } else if !self.themes.is_empty() {
            let visible = self.visible_rows.max(1);
            self.selected = (visible / 2).min(self.themes.len() - 1);
            self.preview_theme = self.themes[self.selected].clone();
        }
        self.reseat_cursor();
    }

    /// Put the cursor window on the highlighted theme without moving it.
    fn reseat_cursor(&mut self) {
        let shown = self.shown_indices();
        let position = self.position_of(&shown);
        self.cursor.place(position, shown.len(), self.visible_rows);
    }

    /// Step the highlight one listed row, wrapping at both ends.
    fn step_selection(&mut self, forward: bool) -> Option<String> {
        if self.themes.is_empty() {
            return None;
        }
        let shown = self.shown_indices();
        if shown.is_empty() {
            // Nothing matches: moving would preview a theme that is not on screen.
            return None;
        }
        let position = self.position_of(&shown);
        self.cursor.set_index(position);
        let next = if forward {
            self.cursor.down(shown.len(), self.visible_rows)
        } else {
            self.cursor.up(shown.len(), self.visible_rows)
        };
        self.selected = shown[next];
        self.preview_theme = self.themes[self.selected].clone();
        self.transition_to_previewing()
    }

    /// Move the highlight one window, stopping at the ends.
    fn page_selection(&mut self, forward: bool) -> Option<String> {
        if self.themes.is_empty() {
            return None;
        }
        let shown = self.shown_indices();
        if shown.is_empty() {
            return None;
        }
        let position = self.position_of(&shown);
        self.cursor.set_index(position);
        let next = if forward {
            self.cursor.page_down(shown.len(), self.visible_rows)
        } else {
            self.cursor.page_up(shown.len(), self.visible_rows)
        };
        self.selected = shown[next];
        self.preview_theme = self.themes[self.selected].clone();
        self.transition_to_previewing()
    }

    pub fn select_up(&mut self) -> Option<String> {
        self.step_selection(false)
    }

    pub fn select_down(&mut self) -> Option<String> {
        self.step_selection(true)
    }

    pub fn page_up(&mut self) -> Option<String> {
        self.page_selection(false)
    }

    pub fn page_down(&mut self) -> Option<String> {
        self.page_selection(true)
    }

    /// Called by App immediately after a move. Returns the id that should be
    /// live-previewed, and the first move also captures the original id so we
    /// can revert.
    pub fn transition_to_previewing(&mut self) -> Option<String> {
        if self.themes.is_empty() {
            return None;
        }
        let new_id = self.themes[self.selected].id.clone();
        if matches!(self.preview_state, PreviewState::Inactive) {
            self.preview_state = PreviewState::Previewing {
                original_id: self.theme.id.clone(),
            };
        }
        Some(new_id)
    }

    /// The id active when the dialog opened, or `None` if no preview is live.
    pub fn preview_original_id(&self) -> Option<String> {
        match &self.preview_state {
            PreviewState::Inactive => None,
            PreviewState::Previewing { original_id } => Some(original_id.clone()),
        }
    }

    /// True iff the user has navigated since the dialog opened.
    pub fn is_previewing(&self) -> bool {
        matches!(self.preview_state, PreviewState::Previewing { .. })
    }

    /// The highlighted theme, following the filter to the nearest listed row.
    pub fn selected_theme(&self) -> Option<&Theme> {
        self.effective_index().map(|index| &self.themes[index])
    }

    /// Paint the box and answer the rows it painted: one body for both
    /// surfaces. The visible count is derived here, once, from the painted
    /// height and is the number the cursor's window arithmetic reads, so the row
    /// a user sees and the row `Enter` commits cannot disagree. Only the frame
    /// differs: an owned box paints its edge and hint; a hosted one leaves both.
    fn render_body(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        let inner = match chrome {
            SectionFrame::Owned => {
                let footer = theme_footer(self);
                Section::new("Themes", theme)
                    .focused(true)
                    .hint(&footer)
                    .draw(area, frame.buffer_mut())
            }
            SectionFrame::Hosted => Section::plain(theme)
                .frame(SectionFrame::Hosted)
                .draw(area, frame.buffer_mut()),
        };
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        let filter_height = FILTER_ROWS.min(inner.height);
        let filter_area = Rect {
            height: filter_height,
            ..inner
        };
        let list_area = Rect {
            y: inner.y.saturating_add(filter_height),
            height: inner.height.saturating_sub(filter_height),
            ..inner
        };

        let filter_line = Line::from(self.filter.filter_row(theme, "themes"));
        Paragraph::new(filter_line)
            .style(Style::default().bg(theme.background))
            .render(filter_area, frame.buffer_mut());

        // One number: the height this paint gives the list is the window the
        // cursor moves by.
        let visible = list_area.height as usize;
        self.visible_rows = visible;
        let shown = self.shown_indices();
        let position = self.position_of(&shown);
        self.cursor.place(position, shown.len(), visible);
        let offset = self.cursor.offset();

        let mut lines: Vec<Line> = Vec::new();
        for (at, index) in shown.iter().enumerate().skip(offset).take(visible) {
            push_theme_row(&mut lines, &self.themes[*index], theme, at == position);
        }
        Paragraph::new(lines)
            .style(Style::default().bg(theme.background))
            .render(list_area, frame.buffer_mut());
    }
}

impl Default for ThemePickerDialog {
    fn default() -> Self {
        Self::new(Arc::new(Theme::dark()))
    }
}

/// One theme occupies exactly one row: the marker and the display name.
/// The row carries none of the theme's own colours — a candidate is shown by the
/// live preview, and a swatch painted a chip of a colour the user was about to
/// see for real. The selection fill stays, painted with the chrome's tokens.
fn push_theme_row<'a>(lines: &mut Vec<Line<'a>>, theme: &'a Theme, chrome: &Theme, selected: bool) {
    // `selection_text` is the token derived to read on `selection`; `primary`
    // is an accent and fails that fill on 14 themes.
    let style = if selected {
        Style::default()
            .fg(chrome.selection_text)
            .bg(chrome.selection)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(chrome.foreground)
    };
    let marker = if selected { "▸ " } else { "  " };

    lines.push(Line::from(vec![
        Span::styled(marker.to_string(), Style::default().fg(chrome.muted)),
        Span::styled(theme.name.as_str(), style),
    ]));
}

impl Component for ThemePickerDialog {
    /// A plain list box with a filter of its own; the host may resolve
    /// `Shift+←/→/↑/↓` as the docking gesture before this dialog sees the key.
    fn docks_as_viewer(&self) -> bool {
        true
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        // The shared grammar answers the filter keys and reports movement; this
        // box decides what movement means (a wrapping step, a clamped page) and
        // what the Esc ladder's last rung means (revert, then close).
        let code = key.code;
        match self.filter.handle_key(key) {
            KeyOutcome::Exit => {
                if self.is_previewing() {
                    Some(TuiMsg::ThemeRevert)
                } else {
                    Some(TuiMsg::CloseDialog)
                }
            }
            KeyOutcome::Step(1) => self
                .select_down()
                .map(|theme_id| TuiMsg::ThemePreviewChanged { theme_id }),
            KeyOutcome::Step(-1) => self
                .select_up()
                .map(|theme_id| TuiMsg::ThemePreviewChanged { theme_id }),
            KeyOutcome::Page(1) => self
                .page_down()
                .map(|theme_id| TuiMsg::ThemePreviewChanged { theme_id }),
            KeyOutcome::Page(-1) => self
                .page_up()
                .map(|theme_id| TuiMsg::ThemePreviewChanged { theme_id }),
            // Enter is the one verb the filter does not own: it already means
            // commit, so the ladder and the text path must not swallow it.
            KeyOutcome::Handled => match code {
                KeyCode::Enter => match self.selected_theme() {
                    Some(theme) => Some(TuiMsg::ThemeCommit {
                        theme_id: theme.id.clone(),
                    }),
                    None => Some(TuiMsg::CloseDialog),
                },
                _ => None,
            },
            KeyOutcome::Step(_) | KeyOutcome::Page(_) => None,
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    /// The verbs this box owns, reworded once a navigation arms a live preview.
    ///
    /// `Esc` is the interesting omission: it means something different in the
    /// two states (revert a preview, otherwise close) and in a column it is
    /// the mode switch rather than either of those. The two states also differ
    /// in what `Enter` costs, so one fixed string would understate the second.
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(if self.is_previewing() {
            hint_previewing()
        } else {
            hint_settled()
        })
    }

    /// The list alone: no border, no title, no hint.
    ///
    /// The host has already painted a border, a ` ● Themes ` title and the `●`
    /// focus marker into this same rect, and `render_in_panel` is handed the full
    /// rect rather than the interior, so a second border does not stack — it
    /// overwrites all three, and a focused column renders exactly like an
    /// unfocused one. `SectionFrame::Hosted` answers the interior and paints no
    /// cell, and the hint is the host's because the edge is.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Hosted);
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Theme
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::style::Color;
    use ratatui::Terminal;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn make_themes(names: &[&str]) -> Vec<Theme> {
        names
            .iter()
            .map(|n| Theme {
                id: (*n).to_string(),
                name: (*n).to_string(),
                ..Theme::dark()
            })
            .collect()
    }

    /// Build themes whose display name deliberately differs from their id,
    /// mirroring the bundled Halloy gallery (id `cyber-red`, display
    /// `Cyber Red`). Every picker message must carry the *id*.
    fn make_display_named_themes(pairs: &[(&str, &str)]) -> Vec<Theme> {
        pairs
            .iter()
            .map(|(id, name)| Theme {
                id: (*id).to_string(),
                name: (*name).to_string(),
                ..Theme::dark()
            })
            .collect()
    }

    /// Render the box the way the modal does and answer the painted buffer.
    fn render(dialog: &mut ThemePickerDialog, width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        let theme = Arc::clone(&dialog.theme);
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("a TestBackend draw cannot fail");
        terminal.backend().buffer().clone()
    }

    fn rows(buf: &Buffer) -> Vec<String> {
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
            .collect()
    }

    /// The rows inside the frame's edge, with the edge stripped.
    fn body_rows(buf: &Buffer) -> Vec<String> {
        if buf.area.height < 2 {
            return Vec::new();
        }
        rows(buf)
            .into_iter()
            .skip(1)
            .take(buf.area.height.saturating_sub(2) as usize)
            .map(|row| row.trim().trim_matches('│').trim().to_string())
            .collect()
    }

    #[test]
    fn starts_in_inactive_preview_state() {
        let picker =
            ThemePickerDialog::with_themes(Arc::new(Theme::dark()), make_themes(&["a", "b", "c"]));
        assert!(!picker.is_previewing());
        assert_eq!(picker.preview_original_id(), None);
    }

    #[test]
    fn first_navigation_captures_original_and_moves_to_previewing() {
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()), // "dark" is the active theme
            make_themes(&["dark", "b", "c"]),
        );
        // Move down: previews `b` and remembers `dark` as the original.
        let new_id = picker.select_down();
        assert_eq!(new_id.as_deref(), Some("b"));
        assert!(picker.is_previewing());
        assert_eq!(picker.preview_original_id().as_deref(), Some("dark"));
    }

    #[test]
    fn subsequent_navigation_keeps_original() {
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_themes(&["dark", "b", "c", "d"]),
        );
        let _ = picker.select_down();
        let _ = picker.select_down();
        let _ = picker.select_up();
        // The original id stays the same across many navigations.
        assert!(picker.is_previewing());
        assert_eq!(picker.preview_original_id().as_deref(), Some("dark"));
    }

    #[test]
    fn esc_after_navigation_emits_revert() {
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_themes(&["dark", "b", "c"]),
        );
        let _ = picker.select_down();
        let msg = picker.handle_key(key(KeyCode::Esc));
        assert!(matches!(msg, Some(TuiMsg::ThemeRevert)));
    }

    #[test]
    fn esc_without_navigation_emits_close_dialog() {
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_themes(&["dark", "b", "c"]),
        );
        // No navigation yet — Esc closes the dialog normally.
        let msg = picker.handle_key(key(KeyCode::Esc));
        assert!(matches!(msg, Some(TuiMsg::CloseDialog)));
    }

    #[test]
    fn enter_emits_commit() {
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_themes(&["dark", "b", "c"]),
        );
        let _ = picker.select_down(); // highlight "b"
        let msg = picker.handle_key(key(KeyCode::Enter));
        assert!(matches!(msg, Some(TuiMsg::ThemeCommit { ref theme_id }) if theme_id == "b"));
    }

    #[test]
    fn up_and_down_navigation_emit_preview_changed() {
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_themes(&["dark", "b", "c"]),
        );
        let msg = picker.handle_key(key(KeyCode::Down));
        assert!(
            matches!(msg, Some(TuiMsg::ThemePreviewChanged { ref theme_id }) if theme_id == "b")
        );
        let msg = picker.handle_key(key(KeyCode::Up));
        assert!(
            matches!(msg, Some(TuiMsg::ThemePreviewChanged { ref theme_id }) if theme_id == "dark")
        );
    }

    #[test]
    fn default_highlight_is_active_theme() {
        // The picker opens on the active theme, so the first step previews its
        // neighbour rather than jumping to the default id.
        let picker = ThemePickerDialog::with_themes(
            Arc::new(Theme {
                id: "dracula".into(),
                name: "Dracula".into(),
                ..Theme::dark()
            }),
            make_themes(&["dark", "dracula", "midnight", "cyber-red"]),
        );
        let names: Vec<&str> = picker.themes.iter().map(|t| t.name.as_str()).collect();
        let highlighted = &names[picker.selected];
        assert_eq!(*highlighted, "dracula");
    }

    #[test]
    fn preview_and_commit_emit_ids_not_display_names() {
        // Regression: the picker emitted `Theme.name`, but the registry is
        // keyed by id, so every theme whose display name differed silently
        // failed to apply.
        let themes = make_display_named_themes(&[
            ("cyber-red", "Cyber Red"),
            ("catppuccin-mocha", "Catppuccin Mocha"),
            ("dracula", "Dracula"),
        ]);
        let mut picker = ThemePickerDialog::with_themes(Arc::new(themes[0].clone()), themes);
        assert_eq!(picker.selected, 0, "active theme is highlighted on open");

        let preview_id = picker.select_down().expect("navigation yields an id");
        assert_eq!(preview_id, "catppuccin-mocha");
        assert_eq!(picker.preview_theme.id, "catppuccin-mocha");

        let msg = picker.handle_key(key(KeyCode::Enter));
        assert!(
            matches!(msg, Some(TuiMsg::ThemeCommit { ref theme_id }) if theme_id == "catppuccin-mocha"),
            "Enter must commit the id, got {msg:?}"
        );
    }

    #[test]
    fn revert_captures_the_original_id_not_the_display_name() {
        // Regression: `original_id` came from `Theme.name`, so Esc could not
        // resolve it.
        let themes = make_display_named_themes(&[("nord", "Nord"), ("gruvbox", "Gruvbox")]);
        let mut picker = ThemePickerDialog::with_themes(Arc::new(themes[0].clone()), themes);
        let _ = picker.select_down();
        assert_eq!(picker.preview_original_id().as_deref(), Some("nord"));
    }

    #[test]
    fn selection_matches_by_id_when_display_names_collide() {
        let themes =
            make_display_named_themes(&[("cyber-red", "Cyber Red"), ("custom-red", "Cyber Red")]);
        let active = themes[1].clone();
        let mut picker = ThemePickerDialog::with_themes(Arc::new(active), themes);
        picker.initialize_selection();
        assert_eq!(picker.themes[picker.selected].id, "custom-red");
    }

    #[test]
    fn default_highlight_falls_back_to_the_default_theme_id() {
        // Regression: comparing `Theme.name` against an id can never match, so
        // the fallback was dead code.
        let themes = make_display_named_themes(&[("nord", "Nord"), ("cyber-red", "Cyber Red")]);
        // An active theme that is not in the list forces the fallback.
        let active = Theme {
            id: "not-listed".into(),
            name: "Not Listed".into(),
            ..Theme::dark()
        };
        let picker = ThemePickerDialog::with_themes(Arc::new(active), themes);
        assert_eq!(picker.themes[picker.selected].id, "cyber-red");
    }

    #[test]
    fn rows_are_one_line_and_carry_no_colour_code() {
        // Owner's words: "remove the color code and colored boxes". One theme,
        // one row, and no row may print a hex string.
        let pairs = [
            ("cyber-red", "Cyber Red"),
            ("nord", "Nord"),
            ("dracula", "Dracula"),
            ("gruvbox", "Gruvbox"),
            ("vesper", "Vesper"),
        ];
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_display_named_themes(&pairs),
        );
        let buf = render(&mut picker, 40, 20);
        let body = body_rows(&buf);
        assert_eq!(body.len(), 18, "40x20 leaves eighteen body rows");

        let listed: Vec<&String> = body.iter().filter(|row| !row.is_empty()).collect();
        assert_eq!(
            listed.len(),
            1 + pairs.len(),
            "one filter row and one row per theme, with no chip row: {listed:?}"
        );
        for (_, name) in pairs {
            assert_eq!(
                listed.iter().filter(|row| row.contains(name)).count(),
                1,
                "{name} must occupy exactly one row: {listed:?}"
            );
        }
        let text: String = body.concat();
        assert!(
            !text.contains('#'),
            "a hex colour code is the colour code the owner named: {text:?}"
        );
        assert!(
            !text.contains("808080"),
            "no swatch value may survive in any spelling: {text:?}"
        );
    }

    #[test]
    fn no_cell_paints_a_candidate_themes_colour() {
        // A unique sample primary makes "no cell paints it" checkable.
        let sample_colour = Color::Rgb(0xde, 0xad, 0xbe);
        let mut sample = Theme::dark();
        sample.id = "sample".into();
        sample.name = "Sample".into();
        sample.primary = sample_colour;
        sample.secondary = sample_colour;
        let chrome = Arc::new(Theme::dark());
        let mut picker =
            ThemePickerDialog::with_themes(Arc::clone(&chrome), vec![sample, Theme::light()]);
        let buf = render(&mut picker, 40, 20);

        let mut selection_painted = false;
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let cell = buf.cell((x, y)).expect("every cell in the area exists");
                assert_ne!(
                    cell.bg, sample_colour,
                    "a theme row painted a candidate's own colour at ({x},{y})"
                );
                selection_painted |= cell.bg == chrome.selection;
            }
        }
        assert!(
            selection_painted,
            "the highlighted row must stay a filled surface, or the check above \
             would pass for a body that paints no fill at all"
        );
    }

    #[test]
    fn wrap_moves_bottom_to_top_and_top_to_last() {
        // Acceptance criterion 3, through the real key path: a list is a ring.
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_themes(&["a", "b", "c", "d", "e"]),
        );
        assert_eq!(picker.selected, 0, "the list opens on its first row");
        assert_eq!(
            picker.select_down().as_deref(),
            Some("b"),
            "a step inside the list still moves one row"
        );

        picker.selected = 4;
        let msg = picker.handle_key(key(KeyCode::Char('j')));
        assert!(
            matches!(msg, Some(TuiMsg::ThemePreviewChanged { ref theme_id }) if theme_id == "a"),
            "j on the last theme must select the first, got {msg:?}"
        );
        assert_eq!(picker.selected, 0);

        let msg = picker.handle_key(key(KeyCode::Char('k')));
        assert!(
            matches!(msg, Some(TuiMsg::ThemePreviewChanged { ref theme_id }) if theme_id == "e"),
            "k on the first theme must select the last, got {msg:?}"
        );
        assert_eq!(picker.selected, 4);
    }

    #[test]
    fn paging_does_not_wrap() {
        // Acceptance criterion 4: a page stops at the ends under Wrap too.
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_themes(&["a", "b", "c", "d", "e"]),
        );
        // The default window is ten rows, so one page reaches the end.
        assert_eq!(picker.page_down().as_deref(), Some("e"));
        assert_eq!(
            picker.page_down().as_deref(),
            Some("e"),
            "PageDown on the last page must hold"
        );
        assert_eq!(picker.selected, 4);

        assert_eq!(picker.page_up().as_deref(), Some("a"));
        assert_eq!(
            picker.page_up().as_deref(),
            Some("a"),
            "PageUp on the first page must hold"
        );
        assert_eq!(picker.selected, 0);
    }

    #[test]
    fn filter_narrows_rows_and_is_bounded() {
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_display_named_themes(&[
                ("cyber-red", "Cyber Red"),
                ("nord", "Nord"),
                ("gruvbox", "Gruvbox"),
            ]),
        );
        let _ = picker.handle_key(key(KeyCode::Char('i')));
        for ch in "red".chars() {
            let _ = picker.handle_key(key(KeyCode::Char(ch)));
        }
        assert!(picker.filter.filtering());
        assert_eq!(
            picker.shown_indices(),
            vec![0],
            "'red' must match Cyber Red by display name and by id"
        );

        let buf = render(&mut picker, 40, 20);
        let body: String = body_rows(&buf).concat();
        assert!(body.contains("Cyber Red"), "{body:?}");
        assert!(
            !body.contains("Nord"),
            "a non-matching theme must not be listed: {body:?}"
        );
        assert!(
            body.contains("search red_"),
            "the filter row must show the query it is applying: {body:?}"
        );

        // Bounded: a held key stops at the ceiling.
        for _ in 0..200 {
            let _ = picker.handle_key(key(KeyCode::Char('x')));
        }
        assert_eq!(
            picker.filter.query().chars().count(),
            crate::components::list_filter::MAX_QUERY_LEN
        );
    }

    #[test]
    fn the_filter_matches_the_id_as_well_as_the_display_name() {
        // The id from `/theme list` is typeable even when no name letter helps.
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_display_named_themes(&[("cx-7", "Aurora"), ("nord", "Nord")]),
        );
        let _ = picker.handle_key(key(KeyCode::Char('i')));
        for ch in "cx-7".chars() {
            let _ = picker.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(
            picker.shown_indices(),
            vec![0],
            "'cx-7' appears only in the id"
        );
        assert_eq!(
            picker.selected_theme().map(|theme| theme.name.as_str()),
            Some("Aurora"),
            "Enter must commit the row the filter left on screen"
        );
    }

    #[test]
    fn esc_ladder_clears_before_it_reverts() {
        // §6: Insert to Normal keeps the query, the next Esc clears it, and only
        // the third leaves. A user who typed a filter must not lose the preview
        // on the keystroke that meant "stop typing".
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_display_named_themes(&[("cyber-red", "Cyber Red"), ("nord", "Nord")]),
        );
        let _ = picker.select_down();
        assert!(picker.is_previewing());

        let _ = picker.handle_key(key(KeyCode::Char('i')));
        for ch in "red".chars() {
            let _ = picker.handle_key(key(KeyCode::Char(ch)));
        }

        let msg = picker.handle_key(key(KeyCode::Esc));
        assert!(msg.is_none(), "the first Esc only leaves Insert: {msg:?}");
        assert!(matches!(
            picker.filter.mode(),
            crate::input::InputMode::Normal
        ));
        assert_eq!(
            picker.filter.query(),
            "red",
            "the query must survive the first Esc"
        );

        let msg = picker.handle_key(key(KeyCode::Esc));
        assert!(
            msg.is_none(),
            "the second Esc only clears the query: {msg:?}"
        );
        assert_eq!(picker.filter.query(), "", "the filter is gone");
        assert!(
            picker.is_previewing(),
            "clearing a filter must not revert the preview"
        );

        let msg = picker.handle_key(key(KeyCode::Esc));
        assert!(
            matches!(msg, Some(TuiMsg::ThemeRevert)),
            "only the third Esc leaves, and it reverts: {msg:?}"
        );
    }

    #[test]
    fn the_docked_column_paints_the_filter_row() {
        // The docked column is the box's other surface; a filter that only
        // worked in the modal would be a second grammar (§14).
        let mut picker = ThemePickerDialog::with_themes(
            Arc::new(Theme::dark()),
            make_display_named_themes(&[("cyber-red", "Cyber Red"), ("nord", "Nord")]),
        );
        let theme = Arc::clone(&picker.theme);
        let area = Rect::new(0, 0, 40, 16);
        let mut terminal =
            Terminal::new(TestBackend::new(area.width, area.height)).expect("test backend");
        terminal
            .draw(|frame| {
                use ratatui::widgets::{Block, Borders};
                Block::default()
                    .borders(Borders::ALL)
                    .render(area, frame.buffer_mut());
                picker.render_in_panel(frame, area, &theme);
            })
            .expect("a TestBackend draw cannot fail");
        let buf = terminal.backend().buffer().clone();
        let painted = rows(&buf);

        assert!(
            painted.iter().any(|row| row.contains("i to filter themes")),
            "the docked column must carry the filter row: {painted:?}"
        );
        assert!(
            painted.iter().any(|row| row.contains("Cyber Red")),
            "the docked column must carry the themes: {painted:?}"
        );
        assert!(
            painted[0].starts_with('┌') && painted[0].ends_with('┐'),
            "the host's top edge was overwritten: {:?}",
            painted[0]
        );
        let last = &painted[painted.len() - 1];
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the host's bottom edge was overwritten: {last:?}"
        );
        for row in &painted[1..painted.len() - 1] {
            assert_eq!(
                (row.chars().next(), row.chars().last()),
                (Some('│'), Some('│')),
                "the host's side edge was overwritten: {row:?}"
            );
        }
    }

    #[test]
    fn the_hint_sits_on_the_bottom_edge_rather_than_in_the_body() {
        // The footer lives on the frame, and the two states keep distinct verbs.
        let mut picker =
            ThemePickerDialog::with_themes(Arc::new(Theme::dark()), make_themes(&["a", "b", "c"]));
        let buf = render(&mut picker, 60, 20);
        let painted = rows(&buf);
        let bottom = &painted[painted.len() - 1];
        assert!(bottom.contains("Esc cancel"), "{bottom:?}");
        assert!(bottom.contains("Enter apply"), "{bottom:?}");
        assert!(bottom.contains("i filter"), "{bottom:?}");
        let body: String = body_rows(&buf).concat();
        assert!(
            !body.contains("Esc cancel"),
            "the hint belongs on the edge, not in a body row: {body:?}"
        );

        let _ = picker.select_down();
        let buf = render(&mut picker, 60, 20);
        let painted = rows(&buf);
        let bottom = &painted[painted.len() - 1];
        assert!(bottom.contains("Esc revert"), "{bottom:?}");
        assert!(bottom.contains("Enter commit"), "{bottom:?}");
    }

    #[test]
    fn small_height_still_lists_a_theme() {
        // Criterion 6: a small box must not paint an empty body. The old budget
        // reserved six chrome rows and two per theme, so it listed nothing.
        let mut picker =
            ThemePickerDialog::with_themes(Arc::new(Theme::dark()), make_themes(&["a", "b", "c"]));
        let buf = render(&mut picker, 40, 6);
        let body: String = body_rows(&buf).concat();
        assert!(
            body.contains('a'),
            "a six-row box must still name a theme: {body:?}"
        );
        assert!(
            picker.visible_rows >= 1,
            "the painted count and the cursor window must be the same positive number"
        );
    }
}
