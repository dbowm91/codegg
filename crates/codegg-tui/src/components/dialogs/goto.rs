use crossterm::event::KeyEvent;
use ratatui::Frame;
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::theme::Theme;

#[derive(Clone)]
pub struct GotoDialog {
    pub theme: Arc<Theme>,
    pub input: String,
    pub total_messages: usize,
    pub target_index: Option<usize>,
    pub error: Option<String>,
}

/// The rows the box shows: the input and its status line. The verbs ride the
/// bottom edge, where they are chrome rather than a third body row.
const GOTO_BODY_ROWS: u16 = 2;

impl GotoDialog {
    pub fn new(total_messages: usize) -> Self {
        Self {
            theme: Arc::new(Theme::default()),
            input: String::new(),
            total_messages,
            target_index: None,
            error: None,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn set_total(&mut self, total: usize) {
        self.total_messages = total;
    }

    pub fn append_char(&mut self, c: char) {
        self.input.push(c);
        self.parse_input();
    }

    pub fn backspace(&mut self) {
        self.input.pop();
        self.parse_input();
    }

    pub fn clear(&mut self) {
        self.input.clear();
        self.target_index = None;
        self.error = None;
    }

    fn parse_input(&mut self) {
        self.error = None;
        self.target_index = None;

        if self.input.is_empty() {
            return;
        }

        let input = self.input.trim();

        if input.starts_with('+') || input.starts_with('-') {
            let offset: isize = match input.parse() {
                Ok(n) => n,
                Err(_) => {
                    self.error = Some("Invalid offset".to_string());
                    return;
                }
            };
            self.target_index = Some(offset.max(0) as usize);
            return;
        }

        match input.parse::<usize>() {
            Ok(idx) => {
                if idx == 0 {
                    self.error = Some("Index starts at 1".to_string());
                    return;
                }
                if idx > self.total_messages {
                    self.error = Some(format!("Max: {}", self.total_messages));
                    return;
                }
                self.target_index = Some(idx - 1);
            }
            Err(_) => {
                self.error = Some("Enter a number".to_string());
            }
        }
    }

    pub fn is_valid(&self) -> bool {
        self.target_index.is_some() && self.error.is_none()
    }

    pub fn get_index(&self) -> Option<usize> {
        self.target_index
    }
}

impl Component for GotoDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }

    fn preferred_area(&self, available: Rect) -> Rect {
        crate::components::dialog_size::preferred_rows(
            available,
            Section::owned_height(GOTO_BODY_ROWS),
        )
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Esc => Some(TuiMsg::CloseDialog),
            crossterm::event::KeyCode::Enter => {
                self.get_index().map(|index| TuiMsg::GotoMessage { index })
            }
            crossterm::event::KeyCode::Backspace => {
                self.backspace();
                None
            }
            crossterm::event::KeyCode::Char(ch)
                if key.modifiers == crossterm::event::KeyModifiers::NONE
                    || key.modifiers == crossterm::event::KeyModifiers::SHIFT =>
            {
                self.append_char(ch);
                None
            }
            _ => None,
        }
    }

    fn handle_paste(&mut self, text: String) -> Option<TuiMsg> {
        self.input.push_str(&text);
        self.parse_input();
        None
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.height < 3 {
            return;
        }

        let hint = HintLine::from_items(&[("Esc", "close"), ("Enter", "go")]);
        let inner = Section::new("Go to Message", theme)
            .focused(true)
            .hint(&hint.render(0))
            .draw(area, frame.buffer_mut());

        let input_display = if self.input.is_empty() {
            Span::raw("Enter message number...")
        } else {
            Span::raw(&self.input)
        };

        let status = if let Some(ref err) = self.error {
            Span::styled(err, Style::default().fg(theme.error))
        } else if let Some(idx) = self.target_index {
            Span::raw(format!(" → message {}", idx + 1))
        } else {
            Span::raw("")
        };

        let lines = vec![Line::from(input_display), Line::from(status)];

        let paragraph = Paragraph::new(lines)
            .style(Style::default().fg(theme.foreground))
            .wrap(ratatui::widgets::Wrap { trim: true });

        paragraph.render(inner, frame.buffer_mut());
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Goto
    }
}

#[cfg(test)]
mod dialog_frame {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// The box's own rows, painted into exactly the rect the host places it in.
    fn rows(dialog: &mut GotoDialog, rect: Rect, theme: &Arc<Theme>) -> Vec<String> {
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
    fn typed_input_updates_validation_and_enter_navigates_only_when_valid() {
        let mut dialog = GotoDialog::new(12);
        let none = crossterm::event::KeyModifiers::NONE;
        assert_eq!(
            dialog.handle_key(KeyEvent::new(crossterm::event::KeyCode::Char('1'), none,)),
            None
        );
        assert_eq!(dialog.input, "1");
        assert_eq!(
            dialog.handle_key(KeyEvent::new(crossterm::event::KeyCode::Char('3'), none,)),
            None
        );
        assert_eq!(dialog.error.as_deref(), Some("Max: 12"));
        assert_eq!(
            dialog.handle_key(KeyEvent::new(crossterm::event::KeyCode::Backspace, none)),
            None
        );
        assert!(dialog.is_valid());
        assert_eq!(
            dialog.handle_key(KeyEvent::new(crossterm::event::KeyCode::Enter, none)),
            Some(TuiMsg::GotoMessage { index: 0 })
        );

        let mut invalid = GotoDialog::new(12);
        invalid.handle_key(KeyEvent::new(crossterm::event::KeyCode::Char('x'), none));
        assert_eq!(invalid.input, "x");
        assert_eq!(invalid.error.as_deref(), Some("Enter a number"));
        assert_eq!(
            invalid.handle_key(KeyEvent::new(crossterm::event::KeyCode::Enter, none)),
            None
        );
    }

    #[test]
    fn the_goto_box_puts_its_verbs_on_the_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = GotoDialog::new(12);
        let screen = Rect::new(0, 0, 100, 30);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        // The stated preference is two body rows plus the border; the host's
        // floor lifts it to the minimum, and the verbs still cost no row.
        assert_eq!(
            dialog.preferred_area(screen).height,
            Section::owned_height(GOTO_BODY_ROWS),
            "the box states its two body rows plus the border, and the verbs cost none"
        );
        assert_eq!(
            rect.height,
            crate::components::dialog_size::MIN_DIALOG_HEIGHT,
            "the host floors the stated height at the minimum"
        );
        let rows = rows(&mut dialog, rect, &theme);

        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("Esc close") && last.contains("Enter go"),
            "the box's two verbs must be on its bottom edge: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the box's bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("Enter go")),
            "a body row still carries the verbs: {rows:#?}"
        );
    }
}
