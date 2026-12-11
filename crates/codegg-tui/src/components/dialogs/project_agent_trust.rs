use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::sync::Arc;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogEscDisposition, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::theme::Theme;
use codegg::protocol::core::ProjectAgentTrustState;

/// Escape dismisses; No records denial.
#[derive(Clone)]
pub struct ProjectAgentTrustDialog {
    state: ProjectAgentTrustState,
    selected_option: usize,
    saving: bool,
    error: Option<String>,
}

impl ProjectAgentTrustDialog {
    pub fn new(state: ProjectAgentTrustState) -> Self {
        Self {
            state,
            selected_option: 0,
            saving: false,
            error: None,
        }
    }

    pub fn set_state(&mut self, state: ProjectAgentTrustState) {
        self.state = state;
    }

    pub fn set_saving(&mut self, saving: bool) {
        self.saving = saving;
        if saving {
            self.error = None;
        }
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
        self.saving = false;
    }

    fn prompt(&self) -> &'static str {
        match self.state {
            ProjectAgentTrustState::Unanswered => "Allow agents to run in this project directory?",
            ProjectAgentTrustState::Denied => {
                "Agents were previously blocked in this directory. Allow them now?"
            }
            ProjectAgentTrustState::Allowed => "Agents are allowed in this project directory.",
        }
    }
}

impl Component for ProjectAgentTrustDialog {
    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        DialogEscDisposition::CloseInNormal
    }

    fn preferred_area(&self, available: Rect) -> Rect {
        crate::components::dialog_size::preferred_rows(available, 10)
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if self.saving {
            return None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.selected_option = 0,
            KeyCode::Down | KeyCode::Char('j') => self.selected_option = 1,
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                return Some(TuiMsg::ProjectAgentTrustAnswer { allowed: true });
            }
            KeyCode::Char('n') | KeyCode::Char('N') => {
                return Some(TuiMsg::ProjectAgentTrustAnswer { allowed: false });
            }
            KeyCode::Enter => {
                return Some(TuiMsg::ProjectAgentTrustAnswer {
                    allowed: self.selected_option == 0,
                });
            }
            KeyCode::Esc => return Some(TuiMsg::CloseDialog),
            _ => {}
        }
        None
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        matches!(msg, TuiMsg::CloseDialog).then_some(TuiMsg::CloseDialog)
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let chunks = Layout::vertical([
            Constraint::Length(Section::owned_height(2)),
            Constraint::Min(Section::owned_height(3)),
            Constraint::Length(Section::owned_height(2)),
        ])
        .split(area);

        let title = Section::new("Agent access", theme)
            .focused(true)
            .draw(chunks[0], frame.buffer_mut());
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "Project agent trust",
                Style::default().fg(theme.warning),
            ))),
            title,
        );

        let body = Section::plain(theme).draw(chunks[1], frame.buffer_mut());
        let mut lines = vec![Line::from(self.prompt())];
        if self.saving {
            lines.push(Line::from("Saving your choice…"));
        } else if let Some(error) = self.error.as_deref() {
            lines.push(Line::from(Span::styled(
                error,
                Style::default().fg(theme.warning),
            )));
        }
        frame.render_widget(Paragraph::new(lines), body);

        let options: Vec<Line> = ["Yes", "No"]
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let prefix = if index == self.selected_option {
                    "> "
                } else {
                    "  "
                };
                let style = if index == self.selected_option {
                    Style::default()
                        .fg(theme.accent_text)
                        .bg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.foreground)
                };
                Line::from(Span::styled(format!("{prefix}{option}"), style))
            })
            .collect();
        let hint =
            HintLine::from_items(&[("Esc", "dismiss"), ("↑↓", "select"), ("Enter", "answer")]);
        let hint_text = hint.render(0);
        let choices = Section::plain(theme)
            .hint(&hint_text)
            .draw(chunks[2], frame.buffer_mut());
        frame.render_widget(Paragraph::new(options), choices);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::ProjectAgentTrust
    }

    fn focusable_count(&self) -> usize {
        2
    }

    fn focused_index(&self) -> usize {
        self.selected_option
    }

    fn set_focused(&mut self, index: usize) {
        self.selected_option = index.min(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn rendered_text(state: ProjectAgentTrustState) -> String {
        let app = crate::app::App::new_for_testing("/tmp/project-agent-trust-render".into());
        let theme = app.ui_state.theme.clone();
        let mut dialog = ProjectAgentTrustDialog::new(state);
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("render trust dialog");
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_never_asked_directory_is_asked_directly() {
        let text = rendered_text(ProjectAgentTrustState::Unanswered);
        assert!(
            text.contains("Allow agents to run in this project directory?"),
            "the unanswered grant must ask directly: {text}"
        );
        assert!(
            text.contains("Yes") && text.contains("No"),
            "the box must offer both answers: {text}"
        );
    }

    #[test]
    fn a_previously_blocked_directory_says_so_and_offers_to_allow() {
        let text = rendered_text(ProjectAgentTrustState::Denied);
        assert!(
            text.contains("Agents were previously blocked in this directory."),
            "the denied grant must say the directory was previously blocked: {text}"
        );
        assert!(
            text.contains("Allow them now?"),
            "the denied grant must offer a way to change the choice: {text}"
        );
    }
}
