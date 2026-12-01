//! `/worktree` — the current project's worktrees, for switching.
//!
//! The command is a worktree manager and nothing else. It never paints the
//! project surface: bare `/worktree` opens its own box, `/worktree <name>`
//! switches, and `/projects` is how the project surface is reached.
//!
//! Three rules hold the shape together:
//!
//! - **The rows are the daemon's.** They are one `ManagedWorktreeList` answer.
//!   There is no cache, no second list and no frontend-owned copy.
//! - **The project is the daemon's.** It comes from the session binding
//!   through `active_workspace_id`, never from a path this module walks.
//! - **Switching is a launch.** It reuses the frontend-initiated launch the
//!   session tree already uses, so the launch path's own admission stays the
//!   only authority. The picker grants nothing.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::state::worktree_picker::{WorktreePickerState, WorktreeRow};
use crate::app::{App, Dialog, TuiCommand, TuiMsg};
use crate::async_cmd::spawn_registered_tui_task;
use crate::components::dialogs::worktree_picker::WorktreePickerDialog;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use std::sync::Arc;

/// The most rows the box will ever paint, mirroring the daemon's own list
/// bound rather than inventing one. The daemon refuses an over-bound answer;
/// this only keeps the paint loop finite if that ever changes.
const MAX_PICKER_ROWS: usize = 256;

/// `/worktree` and `/worktree <name>`.
pub(crate) fn dispatch(app: &mut App, argument: &str) {
    let argument = argument.trim();
    if argument.is_empty() {
        open(app);
        return;
    }
    // A name typed before the list exists must not be refused on the
    // frontend's ignorance: the answer that is already in flight resolves it.
    let known = app
        .dialog_state
        .worktree_picker
        .as_ref()
        .and_then(|picker| picker.find(argument))
        .map(|row| row.worktree_id.clone());
    if let Some(worktree_id) = known {
        switch(app, &worktree_id);
        return;
    }
    let picker = app.dialog_state.worktree_picker.as_ref();
    // A read already in flight resolves the name when it lands.
    if picker.is_some_and(|picker| picker.loading) {
        if let Some(picker) = app.dialog_state.worktree_picker.as_mut() {
            picker.pending_selector = Some(argument.to_string());
        }
        return;
    }
    // A list the daemon has already answered is the whole of what this
    // frontend knows, so a name outside it is refused now rather than after
    // a pointless second read.
    if picker.is_some_and(|picker| picker.request_id.is_some()) {
        notice(
            app,
            format!("no worktree named {argument} in this project (/worktree lists them)"),
        );
        return;
    }
    // Nothing has been read, so remember the name and read. The answer either
    // switches or refuses, in one place.
    let mut state = app.dialog_state.worktree_picker.take().unwrap_or_default();
    state.pending_selector = Some(argument.to_string());
    app.dialog_state.worktree_picker = Some(state);
    load(app);
}

/// Open the box on the current project's worktrees.
pub(crate) fn open(app: &mut App) {
    if app.dialog_state.worktree_picker.is_none() {
        app.dialog_state.worktree_picker = Some(WorktreePickerState::default());
    }
    app.push_dialog(
        Dialog::WorktreePicker,
        Box::new(WorktreePickerDialog::new(Arc::clone(&app.ui_state.theme))),
    );
    load(app);
}

/// Read the source's values when the composer reaches the level that needs
/// them, without opening the box.
///
/// `/worktree ` shows the rows before any box exists, so the read cannot be
/// the box's opening move alone. One read serves both renderings: the rows
/// this produces are the rows the box lists.
pub(crate) fn ensure_source_rows(app: &mut App) {
    if !app.slash_level_declares_argument_source() {
        return;
    }
    let needs_read = app
        .dialog_state
        .worktree_picker
        .as_ref()
        .is_none_or(|picker| picker.request_id.is_none() && !picker.loading);
    if !needs_read {
        return;
    }
    if app.dialog_state.worktree_picker.is_none() {
        app.dialog_state.worktree_picker = Some(WorktreePickerState::default());
    }
    load(app);
}

/// Read the current project's worktrees. Reopening is a fresh read: no
/// selection survives a restart and nothing here is durable.
fn load(app: &mut App) {
    let workspace_id = app.active_workspace_id().map(str::to_string);
    let request_id = match app.dialog_state.worktree_picker.as_mut() {
        Some(picker) => picker.begin_load(workspace_id.clone()),
        None => return,
    };
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "worktree_picker_list",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::WorktreeRowsLoaded {
                    request_id,
                    rows: Vec::new(),
                    error: Some("no daemon connection".to_string()),
                });
            };
            let (rows, error) = match core_client
                .request(codegg::core::new_request(
                    format!("worktree-picker-{request_id}"),
                    CoreRequest::ManagedWorktreeList {
                        workspace_id,
                        repository_id: None,
                        run_id: None,
                        include_removed: false,
                    },
                ))
                .await
            {
                Ok(CoreResponse::ManagedWorktrees { worktrees }) => (worktrees, None),
                Ok(CoreResponse::Error { code, message }) => {
                    (Vec::new(), Some(format!("{code}: {message}")))
                }
                Ok(other) => (Vec::new(), Some(format!("unexpected response: {other:?}"))),
                Err(error) => (Vec::new(), Some(error.to_string())),
            };
            Some(TuiCommand::WorktreeRowsLoaded {
                request_id,
                rows,
                error,
            })
        },
    );
}

/// Apply one list answer, then resolve a name that was waiting for it.
pub(crate) fn apply_rows(
    app: &mut App,
    request_id: u64,
    rows: Vec<codegg::protocol::dto::ManagedWorktreeDto>,
    error: Option<String>,
) {
    let rows: Vec<WorktreeRow> = rows.iter().map(WorktreeRow::from_dto).collect();
    let Some(picker) = app.dialog_state.worktree_picker.as_mut() else {
        return;
    };
    if !picker.apply_answer(request_id, rows, error) {
        return;
    }
    let pending = picker.pending_selector.take();
    let Some(name) = pending else {
        return;
    };
    let resolved = picker.find(&name).map(|row| row.worktree_id.clone());
    match resolved {
        Some(worktree_id) => switch(app, &worktree_id),
        None => notice(
            app,
            format!("no worktree named {name} in this project (/worktree lists them)"),
        ),
    }
}

/// Launch a session onto one worktree.
fn switch(app: &mut App, worktree_id: &str) {
    if let Some(picker) = app.dialog_state.worktree_picker.as_mut() {
        picker.pending_selector = None;
    }
    app.process_msg(TuiMsg::LaunchSession {
        parent_session_id: None,
        worktree_id: Some(worktree_id.to_string()),
    });
    if matches!(app.ui_state.dialog, Dialog::WorktreePicker) {
        app.close_dialog();
        app.dialog_state.worktree_picker = None;
    }
}

/// A refusal the picker owns. Never a toast: the box is the surface the user is
/// looking at, and the worktree line's notices already live there.
fn notice(app: &mut App, message: String) {
    if let Some(picker) = app.dialog_state.worktree_picker.as_mut() {
        picker.notice = Some(message);
    }
}

/// The box's keys.
pub(crate) fn handle_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Esc => {
            app.close_dialog();
            app.dialog_state.worktree_picker = None;
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if let Some(picker) = app.dialog_state.worktree_picker.as_mut() {
                picker.select_up();
                picker.notice = None;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if let Some(picker) = app.dialog_state.worktree_picker.as_mut() {
                picker.select_down();
                picker.notice = None;
            }
        }
        KeyCode::Enter => {
            let selected = app
                .dialog_state
                .worktree_picker
                .as_ref()
                .and_then(|picker| picker.selected_row())
                .map(|row| (row.worktree_id.clone(), row.label.clone(), row.is_ready()));
            match selected {
                Some((worktree_id, _, true)) => switch(app, &worktree_id),
                // A row the daemon does not call `ready` is listed because the
                // daemon listed it, but it is not a launch target and pressing
                // Enter must say so rather than dispatch a refusal.
                Some((_, label, false)) => notice(
                    app,
                    format!("{label} is not ready; the daemon will not launch onto it"),
                ),
                None => notice(app, "no worktree to switch to".to_string()),
            }
        }
        _ => {}
    }
}

/// Paint the box. The App owns the rows, so the App paints them — the marker
/// component on the focus manager only keeps modal routing honest.
pub(crate) fn render(app: &mut App, frame: &mut Frame, area: Rect) {
    let theme = Arc::clone(&app.ui_state.theme);
    let Some(picker) = app.dialog_state.worktree_picker.as_ref() else {
        return;
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .title(" Worktrees ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width == 0 {
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let header = Paragraph::new(Span::styled(
        format!(" {} worktrees ", picker.rows.len()),
        Style::default().fg(theme.muted),
    ));
    frame.render_widget(header, chunks[0]);

    let mut lines: Vec<Line> = Vec::new();
    if let Some(error) = picker.error.as_deref() {
        lines.push(Line::from(Span::styled(
            format!("could not read this project's worktrees: {error}"),
            Style::default().fg(theme.error),
        )));
    } else if picker.loading && picker.rows.is_empty() {
        lines.push(Line::from(Span::styled(
            "reading worktrees…",
            Style::default().fg(theme.muted),
        )));
    } else if picker.rows.is_empty() {
        lines.push(Line::from(Span::styled(
            "this project has no managed worktrees yet",
            Style::default().fg(theme.muted),
        )));
    }
    for (index, row) in picker.rows.iter().take(MAX_PICKER_ROWS).enumerate() {
        let selected = index == picker.selected;
        let style = if selected {
            Style::default()
                .fg(theme.selection_text)
                .bg(theme.selection)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.foreground)
        };
        let marker = if selected { "▸ " } else { "  " };
        let readiness = if row.is_ready() {
            row.health.as_str()
        } else {
            row.state.as_str()
        };
        lines.push(Line::from(vec![
            Span::styled(marker.to_string(), Style::default().fg(theme.muted)),
            Span::styled(row.label.clone(), style),
            Span::styled(
                format!("  {readiness}  {}", row.path),
                Style::default().fg(theme.muted),
            ),
        ]));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), chunks[1]);

    let footer = match picker.notice.as_deref() {
        Some(notice) => Span::styled(notice.to_string(), Style::default().fg(theme.error)),
        None => Span::styled(
            "j/k navigate · Enter switch · Esc close",
            Style::default().fg(theme.muted),
        ),
    };
    frame.render_widget(Paragraph::new(footer), chunks[2]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::protocol::core::SessionLaunchPlacementDto;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use tokio::sync::mpsc;

    fn app_with_channel() -> (App, mpsc::Receiver<TuiCommand>) {
        let mut app = App::new_for_testing("/tmp/project".to_string());
        let (tx, rx) = mpsc::channel(32);
        app.tui_cmd_tx = Some(tx);
        if let Some(tab) = app.active_tab_mut() {
            tab.project_id = Some("project-1".to_string());
            tab.workspace_id = Some("ws-1".to_string());
        }
        (app, rx)
    }

    fn row(id: &str, label: &str, state: &str) -> WorktreeRow {
        WorktreeRow {
            worktree_id: id.to_string(),
            label: label.to_string(),
            path: format!("/checkouts/{label}"),
            state: state.to_string(),
            health: "healthy".to_string(),
        }
    }

    fn seed(app: &mut App, rows: Vec<WorktreeRow>) {
        let mut state = WorktreePickerState::default();
        let request_id = state.begin_load(Some("ws-1".to_string()));
        assert!(state.apply_answer(request_id, rows, None));
        app.dialog_state.worktree_picker = Some(state);
    }

    fn dto(id: &str, branch: &str) -> codegg::protocol::dto::ManagedWorktreeDto {
        codegg::protocol::dto::ManagedWorktreeDto {
            worktree_id: id.to_string(),
            project_id: "project-1".to_string(),
            repository_id: "repo-1".to_string(),
            workspace_id: "ws-1".to_string(),
            node_id: None,
            repository_root: "/repo".to_string(),
            path: format!("/checkouts/{branch}"),
            branch: Some(branch.to_string()),
            base_commit: "abc".to_string(),
            managed: true,
            state: "ready".to_string(),
            health: "healthy".to_string(),
            lease_generation: 0,
            owner_run_id: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// The deep link is gone, asserted as an *absence*: bare `/worktree` puts
    /// its own box on the modal stack and leaves the project surface closed.
    /// A regression can only be caught by checking that the dashboard is not
    /// there, because the picker opening is what a passing case looks like.
    #[tokio::test]
    async fn bare_worktree_opens_its_box_and_never_the_project_surface() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        assert_eq!(app.ui_state.dialog, Dialog::WorktreePicker);
        assert!(
            app.dialog_state.workspace_dashboard.is_none(),
            "/worktree must not open the project dashboard"
        );
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::WorktreePicker
        );
    }

    /// A name that resolves switches by launching onto that worktree, through
    /// the same `SessionLaunch` the session tree uses.
    #[tokio::test]
    async fn a_known_name_launches_onto_that_worktree() {
        let (mut app, mut rx) = app_with_channel();
        seed(
            &mut app,
            vec![
                row("wt-a", "feature-x", "ready"),
                row("wt-b", "main", "ready"),
            ],
        );
        dispatch(&mut app, " FEATURE-X ");
        match rx.try_recv().expect("a launch was queued") {
            TuiCommand::SessionLaunch {
                project_id,
                placement,
                parent_session_id,
                ..
            } => {
                assert_eq!(project_id, "project-1");
                assert_eq!(parent_session_id, None);
                assert_eq!(
                    placement,
                    SessionLaunchPlacementDto::ExistingManagedWorktree {
                        worktree_id: "wt-a".to_string()
                    }
                );
            }
            other => panic!("expected a session launch, got {other:?}"),
        }
    }

    /// An unknown name is a typed notice that dispatches nothing: the picker
    /// never guesses at a row the daemon did not report.
    #[tokio::test]
    async fn an_unknown_name_is_a_notice_and_launches_nothing() {
        let (mut app, mut rx) = app_with_channel();
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        dispatch(&mut app, "nope");
        assert!(
            app.dialog_state
                .worktree_picker
                .as_ref()
                .and_then(|picker| picker.notice.clone())
                .is_some_and(|notice| notice.contains("no worktree named nope")),
            "the refusal must name the value"
        );
        assert!(
            rx.try_recv().is_err(),
            "an unknown name must dispatch no launch"
        );
    }

    /// `Esc` closes the box and drops the rows, so reopening is a fresh read
    /// rather than a stale list.
    #[tokio::test]
    async fn escape_closes_the_box_and_drops_the_rows() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(!app.ui_state.dialog.is_open());
        assert!(app.dialog_state.worktree_picker.is_none());
    }

    /// `Enter` launches only onto a row the daemon calls ready; any other row
    /// is listed and is refused in words rather than by a launch the daemon
    /// would have to reject.
    #[tokio::test]
    async fn enter_launches_a_ready_row_and_refuses_an_unready_one() {
        let (mut app, mut rx) = app_with_channel();
        seed(
            &mut app,
            vec![
                row("wt-a", "feature-x", "removing"),
                row("wt-b", "main", "ready"),
            ],
        );
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(
            rx.try_recv().is_err(),
            "an unready row must not be launched onto"
        );
        assert!(
            app.dialog_state
                .worktree_picker
                .as_ref()
                .and_then(|picker| picker.notice.clone())
                .is_some_and(|notice| notice.contains("not ready")),
            "the refusal must say why"
        );

        handle_key(&mut app, key(KeyCode::Char('j')));
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch { placement: SessionLaunchPlacementDto::ExistingManagedWorktree { worktree_id }, .. })
                if worktree_id == "wt-b"
            ),
            "the ready row under the cursor is the launch target"
        );
    }

    /// A name typed before the list was read is resolved by the answer, so a
    /// cold `/worktree <name>` works instead of refusing a name the daemon was
    /// about to report.
    #[tokio::test]
    async fn a_name_typed_before_the_answer_is_resolved_by_it() {
        let (mut app, mut rx) = app_with_channel();
        let mut state = WorktreePickerState::default();
        let request_id = state.begin_load(Some("ws-1".to_string()));
        state.pending_selector = Some("feature-x".to_string());
        app.dialog_state.worktree_picker = Some(state);
        apply_rows(&mut app, request_id, vec![dto("wt-a", "feature-x")], None);
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch { placement: SessionLaunchPlacementDto::ExistingManagedWorktree { worktree_id }, .. })
                if worktree_id == "wt-a"
            ),
            "the pending name must launch once its row arrives"
        );
        assert!(
            app.dialog_state
                .worktree_picker
                .as_ref()
                .is_some_and(|picker| picker.pending_selector.is_none()),
            "the pending name is consumed exactly once"
        );
    }
}
