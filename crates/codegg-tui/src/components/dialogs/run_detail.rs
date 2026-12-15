use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::prelude::Widget;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Tabs, Wrap};
use ratatui::Frame;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::section::Section;
use crate::theme::Theme;
use codegg_core::run_store::RunDetailView;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunDetailTab {
    Summary,
    Invocation,
    Output,
    Artifacts,
    Changes,
    Policy,
    Context,
}

impl RunDetailTab {
    pub fn all() -> &'static [RunDetailTab] {
        &[
            Self::Summary,
            Self::Invocation,
            Self::Output,
            Self::Artifacts,
            Self::Changes,
            Self::Policy,
            Self::Context,
        ]
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Summary => "Summary",
            Self::Invocation => "Invocation",
            Self::Output => "Output",
            Self::Artifacts => "Artifacts",
            Self::Changes => "Changes",
            Self::Policy => "Policy",
            Self::Context => "Context",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunDetailDialog {
    pub detail: RunDetailView,
    pub tab_index: usize,
    pub scroll: usize,
    pub selected_artifact: Option<usize>,
}

impl RunDetailDialog {
    /// Takes no theme: `render` receives the live one from the `Component` seam
    /// and every helper below resolves against that. The dialog used to cache an
    /// `Arc<Theme>` set once at open, so the whole run-detail view — seven tabs —
    /// painted one theme's colours regardless of which was active.
    pub fn new(detail: RunDetailView) -> Self {
        Self {
            detail,
            tab_index: 0,
            scroll: 0,
            selected_artifact: None,
        }
    }

    fn current_tab(&self) -> &RunDetailTab {
        &RunDetailTab::all()[self.tab_index]
    }

    fn paragraph_scroll(&self) -> (u16, u16) {
        (self.scroll.min(u16::MAX as usize) as u16, 0)
    }

    fn render_summary(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, theme: &Theme) {
        let cell = &self.detail.cell;
        let mut lines = vec![
            Line::from(vec![
                Span::styled("Run ID: ", Style::default().fg(theme.muted)),
                Span::raw(cell.run_id.to_string()),
            ]),
            Line::from(vec![
                Span::styled("Title: ", Style::default().fg(theme.muted)),
                Span::raw(&cell.title),
            ]),
            Line::from(vec![
                Span::styled("Kind: ", Style::default().fg(theme.muted)),
                Span::raw(format!("{:?}", cell.kind)),
            ]),
            Line::from(vec![
                Span::styled("Status: ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!("{:?}", cell.status),
                    Self::status_style(&cell.status),
                ),
            ]),
            Line::from(vec![
                Span::styled("Backend: ", Style::default().fg(theme.muted)),
                Span::raw(&cell.backend_label),
            ]),
        ];

        if let Some(duration) = cell.duration {
            let secs = duration.num_seconds();
            lines.push(Line::from(vec![
                Span::styled("Duration: ", Style::default().fg(theme.muted)),
                Span::raw(format!("{}s", secs)),
            ]));
        }

        lines.push(Line::from(vec![
            Span::styled("Risk: ", Style::default().fg(theme.muted)),
            Span::raw(&cell.risk_label),
        ]));

        if let Some(ref sandbox) = cell.sandbox_label {
            lines.push(Line::from(vec![
                Span::styled("Sandbox: ", Style::default().fg(theme.muted)),
                Span::raw(sandbox),
            ]));
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            &cell.summary,
            // Body text on the default background, so it takes the theme's own
            // foreground. It was pinned to `Color::White`, which is a colour no
            // theme chose — and on a light theme this summary rendered
            // white-on-white.
            Style::default().fg(theme.foreground),
        )));

        if cell.changed_file_count > 0 {
            lines.push(Line::from(vec![
                Span::styled("Changed files: ", Style::default().fg(theme.muted)),
                Span::raw(cell.changed_file_count.to_string()),
            ]));
        }

        // Context promotion state
        let ctx_color = match &cell.context_state {
            codegg_core::run_store::ContextPromotionState::LocalOnly => theme.muted,
            codegg_core::run_store::ContextPromotionState::ProjectionIncluded => Color::Green,
            codegg_core::run_store::ContextPromotionState::ArtifactRangeIncluded { .. } => {
                Color::Cyan
            }
            codegg_core::run_store::ContextPromotionState::Pinned => Color::Yellow,
            codegg_core::run_store::ContextPromotionState::Excluded => Color::Red,
        };
        let ctx_label = match &cell.context_state {
            codegg_core::run_store::ContextPromotionState::LocalOnly => "Local only",
            codegg_core::run_store::ContextPromotionState::ProjectionIncluded => {
                "Projection included"
            }
            codegg_core::run_store::ContextPromotionState::ArtifactRangeIncluded { .. } => {
                "Artifact range"
            }
            codegg_core::run_store::ContextPromotionState::Pinned => "Pinned",
            codegg_core::run_store::ContextPromotionState::Excluded => "Excluded",
        };
        lines.push(Line::from(vec![
            Span::styled("Context: ", Style::default().fg(theme.muted)),
            Span::styled(ctx_label, Style::default().fg(ctx_color)),
        ]));

        let inner = Section::new("Summary", theme).draw(area, buf);
        Paragraph::new(lines)
            .scroll(self.paragraph_scroll())
            .wrap(Wrap { trim: false })
            .render(inner, buf);
    }

    fn render_invocation(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, theme: &Theme) {
        let inv = &self.detail.invocation;
        let mut lines = vec![
            Line::from(vec![
                Span::styled("Command: ", Style::default().fg(theme.muted)),
                Span::raw(&inv.command),
            ]),
            Line::from(vec![
                Span::styled("CWD: ", Style::default().fg(theme.muted)),
                Span::raw(inv.cwd.display().to_string()),
            ]),
            Line::from(vec![
                Span::styled("Project root: ", Style::default().fg(theme.muted)),
                Span::raw(inv.workspace_root.display().to_string()),
            ]),
            Line::from(vec![
                Span::styled("Backend: ", Style::default().fg(theme.muted)),
                Span::raw(&inv.backend_family),
            ]),
        ];

        if let Some(ref detail) = inv.backend_detail {
            lines.push(Line::from(vec![
                Span::styled("Backend detail: ", Style::default().fg(theme.muted)),
                Span::raw(detail),
            ]));
        }

        if let Some(ref argv) = inv.argv {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "argv:",
                Style::default().fg(theme.muted),
            )));
            for arg in argv {
                lines.push(Line::from(format!("  {}", arg)));
            }
        }

        if let Some(ref hash) = inv.script_hash {
            lines.push(Line::from(vec![
                Span::styled("Script hash: ", Style::default().fg(theme.muted)),
                Span::raw(hash),
            ]));
        }

        let inner = Section::new("Invocation", theme).draw(area, buf);
        Paragraph::new(lines)
            .scroll(self.paragraph_scroll())
            .wrap(Wrap { trim: false })
            .render(inner, buf);
    }

    fn render_artifacts(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, theme: &Theme) {
        let artifacts = &self.detail.artifacts;
        if artifacts.is_empty() {
            let inner = Section::new("Artifacts", theme).draw(area, buf);
            Paragraph::new("No artifacts.")
                .scroll(self.paragraph_scroll())
                .render(inner, buf);
            return;
        }

        let mut lines: Vec<Line> = Vec::new();
        for (i, artifact) in artifacts.iter().enumerate() {
            let style = if self.selected_artifact == Some(i) {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", i + 1), Style::default().fg(theme.muted)),
                Span::styled(format!("{:?}", artifact.kind), style),
                Span::styled(
                    format!(
                        "  {} ({})",
                        artifact.relative_path,
                        Self::format_bytes(artifact.byte_length)
                    ),
                    style,
                ),
            ]));
            if artifact.truncated {
                lines.push(Line::from(Span::styled(
                    "    (truncated)",
                    Style::default().fg(Color::Yellow),
                )));
            }
            if artifact.redacted {
                lines.push(Line::from(Span::styled(
                    "    (redacted)",
                    Style::default().fg(Color::Yellow),
                )));
            }
        }

        let inner = Section::new("Artifacts", theme).draw(area, buf);
        Paragraph::new(lines)
            .scroll(self.paragraph_scroll())
            .wrap(Wrap { trim: false })
            .render(inner, buf);
    }

    fn render_changes(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, theme: &Theme) {
        let changes = &self.detail.changes;
        if changes.is_empty() {
            let inner = Section::new("Changes", theme).draw(area, buf);
            Paragraph::new("No changed files.")
                .scroll(self.paragraph_scroll())
                .render(inner, buf);
            return;
        }

        let lines: Vec<Line> = changes
            .iter()
            .map(|c| {
                Line::from(vec![
                    Span::styled(format!("[{}] ", c.kind), Style::default().fg(theme.muted)),
                    Span::raw(c.path.display().to_string()),
                ])
            })
            .collect();

        let inner = Section::new("Changes", theme).draw(area, buf);
        Paragraph::new(lines)
            .scroll(self.paragraph_scroll())
            .wrap(Wrap { trim: false })
            .render(inner, buf);
    }

    fn render_policy(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, theme: &Theme) {
        let policy = &self.detail.policy;
        let mut lines = vec![
            Line::from(vec![
                Span::styled("Risk: ", Style::default().fg(theme.muted)),
                Span::raw(&policy.risk_level),
            ]),
            Line::from(vec![
                Span::styled("Subprocess: ", Style::default().fg(theme.muted)),
                Span::raw(if policy.has_subprocess { "yes" } else { "no" }),
            ]),
            Line::from(vec![
                Span::styled("Git mutation: ", Style::default().fg(theme.muted)),
                Span::raw(if policy.has_git_mutation { "yes" } else { "no" }),
            ]),
            Line::from(vec![
                Span::styled("Destructive: ", Style::default().fg(theme.muted)),
                Span::raw(if policy.has_destructive_mutation {
                    "yes"
                } else {
                    "no"
                }),
            ]),
            Line::from(""),
            Line::from(vec![
                Span::styled("OS isolation: ", Style::default().fg(theme.muted)),
                Span::raw(if policy.os_isolation { "yes" } else { "no" }),
            ]),
            Line::from(vec![
                Span::styled("Network isolation: ", Style::default().fg(theme.muted)),
                Span::raw(if policy.network_isolation {
                    "yes"
                } else {
                    "no"
                }),
            ]),
        ];

        if !policy.read_roots.is_empty() {
            lines.push(Line::from(Span::styled(
                "Read roots:",
                Style::default().fg(theme.muted),
            )));
            for root in &policy.read_roots {
                lines.push(Line::from(format!("  {}", root.display())));
            }
        }

        if !policy.write_roots.is_empty() {
            lines.push(Line::from(Span::styled(
                "Write roots:",
                Style::default().fg(theme.muted),
            )));
            for root in &policy.write_roots {
                lines.push(Line::from(format!("  {}", root.display())));
            }
        }

        let inner = Section::new("Policy", theme).draw(area, buf);
        Paragraph::new(lines)
            .scroll(self.paragraph_scroll())
            .wrap(Wrap { trim: false })
            .render(inner, buf);
    }

    fn render_context(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, theme: &Theme) {
        let state = &self.detail.cell.context_state;
        let (state_label, state_color) = match state {
            codegg_core::run_store::ContextPromotionState::LocalOnly => {
                ("Local only (not in context)", theme.muted)
            }
            codegg_core::run_store::ContextPromotionState::ProjectionIncluded => {
                ("Projection included in context", Color::Green)
            }
            codegg_core::run_store::ContextPromotionState::ArtifactRangeIncluded { .. } => {
                ("Artifact range included in context", Color::Cyan)
            }
            codegg_core::run_store::ContextPromotionState::Pinned => {
                ("Pinned for future context", Color::Yellow)
            }
            codegg_core::run_store::ContextPromotionState::Excluded => {
                ("Excluded from context", Color::Red)
            }
        };

        let mut lines = vec![
            Line::from(vec![
                Span::styled("State: ", Style::default().fg(theme.muted)),
                Span::styled(state_label, Style::default().fg(state_color)),
            ]),
            Line::from(""),
        ];

        // Estimate token contribution
        let total_artifact_bytes: u64 = self.detail.artifacts.iter().map(|a| a.byte_length).sum();
        let est_tokens = total_artifact_bytes / 4; // rough estimate
        lines.push(Line::from(vec![
            Span::styled("Estimated tokens: ", Style::default().fg(theme.muted)),
            Span::raw(format!("~{}", est_tokens)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("Artifact bytes: ", Style::default().fg(theme.muted)),
            Span::raw(Self::format_bytes(total_artifact_bytes)),
        ]));

        lines.push(Line::from(""));
        match state {
            codegg_core::run_store::ContextPromotionState::LocalOnly => {
                lines.push(Line::from(Span::styled(
                    "Press [p] to promote to context",
                    Style::default().fg(theme.muted),
                )));
            }
            codegg_core::run_store::ContextPromotionState::Pinned => {
                lines.push(Line::from(Span::styled(
                    "Press [u] to unpin from context",
                    Style::default().fg(theme.muted),
                )));
            }
            _ => {
                lines.push(Line::from(Span::styled(
                    "Press [p] to change promotion state",
                    Style::default().fg(theme.muted),
                )));
            }
        }

        let inner = Section::new("Context", theme).draw(area, buf);
        Paragraph::new(lines)
            .scroll(self.paragraph_scroll())
            .wrap(Wrap { trim: false })
            .render(inner, buf);
    }

    fn render_output(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, theme: &Theme) {
        let proj = &self.detail.projection;
        let artifacts = &self.detail.artifacts;

        let mut lines: Vec<Line> = Vec::new();

        if let Some(proj) = proj {
            lines.push(Line::from(vec![
                Span::styled("Projector: ", Style::default().fg(theme.muted)),
                Span::raw(&proj.projector),
            ]));
            lines.push(Line::from(vec![
                Span::styled("Exactness: ", Style::default().fg(theme.muted)),
                Span::raw(&proj.exactness),
            ]));
            if !proj.omitted_ranges.is_empty() {
                lines.push(Line::from(format!(
                    "Omitted ranges: {}",
                    proj.omitted_ranges.len()
                )));
            }
            lines.push(Line::from(""));
        }

        let stdout = artifacts
            .iter()
            .find(|a| matches!(a.kind, codegg_core::run_store::ArtifactKind::Stdout));
        let stderr = artifacts
            .iter()
            .find(|a| matches!(a.kind, codegg_core::run_store::ArtifactKind::Stderr));

        if let Some(stdout) = stdout {
            lines.push(Line::from(Span::styled(
                "stdout:",
                Style::default().fg(theme.muted),
            )));
            lines.push(Line::from(format!(
                "  {} ({})",
                stdout.relative_path,
                Self::format_bytes(stdout.byte_length)
            )));
        }
        if let Some(stderr) = stderr {
            lines.push(Line::from(Span::styled(
                "stderr:",
                Style::default().fg(theme.muted),
            )));
            lines.push(Line::from(format!(
                "  {} ({})",
                stderr.relative_path,
                Self::format_bytes(stderr.byte_length)
            )));
        }

        if stdout.is_none() && stderr.is_none() {
            lines.push(Line::from("No stdout/stderr artifacts."));
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Press [Enter] to view artifact content",
            Style::default().fg(theme.muted),
        )));

        let inner = Section::new("Output", theme).draw(area, buf);
        Paragraph::new(lines)
            .scroll(self.paragraph_scroll())
            .wrap(Wrap { trim: false })
            .render(inner, buf);
    }

    fn status_style(status: &codegg_core::run_store::RunStatus) -> Style {
        match status {
            codegg_core::run_store::RunStatus::Running => Style::default().fg(Color::Yellow),
            codegg_core::run_store::RunStatus::Complete => Style::default().fg(Color::Green),
            codegg_core::run_store::RunStatus::Failed => Style::default().fg(Color::Red),
            codegg_core::run_store::RunStatus::TimedOut => Style::default().fg(Color::Red),
            codegg_core::run_store::RunStatus::Cancelled => Style::default().fg(Color::DarkGray),
            codegg_core::run_store::RunStatus::Incomplete => Style::default().fg(Color::Yellow),
        }
    }

    fn format_bytes(bytes: u64) -> String {
        if bytes < 1024 {
            format!("{} B", bytes)
        } else if bytes < 1024 * 1024 {
            format!("{:.1} KB", bytes as f64 / 1024.0)
        } else {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        }
    }
}

impl Component for RunDetailDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::CloseInNormal
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Some(TuiMsg::CloseDialog),
            KeyCode::Left | KeyCode::Char('h') => {
                if self.tab_index > 0 {
                    self.tab_index -= 1;
                    self.scroll = 0;
                }
                None
            }
            KeyCode::Right | KeyCode::Char('l') => {
                if self.tab_index < RunDetailTab::all().len() - 1 {
                    self.tab_index += 1;
                    self.scroll = 0;
                }
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.scroll > 0 {
                    self.scroll -= 1;
                }
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll += 1;
                None
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(20);
                None
            }
            KeyCode::PageDown => {
                self.scroll += 20;
                None
            }
            KeyCode::Home => {
                self.scroll = 0;
                None
            }
            KeyCode::Char('r') if self.detail.cell.can_rerun => Some(TuiMsg::RunRerun {
                run_id: self.detail.cell.run_id.to_string(),
                workspace_id: None,
            }),
            KeyCode::Char('p') if self.detail.cell.can_promote => Some(TuiMsg::RunPromote {
                run_id: self.detail.cell.run_id.to_string(),
            }),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(TuiMsg::RunCopyId {
                    run_id: self.detail.cell.run_id.to_string(),
                })
            }
            _ => None,
        }
    }

    fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
        None
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let area = crate::components::component::centered_rect(80, 80, area);
        frame.render_widget(Clear, area);

        // The dialog frame, title and body inset all come from `Section`.
        // `Run Detail`'s body used a horizontal `Padding`; the same one-cell
        // inset is taken from the rect the section answers, so the content
        // lands exactly where it did.
        let frame_inner = Section::new("Run Detail", theme)
            .focused(true)
            .draw(area, frame.buffer_mut());
        let inner = Rect {
            x: frame_inner.x.saturating_add(1),
            width: frame_inner.width.saturating_sub(2),
            ..frame_inner
        };

        let tab_titles: Vec<Line> = RunDetailTab::all()
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                let style = if i == self.tab_index {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.muted)
                };
                Line::from(Span::styled(tab.label(), style))
            })
            .collect();

        let tabs = Tabs::new(tab_titles)
            .select(self.tab_index)
            .highlight_style(Style::default().fg(Color::Yellow));

        let chunks = Layout::default()
            .direction(ratatui::layout::Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(0)])
            .split(inner);

        frame.render_widget(tabs, chunks[0]);

        match self.current_tab() {
            RunDetailTab::Summary => self.render_summary(chunks[1], frame.buffer_mut(), theme),
            RunDetailTab::Invocation => {
                self.render_invocation(chunks[1], frame.buffer_mut(), theme)
            }
            RunDetailTab::Output => self.render_output(chunks[1], frame.buffer_mut(), theme),
            RunDetailTab::Artifacts => self.render_artifacts(chunks[1], frame.buffer_mut(), theme),
            RunDetailTab::Changes => self.render_changes(chunks[1], frame.buffer_mut(), theme),
            RunDetailTab::Policy => self.render_policy(chunks[1], frame.buffer_mut(), theme),
            RunDetailTab::Context => self.render_context(chunks[1], frame.buffer_mut(), theme),
        }
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::RunDetail
    }

    fn is_modal(&self) -> bool {
        true
    }
}
