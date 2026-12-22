//! The hosted Debug panel and its matching dialog.
//!
//! One widget serves both the modal box and the docked side panel. It adopts
//! bounded snapshots from the app-owned DebugPanelState each frame and never
//! spawns an adapter or synthesizes debuggee facts. The daemon owns sessions,
//! breakpoints, threads, frames, scopes, variables and console output; the
//! dialog keeps only its local cursor, focus section, picker flag and bounded
//! text prompts.

use std::sync::Arc;

use codegg::protocol::debug::{
    DebugAdapterDto, DebugBreakpointDto, DebugConfigurationDto, DebugLaunchKindDto, DebugScopeDto,
    DebugSessionDto, DebugSessionStateDto, DebugStackFrameDto, DebugThreadDto, DebugVariableDto,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{centered_rect, Component, DialogEscDisposition, DialogType};
use super::super::hint_line::HintLine;
use super::super::section::{Section, SectionFrame};
use crate::app::state::debug_panel::{DebugPanelState, DebugWatch};
use crate::app::TuiMsg;

const LAUNCHER_ACTIONS: [&str; 4] = [
    "New Session",
    "Edit debug.json",
    "Debugger Docs",
    "Debugger Extensions",
];
const MAX_PROMPT_BYTES: usize = codegg::protocol::debug::MAX_DEBUG_EVALUATE_BYTES;
const MAX_CONSOLE_ROWS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Threads,
    Frames,
    Variables,
    Watches,
    Console,
}

impl Focus {
    fn next(self) -> Self {
        match self {
            Focus::Threads => Focus::Frames,
            Focus::Frames => Focus::Variables,
            Focus::Variables => Focus::Watches,
            Focus::Watches => Focus::Console,
            Focus::Console => Focus::Threads,
        }
    }

    fn prev(self) -> Self {
        match self {
            Focus::Threads => Focus::Console,
            Focus::Frames => Focus::Threads,
            Focus::Variables => Focus::Frames,
            Focus::Watches => Focus::Variables,
            Focus::Console => Focus::Watches,
        }
    }
}

pub struct DebugDialog {
    adapters: Vec<DebugAdapterDto>,
    configurations: Vec<DebugConfigurationDto>,
    sessions: Vec<DebugSessionDto>,
    active_session_id: Option<String>,
    breakpoints: Vec<DebugBreakpointDto>,
    threads: Vec<DebugThreadDto>,
    frames: Vec<DebugStackFrameDto>,
    scopes: Vec<DebugScopeDto>,
    variables: Vec<DebugVariableDto>,
    console: Vec<String>,
    watches: Vec<DebugWatch>,
    selected_thread_id: Option<i64>,
    selected_frame_id: Option<i64>,
    notice: Option<String>,
    focus: Focus,
    launcher_cursor: usize,
    config_cursor: usize,
    thread_cursor: usize,
    frame_cursor: usize,
    variable_cursor: usize,
    watch_cursor: usize,
    console_scroll: usize,
    picker: bool,
    show_adapters: bool,
    watch_prompt: Option<String>,
    console_prompt: Option<String>,
}

impl DebugDialog {
    pub fn new() -> Self {
        Self {
            adapters: Vec::new(),
            configurations: Vec::new(),
            sessions: Vec::new(),
            active_session_id: None,
            breakpoints: Vec::new(),
            threads: Vec::new(),
            frames: Vec::new(),
            scopes: Vec::new(),
            variables: Vec::new(),
            console: Vec::new(),
            watches: Vec::new(),
            selected_thread_id: None,
            selected_frame_id: None,
            notice: None,
            focus: Focus::Threads,
            launcher_cursor: 0,
            config_cursor: 0,
            thread_cursor: 0,
            frame_cursor: 0,
            variable_cursor: 0,
            watch_cursor: 0,
            console_scroll: 0,
            picker: false,
            show_adapters: false,
            watch_prompt: None,
            console_prompt: None,
        }
    }

    /// Adopt the authority's bounded projections for the next frame.
    pub(crate) fn adopt(&mut self, state: &DebugPanelState) {
        self.adapters = state.adapters().to_vec();
        self.configurations = state.configurations().to_vec();
        self.sessions = state.sessions().to_vec();
        self.active_session_id = state.active_session_id().map(str::to_string);
        self.breakpoints = state.breakpoints().to_vec();
        self.threads = state.threads().to_vec();
        self.frames = state.frames().to_vec();
        self.scopes = state.scopes().to_vec();
        self.variables = state.variables().to_vec();
        self.console = state.console().to_vec();
        self.watches = state.watches().to_vec();
        self.selected_thread_id = state.selected_thread_id();
        self.selected_frame_id = state.selected_frame_id();
        self.notice = state.notice().map(str::to_string);

        let launcher_len = self.sessions.len() + LAUNCHER_ACTIONS.len();
        self.launcher_cursor = self.launcher_cursor.min(launcher_len.saturating_sub(1));
        self.config_cursor = clamp_index(self.config_cursor, self.configurations.len());
        self.thread_cursor = clamp_index(self.thread_cursor, self.threads.len());
        self.frame_cursor = clamp_index(self.frame_cursor, self.frames.len());
        self.variable_cursor = clamp_index(self.variable_cursor, self.variables.len());
        self.watch_cursor = clamp_index(self.watch_cursor, self.watches.len());
        self.console_scroll = self.console_scroll.min(self.console.len());
        if self.active_session().is_none() {
            self.watch_prompt = None;
            self.console_prompt = None;
        } else {
            self.picker = false;
        }
    }

    fn active_session(&self) -> Option<&DebugSessionDto> {
        let id = self.active_session_id.as_deref()?;
        self.sessions.iter().find(|session| session.id == id)
    }

    fn title(&self) -> String {
        if let Some(session) = self.active_session() {
            format!("Debug — {}", one_line(&session.label))
        } else if self.picker {
            "Debug — New Session".to_string()
        } else {
            "Debug".to_string()
        }
    }

    fn hint_line(&self) -> HintLine {
        let mut hint = HintLine::new();
        if self.watch_prompt.is_some() || self.console_prompt.is_some() {
            hint.push("Enter", "submit").push("Esc", "cancel");
        } else if self.picker {
            hint.push("j/k", "select")
                .push("Enter", "start")
                .push("Esc", "back");
        } else if self.active_session().is_some() {
            hint.push("c", "continue")
                .push("p", "pause")
                .push("n", "next")
                .push("i", "step-in")
                .push("o", "step-out")
                .push("s", "stop")
                .push("Tab", "section")
                .push("j/k", "move")
                .push("w", "watch")
                .push("d", "remove")
                .push(":", "console")
                .push("q", "close");
        } else {
            hint.push("j/k", "select")
                .push("Enter", "action")
                .push("r", "refresh")
                .push("q", "close");
        }
        hint
    }

    fn handle_prompt_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        let watching = self.watch_prompt.is_some();
        match key.code {
            KeyCode::Esc => {
                self.watch_prompt = None;
                self.console_prompt = None;
                None
            }
            KeyCode::Enter => {
                let buffer = if watching {
                    self.watch_prompt.take()
                } else {
                    self.console_prompt.take()
                }
                .unwrap_or_default();
                let text = buffer.trim().to_string();
                if text.is_empty() {
                    return None;
                }
                if watching {
                    Some(TuiMsg::DebugPanelAddWatch(text))
                } else {
                    Some(TuiMsg::DebugPanelConsoleInput(text))
                }
            }
            KeyCode::Backspace => {
                if let Some(buffer) = self.watch_prompt.as_mut().or(self.console_prompt.as_mut()) {
                    buffer.pop();
                }
                None
            }
            KeyCode::Char(ch) => {
                if let Some(buffer) = self.watch_prompt.as_mut().or(self.console_prompt.as_mut()) {
                    if buffer.len() < MAX_PROMPT_BYTES {
                        buffer.push(ch);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn handle_picker_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.picker = false;
                None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.config_cursor = step_index(self.config_cursor, self.configurations.len(), 1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.config_cursor = step_index(self.config_cursor, self.configurations.len(), -1);
                None
            }
            KeyCode::Char('r') => Some(TuiMsg::DebugPanelRefresh),
            KeyCode::Enter => {
                let (kind, label) = self
                    .configurations
                    .get(self.config_cursor)
                    .map(|configuration| (configuration.request, configuration.label.clone()))?;
                self.picker = false;
                Some(TuiMsg::DebugPanelLaunch {
                    kind,
                    label: Some(label),
                })
            }
            _ => None,
        }
    }

    fn handle_launcher_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                let len = self.sessions.len() + LAUNCHER_ACTIONS.len();
                self.launcher_cursor = step_index(self.launcher_cursor, len, 1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let len = self.sessions.len() + LAUNCHER_ACTIONS.len();
                self.launcher_cursor = step_index(self.launcher_cursor, len, -1);
                None
            }
            KeyCode::Char('r') => Some(TuiMsg::DebugPanelRefresh),
            KeyCode::Char('q') => Some(TuiMsg::DebugPanelClose),
            KeyCode::Enter => self.activate_launcher(),
            _ => None,
        }
    }

    fn activate_launcher(&mut self) -> Option<TuiMsg> {
        let len = self.sessions.len() + LAUNCHER_ACTIONS.len();
        let index = self.launcher_cursor.min(len.saturating_sub(1));
        if index < self.sessions.len() {
            return Some(TuiMsg::DebugPanelSelectSession(
                self.sessions[index].id.clone(),
            ));
        }
        match index - self.sessions.len() {
            0 => {
                self.picker = true;
                self.config_cursor = 0;
                if self.configurations.is_empty() {
                    Some(TuiMsg::DebugPanelRefresh)
                } else {
                    None
                }
            }
            1 => Some(TuiMsg::DebugPanelEditConfig),
            2 => Some(TuiMsg::DebugPanelDocs),
            3 => {
                self.show_adapters = !self.show_adapters;
                if self.show_adapters && self.adapters.is_empty() {
                    Some(TuiMsg::DebugPanelRefresh)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn handle_active_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            KeyCode::Char('q') => Some(TuiMsg::DebugPanelClose),
            KeyCode::Tab => {
                self.focus = self.focus.next();
                None
            }
            KeyCode::BackTab => {
                self.focus = self.focus.prev();
                None
            }
            KeyCode::Char('c') => Some(TuiMsg::DebugPanelControl(
                codegg::protocol::debug::DebugControlActionDto::Continue,
            )),
            KeyCode::Char('p') => Some(TuiMsg::DebugPanelControl(
                codegg::protocol::debug::DebugControlActionDto::Pause,
            )),
            KeyCode::Char('n') => Some(TuiMsg::DebugPanelControl(
                codegg::protocol::debug::DebugControlActionDto::Next,
            )),
            KeyCode::Char('i') => Some(TuiMsg::DebugPanelControl(
                codegg::protocol::debug::DebugControlActionDto::StepIn,
            )),
            KeyCode::Char('o') => Some(TuiMsg::DebugPanelControl(
                codegg::protocol::debug::DebugControlActionDto::StepOut,
            )),
            KeyCode::Char('s') => Some(TuiMsg::DebugPanelStop),
            KeyCode::Char('w') => {
                self.watch_prompt = Some(String::new());
                self.console_prompt = None;
                None
            }
            KeyCode::Char(':') => {
                self.console_prompt = Some(String::new());
                self.watch_prompt = None;
                None
            }
            KeyCode::Char('d') => {
                if self.focus == Focus::Watches {
                    self.watches
                        .get(self.watch_cursor)
                        .map(|_| TuiMsg::DebugPanelRemoveWatch(self.watch_cursor))
                } else {
                    None
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_cursor(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_cursor(-1);
                None
            }
            KeyCode::Enter => self.activate_section_row(),
            KeyCode::Char('r') => Some(TuiMsg::DebugPanelRefresh),
            _ => None,
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        match self.focus {
            Focus::Threads => {
                self.thread_cursor = step_index(self.thread_cursor, self.threads.len(), delta);
            }
            Focus::Frames => {
                self.frame_cursor = step_index(self.frame_cursor, self.frames.len(), delta);
            }
            Focus::Variables => {
                self.variable_cursor =
                    step_index(self.variable_cursor, self.variables.len(), delta);
            }
            Focus::Watches => {
                self.watch_cursor = step_index(self.watch_cursor, self.watches.len(), delta);
            }
            Focus::Console => {
                if delta > 0 {
                    self.console_scroll = self.console_scroll.saturating_sub(1);
                } else {
                    self.console_scroll = (self.console_scroll + 1).min(self.console.len());
                }
            }
        }
    }

    fn activate_section_row(&mut self) -> Option<TuiMsg> {
        match self.focus {
            Focus::Threads => self
                .threads
                .get(self.thread_cursor)
                .map(|thread| TuiMsg::DebugPanelSelectThread(thread.id)),
            Focus::Frames => self
                .frames
                .get(self.frame_cursor)
                .map(|frame| TuiMsg::DebugPanelSelectFrame(frame.id)),
            _ => None,
        }
    }

    fn body_lines(&self, theme: &Arc<Theme>) -> Vec<Line<'static>> {
        if let Some(session) = self.active_session() {
            self.active_lines(session, theme)
        } else if self.picker {
            self.picker_lines(theme)
        } else {
            self.launcher_lines(theme)
        }
    }

    fn launcher_lines(&self, theme: &Arc<Theme>) -> Vec<Line<'static>> {
        let muted = Style::default().fg(theme.muted);
        let selected_style = Style::default()
            .fg(theme.selection_text)
            .bg(theme.selection)
            .add_modifier(Modifier::BOLD);
        let mut lines = Vec::new();
        lines.push(Line::from(Span::styled(
            "Debug launcher",
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        )));
        push_notice(&mut lines, self.notice.as_deref(), theme);
        lines.push(Line::default());
        lines.push(heading("Breakpoints", theme));
        if self.breakpoints.is_empty() {
            lines.push(Line::from(Span::styled("No Breakpoints Set", muted)));
        } else {
            for breakpoint in &self.breakpoints {
                let marker = if breakpoint.verified { "●" } else { "○" };
                let mut text = format!(
                    "{marker} {}:{}",
                    one_line(&breakpoint.source_path),
                    breakpoint.line
                );
                if !breakpoint.verified {
                    text.push_str(" (unverified)");
                }
                lines.push(Line::from(text));
            }
        }
        lines.push(Line::default());
        lines.push(heading("Sessions", theme));
        if self.sessions.is_empty() {
            lines.push(Line::from(Span::styled("No sessions", muted)));
        } else {
            for (index, session) in self.sessions.iter().enumerate() {
                let selected = index == self.launcher_cursor;
                let cursor = if selected { ">" } else { " " };
                let text = format!(
                    "{cursor} {} · {} · {}",
                    one_line(&session.label),
                    session_state_word(session.state),
                    one_line(&session.id)
                );
                let style = if selected {
                    selected_style
                } else {
                    Style::default()
                };
                lines.push(Line::from(Span::styled(text, style)));
            }
        }
        lines.push(Line::default());
        lines.push(heading("Session Launcher", theme));
        for (offset, action) in LAUNCHER_ACTIONS.iter().enumerate() {
            let index = self.sessions.len() + offset;
            let selected = index == self.launcher_cursor;
            let cursor = if selected { ">" } else { " " };
            let style = if selected {
                selected_style
            } else {
                Style::default()
            };
            lines.push(Line::from(Span::styled(
                format!("{cursor} {action}"),
                style,
            )));
        }
        if self.show_adapters {
            lines.push(Line::default());
            lines.push(heading("Debugger Extensions", theme));
            if self.adapters.is_empty() {
                lines.push(Line::from(Span::styled("No debug adapters", muted)));
            } else {
                for adapter in &self.adapters {
                    let availability = if adapter.available {
                        "available"
                    } else {
                        "unavailable"
                    };
                    let detail = adapter
                        .detail
                        .as_deref()
                        .map(|detail| format!(" — {}", one_line(detail)))
                        .unwrap_or_default();
                    let languages = adapter
                        .languages
                        .iter()
                        .map(|language| one_line(language))
                        .collect::<Vec<_>>()
                        .join("/");
                    lines.push(Line::from(format!(
                        "{} · {languages}{detail} · {availability}",
                        one_line(&adapter.id)
                    )));
                }
            }
        }
        lines
    }

    fn picker_lines(&self, theme: &Arc<Theme>) -> Vec<Line<'static>> {
        let muted = Style::default().fg(theme.muted);
        let selected_style = Style::default()
            .fg(theme.selection_text)
            .bg(theme.selection)
            .add_modifier(Modifier::BOLD);
        let mut lines = Vec::new();
        lines.push(Line::from(Span::styled(
            "New Session",
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        )));
        push_notice(&mut lines, self.notice.as_deref(), theme);
        lines.push(Line::default());
        if self.configurations.is_empty() {
            lines.push(Line::from(Span::styled(
                "No debug configurations — press r to refresh",
                muted,
            )));
        } else {
            for (index, configuration) in self.configurations.iter().enumerate() {
                let selected = index == self.config_cursor;
                let cursor = if selected { ">" } else { " " };
                let kind = match configuration.request {
                    DebugLaunchKindDto::Launch => "launch",
                    DebugLaunchKindDto::Attach => "attach",
                };
                let text = format!(
                    "{cursor} {} · {kind} · {}",
                    one_line(&configuration.label),
                    one_line(&configuration.adapter)
                );
                let style = if selected {
                    selected_style
                } else {
                    Style::default()
                };
                lines.push(Line::from(Span::styled(text, style)));
            }
        }
        lines
    }

    fn active_lines(&self, session: &DebugSessionDto, theme: &Arc<Theme>) -> Vec<Line<'static>> {
        let muted = Style::default().fg(theme.muted);
        let cursor_style = Style::default()
            .fg(theme.selection_text)
            .bg(theme.selection)
            .add_modifier(Modifier::BOLD);
        let mut lines = Vec::new();
        let mut header = vec![Span::styled(
            format!(
                "Session: {} · {}",
                one_line(&session.label),
                session_state_word(session.state)
            ),
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        )];
        if let Some(reason) = &session.stop_reason {
            header.push(Span::styled(
                format!(" · {}", one_line(reason)),
                Style::default().fg(theme.warning),
            ));
        }
        lines.push(Line::from(header));
        lines.push(Line::from(Span::styled(
            "c continue · p pause · n next · i step-in · o step-out · s stop",
            muted,
        )));
        push_notice(&mut lines, self.notice.as_deref(), theme);
        lines.push(Line::default());

        lines.push(heading("Threads", theme));
        if self.threads.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("No threads while {}", session_state_word(session.state)),
                muted,
            )));
        } else {
            for (index, thread) in self.threads.iter().enumerate() {
                let cursor = if self.focus == Focus::Threads && index == self.thread_cursor {
                    ">"
                } else {
                    " "
                };
                let selected = if Some(thread.id) == self.selected_thread_id {
                    "●"
                } else {
                    " "
                };
                let state = if thread.stopped { "stopped" } else { "running" };
                lines.push(Line::from(format!(
                    "{cursor}{selected} {} (#{}) · {state}",
                    one_line(&thread.name),
                    thread.id
                )));
            }
        }
        lines.push(Line::default());

        lines.push(heading("Call Stack", theme));
        if self.frames.is_empty() {
            let message = if self.selected_thread_id.is_none() {
                "No thread selected"
            } else {
                "No stack frames"
            };
            lines.push(Line::from(Span::styled(message, muted)));
        } else {
            for (index, frame) in self.frames.iter().enumerate() {
                let cursor = if self.focus == Focus::Frames && index == self.frame_cursor {
                    ">"
                } else {
                    " "
                };
                let selected = if Some(frame.id) == self.selected_frame_id {
                    "●"
                } else {
                    " "
                };
                let source = frame.source_path.as_deref().unwrap_or("?");
                lines.push(Line::from(format!(
                    "{cursor}{selected} {} · {}:{}",
                    one_line(&frame.name),
                    one_line(source),
                    frame.line
                )));
            }
        }
        lines.push(Line::default());

        lines.push(heading("Variables", theme));
        if self.scopes.is_empty() {
            lines.push(Line::from(Span::styled("No scopes", muted)));
        } else {
            let names = self
                .scopes
                .iter()
                .map(|scope| one_line(&scope.name))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(Line::from(format!("Scopes: {names}")));
            if self.variables.is_empty() {
                lines.push(Line::from(Span::styled("No variables", muted)));
            } else {
                for (index, variable) in self.variables.iter().enumerate() {
                    let cursor = if self.focus == Focus::Variables && index == self.variable_cursor
                    {
                        ">"
                    } else {
                        " "
                    };
                    let type_suffix = variable
                        .type_name
                        .as_deref()
                        .map(|type_name| format!(" : {}", one_line(type_name)))
                        .unwrap_or_default();
                    lines.push(Line::from(format!(
                        "{cursor} {} = {}{type_suffix}",
                        one_line(&variable.name),
                        one_line(&variable.value)
                    )));
                }
            }
        }
        lines.push(Line::default());

        lines.push(heading("Watches", theme));
        if let Some(prompt) = &self.watch_prompt {
            lines.push(Line::from(Span::styled(
                format!("Watch expression: {prompt}█"),
                cursor_style,
            )));
        }
        if self.watches.is_empty() {
            lines.push(Line::from(Span::styled(
                "No watches — press w to add",
                muted,
            )));
        } else {
            for (index, watch) in self.watches.iter().enumerate() {
                let cursor = if self.focus == Focus::Watches && index == self.watch_cursor {
                    ">"
                } else {
                    " "
                };
                let value = watch.value.as_deref().unwrap_or("…");
                let type_suffix = watch
                    .type_name
                    .as_deref()
                    .map(|type_name| format!(" : {}", one_line(type_name)))
                    .unwrap_or_default();
                lines.push(Line::from(format!(
                    "{cursor} {} = {}{type_suffix}",
                    one_line(&watch.expression),
                    one_line(value)
                )));
            }
        }
        lines.push(Line::default());

        lines.push(heading("Console", theme));
        if let Some(prompt) = &self.console_prompt {
            lines.push(Line::from(Span::styled(
                format!("> {prompt}█"),
                cursor_style,
            )));
        }
        if self.console.is_empty() {
            lines.push(Line::from(Span::styled("No console output", muted)));
        } else {
            let total = self.console.len();
            let skip = self.console_scroll.min(total);
            let window_end = total - skip;
            let window_start = window_end.saturating_sub(MAX_CONSOLE_ROWS);
            if window_start > 0 {
                lines.push(Line::from(Span::styled(
                    format!("… {} earlier lines", window_start),
                    muted,
                )));
            }
            for line in &self.console[window_start..window_end] {
                lines.push(Line::from(one_line(line)));
            }
        }
        lines
    }

    fn render_body(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.height == 0 || area.width == 0 {
            return;
        }
        let lines = self.body_lines(theme);
        Paragraph::new(lines).render(area, frame.buffer_mut());
    }
}

impl Default for DebugDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl Component for DebugDialog {
    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        if self.picker || self.watch_prompt.is_some() || self.console_prompt.is_some() {
            DialogEscDisposition::PreserveInsert
        } else {
            DialogEscDisposition::CloseInNormal
        }
    }

    fn handles_tab(&self) -> bool {
        true
    }

    fn docks_as_viewer(&self) -> bool {
        !self.picker && self.watch_prompt.is_none() && self.console_prompt.is_none()
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(self.hint_line())
    }

    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        self.render_body(frame, inner, theme);
    }

    fn preferred_area(&self, available: Rect) -> Rect {
        centered_rect(72, 76, available)
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        if self.watch_prompt.is_some() || self.console_prompt.is_some() {
            return self.handle_prompt_key(key);
        }
        if self.picker {
            return self.handle_picker_key(key);
        }
        if self.active_session().is_some() {
            self.handle_active_key(key)
        } else {
            self.handle_launcher_key(key)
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
        let hint = self.hint_line().render(0);
        let section = Section::verbatim(&title, theme).focused(true).hint(&hint);
        let inner = section.draw(area, frame.buffer_mut());
        self.render_body(frame, inner, theme);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Debug
    }
}

fn clamp_index(index: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        index.min(len - 1)
    }
}

fn step_index(index: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    let last = (len - 1) as isize;
    (index as isize + delta).clamp(0, last) as usize
}

fn one_line(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn session_state_word(state: DebugSessionStateDto) -> &'static str {
    match state {
        DebugSessionStateDto::Starting => "starting",
        DebugSessionStateDto::Running => "running",
        DebugSessionStateDto::Stopped => "stopped",
        DebugSessionStateDto::Terminated => "terminated",
        DebugSessionStateDto::Failed => "failed",
    }
}

fn heading(text: &str, theme: &Theme) -> Line<'static> {
    Line::from(Span::styled(
        text.to_string(),
        Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD),
    ))
}

fn push_notice(lines: &mut Vec<Line<'static>>, notice: Option<&str>, theme: &Theme) {
    if let Some(notice) = notice {
        lines.push(Line::from(Span::styled(
            format!("! {notice}"),
            Style::default()
                .fg(theme.warning)
                .add_modifier(Modifier::BOLD),
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use codegg::protocol::debug::{
        DebugControlActionDto, DebugOperationDto, DebugResultDto, DebugVariableDto,
    };

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn char_key(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
    }

    fn configuration(label: &str, request: DebugLaunchKindDto) -> DebugConfigurationDto {
        DebugConfigurationDto {
            label: label.to_string(),
            adapter: "mock".into(),
            request,
            program: Some("main".into()),
            args: Vec::new(),
            cwd: None,
            env: Default::default(),
            stop_on_entry: false,
            port: None,
        }
    }

    fn session(id: &str, state: DebugSessionStateDto) -> DebugSessionDto {
        DebugSessionDto {
            id: id.to_string(),
            project_id: "project".into(),
            label: "run".into(),
            adapter: "mock".into(),
            request: DebugLaunchKindDto::Launch,
            state,
            stop_reason: None,
            thread_id: None,
            frame_id: None,
            source_path: None,
            line: None,
            failure: None,
            owner: true,
        }
    }

    fn thread(id: i64, name: &str) -> DebugThreadDto {
        DebugThreadDto {
            id,
            name: name.to_string(),
            stopped: true,
        }
    }

    fn state_with(results: Vec<(DebugOperationDto, DebugResultDto)>) -> DebugPanelState {
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        for (operation, result) in results {
            let (id, generation) = state.begin_request(operation).expect("scope");
            let _ = state.apply_loaded(id, generation, Some(result), None);
        }
        state
    }

    fn body_text(dialog: &DebugDialog) -> String {
        let theme = Arc::new(Theme::default());
        dialog
            .body_lines(&theme)
            .into_iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn empty_panel_shows_breakpoints_launcher_and_markers() {
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state_with(Vec::new()));
        let body = body_text(&dialog);
        assert!(body.contains("Debug launcher"), "{body}");
        assert!(!body.contains("No active session"), "{body}");
        assert!(body.contains("No Breakpoints Set"), "{body}");
        assert!(body.contains("New Session"), "{body}");
        assert!(body.contains("Edit debug.json"), "{body}");
        assert!(body.contains("Debugger Docs"), "{body}");
        assert!(body.contains("Debugger Extensions"), "{body}");
        assert!(body.contains("No sessions"), "{body}");
        assert_eq!(dialog.dialog_type(), DialogType::Debug);
    }

    #[test]
    fn selected_launcher_and_picker_rows_are_rendered_legibly() {
        let theme = Arc::new(Theme::dark());
        let state = state_with(vec![(
            DebugOperationDto::ConfigurationList,
            DebugResultDto::Configurations {
                configurations: vec![configuration("run", DebugLaunchKindDto::Launch)],
                problems: Vec::new(),
            },
        )]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        let selected = |dialog: &DebugDialog| {
            dialog
                .body_lines(&theme)
                .into_iter()
                .flat_map(|line| line.spans)
                .filter(|span| span.style.bg == Some(theme.selection))
                .collect::<Vec<_>>()
        };
        let launcher = selected(&dialog);
        assert!(
            launcher
                .iter()
                .any(|span| span.content.as_ref() == "> New Session"),
            "the launcher highlight must be painted"
        );
        assert!(launcher
            .iter()
            .all(|span| span.style.fg == Some(theme.selection_text)));
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.picker);
        let picker = selected(&dialog);
        assert!(
            picker
                .iter()
                .any(|span| span.content.as_ref() == "> run · launch · mock"),
            "the picker highlight must be painted"
        );
        assert!(picker
            .iter()
            .all(|span| span.style.fg == Some(theme.selection_text)));
    }

    #[test]
    fn launcher_lists_stored_breakpoints_and_session_rows() {
        let state = state_with(vec![
            (
                DebugOperationDto::BreakpointsGet,
                DebugResultDto::Breakpoints {
                    breakpoints: vec![DebugBreakpointDto {
                        source_path: "src/lib.rs".into(),
                        line: 12,
                        verified: true,
                        message: None,
                    }],
                },
            ),
            (
                DebugOperationDto::SessionList,
                DebugResultDto::Sessions {
                    sessions: vec![session("s1", DebugSessionStateDto::Terminated)],
                },
            ),
        ]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        let body = body_text(&dialog);
        assert!(body.contains("src/lib.rs:12"), "{body}");
        assert!(body.contains("Debug launcher"), "{body}");
        assert!(!body.contains("No active session"), "{body}");
        assert!(!dialog.picker);
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            message,
            Some(TuiMsg::DebugPanelSelectSession(id)) if id == "s1"
        ));
    }

    #[test]
    fn launcher_actions_dispatch_edit_docs_and_extensions() {
        let state = state_with(Vec::new());
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        dialog.handle_key(char_key('j'));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::DebugPanelEditConfig)
        ));
        dialog.handle_key(char_key('j'));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::DebugPanelDocs)
        ));
        dialog.handle_key(char_key('j'));
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(dialog.show_adapters);
        assert!(matches!(message, Some(TuiMsg::DebugPanelRefresh)));
        assert!(
            body_text(&dialog).contains("No debug adapters"),
            "extensions section lists adapters"
        );
    }

    #[test]
    fn launcher_new_session_opens_the_configuration_picker() {
        let state = state_with(vec![(
            DebugOperationDto::ConfigurationList,
            DebugResultDto::Configurations {
                configurations: vec![configuration("run", DebugLaunchKindDto::Launch)],
                problems: Vec::new(),
            },
        )]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.picker);
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        let body = body_text(&dialog);
        assert!(body.contains("run"), "{body}");
        let message = dialog.handle_key(key(KeyCode::Enter));
        match message {
            Some(TuiMsg::DebugPanelLaunch { kind, label }) => {
                assert_eq!(kind, DebugLaunchKindDto::Launch);
                assert_eq!(label.as_deref(), Some("run"));
            }
            other => panic!("expected a launch message, got {other:?}"),
        }
        assert!(!dialog.picker);
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
    }

    #[test]
    fn adopting_a_launcher_keeps_the_open_picker_and_clears_prompts_without_a_session() {
        let empty = state_with(Vec::new());
        let mut dialog = DebugDialog::new();
        dialog.adopt(&empty);
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(message, Some(TuiMsg::DebugPanelRefresh)));
        assert!(dialog.picker);
        dialog.adopt(&empty);
        assert!(
            dialog.picker,
            "refreshing the launcher keeps the configuration picker open"
        );
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );

        dialog.watch_prompt = Some("watch".into());
        dialog.adopt(&empty);
        assert!(dialog.watch_prompt.is_none());

        let active = state_with(vec![(
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
            },
        )]);
        dialog.watch_prompt = Some("draft".into());
        dialog.adopt(&active);
        assert!(
            !dialog.picker,
            "an active session closes the launcher picker"
        );
        assert!(dialog.active_session().is_some());
        assert_eq!(dialog.watch_prompt.as_deref(), Some("draft"));
    }

    #[test]
    fn picker_escape_returns_to_the_launcher() {
        let state = state_with(Vec::new());
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(message, Some(TuiMsg::DebugPanelRefresh)));
        assert!(dialog.picker);
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert!(!dialog.picker);
    }

    #[test]
    fn active_session_controls_and_sections_render_daemon_values() {
        let state = state_with(vec![
            (
                DebugOperationDto::SessionList,
                DebugResultDto::Sessions {
                    sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
                },
            ),
            (
                DebugOperationDto::ThreadsGet {
                    debug_session_id: "s1".into(),
                },
                DebugResultDto::Threads {
                    threads: vec![thread(7, "main")],
                    truncated: false,
                },
            ),
            (
                DebugOperationDto::StackGet {
                    debug_session_id: "s1".into(),
                    thread_id: 7,
                },
                DebugResultDto::Frames {
                    frames: vec![DebugStackFrameDto {
                        id: 3,
                        name: "main".into(),
                        source_path: Some("src/lib.rs".into()),
                        line: 21,
                        column: 1,
                    }],
                    truncated: false,
                },
            ),
            (
                DebugOperationDto::ScopesGet {
                    debug_session_id: "s1".into(),
                    frame_id: 3,
                },
                DebugResultDto::Scopes {
                    scopes: vec![DebugScopeDto {
                        name: "Local".into(),
                        variables_reference: 5,
                        expensive: false,
                    }],
                    truncated: false,
                },
            ),
            (
                DebugOperationDto::VariablesGet {
                    debug_session_id: "s1".into(),
                    variables_reference: 5,
                },
                DebugResultDto::Variables {
                    variables: vec![DebugVariableDto {
                        name: "answer".into(),
                        value: "42".into(),
                        type_name: Some("int".into()),
                        variables_reference: 0,
                    }],
                    truncated: false,
                },
            ),
        ]);
        state_lineage_check(&state);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        let body = body_text(&dialog);
        assert!(body.contains("Session: run · stopped"), "{body}");
        assert!(body.contains("No threads while stopped") == false);
        assert!(body.contains("main (#7)"), "{body}");
        assert!(body.contains("main · src/lib.rs:21"), "{body}");
        assert!(body.contains("Scopes: Local"), "{body}");
        assert!(body.contains("answer = 42 : int"), "{body}");
        assert!(body.contains("No watches"), "{body}");
        assert!(body.contains("No console output"), "{body}");
        assert_eq!(dialog.title(), "Debug — run");
        let hint = dialog.hint_line().render(0);
        assert!(hint.contains("continue"), "{hint}");
        assert!(hint.contains("watch"), "{hint}");
        assert!(hint.contains("console"), "{hint}");
    }

    fn state_lineage_check(state: &DebugPanelState) {
        assert_eq!(state.selected_thread_id(), Some(7));
        assert_eq!(state.selected_frame_id(), Some(3));
    }

    #[test]
    fn active_controls_emit_every_control_verb_and_stop() {
        let state = state_with(vec![(
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Running)],
            },
        )]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        for (ch, expected) in [
            ('c', DebugControlActionDto::Continue),
            ('p', DebugControlActionDto::Pause),
            ('n', DebugControlActionDto::Next),
            ('i', DebugControlActionDto::StepIn),
            ('o', DebugControlActionDto::StepOut),
        ] {
            match dialog.handle_key(char_key(ch)) {
                Some(TuiMsg::DebugPanelControl(action)) => assert_eq!(action, expected),
                other => panic!("{ch}: expected control {expected:?}, got {other:?}"),
            }
        }
        assert!(matches!(
            dialog.handle_key(char_key('s')),
            Some(TuiMsg::DebugPanelStop)
        ));
        assert!(matches!(
            dialog.handle_key(char_key('q')),
            Some(TuiMsg::DebugPanelClose)
        ));
        let body = body_text(&dialog);
        assert!(body.contains("No threads while running"), "{body}");
        assert!(body.contains("No thread selected"), "{body}");
    }

    #[test]
    fn watch_and_console_prompts_submit_bounded_input() {
        let state = state_with(vec![(
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
            },
        )]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        assert!(dialog.handle_key(char_key('w')).is_none());
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        for ch in "count".chars() {
            assert!(dialog.handle_key(char_key(ch)).is_none());
        }
        match dialog.handle_key(key(KeyCode::Enter)) {
            Some(TuiMsg::DebugPanelAddWatch(expression)) => assert_eq!(expression, "count"),
            other => panic!("expected a watch message, got {other:?}"),
        }
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
        assert!(dialog.handle_key(char_key(':')).is_none());
        for ch in "print 1".chars() {
            assert!(dialog.handle_key(char_key(ch)).is_none());
        }
        match dialog.handle_key(key(KeyCode::Enter)) {
            Some(TuiMsg::DebugPanelConsoleInput(command)) => assert_eq!(command, "print 1"),
            other => panic!("expected a console input message, got {other:?}"),
        }
        assert!(dialog.handle_key(char_key(':')).is_none());
        assert!(dialog.handle_key(char_key('x')).is_none());
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
    }

    #[test]
    fn tab_cycles_sections_and_enter_selects_threads_and_frames() {
        let state = state_with(vec![
            (
                DebugOperationDto::SessionList,
                DebugResultDto::Sessions {
                    sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
                },
            ),
            (
                DebugOperationDto::ThreadsGet {
                    debug_session_id: "s1".into(),
                },
                DebugResultDto::Threads {
                    threads: vec![thread(7, "main"), thread(8, "worker")],
                    truncated: false,
                },
            ),
            (
                DebugOperationDto::StackGet {
                    debug_session_id: "s1".into(),
                    thread_id: 7,
                },
                DebugResultDto::Frames {
                    frames: vec![DebugStackFrameDto {
                        id: 3,
                        name: "main".into(),
                        source_path: Some("src/lib.rs".into()),
                        line: 21,
                        column: 1,
                    }],
                    truncated: false,
                },
            ),
        ]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        assert!(dialog.handle_key(char_key('j')).is_none());
        match dialog.handle_key(key(KeyCode::Enter)) {
            Some(TuiMsg::DebugPanelSelectThread(id)) => assert_eq!(id, 8),
            other => panic!("expected a thread selection, got {other:?}"),
        }
        assert!(dialog.handle_key(key(KeyCode::Tab)).is_none());
        assert_eq!(dialog.focus, Focus::Frames);
        match dialog.handle_key(key(KeyCode::Enter)) {
            Some(TuiMsg::DebugPanelSelectFrame(id)) => assert_eq!(id, 3),
            other => panic!("expected a frame selection, got {other:?}"),
        }
        assert!(dialog.handle_key(key(KeyCode::Tab)).is_none());
        assert_eq!(dialog.focus, Focus::Variables);
    }

    #[test]
    fn removed_watch_emits_index_and_missing_watch_is_notice_only() {
        let state = state_with(vec![(
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
            },
        )]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        dialog.handle_key(key(KeyCode::Tab));
        dialog.handle_key(key(KeyCode::Tab));
        dialog.handle_key(key(KeyCode::Tab));
        assert_eq!(dialog.focus, Focus::Watches);
        assert!(dialog.handle_key(char_key('d')).is_none());
        dialog.watches = vec![DebugWatch {
            expression: "count".into(),
            value: Some("1".into()),
            type_name: None,
            variables_reference: 0,
        }];
        match dialog.handle_key(char_key('d')) {
            Some(TuiMsg::DebugPanelRemoveWatch(index)) => assert_eq!(index, 0),
            other => panic!("expected a watch removal, got {other:?}"),
        }
        assert!(body_text(&dialog).contains("count = 1"));
    }

    #[test]
    fn terminated_session_snapshot_returns_to_the_launcher_with_reason() {
        let state = state_with(vec![(
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
            },
        )]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        assert!(dialog.active_session().is_some());
        let ended = state_with(vec![(
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Terminated)],
            },
        )]);
        dialog.adopt(&ended);
        assert!(dialog.active_session().is_none());
        let body = body_text(&dialog);
        assert!(body.contains("Debug launcher"), "{body}");
        assert!(!body.contains("No active session"), "{body}");
        assert!(body.contains("debug session terminated"), "{body}");
    }

    #[test]
    fn console_lines_render_bounded_tail_and_scroll() {
        let state = state_with(vec![(
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
            },
        )]);
        let mut dialog = DebugDialog::new();
        dialog.adopt(&state);
        dialog.console = (0..12).map(|index| format!("repl: line {index}")).collect();
        let body = body_text(&dialog);
        assert!(body.contains("… 4 earlier lines"), "{body}");
        assert!(body.contains("repl: line 11"), "{body}");
        assert!(!body.contains("repl: line 3"), "{body}");
        dialog.focus = Focus::Console;
        dialog.handle_key(char_key('k'));
        let body = body_text(&dialog);
        assert!(body.contains("… 3 earlier lines"), "{body}");
        assert!(body.contains("repl: line 3"), "{body}");
        assert!(!body.contains("repl: line 11"), "{body}");
    }
}
