//! Side-panel switching and key routing.
//!
//! This is the only place that decides *which* project a panel is bound to
//! and *when* a panel may take focus. Panels themselves never resolve a
//! project: `PanelCtx::chat_project` is handed to them, so a panel cannot
//! become an authority for identity the way an ambient `project_dir` read
//! would.
//!
//! Project resolution order for the chat panel is deliberate:
//!
//! 1. the Workspace dashboard's selected row, when that view is open —
//!    this preserves the existing behaviour, where the side column
//!    always shows the project the user highlighted;
//! 2. otherwise the active tab's explicit project id.
//!
//! The active tab's execution context is the authoritative locator (see
//! `architecture/tui.md`); it is never inferred from the process cwd.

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
    // The active tab carries the project only once the tab surface has been
    // bound (a restore, a picker, or a session adoption). A session the daemon
    // created already names its project — the binding row is written at
    // creation — and that is the authority the panel shows. Without this
    // fallback a fresh session, before anything is sent, left Chat permanently
    // "unavailable", although the panel is supposed to work without a turn.
    app.session_state
        .session
        .as_ref()
        .map(|session| session.project_id.as_str())
        .filter(|project| !project.is_empty())
        .map(str::to_string)
}

/// Re-bind the chat panel to the project the panel should show, and keep
/// `App::chat_panel_project` in lockstep so the existing chat command seams
/// and `/chat` modal agree about which project is on screen.
///
/// Called on every panel selection and on Workspace selection changes. When
/// the binding changes, the panel's per-view state is dropped: a composer
/// buffer must never survive into a different project's channel list.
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

/// Open the panel manager (`Shift+S`, Normal mode only).
///
/// A *box*, not an overlay drawn inside the column. The old grid selector
/// showed two unlabelled buttons in 30 columns and could not be filtered;
/// the manager names each panel, says what it is for, shows which digit is
/// already bound, and offers the same type-to-filter the rest of the TUI
/// uses. It also has somewhere to explain itself, which is what a switcher
/// for a growing registry needs.
pub(crate) fn open_panel_manager(app: &mut App) {
    // Opening the manager must not change the frame. It used to force the
    // selected edge visible, on the reasoning that a strip describing a
    // collapsed column is confusing — but the cost was that a panel the user
    // had deliberately put away with `Ctrl+B` came back by itself the moment
    // they reached for `Shift+S`, which reads as the TUI undoing their last
    // action. The strip now *names* a collapsed edge instead of resolving the
    // ambiguity by moving it.
    //
    // Resolve the chat binding before the user can pick Chat: the host has no
    // app access and would otherwise find it unbound and refuse focus.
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

/// Push an applied placement back into the mounted manager.
///
/// `TuiMsg` handling runs outside the mounted component, so the box cannot
/// observe the change it just asked for. Without this the layout strip keeps
/// bracketing the edge the user just left — the box would contradict the
/// frame it is describing, which is worse than the strip not existing. Typed
/// by component rather than by `DialogType` because the type is what has to
/// match for the downcast, and the manager is the only `PanelManagerDialog`.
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

/// Show Repos on the left edge, or restore the left edge's prior state.
///
/// The hosted component is materialized before the override stands; if it
/// cannot be filled, the previous left state is restored and a bounded notice
/// explains why.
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

/// Put the manager's highlighted panel on `placement`.
///
/// The manager's Normal-mode directional. Moving and loading stay separate for
/// every panel that `Enter` materializes, because arranging three panels and
/// arriving at one are separate acts. A move does *show* the edge, so the one
/// load it can trigger is the terminal's own start: see
/// [`load_visible_panel`].
///
/// The box stays open, like `p`: arranging three panels and arriving at one is
/// one continuous act, and closing would throw away the list mid-arrangement.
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

/// Toggle the manager from the action arm.
///
/// Reached when no panel holds focus, so the key never reaches the host's
/// own key handling. When a panel *is* focused the host answers the same
/// action itself, keeping one owner for the toggle.
pub(crate) fn toggle_panel_selector(app: &mut App) {
    open_panel_manager(app);
}

/// Apply a `Ctrl+digit` recall.
///
/// Returns `true` when the key was a slot and has been consumed, whether or
/// not it was bound — an unbound slot is still the manager's digit range and
/// must not fall through into the composer.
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
        // A live box was opened instead; it owns the keyboard, so there
        // is nothing to focus behind it.
        return true;
    }
    // Focus follows, because the whole point of a saved hotkey is arriving
    // at the panel ready to use it.
    focus_panel(app);
    true
}

/// Persist a new digit binding and confirm it in place.
pub(crate) fn save_panel_hotkey(app: &mut App, digit: char, panel: SidePanelId) {
    app.panel_hotkeys.set(digit, panel);
    persist_panel_hotkeys(app);
}

/// Write the hotkey map back to the **global** config.
///
/// Mirrors the theme's persistence path rather than the keybind editor's:
/// a panel hotkey is a per-user preference, so it belongs in the user-level
/// config. `Config::save()` prefers the nearest project config, which would
/// confine the binding to one checkout and could write it into a tracked
/// file — exactly the problem that made the theme use `save_global`.
///
/// Failures are reported but never roll back the in-memory binding: the key
/// works for this session either way, and a user who cannot write their
/// config should still be able to use the panel they just bound.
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

/// Run the load a panel needs before it can be read.
///
/// A dock swaps slots, so the terminal can be revealed on an edge the keyboard
/// is not pointing at: visibility, not focus, is the rule. A visible terminal
/// with no live view starts or reattaches its shell; this is also the startup
/// seam used before the first frame.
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

/// Switch to `id`, binding the chat panel if needed.
///
/// Returns whether the requested panel is loaded. An empty hosted panel is
/// materialized on selection (see [`materialize_hosted_panel`]), but a box
/// that loads asynchronously stays open as a modal instead — callers must
/// not take panel focus behind it.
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
        // Binding the project is not loading it: without its channel list the
        // panel renders "Chat unavailable" beside a project it is in fact
        // bound to. `/chat` starts this from its own command, and selecting the
        // panel is the same act — so the panel works before any turn is sent,
        // which is the rule for a side panel.
        // Only when there is nothing to show: starting a history fetch over a
        // loaded view resets it to Loading, and a loading view is not
        // interactive, so re-selecting the panel would make a working chat
        // briefly unusable.
        // The Workspace view loads the selected project's history itself, and
        // a request started while that view owns the route is Workspace-scoped
        // — closing the view would cancel it. Leave the load to the owner.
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
    /// A live box was opened instead and owns the keyboard. Leave the
    /// current panel alone: focusing it would claim the badge and hint
    /// line while every key goes to the modal.
    BoxOpen,
}

/// Fill an empty hosted panel when it is selected, so `Shift+S` + `Enter`
/// is one step rather than "run the `/` command, then dock the box".
///
/// Only the command layer may do this: opening a box resolves projects,
/// reads snapshots and starts daemon work, all of which panels are barred
/// from. A panel with content already (or a bespoke panel) is untouched.
///
/// Returns `true` for every outcome, so the caller always selects `id`:
/// Keeps the column even for an asynchronous filler, because the *panel*
/// is what the user asked to look at. An asynchronous fill paints its
/// placeholder and records `App::dock_on_open`, so the finished box is adopted
/// into this column instead of flashing as a modal — and a box that belongs to
/// a different panel is docked into *that* one, never this one.
///
/// Whatever happened is recorded on the panel itself, so the column shows the
/// truth instead of a standing "nothing is loaded".
fn materialize_hosted_panel(app: &mut App, id: SidePanelId) -> bool {
    if app.panel_host.hosted_panel_has_content(id) != Some(false) {
        return true;
    }
    // The Workspace picker is a real list the host adopts directly. It
    // needs no modal and no async box: the catalog is already cached, so the
    // walk lands on content on the first frame.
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
    // A box is already open (the manager itself maps to no dock target, so
    // this is a real one). Leave it alone: adopting it here would steal a
    // box the user opened for another purpose.
    if app.dock_target().is_some() {
        return true;
    }
    // Every step of the walk starts a fresh intent: an older wait must not
    // adopt a box the user has since navigated away from.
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
        // The box is live and incomplete: adopting it would freeze it on its
        // spinner and cancel the load behind it, and it owns the keyboard.
        // The panel is still recorded as loading, so the moment the user looks
        // at *this* column instead of the box it says why it is empty rather
        // than claiming nothing was ever asked for.
        PanelFill::StillLoading => {
            app.panel_host
                .set_placeholder_state(id, PlaceholderState::Loading);
            // The load is live but its box is not built yet. The walk
            // keeps the column, and the box is docked into it the moment it
            // lands — a modal over the column the user just chose is the defect
            // this replaces.
            app.dock_on_open = Some(id);
            true
        }
        // A box opened, just not for this panel. It belongs to *that* panel, so
        // that is the one it is docked into; this column is then free to take
        // the selection.
        PanelFill::OpenedAs(other) => {
            app.dock_on_open = Some(other);
            true
        }
        // Not hosted, so no placeholder exists and nothing was attempted.
        PanelFill::Bespoke => true,
    }
}

/// Open the box that fills `id`, using the same seams as its `/` command, and
/// report what that actually did.
///
/// Synchronous snapshot boxes (context, logs, models, …) mount immediately and
/// are ready to adopt. Asynchronous ones (goal, doctor, plugins, …) only start
/// their load; their box opens later as a modal through the existing
/// completion path, where `L` docks it as before. Two arms mount a box *and*
/// start a load behind it (research runs, the Task view), so the box is live
/// but incomplete and must not be adopted. Panels that cannot act at all (a
/// plan panel with no pending confirmation, a security panel with no receipt,
/// a memory panel with no query) say so in the panel; compact instructions are
/// retained only when the operator needs a next step.
///
/// **Every arm returns its own outcome.** That is the contract: a caller must
/// never have to re-read `dock_target()` and guess. Two arms deliberately
/// pre-check a condition instead of trusting the helper to report it, and each
/// says which condition it mirrors — see `Tasks`, `Team`, and `Collaborators`.
///
/// Also the entry point for a bare `/agents`: the panel is loaded and focused
/// from the same `P::Agents` arm either way, so the slash command and
/// `Shift+L` cannot disagree about what the panel shows.
pub(crate) fn open_panel_box(app: &mut App, id: SidePanelId) -> PanelFill {
    use crate::app::Dialog;
    use SidePanelId as P;
    match id {
        // Bespoke panels are their own live surface, so there is nothing to
        // open and nothing to adopt. `materialize_hosted_panel` returns before
        // reaching these for a panel that is not hosted; the picker reaches
        // `Agents` directly, which is why that one still does its work.
        P::Session | P::Chat | P::Terminal | P::Help | P::Workspace => PanelFill::Bespoke,
        P::Tree => {
            app.open_dialog(Dialog::Tree);
            PanelFill::Filled
        }
        P::Sessions => {
            app.open_dialog(Dialog::Session);
            PanelFill::Filled
        }
        // `start_tasks_command` either starts the async schedule list, whose
        // box arrives from a completion, or lands on the project Task view —
        // a box that belongs to `TaskView` and is still loading. Both are
        // declared here rather than inferred from whichever box appeared.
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
        // Mirrors `show_collaborators`: it opens its box synchronously from
        // already-resolved presence state, but refuses without a project.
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
        // The browser mounts with `loading = true` and fills from the reply,
        // so the box is real and incomplete: adopting it here would pin the
        // panel to its spinner.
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
        // A box, not a bespoke panel: the roster is the very widget bare
        // `/agents` opens, so docking it is the ordinary hosted adopt and the
        // cursor travels with it. Loading happens before the push, so the first
        // frame already holds the rows.
        P::Agents => {
            if app.active_project_id().is_none() {
                PanelFill::Cannot("no active project")
            } else {
                // The box is pushed and `materialize_hosted_panel` adopts it, so
                // the panel and the box are one widget rather than two lists
                // that can disagree.
                if let Some(error) = crate::commands::agent_editor::open_agents_box(app) {
                    app.messages_state.toasts.error(&error);
                }
                PanelFill::Filled
            }
        }
        // Starts an async read whose box arrives from the reply, so the panel
        // shows progress until it does. It used to toast "Loading plugins…"
        // while the column said no Plugins existed anywhere.
        P::Plugins => {
            let has_manager = app.plugin_manager.is_some();
            crate::commands::plugin_management::show_plugins(app);
            if has_manager {
                PanelFill::Loading
            } else {
                PanelFill::Cannot("plugin manager unavailable")
            }
        }
        // Two branches behind one arm: without a daemon connection the helper
        // opens a box synchronously saying so, and with one it starts an async
        // read whose box arrives from the reply. Mirrors `start_show_team`.
        P::Team => {
            if app.active_project_id().is_none() {
                PanelFill::Cannot("no active project")
            } else {
                // Read the branch before dispatching, because the helper takes
                // the same one and returns nothing.
                let without_daemon = app.core_client.is_none();
                crate::commands::team::dispatch_team_command(app, "");
                if without_daemon {
                    PanelFill::Filled
                } else {
                    PanelFill::Loading
                }
            }
        }
        // Queue the read behind the shared session-create seam when needed.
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
        // Mounts the Task view and then refreshes it, so the box is real and
        // incomplete — the same shape as `Research`.
        P::TaskView => {
            crate::commands::work_orders::open_task_view(app, "tasks");
            PanelFill::StillLoading
        }
        // The daemon already answers a bare diff with the whole
        // working tree, so selecting the panel reads that change set. The
        // panel used to refuse for a file while the aggregate sat unrendered
        // on the wire.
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

/// Whether `action` is one of the Normal-mode-only gestures.
///
/// Re-exported from the input layer so the editor asks the same question
/// `App::on_key` already answers, instead of growing a second list that
/// could drift from the mode gate that makes the keys safe.
pub(crate) use crate::input::is_normal_only;

/// Apply one Normal-mode-only gesture.
///
/// The single dispatcher for the directionals and the panel manager, shared
/// by `App::on_key` and the editor buffer so `Shift+L` means the same thing
/// whether the keyboard is in the composer or in the editor. Returns `true`
/// when the gesture was handled.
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

/// Focus the active panel, if it can act. Reports why it could not rather
/// than leaving keys to a panel that would ignore them.
///
/// Taking focus also parks the composer's mode and switches the app to
/// Normal, because a panel is a Normal-mode surface and `App::on_key`
/// consults a focused panel *only* in Normal. Leaving the composer in
/// Insert while the panel holds the keyboard produced the worst possible
/// state: the badge and the hints said the panel had the keyboard, and
/// every key — including `Shift+H`, the way out — went to the composer
/// instead. That is what docking a box from Insert mode used to do.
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

/// Return focus to the composer, restoring whichever NOR/INS mode it had
/// before the panel took the keyboard.
///
/// Restoring rather than forcing Insert is what makes leaving a panel
/// feel like stepping back out of it: a user who was mid-sentence keeps
/// their caret, and one who was reading comes back to Normal.
pub(crate) fn blur_panel(app: &mut App) {
    app.panel_host.blur();
    restore_composer_mode_if_unfocused(app);
    sync_workspace_focus(app);
    if super::editor::is_editor_view_active(app) {
        crate::commands::workspace_changes::refresh(app);
    }
}

/// Focus the panel docked at `placement` — the pointer's answer to
/// `Shift+H/J/K/L`.
///
/// Goes through the same park/restore of the composer mode that
/// [`focus_panel`] owns, so a click and the keyboard cannot leave the composer
/// in different modes.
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

/// Resolve one directional gesture (`Shift+←/→/↑/↓`, `Shift+H/J/K/L`).
///
/// This is the single meaning of those eight keys across every surface. Two
/// things are read here rather than at each call site, and both come from
/// the one [`PanelPlacement`]:
///
/// * **A dockable box is open** → the gesture *moves the box* into the edge
///   the direction names, swapping whatever was there. "I opened `/chat` and
///   now I want it over there."
/// * **No box is open** → the direction is resolved against what is actually
///   on screen: a direction naming an edge that is showing a panel takes the
///   keyboard into it, the direction away from the selected edge returns to
///   the main buffer, and the remaining perpendicular directions cycle which
///   panel type is loaded.
///
/// The second bullet is why the host is consulted rather than a hardcoded
/// "right". With one right-hand column, `→` enters and `←` leaves; move the
/// panel left and those two swap; put a panel under the buffer and `↓`/`↑`
/// take over. Because the answer comes from the slots, a second column is
/// reachable with the same keys that moved the first one there — no new
/// gesture, and no second implementation of the old one.
///
/// A box calls this from its own Normal-mode handler (a modal short-circuits
/// key routing before the binding map runs); the main buffer arrives via the
/// [`InputAction`] arms in `App::on_key`.
///
/// ## The main buffer is a stop, not a gap
///
/// The second column is not "the other end of the line" from the first one —
/// the **main buffer sits between them**. So stepping away from a panel in a
/// direction that also names another populated edge lands on the buffer
/// first, and the *next* press in that same direction reaches the far edge.
/// With Terminal on the left and Chat on the right, two `Shift+H` from Chat
/// reach Terminal; one jumped straight over the buffer the user was sitting
/// in.
///
/// That is the whole difference between "go left" and "go to the left panel",
/// and it is why this asks *where the keyboard is* rather than which edge is
/// selected: the answer is a position on a line, not a pair of edges.
pub(crate) fn move_directionally(app: &mut App, dir: PanelDirection) {
    if app.dock_target().is_some() {
        dock_open_box(app, dir);
        return;
    }
    // `Up` names no edge — there is no top — so it can never be read as "the
    // panel is over there". That is what stops an empty column from shadowing
    // the way out of a bottom row.
    let named = PanelPlacement::named_by(dir);

    // Keyboard in the main buffer: the gesture steps *into* a populated edge.
    if !app.panel_host.is_focused() {
        if let Some(placement) = named.filter(|p| app.panel_host.is_visible_at(*p)) {
            app.panel_host.select_placement(placement);
            focus_side_panel(app);
            return;
        }
        // Nothing that way. The perpendicular gestures still walk the panel
        // list, so browsing from the buffer is not a dead end.
        if let Some(step) = app.panel_host.placement().cycle_step(dir) {
            step_panel(app, step);
        }
        return;
    }

    let placement = app.panel_host.placement();
    // Stepping *away* from this edge means the main buffer — always, even when
    // the far column has a panel on it. Routing past it made the buffer
    // invisible as a destination, so the one surface the user spends most of
    // their time could not be returned to by the gesture that names it.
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
    // Perpendicular to the placement axis, so the gesture is free to mean
    // "walk the panel list". `None` here would be the axis pair, already
    // answered above — one of the two branches always runs.
    if let Some(step) = placement.cycle_step(dir) {
        step_panel(app, step);
    }
}

/// Cycle the loaded panel type by `delta`, keeping focus where it was.
///
/// Selecting a panel does not seize the keyboard: the perpendicular gesture is
/// how a user walks the list while reading titles, and stealing the composer
/// mid-scroll would send their next keystroke to a panel they only looked at.
/// Focus follows only if it already had it.
///
/// Walking **loads** the panel it lands on. The list is the same registry the
/// manager shows, so a step and a manager commit must not disagree about what
/// a panel means: stopping on Terminal starts the shell it exists for,
/// selecting the file tree opens it, and Chat resolves its project. The walk
/// used to change only the slot, which landed on "Nothing loaded. Open it from
/// the panel manager" and told the user to make the trip the gesture was
/// supposed to save.
pub(crate) fn step_panel(app: &mut App, delta: i8) {
    if delta == 0 || SidePanelId::ALL.len() < 2 {
        return;
    }
    // One loader for every route. `select_panel` binds Chat's project, fills a
    // hosted panel from its own box and readies the terminal; going around it
    // is what left the walked-to panel inert.
    let len = SidePanelId::ALL.len();
    let current = app.panel_host.active().index() as i64;
    let next = (current + i64::from(delta)).rem_euclid(len as i64) as usize;
    let id = SidePanelId::from_index(next);
    select_panel(app, id);
    // Chat and Terminal are the two panels with an input surface, so a step
    // onto either takes the keyboard: a chat panel that says "press i to write"
    // must receive the key, and a terminal opens ready for its first command
    // (`apply_terminal_attach_finished` then focuses the PTY, so it lands INS).
    // Every other panel keeps the walk's no-seize rule — and a *programmatic*
    // selection, such as the Workspace view showing chat, is not a step and
    // must not seize the composer.
    if matches!(id, SidePanelId::Chat | SidePanelId::Terminal) {
        focus_panel(app);
    }
}

/// Dock the open box into the panel.
///
/// This is the multiplexer move: instead of "open the chat box, then separately
/// open the chat panel", the box is *moved* into the panel and the box goes
/// away. Both surfaces run the same [`crate::chat_browser`], so nothing
/// is lost in the transfer — only the frame it draws in changes.
///
/// `dir` names the edge that should receive it, and it always can: pointing a
/// panel at an edge that is not currently occupied **moves** it there and lets
/// the edge it left restore whatever it was showing. So `/chat` then `Shift+H`
/// walks a chat panel to the left column, and whatever was in the right column
/// comes back — including nothing at all, in which case that column simply
/// collapses.
///
/// The earlier behaviour here was to refuse a gesture naming an empty edge,
/// naming the key that worked instead. That was honest but a dead end: the
/// user had said where they wanted the panel, the frame had a perfectly good
/// place to put it, and the answer was "no". Swapping keeps the gesture
/// truthful — pushing a box left *moves* it left — which is the property that
/// made the refusal worth replacing rather than keeping.
pub(crate) fn dock_open_box(app: &mut App, dir: PanelDirection) {
    let Some(id) = app.dock_target() else {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["No panel for this box — open a panel-capable box first".to_string()],
        );
        return;
    };
    // Close first: `select_panel` reads sidebar visibility and focus, and a
    // box still mounted would keep claiming keys the panel is about to own.
    //
    // `close_dialog` hands back the component it unmounted. For a hosted
    // panel that component is the box itself — same filter, same cursor,
    // same scroll offset — so docking is a move rather than a re-open that
    // happens to look similar. `Help`, `Terminal` and `Chat` ignore the
    // returned component and rebuild from their own state, which is why a
    // `false` from `adopt` below is expected for them rather than a failure.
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

/// The edge a directional gesture names.
///
/// The gesture is literal — `Shift+H` means the left column — rather than
/// being reinterpreted through the selected edge's axis. That is the same
/// rule `move_directionally` uses when there is no box to dock, so the two
/// paths cannot disagree about what `H` means; and it is what makes pushing a
/// box to the far side work without the user first moving the panel there.
///
/// `Down` is the bottom row. `Up` names no edge — there is no top — so it
/// resolves to the current placement rather than inventing one: a user who
/// presses `Shift+K` with a box open gets the panel where it already is,
/// which is at least the reading they can act on.
fn edge_named_by(dir: PanelDirection, current: PanelPlacement) -> PanelPlacement {
    // One table, shared with the manager's own directional: `named_by` says
    // which edge a gesture means, and this only decides what the one gesture
    // that names no edge should do instead.
    PanelPlacement::named_by(dir).unwrap_or(current)
}

/// Move keyboard focus into the panel, on whichever side it is docked.
///
/// The gesture that reaches here is [`PanelPlacement::toward`], so under a
/// left placement it is `Shift+H` and under a bottom row `Shift+J` — the
/// meaning is the same, only the spelling moved with the panel.
///
/// Shows the panel when it is hidden rather than refusing: this gesture is
/// the direct way to reach the edge.
///
/// An empty hosted panel is materialized first, so this is the same one
/// step as picking it from the manager. A live-loading box stays open
/// instead and keeps the keyboard.
pub(crate) fn focus_side_panel(app: &mut App) {
    let placement = app.panel_host.placement();
    // Reveal it: the gesture is the direct way to reach this edge.
    app.panel_host.set_visible_at(placement, true);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    if select_panel(app, app.panel_host.active()) == SelectOutcome::BoxOpen {
        return;
    }
    focus_panel(app);
}

/// Move keyboard focus back to the main buffer.
///
/// The gesture that reaches here is [`PanelPlacement::away`] — `Shift+H` on a
/// right column, `Shift+L` on a left one, `Shift+K` under the buffer.
///
/// This also re-arms the composer for the agent session, because the chat
/// target is derived from panel focus rather than latched — so there is no
/// way to leave the panel still pointed at chat.
pub(crate) fn focus_main_buffer(app: &mut App) {
    blur_panel(app);
}

/// Dock the panel on `placement`, show it, and remember the choice.
///
/// Applies immediately; the rendered frame shows the panel's new placement.
///
/// The *panel* is left alone — switching sides is not a request to re-select
/// what this edge holds. What does change is the other edge: the panel this
/// one displaces is moved across and the edge left behind restores what it
/// was showing, so a user who walks a panel to the other side does not lose
/// whatever was in the way.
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

/// Step to the next placement. The manager's single layout key.
///
/// Carries the current panel across rather than only re-pointing the
/// gestures, so `p` and "choose a side" are the same act: a user stepping
/// through layouts is trying the panel on another edge, not parking it on
/// one and leaving an empty column behind.
pub(crate) fn cycle_panel_placement(app: &mut App) {
    app.panel_host.settle_temporary_layout();
    let panel = app.panel_host.active();
    let next = app.panel_host.cycle_placement();
    app.panel_host.dock(panel, next);
    app.ui_state.sidebar_visible = app.panel_host.any_visible();
    persist_panel_placement(app, next);
    load_visible_panel(app);
}

/// Write the panel placement back to the **global** config.
///
/// Same path and same reasoning as [`persist_panel_hotkeys`]: a layout is a
/// per-user preference, and `Config::save()` would confine it to one checkout
/// and could write it into a tracked file. A failure is reported but never
/// rolled back — the frame the user is looking at is already correct.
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

/// Hide or show the panel the user is actually looking at (`Ctrl+B`).
///
/// Scoped to the *selected* pane, not to a hardcoded right column: the same
/// key closes a left column or a bottom row, because what it closes is the
/// panel the keyboard can reach and the frame is drawing. A single-panel
/// host means there is nothing to disambiguate between yet — the seam is
/// placed here so adding a second one does not mean finding every call site
/// that had assumed "the right one".
///
/// Showing is never refused: this is the only key that reveals a hidden
/// panel, so a toast asking the user to press it again would be a loop. An
/// empty hosted panel is materialized first, which makes this the same single
/// step as choosing it from the manager.
pub(crate) fn toggle_selected_pane(app: &mut App) {
    let placement = app.panel_host.placement();
    if app.panel_host.is_visible_at(placement) {
        app.panel_host.set_visible_at(placement, false);
        // Only the edge that had the keyboard gives it up. Collapsing a
        // different column while the user is driving this one would strand
        // keys in a panel that is no longer on screen.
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

/// Route one key to the focused panel and apply any intent it emits.
///
/// Returns `true` when the panel consumed the key. A focused panel consumes
/// everything by contract — see `panels/mod.rs` for why a leak would submit
/// an agent turn.
/// Answer one key while yazi-style resize mode is armed, or while it is being
/// toggled. Returns whether the key was consumed.
///
/// Called from `App::on_key` ahead of the focused panel and ahead of the
/// binding map, for two reasons that make it impossible to place anywhere
/// else:
///
/// 1. A focused panel consumes every key it is shown, and `h`/`j`/`k`/`l` are
///    its cursor movements. Resizing below the panel would mean a panel that
///    silently ate the resize keys instead of moving.
/// 2. `Ctrl+N` has to work with the keyboard in the **main buffer** too. The
///    main buffer is the other half of the gesture — "make the chat column
///    slimmer" is `l` from the transcript, and it is the same border `h` grows
///    from the column's side.
///
/// Not routed through `TuiMsg`: every effect here is a synchronous frame
/// mutation, and routing it through the message bus would only add a second
/// spelling of "resize" for a key that has exactly one.
pub(crate) fn handle_panel_resize_key(app: &mut App, key: KeyEvent) -> bool {
    use crate::panel_resize::{apply_resize, resize_edge_of, resolve_resize};
    use crossterm::event::{KeyCode, KeyModifiers};

    // Toggle. `Ctrl+N` rather than a bare letter because `n` is NewSession, and
    // `Ctrl+N` was that too — the remap to a bare `n` is what freed the chord.
    if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('n') {
        let armed = app.panel_host.toggle_resizing();
        announce_resize(app, armed);
        return true;
    }

    if !app.panel_host.is_resizing() {
        return false;
    }

    // Three ways out, because the mode is modal and a mode with one exit key
    // is a trap. `Enter` is here as the "commit" spelling: resizing is
    // immediate, so the reader reaches for it out of habit and it costs
    // nothing.
    if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
        app.panel_host.set_resizing(false);
        announce_resize(app, false);
        return true;
    }

    let Some(edge) = resize_edge_of(key) else {
        // Anything else is routed normally. Resize mode owns exactly four
        // keys, and claiming more than it acts on would make the mode feel
        // like a trap rather than a layer.
        return false;
    };

    let subject = app.panel_host.resize_subject();
    let occupied = app.panel_host.occupied_placements();
    // A resize key naming a frame edge is *consumed and ignored* rather than
    // passed through: letting `l` reach the panel's cursor movement on some
    // rows and resize a border on others is what makes a mode feel haunted.
    if let Some(delta) = resolve_resize(subject, edge, &occupied) {
        apply_resize(&mut app.ui_state.layout, delta);
    }
    true
}

/// Name the mode and the way out, on a toast the reader cannot miss.
///
/// Resize mode moves borders with no other visible feedback beyond the frame
/// itself, and the frame is exactly what the reader is watching — so without a
/// line naming the exit keys, "nothing is happening" and "I am in a mode"
/// look identical.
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

/// Route one key to the focused panel. Runs after [`handle_panel_resize_key`],
/// which owns the modal resize layer.
pub(crate) fn handle_panel_key(app: &mut App, key: KeyEvent, action: Option<InputAction>) -> bool {
    if !app.panel_host.is_visible_at(app.panel_host.placement()) {
        return false;
    }
    // A focused panel must not swallow the only way back to the manager, so
    // the host answers the toggle itself. Committing to Chat needs a bound
    // project, which only this layer can resolve — so bind here, on the press
    // that opens the box, rather than on every keystroke.
    //
    // This is the one key a focused panel cannot own. With `Ctrl+Alt+W`
    // retired, `Shift+S` is the *only* spelling of the manager, so letting a
    // panel consume it would leave a user inside a panel with no way to
    // reach the switcher for it. Answering it here — ahead of the panel,
    // exactly like `Ctrl+B` and the directionals — is what keeps the
    // manager reachable from wherever the keyboard currently is.
    if action == Some(InputAction::OpenPanelManager) {
        // Toggle: pressing the key again with the manager up closes it,
        // rather than stacking a second copy of the same box.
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
    // Leaving the panel by *any* route hands the composer its mode back:
    // the gesture lands in `blur_panel`, but the host blurs directly for
    // the `Shift+Q` exit, so the restore has to happen here too or the exit
    // would drop the user into the composer in Normal whatever they were
    // doing before. `take()` makes this idempotent with `blur_panel`.
    restore_composer_mode_if_unfocused(app);
    sync_workspace_focus(app);
    match outcome {
        PanelKey::Intent(msg) => {
            app.process_msg(msg);
            true
        }
        PanelKey::Consumed => true,
        // The panel is a viewer and the key belongs to the composer. Routing
        // continues so the bottom prompt — which renders the active
        // `[BUILD]`/`[CHAT]` target — receives it.
        PanelKey::PassThrough => false,
    }
}

/// Whether the focused panel takes the keyboard in Insert mode.
///
/// See [`SidePanel::claims_insert_keys`](crate::panels::SidePanel::claims_insert_keys).
/// The context is built and dropped here so the query stays a single explicit
/// grant; the panel never sees `&App`.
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

/// Whether the focused panel inserts a bare space as text right now.
///
/// See [`SidePanel::claims_space_text`](crate::panels::SidePanel::claims_space_text).
/// The context is built and dropped here so the query stays a single explicit
/// grant; the panel never sees `&App`.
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

/// The rect the selected edge painted on the last frame.
///
/// The key path has no frame of its own, so it reads the one the render wrote.
/// `sidebar_area` is deliberately not used: it is `Some` only while the
/// **Session** panel holds the edge, so every other panel was handed a 0×0
/// area. A list that measured its window from that computed a one-row viewport
/// and pinned `j` to the top row — the selection could not move down the list.
fn painted_panel_area(app: &App) -> Option<ratatui::layout::Rect> {
    app.panel_areas
        .iter()
        .find(|(placement, _)| *placement == app.panel_host.placement())
        .map(|(_, rect)| *rect)
}

/// Build the render/key context for the active panel.
///
/// Takes the fields it needs rather than `&mut App`: the host mutates
/// `panel_host` while the context borrows `sidebar`/`chat`, so the two
/// borrows must stay disjoint. Every field is an explicit grant — there is
/// no `&App` here on purpose, because a panel that could see the whole app
/// could reach a locator or a client, and the point of this boundary is
/// that it cannot.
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
        // Display-only clock for composing-lease expiry. No I/O, and it
        // never feeds back into a request.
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
        // Supplied by the caller: it holds `panel_host` mutably while the
        // context is alive, so the host's focus flag cannot be read here.
        focused,
        input_mode,
        // Presentation only, read from the one frame clock rather than from
        // the caller: this context exists for key routing, and a phase a key
        // path could influence would be a phase a keystroke could move.
        caret_blink_on: crate::components::spinner::cursor_blink_visible_now(),
    }
}

/// Keep `WorkspaceFocus` reporting which side owns the keyboard.
///
/// The Workspace view renders a focus hint from this and its `Esc` arm
/// branches on it, so it is a view of the host's state rather than an
/// independent second focus owner.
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
///
/// Called when the chat projection is cleared so a composer buffer cannot
/// outlive the data it was composed against.
pub(crate) fn reset_chat_panel(app: &mut App) {
    app.panel_host.chat_panel_mut().reset();
    app.panel_host.chat_panel_mut().set_bound(false);
}

pub(crate) fn dispatch_panels(app: &mut App) {
    close_command_mode(app);
    // The second spelling of `⇧S`. `⇧S` is a Normal-mode
    // gesture, so with `Ctrl+Alt+W` retired it was the *only*
    // way into the manager while composing — and there the key
    // is the letter `S` and must stay typeable. A slash
    // command is typed, not chorded, so it opens the same box
    // from Insert as well.
    crate::commands::panels::open_panel_manager(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The walk never refuses the column. Every selectable panel keeps
    /// the selection, whatever its fill did, because the *panel* is what the
    /// user asked to look at.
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

    /// A box that arrives for the panel the walk selected is docked into
    /// it, so the box never sits over the column as a modal.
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

    /// A box belonging to a *different* panel is left alone, because
    /// adopting it would put one panel's content in another's column.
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

    /// The left toggle materializes Repos when the edge starts collapsed, and
    /// the second press restores that exact collapsed state.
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
        // A mounted box means the hosted Repos panel cannot be filled; the
        // temporary override must not strand a blank slot.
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
