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
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use crate::app::state::worktree_picker::{WorktreePickerState, WorktreeRow};
use crate::app::{App, Dialog, TuiCommand, TuiMsg};
use crate::async_cmd::spawn_registered_tui_task;
use crate::components::dialogs::worktree_picker::WorktreePickerDialog;
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use std::path::Path;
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
    // `new` is a declared form, so it is recognised before any name is looked
    // up. The tree resolver matches a form's segment case-insensitively, so
    // this must agree with it rather than disagree on spelling: `/worktree NEW`
    // already resolved to this form and must not now be read as a worktree
    // name. Only the whole first token counts, so a worktree whose name merely
    // begins with `new` is still a name.
    let mut tokens = argument.splitn(2, char::is_whitespace);
    if tokens
        .next()
        .unwrap_or_default()
        .eq_ignore_ascii_case("new")
    {
        create(app, tokens.next().unwrap_or_default().trim());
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

/// Create a worktree and launch onto it.
///
/// `name` empty asks the daemon for its own generated branch: the frontend
/// mints nothing (D5), so there is one name generator and it is the daemon's.
/// The launch and the checkout are one request, so "create then switch" is
/// the launch landing on the checkout it asked for — and a refusal leaves no
/// worktree behind for the frontend to report as a half-success.
pub(crate) fn create(app: &mut App, name: &str) {
    // A second create while one is in flight would mint two worktrees for one
    // gesture. The evidence that a gesture is still running belongs to the
    // launch tracker, not to this box: `create` closes the box, so a marker
    // kept in the box's state is destroyed at exactly the moment it has to
    // hold. The tracker is armed by the launch and cleared by the launch's own
    // answer, whichever way that answer goes, so one answered create never
    // disables the next.
    if app.dialog_state.session_mutation_request.is_loading() {
        notice(
            app,
            "a session change is still in progress — wait for it, then create".to_string(),
        );
        return;
    }
    let name = Some(name.trim().to_string()).filter(|name| !name.is_empty());
    app.process_msg(TuiMsg::WorktreeCreate { name });
    if matches!(app.ui_state.dialog, Dialog::WorktreePicker) {
        app.close_dialog();
        app.dialog_state.worktree_picker = None;
    }
}

/// Arm, then perform, the removal of the selected worktree.
///
/// Two presses, because this is the one destructive verb in the box. The first
/// arms and changes nothing; the second sends the cleanup carrying the lease
/// generation the user actually saw, so a checkout that moved underneath them is
/// refused by the daemon rather than removed on a stale reading.
pub(crate) fn begin_delete(app: &mut App) {
    let Some(row) = app
        .dialog_state
        .worktree_picker
        .as_ref()
        .and_then(|picker| picker.selected_row())
        .cloned()
    else {
        notice(app, "no worktree is selected".to_string());
        return;
    };
    // The checkout this session is running in cannot be removed from under it.
    // The comparison is by **path**: a worktree records the workspace its launch
    // started *from*, so the ids never agree for the checkout the session stands
    // in (`live-receipts-2026-12-01.md`, finding F1). The daemon’s own checks are
    // the authority for everything else.
    let standing_on = app
        .active_workspace_root()
        .is_some_and(|active| same_checkout(&active, Path::new(&row.path)));
    if standing_on {
        notice(
            app,
            format!("cannot remove {}: this session is running in it", row.label),
        );
        return;
    }
    if !row.is_ready() {
        notice(
            app,
            format!(
                "{} is {} \u{2014} nothing was removed",
                row.label, row.state
            ),
        );
        return;
    }
    let armed = app
        .dialog_state
        .worktree_picker
        .as_ref()
        .and_then(|picker| picker.confirm_delete.clone());
    if armed.as_deref() != Some(row.worktree_id.as_str()) {
        if let Some(picker) = app.dialog_state.worktree_picker.as_mut() {
            picker.confirm_delete = Some(row.worktree_id.clone());
        }
        notice(
            app,
            format!(
                "press d again to remove {} ({}) \u{2014} Esc cancels",
                row.label, row.path
            ),
        );
        return;
    }
    send_cleanup(app, &row);
}

/// Whether two paths name the same checkout.
///
/// In the common case both sides are the same directory, but a daemon-recorded
/// checkout and a session's bound directory can differ in symlink form (`/tmp`
/// against `/private/tmp`). An unresolvable pair falls back to inequality: this
/// answer decides whether a removal is refused, and the daemon's own checks are
/// the authority the fallback hands the question to.
fn same_checkout(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (left.canonicalize(), right.canonicalize()),
            (Ok(left), Ok(right)) if left == right
        )
}

/// The cleanup request one row produces.
///
/// Factored out so the property that matters is assertable without a daemon: the
/// generation in the request is the generation the row reported, which is what
/// makes a checkout that moved underneath the confirmation a refusal rather than
/// a removal on a stale reading.
fn cleanup_request(row: &WorktreeRow) -> CoreRequest {
    CoreRequest::ManagedWorktreeCleanup {
        worktree_id: row.worktree_id.clone(),
        lease_generation: row.lease_generation,
    }
}

/// Send the cleanup and keep the box open until its answer lands.
fn send_cleanup(app: &mut App, row: &WorktreeRow) {
    let request_id = match app.dialog_state.worktree_picker.as_mut() {
        Some(picker) => picker.begin_cleanup(),
        None => return,
    };
    let request = cleanup_request(row);
    let label = row.label.clone();
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Workspace,
        "worktree_picker_cleanup",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::WorktreeCleanupFinished {
                    request_id,
                    label,
                    error: Some("no daemon connection".to_string()),
                });
            };
            let error = match core_client
                .request(codegg::core::new_request(
                    format!("worktree-cleanup-{request_id}"),
                    request,
                ))
                .await
            {
                Ok(CoreResponse::ManagedWorktreeCleaned { .. }) => None,
                Ok(CoreResponse::Error { code, message }) => Some(format!("{code}: {message}")),
                Ok(other) => Some(format!("unexpected response: {other:?}")),
                Err(error) => Some(error.to_string()),
            };
            Some(TuiCommand::WorktreeCleanupFinished {
                request_id,
                label,
                error,
            })
        },
    );
}

/// Apply one cleanup answer: the daemon’s refusal is shown verbatim, and a
/// successful removal is followed by a re-read rather than a local row removal,
/// so the box shows the store’s answer.
pub(crate) fn apply_cleanup(app: &mut App, request_id: u64, label: &str, error: Option<String>) {
    let applied = app
        .dialog_state
        .worktree_picker
        .as_mut()
        .is_some_and(|picker| picker.apply_cleanup(request_id));
    if !applied {
        return;
    }
    match error {
        Some(error) => notice(app, format!("could not remove {label}: {error}")),
        None => {
            // The re-read first, the outcome second: `begin_load` clears the
            // notice, so writing the confirmation before it would erase the
            // only line that says the removal happened.
            load(app);
            notice(app, format!("removed {label}"));
        }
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
    // The box paints its own notice line, but a refusal reached from the
    // composer has no box to paint into: `/worktree <unknown>` typed at the
    // prompt would otherwise record a notice nobody ever sees. The toast is
    // the surface that exists whether or not the box is open, so a refusal is
    // never silently swallowed.
    if matches!(app.ui_state.dialog, Dialog::WorktreePicker) {
        if let Some(picker) = app.dialog_state.worktree_picker.as_mut() {
            picker.notice = Some(message);
            return;
        }
    }
    app.messages_state.toasts.error(&message);
}

/// The box's keys.
pub(crate) fn handle_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Esc => {
            // An armed deletion is the first thing `Esc` cancels: closing the
            // box while a confirmation is standing would leave the next `d`
            // reading as a first press on a row the user is no longer looking at.
            let armed = app
                .dialog_state
                .worktree_picker
                .as_mut()
                .is_some_and(|picker| picker.confirm_delete.take().is_some());
            if armed {
                notice(app, "removal cancelled".to_string());
                return;
            }
            app.close_dialog();
            app.dialog_state.worktree_picker = None;
        }
        // Creation was not reachable from the box until it worked end to end;
        // an affordance that does nothing is the defect this line removes.
        KeyCode::Char('n') => create(app, ""),
        // M006: removal. One press arms and names the target, the second one
        // sends; a single keypress never destroys a checkout.
        KeyCode::Char('d') => begin_delete(app),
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
    // The edge, its title and the verb row all come from the one frame
    // producer. A modal is the focused surface, so its edge is
    // `theme.primary` — the hand-rolled `Block` here painted
    // `theme.border`, the colour of an *inactive* panel — and the verbs
    // sit on the bottom border instead of costing a body row.
    let hint = footer_hint(picker, usize::from(area.width.saturating_sub(4)));
    let inner = Section::new("Worktrees", &theme)
        .focused(true)
        .hint(&hint)
        .draw(area, frame.buffer_mut());
    if inner.height < 2 || inner.width == 0 {
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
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
}

/// The one row this box advertises, on its bottom edge.
///
/// An armed removal outranks the notice — the line the user needs while the
/// confirmation is standing is the one that says what the next `d` will do —
/// and a notice outranks the standing verbs. Only the standing form is a verb
/// row, so only it is declared through `HintLine`; the other two are messages
/// about a state the user is in, not a keymap.
fn footer_hint(picker: &WorktreePickerState, budget: usize) -> String {
    if picker.confirm_delete.is_some() {
        return "press d again to remove this worktree · Esc cancels".to_string();
    }
    if let Some(notice) = picker.notice.as_deref() {
        return notice.to_string();
    }
    // `Esc` is the required item, so a narrow box loses `d remove` before it
    // loses the key that leaves. The movement verb is the vocabulary's `move`,
    // not `navigate`: at the default 60% width the edge offers 56 columns, and
    // the longer spelling pushed `d remove` off it.
    let mut hint = HintLine::new();
    hint.push_required("Esc", "close")
        .push("j/k", "move")
        .push("Enter", "switch")
        .push("n", "new")
        .push("d", "remove");
    hint.render(budget)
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
            // Not the checkout `App::new_for_testing` stands on, so a row is
            // removable unless a test moves it there.
            lease_generation: 3,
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

    /// An unknown name is a typed refusal that dispatches nothing: the picker
    /// never guesses at a row the daemon did not report. It is refused at the
    /// prompt, where no box is open, so the refusal has to reach a surface that
    /// exists without the box.
    #[tokio::test]
    async fn an_unknown_name_is_a_notice_and_launches_nothing() {
        let (mut app, mut rx) = app_with_channel();
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        dispatch(&mut app, "nope");
        assert!(
            app.messages_state
                .toasts
                .iter()
                .any(|toast| toast.message.contains("no worktree named nope")),
            "the refusal must name the value on a surface the prompt can reach"
        );
        assert!(
            !app.ui_state.dialog.is_open(),
            "a refusal must not open the box as a side effect"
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
        // The box is what `Enter` belongs to, so the fixture opens it. It is
        // pushed directly rather than through `dispatch("")`, whose read would
        // put a command in the channel the assertions below read from.
        app.push_dialog(
            Dialog::WorktreePicker,
            Box::new(WorktreePickerDialog::new(Arc::clone(&app.ui_state.theme))),
        );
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
    /// `/worktree new` asks the daemon for its own generated branch: the
    /// frontend mints no name (D5), so there is exactly one generator.
    #[tokio::test]
    async fn new_creates_with_the_daemons_generated_name() {
        let (mut app, mut rx) = app_with_channel();
        dispatch(&mut app, "new");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch {
                    placement: SessionLaunchPlacementDto::NewManagedCheckout {
                        base_ref: None,
                        target_branch: None
                    },
                    ..
                })
            ),
            "a generated name is the daemon's to mint"
        );
    }

    /// `/worktree new <name>` asks for the branch the user typed.
    #[tokio::test]
    async fn new_with_a_name_asks_for_that_branch() {
        let (mut app, mut rx) = app_with_channel();
        dispatch(&mut app, "new  release/2 ");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch { placement: SessionLaunchPlacementDto::NewManagedCheckout { base_ref: None, target_branch: Some(branch) }, .. })
                if branch == "release/2"
            ),
            "the typed name reaches the daemon, which stays the authority on it"
        );
    }

    /// A second create while the first one's launch is still in flight is
    /// refused, rather than minting two worktrees for one gesture — and the
    /// refusal is on a surface that exists when the box does not.
    #[tokio::test]
    async fn a_second_create_while_one_is_in_flight_is_refused() {
        let (mut app, mut rx) = app_with_channel();
        app.dialog_state.session_mutation_request.begin();
        dispatch(&mut app, "new second");
        assert!(
            rx.try_recv().is_err(),
            "the second create must not reach the daemon"
        );
        assert!(
            app.messages_state
                .toasts
                .iter()
                .any(|toast| toast.message.contains("still in progress")),
            "the refusal must say why on a surface the composer can reach"
        );
    }

    /// The regression this milestone found: a create marker that only a list
    /// answer cleared refused every create after the first, because the
    /// composer path never asks for a list. The launch's own answer must be the
    /// thing that frees the next create.
    #[tokio::test]
    async fn a_create_after_the_launch_answered_is_not_refused() {
        let (mut app, mut rx) = app_with_channel();
        // The dispatch loop arms the tracker when it runs the command, then the
        // daemon's answer clears it; both steps are simulated, in that order.
        let request_id = app.dialog_state.session_mutation_request.begin();
        dispatch(&mut app, "new blocked");
        assert!(rx.try_recv().is_err(), "the in-flight create is refused");
        crate::commands::sessions::apply_session_mutation_finished(
            &mut app,
            request_id,
            crate::app::SessionMutationOp::Launch,
            Vec::new(),
            String::new(),
            false,
            None,
        );
        dispatch(&mut app, "new");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch {
                    placement: SessionLaunchPlacementDto::NewManagedCheckout {
                        target_branch: None,
                        ..
                    },
                    ..
                })
            ),
            "one answered launch must not disable the next create"
        );
    }

    /// The tree resolver matches a form's segment case-insensitively, so the
    /// dispatcher must not read `/worktree NEW` as a worktree name.
    #[tokio::test]
    async fn the_new_form_is_matched_the_way_the_resolver_matched_it() {
        let (mut app, mut rx) = app_with_channel();
        dispatch(&mut app, "NEW");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch {
                    placement: SessionLaunchPlacementDto::NewManagedCheckout {
                        target_branch: None,
                        ..
                    },
                    ..
                })
            ),
            "the resolver lowercases the segment, so the dispatcher must too"
        );
    }

    /// `new` is a subcommand, not a prefix rule: a worktree whose name merely
    /// begins with it is still a name, and selecting it switches rather than
    /// creating.
    #[tokio::test]
    async fn a_name_that_merely_starts_with_new_is_not_a_create() {
        let (mut app, mut rx) = app_with_channel();
        seed(&mut app, vec![row("wt-n", "new-feature", "ready")]);
        dispatch(&mut app, "new-feature");
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch { placement: SessionLaunchPlacementDto::ExistingManagedWorktree { worktree_id }, .. })
                if worktree_id == "wt-n"
            ),
            "a name beginning with `new` must switch, not create"
        );
    }

    /// The cleanup carries the generation the row reported, which is what makes
    /// a checkout that moved underneath the confirmation a refusal.
    #[test]
    fn the_cleanup_carries_the_generation_the_row_reported() {
        let mut seeded = row("wt-a", "feature-x", "ready");
        seeded.lease_generation = 7;
        match cleanup_request(&seeded) {
            CoreRequest::ManagedWorktreeCleanup {
                worktree_id,
                lease_generation,
            } => {
                assert_eq!(worktree_id, "wt-a");
                assert_eq!(
                    lease_generation, 7,
                    "the observed generation, not a fresh one"
                );
            }
            other => panic!("expected a cleanup, got {other:?}"),
        }
    }

    /// One press arms and names the target. It removes nothing: destruction
    /// takes two deliberate presses.
    #[tokio::test]
    async fn the_first_delete_press_arms_and_removes_nothing() {
        let (mut app, mut rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        handle_key(&mut app, key(KeyCode::Char('d')));
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert_eq!(picker.confirm_delete.as_deref(), Some("wt-a"));
        assert_eq!(picker.cleanup_request, None, "nothing was sent");
        assert!(
            picker
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("press d again to remove feature-x")),
            "the arm must name what the next press removes"
        );
        assert!(
            !matches!(
                rx.try_recv(),
                Ok(TuiCommand::WorktreeCleanupFinished { .. })
            ),
            "a first press must not send a cleanup"
        );
    }

    /// The second press sends and disarms, so a third press arms again rather
    /// than removing something else.
    #[tokio::test]
    async fn the_second_delete_press_sends_and_disarms() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        handle_key(&mut app, key(KeyCode::Char('d')));
        handle_key(&mut app, key(KeyCode::Char('d')));
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert!(
            picker.cleanup_request.is_some(),
            "the second press is the one that sends"
        );
        assert_eq!(picker.confirm_delete, None, "the arm is spent, not kept");
    }

    /// The checkout this session runs in is refused, and nothing is sent.
    #[tokio::test]
    async fn the_checkout_this_session_stands_on_is_refused() {
        let (mut app, mut rx) = app_with_channel();
        dispatch(&mut app, "");
        let root = app
            .active_workspace_root()
            .expect("the test app stands on a checkout")
            .display()
            .to_string();
        let mut here = row("wt-a", "feature-x", "ready");
        here.path = root;
        seed(&mut app, vec![here]);
        handle_key(&mut app, key(KeyCode::Char('d')));
        handle_key(&mut app, key(KeyCode::Char('d')));
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert_eq!(picker.confirm_delete, None, "it is never even armed");
        assert_eq!(picker.cleanup_request, None, "and nothing is sent");
        assert!(
            picker
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("this session is running in it")),
            "the refusal must say why"
        );
        assert!(
            !matches!(
                rx.try_recv(),
                Ok(TuiCommand::WorktreeCleanupFinished { .. })
            ),
            "a standing-on refusal dispatches no cleanup"
        );
    }

    /// A row the daemon is not calling ready is refused in words, like a
    /// launch onto one.
    #[tokio::test]
    async fn an_unready_row_is_refused_rather_than_removed() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "removing")]);
        handle_key(&mut app, key(KeyCode::Char('d')));
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert_eq!(picker.confirm_delete, None);
        assert!(
            picker.notice.as_deref().is_some_and(
                |notice| notice.contains("removing") && notice.contains("nothing was removed")
            ),
            "the refusal names the state and says nothing happened"
        );
    }

    /// `Esc` while armed cancels and leaves the box open, so the confirmation is
    /// not dismissed by the same key that leaves the box.
    #[tokio::test]
    async fn escape_cancels_an_armed_removal_and_keeps_the_box() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        handle_key(&mut app, key(KeyCode::Char('d')));
        handle_key(&mut app, key(KeyCode::Esc));
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert_eq!(picker.confirm_delete, None, "the arm is cancelled");
        assert_eq!(picker.cleanup_request, None, "and nothing was sent");
        assert!(
            app.ui_state.dialog.is_open(),
            "cancelling a confirmation is not closing the box"
        );
    }

    /// The daemon's refusal is shown in its own words and the row stays: a
    /// refusal that quietly removed the row would report a deletion that did not
    /// happen.
    #[tokio::test]
    async fn a_refused_removal_keeps_the_row_and_shows_the_daemons_words() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        let request_id = app
            .dialog_state
            .worktree_picker
            .as_mut()
            .expect("the box")
            .begin_cleanup();
        apply_cleanup(
            &mut app,
            request_id,
            "feature-x",
            Some("stale_generation: expected 3, actual 4".to_string()),
        );
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert_eq!(picker.rows.len(), 1, "the row is still there");
        assert!(
            picker
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("stale_generation")),
            "the daemon's own wording is what the operator needs"
        );
    }

    /// A successful removal re-reads the list rather than removing the row
    /// locally, so the box shows the store's answer.
    #[tokio::test]
    async fn a_successful_removal_starts_a_re_read() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        let before = app
            .dialog_state
            .worktree_picker
            .as_ref()
            .expect("the box")
            .request_id;
        let request_id = app
            .dialog_state
            .worktree_picker
            .as_mut()
            .expect("the box")
            .begin_cleanup();
        apply_cleanup(&mut app, request_id, "feature-x", None);
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert_ne!(
            picker.request_id, before,
            "the answer is a fresh read, not the one the row came from"
        );
        assert!(picker.loading, "the re-read is in flight");
        assert!(
            picker
                .notice
                .as_deref()
                .is_some_and(|notice| notice.contains("removed feature-x")),
            "the operator is told what happened"
        );
    }

    /// An answer for a cleanup the box has moved past is dropped.
    #[tokio::test]
    async fn a_stale_cleanup_answer_is_dropped() {
        let (mut app, _rx) = app_with_channel();
        dispatch(&mut app, "");
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        let request_id = app
            .dialog_state
            .worktree_picker
            .as_mut()
            .expect("the box")
            .begin_cleanup();
        apply_cleanup(&mut app, request_id + 1, "feature-x", None);
        let picker = app.dialog_state.worktree_picker.as_ref().expect("the box");
        assert!(
            picker.notice.is_none(),
            "a superseded answer must not repaint the box"
        );
        assert!(
            picker.cleanup_request.is_some(),
            "nor clear the live request"
        );
    }
    /// The edge is the focus policy's, not a hand-rolled `theme.border`.
    ///
    /// This box painted its own `Block` with the colour of an *inactive*
    /// panel and a literal `" Worktrees "` title, so a modal that owns the
    /// keyboard looked exactly like a column that does not. `Section` resolves
    /// `focused(true)` to `theme.primary`; the two colours are distinct in
    /// every bundled theme, and this test reads the cell the edge is painted
    /// in rather than trusting the constructor.
    #[test]
    fn the_picker_edge_is_the_focused_primary_colour() {
        let (mut app, _rx) = app_with_channel();
        seed(&mut app, vec![row("wt-a", "feature-x", "ready")]);
        let theme = Arc::clone(&app.ui_state.theme);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).expect("terminal");
        terminal
            .draw(|frame| render(&mut app, frame, frame.area()))
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        assert_eq!(
            buffer[(0u16, 0u16)].fg,
            theme.primary,
            "a modal's edge is the focused colour, got {:?}",
            buffer[(0u16, 0u16)].symbol()
        );
        assert_ne!(
            buffer[(0u16, 0u16)].fg,
            theme.border,
            "the picker must not paint the inactive panel border"
        );

        // And the verbs are on the bottom edge, not on a body row.
        let row = |y: u16| -> String {
            (0..60u16)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect()
        };
        let bottom = row(19);
        // The same budget the frame uses: the full edge minus its two
        // border cells and the two spaces the title is padded with.
        let hint = footer_hint(
            app.dialog_state.worktree_picker.as_ref().expect("the box"),
            usize::from(60u16 - 4),
        );
        assert!(
            bottom.contains(&hint),
            "the verbs must be painted on the bottom edge: {bottom:?}"
        );
        let body: Vec<String> = (1..19).map(row).collect();
        assert!(
            !body.iter().any(|line| line.contains(&hint)),
            "the same verbs must not also be a body row: {body:?}"
        );
    }

    /// The box's `n` reaches the same creation path the command does.
    #[tokio::test]
    async fn the_box_create_key_reaches_the_same_path() {
        let (mut app, mut rx) = app_with_channel();
        dispatch(&mut app, "");
        handle_key(&mut app, key(KeyCode::Char('n')));
        assert!(
            matches!(
                rx.try_recv(),
                Ok(TuiCommand::SessionLaunch {
                    placement: SessionLaunchPlacementDto::NewManagedCheckout {
                        target_branch: None,
                        ..
                    },
                    ..
                })
            ),
            "n is the same creation path as /worktree new"
        );
    }
}
