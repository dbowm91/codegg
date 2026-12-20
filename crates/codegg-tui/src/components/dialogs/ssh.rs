//! /ssh — remote SSH host manager.
//!
//! One modal box over the daemon's remote-host contract: host list with live
//! status, filter/navigation, forced connect, delete and an add form. The TUI
//! never spawns SSH, reads keys or stores a password; every action is a typed
//! daemon request, and the write-only password lives only in the add-form
//! buffer until submit, cancel or close.

use std::collections::BTreeSet;
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use codegg::protocol::dto::{RemoteHostAddRequestDto, RemoteHostSummaryDto};
use codegg::protocol::provider::SecretInput;

use crate::app::state::ssh::{SshMutationSlot, SshState};
use crate::app::TuiMsg;
use crate::components::component::{centered_rect, Component, DialogEscDisposition, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::list_filter::{KeyOutcome, ListFilter};
use crate::components::list_paint::{paint_list_rows, ListPaint, RowStyles};
use crate::components::scroll::ListCursor;
use crate::components::section::{Section, SectionFrame};
use crate::input::InputMode;
use crate::theme::traffic_light;
use crate::theme::Theme;

const MAX_FIELD: usize = 256;
const MAX_SECRET: usize = 1024;
const MASK: &str = "••••••••";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SshMode {
    Browse,
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshField {
    Name,
    Host,
    Port,
    User,
    Password,
    IdentityKind,
    IdentityPath,
    ConfigSource,
    NodeBinary,
}

const FIELDS: [SshField; 9] = [
    SshField::Name,
    SshField::Host,
    SshField::Port,
    SshField::User,
    SshField::Password,
    SshField::IdentityKind,
    SshField::IdentityPath,
    SshField::ConfigSource,
    SshField::NodeBinary,
];

impl SshField {
    fn label(self) -> &'static str {
        match self {
            SshField::Name => "Name",
            SshField::Host => "Host *",
            SshField::Port => "Port",
            SshField::User => "User",
            SshField::Password => "Password",
            SshField::IdentityKind => "Identity",
            SshField::IdentityPath => "Identity path",
            SshField::ConfigSource => "Config source",
            SshField::NodeBinary => "Node binary",
        }
    }

    fn is_selectable(self) -> bool {
        matches!(self, SshField::IdentityKind | SshField::ConfigSource)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdentityKind {
    None,
    File,
    AgentSocket,
}

impl IdentityKind {
    fn label(self) -> &'static str {
        match self {
            IdentityKind::None => "none",
            IdentityKind::File => "file",
            IdentityKind::AgentSocket => "agent_socket",
        }
    }

    fn dto(self) -> Option<&'static str> {
        match self {
            IdentityKind::None => None,
            IdentityKind::File => Some("file"),
            IdentityKind::AgentSocket => Some("agent_socket"),
        }
    }

    fn cycle(self, delta: isize) -> Self {
        let order = [
            IdentityKind::None,
            IdentityKind::File,
            IdentityKind::AgentSocket,
        ];
        cycle_order(&order, self, delta)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConfigSource {
    Codegg,
    System,
}

impl ConfigSource {
    fn label(self) -> &'static str {
        match self {
            ConfigSource::Codegg => "codegg",
            ConfigSource::System => "system",
        }
    }

    fn dto(self) -> &'static str {
        match self {
            ConfigSource::Codegg => "codegg",
            ConfigSource::System => "system",
        }
    }

    fn cycle(self, delta: isize) -> Self {
        let order = [ConfigSource::Codegg, ConfigSource::System];
        cycle_order(&order, self, delta)
    }
}

fn cycle_order<T: Copy + PartialEq>(order: &[T], current: T, delta: isize) -> T {
    let Some(index) = order.iter().position(|entry| *entry == current) else {
        return current;
    };
    let len = order.len() as isize;
    let next = (index as isize + delta).rem_euclid(len) as usize;
    order[next]
}

struct SshAddForm {
    focus: SshField,
    name: String,
    host: String,
    port: String,
    user: String,
    password: String,
    identity_kind: IdentityKind,
    identity_path: String,
    config_source: ConfigSource,
    node_binary: String,
    error: Option<String>,
    submitted: bool,
}

impl Default for SshAddForm {
    fn default() -> Self {
        Self {
            focus: SshField::Host,
            name: String::new(),
            host: String::new(),
            port: "22".to_string(),
            user: String::new(),
            password: String::new(),
            identity_kind: IdentityKind::None,
            identity_path: String::new(),
            config_source: ConfigSource::Codegg,
            node_binary: String::new(),
            error: None,
            submitted: false,
        }
    }
}

impl SshAddForm {
    fn clear_secret(&mut self) {
        self.password.clear();
        self.password.shrink_to_fit();
    }

    fn move_focus(&mut self, delta: isize) {
        let Some(index) = FIELDS.iter().position(|field| *field == self.focus) else {
            return;
        };
        let len = FIELDS.len() as isize;
        let next = (index as isize + delta).rem_euclid(len) as usize;
        self.focus = FIELDS[next];
    }

    fn cycle(&mut self, delta: isize) {
        match self.focus {
            SshField::IdentityKind => self.identity_kind = self.identity_kind.cycle(delta),
            SshField::ConfigSource => self.config_source = self.config_source.cycle(delta),
            _ => {}
        }
    }

    fn push_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        match self.focus {
            SshField::Name => push_bounded(&mut self.name, ch, MAX_FIELD),
            SshField::Host => push_bounded(&mut self.host, ch, MAX_FIELD),
            SshField::Port => {
                if ch.is_ascii_digit() && self.port.chars().count() < 5 {
                    self.port.push(ch);
                }
            }
            SshField::User => push_bounded(&mut self.user, ch, MAX_FIELD),
            SshField::Password => push_bounded(&mut self.password, ch, MAX_SECRET),
            SshField::IdentityPath => {
                if self.identity_kind != IdentityKind::None {
                    push_bounded(&mut self.identity_path, ch, MAX_FIELD);
                }
            }
            SshField::NodeBinary => push_bounded(&mut self.node_binary, ch, MAX_FIELD),
            SshField::IdentityKind | SshField::ConfigSource => {}
        }
    }

    fn backspace(&mut self) {
        match self.focus {
            SshField::Name => {
                self.name.pop();
            }
            SshField::Host => {
                self.host.pop();
            }
            SshField::Port => {
                self.port.pop();
            }
            SshField::User => {
                self.user.pop();
            }
            SshField::Password => {
                self.password.pop();
            }
            SshField::IdentityPath => {
                if self.identity_kind != IdentityKind::None {
                    self.identity_path.pop();
                }
            }
            SshField::NodeBinary => {
                self.node_binary.pop();
            }
            SshField::IdentityKind | SshField::ConfigSource => {}
        }
    }

    fn display_value(&self, field: SshField) -> (String, bool) {
        match field {
            SshField::Name => (self.name.clone(), false),
            SshField::Host => (self.host.clone(), false),
            SshField::Port => (self.port.clone(), false),
            SshField::User => (self.user.clone(), false),
            SshField::Password => {
                if self.password.is_empty() {
                    ("(none)".to_string(), true)
                } else {
                    (MASK.to_string(), false)
                }
            }
            SshField::IdentityKind => (self.identity_kind.label().to_string(), false),
            SshField::IdentityPath => {
                if self.identity_kind == IdentityKind::None {
                    ("(not used)".to_string(), true)
                } else {
                    (self.identity_path.clone(), false)
                }
            }
            SshField::ConfigSource => (self.config_source.label().to_string(), false),
            SshField::NodeBinary => (self.node_binary.clone(), false),
        }
    }

    fn build_request(&mut self) -> Result<RemoteHostAddRequestDto, String> {
        let host = self.host.trim().to_string();
        if host.is_empty() {
            return Err("Host cannot be empty".to_string());
        }
        let port = self
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| "Port must be between 1 and 65535".to_string())?;
        let (identity_kind, identity_path) = match self.identity_kind {
            IdentityKind::None => (None, None),
            kind => {
                let path = self.identity_path.trim().to_string();
                if path.is_empty() {
                    return Err("Identity path is required for the selected identity".to_string());
                }
                (kind.dto().map(str::to_string), Some(path))
            }
        };
        let user = trimmed_option(&self.user);
        let node_binary = trimmed_option(&self.node_binary);
        let password = if self.password.is_empty() {
            None
        } else {
            Some(SecretInput::new(self.password.clone()).map_err(str::to_string)?)
        };
        Ok(RemoteHostAddRequestDto {
            display_name: self.name.trim().to_string(),
            host,
            port,
            user,
            config_source: self.config_source.dto().to_string(),
            identity_kind,
            identity_path,
            node_binary,
            password,
        })
    }
}

fn push_bounded(field: &mut String, ch: char, max: usize) {
    if field.chars().count() < max {
        field.push(ch);
    }
}

fn trimmed_option(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub struct SshDialog {
    mode: SshMode,
    hosts: Vec<RemoteHostSummaryDto>,
    adopted_revision: u64,
    list_loading: bool,
    list_error: Option<String>,
    add_in_flight: bool,
    add_error: Option<String>,
    delete_error: Option<String>,
    connect_error: Option<String>,
    connect_loading: bool,
    filter: ListFilter,
    cursor: ListCursor,
    expanded: BTreeSet<String>,
    visible_height: usize,
    form: SshAddForm,
}

impl Default for SshDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl SshDialog {
    pub fn new() -> Self {
        Self {
            mode: SshMode::Browse,
            hosts: Vec::new(),
            adopted_revision: 0,
            list_loading: false,
            list_error: None,
            add_in_flight: false,
            add_error: None,
            delete_error: None,
            connect_error: None,
            connect_loading: false,
            filter: ListFilter::new(),
            cursor: ListCursor::new(),
            expanded: BTreeSet::new(),
            visible_height: 10,
            form: SshAddForm::default(),
        }
    }

    /// Adopt the app-owned host snapshot and request fences. Copies happen
    /// only when the shared state revision moved.
    pub fn adopt(&mut self, state: &SshState) {
        if state.revision() == self.adopted_revision {
            return;
        }
        self.adopted_revision = state.revision();
        self.hosts = state.hosts().to_vec();
        self.list_loading = state.list_loading();
        self.list_error = state.list_error().map(str::to_string);
        self.add_in_flight = state.slot_loading(SshMutationSlot::Add);
        self.add_error = state.slot_error(SshMutationSlot::Add).map(str::to_string);
        self.delete_error = state
            .slot_error(SshMutationSlot::Delete)
            .map(str::to_string);
        self.connect_error = state
            .slot_error(SshMutationSlot::Connect)
            .map(str::to_string);
        self.connect_loading = state.slot_loading(SshMutationSlot::Connect);

        let live_ids: BTreeSet<String> =
            self.hosts.iter().map(|host| host.host_id.clone()).collect();
        self.expanded.retain(|id| live_ids.contains(id));

        if self.form.submitted && !self.add_in_flight {
            self.form.submitted = false;
            if self.add_error.is_none() {
                self.mode = SshMode::Browse;
                self.form.clear_secret();
                self.form = SshAddForm::default();
            }
        }
        self.clamp_cursor();
    }

    pub fn begin_add(&mut self) {
        self.form.clear_secret();
        self.form = SshAddForm::default();
        self.mode = SshMode::Add;
    }

    fn cancel_add(&mut self) {
        self.form.clear_secret();
        self.form = SshAddForm::default();
        self.mode = SshMode::Browse;
    }

    pub fn clear_secret(&mut self) {
        self.form.clear_secret();
    }

    #[cfg(test)]
    pub(crate) fn secret_is_empty(&self) -> bool {
        self.form.password.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn add_mode_active(&self) -> bool {
        self.mode == SshMode::Add
    }

    fn filtered_indices(&self) -> Vec<usize> {
        self.hosts
            .iter()
            .enumerate()
            .filter(|(_, host)| {
                let user = host.user.as_deref().unwrap_or("");
                let detail = host.status_detail.as_deref().unwrap_or("");
                self.filter.matches(&[
                    host.display_name.as_str(),
                    host.host.as_str(),
                    user,
                    host.status.as_str(),
                    detail,
                ])
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn selected_host(&self) -> Option<&RemoteHostSummaryDto> {
        let indices = self.filtered_indices();
        if indices.is_empty() {
            return None;
        }
        let position = self.cursor.index(indices.len());
        self.hosts.get(indices[position])
    }

    fn clamp_cursor(&mut self) {
        let len = self.filtered_indices().len();
        let position = self.cursor.index(len);
        self.cursor.place(position, len, self.visible_height.max(1));
    }

    fn set_expanded(&mut self, expanded: bool) {
        let Some(host_id) = self.selected_host().map(|host| host.host_id.clone()) else {
            return;
        };
        if expanded {
            self.expanded.insert(host_id);
        } else {
            self.expanded.remove(&host_id);
        }
    }

    fn submit_add(&mut self) -> Option<TuiMsg> {
        if self.add_in_flight || self.form.submitted {
            return None;
        }
        match self.form.build_request() {
            Ok(request) => {
                self.form.clear_secret();
                self.form.error = None;
                self.form.submitted = true;
                Some(TuiMsg::SshAddSubmit { request })
            }
            Err(message) => {
                self.form.error = Some(message);
                None
            }
        }
    }

    fn handle_browse_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if matches!(key.code, KeyCode::Char('r')) {
                return Some(TuiMsg::SshRefresh);
            }
        }
        let normal = self.filter.mode() == InputMode::Normal;
        if normal {
            match key.code {
                KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                    return Some(TuiMsg::SshClose);
                }
                KeyCode::Char('q') if key.modifiers.is_empty() => {
                    return Some(TuiMsg::SshClose);
                }
                KeyCode::Char('a') if key.modifiers.is_empty() => {
                    self.begin_add();
                    return None;
                }
                KeyCode::Char('h') | KeyCode::Left if key.modifiers.is_empty() => {
                    self.set_expanded(false);
                    return None;
                }
                KeyCode::Char('l') | KeyCode::Right if key.modifiers.is_empty() => {
                    self.set_expanded(true);
                    return None;
                }
                KeyCode::Char('d') if key.modifiers.is_empty() => {
                    return self.selected_host().map(|host| TuiMsg::SshDelete {
                        host_id: host.host_id.clone(),
                    });
                }
                KeyCode::Char('r') if key.modifiers.is_empty() => {
                    return Some(TuiMsg::SshRefresh);
                }
                KeyCode::Enter => {
                    return self.selected_host().map(|host| TuiMsg::SshConnect {
                        host_id: host.host_id.clone(),
                    });
                }
                _ => {}
            }
        } else if matches!(key.code, KeyCode::Enter) {
            let _ = self
                .filter
                .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            self.clamp_cursor();
            return None;
        }
        let outcome = self
            .filter
            .handle_key(KeyEvent::new(key.code, key.modifiers));
        match outcome {
            KeyOutcome::Handled => {
                self.clamp_cursor();
                None
            }
            KeyOutcome::Step(delta) => {
                let len = self.filtered_indices().len();
                let visible = self.visible_height.max(1);
                if delta >= 0 {
                    self.cursor.down(len, visible);
                } else {
                    self.cursor.up(len, visible);
                }
                None
            }
            KeyOutcome::Page(delta) => {
                let len = self.filtered_indices().len();
                let visible = self.visible_height.max(1);
                if delta >= 0 {
                    self.cursor.page_down(len, visible);
                } else {
                    self.cursor.page_up(len, visible);
                }
                None
            }
            KeyOutcome::Exit => Some(TuiMsg::SshClose),
        }
    }

    fn handle_input_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::ALT)
        {
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                self.cancel_add();
                None
            }
            KeyCode::Tab => {
                self.form.move_focus(1);
                None
            }
            KeyCode::BackTab => {
                self.form.move_focus(-1);
                None
            }
            KeyCode::Up => {
                self.form.move_focus(-1);
                None
            }
            KeyCode::Down => {
                self.form.move_focus(1);
                None
            }
            KeyCode::Left => {
                self.form.cycle(-1);
                None
            }
            KeyCode::Right => {
                self.form.cycle(1);
                None
            }
            KeyCode::Char(' ') if self.form.focus.is_selectable() => {
                self.form.cycle(1);
                None
            }
            KeyCode::Enter => self.submit_add(),
            KeyCode::Backspace => {
                self.form.error = None;
                self.form.backspace();
                None
            }
            KeyCode::Char(ch) => {
                if self.form.submitted || self.add_in_flight {
                    return None;
                }
                self.form.error = None;
                self.form.push_char(ch);
                None
            }
            _ => None,
        }
    }

    fn hint_line(&self) -> HintLine {
        let mut line = HintLine::new();
        match self.mode {
            SshMode::Browse => {
                if self.filter.mode() == InputMode::Insert {
                    line.push("type", "to filter")
                        .push("enter", "done")
                        .push("esc", "done");
                } else {
                    line.push("j/k", "move")
                        .push("h/l", "detail")
                        .push("enter", "connect")
                        .push("a", "add")
                        .push("d", "delete")
                        .push("i", "filter")
                        .push("r", "refresh")
                        .push("q", "close");
                }
            }
            SshMode::Add => {
                if self.form.submitted || self.add_in_flight {
                    line.push("esc", "cancel");
                } else {
                    line.push("tab", "move")
                        .push("←→", "cycle")
                        .push("enter", "save")
                        .push("esc", "cancel");
                }
            }
        }
        line
    }

    fn title(&self) -> String {
        match self.mode {
            SshMode::Browse => "SSH Hosts".to_string(),
            SshMode::Add => "SSH Hosts · Add".to_string(),
        }
    }

    fn render_browse(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let width = area.width;
        let height = area.height;
        if width == 0 || height == 0 {
            return;
        }
        let filter_row = Line::from(self.filter.filter_row(theme, "hosts"));
        frame.render_widget(
            Paragraph::new(filter_row),
            Rect::new(area.x, area.y, width, 1),
        );
        let mut y = area.y.saturating_add(1);
        let banner = self
            .list_error
            .as_deref()
            .map(|error| format!("host list failed: {error}"))
            .or_else(|| {
                self.delete_error
                    .as_deref()
                    .map(|error| format!("delete failed: {error}"))
            })
            .or_else(|| {
                self.connect_error
                    .as_deref()
                    .map(|error| format!("connect failed: {error}"))
            });
        if let Some(banner) = banner {
            if y < area.y.saturating_add(height) {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        banner,
                        Style::default().fg(theme.error),
                    ))),
                    Rect::new(area.x, y, width, 1),
                );
                y = y.saturating_add(1);
            }
        }
        let list_height = area.y.saturating_add(height).saturating_sub(y);
        let rows = usize::from(list_height);
        self.visible_height = if self.expanded.is_empty() {
            rows.max(1)
        } else {
            (rows / 3).max(1)
        };
        let list_area = Rect::new(area.x, y, width, list_height);
        let indices = self.filtered_indices();
        let len = indices.len();
        let selected_pos = self
            .cursor
            .place(self.cursor.index(len), len, self.visible_height);
        if len == 0 {
            let message = if self.list_loading {
                "loading SSH hosts…".to_string()
            } else if self.filter.filtering() {
                format!("no SSH hosts match \"{}\"", self.filter.query())
            } else {
                "No SSH hosts. Press a to add one.".to_string()
            };
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    message,
                    Style::default().fg(theme.muted),
                ))),
                list_area,
            );
            return;
        }
        let offset = self.cursor.offset();
        let styles = RowStyles::new(theme);
        let paint = ListPaint::new(offset, selected_pos, rows.max(1));
        let mut lines: Vec<Line<'static>> = Vec::new();
        let expanded = &self.expanded;
        let hosts = &self.hosts;
        let connect_loading = self.connect_loading;
        paint_list_rows(
            len,
            paint,
            &styles,
            |position, style, out| {
                let host = &hosts[indices[position]];
                let is_expanded = expanded.contains(&host.host_id);
                let (glyph, color) = status_glyph(&host.status, theme);
                let name = display_name(host);
                let marker = if is_expanded { "▾" } else { "▸" };
                let mut spans = vec![
                    Span::styled(format!("{marker} "), style),
                    Span::styled(format!("{glyph} "), style.fg(color)),
                    Span::styled(format!("{name}  "), style),
                    Span::styled(endpoint(host), style),
                    Span::styled(format!("  {}", status_label(&host.status)), style),
                ];
                if position == selected_pos && connect_loading {
                    spans.push(Span::styled(
                        "  connecting…",
                        Style::default().fg(theme.primary),
                    ));
                }
                out.push(Line::from(spans));
                if is_expanded {
                    for detail in
                        host_detail_lines(host, theme, position == selected_pos && connect_loading)
                    {
                        if out.len() < paint.budget {
                            out.push(detail);
                        }
                    }
                }
            },
            &mut lines,
        );
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), list_area);
    }

    fn render_add(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let mut lines: Vec<Line<'static>> = Vec::new();
        lines.push(Line::from(Span::styled(
            "Fields marked * are required. Password is masked, write-only and cleared on submit or cancel.",
            Style::default().fg(theme.muted),
        )));
        lines.push(Line::from(""));
        for field in FIELDS {
            let focused = self.form.focus == field;
            let marker = if focused { "› " } else { "  " };
            let label = format!("{:<14}", field.label());
            let (value, placeholder) = self.form.display_value(field);
            let label_style = if focused {
                Style::default()
                    .fg(theme.foreground)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.muted)
            };
            let value_style = if placeholder {
                Style::default().fg(theme.muted)
            } else {
                Style::default().fg(theme.foreground)
            };
            let trailing = if focused { "_" } else { "" };
            lines.push(Line::from(vec![
                Span::styled(
                    marker,
                    Style::default().fg(if focused { theme.primary } else { theme.border }),
                ),
                Span::styled(label, label_style),
                Span::styled(format!("{value}{trailing}"), value_style),
            ]));
        }
        lines.push(Line::from(""));
        let error = self.form.error.as_deref().or(self.add_error.as_deref());
        if let Some(error) = error {
            lines.push(Line::from(Span::styled(
                format!("Error: {error}"),
                Style::default().fg(theme.error),
            )));
        }
        if self.add_in_flight || self.form.submitted {
            lines.push(Line::from(Span::styled(
                "Adding host…",
                Style::default().fg(theme.muted),
            )));
        }
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
    }

    fn render_body(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        match self.mode {
            SshMode::Browse => self.render_browse(frame, area, theme),
            SshMode::Add => self.render_add(frame, area, theme),
        }
    }
}

impl Component for SshDialog {
    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        match self.mode {
            SshMode::Browse if self.filter.mode() == InputMode::Normal => {
                DialogEscDisposition::CloseInNormal
            }
            _ => DialogEscDisposition::PreserveInsert,
        }
    }

    fn handles_tab(&self) -> bool {
        self.mode == SshMode::Add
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
        match self.mode {
            SshMode::Browse => self.handle_browse_key(key),
            SshMode::Add => self.handle_input_key(key),
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        matches!(msg, TuiMsg::CloseDialog).then_some(TuiMsg::CloseDialog)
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
        DialogType::Ssh
    }
}

fn status_glyph(status: &str, theme: &Theme) -> (&'static str, Color) {
    match status {
        "connected" => ("●", traffic_light::good(theme)),
        "error" => ("✕", traffic_light::error(theme)),
        _ => ("○", traffic_light::inactive()),
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "connected" => "connected",
        "error" => "error",
        _ => "disconnected",
    }
}

fn display_name(host: &RemoteHostSummaryDto) -> String {
    let trimmed = host.display_name.trim();
    if trimmed.is_empty() {
        endpoint(host)
    } else {
        trimmed.to_string()
    }
}

fn endpoint(host: &RemoteHostSummaryDto) -> String {
    let host_part = if host.host.contains(':') && !host.host.starts_with('[') {
        format!("[{}]", host.host)
    } else {
        host.host.clone()
    };
    let user = host
        .user
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    match user {
        Some(user) => format!("{user}@{host_part}:{}", host.port),
        None => format!("{host_part}:{}", host.port),
    }
}

fn auth_label(host: &RemoteHostSummaryDto) -> String {
    if host.has_password {
        return "password".to_string();
    }
    let path = host.identity_path.as_deref().map(str::trim).unwrap_or("");
    match host.identity_kind.as_deref() {
        Some("file") if !path.is_empty() => format!("identity file {path}"),
        Some("agent_socket") if !path.is_empty() => format!("identity agent {path}"),
        _ => "ssh config".to_string(),
    }
}

fn trust_command(host: &RemoteHostSummaryDto) -> String {
    let mut command = format!("codegg remote trust {}", host.host);
    if host.port != 22 {
        command.push_str(&format!(" --port {}", host.port));
    }
    if let Some(user) = host
        .user
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        command.push_str(&format!(" --user {user}"));
    }
    let path = host.identity_path.as_deref().map(str::trim).unwrap_or("");
    match host.identity_kind.as_deref() {
        Some("file") if !path.is_empty() => {
            command.push_str(&format!(" --identity-file {path}"));
        }
        Some("agent_socket") if !path.is_empty() => {
            command.push_str(&format!(" --identity-agent {path}"));
        }
        _ => {}
    }
    if host.config_source == "system" {
        command.push_str(" --config-source system --confirm-system-config-risk");
    }
    command
}

fn host_detail_lines(
    host: &RemoteHostSummaryDto,
    theme: &Theme,
    connecting: bool,
) -> Vec<Line<'static>> {
    let muted = Style::default().fg(theme.muted);
    let mut lines = vec![
        Line::from(Span::styled(
            format!("    endpoint: {}", endpoint(host)),
            muted,
        )),
        Line::from(Span::styled(
            format!("    auth: {}", auth_label(host)),
            muted,
        )),
        Line::from(Span::styled(
            format!(
                "    config: {} · status: {}",
                host.config_source,
                status_label(&host.status)
            ),
            muted,
        )),
    ];
    if let Some(node) = host
        .node_binary
        .as_deref()
        .map(str::trim)
        .filter(|node| !node.is_empty())
    {
        lines.push(Line::from(Span::styled(format!("    node: {node}"), muted)));
    }
    if connecting {
        lines.push(Line::from(Span::styled(
            "    connecting…",
            Style::default().fg(theme.primary),
        )));
    }
    if host.status == "error" {
        let detail = host.status_detail.as_deref().unwrap_or("connection failed");
        lines.push(Line::from(Span::styled(
            format!("    error: {detail}"),
            Style::default().fg(theme.error),
        )));
    }
    if host.status_detail.as_deref() == Some("unknown_host_key")
        || !host.unauthenticated_fingerprints.is_empty()
    {
        for fingerprint in &host.unauthenticated_fingerprints {
            lines.push(Line::from(Span::styled(
                format!("    UNAUTHENTICATED {fingerprint}"),
                Style::default().fg(theme.warning),
            )));
        }
        lines.push(Line::from(Span::styled(
            format!("    trust via CLI: {}", trust_command(host)),
            Style::default().fg(theme.accent_text),
        )));
    }
    lines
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

    fn shift(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::SHIFT)
    }

    fn ctrl(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn test_theme() -> Arc<Theme> {
        crate::app::App::new_for_testing("/tmp/ssh-dialog-theme".into())
            .ui_state
            .theme
            .clone()
    }

    fn host(id: &str, name: &str, status: &str) -> RemoteHostSummaryDto {
        RemoteHostSummaryDto {
            host_id: id.to_string(),
            display_name: name.to_string(),
            host: format!("{name}.example.com"),
            port: 22,
            user: Some("deploy".into()),
            config_source: "codegg".into(),
            identity_kind: Some("file".into()),
            identity_path: Some("/keys/build".into()),
            node_binary: None,
            has_password: false,
            status: status.to_string(),
            status_detail: None,
            unauthenticated_fingerprints: Vec::new(),
        }
    }

    fn state_with(hosts: Vec<RemoteHostSummaryDto>) -> SshState {
        let mut state = SshState::new();
        let generation = state.begin_list_request().expect("list starts");
        state.apply_hosts(generation, Some(hosts), None);
        state
    }

    fn dialog_with(hosts: Vec<RemoteHostSummaryDto>) -> SshDialog {
        let mut dialog = SshDialog::new();
        dialog.adopt(&state_with(hosts));
        dialog
    }

    type Keys = Vec<KeyEvent>;

    fn type_text(dialog: &mut SshDialog, text: &str) -> Option<TuiMsg> {
        let mut last = None;
        for ch in text.chars() {
            last = dialog.handle_key(shift(KeyCode::Char(ch)));
        }
        last
    }

    fn render_text(dialog: &mut SshDialog, width: u16, height: u16) -> String {
        let theme = test_theme();
        let available = Rect::new(0, 0, width, height);
        let area =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(available), available);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, area, &theme))
            .expect("render ssh dialog");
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

    fn cyber_red_theme() -> Theme {
        let mut theme = Theme::dark();
        theme.background = Color::Rgb(10, 0, 0);
        theme.success = Color::Rgb(215, 5, 63);
        theme.error = Color::Rgb(193, 222, 255);
        theme.muted = Color::Rgb(131, 73, 89);
        theme
    }

    #[test]
    fn status_glyphs_use_traffic_light_policy_colors() {
        let theme = test_theme();
        assert_eq!(
            status_glyph("connected", &theme),
            ("●", Color::Rgb(80, 200, 120))
        );
        assert_eq!(
            status_glyph("error", &theme),
            ("✕", Color::Rgb(255, 80, 80))
        );
        assert_eq!(
            status_glyph("disconnected", &theme),
            ("○", Color::Rgb(100, 100, 110))
        );
        assert_eq!(status_glyph("something-else", &theme).0, "○");
        let red = cyber_red_theme();
        assert_eq!(
            status_glyph("connected", &red),
            ("●", Color::Rgb(80, 200, 120))
        );
        assert_eq!(status_glyph("error", &red), ("✕", Color::Rgb(255, 80, 80)));
        assert_eq!(
            status_glyph("disconnected", &red),
            ("○", Color::Rgb(100, 100, 110))
        );
        assert_ne!(status_glyph("error", &red).1, red.error);
        assert_ne!(status_glyph("connected", &red).1, red.success);
        assert_eq!(status_label("connected"), "connected");
        assert_eq!(status_label("error"), "error");
        assert_eq!(status_label("disconnected"), "disconnected");
        assert_eq!(status_label("anything"), "disconnected");
    }

    #[test]
    fn rendered_host_glyphs_keep_traffic_light_colors_under_cyber_red_theme() {
        let theme = Arc::new(cyber_red_theme());
        let mut dialog = SshDialog::new();
        dialog.adopt(&state_with(vec![
            host("rh_1", "alpha", "connected"),
            host("rh_2", "beta", "error"),
            host("rh_3", "gamma", "disconnected"),
        ]));
        let available = Rect::new(0, 0, 120, 30);
        let area =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(available), available);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test terminal");
        terminal
            .draw(|frame| dialog.render(frame, area, &theme))
            .expect("render ssh dialog");
        let buffer = terminal.backend().buffer();
        let colors = |glyph: &str| -> Vec<Color> {
            buffer
                .content
                .iter()
                .filter(|cell| cell.symbol() == glyph)
                .map(|cell| cell.fg)
                .collect()
        };
        assert!(colors("●").contains(&Color::Rgb(80, 200, 120)));
        assert!(colors("✕").contains(&Color::Rgb(255, 80, 80)));
        assert!(colors("○").contains(&Color::Rgb(100, 100, 110)));
    }

    #[test]
    fn browse_navigation_filter_detail_and_actions() {
        let mut dialog = dialog_with(vec![
            host("rh_1", "alpha", "connected"),
            host("rh_2", "beta", "error"),
            host("rh_3", "gamma", "disconnected"),
        ]);
        assert_eq!(dialog.dialog_type(), DialogType::Ssh);
        assert!(!dialog.handles_tab());
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
        assert_eq!(dialog.handle_key(key(KeyCode::Char('j'))), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_2");
        assert_eq!(dialog.handle_key(key(KeyCode::Char('k'))), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_1");
        assert_eq!(dialog.handle_key(key(KeyCode::Down)), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_2");
        assert_eq!(dialog.handle_key(key(KeyCode::Up)), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_1");
        assert_eq!(dialog.handle_key(key(KeyCode::Char('l'))), None);
        assert!(dialog.expanded.contains("rh_1"));
        assert_eq!(dialog.handle_key(key(KeyCode::Char('h'))), None);
        assert!(!dialog.expanded.contains("rh_1"));
        assert_eq!(dialog.handle_key(key(KeyCode::Char('l'))), None);
        assert_eq!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::SshConnect {
                host_id: "rh_1".to_string()
            })
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('d'))),
            Some(TuiMsg::SshDelete {
                host_id: "rh_1".to_string()
            })
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('r'))),
            Some(TuiMsg::SshRefresh)
        );
        assert_eq!(dialog.handle_key(ctrl('r')), Some(TuiMsg::SshRefresh));
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('q'))),
            Some(TuiMsg::SshClose)
        );
        assert_eq!(
            dialog.handle_key(shift(KeyCode::Char('Q'))),
            Some(TuiMsg::SshClose)
        );

        assert_eq!(dialog.handle_key(key(KeyCode::Char('i'))), None);
        assert_eq!(dialog.filter.mode(), InputMode::Insert);
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        let _ = type_text(&mut dialog, "beta");
        assert_eq!(dialog.filter.query(), "beta");
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_2");
        let _ = type_text(&mut dialog, "a");
        assert_eq!(
            dialog.filter.query(),
            "betaa",
            "a in Insert mode is filter text, not add"
        );
        assert_eq!(dialog.handle_key(key(KeyCode::Backspace)), None);
        assert_eq!(dialog.filter.query(), "beta");
        assert_eq!(
            dialog.handle_key(key(KeyCode::Enter)),
            None,
            "Enter in Insert commits the filter back to Normal"
        );
        assert_eq!(dialog.filter.mode(), InputMode::Normal);
        assert_eq!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::SshConnect {
                host_id: "rh_2".to_string()
            })
        );
        assert_eq!(dialog.handle_key(key(KeyCode::Esc)), Some(TuiMsg::SshClose));
        assert_eq!(dialog.handle_key(key(KeyCode::Char('a'))), None);
        assert!(dialog.add_mode_active());
        assert!(dialog.handles_tab());
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        let keys: Keys = vec![key(KeyCode::Esc)];
        for event in keys {
            dialog.handle_key(event);
        }
        assert!(!dialog.add_mode_active());
    }

    #[test]
    fn browse_paging_moves_by_a_window_and_clamps() {
        let mut hosts = Vec::new();
        for index in 0..15 {
            hosts.push(host(
                &format!("rh_{index}"),
                &format!("box{index}"),
                "disconnected",
            ));
        }
        let mut dialog = dialog_with(hosts);
        dialog.visible_height = 4;
        assert_eq!(dialog.handle_key(ctrl('d')), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_4");
        assert_eq!(dialog.handle_key(ctrl('d')), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_8");
        assert_eq!(dialog.handle_key(ctrl('u')), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_4");
        assert_eq!(dialog.handle_key(key(KeyCode::PageDown)), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_8");
        assert_eq!(dialog.handle_key(key(KeyCode::PageUp)), None);
        assert_eq!(dialog.selected_host().unwrap().host_id, "rh_4");
    }

    #[test]
    fn add_form_navigates_cycles_validates_and_builds_request() {
        let mut dialog = dialog_with(Vec::new());
        assert_eq!(dialog.handle_key(key(KeyCode::Char('a'))), None);
        assert!(dialog.add_mode_active());
        assert_eq!(dialog.form.focus, SshField::Host);

        assert_eq!(dialog.handle_key(key(KeyCode::Enter)), None);
        assert_eq!(dialog.form.error.as_deref(), Some("Host cannot be empty"));
        let _ = type_text(&mut dialog, "builder.example.com");
        assert_eq!(dialog.form.error, None);
        assert_eq!(dialog.form.host, "builder.example.com");

        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::Port);
        assert_eq!(dialog.form.port, "22");
        assert_eq!(dialog.handle_key(key(KeyCode::Backspace)), None);
        assert_eq!(dialog.handle_key(key(KeyCode::Backspace)), None);
        assert_eq!(dialog.handle_key(key(KeyCode::Enter)), None);
        assert_eq!(
            dialog.form.error.as_deref(),
            Some("Port must be between 1 and 65535")
        );
        let _ = type_text(&mut dialog, "2222");
        assert_eq!(dialog.form.port, "2222");
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::User);
        let _ = type_text(&mut dialog, "deploy");
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::Password);
        let _ = type_text(&mut dialog, "unit-secret-value");
        assert_eq!(dialog.form.password, "unit-secret-value");

        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::IdentityKind);
        assert_eq!(dialog.form.identity_kind, IdentityKind::None);
        assert_eq!(dialog.handle_key(key(KeyCode::Right)), None);
        assert_eq!(dialog.form.identity_kind, IdentityKind::File);
        assert_eq!(dialog.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(dialog.form.identity_kind, IdentityKind::AgentSocket);
        assert_eq!(dialog.handle_key(key(KeyCode::Left)), None);
        assert_eq!(dialog.form.identity_kind, IdentityKind::File);
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::IdentityPath);
        assert_eq!(dialog.handle_key(key(KeyCode::Enter)), None);
        assert_eq!(
            dialog.form.error.as_deref(),
            Some("Identity path is required for the selected identity")
        );
        let _ = type_text(&mut dialog, "/keys/build");
        assert_eq!(dialog.form.identity_path, "/keys/build");
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::ConfigSource);
        assert_eq!(dialog.form.config_source, ConfigSource::Codegg);
        assert_eq!(dialog.handle_key(key(KeyCode::Right)), None);
        assert_eq!(dialog.form.config_source, ConfigSource::System);
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::NodeBinary);
        let _ = type_text(&mut dialog, "/usr/local/bin/codegg-node");
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::Name);
        let _ = type_text(&mut dialog, "Build box");
        assert_eq!(dialog.form.name, "Build box");
        assert_eq!(dialog.handle_key(key(KeyCode::BackTab)), None);
        assert_eq!(dialog.form.focus, SshField::NodeBinary);

        let message = dialog
            .handle_key(key(KeyCode::Enter))
            .expect("submit request");
        let TuiMsg::SshAddSubmit { request } = message else {
            panic!("expected a host add submission");
        };
        assert_eq!(request.display_name, "Build box");
        assert_eq!(request.host, "builder.example.com");
        assert_eq!(request.port, 2222);
        assert_eq!(request.user.as_deref(), Some("deploy"));
        assert_eq!(request.config_source, "system");
        assert_eq!(request.identity_kind.as_deref(), Some("file"));
        assert_eq!(request.identity_path.as_deref(), Some("/keys/build"));
        assert_eq!(
            request.node_binary.as_deref(),
            Some("/usr/local/bin/codegg-node")
        );
        assert_eq!(
            request.password.as_ref().map(|secret| secret.expose()),
            Some("unit-secret-value")
        );
        assert!(
            !format!("{request:?}").contains("unit-secret-value"),
            "the add request Debug must redact the password"
        );
        assert!(
            dialog.secret_is_empty(),
            "the password buffer clears immediately on submit"
        );
        assert!(dialog.form.submitted);
        assert_eq!(
            dialog.handle_key(key(KeyCode::Enter)),
            None,
            "a second submit is refused while the first is in flight"
        );
    }

    #[test]
    fn add_form_success_returns_to_browse_and_error_keeps_fields() {
        let mut state = SshState::new();
        let generation = state.begin_list_request().unwrap();
        state.apply_hosts(generation, Some(Vec::new()), None);
        let mut dialog = SshDialog::new();
        dialog.adopt(&state);
        dialog.begin_add();
        let _ = type_text(&mut dialog, "builder.example.com");
        let _ = dialog.handle_key(key(KeyCode::Enter));
        assert!(dialog.form.submitted);

        let request_id = state.begin_slot(SshMutationSlot::Add).expect("add starts");
        dialog.adopt(&state);
        assert!(
            dialog.form.submitted,
            "an in-flight add keeps the form submitting"
        );
        assert!(state.fail_slot(
            SshMutationSlot::Add,
            request_id,
            "remote_host_invalid (bad)".into()
        ));
        dialog.adopt(&state);
        assert!(dialog.add_mode_active(), "an error keeps the add form open");
        assert_eq!(dialog.form.host, "builder.example.com");
        assert!(dialog.secret_is_empty());
        assert!(
            dialog
                .add_error
                .as_deref()
                .is_some_and(|error| error.contains("remote_host_invalid")),
            "the typed daemon error is available to render"
        );
        assert!(!dialog.form.submitted);

        let _ = dialog.handle_key(key(KeyCode::Enter));
        assert!(dialog.form.submitted);
        let request_id = state
            .begin_slot(SshMutationSlot::Add)
            .expect("retry starts");
        dialog.adopt(&state);
        assert!(state.finish_slot(SshMutationSlot::Add, request_id));
        state.upsert_host(host("rh_9", "builder", "disconnected"));
        dialog.adopt(&state);
        assert!(
            !dialog.add_mode_active(),
            "a successful add returns to the host list"
        );
        assert_eq!(dialog.hosts.len(), 1);
        assert!(dialog.selected_host().is_some());
    }

    #[test]
    fn add_form_rejects_bad_port_and_cancel_clears_secret() {
        let mut dialog = dialog_with(Vec::new());
        dialog.begin_add();
        let _ = type_text(&mut dialog, "builder");
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.port, "22");
        assert_eq!(dialog.handle_key(key(KeyCode::Backspace)), None);
        assert_eq!(dialog.handle_key(key(KeyCode::Backspace)), None);
        assert_eq!(dialog.form.port, "");
        let _ = type_text(&mut dialog, "99999");
        assert_eq!(dialog.form.port, "99999");
        assert_eq!(dialog.handle_key(key(KeyCode::Enter)), None);
        assert_eq!(
            dialog.form.error.as_deref(),
            Some("Port must be between 1 and 65535")
        );
        let _ = type_text(&mut dialog, "0");
        assert_eq!(
            dialog.form.port, "99999",
            "port input is bounded to five digits"
        );

        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::User);
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        assert_eq!(dialog.form.focus, SshField::Password);
        let _ = type_text(&mut dialog, "cancel-me");
        assert!(!dialog.secret_is_empty());
        assert_eq!(dialog.handle_key(key(KeyCode::Esc)), None);
        assert!(!dialog.add_mode_active());
        assert!(
            dialog.secret_is_empty(),
            "cancel clears the password buffer"
        );
        assert_eq!(dialog.form.host, "");
        assert_eq!(dialog.form.port, "22");
    }

    #[test]
    fn password_is_masked_rendered_and_never_echoed_in_list() {
        let mut dialog = dialog_with(vec![host("rh_1", "alpha", "connected")]);
        let browse = render_text(&mut dialog, 100, 30);
        assert!(browse.contains("SSH Hosts"));
        assert!(browse.contains("alpha"));
        assert!(browse.contains("i to filter"));
        assert!(browse.contains("NOR"));
        assert!(browse.contains("●"));
        assert!(!browse.contains("password"));

        dialog.begin_add();
        let _ = type_text(&mut dialog, "builder");
        for _ in 0..3 {
            dialog.handle_key(key(KeyCode::Tab));
        }
        assert_eq!(dialog.form.focus, SshField::Password);
        let _ = type_text(&mut dialog, "unit-secret-value");
        let add = render_text(&mut dialog, 100, 30);
        assert!(add.contains("SSH Hosts · Add"));
        assert!(add.contains("••••••••"));
        assert!(!add.contains("unit-secret-value"));
        assert!(!add.contains("unit-secret"));
        assert!(add.contains("write-only"));

        dialog.clear_secret();
        assert!(dialog.secret_is_empty());
        let cleared = render_text(&mut dialog, 100, 30);
        assert!(!cleared.contains("unit-secret-value"));
        assert!(!cleared.contains("••••••••"));
    }

    #[test]
    fn unknown_host_key_detail_shows_fingerprint_and_cli_hint_only() {
        let mut errored = host("rh_1", "builder", "error");
        errored.user = Some("deploy".into());
        errored.port = 2222;
        errored.status_detail = Some("unknown_host_key".into());
        errored.unauthenticated_fingerprints = vec!["SHA256:public-fingerprint".into()];
        errored.config_source = "system".into();
        let mut dialog = dialog_with(vec![errored]);
        assert_eq!(dialog.handle_key(key(KeyCode::Char('l'))), None);
        let text = render_text(&mut dialog, 120, 34);
        assert!(text.contains("✕"));
        assert!(text.contains("error: unknown_host_key"));
        assert!(text.contains("UNAUTHENTICATED SHA256:public-fingerprint"));
        assert!(text.contains("codegg remote trust builder.example.com"));
        assert!(text.contains("--port 2222"));
        assert!(text.contains("--user deploy"));
        assert!(text.contains("--identity-file /keys/build"));
        assert!(text.contains("--config-source system --confirm-system-config-risk"));
        assert!(!text.contains("auto-accept"));
        assert!(!text.contains("trust-on-first-use"));
        assert!(!text.contains("Trust host"));
    }

    #[test]
    fn list_render_keeps_rows_on_error_and_shows_status_icons() {
        let mut dialog = dialog_with(vec![
            host("rh_1", "alpha", "connected"),
            host("rh_2", "beta", "error"),
            host("rh_3", "gamma", "disconnected"),
        ]);
        let text = render_text(&mut dialog, 100, 30);
        assert!(text.contains("●"));
        assert!(text.contains("✕"));
        assert!(text.contains("○"));
        assert!(text.contains("alpha") && text.contains("beta") && text.contains("gamma"));

        let mut state = state_with(vec![host("rh_1", "alpha", "connected")]);
        let generation = state.begin_list_request().unwrap();
        state.apply_hosts(generation, None, Some("daemon offline".into()));
        let mut dialog = SshDialog::new();
        dialog.adopt(&state);
        let text = render_text(&mut dialog, 100, 30);
        assert!(text.contains("host list failed: daemon offline"));
        assert!(text.contains("alpha"), "an error keeps the previous rows");
    }

    #[test]
    fn filter_insert_typing_shows_search_and_esc_closes_after_normal() {
        let mut dialog = dialog_with(vec![
            host("rh_1", "alpha", "connected"),
            host("rh_2", "beta", "disconnected"),
        ]);
        assert_eq!(dialog.handle_key(key(KeyCode::Char('i'))), None);
        let _ = type_text(&mut dialog, "beta");
        let text = render_text(&mut dialog, 100, 30);
        assert!(text.contains("search beta_"));
        assert!(text.contains("INS"));
        assert!(text.contains("beta"));
        assert!(!text.contains("alpha"));
        assert_eq!(
            dialog.handle_key(key(KeyCode::Esc)),
            None,
            "the first Esc leaves Insert"
        );
        assert_eq!(dialog.filter.mode(), InputMode::Normal);
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
        assert_eq!(dialog.handle_key(key(KeyCode::Esc)), Some(TuiMsg::SshClose));
    }
}
