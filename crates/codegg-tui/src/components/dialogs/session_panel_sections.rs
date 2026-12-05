use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use ratatui::Frame;
use std::sync::Arc;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogEscDisposition, DialogType};
use super::super::dialog_size;
use super::super::hint_line::HintLine;
use super::super::list_filter::{KeyOutcome, ListFilter};
use super::super::section::{Section, SectionFrame};
use super::super::session_sections::{SectionSpec, SessionPanelSelection, SPECS};
use crate::app::TuiMsg;
use crate::input::InputMode;

const DEFAULT_VISIBLE_ROWS: usize = 12;
const LABEL_WIDTH: usize = 24;

fn hint_set(mode: InputMode) -> HintLine {
    let mut hint = HintLine::new();
    match mode {
        InputMode::Insert => {
            hint.push_required("Esc", "normal")
                .push("type", "filter")
                .push("Bksp", "edit")
                .push("Enter", "save");
        }
        InputMode::Normal => {
            hint.push("space", "toggle")
                .push("J/K", "move")
                .push("h/l", "page")
                .push("enter", "save")
                .push("esc", "cancel")
                .push("i", "filter");
        }
    }
    hint
}

pub struct SessionPanelSectionsDialog {
    theme: Arc<Theme>,
    selection: SessionPanelSelection,
    original: SessionPanelSelection,
    filter: ListFilter,
    highlight: usize,
    visible_rows: usize,
    offset: usize,
    notice: Option<String>,
}

impl SessionPanelSectionsDialog {
    pub fn new(theme: Arc<Theme>, selection: SessionPanelSelection) -> Self {
        Self {
            theme,
            original: selection.clone(),
            selection,
            filter: ListFilter::new(),
            highlight: 0,
            visible_rows: DEFAULT_VISIBLE_ROWS,
            offset: 0,
            notice: None,
        }
    }

    pub fn selection(&self) -> &SessionPanelSelection {
        &self.selection
    }

    pub fn original_selection(&self) -> &SessionPanelSelection {
        &self.original
    }

    fn selected_ids(&self) -> Vec<String> {
        self.selection
            .ids()
            .iter()
            .map(|id| id.as_str().to_string())
            .collect()
    }

    fn shown(&self) -> Vec<&'static SectionSpec> {
        let mut rows = Vec::with_capacity(SPECS.len());
        for id in self.selection.ids() {
            if let Some(spec) = SPECS.iter().find(|spec| spec.id == *id) {
                rows.push(spec);
            }
        }
        rows.extend(
            SPECS
                .iter()
                .filter(|spec| !self.selection.contains(spec.id)),
        );
        rows.retain(|spec| self.filter.matches(&[spec.id.as_str(), spec.label]));
        rows
    }

    fn current_highlight(&self) -> usize {
        self.highlight.min(self.shown().len().saturating_sub(1))
    }

    fn highlighted(&self) -> Option<&'static SectionSpec> {
        self.shown().get(self.current_highlight()).copied()
    }

    fn step(&mut self, delta: isize) {
        let len = self.shown().len();
        if len == 0 {
            self.highlight = 0;
            return;
        }
        self.highlight = (self.highlight as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    fn page(&mut self, delta: isize) {
        let amount = self.visible_rows.max(1) as isize;
        self.step(delta.saturating_mul(amount));
    }

    fn highlight_id(&mut self, id: crate::components::session_sections::SectionId) {
        if let Some(index) = self.shown().iter().position(|spec| spec.id == id) {
            self.highlight = index;
        } else {
            self.highlight = self.current_highlight();
        }
    }

    fn update_selection(&mut self, ids: Vec<String>) -> TuiMsg {
        self.selection = SessionPanelSelection::from_ids(&ids);
        self.notice = None;
        TuiMsg::SessionPanelSectionsPreview {
            sections: self.selected_ids(),
        }
    }

    fn toggle_highlighted(&mut self) -> Option<TuiMsg> {
        let spec = self.highlighted()?;
        if spec.required {
            self.notice = Some(format!("{} is required and cannot be hidden", spec.label));
            return None;
        }
        let id = spec.id;
        let mut ids = self.selected_ids();
        if let Some(index) = ids.iter().position(|candidate| candidate == id.as_str()) {
            ids.remove(index);
        } else {
            ids.push(id.as_str().to_string());
        }
        let message = self.update_selection(ids);
        self.highlight_id(id);
        Some(message)
    }

    fn move_highlighted(&mut self, delta: isize) -> Option<TuiMsg> {
        let spec = self.highlighted()?;
        let id = spec.id;
        let mut ids = self.selected_ids();
        let Some(index) = ids.iter().position(|candidate| candidate == id.as_str()) else {
            self.notice = Some("Only selected sections can be reordered".to_string());
            return None;
        };
        let target = (index as isize + delta).clamp(0, ids.len() as isize - 1) as usize;
        if target == index {
            self.notice = Some("The selected section is already at this end".to_string());
            return None;
        }
        ids.swap(index, target);
        let message = self.update_selection(ids);
        self.highlight_id(id);
        Some(message)
    }

    fn row(&self, spec: &'static SectionSpec, index: usize) -> Line<'static> {
        let highlighted = index == self.current_highlight();
        let selected_index = self.selection.ids().iter().position(|id| *id == spec.id);
        let selected = selected_index.is_some();
        let marker = if spec.required {
            "·"
        } else if selected {
            "x"
        } else {
            " "
        };
        let order = selected_index
            .map(|position| format!("{:>2}", position + 1))
            .unwrap_or_else(|| "  ".to_string());
        let label = format!("{:<width$}", spec.label, width = LABEL_WIDTH);
        let mut spans = vec![
            Span::styled(
                if highlighted { "▸ " } else { "  " }.to_string(),
                Style::default().fg(self.theme.primary),
            ),
            Span::styled(
                format!("[{marker}] [{order}] "),
                Style::default().fg(if selected {
                    self.theme.primary
                } else {
                    self.theme.border
                }),
            ),
            Span::styled(
                label,
                if highlighted {
                    Style::default()
                        .fg(self.theme.selection_text)
                        .bg(self.theme.selection)
                        .add_modifier(Modifier::BOLD)
                } else if selected {
                    Style::default().fg(self.theme.foreground)
                } else {
                    Style::default().fg(self.theme.muted)
                },
            ),
        ];
        if spec.required {
            spans.push(Span::styled(
                " required",
                Style::default().fg(self.theme.muted),
            ));
        }
        Line::from(spans)
    }

    fn render_body(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        self.theme = Arc::clone(theme);
        let hint = hint_set(self.filter.mode()).render(0);
        let inner = match chrome {
            SectionFrame::Owned => Section::new("Session panel sections", theme)
                .focused(true)
                .hint(&hint)
                .draw(area, frame.buffer_mut()),
            SectionFrame::Hosted => Section::plain(theme)
                .frame(SectionFrame::Hosted)
                .draw(area, frame.buffer_mut()),
        };
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        let filter_area = Rect { height: 1, ..inner };
        Paragraph::new(Line::from(self.filter.filter_row(theme, "sections")))
            .render(filter_area, frame.buffer_mut());
        if inner.height == 1 {
            return;
        }
        let notice_area = Rect {
            y: inner.y.saturating_add(1),
            height: 1,
            ..inner
        };
        let notice = self
            .notice
            .as_deref()
            .unwrap_or("Selected sections appear first; required rows stay enabled");
        Paragraph::new(Line::from(Span::styled(
            notice,
            Style::default().fg(theme.muted),
        )))
        .render(notice_area, frame.buffer_mut());

        let list_area = Rect {
            y: inner.y.saturating_add(2),
            height: inner.height.saturating_sub(2),
            ..inner
        };
        self.visible_rows = (list_area.height as usize).max(1);
        if list_area.height == 0 {
            return;
        }
        let rows = self.shown();
        if rows.is_empty() {
            Paragraph::new("  No matching sections").render(list_area, frame.buffer_mut());
            return;
        }
        let visible = list_area.height as usize;
        if self.highlight < self.offset {
            self.offset = self.highlight;
        } else if visible > 0 && self.highlight >= self.offset + visible {
            self.offset = self.highlight + 1 - visible;
        }
        self.offset = self.offset.min(rows.len().saturating_sub(visible));
        let lines = rows
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(visible)
            .map(|(index, spec)| self.row(spec, index))
            .collect::<Vec<_>>();
        Paragraph::new(lines).render(list_area, frame.buffer_mut());
    }
}

impl Component for SessionPanelSectionsDialog {
    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        DialogEscDisposition::PreserveInsert
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        let code = key.code;
        if self.filter.mode() == InputMode::Normal && key.modifiers == KeyModifiers::NONE {
            match code {
                KeyCode::Char('h') => {
                    self.page(-1);
                    return None;
                }
                KeyCode::Char('l') => {
                    self.page(1);
                    return None;
                }
                _ => {}
            }
        }
        match self.filter.handle_key(key) {
            KeyOutcome::Exit => Some(TuiMsg::SessionPanelSectionsRevert {
                sections: self
                    .original
                    .ids()
                    .iter()
                    .map(|id| id.as_str().to_string())
                    .collect(),
            }),
            KeyOutcome::Step(delta) => {
                self.step(delta);
                None
            }
            KeyOutcome::Page(delta) => {
                self.page(delta);
                None
            }
            KeyOutcome::Handled => {
                if code == KeyCode::Enter {
                    return Some(TuiMsg::SessionPanelSectionsCommit {
                        sections: self.selected_ids(),
                    });
                }
                if self.filter.mode() == InputMode::Insert {
                    return None;
                }
                match code {
                    KeyCode::Char(' ') => self.toggle_highlighted(),
                    KeyCode::Char('J') => self.move_highlighted(1),
                    KeyCode::Char('K') => self.move_highlighted(-1),
                    _ => None,
                }
            }
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint_set(self.filter.mode()))
    }

    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Hosted);
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    fn preferred_area(&self, available: Rect) -> Rect {
        let content = SPECS.len() as u16 + 2;
        let wanted = Section::owned_height(content);
        let ceiling = (available.height as u32 * 90 / 100) as u16;
        dialog_size::preferred_rows(available, wanted.min(ceiling))
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::SessionPanelSections
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn selection(ids: &[&str]) -> SessionPanelSelection {
        SessionPanelSelection::from_ids(&ids.iter().map(|id| id.to_string()).collect::<Vec<_>>())
    }

    fn dialog(ids: &[&str]) -> SessionPanelSectionsDialog {
        SessionPanelSectionsDialog::new(Arc::new(Theme::dark()), selection(ids))
    }

    #[test]
    fn space_toggles_and_emits_the_live_selection() {
        let mut dialog = dialog(&["vitals", "git", "todos"]);
        dialog.handle_key(key(KeyCode::Down));
        let message = dialog.handle_key(key(KeyCode::Char(' ')));
        assert_eq!(
            dialog.selection().stored(),
            "vitals,todos",
            "the box updates its local live selection"
        );
        assert_eq!(
            message,
            Some(TuiMsg::SessionPanelSectionsPreview {
                sections: vec!["vitals".to_string(), "todos".to_string()]
            })
        );
    }

    #[test]
    fn required_vitals_refuses_a_toggle_with_a_visible_reason() {
        let mut dialog = dialog(&["vitals", "git"]);
        assert_eq!(dialog.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(dialog.selection().stored(), "vitals,git");
        assert_eq!(
            dialog.notice.as_deref(),
            Some("Vitals is required and cannot be hidden")
        );
    }

    #[test]
    fn uppercase_j_and_k_reorder_only_inside_the_selected_section_block() {
        let mut dialog = dialog(&["vitals", "git", "todos"]);
        let moved = dialog.handle_key(KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT));
        assert_eq!(dialog.selection().stored(), "git,vitals,todos");
        assert_eq!(
            moved,
            Some(TuiMsg::SessionPanelSectionsPreview {
                sections: vec!["git".to_string(), "vitals".to_string(), "todos".to_string()]
            })
        );
        dialog.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT));
        assert_eq!(dialog.selection().stored(), "vitals,git,todos");
    }

    #[test]
    fn enter_commits_and_escape_restores_the_opening_order() {
        let mut editor = dialog(&["vitals", "git", "todos"]);
        editor.handle_key(key(KeyCode::Down));
        editor.handle_key(key(KeyCode::Char(' ')));
        assert_eq!(
            editor.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::SessionPanelSectionsCommit {
                sections: vec!["vitals".to_string(), "todos".to_string()]
            })
        );

        let mut canceled = dialog(&["vitals", "git", "todos"]);
        canceled.handle_key(key(KeyCode::Down));
        canceled.handle_key(key(KeyCode::Char(' ')));
        canceled.handle_key(key(KeyCode::Esc));
        assert_eq!(
            canceled.handle_key(key(KeyCode::Esc)),
            Some(TuiMsg::SessionPanelSectionsRevert {
                sections: vec!["vitals".to_string(), "git".to_string(), "todos".to_string()]
            })
        );
    }

    #[test]
    fn filtering_narrows_visible_rows_without_editing_the_selection() {
        let mut dialog = dialog(&["vitals", "git", "todos"]);
        let before = dialog.selection().clone();
        dialog.handle_key(key(KeyCode::Char('i')));
        for ch in "git".chars() {
            dialog.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(dialog.shown().len(), 1);
        assert_eq!(dialog.shown()[0].id.as_str(), "git");
        assert_eq!(dialog.selection(), &before);
    }

    #[test]
    fn insert_mode_keeps_h_l_j_and_k_as_filter_text() {
        let mut dialog = dialog(&["vitals", "git"]);
        let before = dialog.selection().clone();
        dialog.handle_key(key(KeyCode::Char('i')));
        dialog.handle_key(key(KeyCode::Char('h')));
        dialog.handle_key(key(KeyCode::Char('l')));
        dialog.handle_key(KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT));
        dialog.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT));
        assert_eq!(dialog.filter.query(), "hlJK");
        assert_eq!(dialog.selection(), &before);
    }

    #[test]
    fn normal_h_and_l_page_only_this_list() {
        let mut dialog = dialog(&[
            "vitals",
            "session",
            "git",
            "config",
            "goal",
            "plan",
            "todos",
            "subagents",
            "jobs",
            "mcp",
            "skills",
            "file-changes",
            "tool-programs",
            "agent-runs",
            "convergences",
        ]);
        dialog.handle_key(key(KeyCode::Char('l')));
        assert_eq!(
            dialog.highlighted().map(|spec| spec.id.as_str()),
            Some("tool-programs")
        );
        dialog.handle_key(key(KeyCode::Char('h')));
        assert_eq!(
            dialog.highlighted().map(|spec| spec.id.as_str()),
            Some("vitals")
        );
    }

    #[test]
    fn the_box_renders_at_the_required_column_widths() {
        for width in [100, 60, 40] {
            let theme = Arc::new(Theme::dark());
            let mut dialog = dialog(&["vitals", "git", "todos"]);
            let backend = TestBackend::new(width, 24);
            let mut terminal = Terminal::new(backend).expect("terminal");
            terminal
                .draw(|frame| dialog.render(frame, frame.area(), &theme))
                .expect("draw section editor");
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<Vec<_>>()
                .join("");
            assert!(text.contains("Session"), "width {width}: {text}");
            assert!(text.contains("Vitals"), "width {width}: {text}");
        }
    }
}
