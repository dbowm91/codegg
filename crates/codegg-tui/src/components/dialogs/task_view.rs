//! Project Task view dialog.
//!
//! FocusManager-owned modal rendering a bounded project Task projection.
//! It renders a [`TaskViewSnapshot`] synced from `DialogState.task_view`,
//! without owning daemon truth. Navigation uses `j`/`k` and arrows; Shift+J/K
//! reorder without colliding with navigation. Enter opens materialized
//! sessions; future rows fetch detail rather than a fake session.
//! Closing or switching views never cancels daemon-owned work.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};
use std::sync::Arc;

use crate::app::state::{group_task_rows, TaskViewSection, TaskViewState, MAX_SECTION_ROWS};
use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::components::hint_line::HintLine;
use crate::components::section::{Section, SectionFrame};
use crate::theme::Theme;

/// One rendered Task-view row (bounded, secret-free).
#[derive(Debug, Clone)]
pub struct TaskViewLine {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub attention: Option<String>,
}

/// Render snapshot synced from `TaskViewState`.
#[derive(Debug, Clone, Default)]
pub struct TaskViewSnapshot {
    pub project_id: String,
    pub sections: Vec<(TaskViewSection, Vec<TaskViewLine>)>,
    pub selected_id: Option<String>,
    pub summary_line: String,
    pub loading: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// Trigger status lines per WorkOrder (`work_order_id ->
    /// human status`, e.g. `trigger active · hook-1 · 2/5 fires` or
    /// `trigger setup incomplete — press t to retry`). Metadata only,
    /// never secrets.
    pub trigger_labels: std::collections::HashMap<String, String>,
}

impl TaskViewSnapshot {
    pub fn from_state(state: &TaskViewState) -> Self {
        let groups = group_task_rows(&state.rows);
        let mut sections = Vec::with_capacity(groups.len());
        for (section, idxs) in groups {
            let mut lines = Vec::new();
            for idx in idxs.into_iter().take(MAX_SECTION_ROWS) {
                let Some(row) = state.rows.get(idx) else {
                    continue;
                };
                let short: String = row.work_order.work_order_id.chars().take(8).collect();
                let detail = if row.is_running() {
                    row.materialized_session_id()
                        .map(|s| {
                            let session_short: String = s.chars().take(8).collect();
                            format!("session {session_short}")
                        })
                        .unwrap_or_else(|| "starting".to_string())
                } else if row.is_terminal() {
                    row.work_order.state.clone()
                } else {
                    release_hint(row)
                };
                lines.push(TaskViewLine {
                    id: row.work_order.work_order_id.clone(),
                    title: row.title_or_preview(),
                    detail: format!("{short} · {detail}"),
                    attention: row.attention_reason(),
                });
            }
            sections.push((section, lines));
        }
        let summary_line = match state.summary.as_ref() {
            Some(summary) => format!(
                "{} active · {} waiting · {} attention · {} lanes",
                summary.active,
                summary.waiting_occurrences,
                summary.attention_occurrences,
                summary.lane_count
            ),
            None => "summary unavailable".to_string(),
        };
        Self {
            project_id: state
                .project_id
                .clone()
                .unwrap_or_else(|| "project".to_string()),
            sections,
            selected_id: state
                .selected_row()
                .map(|row| row.work_order.work_order_id.clone()),
            summary_line,
            loading: state.loading,
            error: state.error.clone(),
            notice: state.notice.clone(),
            trigger_labels: std::collections::HashMap::new(),
        }
    }

    /// Attach trigger status lines (metadata only, never secrets).
    pub fn with_trigger_labels(
        mut self,
        labels: std::collections::HashMap<String, String>,
    ) -> Self {
        self.trigger_labels = labels;
        self
    }
}

fn release_hint(row: &crate::app::state::TaskViewRow) -> String {
    let gates = &row.work_order.gates;
    if gates.is_empty() {
        return "immediate".to_string();
    }
    let kinds: Vec<&str> = gates.iter().map(|g| g.kind.as_str()).collect();
    if kinds == ["immediate"] {
        return "immediate".to_string();
    }
    let mut bits = Vec::new();
    for gate in gates {
        match gate.kind.as_str() {
            "delay" => bits.push(format!(
                "wait {}",
                crate::app::state::format_delay_secs(gate.delay_secs.unwrap_or(0))
            )),
            "not_before" => bits.push("not-before".to_string()),
            "sequence_ready" => bits.push("sequenced".to_string()),
            "external_trigger" => bits.push("trigger".to_string()),
            other => bits.push(other.to_string()),
        }
    }
    if row.work_order.repeat_count > 1 {
        bits.push(format!("repeat {}x", row.work_order.repeat_count));
    }
    bits.join(" + ")
}

#[derive(Clone)]
pub struct TaskViewDialog {
    project_id: String,
    snapshot: TaskViewSnapshot,
    /// The view's own live filter.
    filter: String,
    /// NOR/INS. Deliberately separate from the composer's mode.
    insert: bool,
    /// `x` is a destructive action, so the first press arms it and the
    /// second confirms. Any other key disarms.
    cancel_armed: bool,
}

impl TaskViewDialog {
    pub fn new(project_id: String) -> Self {
        Self {
            project_id: project_id.clone(),
            snapshot: TaskViewSnapshot {
                project_id,
                loading: true,
                ..TaskViewSnapshot::default()
            },
            filter: String::new(),
            insert: false,
            cancel_armed: false,
        }
    }

    pub fn set_snapshot(&mut self, snapshot: TaskViewSnapshot) {
        self.snapshot = snapshot;
    }

    /// Rows between the current selection and the next/previous section start.
    fn section_delta(&self, forward: bool) -> Option<isize> {
        let selected = self.snapshot.selected_id.as_deref()?;
        let mut ids: Vec<&str> = Vec::new();
        let mut starts: Vec<usize> = Vec::new();
        for (_, rows) in self.snapshot.sections.iter() {
            starts.push(ids.len());
            for row in rows {
                ids.push(row.id.as_str());
            }
        }
        let current = ids.iter().position(|id| *id == selected)?;
        if forward {
            let next = starts.into_iter().find(|start| *start > current)?;
            Some(next as isize - current as isize)
        } else {
            let previous = starts.into_iter().filter(|start| *start < current).max()?;
            Some(previous as isize - current as isize)
        }
    }

    /// The snapshot with the filter applied.
    ///
    /// Selection stays in the App-owned state; the filter is a reading aid, so
    /// an empty match is stated rather than silently showing every row.
    fn filtered_snapshot(&self) -> TaskViewSnapshot {
        let query = self.filter.trim();
        if query.is_empty() {
            return self.snapshot.clone();
        }
        let mut filtered = self.snapshot.clone();
        for (_, lines) in filtered.sections.iter_mut() {
            lines.retain(|line| {
                codegg::util::fuzzy::fuzzy_score(query, &line.title) > 0
                    || codegg::util::fuzzy::fuzzy_score(query, &line.detail) > 0
            });
        }
        filtered.sections.retain(|(_, lines)| !lines.is_empty());
        filtered
    }

    /// The hint follows the view's active mode and lists only a subset of
    /// the handled keys. In Normal mode, `Esc` closes and `q` is an alias;
    /// in Insert, `Esc` returns to Normal while retaining the filter. `↑`/`↓`
    /// also move, and a hosted column uses `Shift+Q` for exit.
    ///
    /// Bare uppercase `H`/`J`/`K`/`L` are panel directions claimed by
    /// `insert_panel_direction_bindings` before this widget is consulted
    /// (with SHIFT and NONE, because terminals encode shifted letters
    /// differently). `Home`/`End`/`PageUp`/`PageDown` are panel-safe; the
    /// footer stays short rather than listing every key.
    fn hint_line(&self) -> HintLine {
        let mut hint = HintLine::new();
        if self.insert {
            hint.push("type", "filter")
                .push("Esc", "NOR")
                .push("^U", "clear");
            return hint;
        }
        hint.push("j/k", "move")
            .push("h/l", "section")
            .push("enter", "open")
            .push("i", "filter")
            .push("d", "detail")
            .push("r", "refresh")
            .push("x", "cancel")
            .push("u", "resume");
        hint
    }
}

impl Component for TaskViewDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        if self.insert {
            crate::components::component::DialogEscDisposition::PreserveInsert
        } else {
            crate::components::component::DialogEscDisposition::CloseInNormal
        }
    }

    /// A plain viewer box: no composer, no live filter, no mode of its own,
    /// so the panel host may resolve `Shift+←/→/↑/↓` as the docking gesture
    /// before this dialog sees the key.
    fn docks_as_viewer(&self) -> bool {
        // The view has its own filter and NOR/INS mode now, so the host
        // must not resolve Shift gestures for it.
        false
    }
    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        // `x` is destructive: the first press arms it, the next confirms, and
        // any other key disarms. No modal is stacked over the view.
        let armed = self.cancel_armed;
        self.cancel_armed = false;
        if self.insert {
            return match key.code {
                KeyCode::Esc => {
                    self.insert = false;
                    None
                }
                KeyCode::Char('u') if key.modifiers == crossterm::event::KeyModifiers::CONTROL => {
                    self.filter.clear();
                    None
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                    None
                }
                KeyCode::Up => Some(TuiMsg::TaskViewMove { delta: -1 }),
                KeyCode::Down => Some(TuiMsg::TaskViewMove { delta: 1 }),
                KeyCode::Enter => Some(TuiMsg::TaskViewOpen),
                KeyCode::Char(ch)
                    if key.modifiers.is_empty()
                        || key.modifiers == crossterm::event::KeyModifiers::SHIFT =>
                {
                    if self.filter.chars().count() < 128 {
                        self.filter.push(ch);
                    }
                    None
                }
                _ => None,
            };
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Some(TuiMsg::CloseDialog),
            KeyCode::Char('i') => {
                self.insert = true;
                None
            }
            KeyCode::Up | KeyCode::Char('k') => Some(TuiMsg::TaskViewMove { delta: -1 }),
            KeyCode::Down | KeyCode::Char('j') => Some(TuiMsg::TaskViewMove { delta: 1 }),
            KeyCode::PageUp => Some(TuiMsg::TaskViewMove { delta: -10 }),
            KeyCode::PageDown => Some(TuiMsg::TaskViewMove { delta: 10 }),
            KeyCode::Home | KeyCode::Char('g') => Some(TuiMsg::TaskViewMove { delta: -10_000 }),
            KeyCode::End | KeyCode::Char('G') => Some(TuiMsg::TaskViewMove { delta: 10_000 }),
            // Shift+J/K reorder (focused move modifier; bare j/k navigate).
            KeyCode::Char('J') => Some(TuiMsg::TaskViewReorder { delta: 1 }),
            KeyCode::Char('K') => Some(TuiMsg::TaskViewReorder { delta: -1 }),
            // h/l move by section: one row at a time is j/k's job.
            KeyCode::Char('h') => Some(TuiMsg::TaskViewMove {
                delta: self.section_delta(false).unwrap_or(0),
            }),
            KeyCode::Char('l') => Some(TuiMsg::TaskViewMove {
                delta: self.section_delta(true).unwrap_or(0),
            }),
            KeyCode::Enter => Some(TuiMsg::TaskViewOpen),
            KeyCode::Char('r') => Some(TuiMsg::TaskViewRefresh),
            KeyCode::Char('d') => Some(TuiMsg::TaskViewDetail),
            KeyCode::Char('x') => {
                if armed {
                    Some(TuiMsg::TaskViewCancel)
                } else {
                    self.cancel_armed = true;
                    None
                }
            }
            KeyCode::Char('u') => Some(TuiMsg::TaskViewResume),
            // Trigger management (metadata only; no secret-read path).
            KeyCode::Char('t') => Some(TuiMsg::TaskTriggerSetup),
            KeyCode::Char('T') => Some(TuiMsg::TaskTriggerRotate),
            KeyCode::Char('X') => Some(TuiMsg::TaskTriggerRevoke),
            KeyCode::Char('e') => Some(TuiMsg::TaskTriggerRefresh),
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
        Some(self.hint_line())
    }

    /// The row list alone: no border, no title, no footer.
    ///
    /// The host has already painted a border, a ` ● Task View ` title and the
    /// `●` focus marker into this same rect, and `render_in_panel` is handed the
    /// full rect rather than the interior, so `render_view`'s own `Block` would
    /// overwrite all three and a focused column would render exactly like an
    /// unfocused one. The longest footer in the codebase goes with it: it named
    /// `J/K reorder` (a panel direction, so unreachable here) and `Esc close`
    /// (the host's), and it wrapped onto extra rows in a 40-column body. `area`
    /// is the host's full rect, so inset by its border first.
    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let snapshot = self.filtered_snapshot();
        render_view(
            frame,
            inner,
            theme,
            &self.project_id,
            &snapshot,
            SectionFrame::Hosted,
            &self.filter,
            self.insert,
            self.cancel_armed,
        );
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let snapshot = self.filtered_snapshot();
        render_view(
            frame,
            area,
            theme,
            &self.project_id,
            &snapshot,
            SectionFrame::Owned,
            &self.filter,
            self.insert,
            self.cancel_armed,
        );
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::TaskView
    }
}

// Nine distinct render inputs of this private painter; bundling them would not clarify it.
#[allow(clippy::too_many_arguments)]
fn render_view(
    frame: &mut Frame,
    area: Rect,
    theme: &Arc<Theme>,
    project_id: &str,
    snapshot: &TaskViewSnapshot,
    chrome: SectionFrame,
    filter: &str,
    insert: bool,
    cancel_armed: bool,
) {
    if area.height < 8 || area.width < 30 {
        return;
    }
    // Only the modal owns a box. A hosted column already has the host's border
    // and ` Project Tasks ` title in this same rect, so `block.inner` here would
    // inset a second time and the `Block` would repaint over the focus marker.
    let inner = match chrome {
        SectionFrame::Owned => Section::new("Project Tasks", theme)
            .focused(true)
            .draw(area, frame.buffer_mut()),
        SectionFrame::Hosted => area,
    };
    if inner.height == 0 || inner.width < 10 {
        return;
    }
    // Every row is measured against the interior it is painted into; hosted
    // content already arrives inset.
    let width = inner.width as usize;
    let _ = project_id;
    let mut lines = vec![Line::from(Span::styled(
        truncate(&snapshot.summary_line, width),
        Style::default().fg(theme.muted),
    ))];
    // The view's own mode and filter, so a typed filter is visible and
    // an empty match is never mistaken for an empty project.
    let mode = if insert { "INS" } else { "NOR" };
    let filter_line = if filter.is_empty() {
        format!(" {mode}  i filter")
    } else {
        format!(" {mode}  filter:{filter}")
    };
    lines.push(Line::from(Span::styled(
        truncate(&filter_line, width),
        Style::default().fg(if insert { theme.primary } else { theme.muted }),
    )));
    if filter.is_empty() {
        // nothing
    } else if snapshot.sections.is_empty() {
        lines.push(Line::from(Span::styled(
            " no task matches the filter",
            Style::default().fg(theme.muted),
        )));
    }
    if snapshot.loading {
        lines.push(Line::from(Span::raw("Loading tasks…")));
    }
    let detailed = width >= 60;
    for (section, rows) in &snapshot.sections {
        lines.push(Line::from(Span::styled(
            section.title(),
            Style::default()
                .fg(theme.secondary)
                .add_modifier(Modifier::BOLD),
        )));
        if rows.is_empty() {
            lines.push(Line::from(Span::styled(
                "  (none)",
                Style::default().fg(theme.muted),
            )));
            continue;
        }
        for row in rows {
            let selected = snapshot.selected_id.as_deref() == Some(row.id.as_str());
            let prefix = if selected { "▸ " } else { "  " };
            let mut spans = vec![Span::styled(
                prefix,
                Style::default()
                    .fg(if selected { theme.primary } else { theme.muted })
                    .add_modifier(Modifier::BOLD),
            )];
            spans.push(Span::styled(
                truncate(&row.title, width.saturating_sub(6)),
                Style::default().fg(if selected {
                    theme.foreground
                } else {
                    theme.muted
                }),
            ));
            if detailed {
                spans.push(Span::styled(
                    format!("  {}", truncate(&row.detail, 32)),
                    Style::default().fg(theme.muted),
                ));
            }
            lines.push(Line::from(spans));
            if let Some(attention) = row.attention.as_deref() {
                lines.push(Line::from(vec![
                    Span::raw("    "),
                    Span::styled(
                        truncate(&format!("! {attention}"), width.saturating_sub(4)),
                        Style::default().fg(theme.warning),
                    ),
                ]));
            }
            if let Some(trigger_label) = snapshot.trigger_labels.get(&row.id) {
                lines.push(Line::from(vec![
                    Span::raw("    "),
                    Span::styled(
                        truncate(trigger_label, width.saturating_sub(4)),
                        Style::default().fg(theme.secondary),
                    ),
                ]));
            }
        }
    }
    // The selected row's detail is always on screen, not a transient
    // box. This is the same projection's own fields; no new request.
    if let Some(selected) = snapshot.selected_id.as_deref() {
        if let Some(row) = snapshot
            .sections
            .iter()
            .flat_map(|(_, rows)| rows.iter())
            .find(|row| row.id == selected)
        {
            lines.push(Line::from(Span::styled(
                truncate(&format!("▸ {}  {}", row.title, row.detail), width),
                Style::default().fg(theme.foreground),
            )));
            if let Some(attention) = row.attention.as_deref() {
                lines.push(Line::from(Span::styled(
                    truncate(&format!("  ! {attention}"), width),
                    Style::default().fg(theme.warning),
                )));
            }
        }
    }
    if cancel_armed {
        lines.push(Line::from(Span::styled(
            truncate("press x again to cancel — any other key keeps it", width),
            Style::default().fg(theme.warning),
        )));
    }
    if let Some(error) = snapshot.error.as_deref() {
        lines.extend(wrapped_lines(
            &format!("Error: {error}"),
            inner.width,
            Style::default().fg(theme.error),
        ));
    }
    if let Some(notice) = snapshot.notice.as_deref() {
        lines.push(Line::from(Span::styled(
            truncate(notice, width),
            Style::default().fg(theme.warning),
        )));
    }
    // The footer is the modal's only: a column is told the verbs through
    // `keymap_hint`, and the panel host answers `J/K` and `Esc` first.
    if chrome == SectionFrame::Owned {
        lines.extend(footer_lines(
            "j/k move · J/K reorder · Enter open · d detail · r refresh · x cancel · u resume · t trigger setup · T rotate · X revoke · e trigger refresh · Esc close",
            inner.width,
            Style::default().fg(theme.muted),
        ));
    }
    let paragraph = Paragraph::new(lines).style(Style::default().fg(theme.foreground));
    frame.render_widget(paragraph, inner);
}

fn truncate(text: &str, width: usize) -> String {
    crate::wrap::ellipsize_to_width(text, width)
}

/// Pack a verb row by whole items, and let an exit key open the row it lands
/// on: a wrapped row that began `· T rotate` hid the way out.
fn footer_lines(text: &str, width: u16, style: Style) -> Vec<Line<'static>> {
    use crate::components::hint_line::HINT_SEPARATOR;
    use unicode_width::UnicodeWidthStr;
    let budget = usize::from(width);
    let mut rows: Vec<String> = Vec::new();
    let mut current = String::new();
    for part in text.split(HINT_SEPARATOR) {
        let starts_with_exit = part.starts_with("Esc");
        let candidate = if current.is_empty() {
            part.to_string()
        } else {
            format!("{current}{HINT_SEPARATOR}{part}")
        };
        let overflows = UnicodeWidthStr::width(candidate.as_str()) > budget;
        if !current.is_empty() && (overflows || starts_with_exit) {
            rows.push(std::mem::take(&mut current));
            current = part.to_string();
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        rows.push(current);
    }
    rows.into_iter()
        .map(|row| Line::from(Span::styled(row, style)))
        .collect()
}

fn wrapped_lines(text: &str, width: u16, style: Style) -> Vec<Line<'static>> {
    crate::wrap::wrap_to_strings(text, width)
        .into_iter()
        .map(|line| Line::from(Span::styled(line, style)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vim_keys_map_to_view_actions_without_collisions() {
        let mut dialog = TaskViewDialog::new("project-1".to_string());
        let key = |code: KeyCode| KeyEvent::new(code, crossterm::event::KeyModifiers::NONE);
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('j'))),
            Some(TuiMsg::TaskViewMove { delta: 1 })
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('k'))),
            Some(TuiMsg::TaskViewMove { delta: -1 })
        );
        // Reorder needs the Shift modifier convention, never bare j/k.
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('J'))),
            Some(TuiMsg::TaskViewReorder { delta: 1 })
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('K'))),
            Some(TuiMsg::TaskViewReorder { delta: -1 })
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::TaskViewOpen)
        );
        // Tab is consumed (None) — never leaks to composer toggle.
        assert_eq!(dialog.handle_key(key(KeyCode::Tab)), None);
        // Trigger management keys (metadata only, no secret-read).
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('t'))),
            Some(TuiMsg::TaskTriggerSetup)
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('T'))),
            Some(TuiMsg::TaskTriggerRotate)
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('X'))),
            Some(TuiMsg::TaskTriggerRevoke)
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('e'))),
            Some(TuiMsg::TaskTriggerRefresh)
        );
    }

    #[test]
    fn insert_escape_returns_to_normal_and_preserves_the_filter() {
        let mut dialog = TaskViewDialog::new("project-1".to_string());
        let key = |code: KeyCode| KeyEvent::new(code, crossterm::event::KeyModifiers::NONE);

        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('i'))),
            None,
            "i enters filter mode"
        );
        assert!(dialog.insert);
        assert_eq!(
            dialog.handle_key(key(KeyCode::Char('q'))),
            None,
            "q is filter text while in Insert"
        );
        assert_eq!(dialog.filter, "q");
        assert_eq!(dialog.handle_key(key(KeyCode::Esc)), None);
        assert!(!dialog.insert, "Insert Esc returns to Normal");
        assert_eq!(dialog.filter, "q", "Insert Esc retains the query");
        assert_eq!(
            dialog.dialog_esc_disposition(),
            crate::components::component::DialogEscDisposition::CloseInNormal
        );
        assert_eq!(
            dialog.handle_key(key(KeyCode::Esc)),
            Some(TuiMsg::CloseDialog),
            "Normal Esc closes without a clear-query step"
        );
    }

    #[test]
    fn snapshot_groups_attention_with_stable_labels() {
        use codegg::protocol::work_order::{WorkOrderDto, WorkOrderOccurrenceDto};
        let row = crate::app::state::TaskViewRow {
            work_order: WorkOrderDto {
                work_order_id: "wo-1".to_string(),
                revision: 1,
                project_id: "p".to_string(),
                creator_principal: "owner".to_string(),
                parent_session_id: None,
                parent_turn_id: None,
                parent_work_order_id: None,
                title: None,
                prompt: "fix the flaky test".to_string(),
                requested_model: None,
                requested_approval: None,
                requested_sandbox: None,
                workspace_policy: None,
                gates: Vec::new(),
                gate_join: None,
                repeat_count: 1,
                sequence_lane_id: None,
                state: "active".to_string(),
                created_at_ms: 0,
                updated_at_ms: 0,
                cancelled_at_ms: None,
            },
            occurrence: Some(WorkOrderOccurrenceDto {
                occurrence_id: "occ-1".to_string(),
                work_order_id: "wo-1".to_string(),
                project_id: "p".to_string(),
                occurrence_index: 0,
                state: "needs_attention".to_string(),
                gate_latches: Vec::new(),
                not_before_ms: None,
                next_check_at_ms: None,
                session_id: None,
                job_id: None,
                workspace_id: None,
                worktree_id: None,
                attention_code: Some("model_unavailable".to_string()),
                diagnostic: None,
                created_at_ms: 0,
                updated_at_ms: 0,
                claimed_at_ms: None,
                started_at_ms: None,
                terminal_at_ms: None,
            }),
        };
        let state = TaskViewState {
            project_id: Some("p".to_string()),
            rows: vec![row],
            ..TaskViewState::default()
        };
        let snapshot = TaskViewSnapshot::from_state(&state);
        let attention = snapshot
            .sections
            .iter()
            .find(|(s, _)| *s == TaskViewSection::Attention)
            .expect("attention section");
        assert_eq!(attention.1.len(), 1);
        assert_eq!(
            attention.1[0].attention.as_deref(),
            Some("model unavailable")
        );
    }

    fn render_to_text(dialog: &mut TaskViewDialog, width: u16, height: u16) -> String {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        let theme = Arc::new(Theme::default());
        terminal
            .draw(|frame| {
                dialog.render(frame, frame.area(), &theme);
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let mut text = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                text.push(buffer[(x, y)].symbol().chars().next().unwrap_or(' '));
            }
            text.push('\n');
        }
        text
    }

    #[test]
    fn view_renders_sections_across_terminal_sizes_without_panic() {
        let mut dialog = TaskViewDialog::new("project-1".to_string());
        dialog.set_snapshot(TaskViewSnapshot {
            project_id: "project-1".to_string(),
            sections: vec![
                (TaskViewSection::Running, Vec::new()),
                (
                    TaskViewSection::Waiting,
                    vec![TaskViewLine {
                        id: "wo-1".to_string(),
                        title: "fix the flaky test".to_string(),
                        detail: "wo-1 · immediate".to_string(),
                        attention: None,
                    }],
                ),
                (TaskViewSection::Attention, Vec::new()),
                (TaskViewSection::Recent, Vec::new()),
            ],
            selected_id: Some("wo-1".to_string()),
            summary_line: "1 active · 1 waiting · 0 attention · 0 lanes".to_string(),
            loading: false,
            error: None,
            notice: None,
            trigger_labels: std::collections::HashMap::new(),
        });
        let normal = render_to_text(&mut dialog, 80, 24);
        assert!(normal.contains("Project Tasks"));
        assert!(normal.contains("RUNNING"));
        assert!(normal.contains("FUTURE / WAITING"));
        assert!(normal.contains("fix the flaky test"));
        // Narrow terminals hide the detail column but keep titles and
        // section headers; tiny areas are a guarded no-op.
        let narrow = render_to_text(&mut dialog, 40, 20);
        assert!(narrow.contains("FUTURE / WAITING"));
        assert!(narrow.contains("fix the flaky test"));
        let _tiny = render_to_text(&mut dialog, 20, 5);
    }
}
