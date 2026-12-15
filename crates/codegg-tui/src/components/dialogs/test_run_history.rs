use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Clear, List, ListItem, ListState, Paragraph};
use ratatui::Frame;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogEscDisposition, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::theme::Theme;
use codegg::protocol::dto::RunSummaryDto;

/// `/test history` selector. The validated RunList workspace travels with
/// the selected run so rerun never derives it from the active session.
#[derive(Debug, Clone)]
pub struct TestRunHistoryDialog {
    workspace_id: String,
    runs: Vec<RunSummaryDto>,
    selected: usize,
}

impl TestRunHistoryDialog {
    pub fn new(workspace_id: String, runs: Vec<RunSummaryDto>) -> Self {
        Self {
            workspace_id,
            runs,
            selected: 0,
        }
    }

    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    fn move_selection(&mut self, down: bool) {
        if self.runs.is_empty() {
            self.selected = 0;
        } else if down {
            self.selected = (self.selected + 1).min(self.runs.len() - 1);
        } else {
            self.selected = self.selected.saturating_sub(1);
        }
    }

    fn selected_run(&self) -> Option<&RunSummaryDto> {
        self.runs.get(self.selected)
    }
}

impl Component for TestRunHistoryDialog {
    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        DialogEscDisposition::CloseInNormal
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if !key.modifiers.is_empty() {
            return None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_selection(false);
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_selection(true);
                None
            }
            KeyCode::Enter | KeyCode::Char('r') => {
                let run = self.selected_run()?;
                Some(TuiMsg::RunRerun {
                    run_id: run.run_id.clone(),
                    workspace_id: Some(self.workspace_id.clone()),
                })
            }
            KeyCode::Esc => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(HintLine::from_items(&[
            ("j/k", "move"),
            ("Enter/r", "rerun"),
        ]))
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        frame.render_widget(Clear, area);
        let hint = self
            .keymap_hint_line()
            .map(|hint| hint.render(usize::from(area.width.saturating_sub(4)).max(1)))
            .unwrap_or_default();
        let inner = Section::new("Test run history", theme)
            .focused(true)
            .hint(&hint)
            .draw(area, frame.buffer_mut());
        if self.runs.is_empty() {
            frame.render_widget(
                Paragraph::new("No test runs found for this workspace."),
                inner,
            );
            return;
        }
        let items = self
            .runs
            .iter()
            .map(|run| {
                ListItem::new(Line::from(format!(
                    "{}  {}  {}",
                    run.status, run.run_id, run.command
                )))
            })
            .collect::<Vec<_>>();
        let mut state = ListState::default();
        state.select(Some(self.selected.min(self.runs.len() - 1)));
        let list = List::new(items).highlight_symbol("> ").highlight_style(
            Style::default()
                .fg(theme.selection_text)
                .bg(theme.selection),
        );
        frame.render_stateful_widget(list, inner, &mut state);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::TestRunHistory
    }

    fn is_modal(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::TestRunHistoryDialog;
    use crate::app::TuiMsg;
    use crate::components::component::{Component, DialogType};
    use codegg::protocol::dto::RunSummaryDto;

    fn summary(run_id: &str, workspace_id: Option<&str>) -> RunSummaryDto {
        RunSummaryDto {
            run_id: run_id.to_string(),
            kind: "test".to_string(),
            status: "completed".to_string(),
            started_at_ms: 0,
            completed_at_ms: Some(1),
            command: "cargo test".to_string(),
            workspace_id: workspace_id.map(str::to_string),
        }
    }

    #[test]
    fn selected_history_run_carries_validated_workspace() {
        let mut dialog = TestRunHistoryDialog::new(
            "workspace-history".to_string(),
            vec![
                summary("run-a", None),
                summary("run-b", Some("workspace-history")),
            ],
        );
        dialog.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(
            dialog.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Some(TuiMsg::RunRerun {
                run_id: "run-b".to_string(),
                workspace_id: Some("workspace-history".to_string()),
            })
        );
    }

    #[test]
    fn selected_history_run_without_summary_workspace_keeps_run_list_workspace() {
        let mut dialog = TestRunHistoryDialog::new(
            "workspace-history".to_string(),
            vec![summary("run-a", None)],
        );
        assert_eq!(
            dialog.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)),
            Some(TuiMsg::RunRerun {
                run_id: "run-a".to_string(),
                workspace_id: Some("workspace-history".to_string()),
            })
        );
    }

    #[test]
    fn empty_history_has_no_rerun_target() {
        let mut dialog = TestRunHistoryDialog::new("workspace-history".to_string(), Vec::new());
        assert_eq!(
            dialog.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)),
            None
        );
        assert_eq!(dialog.dialog_type(), DialogType::TestRunHistory);
    }
}
