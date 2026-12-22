//! DBG002: the Debug panel's rendered launcher, picker, active-session
//! sections, stopped-state header, console tail and narrow-width behavior.
//!
//! Every value the widget paints comes from the daemon-owned
//! `DebugPanelState` populated here through real `DebugResultDto` results.
//! The TUI never synthesizes debuggee facts, so these tests seed the state
//! through the same `begin_request` / `apply_loaded` path the daemon's
//! replies take, then drive the real App render and key path.

use std::sync::Arc;

use async_trait::async_trait;
use codegg::core::CoreClient;
use codegg::error::AppError;
use codegg::protocol::core::{
    CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope,
};
use codegg::protocol::debug::{
    DebugBreakpointDto, DebugConfigurationDto, DebugConsoleLineDto, DebugEvaluateContextDto,
    DebugLaunchKindDto, DebugOperationDto, DebugResultDto, DebugScopeDto, DebugSessionDto,
    DebugSessionStateDto, DebugStackFrameDto, DebugThreadDto, DebugVariableDto,
};
use codegg_tui::app::state::{ProjectTabId, ProjectTabState, ProjectTabs};
use codegg_tui::app::{App, Dialog};
use codegg_tui::components::component::Component;
use codegg_tui::components::dialogs::debug::DebugDialog;
use codegg_tui::panels::{render_hosted, SidePanelId};
use codegg_tui::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;

const PROJECT: &str = "project-1";
const WORKSPACE: &str = "workspace-1";

struct NoDaemonClient;

#[async_trait]
impl CoreClient for NoDaemonClient {
    async fn request(
        &self,
        _request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError> {
        Err(AppError::Tui(
            "no daemon in debug panel render tests".into(),
        ))
    }

    fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent {
        code,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn test_app() -> App {
    let mut app = App::new_for_testing("/tmp/dbg002-render".into());
    app.project_tabs = ProjectTabs::new();
    let mut tab = ProjectTabState::empty(ProjectTabId::new(), "Alpha".into());
    tab.project_id = Some(PROJECT.into());
    tab.workspace_id = Some(WORKSPACE.into());
    tab.workspace_root = Some(std::path::PathBuf::from("/tmp/dbg002-render"));
    app.project_tabs.add_tab(tab);
    let first = app.project_tabs.ordered()[0].tab_id.clone();
    app.project_tabs.set_active(&first);
    app.set_core_client(Arc::new(NoDaemonClient));
    let (tx, _rx) = tokio::sync::mpsc::channel(64);
    app.tui_cmd_tx = Some(tx);
    app.debug_panel_state
        .sync_scope(PROJECT.into(), Some(WORKSPACE.into()));
    app
}

fn seed(app: &mut App, operation: DebugOperationDto, result: DebugResultDto) {
    let (request_id, generation) = app
        .debug_panel_state
        .begin_request(operation)
        .expect("the test scope is bound");
    app.debug_panel_state
        .apply_loaded(request_id, generation, Some(result), None);
}

fn render(app: &mut App, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| app.render(frame))
        .expect("the frame draws");
    terminal.backend().buffer().clone()
}

fn buffer_text(buf: &Buffer) -> String {
    let mut text = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            text.push_str(buf[(x, y)].symbol());
        }
        text.push('\n');
    }
    text
}

fn config(label: &str, adapter: &str, request: DebugLaunchKindDto) -> DebugConfigurationDto {
    DebugConfigurationDto {
        label: label.to_string(),
        adapter: adapter.to_string(),
        request,
        program: Some("target/debug/app".into()),
        args: Vec::new(),
        cwd: None,
        env: Default::default(),
        stop_on_entry: false,
        port: None,
    }
}

fn stopped_session() -> DebugSessionDto {
    DebugSessionDto {
        id: "s1".into(),
        project_id: PROJECT.into(),
        label: "run tests".into(),
        adapter: "mock".into(),
        request: DebugLaunchKindDto::Launch,
        state: DebugSessionStateDto::Stopped,
        stop_reason: Some("breakpoint hit".into()),
        thread_id: Some(7),
        frame_id: Some(11),
        source_path: Some("src/lib.rs".into()),
        line: Some(2),
        failure: None,
        owner: true,
    }
}

fn seed_stopped_session(app: &mut App) {
    seed(
        app,
        DebugOperationDto::BreakpointsGet,
        DebugResultDto::Breakpoints {
            breakpoints: vec![DebugBreakpointDto {
                source_path: "src/lib.rs".into(),
                line: 2,
                verified: true,
                message: None,
            }],
        },
    );
    seed(
        app,
        DebugOperationDto::SessionList,
        DebugResultDto::Sessions {
            sessions: vec![stopped_session()],
        },
    );
    seed(
        app,
        DebugOperationDto::SessionStatus {
            debug_session_id: "s1".into(),
        },
        DebugResultDto::Session {
            session: stopped_session(),
        },
    );
    seed(
        app,
        DebugOperationDto::ThreadsGet {
            debug_session_id: "s1".into(),
        },
        DebugResultDto::Threads {
            threads: vec![DebugThreadDto {
                id: 7,
                name: "main".into(),
                stopped: true,
            }],
            truncated: false,
        },
    );
    seed(
        app,
        DebugOperationDto::StackGet {
            debug_session_id: "s1".into(),
            thread_id: 7,
        },
        DebugResultDto::Frames {
            frames: vec![DebugStackFrameDto {
                id: 11,
                name: "main".into(),
                source_path: Some("src/lib.rs".into()),
                line: 2,
                column: 1,
            }],
            truncated: false,
        },
    );
    seed(
        app,
        DebugOperationDto::ScopesGet {
            debug_session_id: "s1".into(),
            frame_id: 11,
        },
        DebugResultDto::Scopes {
            scopes: vec![DebugScopeDto {
                name: "Locals".into(),
                variables_reference: 1,
                expensive: false,
            }],
            truncated: false,
        },
    );
    seed(
        app,
        DebugOperationDto::VariablesGet {
            debug_session_id: "s1".into(),
            variables_reference: 1,
        },
        DebugResultDto::Variables {
            variables: vec![DebugVariableDto {
                name: "answer".into(),
                value: "42".into(),
                type_name: Some("int".into()),
                variables_reference: 0,
            }],
            truncated: false,
        },
    );
}

fn seed_watch(app: &mut App) {
    assert!(app.debug_panel_state.add_watch("count".into()));
    seed(
        app,
        DebugOperationDto::Evaluate {
            debug_session_id: "s1".into(),
            expression: "count".into(),
            frame_id: None,
            context: DebugEvaluateContextDto::Watch,
        },
        DebugResultDto::Value {
            result: "42".into(),
            type_name: Some("int".into()),
            variables_reference: 0,
        },
    );
}

fn seed_console(app: &mut App, count: usize) {
    let lines = (0..count)
        .map(|index| DebugConsoleLineDto {
            seq: index as u64,
            category: "stdout".into(),
            text: format!("line {index}"),
        })
        .collect();
    seed(
        app,
        DebugOperationDto::ConsoleGet {
            debug_session_id: "s1".into(),
        },
        DebugResultDto::Console {
            lines,
            truncated: false,
        },
    );
}

#[tokio::test(flavor = "current_thread")]
async fn empty_debug_panel_renders_breakpoints_and_launcher() {
    let mut app = test_app();
    app.open_dialog(Dialog::Debug);
    let buf = render(&mut app, 100, 36);
    let text = buffer_text(&buf);
    for needle in [
        "Debug launcher",
        "Breakpoints",
        "No Breakpoints Set",
        "Sessions",
        "No sessions",
        "Session Launcher",
        "New Session",
        "Edit debug.json",
        "Debugger Docs",
        "Debugger Extensions",
    ] {
        assert!(
            text.contains(needle),
            "empty panel missing {needle:?}:\n{text}"
        );
    }
    assert!(!text.contains("No active session"), "{text}");
}

#[tokio::test(flavor = "current_thread")]
async fn stored_breakpoints_appear_before_a_session() {
    let mut app = test_app();
    seed(
        &mut app,
        DebugOperationDto::BreakpointsGet,
        DebugResultDto::Breakpoints {
            breakpoints: vec![DebugBreakpointDto {
                source_path: "src/lib.rs".into(),
                line: 2,
                verified: true,
                message: None,
            }],
        },
    );
    app.open_dialog(Dialog::Debug);
    let text = buffer_text(&render(&mut app, 100, 36));
    assert!(text.contains("● src/lib.rs:2"), "{text}");
    assert!(!text.contains("No Breakpoints Set"), "{text}");
}

#[tokio::test(flavor = "current_thread")]
async fn configuration_picker_lists_daemon_configurations() {
    let mut app = test_app();
    seed(
        &mut app,
        DebugOperationDto::ConfigurationList,
        DebugResultDto::Configurations {
            configurations: vec![
                config("Run tests", "mock-adapter", DebugLaunchKindDto::Launch),
                config("Attach to app", "mock-adapter", DebugLaunchKindDto::Attach),
            ],
            problems: Vec::new(),
        },
    );
    app.open_dialog(Dialog::Debug);
    let _ = render(&mut app, 100, 36);
    app.on_key(key(KeyCode::Enter));
    let text = buffer_text(&render(&mut app, 100, 36));
    assert!(text.contains("New Session"), "{text}");
    assert!(
        text.contains("Run tests · launch · mock-adapter"),
        "the picker lists the daemon configuration: {text}"
    );
    assert!(
        text.contains("Attach to app · attach · mock-adapter"),
        "both launch and attach configurations are listed: {text}"
    );
    assert!(
        !text.contains("Session Launcher"),
        "the picker replaces the launcher: {text}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn active_session_renders_threads_frames_variables_watches_and_console() {
    let mut app = test_app();
    seed_stopped_session(&mut app);
    seed_watch(&mut app);
    seed_console(&mut app, 3);
    app.open_dialog(Dialog::Debug);
    let text = buffer_text(&render(&mut app, 120, 48));
    for needle in [
        "Session: run tests · stopped · breakpoint hit",
        "c continue · p pause · n next · i step-in · o step-out · s stop",
        "Threads",
        "main (#7) · stopped",
        "Call Stack",
        "main · src/lib.rs:2",
        "Variables",
        "Scopes: Locals",
        "answer = 42 : int",
        "Watches",
        "count = 42 : int",
        "Console",
        "stdout: line 2",
    ] {
        assert!(
            text.contains(needle),
            "active Debug panel missing {needle:?}:\n{text}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn stopped_session_header_names_reason_and_execution_line() {
    let mut app = test_app();
    seed_stopped_session(&mut app);
    app.open_dialog(Dialog::Debug);
    let text = buffer_text(&render(&mut app, 120, 48));
    let header = text
        .lines()
        .find(|line| line.contains("Session: run tests"))
        .expect("the stopped session header is painted");
    assert!(header.contains("stopped"), "{header}");
    assert!(header.contains("breakpoint hit"), "{header}");
    assert!(
        text.contains("main · src/lib.rs:2"),
        "the stopped source line is rendered: {text}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn console_lines_show_a_bounded_tail() {
    let mut app = test_app();
    seed_stopped_session(&mut app);
    seed_console(&mut app, 12);
    app.open_dialog(Dialog::Debug);
    let text = buffer_text(&render(&mut app, 120, 48));
    assert!(text.contains("… 4 earlier lines"), "{text}");
    assert!(text.contains("stdout: line 11"), "{text}");
    assert!(!text.contains("stdout: line 3"), "{text}");
}

#[tokio::test(flavor = "current_thread")]
async fn narrow_width_debug_panel_keeps_rendering() {
    let mut app = test_app();
    seed_stopped_session(&mut app);
    app.open_dialog(Dialog::Debug);
    let buf = render(&mut app, 26, 16);
    let text = buffer_text(&buf);
    assert!(!text.trim().is_empty());
    assert!(
        text.contains("Session:"),
        "the header still renders: {text}"
    );
    assert!(text.contains("Threads"), "sections still render: {text}");
}

#[test]
fn hosted_debug_panel_paints_inside_the_panel_column() {
    let mut dialog = DebugDialog::new();
    let area = ratatui::layout::Rect::new(0, 0, 44, 20);
    let theme = Arc::new(Theme::default());
    let mut buf = Buffer::empty(area);
    render_hosted(
        &mut dialog,
        &mut buf,
        area,
        &theme,
        SidePanelId::Debug.label(),
        true,
    );
    let text = buffer_text(&buf);
    assert!(text.contains('┌'), "host chrome is painted: {text}");
    assert!(text.contains("Debug launcher"), "{text}");
    assert!(!text.contains("No active session"), "{text}");
    assert!(text.contains("Session Launcher"), "{text}");
    assert!(text.contains("New Session"), "{text}");
    assert_eq!(
        dialog.dialog_type(),
        codegg_tui::components::component::DialogType::Debug
    );
}
