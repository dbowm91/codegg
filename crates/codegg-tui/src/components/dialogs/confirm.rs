use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::theme::Theme;

#[derive(Clone)]
pub struct ConfirmDialog {
    pub title: String,
    pub message: String,
    pub confirmed: Option<bool>,
    pub selected_option: usize,
}

impl ConfirmDialog {
    pub fn new(title: String, message: String) -> Self {
        Self {
            title,
            message,
            confirmed: None,
            selected_option: 0,
        }
    }

    pub fn cursor_down(&mut self) {
        self.selected_option = (self.selected_option + 1).min(1);
    }

    pub fn cursor_up(&mut self) {
        if self.selected_option > 0 {
            self.selected_option -= 1;
        }
    }

    pub fn confirm(&mut self) {
        self.confirmed = Some(self.selected_option == 0);
    }
}

/// The content rows of each of the dialog's three boxes. `Section` adds the
/// border, so counting it here as well would shrink the box by two rows. The
/// options box holds the two choices; the keymap is its bottom-edge hint and
/// costs no row of its own.
const TITLE_ROWS: u16 = 2;
const MESSAGE_ROWS: u16 = 2;
const OPTIONS_ROWS: u16 = 2;

impl Component for ConfirmDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    fn preferred_area(&self, available: Rect) -> Rect {
        let chrome = Section::owned_height(TITLE_ROWS)
            + Section::owned_height(MESSAGE_ROWS)
            + Section::owned_height(OPTIONS_ROWS);
        let base = crate::components::dialog_size::preferred_rows(available, chrome);
        let inner_width = base.width.saturating_sub(2).max(1);
        let message_rows = Paragraph::new(self.message.clone())
            .wrap(Wrap { trim: true })
            .line_count(inner_width)
            .max(1) as u16;
        crate::components::dialog_size::preferred_rows(
            available,
            Section::owned_height(TITLE_ROWS)
                + Section::owned_height(message_rows.max(MESSAGE_ROWS))
                + Section::owned_height(OPTIONS_ROWS),
        )
    }

    fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                self.cursor_up();
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                self.cursor_down();
            }
            crossterm::event::KeyCode::Enter => {
                self.confirm();
                return Some(TuiMsg::ConfirmResult(self.confirmed));
            }
            crossterm::event::KeyCode::Esc => {
                self.confirmed = Some(false);
                return Some(TuiMsg::ConfirmResult(self.confirmed));
            }
            _ => {}
        }
        None
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => {
                self.confirmed = Some(false);
                Some(TuiMsg::CloseDialog)
            }
            _ => None,
        }
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let chunks = Layout::vertical([
            Constraint::Length(Section::owned_height(TITLE_ROWS)),
            Constraint::Min(Section::owned_height(MESSAGE_ROWS)),
            Constraint::Length(Section::owned_height(OPTIONS_ROWS)),
        ])
        .split(area);

        let title_inner = Section::new("Confirm", theme)
            .focused(true)
            .draw(chunks[0], frame.buffer_mut());
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                &self.title,
                Style::default().fg(theme.warning),
            ))),
            title_inner,
        );

        let message_inner = Section::plain(theme).draw(chunks[1], frame.buffer_mut());
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                &self.message,
                Style::default().fg(theme.foreground),
            )))
            .wrap(Wrap { trim: true }),
            message_inner,
        );

        let options: Vec<Line> = ["Yes", "No"]
            .iter()
            .enumerate()
            .map(|(i, opt)| {
                let prefix = if i == self.selected_option {
                    "> "
                } else {
                    "  "
                };
                let style = if i == self.selected_option {
                    // `accent_text`, not white: the option is drawn on the
                    // accent *fill*, and white-on-white is what this used to
                    // render under a light theme.
                    Style::default().fg(theme.accent_text).bg(theme.primary)
                } else {
                    Style::default().fg(theme.foreground)
                };
                Line::from(Span::styled(format!("{prefix}{opt}"), style))
            })
            .collect();

        // The three gestures are chrome, so they ride the options box's
        // bottom edge — which is this dialog's bottom edge — instead of
        // costing the box a third interior row. The box itself stays: it holds
        // the two choices.
        let hint =
            HintLine::from_items(&[("Esc", "cancel"), ("↑↓", "select"), ("Enter", "confirm")]);
        let hint_text = hint.render(0);
        let options_inner = Section::plain(theme)
            .hint(&hint_text)
            .draw(chunks[2], frame.buffer_mut());
        frame.render_widget(Paragraph::new(options), options_inner);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Confirm
    }

    fn focusable_count(&self) -> usize {
        2
    }

    fn focused_index(&self) -> usize {
        self.selected_option
    }

    fn set_focused(&mut self, idx: usize) {
        self.selected_option = idx.min(1);
    }
}

impl Default for ConfirmDialog {
    fn default() -> Self {
        Self::new("Confirm".to_string(), "Are you sure?".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn a_long_repository_removal_message_wraps_inside_the_confirm_dialog() {
        let theme = Arc::new(Theme::dark());
        let message = "Remove repository beta? Its sessions are archived; files and worktrees are not deleted. Add it again to restore.";
        let mut dialog = ConfirmDialog::new("Remove Repository".to_string(), message.to_string());
        let screen = Rect::new(0, 0, 150, 45);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let mut terminal =
            Terminal::new(TestBackend::new(screen.width, screen.height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, rect, &theme))
            .expect("draw");

        let mut drawn = String::new();
        for y in rect.y..rect.y + rect.height {
            for x in rect.x + 1..rect.x + rect.width.saturating_sub(1) {
                if let Some(cell) = terminal.backend().buffer().cell((x, y)) {
                    drawn.push_str(cell.symbol());
                }
            }
            drawn.push('\n');
        }
        let normalized = drawn.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            normalized.contains(message),
            "the full repository-removal message must be visible; it drew:\n{drawn}"
        );
        assert!(normalized.contains("Yes"));
        assert!(normalized.contains("No"));
    }

    #[test]
    fn both_options_and_the_keymap_fit_the_stated_preference_at_24_rows() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = ConfirmDialog::new("Delete".to_string(), "Are you sure?".to_string());
        let screen = Rect::new(0, 0, 80, 24);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let mut terminal =
            Terminal::new(TestBackend::new(screen.width, screen.height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, rect, &theme))
            .expect("draw");

        let mut drawn = String::new();
        for y in rect.y..rect.y + rect.height {
            for x in rect.x..rect.x + rect.width {
                if let Some(cell) = terminal.backend().buffer().cell((x, y)) {
                    drawn.push_str(cell.symbol());
                }
            }
            drawn.push('\n');
        }
        for row in ["Yes", "No", "Enter confirm"] {
            assert!(
                drawn.contains(row),
                "a 24-row Confirm must show {row:?} without scrolling; it drew:\n{drawn}"
            );
        }
    }
}

#[cfg(test)]
mod dialog_frame {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// The box's own rows, painted into exactly the rect the host places it in.
    fn rows(dialog: &mut ConfirmDialog, rect: Rect, theme: &Arc<Theme>) -> Vec<String> {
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
    fn the_confirm_verbs_ride_the_options_boxs_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = ConfirmDialog::new("Delete".to_string(), "Are you sure?".to_string());
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let rows = rows(&mut dialog, rect, &theme);

        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Enter confirm"),
            "the confirm box's verbs must be on its bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the options box's bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Enter confirm")),
            "a body row still carries the verbs: {rows:#?}"
        );
        // The surface the keymap used to live inside still holds the choices.
        assert!(
            rows.iter().any(|row| row.contains("Yes")) && rows.iter().any(|row| row.contains("No")),
            "collapsing the keymap must not remove the selectable options: {rows:#?}"
        );
    }
}
