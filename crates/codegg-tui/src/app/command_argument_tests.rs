//! The slash-command argument contract.
//!
//! A slash command's argument is extracted **once**, where the typed line is
//! resolved to a registry entry. A handler receives the argument and nothing
//! else: never the typed line, never an argument that still starts with the
//! command's own name — or with one of its aliases.

use super::App;
use crate::app::commands::TuiCommand;

/// Dispatch a typed line the way the composer does.
///
/// The registry resolves the spelling the user typed, and the command
/// receives the line as typed. Everything after the spelling is the
/// command's argument, and the argument is what the handler must see.
fn dispatch_typed(app: &mut App, line: &str) {
    let name = line
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_start_matches('/');
    let cmd = app
        .command_registry
        .find_by_name_or_alias(name)
        .expect("the command is registered")
        .clone();
    app.dialog_state.command_palette.query = line.to_string();
    app.execute_command(&cmd, Some(line));
}

/// The next command the handler queued.
fn take_command(app: &mut App) -> TuiCommand {
    app.tui_cmd_rx
        .as_mut()
        .expect("a command channel")
        .try_recv()
        .expect("the handler queued a command")
}

/// Every toast message currently on screen.
fn toast_messages(app: &App) -> Vec<String> {
    app.messages_state
        .toasts
        .iter()
        .map(|toast| toast.message.clone())
        .collect()
}

fn info_dialog_text(app: &App) -> String {
    app.focus_manager
        .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
            dialog.content_lines().join("\n")
        })
        .unwrap_or_default()
}

#[test]
fn search_receives_the_argument_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    dispatch_typed(&mut app, "/search needle");
    assert_eq!(
        app.messages_state.messages.search_query.as_deref(),
        Some("needle"),
        "the transcript search must run on the argument, not on the typed line"
    );
}

/// `/Edit` is a parent whose verbs take the argument, so the
/// checkpoint id has to survive both extractions — the command spelling and
/// the verb — and reach the handler alone.
#[test]
fn edit_undo_receives_the_checkpoint_id_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ensure_tui_cmd_channel();
    app.session_state.session = Some(codegg::session::Session {
        id: "fixture-session".into(),
        project_id: "fixture-project".into(),
        workspace_id: Some("fixture-workspace".into()),
        directory: "/tmp".into(),
        ..Default::default()
    });
    if let Some(tab) = app.project_tabs.active_mut() {
        tab.workspace_id = Some("fixture-workspace".into());
        tab.session_id = Some("fixture-session".into());
    }
    dispatch_typed(&mut app, "/edit undo checkpoint-7");
    let command = take_command(&mut app);
    assert!(
        matches!(
            &command,
            TuiCommand::EditUndo { checkpoint_id, .. } if checkpoint_id == "checkpoint-7"
        ),
        "the undo must carry the checkpoint id, not the typed line: {command:?}"
    );
}

#[test]
fn memory_search_receives_the_query_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ensure_tui_cmd_channel();
    dispatch_typed(&mut app, "/memory search needle");
    let command = take_command(&mut app);
    assert!(
        matches!(&command, TuiCommand::MemorySearch { query } if query == "needle"),
        "the memory search must carry the query, not the typed line: {command:?}"
    );
}

#[test]
fn memory_remember_receives_the_text_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ensure_tui_cmd_channel();
    dispatch_typed(&mut app, "/memory remember the milk");
    let command = take_command(&mut app);
    assert!(
        matches!(&command, TuiCommand::MemoryRemember { text } if text == "the milk"),
        "the memory write must carry the text, not the typed line: {command:?}"
    );
}

#[test]
fn memory_forget_receives_the_id_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ensure_tui_cmd_channel();
    dispatch_typed(&mut app, "/memory forget habit-7");
    let command = take_command(&mut app);
    assert!(
        matches!(&command, TuiCommand::MemoryForget { id } if id == "habit-7"),
        "the memory forget must carry the id, not the typed line: {command:?}"
    );
}

#[test]
fn memory_list_without_daemon_does_not_read_a_tui_local_store() {
    let mut app = App::new_for_testing("/tmp".into());
    dispatch_typed(&mut app, "/memory list");
    let messages = toast_messages(&app);
    assert!(
        messages
            .iter()
            .any(|message| message.contains("Core unavailable")),
        "memory commands must require the daemon-owned store: {messages:?}"
    );
}

#[test]
fn habit_dismiss_receives_the_id_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ensure_tui_cmd_channel();
    dispatch_typed(&mut app, "/habit dismiss habit-7");
    let command = take_command(&mut app);
    assert!(
        matches!(&command, TuiCommand::HabitDismiss { id } if id == "habit-7"),
        "the dismissal must carry the habit id, not the typed line: {command:?}"
    );
}

#[test]
fn habits_receives_the_ready_filter_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ensure_tui_cmd_channel();
    dispatch_typed(&mut app, "/habit ready");
    let command = take_command(&mut app);
    assert!(
        matches!(&command, TuiCommand::HabitList { ready_only: true }),
        "the ready filter must survive the extraction: {command:?}"
    );
}

#[test]
fn open_receives_the_path_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    dispatch_typed(&mut app, "/open src/lib.rs");
    let messages = toast_messages(&app);
    // The path has to reach the handler as a workspace-relative path. The
    // assertion is anchored on a positive outcome — the command reported a
    // document-open diagnostic — and it rules out the path refusal: a path
    // that still carries the command name is absolute, and the handler
    // refuses it before it reaches the project context.
    assert!(
        messages
            .iter()
            .any(|m| m.contains("Cannot open document") && !m.contains("not absolute")),
        "the path must reach the handler as a workspace-relative path: {messages:?}"
    );
}

#[test]
fn loop_receives_the_interval_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    app.ensure_tui_cmd_channel();
    dispatch_typed(&mut app, "/loop 5m \"check status\"");
    let command = take_command(&mut app);
    assert!(
        matches!(
            &command,
            TuiCommand::TaskSchedule { interval_secs: 300, message } if message == "check status"
        ),
        "the schedule must carry the interval and the message: {command:?}"
    );
}

/// The review reads its candidate from the daemon, so an
/// empty id is refused with the usage and a real id reaches the daemon path.
#[test]
fn review_change_without_an_id_reports_the_usage() {
    let mut app = App::new_for_testing("/tmp".into());
    dispatch_typed(&mut app, "/review-change");
    assert_eq!(
        app.ui_state.dialog,
        crate::app::Dialog::Usage,
        "an empty id opens the Usage dialog"
    );
    let usage = info_dialog_text(&app);
    assert!(
        usage.contains("Usage: /review-change"),
        "an empty id must be refused with the usage: {usage:?}"
    );
    assert!(
        toast_messages(&app).is_empty(),
        "the usage belongs in the persistent dialog, not a toast"
    );
}

#[test]
fn review_change_receives_the_id_without_the_command_name() {
    let mut app = App::new_for_testing("/tmp".into());
    dispatch_typed(&mut app, "/review-change cand-1");
    let messages = toast_messages(&app);
    assert!(
        messages.iter().any(|m| m.contains("daemon is unavailable")),
        "the id must reach the daemon path rather than the usage refusal: {messages:?}"
    );
    assert!(
        !messages.iter().any(|m| m.contains("Usage: /review-change")),
        "the id must be consumed as the preview id: {messages:?}"
    );
}

#[test]
fn review_change_alias_receives_the_same_id() {
    let mut app = App::new_for_testing("/tmp".into());
    dispatch_typed(&mut app, "/preview-review cand-1");
    let messages = toast_messages(&app);
    assert!(
        messages.iter().any(|m| m.contains("daemon is unavailable")),
        "the alias must resolve to the same command and lose its own token: {messages:?}"
    );
    assert!(
        !messages.iter().any(|m| m.contains("Usage: /review-change")),
        "the alias must lose its own token too: {messages:?}"
    );
}

#[test]
fn theme_alias_receives_the_subcommand() {
    let mut app = App::new_for_testing("/tmp".into());
    dispatch_typed(&mut app, "/theme list");
    // The list is a report, not an echo of the press: it opens the usage
    // dialog, which stays readable, instead of a three-second box.
    assert_eq!(
        app.ui_state.dialog,
        crate::app::Dialog::Usage,
        "/theme list output belongs in the persistent usage dialog"
    );
    let listed = app
        .focus_manager
        .with_component::<crate::components::dialogs::info::InfoDialog, _>(|dialog| {
            dialog.content_lines().join("\n")
        })
        .expect("the theme list should be mounted in an InfoDialog");
    assert!(
        listed.contains("Themes:"),
        "the alias must resolve to the same command and lose its own token, got: {listed:?}"
    );
}
