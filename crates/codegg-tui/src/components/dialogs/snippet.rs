//! The `/snippet` box: a title list, an editor, and one literal insertion.
//! A failed read paints a sentence, never a count of zero.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};
use ratatui::Frame;
use std::sync::Arc;

use super::super::component::{Component, DialogEscDisposition, DialogType};
use super::super::dialog_size;
use super::super::hint_line::HintLine;
use super::super::list_filter::{KeyOutcome, ListFilter};
use super::super::section::{Section, SectionFrame};
use super::super::sidebar::clean_inline_text;
use crate::app::TuiMsg;
use crate::commands::snippet::SnippetIntent;
use crate::input::InputMode;
use crate::theme::Theme;

const DEFAULT_VISIBLE_ROWS: usize = 10;

const TITLE_WIDTH: usize = 40;

pub const SNIPPETS_UNAVAILABLE: &str = "snippets unavailable";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetRecord {
    pub id: String,
    pub title: String,
    pub body: String,
    pub revision: u64,
}

impl SnippetRecord {
    pub fn from_dto(dto: &codegg::protocol::core::SnippetDto) -> Self {
        Self {
            id: dto.id.clone(),
            title: dto.description.clone(),
            body: dto.command.clone(),
            revision: dto.revision,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetListState {
    Reading,
    Ready(Vec<SnippetRecord>),
    Unavailable(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorField {
    Title,
    Body,
}

impl EditorField {
    fn next(self) -> Self {
        match self {
            Self::Title => Self::Body,
            Self::Body => Self::Title,
        }
    }

    fn prev(self) -> Self {
        self.next()
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Body => "body",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetEditor {
    pub id: Option<String>,
    pub expected_revision: Option<u64>,
    pub title: String,
    pub body: String,
    pub field: EditorField,
    pub problem: Option<String>,
}

impl SnippetEditor {
    fn empty() -> Self {
        Self {
            id: None,
            expected_revision: None,
            title: String::new(),
            body: String::new(),
            field: EditorField::Title,
            problem: None,
        }
    }

    fn from_record(record: &SnippetRecord) -> Self {
        Self {
            id: Some(record.id.clone()),
            expected_revision: Some(record.revision),
            title: record.title.clone(),
            body: record.body.clone(),
            field: EditorField::Body,
            problem: None,
        }
    }

    fn push_char(&mut self, ch: char) {
        match self.field {
            EditorField::Title => self.title.push(ch),
            EditorField::Body => self.body.push(ch),
        }
    }

    fn pop(&mut self) {
        match self.field {
            EditorField::Title => {
                self.title.pop();
            }
            EditorField::Body => {
                self.body.pop();
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetDeleteArmed {
    pub id: String,
    pub title: String,
    pub revision: u64,
}

pub struct SnippetDialog {
    theme: Arc<Theme>,
    state: SnippetListState,
    filter: ListFilter,
    selection: usize,
    offset: usize,
    visible_rows: usize,
    editor: Option<SnippetEditor>,
    delete_armed: Option<SnippetDeleteArmed>,
    notice: Option<String>,
}

impl SnippetDialog {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self {
            theme,
            state: SnippetListState::Reading,
            filter: ListFilter::new(),
            selection: 0,
            offset: 0,
            visible_rows: DEFAULT_VISIBLE_ROWS,
            editor: None,
            delete_armed: None,
            notice: None,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    pub fn state(&self) -> &SnippetListState {
        &self.state
    }

    pub fn editor(&self) -> Option<&SnippetEditor> {
        self.editor.as_ref()
    }

    pub fn delete_armed(&self) -> Option<&SnippetDeleteArmed> {
        self.delete_armed.as_ref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn set_records(&mut self, records: Vec<SnippetRecord>) {
        self.state = SnippetListState::Ready(records);
        self.clamp_selection();
    }

    pub fn set_unavailable(&mut self, reason: String) {
        self.state = SnippetListState::Unavailable(reason);
        self.selection = 0;
        self.offset = 0;
    }

    pub fn set_notice(&mut self, notice: String) {
        self.notice = Some(notice);
    }

    pub fn clear_notice(&mut self) {
        self.notice = None;
    }

    pub fn selected_record(&self) -> Option<&SnippetRecord> {
        self.filtered().get(self.selection).copied()
    }

    pub fn remove_record(&mut self, id: &str) {
        if let SnippetListState::Ready(records) = &mut self.state {
            records.retain(|record| record.id != id);
        }
        self.clamp_selection();
    }

    pub fn begin_add(&mut self) {
        self.editor = Some(SnippetEditor::empty());
        self.delete_armed = None;
        self.notice = None;
    }

    pub fn begin_edit(&mut self, id: Option<&str>) -> bool {
        let Some(id) = id else {
            return false;
        };
        let Some(record) = self
            .records()
            .iter()
            .find(|record| record.id == id)
            .cloned()
        else {
            return false;
        };
        self.editor = Some(SnippetEditor::from_record(&record));
        self.delete_armed = None;
        self.notice = None;
        true
    }

    pub fn begin_delete(&mut self, id: Option<&str>) -> bool {
        let Some(id) = id else {
            return false;
        };
        let Some(record) = self
            .records()
            .iter()
            .find(|record| record.id == id)
            .cloned()
        else {
            return false;
        };
        self.delete_armed = Some(SnippetDeleteArmed {
            id: record.id,
            title: record.title,
            revision: record.revision,
        });
        self.editor = None;
        true
    }

    pub fn end_editor(&mut self) {
        self.editor = None;
    }

    pub fn end_delete(&mut self) {
        self.delete_armed = None;
    }

    fn records(&self) -> &[SnippetRecord] {
        match &self.state {
            SnippetListState::Ready(records) => records,
            SnippetListState::Reading | SnippetListState::Unavailable(_) => &[],
        }
    }

    fn filtered(&self) -> Vec<&SnippetRecord> {
        self.records()
            .iter()
            .filter(|record| self.filter.matches(&[&record.title]))
            .collect()
    }

    fn filtered_len(&self) -> usize {
        self.filtered().len()
    }

    fn clamp_selection(&mut self) {
        let len = self.filtered_len();
        if len == 0 {
            self.selection = 0;
        } else if self.selection >= len {
            self.selection = len - 1;
        }
    }

    fn step(&mut self, delta: isize) {
        let len = self.filtered_len();
        if len == 0 {
            self.selection = 0;
            return;
        }
        let len_i = len as isize;
        self.selection = ((self.selection as isize + delta).rem_euclid(len_i)) as usize;
    }

    fn page(&mut self, delta: isize) {
        self.step(delta * self.visible_rows.max(1) as isize);
    }

    fn hint_for_mode(&self) -> HintLine {
        let mut hint = HintLine::new();
        match (self.editor.is_some(), self.filter.mode()) {
            (true, _) => {
                hint.push("enter", "save")
                    .push("tab", "field")
                    .push("alt+enter", "newline")
                    .push_required("esc", "cancel");
            }
            (false, InputMode::Insert) => {
                hint.push("type", "filter")
                    .push("bksp", "edit")
                    .push_required("esc", "normal");
            }
            (false, InputMode::Normal) => {
                hint.push("a", "add")
                    .push("e", "edit")
                    .push("d", "delete")
                    .push("enter", "insert")
                    .push("i", "filter")
                    .push("hjkl", "move")
                    .push("^u/^d", "page")
                    .push_required("esc", "close");
            }
        }
        hint
    }

    fn insert_selected(&self) -> Option<TuiMsg> {
        let record = self.selected_record()?;
        Some(TuiMsg::Snippet(SnippetIntent::Insert {
            body: record.body.clone(),
        }))
    }

    fn commit_editor(&mut self) -> Option<TuiMsg> {
        let editor = self.editor.as_mut()?;
        if editor.title.trim().is_empty() {
            editor.problem = Some("a snippet needs a title".to_string());
            return None;
        }
        if editor.body.trim().is_empty() {
            editor.problem = Some("a snippet needs a body".to_string());
            return None;
        }
        Some(TuiMsg::Snippet(SnippetIntent::Upsert {
            id: editor.id.clone(),
            title: editor.title.trim().to_string(),
            body: editor.body.clone(),
            expected_revision: editor.expected_revision,
        }))
    }

    fn handle_editor_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            KeyCode::Esc => {
                self.editor = None;
                None
            }
            KeyCode::Tab => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.field = editor.field.next();
                }
                None
            }
            KeyCode::BackTab => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.field = editor.field.prev();
                }
                None
            }
            KeyCode::Enter if key.modifiers == KeyModifiers::ALT => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.body.push('\n');
                    editor.field = EditorField::Body;
                }
                None
            }
            KeyCode::Enter => self.commit_editor(),
            KeyCode::Backspace => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.pop();
                }
                None
            }
            KeyCode::Char('j') if key.modifiers == KeyModifiers::CONTROL => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.body.push('\n');
                }
                None
            }
            KeyCode::Char(ch)
                if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT =>
            {
                if let Some(editor) = self.editor.as_mut() {
                    editor.push_char(ch);
                }
                None
            }
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Delete
            | KeyCode::Insert
            | KeyCode::F(_)
            | KeyCode::Null
            | KeyCode::CapsLock
            | KeyCode::ScrollLock
            | KeyCode::NumLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Menu
            | KeyCode::KeypadBegin
            | KeyCode::Media(_)
            | KeyCode::Modifier(_) => None,
            KeyCode::Char(_) => None,
        }
    }

    fn handle_delete_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        let armed = self.delete_armed.clone()?;
        match key.code {
            KeyCode::Char('y') | KeyCode::Enter | KeyCode::Char('d') => {
                Some(TuiMsg::Snippet(SnippetIntent::Delete {
                    id: armed.id,
                    expected_revision: armed.revision,
                }))
            }
            KeyCode::Esc | KeyCode::Char('n') => {
                self.delete_armed = None;
                None
            }
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Backspace
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Insert
            | KeyCode::Delete
            | KeyCode::F(_)
            | KeyCode::Null
            | KeyCode::CapsLock
            | KeyCode::ScrollLock
            | KeyCode::NumLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Menu
            | KeyCode::KeypadBegin
            | KeyCode::Media(_)
            | KeyCode::Modifier(_)
            | KeyCode::Char(_) => None,
        }
    }

    fn handle_filter_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match self.filter.handle_key(key) {
            KeyOutcome::Exit => Some(TuiMsg::Snippet(SnippetIntent::Close)),
            KeyOutcome::Step(delta) => {
                self.step(delta);
                None
            }
            KeyOutcome::Page(delta) => {
                self.page(delta);
                None
            }
            KeyOutcome::Handled => {
                self.clamp_selection();
                None
            }
        }
    }

    fn paint_state(&self, width: u16) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(reason) = self.unavailable_reason() {
            lines.push(Line::from(Span::styled(
                format!("  {SNIPPETS_UNAVAILABLE}"),
                Style::default().fg(self.theme.error),
            )));
            lines.push(Line::from(Span::styled(
                format!(
                    "  {}",
                    clean_inline_text(reason, width.saturating_sub(4) as usize)
                ),
                Style::default().fg(self.theme.muted),
            )));
            return lines;
        }
        match &self.state {
            SnippetListState::Reading => lines.push(Line::from(Span::styled(
                "  reading snippets…",
                Style::default().fg(self.theme.muted),
            ))),
            SnippetListState::Unavailable(_) => {}
            SnippetListState::Ready(records) if records.is_empty() => {
                lines.push(Line::from(Span::styled(
                    "  no snippets yet — press a to add one",
                    Style::default().fg(self.theme.muted),
                )));
            }
            SnippetListState::Ready(_) => {
                let filtered = self.filtered();
                if filtered.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "No items match the current filter",
                        Style::default().fg(self.theme.muted),
                    )));
                } else {
                    for (index, record) in filtered.iter().enumerate() {
                        let selected = index == self.selection;
                        let marker = if selected { "▸ " } else { "  " };
                        let style = if selected {
                            Style::default()
                                .fg(self.theme.primary)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(self.theme.foreground)
                        };
                        lines.push(Line::from(Span::styled(
                            format!("{marker}{}", clean_inline_text(&record.title, TITLE_WIDTH)),
                            style,
                        )));
                    }
                }
            }
        }
        lines
    }

    fn unavailable_reason(&self) -> Option<&str> {
        match &self.state {
            SnippetListState::Unavailable(reason) => Some(reason),
            SnippetListState::Reading | SnippetListState::Ready(_) => None,
        }
    }

    fn editor_lines(&self, width: u16) -> Vec<Line<'static>> {
        let Some(editor) = self.editor.as_ref() else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        for field in [EditorField::Title, EditorField::Body] {
            let active = editor.field == field;
            let value = match field {
                EditorField::Title => editor.title.clone(),
                EditorField::Body => editor.body.replace('\n', "⏎"),
            };
            let shown = if value.is_empty() {
                format!("<{}>", field.label())
            } else {
                clean_inline_text(&value, width.saturating_sub(10) as usize)
            };
            let caret = if active { "_" } else { "" };
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {}: ", field.label()),
                    Style::default().fg(if active {
                        self.theme.primary
                    } else {
                        self.theme.muted
                    }),
                ),
                Span::styled(
                    format!("{shown}{caret}"),
                    Style::default().fg(if active {
                        self.theme.foreground
                    } else {
                        self.theme.muted
                    }),
                ),
            ]));
            if field == EditorField::Body {
                let note = if editor.id.is_some() {
                    " enter saves · tab switches · alt+enter newline"
                } else {
                    " enter adds · tab switches · alt+enter newline"
                };
                lines.push(Line::from(Span::styled(
                    note,
                    Style::default().fg(self.theme.muted),
                )));
            }
        }
        if let Some(problem) = editor.problem.as_deref() {
            lines.push(Line::from(Span::styled(
                format!(" {problem}"),
                Style::default().fg(self.theme.error),
            )));
        }
        lines
    }

    fn deletion_lines(&self) -> Vec<Line<'static>> {
        match self.delete_armed.as_ref() {
            Some(armed) => vec![Line::from(vec![
                Span::styled(" delete ", Style::default().fg(self.theme.error)),
                Span::styled(
                    clean_inline_text(&armed.title, TITLE_WIDTH),
                    Style::default().fg(self.theme.foreground),
                ),
                Span::styled(
                    "? y confirms · esc cancels",
                    Style::default().fg(self.theme.muted),
                ),
            ])],
            None => Vec::new(),
        }
    }
}

impl Component for SnippetDialog {
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if self.editor.is_some() {
            return self.handle_editor_key(key);
        }
        if self.delete_armed.is_some() {
            return self.handle_delete_key(key);
        }
        if self.filter.mode() == InputMode::Insert {
            return self.handle_filter_key(key);
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Some(TuiMsg::Snippet(SnippetIntent::Close)),
            KeyCode::Char('j') | KeyCode::Down => {
                self.step(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.step(-1);
                None
            }
            KeyCode::Char('h') => {
                self.selection = 0;
                None
            }
            KeyCode::Char('l') => {
                let len = self.filtered_len();
                self.selection = len.saturating_sub(1);
                None
            }
            KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => {
                self.page(-1);
                None
            }
            KeyCode::Char('d') if key.modifiers == KeyModifiers::CONTROL => {
                self.page(1);
                None
            }
            KeyCode::PageUp => {
                self.page(-1);
                None
            }
            KeyCode::PageDown => {
                self.page(1);
                None
            }
            KeyCode::Char('a') => {
                self.begin_add();
                None
            }
            KeyCode::Char('e') => {
                let id = self.selected_record().map(|record| record.id.clone());
                self.begin_edit(id.as_deref());
                None
            }
            KeyCode::Char('d') => {
                let id = self.selected_record().map(|record| record.id.clone());
                self.begin_delete(id.as_deref());
                None
            }
            KeyCode::Char('i') => {
                let _ = self.filter.handle_key(key);
                None
            }
            KeyCode::Enter => self.insert_selected(),
            KeyCode::Backspace
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Delete
            | KeyCode::Insert
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::F(_)
            | KeyCode::Null
            | KeyCode::CapsLock
            | KeyCode::ScrollLock
            | KeyCode::NumLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Menu
            | KeyCode::KeypadBegin
            | KeyCode::Media(_)
            | KeyCode::Modifier(_)
            | KeyCode::Char(_) => None,
        }
    }

    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        DialogEscDisposition::PreserveInsert
    }

    fn handles_tab(&self) -> bool {
        true
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(self.hint_for_mode())
    }

    fn preferred_area(&self, available: Rect) -> Rect {
        let body_rows = match self.editor.is_some() {
            true => 6,
            false => self.filtered_len().max(1),
        };
        let wanted = body_rows.min(DEFAULT_VISIBLE_ROWS) as u16;
        dialog_size::preferred_rows(
            available,
            dialog_size::legacy_height(available).max(wanted + 4),
        )
    }

    fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
        None
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
        let hint = self.hint_for_mode().render(0);
        let inner = Section::new("Snippets", theme)
            .frame(SectionFrame::Owned)
            .focused(true)
            .hint(&hint)
            .draw(area, frame.buffer_mut());
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        let footer_rows = 1;
        let mut body: Vec<Line<'static>> = self.paint_state(inner.width);
        let editor = self.editor_lines(inner.width);
        if !editor.is_empty() {
            body.push(Line::from(""));
            body.extend(editor);
        }
        body.extend(self.deletion_lines());
        let list_rows = inner
            .height
            .saturating_sub(footer_rows + body.len().min(inner.height as usize) as u16)
            as usize;
        let visible = list_rows.max(1);
        self.visible_rows = visible;
        if self.selection < self.offset {
            self.offset = self.selection;
        } else if self.selection >= self.offset + visible {
            self.offset = self.selection + 1 - visible;
        }
        let max_offset = body.len().saturating_sub(visible);
        self.offset = self.offset.min(max_offset);
        let painted: Vec<Line<'static>> =
            body.into_iter().skip(self.offset).take(visible).collect();
        let body_area = Rect {
            height: inner.height.saturating_sub(footer_rows),
            ..inner
        };
        Paragraph::new(painted)
            .style(Style::default().bg(theme.background))
            .wrap(Wrap { trim: false })
            .render(body_area, frame.buffer_mut());

        let footer_area = Rect {
            y: inner
                .y
                .saturating_add(inner.height)
                .saturating_sub(footer_rows),
            height: footer_rows,
            ..inner
        };
        let mut footer = Vec::new();
        if let Some(notice) = self.notice.as_deref() {
            footer.push(Span::styled(
                format!("{} ", clean_inline_text(notice, inner.width as usize / 2)),
                Style::default().fg(theme.error),
            ));
        }
        footer.extend(self.filter.filter_row(theme, "snippets"));
        Paragraph::new(Line::from(footer))
            .style(Style::default().bg(theme.background))
            .render(footer_area, frame.buffer_mut());
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Snippets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::component::FocusManager;
    use crossterm::event::{KeyCode, KeyEvent};

    fn dialog() -> SnippetDialog {
        SnippetDialog::new(Arc::new(Theme::default()))
    }

    fn painted_text(lines: Vec<Line<'static>>) -> String {
        lines
            .into_iter()
            .map(|line| {
                line.spans
                    .into_iter()
                    .map(|span| span.content.to_string())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn focus_manager_delivers_tab_to_snippet_editor() {
        let mut dialog = dialog();
        dialog.editor = Some(SnippetEditor::empty());
        let mut focus = FocusManager::new();
        assert!(focus.push(Box::new(dialog)));

        assert_eq!(
            focus.with_dialog::<SnippetDialog, _>(DialogType::Snippets, |dialog| {
                dialog.editor.as_ref().unwrap().field
            }),
            Some(EditorField::Title)
        );
        assert!(focus.handle_key(KeyEvent::from(KeyCode::Tab)).is_none());
        assert_eq!(
            focus.with_dialog::<SnippetDialog, _>(DialogType::Snippets, |dialog| {
                dialog.editor.as_ref().unwrap().field
            }),
            Some(EditorField::Body)
        );
        focus.handle_key(KeyEvent::from(KeyCode::Tab));
        assert_eq!(
            focus.with_dialog::<SnippetDialog, _>(DialogType::Snippets, |dialog| {
                dialog.editor.as_ref().unwrap().field
            }),
            Some(EditorField::Title)
        );
        focus.handle_key(KeyEvent::from(KeyCode::BackTab));
        assert_eq!(
            focus.with_dialog::<SnippetDialog, _>(DialogType::Snippets, |dialog| {
                dialog.editor.as_ref().unwrap().field
            }),
            Some(EditorField::Body)
        );
        focus.handle_key(KeyEvent::from(KeyCode::BackTab));
        assert_eq!(
            focus.with_dialog::<SnippetDialog, _>(DialogType::Snippets, |dialog| {
                dialog.editor.as_ref().unwrap().field
            }),
            Some(EditorField::Title)
        );
    }

    #[test]
    fn snippet_box_distinguishes_reading_empty_rows_and_unavailable() {
        let mut dialog = dialog();
        let reading = painted_text(dialog.paint_state(80));
        assert!(reading.contains("reading snippets"), "{reading}");
        assert!(!reading.contains("no snippets yet"), "{reading}");

        dialog.set_records(Vec::new());
        let empty = painted_text(dialog.paint_state(80));
        assert!(empty.contains("no snippets yet"), "{empty}");
        assert!(!empty.contains("reading snippets"), "{empty}");

        dialog.set_records(vec![SnippetRecord {
            id: "snippet-id".to_string(),
            title: "Build".to_string(),
            body: "cargo build".to_string(),
            revision: 1,
        }]);
        let loaded = painted_text(dialog.paint_state(80));
        assert!(loaded.contains("Build"), "{loaded}");
        assert!(!loaded.contains("no snippets yet"), "{loaded}");

        dialog.set_unavailable("older daemon".to_string());
        let unavailable = painted_text(dialog.paint_state(80));
        assert!(
            unavailable.contains("snippets unavailable"),
            "{unavailable}"
        );
        assert!(unavailable.contains("older daemon"), "{unavailable}");
        assert!(!unavailable.contains("no snippets yet"), "{unavailable}");
    }

    #[test]
    fn delete_confirmation_paints_and_y_dispatches_delete_while_escape_keeps_record() {
        let record = SnippetRecord {
            id: "snippet-id".to_string(),
            title: "Build".to_string(),
            body: "cargo build".to_string(),
            revision: 7,
        };
        let mut confirmed = dialog();
        confirmed.set_records(vec![record.clone()]);
        assert!(confirmed
            .handle_key(KeyEvent::from(KeyCode::Char('d')))
            .is_none());
        let confirmation = painted_text(confirmed.deletion_lines());
        assert!(confirmation.contains("delete Build? y confirms · esc cancels"));
        assert_eq!(
            confirmed.handle_key(KeyEvent::from(KeyCode::Char('y'))),
            Some(TuiMsg::Snippet(SnippetIntent::Delete {
                id: "snippet-id".to_string(),
                expected_revision: 7,
            }))
        );

        let mut cancelled = dialog();
        cancelled.set_records(vec![record]);
        assert!(cancelled
            .handle_key(KeyEvent::from(KeyCode::Char('d')))
            .is_none());
        assert!(cancelled.handle_key(KeyEvent::from(KeyCode::Esc)).is_none());
        assert!(cancelled.delete_armed().is_none());
        assert_eq!(
            cancelled.selected_record().map(|record| record.id.as_str()),
            Some("snippet-id")
        );
        assert!(cancelled.deletion_lines().is_empty());
    }

    #[test]
    fn empty_body_is_refused_by_name_without_emitting_a_write() {
        let mut dialog = dialog();
        dialog.begin_add();
        let editor = dialog.editor.as_mut().unwrap();
        editor.title = "Build".to_string();
        editor.field = EditorField::Body;
        assert!(dialog.handle_key(KeyEvent::from(KeyCode::Enter)).is_none());
        assert_eq!(
            dialog.editor().and_then(|editor| editor.problem.as_deref()),
            Some("a snippet needs a body")
        );
    }

    #[test]
    fn paint_state_shows_no_matches_only_when_filter_excludes_every_snippet() {
        let mut dialog = dialog();
        dialog.state = SnippetListState::Ready(vec![SnippetRecord {
            id: "snippet-id".to_string(),
            title: "Build".to_string(),
            body: "cargo build".to_string(),
            revision: 1,
        }]);
        for ch in "absent".chars() {
            dialog.filter.push(ch);
        }

        let no_matches = painted_text(dialog.paint_state(80));
        assert!(no_matches.contains("No items match the current filter"));

        dialog.filter.clear();
        let matches = painted_text(dialog.paint_state(80));
        assert!(matches.contains("Build"));
        assert!(!matches.contains("No items match the current filter"));
    }
}
