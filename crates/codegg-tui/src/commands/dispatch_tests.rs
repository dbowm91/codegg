//! The built-in dispatcher's family delegation.
//!
//! `App::dispatch_builtin_command` is a delegation match: every arm calls the
//! one family function that owns its body. These tests pin the properties the
//! split must not change — every variant reaches a handler, the argument is
//! normalised once, an empty or whitespace-only argument is the same argument,
//! and a check that ran before an effect still runs before it.

use crate::app::App;
use crate::command::all_builtin_variants;
use crate::command::BuiltinSlashAction as B;

/// A fixture with the command channel a running TUI always has.
///
/// Without it every arm takes its no-daemon fallback, which is not the path a
/// user exercises. `current_thread` keeps the spawned completions queued
/// rather than run, so a dispatched command is observed at its entry point.
fn fixture() -> App {
    let mut app = App::new_for_testing("/tmp".into());
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    app.tui_cmd_tx = Some(tx);
    app.tui_cmd_rx = Some(rx);
    app
}

/// The same fixture, with a session bound.
///
/// Session-scoped commands refuse on a sessionless frontend (the reachability
/// loop below proves each refusal is silent), so a fixture with no session
/// cannot see what they do when one is bound. This one can, and it is what the
/// reachability loop uses: a command that reaches its handler must leave a
/// trace, and most of them need a session to reach it at all.
fn fixture_with_session() -> App {
    let mut app = fixture();
    app.session_state.session = Some(codegg::session::Session {
        id: "fixture-session".into(),
        project_id: "fixture-project".into(),
        workspace_id: Some("fixture-workspace".into()),
        directory: "/tmp".into(),
        ..Default::default()
    });
    // The active tab carries the daemon-typed ids that `active_project_id`,
    // `active_workspace_id` and `active_session_id` read. `new_for_testing`
    // leaves all three `None`, so a session-scoped command that resolves its
    // scope from the tab finds nothing to address.
    if let Some(tab) = app.project_tabs.active_mut() {
        tab.project_id = Some("fixture-project".into());
        tab.workspace_id = Some("fixture-workspace".into());
        tab.session_id = Some("fixture-session".into());
    }
    app
}

/// Every observable a dispatched command can leave behind.
///
/// Deliberately wider than the three fields the teardown touches: an action
/// that changes any of them has reached a handler, and two dispatches that
/// produce the same `Effect` are indistinguishable to a caller.
#[derive(Debug, PartialEq, Eq)]
struct Effect {
    toasts: Vec<String>,
    dialog: String,
    dialog_open: bool,
    info_lines: Vec<String>,
    pending_logs_view: String,
    command_mode: bool,
    prompt: String,
    completions: bool,
    queued: Vec<String>,
    running: bool,
    fullscreen: bool,
    tasks: usize,
    timestamps: bool,
    /// The selected side panel. `/toast` and `/tasks` open one, and the
    /// pending-view field alone does not prove it: selecting the panel
    /// consumes that field, so `pending_logs_view` returns to `None` either
    /// way. The panel is where the message actually lands.
    panel: String,
    tts: bool,
    /// The active editor profile on both the UI and editor surfaces.
    vim_mode: (bool, bool),
}

fn effect(app: &mut App) -> Effect {
    let mut queued = Vec::new();
    if let Some(rx) = app.tui_cmd_rx.as_mut() {
        while let Ok(command) = rx.try_recv() {
            queued.push(format!("{command:?}"));
        }
    }
    Effect {
        toasts: app
            .messages_state
            .toasts
            .iter()
            .map(|toast| toast.message.clone())
            .collect(),
        dialog: format!("{:?}", app.ui_state.dialog),
        dialog_open: app.ui_state.dialog.is_open(),
        info_lines: app
            .focus_manager
            .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
                dialog.content_lines().to_vec()
            })
            .unwrap_or_default(),
        pending_logs_view: format!("{:?}", app.pending_logs_view),
        command_mode: app.ui_state.command_mode,
        prompt: app.prompt_state.prompt.get_text(),
        completions: app.prompt_state.show_completions,
        queued,
        running: app.ui_state.running,
        fullscreen: app.ui_state.fullscreen,
        tasks: app.task_registry.active_count(),
        timestamps: app.ui_state.show_timestamps,
        panel: format!("{:?}", app.panel_host.active()),
        tts: app.ui_state.tts_enabled,
        vim_mode: (app.ui_state.vim_mode, app.editor_state.vim_mode),
    }
}

fn dispatch(action: B, argument: Option<&str>) -> Effect {
    let mut app = fixture();
    app.dispatch_builtin_command(action, argument);
    effect(&mut app)
}

fn toast_lines(effect: &Effect) -> String {
    effect.toasts.join("\n")
}

fn displayed_text(effect: &Effect) -> String {
    effect
        .toasts
        .iter()
        .chain(&effect.info_lines)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn close_command_mode_clears_all_three_fields() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ui_state.command_mode = true;
    app.prompt_state.prompt.insert_char('/');
    app.prompt_state.show_completions = true;

    super::close_command_mode(&mut app);

    assert!(!app.ui_state.command_mode, "command mode must close");
    assert!(
        app.prompt_state.prompt.get_text().is_empty(),
        "the typed line must be cleared, not left for the composer to run again"
    );
    assert!(
        !app.prompt_state.show_completions,
        "the completion popup must hide with the palette"
    );
}

/// The actions that legitimately change nothing on a frontend with no daemon.
///
/// `/network` with no argument refreshes the daemon-owned policy snapshot;
/// with no core connection there is nothing to refresh and nothing to report.
/// Recording it is not the same as asserting a no-op: the reachability loop
/// also fails when a recorded action starts changing state, so an entry cannot
/// outlive the condition that justified it.
const DAEMON_ONLY_NO_EFFECT: &[(&str, &str)] = &[(
    "Network",
    "an empty /network refreshes the daemon policy snapshot, and no core \
     connection means there is nothing to refresh",
)];

/// The actions that legitimately change nothing when no turn is in flight.
///
/// `/stop` and `/start` address a turn; the fixture has none running, so both
/// refuse before they do anything. They used to answer with a toast
/// ("Nothing to stop - the agent is not working"), which the
/// notification-surface workstream removed: the turn state is already on
/// screen, and the request was the user's own. Silence is the design, not an
/// omission — an entry here still fails the loop once the action starts
/// changing state.
const IDLE_TURN_NO_EFFECT: &[(&str, &str)] = &[
    (
        "Stop",
        "stopping a turn needs a turn in flight, and the idle state is the visible \
         explanation for the refusal",
    ),
    (
        "StartTurn",
        "carrying on needs a stopped turn, and there is none to carry on from",
    ),
];

/// The actions that legitimately change nothing on the fixture's starting profile.
///
/// The fixture starts in the Helix profile, so `/helix` is idempotent: it
/// rewrites the same bindings and help lines and has no open editor to
/// annotate. `/vim` is its observable counterpart.
const PROFILE_ALREADY_ACTIVE_NO_EFFECT: &[(&str, &str)] = &[(
    "Helix",
    "the fixture already uses the Helix profile and has no open editor, so \
     switching to Helix is idempotent",
)];

/// The actions that legitimately change nothing in this fixture.
///
/// Each needs a surface the fixture does not own: an observation in flight, a
/// daemon-supplied chat binding, or a transcript with content in it. They all
/// ended in a toast once, and that toast was the only thing they wrote — which
/// is why the notification-surface workstream removed it and why this fixture
/// stopped seeing them. An entry still fails the loop once the action starts
/// changing state, so a record cannot outlive the limitation that justified
/// it.
const SURFACE_NOT_IN_THIS_FIXTURE: &[(&str, &str)] = &[
    (
        "StopObserving",
        "there is no observation to stop, and the stopped state is the visible \
         explanation",
    ),
    (
        "ChatSync",
        "the chat surface is bound to a project chat target, which is a daemon \
         binding this fixture has none of",
    ),
    (
        "ChatRead",
        "reading chat needs the same daemon-supplied chat target as ChatSync",
    ),
    (
        "ExpandAllDisclosures",
        "expanding every disclosure needs a transcript with a disclosure in it, \
         and this fixture's transcript is empty",
    ),
];

#[tokio::test]
async fn every_builtin_action_reaches_a_handler() {
    let baseline = effect(&mut fixture_with_session());
    for action in all_builtin_variants() {
        let name = format!("{action:?}");
        let mut app = fixture_with_session();
        app.dispatch_builtin_command(action, None);
        let observed = effect(&mut app);
        match DAEMON_ONLY_NO_EFFECT
            .iter()
            .chain(IDLE_TURN_NO_EFFECT.iter())
            .chain(PROFILE_ALREADY_ACTIVE_NO_EFFECT.iter())
            .chain(SURFACE_NOT_IN_THIS_FIXTURE.iter())
            .find(|(recorded, _)| *recorded == name)
        {
            Some((_, reason)) => assert_eq!(
                observed, baseline,
                "{name} is recorded as having no effect ({reason}) but now changes state; \
                 drop the record"
            ),
            None => assert_ne!(
                observed, baseline,
                "{name} left the fixture exactly as it found it, so nothing handled it"
            ),
        }
    }
}

#[tokio::test]
async fn empty_and_whitespace_arguments_dispatch_identically() {
    let actions = [
        B::Skill,
        B::Edit,
        B::OpenDocument,
        B::Revert,
        B::Terminal,
        B::Plugin,
        B::Search,
        B::Tool,
        B::Habit,
        B::Chat,
    ];
    for action in actions {
        let name = format!("{action:?}");
        let absent = dispatch(action, None);
        let empty = dispatch(action, Some(""));
        let whitespace = dispatch(action, Some("   \t "));
        assert_eq!(absent, empty, "{name}: None and \"\" must be one argument");
        assert_eq!(
            absent, whitespace,
            "{name}: a whitespace-only argument is empty after normalisation"
        );
    }
}

#[tokio::test]
async fn an_empty_argument_refuses_before_the_effect_and_a_valid_one_performs_it() {
    // `/loop` checks the interval before it enqueues the schedule. The check
    // must still run *before* the effect: an empty argument queues nothing,
    // and a real interval reaches the same enqueue point it always did.
    let refused = dispatch(B::Loop, Some(""));
    assert!(
        refused.queued.is_empty(),
        "an empty interval must not reach the scheduler"
    );
    assert!(
        refused.dialog_open,
        "a missing interval opens its persistent usage dialog"
    );
    assert!(
        refused
            .info_lines
            .join("\n")
            .contains("Usage: /loop <interval>"),
        "the refusal remains readable in the usage dialog, got {:?}",
        refused.info_lines
    );

    let accepted = dispatch(B::Loop, Some("5m \"check status\""));
    assert_eq!(
        accepted.queued.len(),
        1,
        "a valid interval queues exactly one command"
    );
    assert!(
        accepted.queued[0].contains("TaskSchedule { interval_secs: 300"),
        "the queued command is the schedule for the typed interval: {:?}",
        accepted.queued
    );
    assert!(
        toast_lines(&accepted).is_empty(),
        "the accepted path does not warn"
    );

    // The same shape holds for the other guards that precede an effect.
    for (action, argument, usage) in [
        (B::Revert, None, "Usage: /revert <path>"),
        (B::Plugin, Some("install"), "Usage: /plugin install <path>"),
        (
            B::Plugin,
            Some("enable"),
            "Usage: /plugin enable <plugin-id-or-name>",
        ),
        (B::Habit, Some("dismiss"), "Usage: /habit dismiss <id>"),
    ] {
        let refused = dispatch(action, argument);
        assert!(
            refused.queued.is_empty(),
            "{action:?} must refuse before it enqueues anything"
        );
        assert!(
            displayed_text(&refused).contains(usage),
            "{action:?} must explain the missing argument on its visible surface: \
             toasts={:?}, info={:?}",
            refused.toasts,
            refused.info_lines
        );
    }
}

#[tokio::test]
async fn one_representative_command_per_family_reaches_its_stated_state() {
    // Agent management: bare `/agents` pops out the **box** (ADR-0078 / D5).
    let mut app = fixture_with_session();
    let agent_before = app.agent_state.current_agent;
    app.dispatch_builtin_command(B::Agents, None);
    let selected = effect(&mut app);
    assert!(
        selected.dialog_open,
        "bare /agents manages agents; it pops out the agents box"
    );
    assert_eq!(
        selected.dialog, "Agents",
        "the box that opens is the agents surface"
    );
    assert_eq!(
        app.agent_state.current_agent, agent_before,
        "opening the management surface must not select an agent (M004 I1)"
    );

    // Transcript toggles. `show_timestamps` starts off, so the command turns
    // it on — the toggle is the observable, not a fixed literal.
    let timestamps = dispatch(B::Timestamps, None);
    assert!(timestamps.timestamps, "/timestamps shows them on first use");
    assert!(
        timestamps.toasts.is_empty(),
        "the visible timestamp state is enough; a direct action must not toast its acknowledgement"
    );

    // Appearance: `/tui` toggles fullscreen rather than opening anything.
    let tui = dispatch(B::Tui, None);
    assert!(tui.fullscreen, "/tui enters fullscreen from the default");
    assert!(
        tui.toasts.is_empty(),
        "the fullscreen state is already visible; a direct action must not toast its acknowledgement"
    );

    // Diagnostics: `/doctor` is a daemon round-trip, not a local render.
    let doctor = dispatch(B::Doctor, None);
    assert_eq!(doctor.queued.len(), 1, "/doctor queues exactly one command");
    assert!(
        doctor.queued[0].contains("RunDoctor"),
        "the queued command is the doctor run: {:?}",
        doctor.queued
    );

    // Chat: without a project the command refuses rather than guessing one.
    let chat = dispatch(B::Chat, Some("send hello"));
    assert!(chat.queued.is_empty(), "no project means no chat send");
    assert!(
        chat.toasts.is_empty(),
        "a direct /chat-send with no project must not create a transient toast"
    );

    // Editor: `/open` with no path keeps the composer's key.
    let open = dispatch(B::OpenDocument, None);
    assert!(open.queued.is_empty(), "an empty /open issues no open");
    assert!(
        open.toasts.is_empty(),
        "the usage belongs in the persistent dialog, not a toast: {:?}",
        open.toasts
    );
    assert!(
        displayed_text(&open).contains("Usage: /open <project-relative path>"),
        "the usage dialog is the whole effect: {:?}",
        open.info_lines
    );

    // Tasks: `/schedules` asks the scheduler for the low-level list.
    let schedules = dispatch(B::Schedules, None);
    assert_eq!(schedules.queued.len(), 1, "/schedules queues one command");
    assert!(
        schedules.queued[0].contains("ListTasks"),
        "the queued command lists the schedules: {:?}",
        schedules.queued
    );
}

#[tokio::test]
async fn a_refused_command_spawns_no_task() {
    // The dispatcher is synchronous and a family function may not spawn a task
    // the arm did not spawn. A refused `/revert` returned before any effect in
    // the pre-split code; it must still do so now.
    let mut app = fixture();
    app.dispatch_builtin_command(B::Revert, None);
    assert_eq!(
        app.task_registry.active_count(),
        0,
        "a refused /revert spawns no task"
    );
}
