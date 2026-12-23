//! The hosted Git panel and its matching dialog (ADR-0107, GP002).
//!
//! One widget serves both the modal box and the docked side panel. The daemon
//! owns Changes, History, staging, committing, pushing and the commit-message
//! document; this component keeps only its own cursor, collapse set, graph
//! toggle, overlay selection and the bounded per-frame display projection the
//! command layer computes. It never reads a file and never spawns git.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Widget};
use ratatui::Frame;

use super::super::super::theme::Theme;
use super::super::component::{centered_rect, Component, DialogEscDisposition, DialogType};
use super::super::hint_line::HintLine;
use super::super::section::{Section, SectionFrame};
use crate::app::state::git_panel::{GitPanelOverlay, GitPanelState, GitPanelView, GitPushChoice};
use crate::app::TuiMsg;
use crate::commands::git_panel::GitPanelDisplay;
use codegg::protocol::git::{
    GitChangeKindDto, GitChangeRowDto, GitChangesDto, GitCommitDto, GitHistoryDto,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Tracked,
    Untracked,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Group::Tracked => "Tracked",
            Group::Untracked => "Untracked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ChangeRowKey {
    Header(Group),
    File(String),
}

#[derive(Debug, Clone)]
enum ChangeRow {
    Header {
        group: Group,
        collapsed: bool,
        total: usize,
        checked: usize,
    },
    File {
        row: GitChangeRowDto,
        checked: bool,
        pending: bool,
    },
}

impl ChangeRow {
    fn key(&self) -> ChangeRowKey {
        match self {
            ChangeRow::Header { group, .. } => ChangeRowKey::Header(*group),
            ChangeRow::File { row, .. } => ChangeRowKey::File(row.path.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    Preview,
    Confirm,
    Push,
}

pub struct GitDialog {
    changes: Option<GitChangesDto>,
    history: Option<GitHistoryDto>,
    changes_revision: u64,
    history_revision: u64,
    view_revision: u64,
    stage_revision: u64,
    notice_revision: u64,
    view: GitPanelView,
    notice: Option<String>,
    changes_error: Option<String>,
    history_error: Option<String>,
    changes_loading: bool,
    history_loading: bool,
    pending_stage: BTreeMap<String, bool>,
    display: GitPanelDisplay,
    collapsed: BTreeSet<Group>,
    changes_rows: Vec<ChangeRow>,
    change_cursor: usize,
    history_cursor: usize,
    show_graph: bool,
    overlay: Overlay,
    push_cursor: usize,
    visible_height: usize,
}

impl GitDialog {
    pub fn new() -> Self {
        Self {
            changes: None,
            history: None,
            changes_revision: 0,
            history_revision: 0,
            view_revision: 0,
            stage_revision: 0,
            notice_revision: 0,
            view: GitPanelView::Changes,
            notice: None,
            changes_error: None,
            history_error: None,
            changes_loading: false,
            history_loading: false,
            pending_stage: BTreeMap::new(),
            display: GitPanelDisplay::default(),
            collapsed: BTreeSet::new(),
            changes_rows: Vec::new(),
            change_cursor: 0,
            history_cursor: 0,
            show_graph: false,
            overlay: Overlay::None,
            push_cursor: 0,
            visible_height: 0,
        }
    }

    /// Adopt the authority's bounded projections by revision, and the
    /// per-frame display rows/labels unconditionally.
    pub(crate) fn adopt(
        &mut self,
        state: &GitPanelState,
        display: &GitPanelDisplay,
        overlay: Option<GitPanelOverlay>,
    ) {
        self.display = display.clone();
        let view_revision = state.view_revision();
        if view_revision != self.view_revision {
            self.view_revision = view_revision;
            self.view = state.view();
            self.overlay = Overlay::None;
        }
        let changes_revision = state.changes_revision();
        if changes_revision != self.changes_revision {
            self.changes_revision = changes_revision;
            let previous = self.selected_change_key();
            self.changes = state.changes().cloned();
            self.rebuild_changes_rows();
            self.restore_change_selection(previous);
        }
        let stage_revision = state.stage_revision();
        if stage_revision != self.stage_revision {
            self.stage_revision = stage_revision;
            self.pending_stage = state.pending_stage_snapshot();
            self.rebuild_changes_rows();
            self.clamp_change_cursor();
        }
        let history_revision = state.history_revision();
        if history_revision != self.history_revision {
            self.history_revision = history_revision;
            self.history = state.history().cloned();
            let len = self
                .history
                .as_ref()
                .map(|history| history.commits.len())
                .unwrap_or(0);
            if len == 0 {
                self.history_cursor = 0;
            } else if self.history_cursor >= len {
                self.history_cursor = len - 1;
            }
        }
        let notice_revision = state.notice_revision();
        if notice_revision != self.notice_revision {
            self.notice_revision = notice_revision;
            self.notice = state.notice().map(str::to_string);
        }
        self.changes_error = state.changes_error().map(str::to_string);
        self.history_error = state.history_error().map(str::to_string);
        self.changes_loading = state.changes_loading();
        self.history_loading = state.history_loading();
        if let Some(overlay) = overlay {
            match overlay {
                GitPanelOverlay::CommitPreview => self.overlay = Overlay::Confirm,
                GitPanelOverlay::PushOptions => {
                    self.push_cursor = 0;
                    self.overlay = Overlay::Push;
                }
            }
        }
    }

    fn effective_checked(&self, row: &GitChangeRowDto) -> bool {
        self.pending_stage
            .get(&row.path)
            .copied()
            .unwrap_or(row.staged)
    }

    fn rebuild_changes_rows(&mut self) {
        let mut rows = Vec::new();
        if let Some(changes) = self.changes.clone() {
            for (group, list) in [
                (Group::Tracked, &changes.tracked),
                (Group::Untracked, &changes.untracked),
            ] {
                let collapsed = self.collapsed.contains(&group);
                let checked = list
                    .iter()
                    .filter(|row| self.effective_checked(row))
                    .count();
                rows.push(ChangeRow::Header {
                    group,
                    collapsed,
                    total: list.len(),
                    checked,
                });
                if !collapsed {
                    for row in list {
                        rows.push(ChangeRow::File {
                            row: row.clone(),
                            checked: self.effective_checked(row),
                            pending: self.pending_stage.contains_key(&row.path),
                        });
                    }
                }
            }
        }
        self.changes_rows = rows;
    }

    fn clamp_change_cursor(&mut self) {
        if self.changes_rows.is_empty() {
            self.change_cursor = 0;
        } else if self.change_cursor >= self.changes_rows.len() {
            self.change_cursor = self.changes_rows.len() - 1;
        }
    }

    fn selected_change_key(&self) -> Option<ChangeRowKey> {
        self.changes_rows
            .get(self.change_cursor)
            .map(ChangeRow::key)
    }

    fn restore_change_selection(&mut self, previous: Option<ChangeRowKey>) {
        if let Some(previous) = previous {
            if let Some(index) = self
                .changes_rows
                .iter()
                .position(|row| row.key() == previous)
            {
                self.change_cursor = index;
                return;
            }
        }
        self.clamp_change_cursor();
    }

    fn title(&self) -> String {
        match self.view {
            GitPanelView::Changes => "Git — Changes".to_string(),
            GitPanelView::History => "Git — History".to_string(),
        }
    }

    fn hint_line(&self) -> HintLine {
        let mut hint = HintLine::new();
        match self.overlay {
            Overlay::Preview => {
                hint.push("Enter", "commit")
                    .push("e", "edit")
                    .push("q", "back");
            }
            Overlay::Confirm => {
                hint.push("Enter", "commit").push("q", "cancel");
            }
            Overlay::Push => {
                hint.push("j/k", "select")
                    .push("Enter", "push")
                    .push("q", "cancel");
            }
            Overlay::None => match self.view {
                GitPanelView::Changes => {
                    hint.push("j/k", "move")
                        .push("←/→", "fold")
                        .push("Enter", "toggle")
                        .push("d", "diff")
                        .push("Tab", "preview")
                        .push("e", "edit")
                        .push("n", "blank")
                        .push("c", "commit")
                        .push("h", "history")
                        .push("p", "push")
                        .push("m", "model")
                        .push("q", "close");
                }
                GitPanelView::History => {
                    hint.push("j/k", "move")
                        .push("Enter", "diff")
                        .push("t", "tree")
                        .push("c", "changes")
                        .push("q", "close");
                }
            },
        }
        hint
    }

    fn move_change_cursor(&mut self, delta: isize) {
        if self.changes_rows.is_empty() {
            self.change_cursor = 0;
            return;
        }
        let last = self.changes_rows.len().saturating_sub(1) as isize;
        let next = (self.change_cursor as isize + delta).clamp(0, last);
        self.change_cursor = next as usize;
    }

    /// Fold or unfold the group owning the selected row.
    ///
    /// Folding a file row lands the cursor on its group header; unfolding
    /// a header steps onto its first file so a second press does not walk
    /// into a closed section. Rebuilding the row cache keeps the selected
    /// row's key when it is still visible.
    fn set_selected_group_collapsed(&mut self, collapsed: bool) {
        let Some(selected) = self.changes_rows.get(self.change_cursor).cloned() else {
            return;
        };
        let group = match &selected {
            ChangeRow::Header { group, .. } => *group,
            ChangeRow::File { row, .. } => match self.changes.as_ref() {
                Some(changes) if changes.untracked.iter().any(|item| item.path == row.path) => {
                    Group::Untracked
                }
                _ => Group::Tracked,
            },
        };
        let changed = if collapsed {
            self.collapsed.insert(group)
        } else {
            self.collapsed.remove(&group)
        };
        let header_index = self
            .changes_rows
            .iter()
            .position(
                |candidate| matches!(candidate, ChangeRow::Header { group: g, .. } if *g == group),
            )
            .unwrap_or(0);
        if !changed {
            if collapsed {
                self.change_cursor = header_index;
            }
            return;
        }
        let previous = selected.key();
        self.rebuild_changes_rows();
        if let Some(index) = self
            .changes_rows
            .iter()
            .position(|candidate| candidate.key() == previous)
        {
            if !collapsed && matches!(selected, ChangeRow::Header { .. }) {
                // Unfolding steps onto the first file the header now shows.
                if self
                    .changes_rows
                    .get(index + 1)
                    .is_some_and(|row| matches!(row, ChangeRow::File { .. }))
                {
                    self.change_cursor = index + 1;
                    return;
                }
            }
            self.change_cursor = index;
            return;
        }
        self.change_cursor = self
            .changes_rows
            .iter()
            .position(
                |candidate| matches!(candidate, ChangeRow::Header { group: g, .. } if *g == group),
            )
            .or_else(|| {
                self.changes_rows
                    .iter()
                    .position(|candidate| candidate.key() == previous)
            })
            .unwrap_or(0);
    }

    fn move_history_cursor(&mut self, delta: isize) {
        let len = self
            .history
            .as_ref()
            .map(|history| history.commits.len())
            .unwrap_or(0);
        if len == 0 {
            self.history_cursor = 0;
            return;
        }
        let last = len.saturating_sub(1) as isize;
        let next = (self.history_cursor as isize + delta).clamp(0, last);
        self.history_cursor = next as usize;
    }

    fn toggle_selected_change(&mut self) -> Option<TuiMsg> {
        let row = self.changes_rows.get(self.change_cursor)?.clone();
        match row {
            ChangeRow::File {
                row,
                checked,
                pending,
            } => {
                if pending {
                    return None;
                }
                Some(TuiMsg::GitPanelToggleStage {
                    paths: vec![row.path],
                    stage: !checked,
                })
            }
            ChangeRow::Header { group, .. } => {
                let changes = self.changes.as_ref()?;
                let list = match group {
                    Group::Tracked => &changes.tracked,
                    Group::Untracked => &changes.untracked,
                };
                let all_checked =
                    !list.is_empty() && list.iter().all(|row| self.effective_checked(row));
                let stage = !all_checked;
                let paths: Vec<String> = list
                    .iter()
                    .filter(|row| !self.pending_stage.contains_key(&row.path))
                    .filter(|row| self.effective_checked(row) != stage)
                    .map(|row| row.path.clone())
                    .collect();
                if paths.is_empty() {
                    None
                } else {
                    Some(TuiMsg::GitPanelToggleStage { paths, stage })
                }
            }
        }
    }

    fn selected_history_commit(&self) -> Option<&GitCommitDto> {
        self.history
            .as_ref()
            .and_then(|history| history.commits.get(self.history_cursor))
    }

    fn handle_overlay_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match self.overlay {
            Overlay::None => None,
            Overlay::Preview => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.overlay = Overlay::None;
                    None
                }
                KeyCode::Enter => {
                    self.overlay = Overlay::None;
                    Some(TuiMsg::GitPanelConfirmCommit)
                }
                KeyCode::Char('e') => {
                    self.overlay = Overlay::None;
                    Some(TuiMsg::GitPanelEditMessage)
                }
                _ => None,
            },
            Overlay::Confirm => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.overlay = Overlay::None;
                    None
                }
                KeyCode::Enter => {
                    self.overlay = Overlay::None;
                    Some(TuiMsg::GitPanelConfirmCommit)
                }
                _ => None,
            },
            Overlay::Push => {
                let len = GitPushChoice::ALL.len();
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.overlay = Overlay::None;
                        None
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        self.push_cursor = (self.push_cursor + 1) % len;
                        None
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        self.push_cursor = (self.push_cursor + len - 1) % len;
                        None
                    }
                    KeyCode::Enter => {
                        let choice = GitPushChoice::ALL[self.push_cursor.min(len - 1)];
                        self.overlay = Overlay::None;
                        Some(TuiMsg::GitPanelPush { choice })
                    }
                    _ => None,
                }
            }
        }
    }

    fn handle_normal_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match self.view {
            GitPanelView::Changes => match key.code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.move_change_cursor(1);
                    None
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.move_change_cursor(-1);
                    None
                }
                // `←`/`→` fold and unfold the selected change group,
                // borrowing the `/files` tree mechanic; `h` stays the
                // History view switch.
                KeyCode::Left => {
                    self.set_selected_group_collapsed(true);
                    None
                }
                KeyCode::Right => {
                    self.set_selected_group_collapsed(false);
                    None
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.change_cursor = 0;
                    None
                }
                KeyCode::End | KeyCode::Char('G') => {
                    self.change_cursor = self.changes_rows.len().saturating_sub(1);
                    None
                }
                KeyCode::Enter | KeyCode::Char(' ') => self.toggle_selected_change(),
                KeyCode::Char('d') => {
                    let path = match self.changes_rows.get(self.change_cursor) {
                        Some(ChangeRow::File { row, .. }) => Some(row.path.clone()),
                        _ => None,
                    };
                    Some(TuiMsg::GitPanelOpenDiff { path, commit: None })
                }
                KeyCode::Char('c') => {
                    self.overlay = Overlay::Confirm;
                    None
                }
                KeyCode::Char('h') => Some(TuiMsg::GitPanelSetView {
                    view: GitPanelView::History,
                }),
                KeyCode::Char('t') => {
                    self.show_graph = !self.show_graph;
                    None
                }
                KeyCode::Tab => {
                    self.overlay = Overlay::Preview;
                    Some(TuiMsg::GitPanelActivatePreview)
                }
                KeyCode::Char('n') => Some(TuiMsg::GitPanelBlankMessage),
                KeyCode::Char('e') | KeyCode::Char('i') => Some(TuiMsg::GitPanelEditMessage),
                KeyCode::Char('p') => {
                    self.push_cursor = 0;
                    self.overlay = Overlay::Push;
                    None
                }
                KeyCode::Char('m') => Some(TuiMsg::GitPanelModelPicker),
                KeyCode::Char('r') => Some(TuiMsg::GitPanelRefresh),
                KeyCode::Esc | KeyCode::Char('q') => Some(TuiMsg::GitPanelClose),
                _ => None,
            },
            GitPanelView::History => match key.code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.move_history_cursor(1);
                    None
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.move_history_cursor(-1);
                    None
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.history_cursor = 0;
                    None
                }
                KeyCode::End | KeyCode::Char('G') => {
                    let len = self
                        .history
                        .as_ref()
                        .map(|history| history.commits.len())
                        .unwrap_or(0);
                    self.history_cursor = len.saturating_sub(1);
                    None
                }
                KeyCode::Char('t') => {
                    self.show_graph = !self.show_graph;
                    None
                }
                KeyCode::Char('c') => Some(TuiMsg::GitPanelSetView {
                    view: GitPanelView::Changes,
                }),
                KeyCode::Char('h') => Some(TuiMsg::GitPanelRefresh),
                KeyCode::Enter | KeyCode::Char('d') => {
                    let commit = self
                        .selected_history_commit()
                        .map(|commit| commit.oid.clone());
                    Some(TuiMsg::GitPanelOpenDiff { path: None, commit })
                }
                KeyCode::Char('r') => Some(TuiMsg::GitPanelRefresh),
                KeyCode::Esc | KeyCode::Char('q') => Some(TuiMsg::GitPanelClose),
                _ => None,
            },
        }
    }

    fn render_body(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.height == 0 || area.width == 0 {
            return;
        }
        self.visible_height = area.height as usize;
        match self.view {
            GitPanelView::Changes => self.render_changes(frame, area, theme),
            GitPanelView::History => self.render_history(frame, area, theme),
        }
        if self.overlay != Overlay::None {
            self.render_overlay(frame, area, theme);
        }
    }

    fn render_changes(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let width = area.width as usize;
        let box_height = if self.display.insert_mode {
            (self.display.rows.len().clamp(1, 6) + 2) as u16
        } else {
            3
        };
        let footer_height = 2u16;
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2),
                Constraint::Min(1),
                Constraint::Length(box_height),
                Constraint::Length(footer_height),
            ])
            .split(area);
        let header = self.changes_header_lines(theme, width);
        Paragraph::new(header).render(chunks[0], frame.buffer_mut());

        let list_lines = self.changes_list_lines(theme, width);
        let selected_line = self.changes_selected_line_index();
        self.render_scrolled_list(frame, chunks[1], list_lines, selected_line, theme);

        let box_lines = self.commit_box_lines(theme, width);
        Paragraph::new(box_lines).render(chunks[2], frame.buffer_mut());

        let footer = self.footer_lines(theme, width);
        Paragraph::new(footer).render(chunks[3], frame.buffer_mut());
    }

    fn changes_header_lines(&self, theme: &Arc<Theme>, width: usize) -> Vec<Line<'static>> {
        let active = Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD);
        let dim = Style::default().fg(theme.muted);
        let changes_tab = if self.view == GitPanelView::Changes {
            "[ Changes ]"
        } else {
            "  Changes  "
        };
        let history_tab = if self.view == GitPanelView::History {
            "[ History ]"
        } else {
            "  History  "
        };
        let mut summary = String::new();
        if let Some(changes) = &self.changes {
            let branch = changes
                .branch
                .clone()
                .unwrap_or_else(|| "(detached)".to_string());
            if changes.detached {
                summary.push_str(&format!("detached @ {branch}"));
            } else {
                summary.push_str(&branch);
            }
            if let Some(upstream) = &changes.upstream {
                summary.push_str(&format!(" → {upstream}"));
            }
            if let Some(ahead) = changes.ahead {
                summary.push_str(&format!(" ↑{ahead}"));
            }
            if let Some(behind) = changes.behind {
                summary.push_str(&format!(" ↓{behind}"));
            }
            summary.push_str(&format!(
                " · staged {} · unstaged {} · untracked {}",
                changes.staged_count, changes.unstaged_count, changes.untracked_count
            ));
        } else if self.changes_loading {
            summary.push_str("loading changes…");
        } else {
            summary.push_str("no active changes");
        }
        vec![
            Line::from(vec![
                Span::styled(changes_tab, active),
                Span::styled("  ", dim),
                Span::styled(history_tab, dim),
            ]),
            Line::from(Span::styled(
                truncate_for_width(&summary, width.saturating_sub(2)),
                dim,
            )),
        ]
    }

    fn changes_list_lines(&self, theme: &Arc<Theme>, width: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(error) = &self.changes_error {
            lines.push(Line::from(Span::styled(
                format!("! {error}"),
                Style::default().fg(theme.error),
            )));
            return lines;
        }
        if self.changes_loading && self.changes_rows.is_empty() {
            lines.push(Line::from(Span::styled(
                "Loading changes…",
                Style::default().fg(theme.muted),
            )));
            return lines;
        }
        if self.changes.is_none() || self.changes_rows.is_empty() {
            lines.push(Line::from(Span::styled(
                "No changes in this checkout",
                Style::default().fg(theme.muted),
            )));
            return lines;
        }
        for (index, row) in self.changes_rows.iter().enumerate() {
            let selected = index == self.change_cursor;
            let text = match row {
                ChangeRow::Header {
                    group,
                    collapsed,
                    total,
                    checked,
                } => {
                    let arrow = if *collapsed { "▸" } else { "▾" };
                    let checkbox = if *total > 0 && *checked == *total {
                        "[x]"
                    } else {
                        "[ ]"
                    };
                    let label = format!("{arrow} {} ({checked}/{total})", group.label());
                    fit_row(&label, checkbox, width)
                }
                ChangeRow::File {
                    row,
                    checked,
                    pending,
                } => {
                    let glyph = kind_glyph(row.kind);
                    let mut markers = String::new();
                    if row.conflicted {
                        markers.push('!');
                    }
                    if row.staged && row.unstaged {
                        markers.push('±');
                    } else if row.staged {
                        markers.push('+');
                    } else if row.unstaged {
                        markers.push('~');
                    }
                    if *pending {
                        markers.push('…');
                    }
                    let left = format!("  {glyph} {} {markers}", row.path);
                    let checkbox = if *checked { "[x]" } else { "[ ]" };
                    fit_row(&left, checkbox, width)
                }
            };
            let style = if selected {
                Style::default()
                    .fg(theme.selection_text)
                    .bg(theme.selection)
                    .add_modifier(Modifier::BOLD)
            } else if matches!(row, ChangeRow::Header { .. }) {
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.foreground)
            };
            lines.push(Line::from(Span::styled(text, style)));
        }
        lines
    }

    fn changes_selected_line_index(&self) -> Option<usize> {
        let mut index = 0usize;
        if self.changes_error.is_some() {
            return None;
        }
        if self.changes_loading && self.changes_rows.is_empty() {
            return None;
        }
        if self.changes_rows.is_empty() {
            return None;
        }
        for (row_index, _) in self.changes_rows.iter().enumerate() {
            if row_index == self.change_cursor {
                return Some(index);
            }
            index += 1;
        }
        None
    }

    fn commit_box_lines(&self, theme: &Arc<Theme>, width: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let header_style = Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD);
        if self.display.insert_mode {
            lines.push(Line::from(Span::styled(
                "Commit message — INS (editing in commit tab)",
                header_style,
            )));
            if self.display.rows.is_empty() {
                lines.push(Line::from(Span::styled(
                    "  (empty — type in the commit tab)",
                    Style::default().fg(theme.muted),
                )));
            } else {
                for row in self.display.rows.iter().take(6) {
                    lines.push(Line::from(Span::styled(
                        format!("  {row}"),
                        Style::default().fg(theme.foreground),
                    )));
                }
            }
        } else {
            let mut header = String::from("Commit message");
            if self.display.pending_candidate {
                header.push_str("  (generated message ready — Tab to preview)");
            }
            lines.push(Line::from(Span::styled(header, header_style)));
            let summary = if self.display.has_message {
                self.display.summary.clone()
            } else if self.display.pending_candidate {
                if self.display.candidate_summary.is_empty() {
                    "✦ (generated message empty)".to_string()
                } else {
                    format!("✦ {}", self.display.candidate_summary)
                }
            } else {
                "(no commit message)".to_string()
            };
            let summary_style = if self.display.has_message || self.display.pending_candidate {
                Style::default().fg(theme.foreground)
            } else {
                Style::default().fg(theme.muted)
            };
            lines.push(Line::from(Span::styled(
                format!(
                    "  {}",
                    truncate_for_width(&summary, width.saturating_sub(4))
                ),
                summary_style,
            )));
            let hint = if self.display.pending_candidate {
                "  Tab preview · e edit · n blank · c commit"
            } else {
                "  i/e edit · n blank · c commit"
            };
            lines.push(Line::from(Span::styled(
                hint,
                Style::default().fg(theme.muted),
            )));
        }
        lines
    }

    fn footer_lines(&self, theme: &Arc<Theme>, width: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(notice) = &self.notice {
            lines.push(Line::from(Span::styled(
                truncate_for_width(notice, width),
                Style::default().fg(theme.warning),
            )));
        } else {
            lines.push(Line::from(""));
        }
        let model_line = format!(
            "model: {} · reasoning: {}",
            self.display.model, self.display.reasoning
        );
        lines.push(Line::from(Span::styled(
            truncate_for_width(&model_line, width),
            Style::default().fg(theme.secondary),
        )));
        lines
    }

    fn render_history(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let width = area.width as usize;
        let detail_height = 5u16;
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2),
                Constraint::Min(1),
                Constraint::Length(detail_height),
                Constraint::Length(2),
            ])
            .split(area);
        let active = Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD);
        let dim = Style::default().fg(theme.muted);
        let changes_tab = "  Changes  ";
        let history_tab = "[ History ]";
        let graph_label = if self.show_graph {
            "tree: on (t toggles)"
        } else {
            "tree: off (t toggles)"
        };
        let header = vec![
            Line::from(vec![
                Span::styled(changes_tab, dim),
                Span::styled("  ", dim),
                Span::styled(history_tab, active),
            ]),
            Line::from(Span::styled(graph_label, dim)),
        ];
        Paragraph::new(header).render(chunks[0], frame.buffer_mut());

        let list_lines = self.history_list_lines(theme, width);
        let selected_line = if self.history.as_ref().is_some_and(|h| !h.commits.is_empty()) {
            Some(self.history_cursor)
        } else {
            None
        };
        self.render_scrolled_list(frame, chunks[1], list_lines, selected_line, theme);

        let detail_lines = self.history_detail_lines(theme, width);
        Paragraph::new(detail_lines).render(chunks[2], frame.buffer_mut());

        let footer = self.footer_lines(theme, width);
        Paragraph::new(footer).render(chunks[3], frame.buffer_mut());
    }

    fn history_list_lines(&self, theme: &Arc<Theme>, width: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(error) = &self.history_error {
            lines.push(Line::from(Span::styled(
                format!("! {error}"),
                Style::default().fg(theme.error),
            )));
            return lines;
        }
        if self.history_loading {
            lines.push(Line::from(Span::styled(
                "Loading history…",
                Style::default().fg(theme.muted),
            )));
            return lines;
        }
        let Some(history) = &self.history else {
            lines.push(Line::from(Span::styled(
                "No history loaded",
                Style::default().fg(theme.muted),
            )));
            return lines;
        };
        if history.commits.is_empty() {
            lines.push(Line::from(Span::styled(
                "No commits yet",
                Style::default().fg(theme.muted),
            )));
            return lines;
        }
        for (index, commit) in history.commits.iter().enumerate() {
            let selected = index == self.history_cursor;
            let graph = if self.show_graph {
                if index == 0 {
                    "● "
                } else if commit.parents.len() > 1 {
                    "◆ "
                } else {
                    "○ "
                }
            } else {
                ""
            };
            let decorations = commit
                .decorations
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .map(|value| format!(" ({value})"))
                .unwrap_or_default();
            let row = format!(
                "{graph}{} {}{decorations}",
                commit.short_oid, commit.subject
            );
            let text = truncate_for_width(&row, width.saturating_sub(1));
            let style = if selected {
                Style::default()
                    .fg(theme.selection_text)
                    .bg(theme.selection)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.foreground)
            };
            lines.push(Line::from(Span::styled(text, style)));
        }
        lines
    }

    fn history_detail_lines(&self, theme: &Arc<Theme>, width: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let Some(commit) = self.selected_history_commit() else {
            lines.push(Line::from(Span::styled(
                "Select a commit to see details",
                Style::default().fg(theme.muted),
            )));
            return lines;
        };
        lines.push(Line::from(Span::styled(
            truncate_for_width(&commit.subject, width),
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            truncate_for_width(
                &format!(
                    "{} <{}> · {} · oid {}",
                    commit.author_name, commit.author_email, commit.author_time, commit.short_oid
                ),
                width,
            ),
            Style::default().fg(theme.secondary),
        )));
        if let Some(decorations) = commit.decorations.as_deref() {
            if !decorations.trim().is_empty() {
                lines.push(Line::from(Span::styled(
                    truncate_for_width(decorations, width),
                    Style::default().fg(theme.muted),
                )));
            }
        }
        for body_line in commit.body.lines().take(2) {
            lines.push(Line::from(Span::styled(
                truncate_for_width(body_line, width),
                Style::default().fg(theme.foreground),
            )));
        }
        lines
    }

    fn render_scrolled_list(
        &self,
        frame: &mut Frame,
        area: Rect,
        lines: Vec<Line<'static>>,
        selected_line: Option<usize>,
        _theme: &Arc<Theme>,
    ) {
        if area.height == 0 {
            return;
        }
        let height = area.height as usize;
        let scroll = match selected_line {
            Some(index) if height > 0 && index >= height => index + 1 - height,
            _ => 0,
        };
        Paragraph::new(lines)
            .scroll((scroll.min(u16::MAX as usize) as u16, 0))
            .render(area, frame.buffer_mut());
    }

    fn render_overlay(&self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let (title, hint, rows) = match self.overlay {
            Overlay::None => return,
            Overlay::Preview => {
                let rows = if !self.display.rows.is_empty() && self.display.has_message {
                    self.display.rows.clone()
                } else if !self.display.candidate_rows.is_empty() {
                    self.display.candidate_rows.clone()
                } else {
                    Vec::new()
                };
                let rows = if rows.is_empty() {
                    vec!["(no commit message)".to_string()]
                } else {
                    rows
                };
                (
                    "Commit message preview",
                    "Enter commit · e edit · q back",
                    rows,
                )
            }
            Overlay::Confirm => {
                let rows = if self.display.has_message && !self.display.rows.is_empty() {
                    self.display.rows.clone()
                } else {
                    vec!["(no commit message)".to_string()]
                };
                ("Commit", "Enter commit · q cancel", rows)
            }
            Overlay::Push => {
                let mut rows = Vec::new();
                for (index, choice) in GitPushChoice::ALL.iter().enumerate() {
                    let marker = if index == self.push_cursor {
                        "›"
                    } else {
                        " "
                    };
                    rows.push(format!("{marker} {} — {}", choice.label(), choice.detail()));
                }
                ("Push", "j/k select · Enter push · q cancel", rows)
            }
        };
        let rect = centered_rect(68, 48, area);
        let height = usize::from(rect.height);
        let width = usize::from(rect.width);
        if height < 4 || width < 8 {
            return;
        }
        Clear.render(rect, frame.buffer_mut());
        let section = Section::verbatim(&title, theme).focused(true).hint(hint);
        let inner = section.draw(rect, frame.buffer_mut());
        let lines: Vec<Line> = rows
            .into_iter()
            .take(usize::from(inner.height))
            .map(|row| {
                Line::from(Span::styled(
                    truncate_for_width(&row, usize::from(inner.width).saturating_sub(2)),
                    Style::default().fg(theme.foreground),
                ))
            })
            .collect();
        Paragraph::new(lines).render(inner, frame.buffer_mut());
    }
}

fn kind_glyph(kind: GitChangeKindDto) -> char {
    match kind {
        GitChangeKindDto::Added => 'A',
        GitChangeKindDto::Modified => 'M',
        GitChangeKindDto::Deleted => 'D',
        GitChangeKindDto::Renamed => 'R',
        GitChangeKindDto::Copied => 'C',
        GitChangeKindDto::Other => '?',
    }
}

fn truncate_for_width(value: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if value.chars().count() <= width {
        return value.to_string();
    }
    let mut out: String = value.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn fit_row(left: &str, checkbox: &str, width: usize) -> String {
    let right = format!("{checkbox} ");
    let right_width = right.chars().count();
    if width <= right_width {
        return truncate_for_width(left, width);
    }
    let left_budget = width - right_width;
    let fitted = truncate_for_width(left, left_budget);
    let padding = left_budget.saturating_sub(fitted.chars().count());
    format!("{fitted}{}{right}", " ".repeat(padding))
}

impl Component for GitDialog {
    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        if self.overlay == Overlay::None {
            DialogEscDisposition::CloseInNormal
        } else {
            DialogEscDisposition::PreserveInsert
        }
    }

    fn handles_tab(&self) -> bool {
        true
    }

    fn docks_as_viewer(&self) -> bool {
        self.overlay == Overlay::None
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
        if self.overlay != Overlay::None {
            return self.handle_overlay_key(key);
        }
        self.handle_normal_key(key)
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
        DialogType::Git
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::time::Instant;

    use codegg::protocol::git::GitReadConsistencyDto;

    use crate::app::state::git_panel::GitPanelState;

    fn pressed(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn change(path: &str, staged: bool) -> GitChangeRowDto {
        GitChangeRowDto {
            path: path.to_string(),
            old_path: None,
            kind: GitChangeKindDto::Modified,
            staged,
            unstaged: !staged,
            conflicted: false,
        }
    }

    fn changes(tracked: Vec<GitChangeRowDto>, untracked: Vec<GitChangeRowDto>) -> GitChangesDto {
        GitChangesDto {
            branch: Some("main".to_string()),
            head: Some("abc1234".to_string()),
            detached: false,
            upstream: None,
            ahead: None,
            behind: None,
            tracked,
            untracked,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            conflicted_count: 0,
            total_files: 0,
            truncated: false,
            consistency: GitReadConsistencyDto::LiveMutable,
        }
    }

    fn commit(oid: &str, subject: &str) -> GitCommitDto {
        GitCommitDto {
            oid: oid.to_string(),
            short_oid: oid[..7].to_string(),
            parents: Vec::new(),
            author_name: "A".to_string(),
            author_email: "a@example.com".to_string(),
            author_time: 1,
            committer_name: "A".to_string(),
            committer_email: "a@example.com".to_string(),
            committer_time: 1,
            subject: subject.to_string(),
            body: String::new(),
            decorations: None,
        }
    }

    fn total_display() -> GitPanelDisplay {
        GitPanelDisplay {
            rows: vec!["Add the Git panel".to_string()],
            summary: "Add the Git panel".to_string(),
            has_message: true,
            ready: true,
            insert_mode: false,
            pending_candidate: false,
            candidate_rows: Vec::new(),
            candidate_summary: String::new(),
            model: "model-a".to_string(),
            reasoning: "high".to_string(),
        }
    }

    fn workspace_key() -> (String, String) {
        ("project-1".to_string(), "workspace-1".to_string())
    }

    fn state_with_changes() -> GitPanelState {
        let mut state = GitPanelState::new();
        let now = Instant::now();
        let generation = state
            .begin_changes_request(workspace_key(), now)
            .expect("changes request");
        assert!(state.apply_changes(
            generation,
            &workspace_key(),
            Some(changes(
                vec![change("src/lib.rs", false), change("src/main.rs", true)],
                vec![change("new.rs", false)],
            )),
            None,
            now,
        ));
        state
    }

    fn adopted(state: &GitPanelState) -> GitDialog {
        let mut dialog = GitDialog::new();
        dialog.adopt(state, &total_display(), None);
        dialog
    }

    #[test]
    fn adopt_builds_group_headers_and_folds_with_left_and_right() {
        let state = state_with_changes();
        let mut dialog = adopted(&state);
        assert_eq!(dialog.changes_rows.len(), 5);
        assert!(matches!(
            dialog.changes_rows[0],
            ChangeRow::Header {
                group: Group::Tracked,
                ..
            }
        ));
        assert!(matches!(
            dialog.changes_rows[3],
            ChangeRow::Header {
                group: Group::Untracked,
                ..
            }
        ));
        // Folding the Tracked section hides its two files and keeps the
        // cursor on the header.
        dialog.handle_key(pressed(KeyCode::Left));
        assert_eq!(dialog.changes_rows.len(), 3);
        assert_eq!(dialog.change_cursor, 0);
        // Unfolding steps onto the first file the header now shows.
        dialog.handle_key(pressed(KeyCode::Right));
        assert_eq!(dialog.changes_rows.len(), 5);
        assert_eq!(dialog.change_cursor, 1);
        assert!(matches!(
            dialog.changes_rows[1],
            ChangeRow::File { ref row, checked: false, .. } if row.path == "src/lib.rs"
        ));
        // Folding from a file row lands on that group header.
        dialog.handle_key(pressed(KeyCode::Left));
        assert_eq!(dialog.change_cursor, 0);
        assert_eq!(dialog.changes_rows.len(), 3);
    }

    #[test]
    fn enter_toggles_a_file_and_a_section_and_skips_pending_rows() {
        let mut state = state_with_changes();
        let mut dialog = adopted(&state);
        dialog.handle_key(pressed(KeyCode::Char('j')));
        dialog.handle_key(pressed(KeyCode::Char('j')));
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            Some(TuiMsg::GitPanelToggleStage {
                paths: vec!["src/main.rs".to_string()],
                stage: false,
            })
        );
        // The header toggles every unchecked file in its section.
        dialog.handle_key(pressed(KeyCode::Char('g')));
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            Some(TuiMsg::GitPanelToggleStage {
                paths: vec!["src/lib.rs".to_string()],
                stage: true,
            })
        );
        // A pending stage above wins and is not issued again.
        let request_id = state
            .begin_stage(&["src/main.rs".to_string()], false)
            .expect("pending stage");
        assert!(request_id > 0);
        dialog.adopt(&state, &total_display(), None);
        assert!(matches!(
            dialog.changes_rows[0],
            ChangeRow::Header { checked: 0, .. }
        ));
        dialog.handle_key(pressed(KeyCode::Char('g')));
        dialog.handle_key(pressed(KeyCode::Char('j')));
        dialog.handle_key(pressed(KeyCode::Char('j')));
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            None,
            "a pending row is not issued a second request"
        );
    }

    #[test]
    fn changes_keys_emit_diff_view_graph_model_refresh_and_close() {
        let state = state_with_changes();
        let mut dialog = adopted(&state);
        dialog.handle_key(pressed(KeyCode::Char('j')));
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('d'))),
            Some(TuiMsg::GitPanelOpenDiff {
                path: Some("src/lib.rs".to_string()),
                commit: None,
            })
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('m'))),
            Some(TuiMsg::GitPanelModelPicker)
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('r'))),
            Some(TuiMsg::GitPanelRefresh)
        );
        assert!(!dialog.show_graph);
        assert_eq!(dialog.handle_key(pressed(KeyCode::Char('t'))), None);
        assert!(dialog.show_graph);
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('h'))),
            Some(TuiMsg::GitPanelSetView {
                view: GitPanelView::History,
            })
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('n'))),
            Some(TuiMsg::GitPanelBlankMessage)
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('i'))),
            Some(TuiMsg::GitPanelEditMessage)
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('q'))),
            Some(TuiMsg::GitPanelClose)
        );
    }

    #[test]
    fn preview_and_confirm_overlays_consume_their_own_keys() {
        let state = state_with_changes();
        let mut dialog = adopted(&state);
        dialog.handle_key(pressed(KeyCode::Char('c')));
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        // A second `c` inside the confirm box does not re-open or pass
        // through to the view.
        assert_eq!(dialog.handle_key(pressed(KeyCode::Char('h'))), None);
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            Some(TuiMsg::GitPanelConfirmCommit)
        );
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
        // Tab opens the preview and asks for the pending candidate.
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Tab)),
            Some(TuiMsg::GitPanelActivatePreview)
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('e'))),
            Some(TuiMsg::GitPanelEditMessage)
        );
        dialog.handle_key(pressed(KeyCode::Tab));
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Esc)),
            None,
            "q closes the preview without committing"
        );
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
        dialog.handle_key(pressed(KeyCode::Char('c')));
        dialog.handle_key(pressed(KeyCode::Char('q')));
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('c'))),
            None,
            "the overlay is gone and a plain c re-opens confirm"
        );
    }

    #[test]
    fn push_overlay_cycles_every_choice_and_dispatches_the_selected_one() {
        let state = state_with_changes();
        let mut dialog = adopted(&state);
        assert!(dialog.docks_as_viewer());
        dialog.handle_key(pressed(KeyCode::Char('p')));
        assert!(!dialog.docks_as_viewer());
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            Some(TuiMsg::GitPanelPush {
                choice: GitPushChoice::Normal,
            })
        );
        dialog.handle_key(pressed(KeyCode::Char('p')));
        dialog.handle_key(pressed(KeyCode::Char('j')));
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            Some(TuiMsg::GitPanelPush {
                choice: GitPushChoice::SetUpstream,
            })
        );
        dialog.handle_key(pressed(KeyCode::Char('p')));
        dialog.handle_key(pressed(KeyCode::Char('k')));
        assert_eq!(dialog.push_cursor, 3);
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            Some(TuiMsg::GitPanelPush {
                choice: GitPushChoice::PullRequest,
            })
        );
    }

    #[test]
    fn history_view_emits_commit_diff_view_switch_and_graph_toggle() {
        let mut state = state_with_changes();
        let key = workspace_key();
        let generation = state.begin_history_request(key.clone()).expect("history");
        assert!(state.apply_history(
            generation,
            &key,
            Some(GitHistoryDto {
                commits: vec![
                    commit("abcdef1234567890", "first"),
                    commit("bcdef01234567890", "second"),
                ],
                total: 2,
                truncated: false,
                consistency: GitReadConsistencyDto::LiveMutable,
            }),
            None,
        ));
        state.set_view(GitPanelView::History);
        let mut dialog = adopted(&state);
        assert_eq!(dialog.view, GitPanelView::History);
        dialog.handle_key(pressed(KeyCode::Char('j')));
        assert_eq!(dialog.history_cursor, 1);
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Enter)),
            Some(TuiMsg::GitPanelOpenDiff {
                path: None,
                commit: Some("bcdef01234567890".to_string()),
            })
        );
        assert_eq!(dialog.handle_key(pressed(KeyCode::Char('t'))), None);
        assert!(dialog.show_graph);
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('c'))),
            Some(TuiMsg::GitPanelSetView {
                view: GitPanelView::Changes,
            })
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('h'))),
            Some(TuiMsg::GitPanelRefresh)
        );
        assert_eq!(
            dialog.handle_key(pressed(KeyCode::Char('q'))),
            Some(TuiMsg::GitPanelClose)
        );
    }

    #[test]
    fn adopt_always_updates_the_display_projection_even_when_revisions_hold() {
        let state = state_with_changes();
        let mut dialog = adopted(&state);
        let mut expanded = total_display();
        expanded.rows = vec!["one".to_string(), "two".to_string(), "three".to_string()];
        expanded.insert_mode = true;
        expanded.model = "model-b".to_string();
        expanded.reasoning = "low".to_string();
        dialog.adopt(&state, &expanded, None);
        assert_eq!(dialog.display.rows.len(), 3);
        assert!(dialog.display.insert_mode);
        assert_eq!(dialog.display.model, "model-b");
        assert_eq!(dialog.display.reasoning, "low");
        // A view revision change closes an open overlay and adopts the view.
        dialog.handle_key(pressed(KeyCode::Char('p')));
        assert!(dialog.overlay != Overlay::None);
        let mut other = state;
        other.set_view(GitPanelView::History);
        dialog.adopt(&other, &expanded, None);
        assert_eq!(dialog.overlay, Overlay::None);
        assert_eq!(dialog.view, GitPanelView::History);
    }

    #[test]
    fn an_overlay_request_opens_the_confirm_or_push_box() {
        let state = state_with_changes();
        let mut dialog = adopted(&state);
        dialog.adopt(
            &state,
            &total_display(),
            Some(GitPanelOverlay::CommitPreview),
        );
        assert_eq!(dialog.overlay, Overlay::Confirm);

        let mut dialog = adopted(&state);
        dialog.adopt(&state, &total_display(), Some(GitPanelOverlay::PushOptions));
        assert_eq!(dialog.overlay, Overlay::Push);
    }
}
