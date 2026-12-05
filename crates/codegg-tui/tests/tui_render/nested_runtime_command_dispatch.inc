//! A TUI command must not enter the runtime from inside it.
//!
//! The TUI event loop is awaited inside `#[tokio::main(flavor =
//! "multi_thread")]` (`crates/codegg-cli/src/main.rs`), so the whole loop runs with the
//! runtime context **entered**. A synchronous command handler that then
//! called `Handle::block_on` panicked with *"Cannot start a runtime from
//! within a runtime"* and took the whole process down.
//!
//! These tests drive the command path the way production does — through
//! `App::on_key`, inside a future that a real `Runtime::block_on` polls —
//! because the defect lives in the *composition* of the entry path and the
//! handler. Entering the runtime with `Runtime::enter()` alone would not
//! reproduce it: `enter()` sets the current *handle* but not the entered
//! flag, so a nested `block_on` succeeds there and panics in production.
//! That is why the driving future below is polled by `block_on` and not by
//! `enter()`.
//!
//! Commands that perform async work are asserted to enqueue their typed
//! effect on the shared bounded channel the production event loop consumes.

use std::sync::Arc;

use codegg::config::schema::LspConfig;
use codegg::lsp::config_lsp_to_egglsp;
use codegg::lsp::service::LspService;
use codegg::tool::lsp::LspTool;
use codegg_tui::app::App;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn sample_lsp_tool() -> Arc<LspTool> {
    let service = LspService::new_arc(config_lsp_to_egglsp(LspConfig::default()));
    Arc::new(LspTool::new(service))
}

/// Type `text` one key at a time, the way a terminal delivers it.
fn type_text(app: &mut App, text: &str) {
    for ch in text.chars() {
        app.on_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
}

fn press_enter(app: &mut App) {
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
}

fn toast_messages(app: &App) -> Vec<String> {
    app.messages_state
        .toasts
        .iter()
        .map(|toast| toast.message.clone())
        .collect()
}

/// Everything the app has said, from whichever surface is carrying it.
///
/// `/lsp-doctor`'s output length is data-dependent: `show_short_or_info` toasts
/// a short report and opens a scrollable `InfoDialog` for a long one. The
/// doctor report is a multi-section document, so the dialog is the surface it
/// lands on — but the property worth asserting is "the report reached the
/// operator", not "the report was short enough to be a toast". Reading both
/// surfaces asserts the former without quietly assuming the latter.
fn reported_text(app: &App) -> String {
    let mut parts: Vec<String> = toast_messages(app);
    if let Some(lines) = app
        .focus_manager
        .with_component::<codegg_tui::components::dialogs::info::InfoDialog, _>(|dialog| {
            dialog.content_lines().to_vec()
        })
    {
        parts.push(lines.join("\n"));
    }
    parts.join("\n")
}

fn assert_lsp_servers_request_queued(app: &mut App) {
    let mut requested = false;
    while let Ok(command) = app
        .tui_cmd_rx
        .as_mut()
        .expect("test should install the production TUI command channel")
        .try_recv()
    {
        if matches!(command, codegg_tui::app::TuiCommand::LspServersRequested) {
            requested = true;
        }
    }
    assert!(
        requested,
        "the LSP servers request must be queued on the shared command channel"
    );
    assert!(
        toast_messages(app)
            .iter()
            .all(|message| message != "Internal error: command channel unavailable"),
        "the command should not report that its production channel is missing"
    );
}

/// `/lsp servers` schedules its LSP request from inside the event loop's
/// runtime without falling into the test constructor's absent-channel path.
#[test]
fn lsp_servers_command_queues_inside_the_event_loop_runtime() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.lsp_tool = Some(sample_lsp_tool());
        app.ensure_tui_cmd_channel();

        type_text(&mut app, "/lsp servers");
        press_enter(&mut app);
        assert_lsp_servers_request_queued(&mut app);

        assert!(!app.ui_state.command_mode);
    });
}

/// The same command with a form and an argument: both are read from the
/// command palette's query, so the whole fold and dispatch path is exercised.
///
/// The argument deliberately does **not** start with `/`. The completion
/// popup's filter is the text from the last `/`, so an argument containing
/// one would retarget the filter at the path and the popup would resolve the
/// command from its own best fuzzy row — a different command. An argument
/// with a space in it and no slash keeps the filter on the whole query, which
/// no command name can match, so Enter falls back to the leading token,
/// exactly as `handle_command_key` documents.
#[test]
fn lsp_root_command_with_an_argument_completes_inside_the_event_loop_runtime() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.lsp_tool = Some(sample_lsp_tool());

        type_text(&mut app, "/lsp root test.rs");
        press_enter(&mut app);

        let reported = reported_text(&app);
        assert!(
            reported.contains("Root diagnosis for: test.rs"),
            "/lsp root must diagnose the argument it was given, got: {reported:?}"
        );
        assert!(
            !reported.contains("Usage: /lsp"),
            "a supplied argument must not fall through to the usage hint: {reported:?}"
        );
    });
}

/// `/worktree` routes without blocking when invoked from the event-loop runtime.
///
/// The command is a worktree picker, not a deep link: bare `/worktree` puts
/// its own box on the modal stack and leaves the project surface closed, and
/// the list read it starts is an async task rather than a wait on the runtime
/// handle the defect used.
#[test]
fn worktree_command_routes_without_waiting_on_a_runtime_handle() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let workspace = std::env::temp_dir().join("codegg-c001-worktree-probe");
        let mut app = App::new_for_testing(workspace.to_string_lossy().to_string());

        type_text(&mut app, "/worktree");
        press_enter(&mut app);

        assert_eq!(
            app.ui_state.dialog,
            codegg_tui::app::Dialog::WorktreePicker,
            "/worktree must open its own picker"
        );
        assert!(
            app.dialog_state.workspace_dashboard.is_none(),
            "/worktree must not open the Workspace dashboard"
        );
        assert!(
            !matches!(
                app.ui_state.routes.current(),
                codegg_tui::route::Route::Workspace
            ),
            "/worktree must not route to the Workspace dashboard"
        );
        let picker = app
            .dialog_state
            .worktree_picker
            .as_ref()
            .expect("the picker state must exist once its read is in flight");
        assert!(
            picker.request_id.is_some(),
            "the list read must be issued as a task, not waited on inline"
        );
        assert!(toast_messages(&app).is_empty(), "/worktree must not toast");
        assert!(!app.ui_state.command_mode, "command mode must be exited");
    });
}

/// An async command must leave the session usable: the composer still accepts
/// text and the buffer is intact after the request is queued.
#[test]
fn lsp_command_queueing_leaves_the_session_usable() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.lsp_tool = Some(sample_lsp_tool());
        app.ensure_tui_cmd_channel();

        type_text(&mut app, "/lsp servers");
        press_enter(&mut app);
        assert_lsp_servers_request_queued(&mut app);

        type_text(&mut app, "still typing");
        assert_eq!(
            app.prompt_state.prompt.get_text(),
            "still typing",
            "the composer must still accept input after a command that waited on the runtime"
        );
        assert!(
            app.ui_state.running,
            "the session must still be running after a command that waited on the runtime"
        );
    });
}
