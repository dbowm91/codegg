use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use std::sync::Arc;

use crossterm::event::KeyEvent;

use super::super::super::theme::Theme;
use super::super::component::{Component, DialogType};
use super::super::section::{Section, SectionFrame};
use crate::app::TuiMsg;
use crate::components::hint_line::HintLine;
use codegg::util::truncate::truncate_prefix;

/// The verbs this box owns, for the panel host to reuse verbatim.
///
/// It varies by mode, because the same key means two different things in the two
/// states and only one of them can be right at a time. `handle_key` below is the
/// implementation; this is the advertisement.
///
/// `↑/↓` are absent even though `handle_key` answers them: a focused panel
/// never sees them, because `SidePanelHost::handle_key` resolves the arrow keys
/// as panel directions before the widget is consulted. `Esc` is absent for a
/// different reason — it is the *mode* switch, and it means one thing in the
/// modal box (close) and another in a column (leave the widget's own mode), so
/// a hosted hint cannot promise it. So the footer these two strings replaced —
/// and it appeared twice, once per pane — was false in both panes the moment the
/// box docked.
///
/// `Esc` is the only way out of action mode, so a docked `/mcp` cannot leave
/// that mode from inside the column. The host owns this exit path.
fn hint(action_mode: bool) -> HintLine {
    let mut hint = HintLine::new();
    hint.push("j/k", "move")
        .push("enter", if action_mode { "run" } else { "actions" });
    hint
}

#[derive(Debug, Clone)]
pub struct McpServerInfo {
    pub name: String,
    pub origin: String,
    pub status: String,
    pub status_error: Option<String>,
    pub tool_count: Option<usize>,
    pub tools: Vec<McpToolInfo>,
    pub resources: Vec<McpResourceInfo>,
    pub has_oauth: Option<bool>,
}

impl From<codegg_protocol::core::McpServerDto> for McpServerInfo {
    fn from(server: codegg_protocol::core::McpServerDto) -> Self {
        let origin = match server.origin {
            codegg_protocol::core::McpServerOriginDto::Configured => "configured".to_string(),
            codegg_protocol::core::McpServerOriginDto::Plugin {
                plugin_id,
                plugin_version,
            } => format!("plugin {plugin_id}@{plugin_version}"),
        };
        let (status, status_error) = match server.status {
            codegg_protocol::core::McpServerStatusDto::Disabled => ("disabled", None),
            codegg_protocol::core::McpServerStatusDto::Disconnected => ("disconnected", None),
            codegg_protocol::core::McpServerStatusDto::Connecting => ("connecting", None),
            codegg_protocol::core::McpServerStatusDto::Connected => ("connected", None),
            codegg_protocol::core::McpServerStatusDto::Error(message) => ("error", Some(message)),
        };
        Self {
            name: server.name,
            origin,
            status: status.to_string(),
            status_error,
            tool_count: Some(server.tool_count),
            tools: Vec::new(),
            resources: Vec::new(),
            has_oauth: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct McpResourceInfo {
    pub uri: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone)]
pub struct McpDialog {
    pub servers: Vec<McpServerInfo>,
    pub selected: usize,
    server_total: Option<usize>,
    server_list_available: bool,
    pub action_mode: bool,
    pub selected_action: usize,
    pub browse_mode: BrowseMode,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BrowseMode {
    None,
    Resources { selected: usize },
}

impl McpDialog {
    pub fn new() -> Self {
        Self {
            servers: Vec::new(),
            selected: 0,
            server_total: None,
            server_list_available: false,
            action_mode: false,
            selected_action: 0,
            browse_mode: BrowseMode::None,
        }
    }

    pub fn set_servers(&mut self, servers: Vec<McpServerInfo>) {
        let total = servers.len();
        self.replace_servers(servers, Some(total), true);
    }

    pub fn set_server_list(&mut self, snapshot: Option<codegg_protocol::core::McpServerListDto>) {
        match snapshot {
            Some(snapshot) => {
                let total = snapshot.total_count.max(snapshot.servers.len());
                let servers = snapshot
                    .servers
                    .into_iter()
                    .map(McpServerInfo::from)
                    .collect();
                self.replace_servers(servers, Some(total), true);
            }
            None => self.replace_servers(Vec::new(), None, false),
        }
    }

    fn replace_servers(
        &mut self,
        servers: Vec<McpServerInfo>,
        total: Option<usize>,
        available: bool,
    ) {
        let old_selected = self.selected_server().map(|server| server.name.clone());
        self.servers = servers;
        self.server_total = total;
        self.server_list_available = available;

        if let Some(selected_name) = old_selected {
            if let Some(new_idx) = self
                .servers
                .iter()
                .position(|server| server.name == selected_name)
            {
                self.selected = new_idx;
            } else {
                self.selected = self.selected.min(self.servers.len().saturating_sub(1));
                self.action_mode = false;
                self.selected_action = 0;
            }
        } else {
            self.selected = 0;
            self.action_mode = false;
            self.selected_action = 0;
        }
        self.browse_mode = BrowseMode::None;
    }

    pub fn selected_server(&self) -> Option<&McpServerInfo> {
        self.servers.get(self.selected)
    }

    pub fn select_up(&mut self) {
        match &mut self.browse_mode {
            BrowseMode::Resources { selected } if self.action_mode => {
                if *selected > 0 {
                    *selected -= 1;
                }
            }
            _ => {
                if self.action_mode {
                    if self.selected_action > 0 {
                        self.selected_action -= 1;
                    }
                } else if self.selected > 0 {
                    self.selected -= 1;
                }
            }
        }
    }

    pub fn select_down(&mut self) {
        if matches!(self.browse_mode, BrowseMode::Resources { .. }) {
            let max = self
                .servers
                .get(self.selected)
                .map(|s| s.resources.len())
                .unwrap_or(0);
            if let BrowseMode::Resources { selected } = &mut self.browse_mode {
                if *selected + 1 < max {
                    *selected += 1;
                }
            }
        } else if self.action_mode {
            let actions = self.available_actions();
            if self.selected_action + 1 < actions.len() {
                self.selected_action += 1;
            }
        } else {
            let count = self.servers.len();
            if count > 0 && self.selected + 1 < count {
                self.selected += 1;
            }
        }
    }

    pub fn enter_action_mode(&mut self) {
        if !self.servers.is_empty() {
            self.action_mode = true;
            self.selected_action = 0;
        }
    }

    pub fn exit_action_mode(&mut self) {
        self.action_mode = false;
        self.selected_action = 0;
        self.browse_mode = BrowseMode::None;
    }

    pub fn available_actions(&self) -> Vec<&'static str> {
        if let Some(server) = self.selected_server() {
            let mut actions = match server.status.as_str() {
                "connected" => vec![
                    "Browse Resources",
                    "Configure OAuth",
                    "Disconnect",
                    "Remove",
                ],
                "connecting" => vec!["Wait"],
                "error" => vec!["Configure OAuth", "Reconnect", "Remove"],
                _ => vec!["Configure OAuth", "Connect", "Remove"],
            };
            if server.has_oauth != Some(true) {
                actions.retain(|a| *a != "Configure OAuth");
            }
            actions
        } else {
            vec![]
        }
    }

    pub fn selected_action_name(&self) -> Option<&'static str> {
        let actions = self.available_actions();
        actions.get(self.selected_action).copied()
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    /// One routine for both render paths, so the two panes cannot disagree
    /// about who owns the chrome.
    ///
    /// `mcp` is the one box in this milestone that paints **two** bordered
    /// panes rather than one, which is what makes a partial fix so easy to
    /// write: a hosted `mcp` that dropped the outer box and kept the inner one
    /// still overwrote the host's title. Both blocks and both footers are
    /// behind `SectionFrame::Owned`, and `SectionFrame::Hosted` draws neither.
    fn render_body(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>, chrome: SectionFrame) {
        let chunks = Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
            .split(area);

        self.render_server_list(chunks[0], frame, theme, chrome);
        self.render_server_details(chunks[1], frame, theme, chrome);
    }

    fn render_server_list(
        &self,
        area: Rect,
        frame: &mut Frame,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        let mut lines: Vec<Line> = Vec::new();

        if self.servers.is_empty() {
            let message = if self.server_list_available {
                "  No MCP servers configured"
            } else {
                "  MCP servers unavailable"
            };
            lines.push(Line::from(Span::styled(
                message,
                Style::default().fg(theme.muted),
            )));
        } else {
            for (i, server) in self.servers.iter().enumerate() {
                let is_selected = i == self.selected && !self.action_mode;
                let status_icon = match server.status.as_str() {
                    "connected" => "●",
                    "connecting" => "◐",
                    "error" => "✗",
                    _ => "○",
                };
                let status_color = match server.status.as_str() {
                    "connected" => theme.success,
                    "connecting" => theme.warning,
                    "error" => theme.error,
                    _ => theme.muted,
                };

                let style = if is_selected {
                    Style::default()
                        .fg(theme.primary)
                        .bg(theme.selection)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.foreground)
                };

                lines.push(Line::from(vec![
                    Span::styled("  ", Style::default()),
                    Span::styled(status_icon, Style::default().fg(status_color)),
                    Span::styled(" ", Style::default()),
                    Span::styled(&server.name, style),
                ]));
            }
            let hidden = self
                .server_total
                .unwrap_or(self.servers.len())
                .saturating_sub(self.servers.len());
            if hidden > 0 {
                lines.push(Line::from(Span::styled(
                    format!("  … {hidden} not shown"),
                    Style::default().fg(theme.muted),
                )));
            }
        }

        if chrome == SectionFrame::Owned {
            let hint =
                HintLine::from_items(&[("Esc", "close"), ("j/k", "move"), ("Enter", "select")]);
            let inner = Section::new("Servers", theme)
                .focused(true)
                .hint(&hint.render(0))
                .draw(area, frame.buffer_mut());
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
            return;
        }

        frame.render_widget(
            Paragraph::new(lines)
                .style(Style::default().bg(theme.background))
                .wrap(Wrap { trim: true }),
            area,
        );
    }

    fn render_server_details(
        &self,
        area: Rect,
        frame: &mut Frame,
        theme: &Arc<Theme>,
        chrome: SectionFrame,
    ) {
        let mut lines: Vec<Line> = Vec::new();

        if let Some(server) = self.selected_server() {
            let status_icon = match server.status.as_str() {
                "connected" => "●",
                "connecting" => "◐",
                "error" => "✗",
                _ => "○",
            };
            let status_color = match server.status.as_str() {
                "connected" => theme.success,
                "connecting" => theme.warning,
                "error" => theme.error,
                _ => theme.muted,
            };
            let status_text = match server.status.as_str() {
                "disabled" => "Disabled",
                "disconnected" => "Disconnected",
                "connecting" => "Connecting",
                "connected" => "Connected",
                "error" => "Error",
                _ => "Unknown",
            };

            lines.push(Line::from(vec![
                Span::styled("name:   ", Style::default().fg(theme.muted)),
                Span::raw(&server.name),
            ]));
            lines.push(Line::from(vec![
                Span::styled("origin: ", Style::default().fg(theme.muted)),
                Span::raw(&server.origin),
            ]));
            lines.push(Line::from(vec![
                Span::styled("status: ", Style::default().fg(theme.muted)),
                Span::styled(status_icon, Style::default().fg(status_color)),
                Span::raw(format!(" {}", status_text)),
            ]));

            if let Some(ref error) = server.status_error {
                lines.push(Line::from(vec![
                    Span::styled("error:  ", Style::default().fg(theme.error)),
                    Span::raw(error),
                ]));
            }

            if server.has_oauth == Some(true) {
                lines.push(Line::from(vec![
                    Span::styled("oauth:  ", Style::default().fg(theme.muted)),
                    Span::styled("configured", Style::default().fg(theme.success)),
                ]));
            }

            lines.push(Line::from(""));

            if matches!(self.browse_mode, BrowseMode::Resources { .. }) {
                lines.push(Line::from(Span::styled(
                    " Resources ",
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(""));

                if server.resources.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "  (resource details unavailable)",
                        Style::default().fg(theme.muted),
                    )));
                } else {
                    let selected_idx = match self.browse_mode {
                        BrowseMode::Resources { selected } => selected,
                        _ => 0,
                    };
                    for (i, resource) in server.resources.iter().enumerate() {
                        let is_selected = i == selected_idx;
                        let prefix = if is_selected { "> " } else { "  " };
                        let style = if is_selected {
                            Style::default()
                                .fg(theme.selection_text)
                                .bg(theme.selection)
                        } else {
                            Style::default().fg(theme.foreground)
                        };
                        lines.push(Line::from(vec![
                            Span::styled(prefix, style),
                            Span::styled(&resource.name, style),
                        ]));
                        if let Some(ref desc) = resource.description {
                            let d = if desc.len() > 50 {
                                format!("      {}...", truncate_prefix(desc, 50))
                            } else {
                                format!("      {}", desc)
                            };
                            lines.push(Line::from(Span::styled(
                                d,
                                Style::default().fg(theme.muted),
                            )));
                        }
                    }
                }
            } else {
                lines.push(Line::from(Span::styled(
                    " Tools ",
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(""));

                if server.tools.is_empty() {
                    let message = match server.tool_count {
                        Some(0) => "  (no tools available)".to_string(),
                        Some(count) => format!("  {count} tool names unavailable"),
                        None => "  (tool details unavailable)".to_string(),
                    };
                    lines.push(Line::from(Span::styled(
                        message,
                        Style::default().fg(theme.muted),
                    )));
                } else {
                    for tool in server.tools.iter().take(10) {
                        lines.push(Line::from(vec![
                            Span::styled("  ", Style::default()),
                            Span::styled(&tool.name, Style::default().fg(theme.foreground)),
                        ]));
                        if !tool.description.is_empty() {
                            let desc = if tool.description.len() > 60 {
                                format!("{}...", truncate_prefix(&tool.description, 60))
                            } else {
                                tool.description.clone()
                            };
                            lines.push(Line::from(vec![
                                Span::styled("      ", Style::default()),
                                Span::styled(desc, Style::default().fg(theme.muted)),
                            ]));
                        }
                    }
                    if server.tools.len() > 10 {
                        lines.push(Line::from(Span::styled(
                            format!("  ... and {} more", server.tools.len() - 10),
                            Style::default().fg(theme.muted),
                        )));
                    }
                }

                if !server.resources.is_empty() {
                    lines.push(Line::from(""));
                    lines.push(Line::from(Span::styled(
                        format!(
                            "  {} resources available (Enter to browse)",
                            server.resources.len()
                        ),
                        Style::default().fg(theme.primary),
                    )));
                }
            }

            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                " Actions ",
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));

            let actions = self.available_actions();
            for (i, action) in actions.iter().enumerate() {
                let is_selected = self.action_mode && i == self.selected_action;
                let prefix = if is_selected { "> " } else { "  " };
                let style = if is_selected {
                    Style::default().fg(theme.accent_text).bg(theme.primary)
                } else {
                    Style::default().fg(theme.foreground)
                };
                lines.push(Line::from(Span::styled(
                    format!("{}{}", prefix, action),
                    style,
                )));
            }
        } else {
            lines.push(Line::from(Span::styled(
                "  (select a server to view details)",
                Style::default().fg(theme.muted),
            )));
        }

        if chrome == SectionFrame::Owned {
            let hint =
                HintLine::from_items(&[("Esc", "close"), ("j/k", "move"), ("Enter", "select")]);
            let inner = Section::new("Details", theme)
                .focused(true)
                .hint(&hint.render(0))
                .draw(area, frame.buffer_mut());
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
            return;
        }

        frame.render_widget(
            Paragraph::new(lines)
                .style(Style::default().bg(theme.background))
                .wrap(Wrap { trim: true }),
            area,
        );
    }
}

impl Default for McpDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl Component for McpDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }

    /// A plain viewer box: no composer, no live filter, no mode of its own,
    /// so the panel host may resolve `Shift+←/→/↑/↓` as the docking gesture
    /// before this dialog sees the key.
    fn docks_as_viewer(&self) -> bool {
        {
            true
        }
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            crossterm::event::KeyCode::Esc => {
                if self.action_mode {
                    self.exit_action_mode();
                } else {
                    return Some(TuiMsg::CloseDialog);
                }
                None
            }
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                self.select_up();
                None
            }
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                self.select_down();
                None
            }
            crossterm::event::KeyCode::Enter => {
                if self.action_mode {
                    if let Some(server) = self.selected_server() {
                        if let Some(action) = self.selected_action_name() {
                            return Some(TuiMsg::McpAction {
                                server_name: server.name.clone(),
                                action: action.to_string(),
                            });
                        }
                    }
                    None
                } else if !self.servers.is_empty() {
                    self.enter_action_mode();
                    None
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    /// The verbs this box owns in the state it is currently in.
    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(hint(self.action_mode))
    }

    /// Both panes, with neither pane's chrome.
    ///
    /// The host has already painted a border, a ` ● MCP ` title and the `●`
    /// focus marker into this same rect, and `render_in_panel` is handed the
    /// full rect rather than the interior. This box paints two panes, so it
    /// could overwrite that chrome twice over; the panes keep their contents and
    /// lose their frames, headings and footers, which is what the host's own
    /// title and the status line above the composer now say instead. `area` is
    /// the host's full rect, so inset by its border first.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        self.render_body(frame, inner, theme, SectionFrame::Hosted);
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        self.render_body(frame, area, theme, SectionFrame::Owned);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Mcp
    }
}

#[cfg(test)]
mod dialog_frame {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// The two-pane box, painted into exactly the rect the host places it in.
    fn rows(dialog: &mut McpDialog, rect: Rect, theme: &Arc<Theme>) -> Vec<String> {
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

    fn dialog_text(dialog: &mut McpDialog, theme: &Arc<Theme>) -> String {
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        rows(dialog, rect, theme).join("\n")
    }

    #[test]
    fn configured_daemon_server_is_shown_with_its_summary_fields() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = McpDialog::new();
        dialog.set_server_list(Some(codegg_protocol::core::McpServerListDto {
            servers: vec![codegg_protocol::core::McpServerDto {
                name: "configured-server".to_string(),
                origin: codegg_protocol::core::McpServerOriginDto::Configured,
                status: codegg_protocol::core::McpServerStatusDto::Connected,
                tool_count: 2,
            }],
            total_count: 1,
        }));

        let text = dialog_text(&mut dialog, &theme);
        assert!(text.contains("configured-server"), "{text}");
        assert!(text.contains("origin: configured"), "{text}");
        assert!(text.contains("Connected"), "{text}");
        assert!(text.contains("2 tool names unavailable"), "{text}");
        assert!(!text.contains("no tools available"), "{text}");
    }

    #[test]
    fn unavailable_daemon_list_is_not_rendered_as_empty() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = McpDialog::new();
        dialog.set_server_list(None);
        let unavailable = dialog_text(&mut dialog, &theme);
        assert!(
            unavailable.contains("MCP servers unavailable"),
            "{unavailable}"
        );
        assert!(
            !unavailable.contains("No MCP servers configured"),
            "{unavailable}"
        );

        dialog.set_server_list(Some(codegg_protocol::core::McpServerListDto::default()));
        let empty = dialog_text(&mut dialog, &theme);
        assert!(empty.contains("No MCP servers configured"), "{empty}");
        assert!(!empty.contains("MCP servers unavailable"), "{empty}");
    }

    #[test]
    fn partial_daemon_server_summary_keeps_name_and_status_and_marks_details_unknown() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = McpDialog::new();
        dialog.set_server_list(Some(codegg_protocol::core::McpServerListDto {
            servers: vec![codegg_protocol::core::McpServerDto {
                name: "partial-server".to_string(),
                origin: codegg_protocol::core::McpServerOriginDto::Plugin {
                    plugin_id: "sample-plugin".to_string(),
                    plugin_version: "1.2.3".to_string(),
                },
                status: codegg_protocol::core::McpServerStatusDto::Error(
                    "connection refused".to_string(),
                ),
                tool_count: 3,
            }],
            total_count: 1,
        }));

        let text = dialog_text(&mut dialog, &theme);
        assert!(text.contains("partial-server"), "{text}");
        assert!(text.contains("Error"), "{text}");
        assert!(text.contains("connection refused"), "{text}");
        assert!(text.contains("plugin sample-plugin@1.2.3"), "{text}");
        assert!(text.contains("3 tool names unavailable"), "{text}");
        dialog.browse_mode = BrowseMode::Resources { selected: 0 };
        let resource_text = dialog_text(&mut dialog, &theme);
        assert!(
            resource_text.contains("resource details unavailable"),
            "{resource_text}"
        );
    }

    #[test]
    fn both_mcp_panes_carry_their_verbs_on_the_bottom_edge() {
        let theme = Arc::new(Theme::dark());
        let mut dialog = McpDialog::new();
        let screen = Rect::new(0, 0, 120, 40);
        let rect =
            crate::components::dialog_size::clamp_area(dialog.preferred_area(screen), screen);
        let rows = rows(&mut dialog, rect, &theme);

        let last = rows.last().expect("the box paints at least one row");
        assert!(
            last.contains("j/k move"),
            "both panes' verbs must be on their bottom edge: {last:?}"
        );
        assert!(
            last.matches("j/k move").count() == 2,
            "each pane keeps its own edge hint: {last:?}"
        );
        assert!(
            last.starts_with('└') && last.ends_with('┘'),
            "the hint row must be the box's bottom edge: {last:?}"
        );
        assert!(
            rows[..rows.len() - 1]
                .iter()
                .all(|row| !row.contains("j/k move")),
            "a body row still carries the verbs: {rows:#?}"
        );
    }
}
