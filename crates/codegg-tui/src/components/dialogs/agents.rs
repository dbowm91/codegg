//! `/agents` — the agent management surface, as a box and as a panel.
//!
//! One widget, two surfaces: the bare command opens a box, and `Shift+H/J/K/L`
//! docks that same widget into the side column. The box is *moved*, not copied,
//! so the cursor and any pending question travel with it — the `/files`
//! contract, reached through the same seams (`SectionFrame::Hosted`, a viewport
//! measured at render, and verbs that name a row rather than mutate one).
//!
//! It resolves no project and performs no agent mutation. The one thing it
//! decides alone is **whether to ask**: `d` on a destructive row raises a
//! question here rather than arming an invisible second press, because a
//! confirmation the reader cannot see is not a confirmation.

use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::hint_line::HintLine;
use super::super::scroll::CenteredScroll;
use super::super::section::{Section, SectionFrame};
use crate::app::TuiMsg;
use crate::commands::agent_editor::{
    agent_scope_label, can_restore, primary_action_label, AgentOrigin, AgentRow,
    AgentScopeQuestion, AgentSelection, ScopePurpose,
};

/// Maximum rows the surface holds before it refuses more.
///
/// The roster is a config-derived list, not a stream, so the ceiling is a
/// backstop against a pathological directory rather than a paging boundary.
pub const MAX_AGENT_ROWS: usize = 512;

const AGENT_MARKER_WIDTH: usize = 2;
const AGENT_NAME_WIDTH: usize = 18;
const AGENT_BADGE_WIDTH: usize = 24;
const MIN_DESCRIPTION_WIDTH: usize = 20;
const MAX_DESCRIPTION_WIDTH: usize = 60;

/// Fallback viewport height before the first render measures the real one.
const FALLBACK_ROWS: usize = 10;

/// What the surface is asking, if anything.
///
/// Both variants replace the list: a key that acted on a row underneath a
/// question would act on a row the reader cannot see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAsk {
    /// Where a new or moved agent should live.
    Scope(AgentScopeQuestion),
    /// Whether to carry out a destructive verb on one row.
    Confirm(AgentConfirm),
}

/// One destructive verb, stated before it happens.
///
/// The prose is fixed here rather than derived at render time, so the question
/// a reader answers is the operation the command layer will perform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConfirm {
    /// The row the verb acts on.
    pub name: String,
    /// `Delete`, `Disable` or `Remove override`.
    pub verb: &'static str,
    /// What is acted on, e.g. `the worktree agent \`reviewer\``.
    pub subject: String,
    /// What the row's file does, and how to undo it when that is possible.
    pub consequence: String,
    /// The intent answering `y`.
    pub action: AgentSelection,
}

impl AgentConfirm {
    /// State `row`'s destructive verb.
    ///
    /// A compiled-in default has no file to delete, so its verb disables it by
    /// writing an override — and that is reversible, which the consequence
    /// says rather than leaving the reader to discover it.
    fn for_row(row: &AgentRow) -> Self {
        let scope = agent_scope_label(row.scope);
        let subject = format!("the {} agent `{}`", origin_word(row.origin), row.name);
        let (verb, consequence) = if row.built_in && row.path.is_none() {
            (
                "Disable",
                "writes a global override that disables it; `d` on the row again re-enables it"
                    .to_string(),
            )
        } else if row.built_in {
            (
                "Remove override",
                format!("removes the {scope} override; the built-in becomes active again"),
            )
        } else {
            (
                "Delete",
                format!(
                    "removes {} from the {scope} agent directory; the agent is deleted",
                    row.path.as_deref().unwrap_or("its file")
                ),
            )
        };
        Self {
            name: row.name.clone(),
            verb,
            subject,
            consequence,
            action: AgentSelection::Delete,
        }
    }
}

/// The management surface's presentation state.
///
/// `ask` is the only state that changes what the keys mean; everything else is
/// a cursor and a window.
pub struct AgentsDialog {
    theme: Arc<Theme>,
    rows: Vec<AgentRow>,
    cursor: usize,
    scroll: CenteredScroll,
    /// Measured by the render, so a key between frames pages against the height
    /// the user can see. The host cannot supply it: a docked panel's key time has
    /// no painted rect, which is how `j` came to pin the selection to the top row.
    visible_height: usize,
    ask: Option<AgentAsk>,
    /// Why the roster could not be loaded, when it could not. The box opens
    /// either way and says this, because a command that opens nothing is
    /// indistinguishable from a command that is broken.
    unavailable: Option<String>,
}

impl AgentsDialog {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self {
            theme,
            rows: Vec::new(),
            cursor: 0,
            scroll: CenteredScroll::new(),
            visible_height: FALLBACK_ROWS,
            ask: None,
            unavailable: None,
        }
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    /// Replace the rows, keeping the cursor on the same agent **by name**: a
    /// save reloads the registry, and the row the reader was looking at must
    /// stay under the cursor even though the list behind it changed.
    pub fn set_rows(&mut self, rows: Vec<AgentRow>) {
        let previous = self.selected().map(|row| row.name.clone());
        self.rows = rows;
        self.rows.truncate(MAX_AGENT_ROWS);
        self.cursor = previous
            .and_then(|name| self.rows.iter().position(|row| row.name == name))
            .unwrap_or(0)
            .min(self.rows.len().saturating_sub(1));
        self.reveal();
    }

    /// Replace the rows after they changed on disk, cancelling any question: a
    /// question names a row, and if the roster moved underneath it the answer
    /// would name a row the reader no longer sees.
    pub fn reload_from(&mut self, rows: Vec<AgentRow>) {
        self.ask = None;
        self.unavailable = None;
        self.set_rows(rows);
    }

    /// Say why there is no roster, e.g. an unresolvable project.
    pub fn set_unavailable(&mut self, reason: String) {
        self.ask = None;
        self.rows.clear();
        self.cursor = 0;
        self.scroll = CenteredScroll::new();
        self.unavailable = Some(reason);
    }

    pub fn rows(&self) -> &[AgentRow] {
        &self.rows
    }

    /// The row under the cursor.
    pub fn selected(&self) -> Option<&AgentRow> {
        self.rows.get(self.cursor)
    }

    /// The pending question, if any.
    pub fn ask(&self) -> Option<&AgentAsk> {
        self.ask.as_ref()
    }

    /// Pose a question from the command layer — the scope a create or a move
    /// needs, which only that layer can resolve.
    pub fn set_ask(&mut self, ask: Option<AgentAsk>) {
        self.ask = ask;
    }

    /// Cancel whatever is pending, e.g. when the surface is closed.
    pub fn cancel_ask(&mut self) {
        self.ask = None;
    }

    /// Rows one page moves: two thirds of this surface's own window, the same
    /// step `/files` pages by.
    fn page_step(&self) -> isize {
        ((self.visible_height * 2) / 3).max(1) as isize
    }

    /// Keep the cursor inside the window, centred when it would otherwise
    /// leave it — exactly the `/files` clamp.
    fn reveal(&mut self) {
        self.scroll
            .clamp(self.cursor, self.rows.len(), self.visible_height);
    }

    fn move_cursor(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        self.cursor = if delta.is_negative() {
            self.cursor.saturating_sub(delta.unsigned_abs())
        } else {
            self.cursor
                .saturating_add(delta.unsigned_abs())
                .min(self.rows.len() - 1)
        };
        self.reveal();
    }

    fn home(&mut self) {
        self.cursor = 0;
        self.reveal();
    }

    fn end(&mut self) {
        self.cursor = self.rows.len().saturating_sub(1);
        self.reveal();
    }

    /// Turn a verb into a command-layer intent.
    ///
    /// `New` answers with no selected row, so `a` works on an empty roster;
    /// every other verb needs the row under the cursor.
    fn emit(&mut self, selection: AgentSelection) -> Option<TuiMsg> {
        let name = match selection {
            AgentSelection::New => String::new(),
            _ => self.selected()?.name.clone(),
        };
        self.ask = None;
        Some(TuiMsg::AgentAction { selection, name })
    }

    /// `d`: ask before a destructive verb, act at once on a re-enable.
    ///
    /// Removing a suppression restores availability, so there is nothing to
    /// confirm. Deleting a file or disabling a default is stated first.
    fn ask_delete(&mut self) -> Option<TuiMsg> {
        let row = self.selected()?.clone();
        if row.disabled {
            return self.emit(AgentSelection::Delete);
        }
        self.ask = Some(AgentAsk::Confirm(AgentConfirm::for_row(&row)));
        None
    }

    /// Answer the pending question, if it can be answered.
    ///
    /// An unavailable scope is refused rather than answered: its row carries
    /// the reason it cannot be used, and choosing it would hide that.
    fn answer(&mut self) -> Option<TuiMsg> {
        match self.ask.take()? {
            AgentAsk::Confirm(confirm) => Some(TuiMsg::AgentAction {
                selection: confirm.action,
                name: confirm.name,
            }),
            AgentAsk::Scope(question) => {
                let option = question.current()?;
                if !option.available {
                    self.ask = Some(AgentAsk::Scope(question));
                    return None;
                }
                let scope = option.scope;
                Some(TuiMsg::AgentScopeChosen {
                    purpose: question.purpose,
                    name: question.name,
                    scope,
                })
            }
        }
    }

    /// The keys the surface honours right now.
    fn hint(&self) -> HintLine {
        let mut line = HintLine::new();
        match self.ask.as_ref() {
            Some(AgentAsk::Scope(_)) => {
                line.push("jk", "move")
                    .push("enter", "choose")
                    .push("esc", "cancel");
                return line;
            }
            Some(AgentAsk::Confirm(_)) => {
                line.push("enter/y", "confirm").push("esc", "cancel");
                return line;
            }
            None => {}
        }
        let Some(row) = self.selected() else {
            line.push("a", "new").push("q", "close");
            return line;
        };
        line.push("jk", "move")
            .push("Ctrl+d/Ctrl+u", "page")
            .push("g/G", "ends")
            .push("a", "new");
        line.push("enter/l", primary_action_label(row));
        line.push("d", destructive_label(row));
        if can_restore(row) {
            line.push("r", "restore");
        }
        line.push("s", "scope").push("q", "close");
        line
    }

    /// The title; the count is the rows this surface holds.
    fn title(&self) -> String {
        format!(" Agents ({})", self.rows.len())
    }

    /// The body: the pending question, the empty state, or the roster.
    fn render_body(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.height == 0 || area.width == 0 {
            return;
        }
        self.visible_height = area.height as usize;
        match self.ask.clone() {
            Some(AgentAsk::Scope(question)) => render_scope(&question, frame, area, theme),
            Some(AgentAsk::Confirm(confirm)) => render_confirm(&confirm, frame, area, theme),
            None => self.render_rows(frame, area, theme),
        }
    }

    fn render_rows(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if let Some(reason) = self.unavailable.as_deref() {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(Span::styled(
                        "No agent roster for this tab",
                        Style::default()
                            .fg(theme.foreground)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(""),
                    Line::from(Span::styled(
                        reason.to_string(),
                        Style::default().fg(theme.muted),
                    )),
                ]),
                area,
            );
            return;
        }
        if self.rows.is_empty() {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    "No agents loaded — press `a` to add one",
                    Style::default().fg(theme.muted),
                ))),
                area,
            );
            return;
        }
        self.reveal();
        let description_width = (area.width as usize)
            .saturating_sub(AGENT_MARKER_WIDTH + AGENT_NAME_WIDTH + AGENT_BADGE_WIDTH)
            .min(MAX_DESCRIPTION_WIDTH);
        let show_description = description_width >= MIN_DESCRIPTION_WIDTH;
        let height = area.height as usize;
        let mut lines: Vec<Line> = Vec::with_capacity(height);
        for (index, row) in self
            .rows
            .iter()
            .enumerate()
            .skip(self.scroll.get())
            .take(height)
        {
            let selected = index == self.cursor;
            let base = if selected {
                Style::default().bg(theme.selection).fg(theme.foreground)
            } else {
                Style::default().fg(theme.foreground)
            };
            let marker = if selected { "▸" } else { " " };
            let badge = Style::default().fg(match row.origin {
                AgentOrigin::Default => theme.muted,
                AgentOrigin::Global => theme.warning,
                AgentOrigin::Project | AgentOrigin::Worktree => theme.secondary,
            });
            let description = if selected {
                base
            } else {
                Style::default().fg(theme.muted)
            };
            let mut spans = vec![
                Span::styled(format!("{marker} "), base),
                Span::styled(
                    format!(
                        "{:<width$}",
                        truncate(&row.name, AGENT_NAME_WIDTH),
                        width = AGENT_NAME_WIDTH
                    ),
                    base.add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "{:<width$}",
                        truncate(&badge_text(row), AGENT_BADGE_WIDTH),
                        width = AGENT_BADGE_WIDTH
                    ),
                    badge,
                ),
            ];
            if show_description {
                spans.push(Span::styled(
                    crate::wrap::ellipsize_to_width(&row.description, description_width),
                    description,
                ));
            }
            lines.push(Line::from(spans));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    /// The keys a pending question answers, and nothing else.
    fn handle_ask_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        let scope_pending = matches!(self.ask, Some(AgentAsk::Scope(_)));
        match key.code {
            KeyCode::Esc => {
                self.ask = None;
                None
            }
            KeyCode::Char('n') if !scope_pending => {
                self.ask = None;
                None
            }
            KeyCode::Char('j') | KeyCode::Down if scope_pending => {
                if let Some(AgentAsk::Scope(question)) = self.ask.as_mut() {
                    question.step(1);
                }
                None
            }
            KeyCode::Char('k') | KeyCode::Up if scope_pending => {
                if let Some(AgentAsk::Scope(question)) = self.ask.as_mut() {
                    question.step(-1);
                }
                None
            }
            KeyCode::Enter | KeyCode::Char('y') => self.answer(),
            _ => None,
        }
    }
}

impl Component for AgentsDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    /// A plain list box: no composer, no filter of its own, so the panel host
    /// may resolve `Shift+←/→/↑/↓` as the docking gesture before this widget
    /// sees the key. That is what makes `Shift+L` move the box into the column.
    fn docks_as_viewer(&self) -> bool {
        true
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(self.hint())
    }

    /// The roster alone: the host has already painted the edge, the title and
    /// the focus marker into this rect.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        self.render_body(frame, inner, theme);
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if self.ask.is_some() {
            return self.handle_ask_key(key);
        }
        // Checked before the character arms: a chord the hint advertises must
        // not be eaten by a movement letter.
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            let step = self.page_step();
            match key.code {
                KeyCode::Char('d') => {
                    self.move_cursor(step);
                    return None;
                }
                KeyCode::Char('u') => {
                    self.move_cursor(-step);
                    return None;
                }
                _ => {}
            }
        }
        match key.code {
            // `Esc` is the **mode** switch and never the exit; the box is left
            // with `q`, the panel with `Shift+Q`.
            KeyCode::Esc => None,
            KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                Some(TuiMsg::CloseDialog)
            }
            // `q` closes the box; `close_agents_box` makes it inert in the
            // docked panel, where there is nothing to close.
            KeyCode::Char('q') if key.modifiers.is_empty() => Some(TuiMsg::AgentsClose),
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_cursor(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_cursor(-1);
                None
            }
            KeyCode::Char('g') => {
                self.home();
                None
            }
            KeyCode::Char('G') => {
                self.end();
                None
            }
            // One verb, four spellings: `Enter` and `l` are the two the reader
            // arrives with, and `→`/`e` are what the footer has promised since
            // the panel shipped.
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right | KeyCode::Char('e') => {
                self.emit(AgentSelection::Edit)
            }
            KeyCode::Char('a') => self.emit(AgentSelection::New),
            KeyCode::Char('d') => self.ask_delete(),
            KeyCode::Char('r') if self.selected().is_some_and(can_restore) => {
                self.emit(AgentSelection::Restore)
            }
            KeyCode::Char('s') => self.emit(AgentSelection::Scope),
            _ => None,
        }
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
        let title = self.title();
        let hint = self.hint().render(0);
        let section = Section::verbatim(&title, theme).focused(true).hint(&hint);
        let inner = section.draw(area, frame.buffer_mut());
        self.render_body(frame, inner, theme);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Agents
    }
}

/// The word for a row's provenance, in a question.
fn origin_word(origin: AgentOrigin) -> &'static str {
    match origin {
        AgentOrigin::Default => "built-in",
        AgentOrigin::Global => "global",
        AgentOrigin::Project => "project",
        AgentOrigin::Worktree => "worktree",
    }
}

/// What `d` will do to `row`, for the hint row.
pub fn destructive_label(row: &AgentRow) -> &'static str {
    if row.disabled {
        "re-enable"
    } else if row.built_in && row.path.is_none() {
        "disable"
    } else if row.built_in {
        "remove override"
    } else {
        "delete"
    }
}

/// Every badge a row carries, as one line of text. Origin leads because it
/// decides where a write lands; the roster axes follow (ADR-0068).
pub fn badge_text(row: &AgentRow) -> String {
    let mut parts: Vec<&'static str> = vec![row.origin.badge()];
    if row.subagent {
        parts.push("subagent");
    }
    if row.default_axis {
        parts.push("default");
    }
    if row.disabled {
        parts.push("disabled");
    }
    parts.join(" ")
}

/// Draw the pending scope question. An unavailable scope stays on screen with
/// its own note, so no expected scope is hidden.
fn render_scope(question: &AgentScopeQuestion, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
    let verb = match question.purpose {
        ScopePurpose::New => "create",
        ScopePurpose::Move => "move",
    };
    let mut lines = vec![
        Line::from(Span::styled(
            format!("{verb} `{}` where?", question.name),
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    for (index, option) in question.options.iter().enumerate() {
        let selected = index == question.selected;
        let marker = if selected { "▸" } else { " " };
        let base = if !option.available {
            Style::default().fg(theme.muted)
        } else if selected {
            Style::default().bg(theme.selection).fg(theme.foreground)
        } else {
            Style::default().fg(theme.foreground)
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{marker} "), base),
            Span::styled(
                format!("{:<18}", option.label),
                base.add_modifier(Modifier::BOLD),
            ),
        ]));
        if let Some(note) = option.note.as_ref() {
            lines.push(Line::from(Span::styled(
                format!("    {}", truncate(note, 56)),
                Style::default().fg(theme.muted),
            )));
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// Draw a destructive verb before it happens: the question, what it removes,
/// and how to back out.
fn render_confirm(confirm: &AgentConfirm, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
    let lines = vec![
        Line::from(Span::styled(
            format!("{} {}?", confirm.verb, confirm.subject),
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!("  {}", truncate(&confirm.consequence, 60)),
            Style::default().fg(theme.warning),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "  enter or y to confirm · esc to cancel",
            Style::default().fg(theme.muted),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

/// Truncate to a display width, with an ellipsis when it does not fit.
fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_protocol::document::DocumentScope;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn row(name: &str, origin: AgentOrigin, path: Option<&str>) -> AgentRow {
        AgentRow {
            name: name.to_string(),
            description: "Reviews a change".to_string(),
            mode: "primary".to_string(),
            origin,
            path: path.map(str::to_string),
            scope: DocumentScope::Workspace,
            disabled: false,
            built_in: matches!(origin, AgentOrigin::Default),
            subagent: false,
            default_axis: false,
            source_path: None,
            override_only_disable: false,
        }
    }

    fn authored(name: &str) -> AgentRow {
        row(name, AgentOrigin::Worktree, Some("reviewer.toml"))
    }

    fn dialog_with(rows: Vec<AgentRow>) -> AgentsDialog {
        let mut dialog = AgentsDialog::new(Arc::new(Theme::default()));
        dialog.set_rows(rows);
        dialog
    }

    fn rendered_rows(dialog: &mut AgentsDialog, width: u16, height: u16) -> Vec<String> {
        let theme = Arc::new(Theme::dark());
        let screen = Rect::new(0, 0, width, height);
        let area = dialog.preferred_area(screen);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                .expect("test terminal");
        terminal
            .draw(|frame| {
                crate::components::component::Component::render(dialog, frame, area, &theme)
            })
            .expect("render dialog");
        terminal
            .backend()
            .buffer()
            .content()
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    }

    #[test]
    fn page_hint_spells_control_keys_consistently() {
        let dialog = dialog_with(vec![authored("reviewer")]);
        let hint = dialog.hint().render(0);
        assert!(hint.contains("Ctrl+d/Ctrl+u page"), "{hint:?}");
        assert!(!hint.contains("^d/^u"), "{hint:?}");
    }

    #[test]
    fn a_narrow_roster_omits_an_unreadable_description_stub() {
        let mut agent = authored("agent-zero");
        agent.description = "WXQ-description-marker must remain readable".to_string();
        let mut dialog = dialog_with(vec![agent]);
        let rows = rendered_rows(&mut dialog, 80, 24);
        let text = rows.concat();
        assert!(
            !text.contains("WX"),
            "an unreadable description prefix must be omitted at 80x24: {rows:#?}"
        );
    }

    #[test]
    fn a_wide_roster_keeps_its_existing_description() {
        let mut agent = authored("agent-zero");
        agent.description = "WXQ-description-marker must remain readable".to_string();
        let mut dialog = dialog_with(vec![agent]);
        let rows = rendered_rows(&mut dialog, 150, 45);
        let text = rows.concat();
        assert!(
            text.contains("WXQ-description-marker must remain readable"),
            "wide output changed: {rows:#?}"
        );
    }

    /// `d` states the verb, the subject and the consequence before it acts.
    /// The complaint it answers: the first press used to arm something no
    /// frame ever drew, so `d` looked like it had done nothing at all.
    #[test]
    fn d_states_the_delete_before_it_happens() {
        let mut dialog = dialog_with(vec![authored("reviewer")]);
        assert_eq!(dialog.handle_key(key(KeyCode::Char('d'))), None);
        let Some(AgentAsk::Confirm(confirm)) = dialog.ask() else {
            panic!("the first d must raise a question, not act");
        };
        assert_eq!(confirm.verb, "Delete");
        assert_eq!(confirm.name, "reviewer");
        assert!(
            confirm.subject.contains("reviewer"),
            "the question must name the row: {:?}",
            confirm.subject
        );
        assert!(
            !confirm.consequence.is_empty(),
            "a question that does not say what happens is not a question"
        );
    }

    /// The stated question is what `Enter` answers, and it answers with the
    /// row the question named.
    #[test]
    fn the_stated_delete_is_what_enter_carries_out() {
        let mut dialog = dialog_with(vec![authored("reviewer")]);
        dialog.handle_key(key(KeyCode::Char('d')));
        let answered = dialog.handle_key(key(KeyCode::Enter));
        let Some(TuiMsg::AgentAction { selection, name }) = answered else {
            panic!("Enter must answer the pending question");
        };
        assert_eq!(selection, AgentSelection::Delete);
        assert_eq!(name, "reviewer");
        assert!(dialog.ask().is_none(), "the answer clears the question");
    }

    /// `Esc` backs out of the question and leaves the agent alone.
    #[test]
    fn escaping_the_question_keeps_the_agent() {
        let mut dialog = dialog_with(vec![authored("reviewer")]);
        dialog.handle_key(key(KeyCode::Char('d')));
        assert_eq!(dialog.handle_key(key(KeyCode::Esc)), None);
        assert!(dialog.ask().is_none(), "Esc cancels the question");
        assert_eq!(
            dialog.handle_key(key(KeyCode::Esc)),
            None,
            "Esc is the mode switch and never a second delete"
        );
    }

    /// Removing a suppression restores availability, so it is not destructive
    /// and does not ask. This is the one `d` that stays a single press.
    #[test]
    fn re_enabling_a_disabled_row_needs_no_second_press() {
        let mut disabled = authored("reviewer");
        disabled.disabled = true;
        let mut dialog = dialog_with(vec![disabled]);
        let acted = dialog.handle_key(key(KeyCode::Char('d')));
        let Some(TuiMsg::AgentAction { selection, name }) = acted else {
            panic!("a re-enable restores availability and acts at once");
        };
        assert_eq!(selection, AgentSelection::Delete);
        assert_eq!(name, "reviewer");
    }

    /// A compiled-in default has no file to delete: the question says
    /// `Disable`, because that is what the command layer will do.
    #[test]
    fn a_built_in_with_no_file_is_disabled_rather_than_deleted() {
        let mut dialog = dialog_with(vec![row("build", AgentOrigin::Default, None)]);
        dialog.handle_key(key(KeyCode::Char('d')));
        let Some(AgentAsk::Confirm(confirm)) = dialog.ask() else {
            panic!("disabling a default is destructive too");
        };
        assert_eq!(confirm.verb, "Disable");
    }

    /// The scroll bug, pinned: moving down used to keep the selection on the
    /// top row, so every agent above the cursor was pushed out of view. The
    /// cursor keeps rows above it visible as it walks down a long roster.
    #[test]
    fn moving_down_keeps_the_rows_above_the_cursor_in_view() {
        let rows: Vec<AgentRow> = (0..30).map(|i| authored(&format!("agent-{i}"))).collect();
        let mut dialog = dialog_with(rows);
        for _ in 0..25 {
            dialog.handle_key(key(KeyCode::Char('j')));
        }
        let offset = dialog.scroll.get();
        assert!(
            offset > 0,
            "a cursor 25 rows down must have scrolled the window"
        );
        assert!(
            dialog.cursor > offset,
            "rows above the selection must stay visible: cursor {}, offset {}",
            dialog.cursor,
            offset
        );
        assert!(
            dialog.cursor < offset + dialog.visible_height,
            "the selection must stay inside its own window"
        );
    }

    /// `q` closes the box; `Esc` is the mode switch and keeps it.
    #[test]
    fn q_closes_the_box_and_escape_does_not() {
        let mut dialog = dialog_with(vec![authored("reviewer")]);
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('q'))),
            Some(TuiMsg::AgentsClose)
        );
        assert_eq!(dialog.handle_key(key(KeyCode::Esc)), None);
    }

    /// `Enter` and `l` are the same verb: open the config, which the
    /// command layer turns into an editor handoff.
    #[test]
    fn enter_and_l_both_ask_to_edit_the_selected_row() {
        for code in [KeyCode::Enter, KeyCode::Char('l')] {
            let mut dialog = dialog_with(vec![authored("reviewer")]);
            let asked = dialog.handle_key(key(code));
            let Some(TuiMsg::AgentAction { selection, name }) = asked else {
                panic!("{code:?} must name the edit verb");
            };
            assert_eq!(selection, AgentSelection::Edit);
            assert_eq!(name, "reviewer");
        }
    }
}
