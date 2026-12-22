//! Request path and /debug dispatcher for the hosted Debug panel.
//!
//! Every debuggee fact, breakpoint and session transition is daemon-owned.
//! This module issues CoreRequest::DebugRead and CoreRequest::DebugControl
//! requests on demand, applies only current-generation completions, and
//! forwards the daemon-derived follow-up operations the cached state returns.
//! It never spawns an adapter and never synthesizes debuggee state.

use std::time::Instant;

use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::debug::{
    DebugControlActionDto, DebugLaunchKindDto, DebugOperationDto, DebugRequestDto, DebugResultDto,
};
use codegg::protocol::document::DocumentScope;

use crate::app::state::debug_panel::DEBUG_PANEL_REFRESH_INTERVAL;
use crate::app::state::editor::EditorNotice;
use crate::app::{App, Dialog, TuiCommand};
use crate::components::component::DialogType;
use crate::panels::{PanelPlacement, SidePanelId};
use crate::task_lifecycle::TuiTaskKind;

/// Whether a surface that displays the Debug panel is currently open.
pub(crate) fn surface_open(app: &App) -> bool {
    app.ui_state.dialog == Dialog::Debug
        || app.focus_manager.has_dialog(DialogType::Debug)
        || PanelPlacement::ALL.iter().any(|placement| {
            app.panel_host.panel_at(*placement) == SidePanelId::Debug
                && app.panel_host.is_visible_at(*placement)
        })
}

/// The idle-loop interval while a Debug surface is open.
pub(crate) fn tick_interval(app: &App) -> Option<std::time::Duration> {
    surface_open(app).then_some(DEBUG_PANEL_REFRESH_INTERVAL)
}

pub(crate) fn scope_key(app: &App) -> Option<(String, String)> {
    let context = app.project_execution_context().ok()?;
    Some((context.project_id?, context.workspace_id?))
}

fn sync_scope(app: &mut App) -> bool {
    let Some((project_id, workspace_id)) = scope_key(app) else {
        return false;
    };
    app.debug_panel_state
        .sync_scope(project_id, Some(workspace_id))
}

pub(crate) fn format_debug_error(code: &str, message: &str) -> String {
    if code == "daemon_unavailable" {
        format!("daemon unavailable: {message}")
    } else {
        format!("{message} ({code})")
    }
}

fn debug_request_envelope(
    project_id: &str,
    workspace_id: &str,
    operation: &DebugOperationDto,
) -> CoreRequest {
    let request = DebugRequestDto {
        project_id: project_id.to_string(),
        workspace_id: Some(workspace_id.to_string()),
        operation: operation.clone(),
    };
    if operation.is_control() {
        CoreRequest::DebugControl { request }
    } else {
        CoreRequest::DebugRead { request }
    }
}

/// Issue one debug operation, fenced by the current scope generation.
pub(crate) fn issue_operation(app: &mut App, operation: DebugOperationDto) -> bool {
    let Some((project_id, workspace_id)) = scope_key(app) else {
        app.debug_panel_state
            .set_notice("Debug panel needs an active project and checkout".into());
        return false;
    };
    let scope_matches = app
        .debug_panel_state
        .scope()
        .is_some_and(|(project, workspace)| {
            project == &project_id && workspace.as_deref() == Some(workspace_id.as_str())
        });
    if !scope_matches {
        app.debug_panel_state
            .sync_scope(project_id.clone(), Some(workspace_id.clone()));
    }
    let Some((request_id, generation)) = app.debug_panel_state.begin_request(operation.clone())
    else {
        app.debug_panel_state
            .set_notice("Debug panel needs an active project and checkout".into());
        return false;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.debug_panel_state.request_failed(
            request_id,
            generation,
            "Debug panel unavailable: daemon unavailable — check /doctor".into(),
        );
        return false;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.debug_panel_state.request_failed(
            request_id,
            generation,
            "Debug panel unavailable: TUI command channel unavailable".into(),
        );
        return false;
    };
    let request = codegg::core::new_request(
        format!("debug-panel-{request_id}"),
        debug_request_envelope(&project_id, &workspace_id, &operation),
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "debug_panel_request",
        async move {
            let (result, error) = match core_client.request(request).await {
                Ok(CoreResponse::Debug { result }) => (Some(result), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format_debug_error(&code, &message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for Debug".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::DebugLoaded {
                request_id,
                generation,
                result,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.debug_panel_state.request_failed(
            request_id,
            generation,
            "Debug panel unavailable: TUI command channel unavailable".into(),
        );
        return false;
    }
    true
}

/// Request the four bounded Debug snapshots (coalesced while one is in flight).
pub(crate) fn refresh(app: &mut App) -> bool {
    if scope_key(app).is_none() {
        if app.debug_panel_state.scope().is_some() {
            app.debug_panel_state.reset();
        }
        app.debug_panel_state
            .set_notice("Debug panel needs an active project and checkout".into());
        return false;
    }
    let changed = sync_scope(app);
    if !changed && app.debug_panel_state.has_pending_requests() {
        return false;
    }
    let mut any = false;
    for operation in [
        DebugOperationDto::BreakpointsGet,
        DebugOperationDto::SessionList,
        DebugOperationDto::ConfigurationList,
        DebugOperationDto::AdapterList,
    ] {
        any |= issue_operation(app, operation);
    }
    any
}

/// Apply one completion and forward a daemon-derived follow-up operation.
pub(crate) fn apply_loaded(
    app: &mut App,
    request_id: u64,
    generation: u64,
    result: Option<DebugResultDto>,
    error: Option<String>,
) {
    if let Some(operation) = app
        .debug_panel_state
        .apply_loaded(request_id, generation, result, error)
    {
        let _ = issue_operation(app, operation);
    }
}

/// Tick service: refresh while a Debug surface is open and nothing is pending.
pub(crate) fn service_refresh(app: &mut App, _now: Instant) -> bool {
    if !surface_open(app) {
        return false;
    }
    refresh(app)
}

/// Called when a Debug surface takes the keyboard.
pub(crate) fn on_panel_focused(app: &mut App) {
    let _ = refresh(app);
}

pub(crate) fn launch(app: &mut App, kind: DebugLaunchKindDto, label: Option<String>) {
    if scope_key(app).is_none() {
        app.debug_panel_state
            .set_notice("Debug panel needs an active project and checkout".into());
        return;
    }
    sync_scope(app);
    app.debug_panel_state.set_pending_launch(kind, label);
    let _ = issue_operation(app, DebugOperationDto::ConfigurationList);
}

pub(crate) fn control(app: &mut App, action: DebugControlActionDto) {
    let Some(operation) = app.debug_panel_state.operation_for_control(action) else {
        app.debug_panel_state
            .set_notice("No active debug session".into());
        return;
    };
    let _ = issue_operation(app, operation);
}

pub(crate) fn stop(app: &mut App) {
    let Some(debug_session_id) = app
        .debug_panel_state
        .active_session_id()
        .map(str::to_string)
    else {
        app.debug_panel_state
            .set_notice("No active debug session".into());
        return;
    };
    let _ = issue_operation(app, DebugOperationDto::SessionStop { debug_session_id });
}

pub(crate) fn select_session(app: &mut App, id: String) {
    app.debug_panel_state.select_session(id.clone());
    let _ = issue_operation(
        app,
        DebugOperationDto::SessionStatus {
            debug_session_id: id,
        },
    );
}

pub(crate) fn select_thread(app: &mut App, id: i64) {
    app.debug_panel_state.select_thread(id);
    if let Some(operation) = app.debug_panel_state.operation_for_stack() {
        let _ = issue_operation(app, operation);
    }
}

pub(crate) fn select_frame(app: &mut App, id: i64) {
    app.debug_panel_state.select_frame(id);
    if let Some(operation) = app.debug_panel_state.operation_for_scopes() {
        let _ = issue_operation(app, operation);
    }
}

pub(crate) fn add_watch(app: &mut App, expression: String) {
    let expression = expression.trim().to_string();
    if expression.is_empty() {
        app.debug_panel_state
            .set_notice("Usage: /debug watch <expr>".into());
        return;
    }
    if expression.len() > codegg::protocol::debug::MAX_DEBUG_EVALUATE_BYTES {
        app.debug_panel_state
            .set_notice("Watch expression is too large".into());
        return;
    }
    if app.debug_panel_state.active_session_id().is_none() {
        app.debug_panel_state
            .set_notice("No active debug session".into());
        return;
    }
    if !app.debug_panel_state.add_watch(expression.clone()) {
        app.debug_panel_state
            .set_notice("Watch is already present or the watch list is full".into());
        return;
    }
    if let Some(operation) = app.debug_panel_state.operation_for_watch(expression) {
        let _ = issue_operation(app, operation);
    }
}

pub(crate) fn remove_watch(app: &mut App, index: usize) {
    if !app.debug_panel_state.remove_watch(index) {
        app.debug_panel_state
            .set_notice("No watch at that position".into());
    }
}

pub(crate) fn console_input(app: &mut App, command: String) {
    let command = command.trim().to_string();
    if command.is_empty() {
        return;
    }
    let Some(operation) = app.debug_panel_state.operation_for_console_input(command) else {
        app.debug_panel_state
            .set_notice("No active debug session".into());
        return;
    };
    let _ = issue_operation(app, operation);
}

pub(crate) fn close_panel(app: &mut App) {
    if app.ui_state.dialog == Dialog::Debug {
        app.close_dialog();
    }
}

fn set_breakpoint(app: &mut App, file: String, line: u32) {
    if scope_key(app).is_none() {
        app.debug_panel_state
            .set_notice("Debug panel needs an active project and checkout".into());
        return;
    }
    sync_scope(app);
    if !app.debug_panel_state.breakpoints_loaded() {
        app.debug_panel_state.set_pending_set_breakpoint(file, line);
        let _ = issue_operation(app, DebugOperationDto::BreakpointsGet);
    } else {
        let operation = app.debug_panel_state.set_breakpoint_operation(&file, line);
        let _ = issue_operation(app, operation);
    }
}

fn breakpoints_form(app: &mut App, rest: &str) {
    let rest = rest.trim();
    if rest.is_empty() {
        let _ = issue_operation(app, DebugOperationDto::BreakpointsGet);
        return;
    }
    let mut parts = rest.split_whitespace();
    let (Some(file), Some(line_text)) = (parts.next(), parts.next()) else {
        app.debug_panel_state
            .set_notice("Usage: /debug breakpoints <file> <line>".into());
        return;
    };
    if parts.next().is_some() {
        app.debug_panel_state
            .set_notice("Usage: /debug breakpoints <file> <line>".into());
        return;
    }
    let file = match crate::commands::editor::normalize_relative_path(file) {
        Ok(file) => file,
        Err(error) => {
            app.debug_panel_state.set_notice(error);
            return;
        }
    };
    let line = match line_text.parse::<u32>() {
        Ok(line) if line > 0 => line,
        _ => {
            app.debug_panel_state
                .set_notice("Breakpoint line must be a positive number".into());
            return;
        }
    };
    set_breakpoint(app, file, line);
}

/// Serve /debug [form] [args].
pub(crate) fn dispatch_debug(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let (form, rest) = crate::command_route::split_form("debug", argument);
    match form {
        "" if rest.is_empty() => app.open_debug_dialog(),
        "launch" | "attach" => {
            app.open_debug_dialog();
            let kind = if form == "launch" {
                DebugLaunchKindDto::Launch
            } else {
                DebugLaunchKindDto::Attach
            };
            let label = rest.trim();
            let label = (!label.is_empty()).then(|| label.to_string());
            launch(app, kind, label);
        }
        "sessions" => {
            app.open_debug_dialog();
            let _ = issue_operation(app, DebugOperationDto::SessionList);
        }
        "continue" | "pause" | "next" | "step-in" | "step-out" => {
            app.open_debug_dialog();
            let action = match form {
                "continue" => DebugControlActionDto::Continue,
                "pause" => DebugControlActionDto::Pause,
                "next" => DebugControlActionDto::Next,
                "step-in" => DebugControlActionDto::StepIn,
                _ => DebugControlActionDto::StepOut,
            };
            control(app, action);
        }
        "stop" => {
            app.open_debug_dialog();
            stop(app);
        }
        "breakpoints" => {
            app.open_debug_dialog();
            breakpoints_form(app, rest);
        }
        "threads" => {
            app.open_debug_dialog();
            let Some(operation) = app.debug_panel_state.operation_for_threads() else {
                app.debug_panel_state
                    .set_notice("No active debug session".into());
                return;
            };
            let _ = issue_operation(app, operation);
        }
        "stack" => {
            app.open_debug_dialog();
            let Some(operation) = app.debug_panel_state.operation_for_stack() else {
                app.debug_panel_state.set_notice(stack_missing_notice(app));
                return;
            };
            let _ = issue_operation(app, operation);
        }
        "variables" => {
            app.open_debug_dialog();
            let Some(operation) = app.debug_panel_state.operation_for_variables() else {
                app.debug_panel_state
                    .set_notice(variables_missing_notice(app));
                return;
            };
            let _ = issue_operation(app, operation);
        }
        "watch" => {
            app.open_debug_dialog();
            add_watch(app, rest.trim().to_string());
        }
        "console" => {
            app.open_debug_dialog();
            let command = rest.trim();
            if command.is_empty() {
                let Some(operation) = app.debug_panel_state.operation_for_console() else {
                    app.debug_panel_state
                        .set_notice("No active debug session".into());
                    return;
                };
                let _ = issue_operation(app, operation);
            } else {
                console_input(app, command.to_string());
            }
        }
        "adapters" => {
            app.open_debug_dialog();
            let _ = issue_operation(app, DebugOperationDto::AdapterList);
        }
        "configs" => {
            app.open_debug_dialog();
            let _ = issue_operation(app, DebugOperationDto::ConfigurationList);
        }
        _ => {
            app.open_debug_dialog();
            app.debug_panel_state.set_notice(
                "Usage: /debug [launch [label]|attach [label]|sessions|continue|pause|next|step-in|step-out|stop|breakpoints [file] [line]|threads|stack|variables|watch <expr>|console [command]|adapters|configs]".into(),
            );
        }
    }
}

fn stack_missing_notice(app: &App) -> String {
    if app.debug_panel_state.active_session_id().is_none() {
        "No active debug session".into()
    } else if app.debug_panel_state.selected_thread_id().is_none() {
        "Select a debug thread first".into()
    } else {
        "No stack frame is available".into()
    }
}

fn variables_missing_notice(app: &App) -> String {
    if app.debug_panel_state.active_session_id().is_none() {
        "No active debug session".into()
    } else if app.debug_panel_state.selected_frame_id().is_none() {
        "Select a stack frame first".into()
    } else if app.debug_panel_state.scopes().is_empty() {
        "No variables are available for the selected frame".into()
    } else {
        "No scope is available".into()
    }
}

/// F9 / ToggleBreakpoint: toggle the cursor line in the daemon breakpoint cache.
pub(crate) fn toggle_editor_breakpoint(app: &mut App) {
    if app.editor_state.scope != DocumentScope::Workspace {
        app.editor_state.notice = Some(EditorNotice::Note(
            "Breakpoints apply to project documents".into(),
        ));
        return;
    }
    let Some(path) = app.editor_state.path.clone() else {
        app.editor_state.notice = Some(EditorNotice::Note(
            "Open a project document to set a breakpoint".into(),
        ));
        return;
    };
    let Some(line) = editor_cursor_line(app) else {
        app.editor_state.notice = Some(EditorNotice::Note(
            "The editor has no document to set a breakpoint in".into(),
        ));
        return;
    };
    let Some((project_id, workspace_id)) = scope_key(app) else {
        let message = "Debug breakpoint needs an active project and checkout";
        app.debug_panel_state.set_notice(message.into());
        app.editor_state.notice = Some(EditorNotice::Note(message.into()));
        return;
    };
    app.debug_panel_state
        .sync_scope(project_id, Some(workspace_id));
    let sent = if !app.debug_panel_state.breakpoints_loaded() {
        app.debug_panel_state.set_pending_breakpoint(path, line);
        issue_operation(app, DebugOperationDto::BreakpointsGet)
    } else {
        let operation = app
            .debug_panel_state
            .toggle_breakpoint_operation(&path, line);
        issue_operation(app, operation)
    };
    if !sent {
        let message = app
            .debug_panel_state
            .notice()
            .unwrap_or("Debug breakpoint request was not sent")
            .to_string();
        app.editor_state.notice = Some(EditorNotice::Note(message));
    }
}

fn editor_cursor_line(app: &App) -> Option<u32> {
    let session = app.editor_state.session.as_ref()?;
    let snapshot = session.try_snapshot()?;
    let line = crate::editor::cursor_line(&snapshot, session.presentation().cursor_byte);
    u32::try_from(line + 1).ok().filter(|line| *line > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use codegg::protocol::debug::{
        DebugBreakpointDto, DebugConfigurationDto, DebugEvaluateContextDto, DebugScopeDto,
        DebugSessionDto, DebugSessionStateDto, DebugThreadDto,
    };
    use tokio::sync::mpsc;

    use crate::app::state::debug_panel::DebugPanelState;
    use crate::app::state::project_tabs::{ProjectTabId, ProjectTabState};

    struct DebugClient {
        requests: Mutex<Vec<CoreRequest>>,
        replies: Mutex<VecDeque<CoreResponse>>,
    }

    impl DebugClient {
        fn new(replies: Vec<CoreResponse>) -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
                replies: Mutex::new(VecDeque::from(replies)),
            }
        }

        fn take_requests(&self) -> Vec<CoreRequest> {
            std::mem::take(&mut *self.requests.lock().expect("requests lock"))
        }
    }

    fn default_reply(payload: &CoreRequest) -> CoreResponse {
        let (CoreRequest::DebugRead { request } | CoreRequest::DebugControl { request }) = payload
        else {
            return CoreResponse::Ack;
        };
        match &request.operation {
            DebugOperationDto::BreakpointsGet => CoreResponse::Debug {
                result: DebugResultDto::Breakpoints {
                    breakpoints: Vec::new(),
                },
            },
            DebugOperationDto::SessionList => CoreResponse::Debug {
                result: DebugResultDto::Sessions {
                    sessions: Vec::new(),
                },
            },
            DebugOperationDto::ConfigurationList => CoreResponse::Debug {
                result: DebugResultDto::Configurations {
                    configurations: vec![
                        config("run", DebugLaunchKindDto::Launch),
                        config("run-attach", DebugLaunchKindDto::Attach),
                    ],
                    problems: Vec::new(),
                },
            },
            DebugOperationDto::AdapterList => CoreResponse::Debug {
                result: DebugResultDto::Adapters {
                    adapters: Vec::new(),
                },
            },
            _ => CoreResponse::Ack,
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for DebugClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            let reply = self
                .replies
                .lock()
                .expect("replies lock")
                .pop_front()
                .unwrap_or_else(|| default_reply(&request.payload));
            self.requests
                .lock()
                .expect("requests lock")
                .push(request.payload);
            Ok(reply)
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn config(label: &str, request: DebugLaunchKindDto) -> DebugConfigurationDto {
        DebugConfigurationDto {
            label: label.to_string(),
            adapter: "mock".into(),
            request,
            program: Some("main".into()),
            args: Vec::new(),
            cwd: None,
            env: Default::default(),
            stop_on_entry: false,
            port: None,
        }
    }

    fn session(id: &str, state: DebugSessionStateDto) -> DebugSessionDto {
        DebugSessionDto {
            id: id.to_string(),
            project_id: "project-test".into(),
            label: "run".into(),
            adapter: "mock".into(),
            request: DebugLaunchKindDto::Launch,
            state,
            stop_reason: None,
            thread_id: None,
            frame_id: None,
            source_path: None,
            line: None,
            failure: None,
            owner: true,
        }
    }

    fn thread(id: i64, name: &str) -> DebugThreadDto {
        DebugThreadDto {
            id,
            name: name.to_string(),
            stopped: true,
        }
    }

    fn scope(name: &str, reference: i64) -> DebugScopeDto {
        DebugScopeDto {
            name: name.to_string(),
            variables_reference: reference,
            expensive: false,
        }
    }

    fn breakpoint(path: &str, line: u32) -> DebugBreakpointDto {
        DebugBreakpointDto {
            source_path: path.to_string(),
            line,
            verified: true,
            message: None,
        }
    }

    fn app_with_debug(
        root: &std::path::Path,
        replies: Vec<CoreResponse>,
    ) -> (App, Arc<DebugClient>, mpsc::Receiver<TuiCommand>) {
        let mut app = App::new_for_testing(root.display().to_string());
        let mut tab = ProjectTabState::empty(ProjectTabId::new(), "project".into());
        tab.project_id = Some("project-test".into());
        tab.workspace_id = Some("workspace-test".into());
        tab.workspace_root = Some(root.to_path_buf());
        app.project_tabs.add_and_activate(tab);
        app.debug_panel_state
            .sync_scope("project-test".into(), Some("workspace-test".into()));
        let client = Arc::new(DebugClient::new(replies));
        app.set_core_client(client.clone());
        let (tx, rx) = mpsc::channel(64);
        app.tui_cmd_tx = Some(tx);
        (app, client, rx)
    }

    async fn next_command(rx: &mut mpsc::Receiver<TuiCommand>) -> TuiCommand {
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("command completes")
            .expect("channel remains open")
    }

    fn seed_loaded(app: &mut App, operation: DebugOperationDto, result: DebugResultDto) {
        let (request_id, generation) = app
            .debug_panel_state
            .begin_request(operation)
            .expect("scope is synced");
        app.debug_panel_state
            .apply_loaded(request_id, generation, Some(result), None);
    }

    fn debug_operation(request: &CoreRequest) -> &DebugOperationDto {
        match request {
            CoreRequest::DebugRead { request } | CoreRequest::DebugControl { request } => {
                &request.operation
            }
            other => panic!("expected a debug request, got {other:?}"),
        }
    }

    fn assert_debug_authority(request: &CoreRequest, project: &str, workspace: &str) {
        match request {
            CoreRequest::DebugRead { request } => {
                assert!(!request.operation.is_control());
                assert_eq!(request.project_id, project);
                assert_eq!(request.workspace_id.as_deref(), Some(workspace));
            }
            CoreRequest::DebugControl { request } => {
                assert!(request.operation.is_control());
                assert_eq!(request.project_id, project);
                assert_eq!(request.workspace_id.as_deref(), Some(workspace));
            }
            other => panic!("expected a DebugRead or DebugControl request, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn refresh_requests_the_four_snapshots_and_coalesces_while_in_flight() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_debug(root.path(), Vec::new());
        assert!(refresh(&mut app));
        assert!(!refresh(&mut app), "an in-flight refresh coalesces");
        let mut commands = Vec::new();
        for _ in 0..4 {
            commands.push(next_command(&mut rx).await);
        }
        let requests = client.take_requests();
        assert_eq!(requests.len(), 4);
        let mut operations: Vec<String> = requests
            .iter()
            .map(|request| format!("{:?}", debug_operation(request)))
            .collect();
        operations.sort();
        let mut expected = vec![
            "AdapterList",
            "BreakpointsGet",
            "ConfigurationList",
            "SessionList",
        ];
        expected.sort_unstable();
        assert_eq!(operations, expected);
        for request in &requests {
            assert_debug_authority(request, "project-test", "workspace-test");
        }
        assert!(app.debug_panel_state.has_pending_requests());
        for command in commands {
            let TuiCommand::DebugLoaded {
                request_id,
                generation,
                result,
                error,
            } = command
            else {
                panic!("expected a debug completion");
            };
            apply_loaded(&mut app, request_id, generation, result, error);
        }
        assert!(!app.debug_panel_state.has_pending_requests());
        assert!(app.debug_panel_state.notice().is_none());
    }

    #[test]
    fn refresh_without_a_bound_workspace_reports_a_notice() {
        let mut app = App::new_for_testing("/tmp".to_string());
        assert!(!refresh(&mut app));
        assert!(app
            .debug_panel_state
            .notice()
            .is_some_and(|notice| notice.contains("active project and checkout")));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn service_refresh_only_runs_while_a_debug_surface_is_open() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_debug(root.path(), Vec::new());
        let now = Instant::now();
        assert!(!service_refresh(&mut app, now));
        assert!(client.take_requests().is_empty());
        app.ui_state.dialog = Dialog::Debug;
        assert!(service_refresh(&mut app, now));
        assert!(!service_refresh(&mut app, now), "pending refresh coalesces");
        for _ in 0..4 {
            let _ = next_command(&mut rx).await;
        }
        assert_eq!(client.take_requests().len(), 4);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn daemon_derived_followups_chain_from_sessions_to_threads_and_stack() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_debug(
            root.path(),
            vec![
                CoreResponse::Debug {
                    result: DebugResultDto::Sessions {
                        sessions: vec![session("s1", DebugSessionStateDto::Stopped)],
                    },
                },
                CoreResponse::Debug {
                    result: DebugResultDto::Session {
                        session: session("s1", DebugSessionStateDto::Stopped),
                    },
                },
                CoreResponse::Debug {
                    result: DebugResultDto::Threads {
                        threads: vec![thread(7, "main")],
                        truncated: false,
                    },
                },
            ],
        );
        assert!(issue_operation(&mut app, DebugOperationDto::SessionList));
        let command = next_command(&mut rx).await;
        let TuiCommand::DebugLoaded {
            request_id,
            generation,
            result,
            error,
        } = command
        else {
            panic!("expected a debug completion");
        };
        apply_loaded(&mut app, request_id, generation, result, error);
        assert_eq!(app.debug_panel_state.active_session_id(), Some("s1"));
        let command = next_command(&mut rx).await;
        let TuiCommand::DebugLoaded {
            request_id,
            generation,
            result,
            error,
        } = command
        else {
            panic!("expected a debug completion");
        };
        assert_eq!(
            debug_operation(&client.take_requests()[1]),
            &DebugOperationDto::SessionStatus {
                debug_session_id: "s1".into()
            }
        );
        apply_loaded(&mut app, request_id, generation, result, error);
        let command = next_command(&mut rx).await;
        let TuiCommand::DebugLoaded {
            request_id,
            generation,
            result,
            error,
        } = command
        else {
            panic!("expected a debug completion");
        };
        assert_eq!(
            debug_operation(&client.take_requests()[0]),
            &DebugOperationDto::ThreadsGet {
                debug_session_id: "s1".into()
            }
        );
        apply_loaded(&mut app, request_id, generation, result, error);
        let _ = next_command(&mut rx).await;
        assert_eq!(
            debug_operation(&client.take_requests()[0]),
            &DebugOperationDto::StackGet {
                debug_session_id: "s1".into(),
                thread_id: 7,
            }
        );
        assert_eq!(app.debug_panel_state.selected_thread_id(), Some(7));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn daemon_error_keeps_the_last_snapshot_and_sets_a_bounded_notice() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client, mut rx) = app_with_debug(
            root.path(),
            vec![CoreResponse::Debug {
                result: DebugResultDto::Error {
                    code: "debug_failed".into(),
                    message: "boom".into(),
                },
            }],
        );
        seed_loaded(
            &mut app,
            DebugOperationDto::SessionList,
            DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Running)],
            },
        );
        assert!(issue_operation(&mut app, DebugOperationDto::SessionList));
        let TuiCommand::DebugLoaded {
            request_id,
            generation,
            result,
            error,
        } = next_command(&mut rx).await
        else {
            panic!("expected a debug completion");
        };
        apply_loaded(&mut app, request_id, generation, result, error);
        assert_eq!(app.debug_panel_state.notice(), Some("boom (debug_failed)"));
        assert_eq!(app.debug_panel_state.sessions().len(), 1);
        assert_eq!(app.debug_panel_state.active_session_id(), Some("s1"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn launch_resolves_the_daemon_configuration_then_issues_the_session_request() {
        let root = tempfile::tempdir().expect("tempdir");
        for (kind, label) in [
            (DebugLaunchKindDto::Launch, "run"),
            (DebugLaunchKindDto::Attach, "run-attach"),
        ] {
            let reply_config = config(label, kind);
            let (mut app, client, mut rx) = app_with_debug(
                root.path(),
                vec![
                    CoreResponse::Debug {
                        result: DebugResultDto::Configurations {
                            configurations: vec![reply_config.clone()],
                            problems: Vec::new(),
                        },
                    },
                    CoreResponse::Debug {
                        result: DebugResultDto::Session {
                            session: session("s1", DebugSessionStateDto::Running),
                        },
                    },
                ],
            );
            launch(&mut app, kind, Some(label.to_string()));
            let TuiCommand::DebugLoaded {
                request_id,
                generation,
                result,
                error,
            } = next_command(&mut rx).await
            else {
                panic!("expected a debug completion");
            };
            apply_loaded(&mut app, request_id, generation, result, error);
            let TuiCommand::DebugLoaded {
                request_id,
                generation,
                result,
                error,
            } = next_command(&mut rx).await
            else {
                panic!("expected a debug completion");
            };
            let requests = client.take_requests();
            let expected = match kind {
                DebugLaunchKindDto::Launch => DebugOperationDto::SessionLaunch {
                    configuration: reply_config,
                },
                DebugLaunchKindDto::Attach => DebugOperationDto::SessionAttach {
                    configuration: reply_config,
                },
            };
            assert_eq!(
                debug_operation(&requests[0]),
                &DebugOperationDto::ConfigurationList
            );
            assert_eq!(debug_operation(&requests[1]), &expected);
            assert!(matches!(&requests[1], CoreRequest::DebugControl { .. }));
            apply_loaded(&mut app, request_id, generation, result, error);
            assert_eq!(app.debug_panel_state.active_session_id(), Some("s1"));
            assert_eq!(app.debug_panel_state.notice(), None);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn every_debug_subcommand_issues_its_typed_daemon_request() {
        let root = tempfile::tempdir().expect("tempdir");
        let running = || DebugResultDto::Sessions {
            sessions: vec![session("s1", DebugSessionStateDto::Running)],
        };
        let cases: Vec<(
            &str,
            Vec<(DebugOperationDto, DebugResultDto)>,
            DebugOperationDto,
            usize,
        )> = vec![
            (
                "continue",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::Control {
                    debug_session_id: "s1".into(),
                    action: DebugControlActionDto::Continue,
                },
                1,
            ),
            (
                "pause",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::Control {
                    debug_session_id: "s1".into(),
                    action: DebugControlActionDto::Pause,
                },
                1,
            ),
            (
                "next",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::Control {
                    debug_session_id: "s1".into(),
                    action: DebugControlActionDto::Next,
                },
                1,
            ),
            (
                "step-in",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::Control {
                    debug_session_id: "s1".into(),
                    action: DebugControlActionDto::StepIn,
                },
                1,
            ),
            (
                "step-out",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::Control {
                    debug_session_id: "s1".into(),
                    action: DebugControlActionDto::StepOut,
                },
                1,
            ),
            (
                "stop",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::SessionStop {
                    debug_session_id: "s1".into(),
                },
                1,
            ),
            (
                "threads",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::ThreadsGet {
                    debug_session_id: "s1".into(),
                },
                1,
            ),
            (
                "stack",
                vec![
                    (DebugOperationDto::SessionList, running()),
                    (
                        DebugOperationDto::ThreadsGet {
                            debug_session_id: "s1".into(),
                        },
                        DebugResultDto::Threads {
                            threads: vec![thread(7, "main")],
                            truncated: false,
                        },
                    ),
                ],
                DebugOperationDto::StackGet {
                    debug_session_id: "s1".into(),
                    thread_id: 7,
                },
                1,
            ),
            (
                "variables",
                vec![
                    (DebugOperationDto::SessionList, running()),
                    (
                        DebugOperationDto::ScopesGet {
                            debug_session_id: "s1".into(),
                            frame_id: 3,
                        },
                        DebugResultDto::Scopes {
                            scopes: vec![scope("Local", 42)],
                            truncated: false,
                        },
                    ),
                ],
                DebugOperationDto::VariablesGet {
                    debug_session_id: "s1".into(),
                    variables_reference: 42,
                },
                1,
            ),
            (
                "watch answer",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::Evaluate {
                    debug_session_id: "s1".into(),
                    expression: "answer".into(),
                    frame_id: None,
                    context: DebugEvaluateContextDto::Watch,
                },
                1,
            ),
            (
                "console print 1",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::ConsoleInput {
                    debug_session_id: "s1".into(),
                    command: "print 1".into(),
                },
                1,
            ),
            (
                "console",
                vec![(DebugOperationDto::SessionList, running())],
                DebugOperationDto::ConsoleGet {
                    debug_session_id: "s1".into(),
                },
                1,
            ),
            ("adapters", Vec::new(), DebugOperationDto::AdapterList, 2),
            (
                "configs",
                Vec::new(),
                DebugOperationDto::ConfigurationList,
                2,
            ),
            ("sessions", Vec::new(), DebugOperationDto::SessionList, 2),
            (
                "breakpoints src/lib.rs 12",
                vec![(
                    DebugOperationDto::BreakpointsGet,
                    DebugResultDto::Breakpoints {
                        breakpoints: vec![breakpoint("src/lib.rs", 3)],
                    },
                )],
                DebugOperationDto::SetBreakpoints {
                    debug_session_id: None,
                    source_path: "src/lib.rs".into(),
                    lines: vec![3, 12],
                },
                1,
            ),
            (
                "breakpoints",
                Vec::new(),
                DebugOperationDto::BreakpointsGet,
                2,
            ),
        ];
        for (argument, seeds, expected, expected_count) in cases {
            let (mut app, client, mut rx) = app_with_debug(root.path(), Vec::new());
            for (operation, result) in seeds {
                seed_loaded(&mut app, operation, result);
            }
            dispatch_debug(&mut app, argument);
            for _ in 0..5 {
                let command = next_command(&mut rx).await;
                assert!(
                    matches!(command, TuiCommand::DebugLoaded { .. }),
                    "{argument}: expected a debug completion"
                );
            }
            let requests = client.take_requests();
            assert_eq!(requests.len(), 5, "{argument}: refresh plus one request");
            for request in &requests {
                assert_debug_authority(request, "project-test", "workspace-test");
            }
            let actual = requests
                .iter()
                .filter(|request| debug_operation(request) == &expected)
                .count();
            assert_eq!(
                actual,
                expected_count,
                "{argument}: expected {expected_count} {expected:?} requests, got {actual}: {:?}",
                requests.iter().map(debug_operation).collect::<Vec<_>>()
            );
            assert_eq!(app.ui_state.dialog, Dialog::Debug, "{argument}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn dispatch_step_in_and_step_out_parse_hyphenated_forms() {
        let root = tempfile::tempdir().expect("tempdir");
        for (argument, action) in [
            ("step-in", DebugControlActionDto::StepIn),
            ("step-out", DebugControlActionDto::StepOut),
        ] {
            let (mut app, client, mut rx) = app_with_debug(root.path(), Vec::new());
            seed_loaded(
                &mut app,
                DebugOperationDto::SessionList,
                DebugResultDto::Sessions {
                    sessions: vec![session("s1", DebugSessionStateDto::Running)],
                },
            );
            dispatch_debug(&mut app, argument);
            for _ in 0..5 {
                let _ = next_command(&mut rx).await;
            }
            let requests = client.take_requests();
            assert!(requests.iter().any(|request| {
                debug_operation(request)
                    == &DebugOperationDto::Control {
                        debug_session_id: "s1".into(),
                        action,
                    }
            }));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn dispatch_launch_and_attach_resolve_through_the_configuration_list() {
        let root = tempfile::tempdir().expect("tempdir");
        for argument in ["launch run", "attach run-attach"] {
            let (mut app, client, mut rx) = app_with_debug(root.path(), Vec::new());
            dispatch_debug(&mut app, argument);
            let mut applied = 0;
            while applied < 5 {
                let TuiCommand::DebugLoaded {
                    request_id,
                    generation,
                    result,
                    error,
                } = next_command(&mut rx).await
                else {
                    panic!("expected a debug completion");
                };
                apply_loaded(&mut app, request_id, generation, result, error);
                applied += 1;
            }
            // The daemon-derived SessionLaunch/SessionAttach spawns one more task.
            let _ = next_command(&mut rx).await;
            let requests = client.take_requests();
            let configs = requests
                .iter()
                .filter(|request| debug_operation(request) == &DebugOperationDto::ConfigurationList)
                .count();
            assert_eq!(configs, 2, "{argument}: refresh plus resolution");
            let session_request = requests
                .iter()
                .find(|request| {
                    matches!(
                        debug_operation(request),
                        DebugOperationDto::SessionLaunch { .. }
                            | DebugOperationDto::SessionAttach { .. }
                    )
                })
                .unwrap_or_else(|| panic!("{argument}: expected a session launch/attach request"));
            let expected_is_attach = argument.starts_with("attach");
            match (debug_operation(session_request), expected_is_attach) {
                (DebugOperationDto::SessionLaunch { configuration }, false) => {
                    assert_eq!(configuration.label, "run");
                    assert_eq!(configuration.request, DebugLaunchKindDto::Launch);
                }
                (DebugOperationDto::SessionAttach { configuration }, true) => {
                    assert_eq!(configuration.label, "run-attach");
                    assert_eq!(configuration.request, DebugLaunchKindDto::Attach);
                }
                (other, _) => panic!("{argument}: unexpected launch operation {other:?}"),
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn debug_usage_and_missing_state_notices_are_typed() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, _client, _rx) = app_with_debug(root.path(), Vec::new());
        dispatch_debug(&mut app, "bogus");
        assert!(app
            .debug_panel_state
            .notice()
            .is_some_and(|notice| notice.contains("Usage: /debug")));

        let (mut app, _client, _rx) = app_with_debug(root.path(), Vec::new());
        dispatch_debug(&mut app, "breakpoints src/lib.rs zero");
        assert_eq!(
            app.debug_panel_state.notice(),
            Some("Breakpoint line must be a positive number")
        );

        let (mut app, _client, _rx) = app_with_debug(root.path(), Vec::new());
        dispatch_debug(&mut app, "breakpoints ../escape 3");
        assert!(app
            .debug_panel_state
            .notice()
            .is_some_and(|notice| notice.contains("escapes the project")));

        let (mut app, _client, _rx) = app_with_debug(root.path(), Vec::new());
        dispatch_debug(&mut app, "continue");
        assert_eq!(
            app.debug_panel_state.notice(),
            Some("No active debug session")
        );

        let (mut app, _client, _rx) = app_with_debug(root.path(), Vec::new());
        dispatch_debug(&mut app, "watch foo");
        assert_eq!(
            app.debug_panel_state.notice(),
            Some("No active debug session")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn breakpoints_set_form_never_toggles_an_existing_line_off() {
        let root = tempfile::tempdir().expect("tempdir");
        let (mut app, client, mut rx) = app_with_debug(root.path(), Vec::new());
        seed_loaded(
            &mut app,
            DebugOperationDto::BreakpointsGet,
            DebugResultDto::Breakpoints {
                breakpoints: vec![breakpoint("src/lib.rs", 12)],
            },
        );
        dispatch_debug(&mut app, "breakpoints src/lib.rs 12");
        for _ in 0..5 {
            let _ = next_command(&mut rx).await;
        }
        let requests = client.take_requests();
        let set = requests
            .iter()
            .map(debug_operation)
            .find(|operation| matches!(operation, DebugOperationDto::SetBreakpoints { .. }))
            .expect("a SetBreakpoints request");
        assert_eq!(
            set,
            &DebugOperationDto::SetBreakpoints {
                debug_session_id: None,
                source_path: "src/lib.rs".into(),
                lines: vec![12],
            }
        );
    }

    #[test]
    fn pending_set_breakpoint_runs_after_the_breakpoint_cache_loads() {
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        state.set_pending_set_breakpoint("src/lib.rs".into(), 9);
        let (id, generation) = state
            .begin_request(DebugOperationDto::BreakpointsGet)
            .expect("scope");
        let follow_up = state
            .apply_loaded(
                id,
                generation,
                Some(DebugResultDto::Breakpoints {
                    breakpoints: vec![breakpoint("src/lib.rs", 2)],
                }),
                None,
            )
            .expect("a follow-up SetBreakpoints");
        assert_eq!(
            follow_up,
            DebugOperationDto::SetBreakpoints {
                debug_session_id: None,
                source_path: "src/lib.rs".into(),
                lines: vec![2, 9],
            }
        );
        assert!(state.breakpoints_loaded());
    }

    #[test]
    fn set_breakpoints_completion_merges_only_its_source_into_the_cache() {
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        let (id, generation) = state
            .begin_request(DebugOperationDto::BreakpointsGet)
            .expect("scope");
        state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Breakpoints {
                breakpoints: vec![breakpoint("src/lib.rs", 2), breakpoint("src/main.rs", 5)],
            }),
            None,
        );
        let (id, generation) = state
            .begin_request(DebugOperationDto::SetBreakpoints {
                debug_session_id: None,
                source_path: "src/lib.rs".into(),
                lines: vec![2, 4],
            })
            .expect("scope");
        state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Breakpoints {
                breakpoints: vec![breakpoint("src/lib.rs", 2), breakpoint("src/lib.rs", 4)],
            }),
            None,
        );
        assert_eq!(state.breakpoint_lines("src/lib.rs"), vec![2, 4]);
        assert_eq!(state.breakpoint_lines("src/main.rs"), vec![5]);
    }

    #[test]
    fn console_input_completion_requests_the_console_snapshot() {
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        let (id, generation) = state
            .begin_request(DebugOperationDto::ConsoleInput {
                debug_session_id: "s1".into(),
                command: "print 1".into(),
            })
            .expect("scope");
        let follow_up = state
            .apply_loaded(
                id,
                generation,
                Some(DebugResultDto::Value {
                    result: "1".into(),
                    type_name: Some("int".into()),
                    variables_reference: 0,
                }),
                None,
            )
            .expect("a follow-up ConsoleGet");
        assert_eq!(
            follow_up,
            DebugOperationDto::ConsoleGet {
                debug_session_id: "s1".into()
            }
        );
    }

    #[test]
    fn add_watch_bounds_and_deduplicates_expressions() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let (project_id, workspace_id) = ("project-test".to_string(), "workspace-test".to_string());
        app.debug_panel_state
            .sync_scope(project_id, Some(workspace_id));
        let (id, generation) = app
            .debug_panel_state
            .begin_request(DebugOperationDto::SessionList)
            .expect("scope");
        app.debug_panel_state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Sessions {
                sessions: vec![session("s1", DebugSessionStateDto::Running)],
            }),
            None,
        );
        add_watch(&mut app, "  count  ".into());
        assert_eq!(app.debug_panel_state.watches().len(), 1);
        assert_eq!(app.debug_panel_state.watches()[0].expression, "count");
        add_watch(&mut app, "count".into());
        assert_eq!(app.debug_panel_state.watches().len(), 1);
        assert!(app
            .debug_panel_state
            .notice()
            .is_some_and(|notice| notice.contains("already present")));
    }
}
