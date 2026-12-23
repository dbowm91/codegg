//! Side-panel switching and key routing.
//!
//! The only place that decides which project a panel binds to and when it may
//! take focus, so panels never resolve identity themselves. Chat binds to the
//! Workspace dashboard's selected row when open, otherwise the active tab's
//! explicit project id (see `architecture/tui.md`; never the process cwd).

use crossterm::event::KeyEvent;
use std::sync::Arc;

use crate::app::state::chat::ChatState;
use crate::app::App;
use crate::commands::close_command_mode;
use crate::input::{InputAction, InputMode};
use crate::panels::hosted::PlaceholderState;
use crate::panels::{PanelCtx, PanelDirection, PanelFill, PanelKey, PanelPlacement, SidePanelId};
use crate::theme::Theme;

/// Resolve the project the chat panel should bind to right now.
fn resolve_chat_project(app: &App) -> Option<String> {
    if let Some(selected) = crate::commands::workspace_dashboard::workspace_selected_project_id(app)
    {
        return Some(selected);
    }
    if let Some(project) = app.active_project_id() {
        return Some(project.to_string());
    }
    // Fall back to the active session's project when the tab surface is not yet bound.
    app.session_state
        .session
        .as_ref()
        .map(|session| session.project_id.as_str())
        .filter(|project| !project.is_empty())
        .map(str::to_string)
}

/// Re-bind the chat panel to its project, keeping `App::chat_panel_project`
/// in lockstep; drop per-view state when the binding changes.
pub(crate) fn sync_chat_panel_project(app: &mut App) {
    let resolved = resolve_chat_project(app);
    let changed = app.chat_panel_project.as_deref() != resolved.as_deref();
    app.chat_panel_project = resolved;
    let panel = app.panel_host.chat_panel_mut();
    if changed {
        panel.reset();
    }
    panel.set_bound(app.chat_panel_project.is_some());
}

/// Open the panel manager box (`Shift+S`, Normal mode).
pub(crate) fn open_panel_manager(app: &mut App) {
    // Opening the manager must not change the frame; resolve the chat binding
    // first so focusing Chat is not refused.
    sync_chat_panel_project(app);
    let dialog = crate::components::dialogs::panel_manager::PanelManagerDialog::new(
        Arc::clone(&app.ui_state.theme),
        app.panel_hotkeys.clone(),
        app.panel_host.active(),
        app.panel_host.placement(),
        app.panel_host.is_visible_at(app.panel_host.placement()),
    );
    app.push_dialog(crate::app::Dialog::PanelManager, Box::new(dialog));
}

/// Push an applied placement back into the mounted manager component.
pub(crate) fn sync_manager_placement(app: &mut App) {
    let placement = app.panel_host.placement();
    let visible = app.panel_host.is_visible_at(placement);
    if let Some(dialog) =
        app.focus_manager
            .dialog_mut_any::<crate::components::dialogs::panel_manager::PanelManagerDialog>()
    {
        dialog.set_placement(placement, visible);
    }
}

/// Show Repos on the left edge or restore its prior state; failures restore
/// the state and explain why.
pub(crate) fn toggle_left_repos(app: &mut App) {
    app.panel_host.toggle_left_repos();
    let needs_materialize = app.panel_host.left_override_active()
        && app.panel_host.panel_at(PanelPlacement::Left) == SidePanelId::Repos
        && app.panel_host.is_visible_at(PanelPlacement::Left)
        && app.panel_host.hosted_panel_has_content(SidePanelId::Repos) != Some(true);
    if needs_materialize {
        let materialized = materialize_hosted_panel(app, SidePanelId::Repos);
        let filled = materialized
            && app.panel_host.hosted_panel_has_content(SidePanelId::Repos) == Some(true);
        if !filled {
            if app
                .focus_manager
                .has_dialog(crate::components::component::DialogType::Repos)
            {
                app.close_dialog();
            }
            if app.dock_on_open == Some(SidePanelId::Repos) {
                app.dock_on_open = None;
            }
            app.panel_host.toggle_left_repos();
            app.show_short_or_info(
                crate::components::dialogs::info::InfoType::Usage,
                vec!["Repos panel unavailable — restored the previous left panel".to_string()],
            );
            load_visible_panel(app);
            sync_workspace_focus(app);
            return;
        }
    }
    sync_chat_panel_project(app);
    load_visible_panel(app);
    sync_workspace_focus(app);
}

/// Show Session on the right edge, or restore the right edge's prior state.
pub(crate) fn toggle_right_session(app: &mut App) {
    app.panel_host.toggle_right_session();
    sync_chat_panel_project(app);
    load_visible_panel(app);
    sync_workspace_focus(app);
}

/// Hide every panel edge for focus view, or restore the captured layout.
pub(crate) fn toggle_focus_view(app: &mut App) {
    app.panel_host.toggle_focus_view();
    sync_chat_panel_project(app);
    load_visible_panel(app);
    sync_workspace_focus(app);
}

/// Put the highlighted panel on `placement`; the manager stays open and the
/// move only shows the edge.
pub(crate) fn move_manager_panel(app: &mut App, panel: SidePanelId, placement: PanelPlacement) {
    app.panel_host.settle_temporary_layout();
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    let from = app.panel_host.placement();
    if from == placement && app.panel_host.panel_at(placement) == panel {
        return;
    }
    app.panel_host.dock(panel, placement);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    persist_panel_placement(app, placement);
    sync_manager_placement(app);
    load_visible_panel(app);
}

/// Step the manager's layout strip, then tell the box what happened.
pub(crate) fn cycle_manager_placement(app: &mut App) {
    cycle_panel_placement(app);
    sync_manager_placement(app);
}

/// Toggle the manager from the action arm; the host handles it when a panel is focused.
pub(crate) fn toggle_panel_selector(app: &mut App) {
    open_panel_manager(app);
}

/// Apply a `Ctrl+digit` recall; returns true for any slot key, bound or not.
pub(crate) fn recall_panel_hotkey(app: &mut App, digit: char) -> bool {
    let Some(panel) = app.panel_hotkeys.get(digit) else {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec![format!(
                "No panel bound to ^-{digit} — bind it in the panel manager (⇧S)"
            )],
        );
        return true;
    };
    let placement = app.panel_host.placement();
    app.panel_host.set_visible_at(placement, true);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    if panel == SidePanelId::Chat {
        sync_chat_panel_project(app);
    }
    if select_panel(app, panel) == SelectOutcome::BoxOpen {
        return true;
    }
    focus_panel(app);
    true
}

/// Persist a new digit binding and confirm it in place.
pub(crate) fn save_panel_hotkey(app: &mut App, digit: char, panel: SidePanelId) {
    app.panel_hotkeys.set(digit, panel);
    persist_panel_hotkeys(app);
}

/// Write the hotkey map to global config; report failures without rolling back
/// the in-memory binding.
fn report_hotkey_save_failure(app: &mut App, error: &str) {
    app.messages_state
        .toasts
        .error(&format!("Hotkey not saved: {error}"));
}

fn persist_panel_hotkeys(app: &mut App) {
    let delta = codegg::config::config_write::ConfigDelta::string_map(
        "panel_hotkeys",
        app.panel_hotkeys.to_map(),
    );
    if let Err(error) = codegg::config::config_write::apply_delta(
        codegg::config::paths::ConfigLayerKind::Global,
        &delta,
    ) {
        report_hotkey_save_failure(app, &error.to_string());
    }
}

/// Run the load a visible panel needs; a visible terminal with no live view
/// starts or reattaches its shell.
pub(super) fn load_visible_panel(app: &mut App) {
    let showing = PanelPlacement::ALL.iter().copied().any(|placement| {
        app.panel_host.panel_at(placement) == SidePanelId::Terminal
            && app.panel_host.is_visible_at(placement)
    });
    if !showing {
        return;
    }
    // Only the empty case is a load; focusing a live PTY must not park it.
    let already_has_a_view = app
        .panel_host
        .terminal_handle()
        .is_some_and(|handle| app.interactive_terminals.view(handle).is_some());
    if already_has_a_view {
        return;
    }
    crate::commands::interactive_terminal::ready_terminal_panel(app);
    let starting = app.terminal_panel_spawn;
    app.panel_host.terminal_panel_mut().set_starting(starting);
}

/// Switch to `id`, binding the chat panel if needed; returns whether the
/// requested panel is loaded.
pub(crate) fn select_panel(app: &mut App, id: SidePanelId) -> SelectOutcome {
    if id == SidePanelId::Logs && app.pending_logs_view == Some(crate::app::LogsView::Notifications)
    {
        app.open_logs_window(crate::app::LogsView::All);
        return SelectOutcome::BoxOpen;
    }
    if id == SidePanelId::Chat {
        sync_chat_panel_project(app);
    }
    if !materialize_hosted_panel(app, id) {
        return SelectOutcome::BoxOpen;
    }
    {
        let area = painted_panel_area(app);
        let App {
            panel_host,
            sidebar,
            chat,
            interactive_terminals,
            chat_panel_project,
            ui_state,
            ..
        } = app;
        let focused = panel_host.is_focused();
        let mut ctx = panel_ctx(
            ui_state,
            sidebar,
            chat,
            interactive_terminals,
            chat_panel_project,
            area,
            focused,
            ui_state.input_mode,
        );
        panel_host.select(id, &mut ctx);
    }
    if id == SidePanelId::Chat {
        // Load chat only when nothing is loaded; Workspace owns its own load.
        let workspace_open = matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Workspace
        );
        if !workspace_open {
            if let Some(project) = app.chat_panel_project.clone() {
                if app.chat.get(&project).is_none() {
                    crate::commands::chat::start_chat_history(app, project);
                }
            }
        }
    }
    load_visible_panel(app);
    sync_workspace_focus(app);
    SelectOutcome::Selected
}

/// Whether [`select_panel`] loaded the requested panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectOutcome {
    /// The requested panel (or its placeholder) is loaded. Focus it.
    Selected,
    /// A live box opened instead and owns the keyboard; focus stays on the current panel.
    BoxOpen,
}

/// Fill an empty hosted panel when selected; keeps the column for async fillers
/// via `dock_on_open`. Only the command layer may do this.
fn materialize_hosted_panel(app: &mut App, id: SidePanelId) -> bool {
    if app.panel_host.hosted_panel_has_content(id) != Some(false) {
        return true;
    }
    // Workspace picker is synchronous and already cached.
    if id == SidePanelId::Workspace {
        let rows = app
            .project_catalog
            .entries
            .iter()
            .map(|entry| (entry.project_id.clone(), entry.display_name.clone()))
            .collect();
        app.panel_host.adopt(
            id,
            Box::new(crate::panels::workspace_picker::WorkspacePickerPanel::new(
                rows,
            )),
        );
        return true;
    }
    // Leave an already-open box alone.
    if app.dock_target().is_some() {
        return true;
    }
    app.dock_on_open = None;
    match open_panel_box(app, id) {
        PanelFill::Filled => {
            if let Some(widget) = app.close_dialog() {
                app.panel_host.adopt(id, widget);
            }
            true
        }
        PanelFill::Loading => {
            app.panel_host
                .set_placeholder_state(id, PlaceholderState::Loading);
            true
        }
        PanelFill::Cannot(reason) => {
            app.panel_host
                .set_placeholder_state(id, PlaceholderState::Cannot(reason));
            true
        }
        // Live and incomplete: keep the panel loading and do not adopt the box.
        PanelFill::StillLoading => {
            app.panel_host
                .set_placeholder_state(id, PlaceholderState::Loading);
            // Load live, box not built: dock the box into this column when it lands.
            app.dock_on_open = Some(id);
            true
        }
        // The box belongs to another panel; dock it there.
        PanelFill::OpenedAs(other) => {
            app.dock_on_open = Some(other);
            true
        }
        // Not hosted, so no placeholder exists and nothing was attempted.
        PanelFill::Bespoke => true,
    }
}

/// Open the box that fills `id`, using the same seams as its `/` command;
/// every arm reports its own outcome.
pub(crate) fn open_panel_box(app: &mut App, id: SidePanelId) -> PanelFill {
    use crate::app::Dialog;
    use SidePanelId as P;
    match id {
        // Bespoke panels are their own live surface.
        P::Session | P::Chat | P::Terminal | P::Help | P::Workspace => PanelFill::Bespoke,
        P::Tree => {
            app.open_dialog(Dialog::Tree);
            PanelFill::Filled
        }
        P::Sessions => {
            app.open_dialog(Dialog::Session);
            PanelFill::Filled
        }
        // `start_tasks_command` owns whether the async box or the Task view appears.
        P::Tasks => crate::commands::work_orders::start_tasks_command(app),
        P::Plan => {
            if app.dialog_state.plan_dialog.is_some() {
                app.open_dialog(Dialog::Plan);
                PanelFill::Filled
            } else {
                PanelFill::Cannot("no pending plan confirmation")
            }
        }
        P::Goal => {
            if crate::commands::session_seam::with_session(
                app,
                crate::commands::session_seam::DeferredAction::OpenGoalPanel,
            ) {
                PanelFill::Loading
            } else {
                PanelFill::Cannot("action could not be queued")
            }
        }
        // Mirrors `show_collaborators`: synchronous box, refused without a project.
        P::Collaborators => {
            if app.active_project_id().is_none() {
                PanelFill::Cannot("no active project")
            } else {
                crate::commands::presence::show_collaborators(app);
                PanelFill::Filled
            }
        }
        P::Memory => {
            app.show_short_or_info(
                crate::components::dialogs::info::InfoType::Context,
                vec!["Memory needs a query — run /memory search <query>".to_string()],
            );
            PanelFill::Cannot("memory search needs a query")
        }
        // Research mounts loading and must not be adopted early.
        P::Research => {
            app.handle_research_runs_command();
            PanelFill::StillLoading
        }
        P::Logs => {
            app.open_logs_window(crate::app::LogsView::All);
            PanelFill::Filled
        }
        P::Context => {
            app.open_dialog(Dialog::Context);
            PanelFill::Filled
        }
        P::Cost => {
            app.open_dialog(Dialog::Cost);
            PanelFill::Filled
        }
        P::Usage => {
            app.open_dialog(Dialog::Usage);
            PanelFill::Filled
        }
        P::Stats => {
            app.open_stats_dialog();
            PanelFill::Filled
        }
        P::Doctor => {
            if let Some(ref tx) = app.tui_cmd_tx {
                let _ = crate::app::send_tui(tx, crate::app::TuiCommand::RunDoctor);
                PanelFill::Loading
            } else {
                PanelFill::Cannot("not connected to a core client")
            }
        }
        P::ShellShow => {
            if app.shell_store.list_recent(10).is_empty() {
                PanelFill::Cannot("no shell commands in history")
            } else {
                app.show_short_or_info(
                    crate::components::dialogs::info::InfoType::Usage,
                    vec!["Run /shell show <id|last> to open one, then L to dock it".to_string()],
                );
                PanelFill::Cannot("no shell selected")
            }
        }
        P::Security => {
            if app.latest_security_review.is_some() {
                app.open_dialog(Dialog::SecurityReview);
                PanelFill::Filled
            } else {
                app.show_short_or_info(
                    crate::components::dialogs::info::InfoType::Usage,
                    vec![
                        "No security review result available yet. Run /security-review first."
                            .to_string(),
                    ],
                );
                PanelFill::Cannot("no security review result yet")
            }
        }
        P::Models => {
            app.open_dialog(Dialog::Model);
            PanelFill::Filled
        }
        P::Mcp => {
            app.open_dialog(Dialog::Mcp);
            PanelFill::Filled
        }
        P::Keybinds => {
            app.open_dialog(Dialog::Keybind);
            PanelFill::Filled
        }
        P::Themes => {
            app.open_dialog(Dialog::Theme);
            PanelFill::Filled
        }
        // Roster box loads before push so the first frame has rows.
        P::Agents => {
            if app.active_project_id().is_none() {
                PanelFill::Cannot("no active project")
            } else {
                // The panel and the box are one widget.
                if let Some(error) = crate::commands::agent_editor::open_agents_box(app) {
                    app.messages_state.toasts.error(&error);
                }
                PanelFill::Filled
            }
        }
        // Async plugin read: the panel shows progress until the box arrives.
        P::Plugins => {
            let has_manager = app.plugin_manager.is_some();
            crate::commands::plugin_management::show_plugins(app);
            if has_manager {
                PanelFill::Loading
            } else {
                PanelFill::Cannot("plugin manager unavailable")
            }
        }
        // Opens synchronously without a daemon, otherwise starts an async read.
        P::Team => {
            if app.active_project_id().is_none() {
                PanelFill::Cannot("no active project")
            } else {
                // Read the branch before dispatching; the helper uses the same check.
                let without_daemon = app.core_client.is_none();
                crate::commands::team::dispatch_team_command(app, "");
                if without_daemon {
                    PanelFill::Filled
                } else {
                    PanelFill::Loading
                }
            }
        }
        P::Control => {
            if crate::commands::session_seam::with_session(
                app,
                crate::commands::session_seam::DeferredAction::OpenControlPanel,
            ) {
                PanelFill::Loading
            } else {
                PanelFill::Cannot("action could not be queued")
            }
        }
        // Task view mounts and refreshes, the same shape as Research.
        P::TaskView => {
            crate::commands::work_orders::open_task_view(app, "tasks");
            PanelFill::StillLoading
        }
        // A bare diff fetches the whole working tree change set.
        P::Diff => {
            crate::commands::diff::start_diff(app, String::new());
            PanelFill::Loading
        }
        P::Review => {
            app.open_dialog(Dialog::Review);
            PanelFill::Filled
        }
        P::Files => {
            app.open_dialog(Dialog::Files);
            PanelFill::Filled
        }
        P::Repos => {
            app.open_dialog(Dialog::Repos);
            PanelFill::Filled
        }
        P::Git => {
            app.open_dialog(Dialog::Git);
            PanelFill::Filled
        }
        P::Debug => {
            app.open_dialog(Dialog::Debug);
            PanelFill::Filled
        }
    }
}

/// Re-exported from the input layer so the editor uses the same mode gate as `App::on_key`.
pub(crate) use crate::input::is_normal_only;

/// Single dispatcher for directionals and the panel manager, shared by
/// `App::on_key` and the editor; returns whether handled.
pub(crate) fn handle_normal_only_action(app: &mut App, action: InputAction) -> bool {
    match action {
        InputAction::DirectionLeft => {
            move_directionally(app, PanelDirection::Left);
            true
        }
        InputAction::DirectionRight => {
            move_directionally(app, PanelDirection::Right);
            true
        }
        InputAction::DirectionUp => {
            move_directionally(app, PanelDirection::Up);
            true
        }
        InputAction::DirectionDown => {
            move_directionally(app, PanelDirection::Down);
            true
        }
        InputAction::OpenPanelManager => {
            toggle_panel_selector(app);
            true
        }
        _ => false,
    }
}

/// Focus the active panel if it can act; taking focus parks the composer mode
/// and switches to Normal.
pub(crate) fn focus_panel(app: &mut App) -> bool {
    let focused =
        app.panel_host.is_visible_at(app.panel_host.placement()) && app.panel_host.focus();
    if focused {
        app.composer_mode_before_panel_focus
            .get_or_insert(app.ui_state.input_mode);
        app.park_composer_at_normal();
        load_visible_panel(app);
        if app.panel_host.active() == crate::panels::SidePanelId::Files {
            crate::commands::workspace_changes::refresh(app);
        }
        if app.panel_host.active() == crate::panels::SidePanelId::Git {
            crate::commands::git_panel::on_panel_focused(app);
        }
        if app.panel_host.active() == crate::panels::SidePanelId::Debug {
            crate::commands::debug_panel::on_panel_focused(app);
        }
    }
    sync_workspace_focus(app);
    focused
}

/// Return focus to the composer, restoring its prior NOR/INS mode.
pub(crate) fn blur_panel(app: &mut App) {
    app.panel_host.blur();
    restore_composer_mode_if_unfocused(app);
    sync_workspace_focus(app);
    if super::editor::is_editor_view_active(app) {
        crate::commands::workspace_changes::refresh(app);
    }
}

/// Focus the panel docked at `placement`, sharing `focus_panel`'s mode park/restore.
pub(crate) fn focus_panel_at(app: &mut App, placement: PanelPlacement) {
    let focused = app.panel_host.focus_at(placement);
    if focused {
        app.composer_mode_before_panel_focus
            .get_or_insert(app.ui_state.input_mode);
        app.park_composer_at_normal();
        load_visible_panel(app);
        if app.panel_host.active() == crate::panels::SidePanelId::Files {
            crate::commands::workspace_changes::refresh(app);
        }
        if app.panel_host.active() == crate::panels::SidePanelId::Git {
            crate::commands::git_panel::on_panel_focused(app);
        }
        if app.panel_host.active() == crate::panels::SidePanelId::Debug {
            crate::commands::debug_panel::on_panel_focused(app);
        }
    }
    sync_workspace_focus(app);
}

/// Give the composer back the mode it had before a panel took the keyboard.
fn restore_composer_mode_if_unfocused(app: &mut App) {
    if app.panel_host.is_focused() {
        return;
    }
    if let Some(mode) = app.composer_mode_before_panel_focus.take() {
        app.ui_state.input_mode = mode;
    }
}

/// Resolve one directional gesture across every surface.
///
/// With a dockable box open the gesture moves the box to the named edge;
/// otherwise it walks focus from where the keyboard is: into a populated edge,
/// back to the main buffer when stepping away, or around the panel list on the
/// perpendicular axis. The main buffer sits between opposing panel edges, so
/// stepping across lands on it first.
pub(crate) fn move_directionally(app: &mut App, dir: PanelDirection) {
    if app.dock_target().is_some() {
        dock_open_box(app, dir);
        return;
    }
    // `Up` names no edge, so an empty column cannot shadow the way out.
    let named = PanelPlacement::named_by(dir);

    // Keyboard in the main buffer: step into a populated edge.
    if !app.panel_host.is_focused() {
        if let Some(placement) = named.filter(|p| app.panel_host.is_visible_at(*p)) {
            app.panel_host.select_placement(placement);
            focus_side_panel(app);
            return;
        }
        // Otherwise walk the panel list perpendicularly.
        if let Some(step) = app.panel_host.placement().cycle_step(dir) {
            step_panel(app, step);
        }
        return;
    }

    let placement = app.panel_host.placement();
    // Stepping away from this edge always returns to the main buffer.
    if dir == placement.away() {
        focus_main_buffer(app);
        return;
    }
    if let Some(edge) = named.filter(|p| app.panel_host.is_visible_at(*p)) {
        if edge != placement {
            app.panel_host.select_placement(edge);
        }
        focus_side_panel(app);
        return;
    }
    // Perpendicular gestures cycle the loaded panel list.
    if let Some(step) = placement.cycle_step(dir) {
        step_panel(app, step);
    }
}

/// Cycle the loaded panel type by `delta`; focus follows only if the panel
/// already had it, and the walked-to panel is loaded.
pub(crate) fn step_panel(app: &mut App, delta: i8) {
    if delta == 0 || SidePanelId::ALL.len() < 2 {
        return;
    }
    // One loader for every route.
    let len = SidePanelId::ALL.len();
    let current = app.panel_host.active().index() as i64;
    let next = (current + i64::from(delta)).rem_euclid(len as i64) as usize;
    let id = SidePanelId::from_index(next);
    select_panel(app, id);
    // Chat and Terminal take the keyboard because they have an input surface;
    // other panels keep the no-seize rule.
    if matches!(id, SidePanelId::Chat | SidePanelId::Terminal) {
        focus_panel(app);
    }
}

/// Dock the open box into the panel named by `dir`, moving it there and
/// restoring the edge it left.
pub(crate) fn dock_open_box(app: &mut App, dir: PanelDirection) {
    let Some(id) = app.dock_target() else {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["No panel for this box — open a panel-capable box first".to_string()],
        );
        return;
    };
    // Close first so the old box cannot claim keys; the unmounted component
    // is adopted into the panel.
    let unmounted = app.close_dialog();
    let placement = edge_named_by(dir, app.panel_host.placement());
    app.panel_host.dock(id, placement);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    if let Some(widget) = unmounted {
        app.panel_host.adopt(id, widget);
    }
    select_panel(app, id);
    focus_panel(app);
}

/// The edge a directional gesture names; `Up` names no edge and keeps the
/// current placement.
fn edge_named_by(dir: PanelDirection, current: PanelPlacement) -> PanelPlacement {
    // Shared with the manager's directional table.
    PanelPlacement::named_by(dir).unwrap_or(current)
}

/// Move keyboard focus into the panel, showing it and materializing an empty
/// hosted panel; a live-loading box keeps the keyboard.
pub(crate) fn focus_side_panel(app: &mut App) {
    let placement = app.panel_host.placement();
    app.panel_host.set_visible_at(placement, true);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    if select_panel(app, app.panel_host.active()) == SelectOutcome::BoxOpen {
        return;
    }
    focus_panel(app);
}

/// Move keyboard focus back to the main buffer, re-arming the composer.
pub(crate) fn focus_main_buffer(app: &mut App) {
    blur_panel(app);
}

/// Dock the panel on `placement`, show it, and remember it; the displaced
/// panel moves across.
pub(crate) fn set_panel_placement(app: &mut App, placement: PanelPlacement) {
    app.panel_host.settle_temporary_layout();
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    if app.panel_host.placement() == placement {
        return;
    }
    app.panel_host.dock(app.panel_host.active(), placement);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    persist_panel_placement(app, placement);
    load_visible_panel(app);
}

/// Step to the next placement, carrying the current panel with it.
pub(crate) fn cycle_panel_placement(app: &mut App) {
    app.panel_host.settle_temporary_layout();
    let panel = app.panel_host.active();
    let next = app.panel_host.cycle_placement();
    app.panel_host.dock(panel, next);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    persist_panel_placement(app, next);
    load_visible_panel(app);
}

/// Write panel placement to global config; report failures without rollback.
fn report_layout_save_failure(app: &mut App, error: &str) {
    app.messages_state
        .toasts
        .error(&format!("Layout not saved: {error}"));
}

fn persist_panel_placement(app: &mut App, placement: PanelPlacement) {
    let deltas = [
        codegg::config::config_write::ConfigDelta::string("panel_placement", placement.as_str()),
        codegg::config::config_write::ConfigDelta::string_map(
            "panel_layout",
            app.panel_host.layout_map(),
        ),
    ];
    if let Err(error) = codegg::config::config_write::apply_deltas(
        codegg::config::paths::ConfigLayerKind::Global,
        &deltas,
    ) {
        report_layout_save_failure(app, &error.to_string());
    }
}

/// Hide or show the panel the user is looking at (`Ctrl+B`); showing is never
/// refused and materializes an empty hosted panel.
pub(crate) fn toggle_selected_pane(app: &mut App) {
    let placement = app.panel_host.placement();
    if app.panel_host.is_visible_at(placement) {
        app.panel_host.set_visible_at(placement, false);
        // Only the edge owning the keyboard gives it up when hidden.
        if app.panel_host.placement() == placement {
            blur_panel(app);
            app.sidebar.blur_sidebar();
        }
        app.ui_state.sidebar_visible = app.panel_host.any_visible();
        return;
    }
    app.panel_host.set_visible_at(placement, true);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    if select_panel(app, app.panel_host.active()) == SelectOutcome::BoxOpen {
        return;
    }
    focus_panel(app);
    if app.panel_host.active() == SidePanelId::Session {
        app.sidebar.focus_sidebar();
    }
}

/// Answer a key while resize mode is armed or toggled; runs ahead of the
/// focused panel and binding map.
pub(crate) fn handle_panel_resize_key(app: &mut App, key: KeyEvent) -> bool {
    use crate::panel_resize::{apply_resize, resize_edge_of, resolve_resize};
    use crossterm::event::{KeyCode, KeyModifiers};

    // Ctrl+N toggles resize mode.
    if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('n') {
        let armed = app.panel_host.toggle_resizing();
        announce_resize(app, armed);
        return true;
    }

    if !app.panel_host.is_resizing() {
        return false;
    }

    // Esc/Enter exit the modal resize mode.
    if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
        app.panel_host.set_resizing(false);
        announce_resize(app, false);
        return true;
    }

    let Some(edge) = resize_edge_of(key) else {
        // Other keys route normally.
        return false;
    };

    let subject = app.panel_host.resize_subject();
    let occupied = app.panel_host.occupied_placements();
    // Resize keys naming no frame edge are consumed and ignored.
    if let Some(delta) = resolve_resize(subject, edge, &occupied) {
        apply_resize(&mut app.ui_state.layout, delta);
    }
    true
}

/// Show a toast naming resize mode and its exit keys.
fn announce_resize(app: &mut App, armed: bool) {
    use crate::panel_resize::ResizeSubject;
    if armed {
        let subject = match app.panel_host.resize_subject() {
            ResizeSubject::Main => "the LLM buffer",
            ResizeSubject::Panel(placement) => placement.label(),
        };
        let message = format!(
            "Resize {subject}: h/j/k/l drag its own borders outward · Esc or Enter to stop"
        );
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec![message],
        );
    } else {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Resize off: h/j/k/l move the cursor again".to_string()],
        );
    }
}

/// Route one key to the focused panel; runs after the resize layer.
pub(crate) fn handle_panel_key(app: &mut App, key: KeyEvent, action: Option<InputAction>) -> bool {
    if !app.panel_host.is_visible_at(app.panel_host.placement()) {
        return false;
    }
    // Answer the manager key here so it stays reachable from inside a panel;
    // bind Chat on the opening press.
    if action == Some(InputAction::OpenPanelManager) {
        // Toggle: pressing again closes the manager.
        if app
            .focus_manager
            .has_dialog(crate::components::component::DialogType::PanelManager)
        {
            app.close_dialog();
            return true;
        }
        sync_chat_panel_project(app);
        open_panel_manager(app);
        return true;
    }
    let outcome = {
        let area = painted_panel_area(app);
        let App {
            panel_host,
            sidebar,
            chat,
            interactive_terminals,
            chat_panel_project,
            ui_state,
            ..
        } = app;
        let focused = panel_host.is_focused();
        let mut ctx = panel_ctx(
            ui_state,
            sidebar,
            chat,
            interactive_terminals,
            chat_panel_project,
            area,
            focused,
            ui_state.input_mode,
        );
        panel_host.handle_key(key, action, &mut ctx)
    };
    let Some(outcome) = outcome else {
        return false;
    };
    // Any panel exit restores the composer mode.
    restore_composer_mode_if_unfocused(app);
    sync_workspace_focus(app);
    match outcome {
        PanelKey::Intent(msg) => {
            app.process_msg(msg);
            true
        }
        PanelKey::Consumed => true,
        // PassThrough: the composer receives the key.
        PanelKey::PassThrough => false,
    }
}

/// Whether the focused panel takes keyboard input in Insert mode.
pub(crate) fn panel_claims_insert_keys(app: &mut App) -> bool {
    let area = painted_panel_area(app);
    let App {
        panel_host,
        sidebar,
        chat,
        interactive_terminals,
        chat_panel_project,
        ui_state,
        ..
    } = app;
    if !panel_host.is_focused() || !panel_host.is_visible_at(panel_host.placement()) {
        return false;
    }
    let mut ctx = panel_ctx(
        ui_state,
        sidebar,
        chat,
        interactive_terminals,
        chat_panel_project,
        area,
        true,
        InputMode::Insert,
    );
    panel_host.claims_insert_keys(&mut ctx)
}

/// Whether the focused panel inserts a bare space as text.
pub(crate) fn panel_claims_space_text(app: &mut App) -> bool {
    let area = painted_panel_area(app);
    let App {
        panel_host,
        sidebar,
        chat,
        interactive_terminals,
        chat_panel_project,
        ui_state,
        ..
    } = app;
    if !panel_host.is_focused() || !panel_host.is_visible_at(panel_host.placement()) {
        return false;
    }
    let mut ctx = panel_ctx(
        ui_state,
        sidebar,
        chat,
        interactive_terminals,
        chat_panel_project,
        area,
        true,
        InputMode::Normal,
    );
    panel_host.claims_space_text(&mut ctx)
}

/// The selected edge's painted rect from the last frame; key handling has no
/// frame of its own.
fn painted_panel_area(app: &App) -> Option<ratatui::layout::Rect> {
    app.panel_areas
        .iter()
        .find(|(placement, _)| *placement == app.panel_host.placement())
        .map(|(_, rect)| *rect)
}

/// Build the render/key context from explicit field grants; panels never see `&App`.
fn panel_ctx<'a>(
    ui_state: &'a crate::app::state::ui::UiState,
    sidebar: &'a mut crate::components::sidebar::SidebarWidget,
    chat: &'a mut ChatState,
    terminal: &'a mut crate::interactive_terminal::InteractiveTerminalController,
    chat_panel_project: &'a Option<String>,
    area: Option<ratatui::layout::Rect>,
    focused: bool,
    input_mode: crate::input::InputMode,
) -> PanelCtx<'a> {
    let theme: Arc<Theme> = Arc::clone(&ui_state.theme);
    PanelCtx {
        theme,
        // Display-only clock; no I/O and never feeds back into a request.
        now_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0),
        session: sidebar,
        chat,
        terminal,
        vim_mode: ui_state.vim_mode,
        keymap: None,
        chat_project: chat_panel_project.as_deref(),
        area: area.unwrap_or_default(),
        // Supplied by the caller, which holds `panel_host` mutably.
        focused,
        input_mode,
        // Presentation only, from the shared frame clock.
        caret_blink_on: crate::components::spinner::cursor_blink_visible_now(),
    }
}

/// Keep `WorkspaceFocus` reflecting the host's focus state.
pub(crate) fn sync_workspace_focus(app: &mut App) {
    let chat_focused = app.panel_host.is_focused() && app.panel_host.active() == SidePanelId::Chat;
    let focus = if chat_focused {
        crate::app::state::WorkspaceFocus::Chat
    } else {
        crate::app::state::WorkspaceFocus::Composer
    };
    app.workspace_focus = focus;
    if crate::commands::workspace_dashboard::is_workspace_view_active(app) {
        if let Some(dashboard) = app.dialog_state.workspace_dashboard.as_mut() {
            if chat_focused {
                dashboard.view.input_focus =
                    crate::app::state::workspace_view::WorkspaceInputFocus::Panel;
            } else if dashboard.view.input_focus
                == crate::app::state::workspace_view::WorkspaceInputFocus::Panel
            {
                dashboard.view.input_focus =
                    crate::app::state::workspace_view::WorkspaceInputFocus::Tree;
            }
        }
    }
}

/// Drop the chat panel's per-view state and unbind it.
pub(crate) fn reset_chat_panel(app: &mut App) {
    app.panel_host.chat_panel_mut().reset();
    app.panel_host.chat_panel_mut().set_bound(false);
}

pub(crate) fn dispatch_panels(app: &mut App) {
    close_command_mode(app);
    // Typed slash command, so it opens the manager from Insert too.
    crate::commands::panels::open_panel_manager(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The walk never refuses the column; every selectable panel keeps the selection.
    #[tokio::test]
    async fn every_panel_the_walk_selects_keeps_the_column() {
        let mut app = App::new_for_testing("/tmp".to_string());
        for id in SidePanelId::ALL.iter().copied() {
            assert!(
                materialize_hosted_panel(&mut app, id),
                "{} must keep the column selected",
                id.label()
            );
        }
    }

    /// A box arriving for the selected panel docks into it.
    #[tokio::test]
    async fn a_box_for_a_waiting_panel_is_docked_instead_of_mounted() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.dock_on_open = Some(SidePanelId::Context);
        app.open_dialog(crate::app::Dialog::Context);
        assert!(
            app.dock_target().is_some(),
            "the premise: the box is mounted first"
        );

        app.dock_waiting_panel();

        assert!(
            app.dock_target().is_none(),
            "an adopted box must not stay mounted as a modal"
        );
        assert_eq!(
            app.panel_host
                .hosted_panel_has_content(SidePanelId::Context),
            Some(true),
            "the waiting panel holds the box's own content"
        );
    }

    /// A box belonging to another panel is left alone.
    #[tokio::test]
    async fn a_box_for_another_panel_is_left_mounted() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.dock_on_open = Some(SidePanelId::Usage);
        app.open_dialog(crate::app::Dialog::Context);

        app.dock_waiting_panel();

        assert!(
            app.dock_target().is_some(),
            "another panel's box keeps its own mount"
        );
        assert_ne!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Usage),
            Some(true),
            "the unrelated waiting panel must not adopt it"
        );
    }

    #[test]
    fn materializing_a_panel_does_not_reopen_a_box_already_on_screen() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.open_dialog(crate::app::Dialog::Context);
        assert_eq!(app.dock_target(), Some(SidePanelId::Context));

        assert_eq!(
            select_panel(&mut app, SidePanelId::Usage),
            SelectOutcome::Selected
        );

        assert_eq!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::Context,
            "the existing box remains the only mounted box"
        );
        assert_eq!(app.dock_target(), Some(SidePanelId::Context));
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Usage),
            Some(false),
            "selecting Usage must not materialize a second box behind Context"
        );
    }

    #[test]
    fn git_is_listed_and_selection_materializes_and_docks_its_panel() {
        let mut app = App::new_for_testing("/tmp".to_string());
        assert!(SidePanelId::ALL.contains(&SidePanelId::Git));
        assert_eq!(SidePanelId::Git.label(), "Git");
        assert!(
            crate::components::dialogs::panel_list::PanelListState::new(SidePanelId::Git)
                .matches(SidePanelId::Git),
            "the manager list must match Git by name"
        );
        assert_eq!(
            crate::components::component::DialogType::Git.dock_target(),
            Some(SidePanelId::Git),
            "the Git box docks into the Git panel"
        );

        assert_eq!(
            select_panel(&mut app, SidePanelId::Git),
            SelectOutcome::Selected
        );
        assert_eq!(app.panel_host.active(), SidePanelId::Git);
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Git),
            Some(true),
            "selecting Git must leave the panel holding the Git box"
        );
        assert_eq!(
            app.ui_state.dialog,
            crate::app::Dialog::None,
            "the selected panel must not stay covered by a modal"
        );
    }

    #[test]
    fn debug_is_listed_and_selection_materializes_and_docks_its_panel() {
        let mut app = App::new_for_testing("/tmp".to_string());
        assert!(SidePanelId::ALL.contains(&SidePanelId::Debug));
        assert_eq!(SidePanelId::Debug.label(), "Debug");
        assert_eq!(SidePanelId::Debug.title(), "DEBUG");
        assert_eq!(SidePanelId::Debug.config_key(), "debug");
        assert!(
            crate::components::dialogs::panel_list::PanelListState::new(SidePanelId::Debug)
                .matches(SidePanelId::Debug),
            "the manager list must match Debug by name"
        );
        assert_eq!(
            crate::components::component::DialogType::Debug.dock_target(),
            Some(SidePanelId::Debug),
            "the Debug box docks into the Debug panel"
        );

        assert_eq!(
            select_panel(&mut app, SidePanelId::Debug),
            SelectOutcome::Selected
        );
        assert_eq!(app.panel_host.active(), SidePanelId::Debug);
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Debug),
            Some(true),
            "selecting Debug must leave the panel holding the Debug box"
        );
        assert_eq!(
            app.ui_state.dialog,
            crate::app::Dialog::None,
            "the selected panel must not stay covered by a modal"
        );
    }

    #[test]
    fn pending_notifications_open_as_a_box_and_are_consumed_once() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.pending_logs_view = Some(crate::app::LogsView::Notifications);

        let outcome = select_panel(&mut app, SidePanelId::Logs);

        assert_eq!(outcome, SelectOutcome::BoxOpen);
        assert_eq!(app.dock_target(), Some(SidePanelId::Logs));
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Logs),
            Some(false),
            "opening the box must not materialize the Logs panel"
        );
        assert_eq!(app.pending_logs_view, None, "the one-shot was consumed");

        let mut body = Vec::new();
        app.focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                body = dialog.content_lines().to_vec();
            });
        assert!(
            body.iter().any(|line| line.contains("== Notifications")),
            "the mounted box shows the requested view: {body:?}"
        );
        assert!(
            !body.iter().any(|line| line.starts_with("== Daemon log:")),
            "the Notifications view must not include the daemon tail: {body:?}"
        );

        app.open_logs_window(crate::app::LogsView::All);
        let mut next_body = Vec::new();
        app.focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                next_body = dialog.content_lines().to_vec();
            });
        assert!(
            next_body
                .iter()
                .any(|line| line.starts_with("== Daemon log:")),
            "a later Logs open uses its default view after the one-shot: {next_body:?}"
        );
    }

    #[test]
    fn control_and_team_mount_their_own_docking_panels() {
        let mut app = App::new_for_testing("/tmp".to_string());

        app.open_info_dialog(
            crate::components::dialogs::info::InfoType::Control,
            vec!["active turn controller".to_string()],
        );
        assert_eq!(app.dock_target(), Some(SidePanelId::Control));

        app.open_info_dialog(
            crate::components::dialogs::info::InfoType::Team,
            vec!["project team members".to_string()],
        );
        assert_eq!(app.dock_target(), Some(SidePanelId::Team));

        app.open_info_dialog(
            crate::components::dialogs::info::InfoType::Context,
            vec!["context window".to_string()],
        );
        assert_eq!(app.dock_target(), Some(SidePanelId::Context));
    }

    /// The left toggle materializes Repos and the second press restores collapsed state.
    #[test]
    fn toggle_left_repos_materializes_repos_and_restores_hidden_left_edge() {
        let mut app = App::new_for_testing("/tmp".to_string());
        assert!(!app.panel_host.is_visible_at(PanelPlacement::Left));

        toggle_left_repos(&mut app);

        assert!(app.panel_host.left_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Repos
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Left));
        assert_eq!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Repos),
            Some(true),
            "show Repos must hold the hosted component, not an empty slot"
        );
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::None,
            "materializing Repos adopts the box instead of leaving a modal"
        );

        toggle_left_repos(&mut app);

        assert!(!app.panel_host.left_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Session
        );
        assert!(!app.panel_host.is_visible_at(PanelPlacement::Left));
    }

    #[test]
    fn toggle_left_repos_restores_a_visible_left_panel() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Left);

        toggle_left_repos(&mut app);
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Repos
        );

        toggle_left_repos(&mut app);
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Files
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Left));
        assert!(!app.panel_host.left_override_active());
    }

    #[test]
    fn toggle_right_session_restores_another_panel_and_no_right_panel() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host
            .dock(SidePanelId::Chat, PanelPlacement::Right);

        toggle_right_session(&mut app);
        assert!(app.panel_host.right_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Session
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Right));

        toggle_right_session(&mut app);
        assert!(!app.panel_host.right_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Chat
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Right));

        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host.set_visible_at(PanelPlacement::Right, false);

        toggle_right_session(&mut app);
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Session
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Right));

        toggle_right_session(&mut app);
        assert!(!app.panel_host.right_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Session
        );
        assert!(
            !app.panel_host.is_visible_at(PanelPlacement::Right),
            "no right panel is a state the second toggle must restore"
        );
    }

    #[test]
    fn focus_view_hides_every_edge_and_restores_the_exact_layout() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Left);
        app.panel_host
            .dock(SidePanelId::Context, PanelPlacement::Bottom);
        let before: Vec<(PanelPlacement, SidePanelId, bool)> = PanelPlacement::ALL
            .iter()
            .map(|placement| {
                (
                    *placement,
                    app.panel_host.panel_at(*placement),
                    app.panel_host.is_visible_at(*placement),
                )
            })
            .collect();
        let selected = app.panel_host.placement();
        let layout = app.panel_host.layout_map();

        toggle_focus_view(&mut app);

        assert!(app.panel_host.is_focus_view_active());
        assert!(!app.panel_host.any_visible());
        for placement in PanelPlacement::ALL {
            assert!(!app.panel_host.is_visible_at(*placement));
        }
        assert_eq!(
            app.panel_host.layout_map(),
            layout,
            "focus view is not a persisted layout change"
        );

        toggle_focus_view(&mut app);

        assert!(!app.panel_host.is_focus_view_active());
        assert_eq!(app.panel_host.placement(), selected);
        for (placement, panel, visible) in before {
            assert_eq!(app.panel_host.panel_at(placement), panel);
            assert_eq!(app.panel_host.is_visible_at(placement), visible);
        }
    }

    #[test]
    fn a_modal_dialog_during_focus_view_keeps_the_focus_view_layer() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Left);
        toggle_focus_view(&mut app);
        assert!(app.panel_host.is_focus_view_active());

        app.open_dialog(crate::app::Dialog::Context);
        assert_ne!(
            app.focus_manager.active_dialog_type(),
            crate::components::component::DialogType::None
        );
        app.close_dialog();

        assert!(
            app.panel_host.is_focus_view_active(),
            "closing a box returns to the focus view it was opened over"
        );
        assert!(!app.panel_host.any_visible());

        toggle_focus_view(&mut app);
        assert!(app.panel_host.is_visible_at(PanelPlacement::Left));
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Files
        );
    }

    #[test]
    fn left_toggle_after_focus_view_shows_repos_and_unwinds_in_order() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Left);
        toggle_focus_view(&mut app);
        assert!(!app.panel_host.any_visible());

        toggle_left_repos(&mut app);

        assert!(!app.panel_host.is_focus_view_active());
        assert!(app.panel_host.left_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Repos
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Left));
        assert!(
            app.panel_host.is_visible_at(PanelPlacement::Right),
            "leaving focus view restores the right edge too"
        );

        toggle_left_repos(&mut app);
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Files
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Left));
        assert!(!app.panel_host.left_override_active());
    }

    #[test]
    fn selecting_a_panel_settles_only_its_edges_override() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Left);
        app.panel_host
            .dock(SidePanelId::Chat, PanelPlacement::Right);
        app.panel_host.select_placement(PanelPlacement::Left);
        toggle_left_repos(&mut app);
        toggle_right_session(&mut app);
        assert!(app.panel_host.left_override_active());
        assert!(app.panel_host.right_override_active());
        let layout = app.panel_host.layout_map();

        assert_eq!(
            select_panel(&mut app, SidePanelId::Files),
            SelectOutcome::Selected
        );

        assert!(
            !app.panel_host.left_override_active(),
            "selecting the prior left panel settles the left override"
        );
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Files
        );
        assert!(
            app.panel_host.right_override_active(),
            "the right edge keeps its snapshot while the left is selected"
        );
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Session
        );
        assert_eq!(app.panel_host.layout_map(), layout);

        toggle_right_session(&mut app);
        assert!(!app.panel_host.right_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Chat
        );
    }

    #[test]
    fn temporary_toggles_leave_the_persisted_layout_and_sidebar_flag_untouched() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.ui_state.sidebar_visible = false;
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Left);
        app.panel_host
            .dock(SidePanelId::Chat, PanelPlacement::Right);
        let layout = app.panel_host.layout_map();

        for step in 0..4 {
            toggle_left_repos(&mut app);
            assert_eq!(
                app.panel_host.left_override_active(),
                step % 2 == 0,
                "rapid left toggles must not stack snapshots (step {step})"
            );
            assert_eq!(app.panel_host.layout_map(), layout);
            assert!(!app.ui_state.sidebar_visible);
        }
        for step in 0..4 {
            toggle_right_session(&mut app);
            assert_eq!(
                app.panel_host.right_override_active(),
                step % 2 == 0,
                "rapid right toggles must not stack snapshots (step {step})"
            );
            assert_eq!(app.panel_host.layout_map(), layout);
            assert!(!app.ui_state.sidebar_visible);
        }
        for step in 0..4 {
            toggle_focus_view(&mut app);
            assert_eq!(
                app.panel_host.is_focus_view_active(),
                step % 2 == 0,
                "rapid focus-view toggles must not stack snapshots (step {step})"
            );
            assert_eq!(
                app.panel_host.any_visible(),
                step % 2 == 1,
                "focus view hides every edge between presses (step {step})"
            );
            assert_eq!(app.panel_host.layout_map(), layout);
            assert!(!app.ui_state.sidebar_visible);
        }
        assert!(!app.panel_host.left_override_active());
        assert!(!app.panel_host.right_override_active());
        assert!(!app.panel_host.is_focus_view_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Files
        );
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Right),
            SidePanelId::Chat
        );
    }

    #[test]
    fn left_toggle_rolls_back_and_explains_when_a_box_owns_docking() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.panel_host
            .dock(SidePanelId::Files, PanelPlacement::Left);
        // A mounted box cannot fill hosted Repos; the override must not strand a blank slot.
        app.open_dialog(crate::app::Dialog::Context);
        assert!(app.dock_target().is_some());

        toggle_left_repos(&mut app);

        assert!(!app.panel_host.left_override_active());
        assert_eq!(
            app.panel_host.panel_at(PanelPlacement::Left),
            SidePanelId::Files
        );
        assert!(app.panel_host.is_visible_at(PanelPlacement::Left));
        assert_ne!(
            app.panel_host.hosted_panel_has_content(SidePanelId::Repos),
            Some(true)
        );
        let mut body = Vec::new();
        app.focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                body = dialog.content_lines().to_vec();
            });
        assert!(
            body.iter()
                .any(|line| line.contains("Repos panel unavailable")),
            "the rollback is explained: {body:?}"
        );
    }
}
