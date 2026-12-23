//! TUI slash-command handlers for interactive terminals.
//!
//! Handlers drive the daemon attach/resume protocol through `CoreClient` and
//! project answers into [`crate::interactive_terminal::InteractiveTerminalController`].
//! The controller owns no PTY/process state: mutations are daemon
//! `CoreRequest::InteractiveProcess*` operations and UI changes are completions
//! applied on the event loop with stale-completion guards.
//!
//! Initiation is synchronous (validate, begin generation, spawn task; no await
//! in dispatch). Closing the terminal dialog detaches without affecting the
//! process unless explicitly terminated. Workspace routing uses the active
//! session binding, never process cwd.

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};

use crate::app::send_tui;
use crate::app::TerminalResumeRequest;
use crate::app::{App, TuiCommand};
use crate::async_cmd::spawn_registered_tui_task;
use crate::components::hint_line::HintLine;
use crate::interactive_terminal::{
    TerminalInputError, TerminalKey, TerminalKeyAction, TerminalResizeError,
};
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::interactive_process::{
    InteractiveOutputChunk, InteractiveProcessCreateRequest, InteractiveProcessMetadata,
    InteractiveResync,
};

/// Resolve the canonical workspace for a new terminal: an existing session
/// keeps its binding, otherwise the active tab supplies it. No cwd fallback.
pub(crate) fn resolve_terminal_workspace(app: &App) -> Result<String, String> {
    if let Some(session) = app.session_state.session.as_ref() {
        return session.workspace_id.clone().ok_or_else(|| {
            "The current session has no canonical checkout binding; cannot create a terminal"
                .to_string()
        });
    }

    app.project_execution_context()?
        .workspace_id
        .ok_or_else(|| {
            "The active project has no canonical checkout binding; cannot create a terminal"
                .to_string()
        })
}

/// Currently viewed terminal handle for dialog-scoped actions.
pub(crate) fn active_terminal_handle(app: &App) -> Option<String> {
    app.dialog_state.terminal_detail_handle.clone().or_else(|| {
        app.interactive_terminals
            .active_handle()
            .map(str::to_string)
    })
}

/// The operation an interactive-terminal refusal is about; all refusal wording
/// is centralized here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerminalOperation {
    Create,
    List,
    Attach,
    Resume,
    Input,
    Resize,
    Detach,
    Terminate,
}

impl TerminalOperation {
    /// The operation clause shared by both refusal causes.
    const fn subject(self) -> &'static str {
        match self {
            Self::Create => "cannot create a terminal",
            Self::List => "cannot list terminals",
            Self::Attach => "cannot attach to the terminal",
            Self::Resume => "cannot resume terminal output",
            Self::Input => "terminal input dropped",
            Self::Resize => "terminal resize dropped",
            Self::Detach => "cannot detach the terminal",
            Self::Terminate => "cannot terminate the terminal",
        }
    }
}

/// Why an interactive-terminal operation cannot run on this frontend.
///
/// `NoDaemonConnection` is a real connectivity fault; `TransportUnsupported` is
/// a frontend never wired for terminals (e.g. the `/tui` WebSocket attach
/// frontend, which has no `CoreClient`). They must never share one message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerminalRefusal {
    /// This frontend transport carries no interactive-process traffic.
    TransportUnsupported,
    /// This frontend supports terminals but has no live daemon connection.
    NoDaemonConnection,
}

impl TerminalRefusal {
    /// Classify why `app` cannot drive a terminal, or `None` when it can;
    /// `is_ws_attach_transport()` is the discriminator, not the app mode.
    fn classify(app: &App) -> Option<Self> {
        if app.core_client.is_some() {
            return None;
        }
        Some(if app.is_ws_attach_transport() {
            Self::TransportUnsupported
        } else {
            Self::NoDaemonConnection
        })
    }

    /// Operator-facing message naming the faulting component.
    fn message(self, operation: TerminalOperation) -> String {
        match self {
            Self::NoDaemonConnection => {
                format!("Daemon connection unavailable; {}", operation.subject())
            }
            Self::TransportUnsupported => format!(
                "This frontend is attached over a remote WebSocket, which does not carry \
                 interactive terminals; {}. Open one with `codegg` or `codegg daemon attach` \
                 on the machine running the daemon.",
                operation.subject()
            ),
        }
    }
}

/// The `CoreClient` for a terminal operation, or `None` with refusal already
/// reported; the classifier runs before generation, spawn or any view write.
pub(crate) fn terminal_core_client(
    app: &mut App,
    operation: TerminalOperation,
) -> Option<std::sync::Arc<dyn codegg::core::CoreClient>> {
    if let Some(client) = app.core_client.clone() {
        return Some(client);
    }
    if let Some(refusal) = TerminalRefusal::classify(app) {
        app.messages_state.toasts.error(&refusal.message(operation));
    }
    None
}

/// Start an interactive terminal from argv, returning whether the request began.
///
/// Callers gate correlation state on the answer so a pre-dispatch refusal
/// cannot leave the panel mid-create.
pub(crate) fn start_terminal_create(app: &mut App, argv: Vec<String>) -> bool {
    if argv.is_empty() {
        return false;
    }
    let workspace_id = match resolve_terminal_workspace(app) {
        Ok(workspace_id) => workspace_id,
        Err(error) => {
            app.messages_state.toasts.error(&error);
            return false;
        }
    };
    let Some(core_client) = terminal_core_client(app, TerminalOperation::Create) else {
        return false;
    };
    let request_id = app.dialog_state.terminal_request.begin();
    let command_label = argv.join(" ");
    let (cols, rows) = terminal_viewport_size();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_create",
        async move {
            let request = codegg::core::new_request(
                format!("terminal-create-{}", uuid::Uuid::new_v4()),
                CoreRequest::InteractiveProcessCreate {
                    request: InteractiveProcessCreateRequest {
                        workspace_id: workspace_id.clone(),
                        argv,
                        cwd: None,
                        env_overrides: Vec::new(),
                        cols: Some(cols),
                        rows: Some(rows),
                        scrollback_bytes: None,
                    },
                },
            );
            let result = match core_client.request(request).await {
                Ok(CoreResponse::InteractiveProcessCreated { handle, metadata }) => {
                    TuiCommand::TerminalCreateFinished {
                        request_id,
                        handle: Some(handle),
                        workspace_id: Some(metadata.workspace_id),
                        command_label: Some(command_label),
                        error: None,
                    }
                }
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalCreateFinished {
                    request_id,
                    handle: None,
                    workspace_id: None,
                    command_label: None,
                    error: Some(format!("{code}: {message}")),
                },
                Ok(other) => TuiCommand::TerminalCreateFinished {
                    request_id,
                    handle: None,
                    workspace_id: None,
                    command_label: None,
                    error: Some(format!("unexpected create response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalCreateFinished {
                    request_id,
                    handle: None,
                    workspace_id: None,
                    command_label: None,
                    error: Some(format!("create request failed: {error}")),
                },
            };
            Some(result)
        },
    );
    true
}

/// argv for the everyday interactive shell: `$SHELL` or `sh`, matching
/// [`codegg::shell::ShellRuntime`]. No `-l`; the PTY already signals interactive.
pub(crate) fn default_shell_argv() -> Vec<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "cmd.exe".to_string()
            } else {
                "sh".to_string()
            }
        });
    vec![shell]
}

/// Start the default shell and show it in the box; `/terminal` with no usable
/// terminal behind it calls this.
pub(crate) fn spawn_default_terminal(app: &mut App) {
    start_terminal_create(app, default_shell_argv());
}

/// Start the default shell for the side panel; the completion lands there
/// rather than opening a box over the surface the user is reading.
pub(crate) fn spawn_default_terminal_for_panel(app: &mut App) {
    if app.terminal_panel_spawn {
        // A create is already in flight for this panel; a second would race and orphan a shell.
        return;
    }
    // Set the bit only for an in-flight create; a refusal leaves it clear so the next attempt retries.
    app.terminal_panel_spawn = start_terminal_create(app, default_shell_argv());
}

/// Match the PTY to the usable dialog area, with a minimum useful viewport.
pub(crate) fn terminal_viewport_size() -> (u16, u16) {
    let (width, height) = crossterm::terminal::size().unwrap_or((80, 24));
    (
        width
            .saturating_sub(4)
            .clamp(1, crate::interactive_terminal::MAX_TERMINAL_SCREEN_COLS),
        height
            .saturating_sub(12)
            .clamp(1, crate::interactive_terminal::MAX_TERMINAL_SCREEN_ROWS),
    )
}

/// Resize the active PTY after the outer terminal has settled to a new size.
pub(crate) fn resize_terminal_to_viewport(app: &mut App) {
    let Some(handle) = app.dialog_state.terminal_detail_handle.clone() else {
        return;
    };
    let (cols, rows) = terminal_viewport_size();
    if app.interactive_terminals.dimensions(&handle) != Some((cols, rows)) {
        start_terminal_resize(app, handle, cols, rows);
    }
}

/// Apply a terminal-create completion on the event loop.
pub(crate) fn apply_terminal_create_finished(
    app: &mut App,
    request_id: u64,
    handle: Option<String>,
    workspace_id: Option<String>,
    command_label: Option<String>,
    error: Option<String>,
) {
    if let Some(error) = error {
        // Drop the panel route too so a failed create does not divert the next terminal.
        app.terminal_panel_spawn = false;
        if app
            .dialog_state
            .terminal_request
            .fail(request_id, error.clone())
        {
            app.messages_state.toasts.error(&error);
        }
        return;
    }
    let (Some(handle), Some(workspace_id), Some(command_label)) =
        (handle, workspace_id, command_label)
    else {
        app.terminal_panel_spawn = false;
        if app.dialog_state.terminal_request.fail(
            request_id,
            "terminal create completed without a handle".to_string(),
        ) {
            app.messages_state
                .toasts
                .error("Terminal create completed without a handle");
        }
        return;
    };
    if !app.dialog_state.terminal_request.finish(request_id) {
        return;
    }
    if !app
        .interactive_terminals
        .apply_created(handle.clone(), workspace_id, command_label, 80, 24)
    {
        app.terminal_panel_spawn = false;
        app.messages_state
            .toasts
            .warning("Terminal created but the TUI view is full");
        return;
    }
    // Creation mints the handle but no attachment; attach immediately.
    start_terminal_attach(app, handle);
}

/// Start a bounded process-list refresh from `/terminal list`.
pub(crate) fn start_terminal_list(app: &mut App) {
    let workspace_id = match resolve_terminal_workspace(app) {
        Ok(workspace_id) => workspace_id,
        Err(error) => {
            app.messages_state.toasts.error(&error);
            return;
        }
    };
    let Some(core_client) = terminal_core_client(app, TerminalOperation::List) else {
        return;
    };
    let request_id = app.dialog_state.terminal_request.begin();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect; the listing reads the caller's resolved workspace.
    let scope = crate::command_route::scope_for(app);
    let scope = codegg::protocol::core::CommandCatalogScopeDto {
        workspace_id: workspace_id.clone(),
        ..scope
    };
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_list",
        async move {
            let result = match crate::command_route::send_command(
                &core_client,
                scope,
                "terminal",
                "list",
                "",
            )
            .await
            {
                Ok(CoreResponse::InteractiveProcessList {
                    processes,
                    truncated,
                }) => {
                    let _ = truncated;
                    TuiCommand::TerminalListFinished {
                        request_id,
                        processes: Some(processes),
                        error: None,
                    }
                }
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalListFinished {
                    request_id,
                    processes: None,
                    error: Some(format!("{code}: {message}")),
                },
                Ok(other) => TuiCommand::TerminalListFinished {
                    request_id,
                    processes: None,
                    error: Some(format!("unexpected list response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalListFinished {
                    request_id,
                    processes: None,
                    error: Some(format!("list request failed: {error}")),
                },
            };
            Some(result)
        },
    );
}

/// Apply a terminal-list completion on the event loop.
pub(crate) fn apply_terminal_list_finished(
    app: &mut App,
    request_id: u64,
    processes: Option<Vec<InteractiveProcessMetadata>>,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .dialog_state
            .terminal_request
            .fail(request_id, error.clone())
        {
            app.messages_state.toasts.error(&error);
        }
        return;
    }
    let Some(processes) = processes else {
        if app.dialog_state.terminal_request.fail(
            request_id,
            "terminal list completed without processes".to_string(),
        ) {
            app.messages_state
                .toasts
                .error("Terminal list completed without processes");
        }
        return;
    };
    if !app.dialog_state.terminal_request.finish(request_id) {
        return;
    }
    app.interactive_terminals.apply_list(&processes);
    let lines = app.interactive_terminals.list_lines();
    let lines = if lines.is_empty() {
        vec!["No interactive terminals in this project".to_string()]
    } else {
        lines
    };
    app.open_info_dialog(
        crate::components::dialogs::info::InfoType::TerminalShow,
        lines,
    );
}

/// Start an attach from `/terminal attach <handle>` or internally after create/reconnect.
pub(crate) fn start_terminal_attach(app: &mut App, handle: String) {
    let Some(core_client) = terminal_core_client(app, TerminalOperation::Attach) else {
        return;
    };
    // Resume from retained cursor when re-attaching; fresh views start at oldest retained output.
    let from_seq = app.interactive_terminals.resume_cursor(&handle);
    let request_id = app.dialog_state.terminal_request.begin();
    let tx = app.tui_cmd_tx.clone();
    let scope = crate::command_route::scope_for(app);
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_attach",
        async move {
            // Argument carries handle and, when resuming, the retained cursor.
            let argument = match from_seq {
                Some(seq) => format!("{handle} {seq}"),
                None => handle.clone(),
            };
            let result = match crate::command_route::send_command(
                &core_client,
                scope,
                "terminal",
                "attach",
                &argument,
            )
            .await
            {
                Ok(CoreResponse::InteractiveProcessAttached {
                    attachment_id,
                    handle,
                    chunk,
                    resync,
                }) => TuiCommand::TerminalAttachFinished {
                    request_id,
                    handle,
                    attachment_id: Some(attachment_id),
                    chunk: Some(chunk),
                    resync,
                    error: None,
                },
                Ok(CoreResponse::InteractiveProcessResyncRequired {
                    attachment_id,
                    resync,
                }) => TuiCommand::TerminalAttachFinished {
                    request_id,
                    handle,
                    attachment_id: Some(attachment_id),
                    chunk: None,
                    resync: Some(resync),
                    error: None,
                },
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalAttachFinished {
                    request_id,
                    handle,
                    attachment_id: None,
                    chunk: None,
                    resync: None,
                    error: Some(terminal_error_hint(&code, &message)),
                },
                Ok(other) => TuiCommand::TerminalAttachFinished {
                    request_id,
                    handle,
                    attachment_id: None,
                    chunk: None,
                    resync: None,
                    error: Some(format!("unexpected attach response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalAttachFinished {
                    request_id,
                    handle,
                    attachment_id: None,
                    chunk: None,
                    resync: None,
                    error: Some(format!("attach request failed: {error}")),
                },
            };
            Some(result)
        },
    );
}

/// Apply an attach completion on the event loop.
pub(crate) fn apply_terminal_attach_finished(
    app: &mut App,
    request_id: u64,
    handle: String,
    attachment_id: Option<String>,
    chunk: Option<InteractiveOutputChunk>,
    resync: Option<InteractiveResync>,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .dialog_state
            .terminal_request
            .fail(request_id, error.clone())
        {
            app.terminal_panel_spawn = false;
            app.messages_state.toasts.error(&error);
        }
        return;
    }
    // A resync-only answer (no chunk) still carries a usable attachment.
    if chunk.is_none() && resync.is_none() {
        if app.dialog_state.terminal_request.fail(
            request_id,
            "terminal attach completed without output".to_string(),
        ) {
            app.terminal_panel_spawn = false;
            app.messages_state
                .toasts
                .error("Terminal attach completed without output");
        }
        return;
    }
    if !app.dialog_state.terminal_request.finish(request_id) {
        return;
    }
    let Some(attachment_id) = attachment_id else {
        app.terminal_panel_spawn = false;
        app.messages_state
            .toasts
            .error("Terminal attach completed without an attachment");
        return;
    };
    // Ensure a view exists for any handle the daemon knows so output is never dropped.
    if app.interactive_terminals.view(&handle).is_none() {
        let workspace_id =
            resolve_terminal_workspace(app).unwrap_or_else(|_| "unknown-workspace".to_string());
        app.interactive_terminals.apply_created(
            handle.clone(),
            workspace_id,
            "interactive".to_string(),
            80,
            24,
        );
    }
    if let Some(chunk) = chunk.as_ref() {
        match app.interactive_terminals.apply_attached(
            &handle,
            attachment_id,
            chunk,
            resync.as_ref(),
        ) {
            Ok(Some(notice)) => app.messages_state.toasts.warning(&notice),
            Ok(None) => {}
            Err(error) => {
                app.messages_state.toasts.error(&error);
                return;
            }
        }
    } else if let Some(resync) = resync {
        app.interactive_terminals.apply_resync(&handle, resync);
        app.messages_state
            .toasts
            .warning("Terminal requires resync");
    }
    if app.terminal_panel_spawn {
        // The panel is the surface already being read; opening the box too would fight for the keyboard.
        app.terminal_panel_spawn = false;
        app.panel_host.show_terminal(Some(&handle));
        // Shell paints in the column; keyboard stays Normal so Shift+J/K keeps walking and `i` enters Insert.
    } else {
        handle_terminal_show(app, handle);
    }
}

/// Start a resume from `/terminal resume [handle]`, defaulting to the active view.
pub(crate) fn start_terminal_resume(app: &mut App, handle: Option<String>) {
    let Some(handle) = handle.or_else(|| active_terminal_handle(app)) else {
        app.messages_state.toasts.warning("No terminal selected");
        return;
    };
    let (Some(attachment_id), Some(from_seq)) = (
        app.interactive_terminals.attachment_id(&handle),
        app.interactive_terminals.resume_cursor(&handle),
    ) else {
        app.messages_state
            .toasts
            .warning(&format!("Terminal {handle} has no attachment"));
        return;
    };
    let Some(core_client) = terminal_core_client(app, TerminalOperation::Resume) else {
        return;
    };
    let request_id = app.dialog_state.terminal_request.begin();
    let owner = TerminalResumeRequest::User(request_id);
    let tx = app.tui_cmd_tx.clone();
    let scope = crate::command_route::scope_for(app);
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_resume",
        async move {
            // Same request as the cadence pull: daemon chunk bound, one explicit cursor, no second cap.
            let argument = format!("{attachment_id} {from_seq}");
            let result = match crate::command_route::send_command(
                &core_client,
                scope,
                "terminal",
                "resume",
                &argument,
            )
            .await
            {
                Ok(CoreResponse::InteractiveProcessResumed { chunk, .. }) => {
                    TuiCommand::TerminalResumeFinished {
                        request: owner,
                        handle,
                        chunk: Some(chunk),
                        resync: None,
                        error: None,
                    }
                }
                Ok(CoreResponse::InteractiveProcessResyncRequired { resync, .. }) => {
                    TuiCommand::TerminalResumeFinished {
                        request: owner,
                        handle,
                        chunk: None,
                        resync: Some(resync),
                        error: None,
                    }
                }
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalResumeFinished {
                    request: owner,
                    handle,
                    chunk: None,
                    resync: None,
                    error: Some(terminal_error_hint(&code, &message)),
                },
                Ok(other) => TuiCommand::TerminalResumeFinished {
                    request: owner,
                    handle,
                    chunk: None,
                    resync: None,
                    error: Some(format!("unexpected resume response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalResumeFinished {
                    request: owner,
                    handle,
                    chunk: None,
                    resync: None,
                    error: Some(format!("resume request failed: {error}")),
                },
            };
            Some(result)
        },
    );
}

/// Apply a resume completion on the event loop for both owners.
///
/// Only the bookkeeping slot differs: a cadence pull releases its per-attachment
/// read id and never the shared generation, so it cannot swallow user operations.
pub(crate) fn apply_terminal_resume_finished(
    app: &mut App,
    owner: TerminalResumeRequest,
    handle: String,
    chunk: Option<InteractiveOutputChunk>,
    resync: Option<InteractiveResync>,
    error: Option<String>,
) {
    let from_pull = owner.pull().is_some();
    if let Some(error) = error {
        if release_resume_owner(app, &owner, &handle, Some(error.clone())) {
            if from_pull {
                // A typed daemon refusal is toasted once and kept on the view, never retried every frame.
                app.interactive_terminals
                    .note_read_refusal(&handle, error.clone());
                app.messages_state.toasts.error(&error);
            } else {
                app.messages_state.toasts.error(&error);
            }
        }
        return;
    }
    if !release_resume_owner(app, &owner, &handle, None) {
        return;
    }
    // A successful `/terminal resume` re-arms a stopped cadence.
    if !from_pull {
        app.interactive_terminals.clear_read_refusal(&handle);
    }
    if let Some(chunk) = chunk {
        match app.interactive_terminals.apply_resumed(&handle, &chunk) {
            Ok(Some(notice)) => app.messages_state.toasts.warning(&notice),
            Ok(None) => {}
            Err(error) => {
                app.messages_state.toasts.error(&error);
                return;
            }
        }
    } else if let Some(resync) = resync {
        app.interactive_terminals.apply_resync(&handle, resync);
        app.messages_state
            .toasts
            .warning("Terminal requires resync");
    }
    // Both surfaces repaint on the chunk; the box needs an explicit refresh, the panel reads on render.
    refresh_terminal_dialog(app, &handle);
}

/// Release the bookkeeping slot a resume answer claims; `false` means
/// superseded and discarded.
fn release_resume_owner(
    app: &mut App,
    owner: &TerminalResumeRequest,
    handle: &str,
    error: Option<String>,
) -> bool {
    match owner {
        TerminalResumeRequest::User(generation) => {
            let generation = *generation;
            match error {
                Some(error) => app.dialog_state.terminal_request.fail(generation, error),
                None => app.dialog_state.terminal_request.finish(generation),
            }
        }
        TerminalResumeRequest::Pull {
            read_id,
            attachment_id,
        } => app
            .interactive_terminals
            .finish_output_read(handle, *read_id, attachment_id),
    }
}

// The only output read the TUI issues on its own: rides the pump tick, matches
// `/terminal resume`'s bounded request, and holds per-attachment bookkeeping.

/// The mounted terminal surface handle (box first, then panel); background
/// views on no surface are not read.
fn mounted_terminal_surface(app: &App) -> Option<String> {
    if matches!(app.ui_state.dialog, crate::Dialog::Terminal) {
        if let Some(handle) = app.dialog_state.terminal_detail_handle.as_deref() {
            return Some(handle.to_string());
        }
    }
    app.panel_host.visible_terminal_handle()
}

/// The event-loop interval at which a mounted terminal surface is polled; a
/// sibling of the loop's other render cadences, riding the existing pump tick.
pub(crate) const TERMINAL_PULL_RENDER_INTERVAL: std::time::Duration =
    std::time::Duration::from_millis(100);

/// Whether the pump tick has a reason to stay awake on a mounted terminal's behalf.
///
/// The loop checks this before selecting; `None` parks the timed arm on
/// `pending()`, making every service behind it unreachable. Mount is the rule:
/// never gate on read-in-flight or refusal state, or the arm latches off.
/// Mirror only the pull's free early returns (mounted surface and a client).
pub(crate) fn terminal_pull_armed(app: &App) -> bool {
    // The handle allocation is bounded and avoids a second copy of the visibility rule.
    mounted_terminal_surface(app).is_some() && app.core_client.is_some()
}

/// Pull live output for the mounted terminal surface on the pump tick; returns
/// `true` when a read was issued so the tick can repaint.
pub(crate) fn service_terminal_output_pull(app: &mut App) -> bool {
    let Some(handle) = mounted_terminal_surface(app) else {
        return false;
    };
    // Flush queued input and any panel resize each tick: one ordered operation per tick,
    // decoupling resize and keystrokes from per-keypress requests.
    flush_terminal_input(app, handle.clone());
    let Some(core_client) = app.core_client.clone() else {
        return false;
    };
    let read_id = app.interactive_terminals.next_read_id();
    let Some(read) = app
        .interactive_terminals
        .begin_output_read(&handle, read_id)
    else {
        return false;
    };
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_output_pull",
        async move {
            // Same bounded request as `/terminal resume`: one cursor, daemon chunk bound, no client cap.
            let request = codegg::core::new_request(
                format!("terminal-pull-{}", uuid::Uuid::new_v4()),
                CoreRequest::InteractiveProcessResume {
                    attachment_id: read.attachment_id.clone(),
                    from_seq: read.from_seq,
                    max_bytes: None,
                },
            );
            let owner = TerminalResumeRequest::Pull {
                read_id: read.read_id,
                attachment_id: read.attachment_id,
            };
            let result = match core_client.request(request).await {
                Ok(CoreResponse::InteractiveProcessResumed { chunk, .. }) => {
                    TuiCommand::TerminalResumeFinished {
                        request: owner,
                        handle,
                        chunk: Some(chunk),
                        resync: None,
                        error: None,
                    }
                }
                Ok(CoreResponse::InteractiveProcessResyncRequired { resync, .. }) => {
                    TuiCommand::TerminalResumeFinished {
                        request: owner,
                        handle,
                        chunk: None,
                        resync: Some(resync),
                        error: None,
                    }
                }
                // Typed refusals stay typed through `terminal_error_hint`, never flattened into a generic error.
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalResumeFinished {
                    request: owner,
                    handle,
                    chunk: None,
                    resync: None,
                    error: Some(terminal_error_hint(&code, &message)),
                },
                Ok(other) => TuiCommand::TerminalResumeFinished {
                    request: owner,
                    handle,
                    chunk: None,
                    resync: None,
                    error: Some(format!("unexpected resume response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalResumeFinished {
                    request: owner,
                    handle,
                    chunk: None,
                    resync: None,
                    error: Some(format!("resume request failed: {error}")),
                },
            };
            Some(result)
        },
    );
    true
}

/// Queue explicit input bytes and flush them through one bounded input operation.
pub(crate) fn send_terminal_input(app: &mut App, handle: String, bytes: Vec<u8>) {
    if let Err(error) = app.interactive_terminals.queue_input(&handle, &bytes) {
        app.messages_state.toasts.warning(&error.to_string());
        return;
    }
    flush_terminal_input(app, handle);
}

/// Route keystroke bytes to the PTY.
///
/// The single input slot gives ordering: the first keystroke sends immediately
/// and later ones queue in order for the next tick, so no two writes run at once.
pub(crate) fn queue_terminal_input(app: &mut App, handle: String, bytes: Vec<u8>) {
    send_terminal_input(app, handle, bytes);
}

/// Put queued input back after a refused or stale flush; best effort, tracing
/// unexpected overflow.
fn requeue_terminal_input(app: &mut App, handle: &str, bytes: &[u8]) {
    match app.interactive_terminals.queue_input(handle, bytes) {
        Ok(()) => {}
        Err(TerminalInputError::NotLive(_)) | Err(TerminalInputError::UnknownHandle) => {
            tracing::debug!(
                handle,
                "terminal input dropped: terminal no longer accepts input"
            );
        }
        Err(error @ TerminalInputError::TooLarge { .. }) => {
            tracing::warn!(handle, %error, "terminal input could not be requeued");
        }
    }
}

/// Drain coalesced pending input into one bounded operation, along with any
/// panel resize queued from the render path.
pub(crate) fn flush_terminal_input(app: &mut App, handle: String) {
    flush_terminal_resize(app, &handle);
    if app.interactive_terminals.input_in_flight(&handle) {
        // An operation is outstanding: leave bytes queued for the next tick, never drop them.
        return;
    }
    let Some(pending) = app.interactive_terminals.take_pending_input(&handle) else {
        return;
    };
    // Classify before begin_input; refusing after claiming the slot would leave input_in_flight stuck.
    let Some(core_client) = terminal_core_client(app, TerminalOperation::Input) else {
        // Refusal already reported; requeue for the next flush.
        requeue_terminal_input(app, &handle, &pending);
        return;
    };
    let Some(attachment_id) = app.interactive_terminals.begin_input(&handle) else {
        // View lost its attachment; requeue while it still accepts input.
        requeue_terminal_input(app, &handle, &pending);
        return;
    };
    let request_id = app.dialog_state.terminal_request.begin();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_input",
        async move {
            let result = match core_client
                .request(codegg::core::new_request(
                    format!("terminal-input-{}", uuid::Uuid::new_v4()),
                    CoreRequest::InteractiveProcessInput {
                        attachment_id,
                        data_b64: B64.encode(&pending),
                    },
                ))
                .await
            {
                Ok(CoreResponse::InteractiveProcessInputAccepted { .. }) => {
                    TuiCommand::TerminalOpFinished {
                        request_id,
                        op: "input".to_string(),
                        handle,
                        exit_code: None,
                        exit_signal: None,
                        cols: None,
                        rows: None,
                        error: None,
                    }
                }
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "input".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(terminal_error_hint(&code, &message)),
                },
                Ok(other) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "input".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("unexpected input response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "input".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("input request failed: {error}")),
                },
            };
            Some(result)
        },
    );
}

/// Flush a resize already queued on the controller through one resize operation;
/// shared with input flush for the panel's render-path size.
pub(crate) fn flush_terminal_resize(app: &mut App, handle: &str) {
    let (Some(attachment_id), Some((cols, rows))) = (
        app.interactive_terminals.attachment_id(handle),
        app.interactive_terminals.take_pending_resize(handle),
    ) else {
        return;
    };
    send_terminal_resize(app, handle.to_string(), attachment_id, cols, rows);
}

/// Queue a resize request and flush the coalesced last-wins size.
pub(crate) fn start_terminal_resize(app: &mut App, handle: String, cols: u16, rows: u16) {
    if let Err(error) = app.interactive_terminals.queue_resize(&handle, cols, rows) {
        app.messages_state.toasts.warning(&error.to_string());
        return;
    }
    flush_terminal_resize(app, &handle);
}

/// Put a drained resize back after a refused flush; stale/live refusal is
/// expected, an invalid size is recorded.
fn requeue_terminal_resize(app: &mut App, handle: &str, cols: u16, rows: u16) {
    match app.interactive_terminals.queue_resize(handle, cols, rows) {
        Ok(()) => {}
        Err(TerminalResizeError::NotLive(_)) | Err(TerminalResizeError::UnknownHandle) => {
            tracing::debug!(
                handle,
                cols,
                rows,
                "terminal resize dropped: terminal no longer accepts resize"
            );
        }
        Err(error @ TerminalResizeError::InvalidSize { .. }) => {
            tracing::warn!(handle, %error, "terminal resize could not be requeued");
        }
    }
}

/// Issue one resize for an already-resolved attachment and size.
fn send_terminal_resize(
    app: &mut App,
    handle: String,
    attachment_id: String,
    cols: u16,
    rows: u16,
) {
    let Some(core_client) = terminal_core_client(app, TerminalOperation::Resize) else {
        // Put the drained size back rather than losing geometry; the next tick delivers it unchanged.
        requeue_terminal_resize(app, &handle, cols, rows);
        return;
    };
    let request_id = app.dialog_state.terminal_request.begin();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_resize",
        async move {
            let result = match core_client
                .request(codegg::core::new_request(
                    format!("terminal-resize-{}", uuid::Uuid::new_v4()),
                    CoreRequest::InteractiveProcessResize {
                        attachment_id,
                        cols,
                        rows,
                    },
                ))
                .await
            {
                Ok(CoreResponse::InteractiveProcessResized { cols, rows, .. }) => {
                    TuiCommand::TerminalOpFinished {
                        request_id,
                        op: "resize".to_string(),
                        handle,
                        exit_code: None,
                        exit_signal: None,
                        cols: Some(cols),
                        rows: Some(rows),
                        error: None,
                    }
                }
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "resize".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(terminal_error_hint(&code, &message)),
                },
                Ok(other) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "resize".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("unexpected resize response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "resize".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("resize request failed: {error}")),
                },
            };
            Some(result)
        },
    );
}

/// Detach the selected terminal: release the caller-owned attachment; the
/// process keeps running and scrollback stays.
pub(crate) fn start_terminal_detach(app: &mut App, handle: Option<String>) {
    let Some(handle) = handle.or_else(|| active_terminal_handle(app)) else {
        app.messages_state.toasts.warning("No terminal selected");
        return;
    };
    let Some(attachment_id) = app.interactive_terminals.attachment_id(&handle) else {
        // No attachment to release; still clear local focus state.
        app.interactive_terminals.apply_detached(&handle);
        refresh_terminal_dialog(app, &handle);
        return;
    };
    let Some(core_client) = terminal_core_client(app, TerminalOperation::Detach) else {
        return;
    };
    let request_id = app.dialog_state.terminal_request.begin();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_detach",
        async move {
            let result = match core_client
                .request(codegg::core::new_request(
                    format!("terminal-detach-{}", uuid::Uuid::new_v4()),
                    CoreRequest::InteractiveProcessDetach { attachment_id },
                ))
                .await
            {
                Ok(CoreResponse::InteractiveProcessDetached { .. }) => {
                    TuiCommand::TerminalOpFinished {
                        request_id,
                        op: "detach".to_string(),
                        handle,
                        exit_code: None,
                        exit_signal: None,
                        cols: None,
                        rows: None,
                        error: None,
                    }
                }
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "detach".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(terminal_error_hint(&code, &message)),
                },
                Ok(other) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "detach".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("unexpected detach response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "detach".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("detach request failed: {error}")),
                },
            };
            Some(result)
        },
    );
}

/// Terminate the selected terminal with daemon-owned SIGTERM-then-SIGKILL escalation.
pub(crate) fn start_terminal_terminate(app: &mut App, handle: Option<String>) {
    let Some(handle) = handle.or_else(|| active_terminal_handle(app)) else {
        app.messages_state.toasts.warning("No terminal selected");
        return;
    };
    let Some(attachment_id) = app.interactive_terminals.attachment_id(&handle) else {
        app.messages_state
            .toasts
            .warning(&format!("Terminal {handle} has no attachment"));
        return;
    };
    let Some(core_client) = terminal_core_client(app, TerminalOperation::Terminate) else {
        return;
    };
    let request_id = app.dialog_state.terminal_request.begin();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "terminal_terminate",
        async move {
            let result = match core_client
                .request(codegg::core::new_request(
                    format!("terminal-terminate-{}", uuid::Uuid::new_v4()),
                    CoreRequest::InteractiveProcessTerminate { attachment_id },
                ))
                .await
            {
                Ok(CoreResponse::InteractiveProcessTerminated {
                    handle,
                    exit_code,
                    exit_signal,
                    ..
                }) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "terminate".to_string(),
                    handle,
                    exit_code,
                    exit_signal,
                    cols: None,
                    rows: None,
                    error: None,
                },
                Ok(CoreResponse::Error { code, message }) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "terminate".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(terminal_error_hint(&code, &message)),
                },
                Ok(other) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "terminate".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("unexpected terminate response: {other:?}")),
                },
                Err(error) => TuiCommand::TerminalOpFinished {
                    request_id,
                    op: "terminate".to_string(),
                    handle,
                    exit_code: None,
                    exit_signal: None,
                    cols: None,
                    rows: None,
                    error: Some(format!("terminate request failed: {error}")),
                },
            };
            Some(result)
        },
    );
}

/// Apply an input/resize/detach/terminate/remove completion; its arguments
/// mirror the `TuiCommand::TerminalOpFinished` completion shape one-to-one.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_terminal_op_finished(
    app: &mut App,
    request_id: u64,
    op: String,
    handle: String,
    exit_code: Option<i32>,
    exit_signal: Option<i32>,
    cols: Option<u16>,
    rows: Option<u16>,
    error: Option<String>,
) {
    // Release the input slot on arrival of any completion, stale or failed, or later keystrokes stall.
    if op == "input" {
        app.interactive_terminals.finish_input(&handle);
    }
    if let Some(error) = error {
        if app
            .dialog_state
            .terminal_request
            .fail(request_id, error.clone())
        {
            app.messages_state.toasts.error(&error);
        }
        return;
    }
    if !app.dialog_state.terminal_request.finish(request_id) {
        return;
    }
    match op.as_str() {
        "detach" => {
            app.interactive_terminals.apply_detached(&handle);
        }
        "terminate" => {
            app.interactive_terminals
                .apply_terminated(&handle, exit_code, exit_signal);
        }
        "remove" => {
            app.interactive_terminals.apply_removed(&handle);
            if app.dialog_state.terminal_detail_handle.as_deref() == Some(handle.as_str()) {
                app.dialog_state.terminal_detail_handle = None;
                if matches!(app.ui_state.dialog, crate::Dialog::Terminal) {
                    app.close_dialog();
                }
            }
            return;
        }
        "resize" => {
            // Record the daemon's echoed applied size so the view matches authority.
            if let (Some(cols), Some(rows)) = (cols, rows) {
                app.interactive_terminals
                    .applied_resize(&handle, cols, rows);
            }
        }
        _ => {}
    }
    refresh_terminal_dialog(app, &handle);
}

/// Show a terminal in the box; the one entry point for `/terminal`,
/// `/terminal show` and live refresh.
pub(crate) fn show_terminal(app: &mut App, handle: String) {
    handle_terminal_show(app, handle);
}

pub(crate) fn handle_terminal_show(app: &mut App, handle: String) {
    if app.interactive_terminals.view(&handle).is_none() {
        app.messages_state
            .toasts
            .warning(&format!("Unknown terminal {handle}"));
        return;
    }
    app.interactive_terminals.set_active(&handle);
    app.dialog_state.terminal_detail_handle = Some(handle);
    let Some(shown) = app.dialog_state.terminal_detail_handle.clone() else {
        return;
    };
    // Open in Insert because `/terminal` wants a shell; focus is best-effort so
    // attaching or exited views still open for reading.
    if !app.interactive_terminals.focus(&shown) {
        tracing::debug!(
            handle = %shown,
            "terminal opened for reading: focus refused until a live attachment exists"
        );
    }
    refresh_terminal_dialog(app, &shown);
    app.ui_state.dialog = crate::Dialog::Terminal;
}

/// Refresh the open terminal dialog for `handle` if it is current; never opens or focuses.
pub(crate) fn refresh_terminal_dialog(app: &mut App, handle: &str) {
    if app.dialog_state.terminal_detail_handle.as_deref() != Some(handle) {
        return;
    }
    let Some(headers) = app.interactive_terminals.header_lines(handle) else {
        return;
    };
    let mut lines = headers;
    lines.push(String::new());
    let offset = app
        .interactive_terminals
        .viewport_offset(handle)
        .unwrap_or(0);
    lines.push(if offset > 0 {
        format!("── output ({offset} rows back) ──")
    } else {
        "── output (following) ──".to_string()
    });
    // Keep the box scroller pinned to the newest row while following; leave it alone when scrolled back.
    let follow = offset == 0;
    let mut styled_content: Vec<ratatui::text::Line<'static>> = lines
        .iter()
        .map(|line| {
            ratatui::text::Line::from(ratatui::text::Span::styled(
                line.clone(),
                ratatui::style::Style::default().fg(app.ui_state.theme.foreground),
            ))
        })
        .collect();
    let selection_style = ratatui::style::Style::default().bg(app.ui_state.theme.selection);
    let output = app
        .interactive_terminals
        .render_view(
            handle,
            200,
            // The pushed dialog is repainted by the armed cadence on every output pull, so its caret follows the same tick.
            crate::components::spinner::cursor_blink_visible_now(),
            selection_style,
        )
        .unwrap_or_default();
    // Follow the end of content, not trailing blank screen rows, so a fresh shell
    // shows its prompt instead of blank space.
    let last_used = output
        .iter()
        .rposition(|line| {
            line.spans
                .iter()
                .any(|span| !span.content.trim().is_empty())
        })
        .map(|index| index + 1)
        .unwrap_or(1)
        .max(1);
    let output = output[..last_used].to_vec();
    if output.is_empty() {
        styled_content.push(ratatui::text::Line::from("(no output yet)"));
    } else {
        styled_content.extend(output);
    }
    let mut footer = HintLine::new();
    footer
        .push_required("Esc", "close")
        .push("j/k", "scroll")
        .push("^-u/^-d", "page")
        .push("e/b", "word")
        .push("v", "select chars")
        .push("x", "select lines")
        .push("d", "delete")
        .push("space+y", "copy")
        .push("C", "clear")
        .push("i", "focus")
        .push("^-]", "unfocus")
        .push("D", "diagnostics");
    let redactions = app.interactive_terminals.redaction_count(handle);
    if redactions > 0 {
        footer.push(&format!("{redactions} deleted"), "");
    }
    if let Some(dialog) = app
        .focus_manager
        .dialog_mut_any::<crate::components::dialogs::info::InfoDialog>()
    {
        dialog.set_info_type(crate::components::dialogs::info::InfoType::TerminalShow);
        dialog.set_styled_content_preserving_scroll(styled_content);
        if follow {
            dialog.scroll_to_end();
        }
        dialog.set_theme(&app.ui_state.theme);
        dialog.set_custom_footer(footer);
    } else {
        let mut dialog = crate::components::dialogs::info::InfoDialog::new(
            std::sync::Arc::clone(&app.ui_state.theme),
            crate::components::dialogs::info::InfoType::TerminalShow,
            lines,
        );
        dialog.set_styled_content(styled_content);
        dialog.set_custom_footer(footer);
        app.focus_manager.push(Box::new(dialog));
    }
}

/// Focus one terminal's keyboard from `/terminal focus [handle]`.
pub(crate) fn focus_terminal(app: &mut App, handle: Option<String>) {
    let Some(handle) = handle.or_else(|| active_terminal_handle(app)) else {
        app.messages_state.toasts.warning("No terminal selected");
        return;
    };
    if app.interactive_terminals.focus(&handle) {
        refresh_terminal_dialog(app, &handle);
    } else {
        app.messages_state.toasts.warning(&format!(
            "Cannot focus {handle}: no live terminal is attached"
        ));
    }
}

// The side panel is a peer of the box: same map_key/classify_key gate and
// send_terminal_input. These are the app-side entry points only because focusing
// and reporting need message state the panel cannot see.

/// Take the PTY's keyboard for the terminal the panel is showing.
pub(crate) fn focus_terminal_panel(app: &mut App, handle: &str) {
    if app.interactive_terminals.view(handle).is_none() {
        app.panel_host.forget_terminal(handle);
        app.messages_state.toasts.warning("That terminal is gone");
        return;
    }
    if app.interactive_terminals.focus(handle) {
        return;
    }
    // Focus refused: re-attach a live process that lost its attachment; an exited
    // or gone handle is left for `i` to replace.
    if app.interactive_terminals.is_live(handle) {
        // Keep the panel route set so re-attach completion stays in the panel, not the box.
        app.terminal_panel_spawn = true;
        start_terminal_attach(app, handle.to_string());
    } else {
        spawn_default_terminal_for_panel(app);
    }
}

/// Make the terminal panel ready for the next key.
///
/// Selecting is a load, not typing: park a focused PTY at Normal, re-attach a
/// live detached process, or start the default shell when empty. An exited or
/// gone handle stays on screen for reading; `i` replaces it.
pub(crate) fn ready_terminal_panel(app: &mut App) {
    let Some(handle) = app.panel_host.terminal_handle().map(str::to_string) else {
        spawn_default_terminal_for_panel(app);
        return;
    };
    if app.interactive_terminals.view(&handle).is_none() {
        // View is gone; drop the handle and start the shell.
        app.panel_host.forget_terminal(&handle);
        spawn_default_terminal_for_panel(app);
        return;
    }
    // Selection is a load, not a typing session; park a focused PTY at Normal.
    if app.interactive_terminals.is_focused(&handle) {
        app.interactive_terminals.escape(&handle);
    }
    if app.interactive_terminals.is_live(&handle) {
        // Already live and attached: leave it on screen and Normal.
        if app.interactive_terminals.attachment_id(&handle).is_some() {
            return;
        }
        app.terminal_panel_spawn = true;
        start_terminal_attach(app, handle);
    }
}

/// Return the keyboard to the host, leaving the PTY running.
pub(crate) fn blur_terminal_panel(app: &mut App, handle: &str) {
    app.interactive_terminals.escape(handle);
}

/// Bytes a clear sends so the process repaints: erase-display + cursor-home,
/// then a bare newline so the shell draws PS1 after an empty command. Using
/// `clear\r` would depend on a binary in the child's PATH.
const CLEAR_THROUGH_PROCESS: &[u8] = b"\x1b[2J\x1b[H\r";

/// Clear local scrollback/screen for `handle` and ask the process to repaint.
///
/// Queue the process clear first through the bounded, permissioned input path;
/// a refusal leaves the screen alone. Then wipe locally, preserving `next_seq`
/// so later chunks continue honestly. A view with no live process clears locally
/// without refusal, and the daemon keeps streaming untouched.
pub(crate) fn clear_terminal(app: &mut App, handle: &str) {
    if app.interactive_terminals.view(handle).is_none() {
        app.messages_state
            .toasts
            .warning("No terminal selected to clear");
        return;
    }
    match app
        .interactive_terminals
        .queue_input(handle, CLEAR_THROUGH_PROCESS)
    {
        Ok(()) | Err(TerminalInputError::NotLive(_)) => {}
        Err(error) => {
            app.messages_state.toasts.warning(&error.to_string());
            return;
        }
    }
    if app.interactive_terminals.clear_scrollback(handle) {
        // Repaint the box if it shows the same view so the clear is visible there.
        if app.dialog_state.terminal_detail_handle.as_deref() == Some(handle) {
            refresh_terminal_dialog(app, handle);
        }
        // Flush the clear bytes immediately rather than waiting for the tick.
        flush_terminal_input(app, handle.to_string());
    }
}

/// Close the terminal dialog, detaching the viewed terminal unless
/// `terminate` is set.
pub(crate) fn close_terminal_view(app: &mut App, terminate: bool) {
    if let Some(handle) = app.dialog_state.terminal_detail_handle.clone() {
        if terminate {
            start_terminal_terminate(app, Some(handle));
        } else {
            // Detach is a local no-op without an attachment; otherwise one bounded detach.
            start_terminal_detach(app, Some(handle));
        }
    }
    app.dialog_state.terminal_detail_handle = None;
}

/// Route one dialog key through the terminal focus gate; returns `true` when
/// terminal handling consumed it.
///
/// In Insert every printable key, Enter, Backspace, Tab, arrows and Ctrl-C/D go
/// to the PTY; Esc leaves to reader mode and never reaches the child.
pub(crate) fn handle_terminal_key(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};

    let Some(handle) = app.dialog_state.terminal_detail_handle.clone() else {
        return false;
    };
    if app.interactive_terminals.view(&handle).is_none() {
        return false;
    }
    let focused = app.interactive_terminals.is_focused(&handle);

    // Explicit focus entry: `i` while reading (mirrors Normal-mode focus).
    if !focused && matches!(key.code, KeyCode::Char('i')) && key.modifiers == KeyModifiers::NONE {
        focus_terminal(app, Some(handle));
        return true;
    }

    if !focused {
        // Reading: a directional gesture docks this box into the side panel, handled here because modal routing short-circuits bindings.
        if let Some(dir) = crate::panels::direction_of(key) {
            app.process_msg(crate::app::TuiMsg::MoveDirection(dir));
            return true;
        }
        // Helm navigation is owned here because the terminal viewport's scrollback lives on the controller.
        if handle_terminal_nav(app, &handle, key) {
            return true;
        }
        // Esc closes (detaches) unless a selection is armed, which Esc drops first.
        if matches!(key.code, KeyCode::Esc) {
            if app.interactive_terminals.selection(&handle).is_some() {
                app.interactive_terminals.cancel_selection(&handle);
                refresh_terminal_dialog(app, &handle);
                return true;
            }
            close_terminal_view(app, false);
            app.close_dialog();
            return true;
        }
        // Unclaimed reader-mode keys belong to the box scroll, not the prompt.
        return matches!(
            key.code,
            KeyCode::Down | KeyCode::Up | KeyCode::PageDown | KeyCode::PageUp
        );
    }

    // Focused: every key goes through the focus gate; Esc leaves focus.
    let terminal_key = map_key(key);
    match app
        .interactive_terminals
        .classify_focused(&handle, terminal_key)
    {
        TerminalKeyAction::EscapeFocus => {
            app.interactive_terminals.escape(&handle);
            refresh_terminal_dialog(app, &handle);
            true
        }
        TerminalKeyAction::Forward(bytes) => {
            queue_terminal_input(app, handle.clone(), bytes);
            refresh_terminal_dialog(app, &handle);
            true
        }
        TerminalKeyAction::Ignored => true,
    }
}

/// Helix-style navigation, selection and clear shared by the box and docked panel.
///
/// Claimed only while viewing; focused INS keys go through [`classify_key`] to
/// the PTY. Returns whether the key was consumed.
pub(crate) fn handle_terminal_nav(
    app: &mut App,
    handle: &str,
    key: crossterm::event::KeyEvent,
) -> bool {
    let outcome = apply_nav(&mut app.interactive_terminals, handle, key);
    if outcome == NavOutcome::ClearRequested {
        clear_terminal(app, handle);
        return true;
    }
    if outcome == NavOutcome::Unhandled {
        return false;
    }
    refresh_terminal_dialog(app, handle);
    true
}

/// What [`apply_nav`] did, from the caller's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavOutcome {
    /// Navigation, selection, or a yank happened; redraw.
    Handled,
    /// The key was not a navigation key; route it normally.
    Unhandled,
    /// The clear verb fired and the caller must run it through the daemon.
    ClearRequested,
}

/// Apply one navigation key to the controller; split out so the panel (no
/// `App`) shares all verbs except daemon-bound clear.
pub(crate) fn apply_nav(
    terminals: &mut crate::interactive_terminal::InteractiveTerminalController,
    handle: &str,
    key: crossterm::event::KeyEvent,
) -> NavOutcome {
    use crossterm::event::{KeyCode, KeyModifiers};

    if terminals.view(handle).is_none() {
        return NavOutcome::Unhandled;
    }

    // space+y arrives as two legacy keys, so prefix is state; a non-y key disarms then resolves normally.
    if terminals.prefix_pending(handle) {
        terminals.set_prefix_pending(handle, false);
        if matches!(key.code, KeyCode::Char('y')) && key.modifiers == KeyModifiers::NONE {
            // Yank failure is unreported here (no `App`); selection survives so the reader can retry.
            if let Some(text) = terminals.selected_text(handle) {
                let _ = codegg::util::clipboard::copy_to_clipboard(&text);
            }
            return NavOutcome::Handled;
        }
    }

    match classify_nav_key(key) {
        TerminalNavAction::Move(drow, dcol) => {
            terminals.move_cursor(handle, drow, dcol);
        }
        TerminalNavAction::Page(direction) => {
            terminals.page_by(handle, direction);
        }
        TerminalNavAction::Word(forward) => {
            terminals.word_motion(handle, forward);
        }
        TerminalNavAction::SelectChar => {
            terminals.toggle_char_selection(handle);
        }
        TerminalNavAction::SelectLine => {
            terminals.toggle_line_selection(handle);
        }
        TerminalNavAction::DeleteSelection => {
            // Claim a bare `d` even with no selection so it cannot reach the global OpenDiff binding.
            terminals.delete_selection(handle);
        }
        TerminalNavAction::YankPrefix => {
            terminals.set_prefix_pending(handle, true);
        }

        TerminalNavAction::Clear => {
            terminals.cancel_selection(handle);
            terminals.set_prefix_pending(handle, false);
            return NavOutcome::ClearRequested;
        }
        TerminalNavAction::ToggleDiagnostics => {
            terminals.toggle_diagnostics(handle);
        }
        TerminalNavAction::Unhandled => return NavOutcome::Unhandled,
    }
    NavOutcome::Handled
}

/// One navigation verb resolved from a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerminalNavAction {
    /// Move the cursor by rows and columns; scrolls at the edges.
    Move(i32, i32),
    /// Page the viewport; positive walks toward older output.
    Page(i32),
    /// Helix `e` / `b` — jump to the next/previous word boundary.
    Word(bool),
    /// Helix `v` — toggle character-granularity selection.
    SelectChar,
    /// Helix `x` — whole-line selection, growing one line per press.
    SelectLine,
    /// Helix `d` — delete the held selection from this view.
    DeleteSelection,
    /// Arm the `space` prefix awaiting `y`.
    YankPrefix,
    /// Helix `C` — clear scrollback and screen; the process keeps running.
    Clear,
    /// Helix `D` — fold the full diagnostics dump in or out of the box.
    ToggleDiagnostics,
    /// Not a navigation key; let the caller route it.
    Unhandled,
}

/// Resolve a Normal-mode key event into a terminal navigation verb.
///
/// `d` and `C` are claimed here because a focused panel is consulted before
/// global bindings; uppercase is accepted with and without SHIFT.
pub(crate) fn classify_nav_key(key: crossterm::event::KeyEvent) -> TerminalNavAction {
    use crossterm::event::{KeyCode, KeyModifiers};

    match (key.modifiers, key.code) {
        // Ctrl+d/u are page keys; bare `d` deletes a selection.
        (KeyModifiers::CONTROL, KeyCode::Char('d')) => TerminalNavAction::Page(1),
        (KeyModifiers::CONTROL, KeyCode::Char('u')) => TerminalNavAction::Page(-1),
        (KeyModifiers::NONE, KeyCode::Char('j')) | (KeyModifiers::NONE, KeyCode::Down) => {
            TerminalNavAction::Move(1, 0)
        }
        (KeyModifiers::NONE, KeyCode::Char('k')) | (KeyModifiers::NONE, KeyCode::Up) => {
            TerminalNavAction::Move(-1, 0)
        }
        (KeyModifiers::NONE, KeyCode::Char('h')) | (KeyModifiers::NONE, KeyCode::Left) => {
            TerminalNavAction::Move(0, -1)
        }
        (KeyModifiers::NONE, KeyCode::Char('l')) | (KeyModifiers::NONE, KeyCode::Right) => {
            TerminalNavAction::Move(0, 1)
        }
        (KeyModifiers::NONE, KeyCode::Char('e')) => TerminalNavAction::Word(true),
        (KeyModifiers::NONE, KeyCode::Char('b')) => TerminalNavAction::Word(false),
        (KeyModifiers::NONE, KeyCode::Char('v')) => TerminalNavAction::SelectChar,
        (KeyModifiers::NONE, KeyCode::Char('x')) => TerminalNavAction::SelectLine,
        (KeyModifiers::NONE, KeyCode::Char(' ')) => TerminalNavAction::YankPrefix,
        (KeyModifiers::NONE, KeyCode::Char('d')) => TerminalNavAction::DeleteSelection,
        // Clear is `C` (all four Shift/None spellings) so `d` is the delete operator.
        (KeyModifiers::NONE, KeyCode::Char('c'))
        | (KeyModifiers::NONE, KeyCode::Char('C'))
        | (KeyModifiers::SHIFT, KeyCode::Char('c'))
        | (KeyModifiers::SHIFT, KeyCode::Char('C')) => TerminalNavAction::Clear,
        // Same four-spelling rule as `C`.
        (KeyModifiers::NONE, KeyCode::Char('D'))
        | (KeyModifiers::SHIFT, KeyCode::Char('d'))
        | (KeyModifiers::SHIFT, KeyCode::Char('D')) => TerminalNavAction::ToggleDiagnostics,
        _ => TerminalNavAction::Unhandled,
    }
}

/// Map a crossterm key event to the framework-neutral terminal key, shared with the side panel.
pub(crate) fn map_key(key: crossterm::event::KeyEvent) -> TerminalKey {
    use crossterm::event::{KeyCode, KeyModifiers};
    match key.code {
        KeyCode::Char(']') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            TerminalKey::LiteralEscape
        }
        KeyCode::Esc => TerminalKey::Esc,
        KeyCode::Enter => TerminalKey::Enter,
        KeyCode::Backspace => TerminalKey::Backspace,
        KeyCode::Tab => TerminalKey::Tab,
        KeyCode::Up => TerminalKey::Up,
        KeyCode::Down => TerminalKey::Down,
        KeyCode::Left => TerminalKey::Left,
        KeyCode::Right => TerminalKey::Right,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => TerminalKey::CtrlC,
        KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => TerminalKey::CtrlD,
        KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE => TerminalKey::Char(c),
        KeyCode::Char(c) if key.modifiers == KeyModifiers::SHIFT && !c.is_control() => {
            TerminalKey::Char(c)
        }
        _ => TerminalKey::Other,
    }
}

/// Translate daemon wire-error codes into the shown failure condition; unknown
/// or foreign attachments share one code.
fn terminal_error_hint(code: &str, message: &str) -> String {
    match code {
        code if code.contains("attachment_gone") => {
            format!("{code}: attachment unknown or owned by another client ({message})")
        }
        code if code.contains("handle_gone") => {
            format!("{code}: terminal handle gone (removed or daemon restarted) ({message})")
        }
        code if code.contains("not_running") => {
            format!("{code}: process already exited; input rejected ({message})")
        }
        code if code.contains("shutting_down") => {
            format!("{code}: daemon is shutting down ({message})")
        }
        _ => format!("{code}: {message}"),
    }
}

pub(crate) fn dispatch_terminal_attach(app: &mut App, argument: &str) {
    let args = argument;
    if args.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /terminal attach <handle>".to_string()],
        );
    } else {
        crate::commands::interactive_terminal::start_terminal_attach(app, args.to_string());
    }
}

pub(crate) fn dispatch_terminal_show(app: &mut App, argument: &str) {
    let args = argument;
    if args.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /terminal show <handle>".to_string()],
        );
    } else if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(
            tx,
            TuiCommand::TerminalShow {
                handle: args.to_string(),
            },
        );
    }
}

pub(crate) fn dispatch_terminal(app: &mut App, argument: &str) {
    // A missing or dead view is answered with a shell, not a second command to run.
    let args = argument;
    let explicit = !args.is_empty();
    let handle = if explicit {
        Some(args.to_string())
    } else {
        app.interactive_terminals
            .active_handle()
            .map(str::to_string)
    };
    match handle {
        Some(handle) if app.interactive_terminals.is_live(&handle) => {
            crate::commands::interactive_terminal::show_terminal(app, handle);
        }
        // An explicitly named handle is honored as typed; say so rather than substituting a shell.
        Some(handle) if explicit => {
            if app.interactive_terminals.view(&handle).is_none() {
                app.messages_state.toasts.warning("That terminal is gone");
            } else {
                crate::commands::interactive_terminal::show_terminal(app, handle);
            }
        }
        _ => crate::commands::interactive_terminal::spawn_default_terminal(app),
    }
}

pub(crate) fn dispatch_terminal_focus(app: &mut App, argument: &str) {
    let args = argument;
    let handle = if args.is_empty() {
        None
    } else {
        Some(args.to_string())
    };
    crate::commands::interactive_terminal::focus_terminal(app, handle);
}

pub(crate) fn dispatch_terminal_send(app: &mut App, argument: &str) {
    let args = argument;
    match args.split_once(' ') {
        Some((handle, text)) if !handle.is_empty() && !text.is_empty() => {
            crate::commands::interactive_terminal::send_terminal_input(
                app,
                handle.to_string(),
                text.as_bytes().to_vec(),
            );
        }
        _ => {
            app.show_short_or_info(
                crate::components::dialogs::info::InfoType::Usage,
                vec!["Usage: /terminal send <handle> <text>".to_string()],
            );
        }
    }
}

pub(crate) fn dispatch_terminal_resume(app: &mut App, argument: &str) {
    let args = argument;
    let handle = if args.is_empty() {
        None
    } else {
        Some(args.to_string())
    };
    crate::commands::interactive_terminal::start_terminal_resume(app, handle);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::interactive_terminal::{classify_key, InteractiveTerminalController};

    fn test_chunk(text: &str) -> InteractiveOutputChunk {
        InteractiveOutputChunk {
            handle: "h-test".to_string(),
            from_seq: 0,
            next_seq: text.len() as u64,
            gap: false,
            data_b64: B64.encode(text.as_bytes()),
        }
    }

    fn test_app() -> App {
        App::new_for_testing("terminal-test".to_string())
    }

    #[test]
    fn key_mapping_reserves_ctrl_right_bracket_for_the_child_escape() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        assert_eq!(
            map_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            TerminalKey::Esc
        );
        assert_eq!(
            map_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL)),
            TerminalKey::LiteralEscape
        );
        // `Esc` is the mode key; only `Ctrl+]` carries an escape byte onward.
        assert_eq!(
            classify_key(
                true,
                map_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            ),
            TerminalKeyAction::EscapeFocus
        );
        assert_eq!(
            classify_key(
                true,
                map_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL))
            ),
            TerminalKeyAction::Forward(vec![0x1b])
        );
    }

    #[test]
    fn stale_attach_completion_is_dropped() {
        let mut app = test_app();
        let stale = app.dialog_state.terminal_request.begin();
        let _current = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            stale,
            "h-test".to_string(),
            Some("a-1".to_string()),
            Some(test_chunk("hello\n")),
            None,
            None,
        );
        assert!(
            app.interactive_terminals.view("h-test").is_none(),
            "stale attach must not create a view"
        );
        assert!(app.dialog_state.terminal_request.is_loading());
        assert_ne!(app.ui_state.dialog, crate::Dialog::Terminal);
    }

    #[test]
    fn stale_attach_error_is_suppressed() {
        let mut app = test_app();
        let stale = app.dialog_state.terminal_request.begin();
        let _current = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            stale,
            "h-test".to_string(),
            None,
            None,
            None,
            Some("interactive_handle_gone: gone".to_string()),
        );
        assert!(app.dialog_state.terminal_request.last_error().is_none());
        assert!(app.dialog_state.terminal_request.is_loading());
    }

    #[test]
    fn current_attach_completion_applies_and_opens_dialog() {
        let mut app = test_app();
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-test".to_string(),
            Some("a-1".to_string()),
            Some(test_chunk("hello\n")),
            None,
            None,
        );
        let lines = app
            .interactive_terminals
            .render_lines("h-test", 10)
            .expect("view exists");
        assert!(lines.join("\n").contains("hello"));
        assert_eq!(app.ui_state.dialog, crate::Dialog::Terminal);
        assert_eq!(
            app.dialog_state.terminal_detail_handle.as_deref(),
            Some("h-test")
        );
        assert!(!app.dialog_state.terminal_request.is_loading());
    }

    /// The box opens in Insert (program input) while the docked panel opens
    /// unfocused, where `i` is the focus gesture.
    #[test]
    fn the_box_opens_in_insert_while_the_docked_panel_still_needs_i() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = test_app();
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-test".to_string(),
            Some("a-1".to_string()),
            Some(test_chunk("$ ")),
            None,
            None,
        );
        assert_eq!(
            app.ui_state.dialog,
            crate::Dialog::Terminal,
            "the box must be open before the keystroke is meaningful"
        );
        assert!(
            app.interactive_terminals.is_focused("h-test"),
            "a freshly opened, attached box owns the keyboard: the first character a user \
             types must reach the process, not wait behind a focus gesture"
        );

        // `i` is program input here; the panel focus gesture must not leak onto a live process.
        app.on_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        assert!(
            app.interactive_terminals.is_focused("h-test"),
            "typing at a focused terminal leaves it focused; `i` is program input, not a toggle"
        );

        // Panel completion does not steal focus; terminal_panel_spawn must be set before attach lands.
        let mut app = test_app();
        app.terminal_panel_spawn = true;
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-panel".to_string(),
            Some("a-2".to_string()),
            Some(test_chunk("$ ")),
            None,
            None,
        );
        assert!(
            !app.interactive_terminals.is_focused("h-panel"),
            "an attach that lands with the panel off the keyboard must not steal focus"
        );
        assert!(
            app.ui_state.dialog != crate::Dialog::Terminal,
            "the panel route must not also raise the box"
        );
    }

    /// The panel's load paints a live attached shell but opens in Normal, so
    /// `Shift+J/K` keeps navigating; `i` enters Insert.
    #[test]
    fn a_panel_attach_renders_the_shell_without_taking_the_keyboard() {
        use crate::panels::{PanelPlacement, SidePanelId};

        let mut app = test_app();
        app.ui_state.sidebar_visible = true;
        app.panel_host
            .dock(SidePanelId::Terminal, PanelPlacement::Right);
        assert!(app.panel_host.focus(), "the panel must hold the keyboard");
        app.terminal_panel_spawn = true;
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-ready".to_string(),
            Some("a-ready".to_string()),
            Some(test_chunk("$ ")),
            None,
            None,
        );

        assert!(
            !app.interactive_terminals.is_focused("h-ready"),
            "the panel loads and renders its shell in NOR; taking the PTY keyboard on load \
             is what made Shift+J/K type into the process"
        );
        assert_eq!(
            app.panel_host.terminal_handle(),
            Some("h-ready"),
            "the loaded shell must still be the one the column renders"
        );
        assert_eq!(
            app.ui_state.dialog,
            crate::Dialog::None,
            "the panel route must not raise the box over the column it just filled"
        );
    }

    #[test]
    fn a_failed_panel_attach_does_not_keep_the_panel_mid_create() {
        use crate::panels::{PanelPlacement, SidePanelId};

        let mut app = test_app();
        app.panel_host
            .dock(SidePanelId::Terminal, PanelPlacement::Right);
        assert!(app.panel_host.focus());
        app.terminal_panel_spawn = true;
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-fail".to_string(),
            None,
            None,
            None,
            Some("attach request failed".to_string()),
        );

        assert!(
            !app.interactive_terminals.is_focused("h-fail"),
            "a failed attach must not report an input-ready panel"
        );
        assert!(
            !app.terminal_panel_spawn,
            "a failed attach must clear the panel route so the next select can retry"
        );
    }

    /// A create refused before dispatch must leave the panel correlation bit
    /// clear; a second select while one is in flight must not mint another shell.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_second_select_during_an_in_flight_create_does_not_start_another_shell() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_panel_app(dir.path(), marker_shell()).await;
        // Fixture has an in-flight create; this select must return through the guard.
        ready_terminal_panel(&mut app);

        await_terminal_create(&mut app).await;
        drain_tui_commands(&mut app).await;
        assert_eq!(
            app.interactive_terminals.len(),
            1,
            "two creates would leave two views and one orphaned shell"
        );
    }

    #[test]
    fn a_refused_create_does_not_leave_the_panel_mid_create() {
        let mut app = test_app();
        super::spawn_default_terminal_for_panel(&mut app);
        assert!(
            !app.terminal_panel_spawn,
            "a create refused before dispatch must clear the in-flight bit"
        );
    }

    #[test]
    fn stale_op_completion_is_dropped() {
        let mut app = test_app();
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-test".to_string(),
            Some("a-1".to_string()),
            Some(test_chunk("hello\n")),
            None,
            None,
        );
        assert!(app.interactive_terminals.view("h-test").is_some());

        let stale = app.dialog_state.terminal_request.begin();
        let _current = app.dialog_state.terminal_request.begin();
        apply_terminal_op_finished(
            &mut app,
            stale,
            "terminate".to_string(),
            "h-test".to_string(),
            Some(0),
            None,
            None,
            None,
            None,
        );
        assert!(
            !app.interactive_terminals
                .view("h-test")
                .expect("view")
                .link_state()
                .is_exited(),
            "stale terminate must not mark the view exited"
        );
    }

    #[test]
    fn stale_list_completion_is_dropped() {
        let mut app = test_app();
        let stale = app.dialog_state.terminal_request.begin();
        let _current = app.dialog_state.terminal_request.begin();
        apply_terminal_list_finished(&mut app, stale, Some(Vec::new()), None);
        assert!(app.interactive_terminals.is_empty());
        assert!(app.dialog_state.terminal_request.is_loading());
    }

    #[test]
    fn terminal_slash_identities_follow_the_catalog() {
        let registry = crate::command::CommandRegistry::new();
        assert!(
            registry.find_by_name_or_alias("/terminal").is_some(),
            "/terminal missing from the slash registry"
        );
        for form in ["list", "send"] {
            assert_eq!(
                crate::command_route::split_form("terminal", form).0,
                form,
                "/terminal {form} is not a declared catalog form"
            );
        }
    }

    #[test]
    fn the_default_shell_is_never_empty() {
        // `/terminal` has to produce something; empty argv would fail with nothing to do.
        let argv = default_shell_argv();
        assert_eq!(argv.len(), 1, "a plain shell takes no arguments");
        assert!(
            !argv[0].trim().is_empty(),
            "a blank $SHELL must fall through to the real default"
        );
    }

    fn nav_key(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
        nav_key_mod(code, crossterm::event::KeyModifiers::NONE)
    }

    fn nav_key_mod(
        code: crossterm::event::KeyCode,
        modifiers: crossterm::event::KeyModifiers,
    ) -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent {
            code,
            modifiers,
            kind: crossterm::event::KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        }
    }

    #[test]
    fn nav_keymap_covers_the_documented_verbs() {
        use crossterm::event::{KeyCode, KeyModifiers};

        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('j'))),
            TerminalNavAction::Move(1, 0)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('k'))),
            TerminalNavAction::Move(-1, 0)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Down)),
            TerminalNavAction::Move(1, 0)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Up)),
            TerminalNavAction::Move(-1, 0)
        );

        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('h'))),
            TerminalNavAction::Move(0, -1)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('l'))),
            TerminalNavAction::Move(0, 1)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Left)),
            TerminalNavAction::Move(0, -1)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Right)),
            TerminalNavAction::Move(0, 1)
        );

        // Ctrl+u pages to older output, Ctrl+d to newer, matching global PageUp/PageDown.
        assert_eq!(
            classify_nav_key(nav_key_mod(KeyCode::Char('u'), KeyModifiers::CONTROL)),
            TerminalNavAction::Page(-1)
        );
        assert_eq!(
            classify_nav_key(nav_key_mod(KeyCode::Char('d'), KeyModifiers::CONTROL)),
            TerminalNavAction::Page(1)
        );

        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('v'))),
            TerminalNavAction::SelectChar
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('x'))),
            TerminalNavAction::SelectLine
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char(' '))),
            TerminalNavAction::YankPrefix
        );

        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('e'))),
            TerminalNavAction::Word(true)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('b'))),
            TerminalNavAction::Word(false)
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('d'))),
            TerminalNavAction::DeleteSelection
        );
        assert_eq!(
            classify_nav_key(nav_key(KeyCode::Char('c'))),
            TerminalNavAction::Clear
        );
        // Uppercase works with and without SHIFT because terminals disagree on the encoding.
        for (code, modifiers) in [
            (KeyCode::Char('C'), KeyModifiers::NONE),
            (KeyCode::Char('C'), KeyModifiers::SHIFT),
            (KeyCode::Char('c'), KeyModifiers::SHIFT),
        ] {
            assert_eq!(
                classify_nav_key(nav_key_mod(code, modifiers)),
                TerminalNavAction::Clear,
                "{code:?}/{modifiers:?} must clear"
            );
        }
    }

    #[test]
    fn nav_keymap_claims_nothing_it_does_not_mean() {
        use crossterm::event::KeyCode;

        // `i` is focus and directionals are the host dock gesture, both claimed elsewhere.
        for code in [
            KeyCode::Char('i'),
            KeyCode::Enter,
            KeyCode::Esc,
            KeyCode::Char('H'),
            KeyCode::Char('J'),
            KeyCode::Char('K'),
            KeyCode::Char('L'),
            KeyCode::Tab,
            KeyCode::Char('y'),
        ] {
            assert_eq!(
                classify_nav_key(nav_key(code)),
                TerminalNavAction::Unhandled,
                "{code:?} must not be a navigation verb"
            );
        }
    }

    #[test]
    fn space_y_copies_and_arms_only_while_the_prefix_is_pending() {
        use crossterm::event::KeyCode;

        let mut terminals = InteractiveTerminalController::new();
        assert!(terminals.apply_created(
            "h".to_string(),
            "ws-1".to_string(),
            "cat".to_string(),
            40,
            6
        ));
        let text = "alpha\r\nbravo\r\ncharlie\r\ndelta\r\necho\r\nfoxtrot";
        let body = test_chunk(text);
        assert!(terminals
            .apply_attached("h", "a-1".to_string(), &body, None)
            .expect("attach")
            .is_none());

        assert_eq!(
            apply_nav(&mut terminals, "h", nav_key(KeyCode::Char('y'))),
            NavOutcome::Unhandled
        );

        assert_eq!(
            apply_nav(&mut terminals, "h", nav_key(KeyCode::Char('x'))),
            NavOutcome::Handled
        );
        assert_eq!(
            apply_nav(&mut terminals, "h", nav_key(KeyCode::Char(' '))),
            NavOutcome::Handled
        );
        assert!(terminals.prefix_pending("h"));
        assert_eq!(
            apply_nav(&mut terminals, "h", nav_key(KeyCode::Char('y'))),
            NavOutcome::Handled
        );
        assert!(
            !terminals.prefix_pending("h"),
            "the yank must disarm the prefix or the next `y` yanks again"
        );

        terminals.set_prefix_pending("h", true);
        assert_eq!(
            apply_nav(&mut terminals, "h", nav_key(KeyCode::Char('v'))),
            NavOutcome::Handled,
            "an unarmed key after Space is handled normally"
        );
        assert!(!terminals.prefix_pending("h"));

        assert_eq!(
            apply_nav(&mut terminals, "nope", nav_key(KeyCode::Char('j'))),
            NavOutcome::Unhandled
        );
    }

    #[test]
    fn clear_is_routed_to_the_daemon_not_applied_inline() {
        use crossterm::event::KeyCode;

        let mut terminals = InteractiveTerminalController::new();
        assert!(terminals.apply_created(
            "h".to_string(),
            "ws-1".to_string(),
            "cat".to_string(),
            40,
            6
        ));
        let body = test_chunk("alpha\r\nbravo");
        assert!(terminals
            .apply_attached("h", "a-1".to_string(), &body, None)
            .expect("attach")
            .is_none());
        terminals.toggle_line_selection("h");

        // The verb reports intent; only the command layer clears, so no unseen view is cleared.
        assert_eq!(
            apply_nav(&mut terminals, "h", nav_key(KeyCode::Char('C'))),
            NavOutcome::ClearRequested
        );
        assert!(
            terminals.selection("h").is_none(),
            "clear drops the selection it was holding"
        );
    }

    #[test]
    fn terminal_workspace_uses_active_tab_without_a_session() {
        let mut app = test_app();
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active tab");
        tab.workspace_id = Some("workspace-tab".to_string());

        assert_eq!(
            resolve_terminal_workspace(&app).expect("tab supplies workspace identity"),
            "workspace-tab"
        );
    }

    #[test]
    fn terminal_workspace_without_identity_refuses_instead_of_using_its_path() {
        let mut app = test_app();
        let tab = app
            .project_tabs
            .active_mut()
            .expect("test app has an active tab");
        tab.workspace_root = Some(std::path::PathBuf::from("/registered/workspace"));
        tab.workspace_id = None;

        let error = resolve_terminal_workspace(&app).expect_err("workspace ID is required");
        assert!(error.contains("canonical checkout binding"), "{error}");
    }

    #[test]
    fn terminal_workspace_keeps_a_bound_sessions_workspace() {
        let mut app = test_app();
        app.project_tabs
            .active_mut()
            .expect("test app has an active tab")
            .workspace_id = Some("workspace-tab".to_string());
        bind_workspace_session(
            &mut app,
            "workspace-session",
            std::path::Path::new("/session/workspace"),
        );

        assert_eq!(
            resolve_terminal_workspace(&app).expect("session binding remains authoritative"),
            "workspace-session"
        );
    }

    #[test]
    fn terminal_error_hints_name_the_condition() {
        assert!(
            terminal_error_hint("interactive_attachment_gone", "x").contains("attachment unknown")
        );
        assert!(terminal_error_hint("interactive_handle_gone", "x").contains("handle gone"));
        assert!(terminal_error_hint("interactive_not_running", "x").contains("already exited"));
    }

    // Live output pull acceptance drives the production composition end to end:
    // real PTY/protocol through CoreClient, App::on_key input, production cadence
    // reads. Assertions concern only what the user can actually see.

    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use codegg_core::workspace::{ExecutionContext, InMemoryWorkspaceStore, WorkspaceRegistry};
    use codegg_core::workspace_services::{
        ProductionWorkspaceServicesFactory, WorkspaceServicePolicy, WorkspaceServiceRegistry,
    };
    use tokio_util::sync::CancellationToken;

    use codegg::interactive_process_attach::InteractiveProcessProtocol;

    /// Production pull timeout; the pull rides the event-loop tick and adds no second timer.
    const PULL_TIMEOUT: Duration = Duration::from_secs(15);
    const CLIENT_ID: &str = "client-c001";

    /// A `CoreClient` backed by the real interactive-process protocol.
    struct PtyCoreClient {
        protocol: InteractiveProcessProtocol,
        ctx: Arc<ExecutionContext>,
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for PtyCoreClient {
        async fn request(
            &self,
            envelope: codegg::protocol::core::RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            let response = match envelope.payload {
                CoreRequest::InteractiveProcessCreate { request } => {
                    self.protocol
                        .create(
                            CLIENT_ID,
                            &self.ctx,
                            codegg_core::approval::SandboxProfile::FullHost,
                            &request,
                            None,
                        )
                        .await
                }
                CoreRequest::InteractiveProcessAttach {
                    handle,
                    from_seq,
                    max_bytes,
                } => {
                    self.protocol
                        .attach(CLIENT_ID, &handle, from_seq, max_bytes)
                        .await
                }
                CoreRequest::InteractiveProcessResume {
                    attachment_id,
                    from_seq,
                    max_bytes,
                } => {
                    self.protocol
                        .resume(CLIENT_ID, &attachment_id, from_seq, max_bytes)
                        .await
                }
                CoreRequest::InteractiveProcessInput {
                    attachment_id,
                    data_b64,
                } => {
                    self.protocol
                        .input(CLIENT_ID, &attachment_id, &data_b64)
                        .await
                }
                CoreRequest::InteractiveProcessResize {
                    attachment_id,
                    cols,
                    rows,
                } => {
                    self.protocol
                        .resize(CLIENT_ID, &attachment_id, cols, rows)
                        .await
                }
                CoreRequest::InteractiveProcessDetach { attachment_id } => {
                    self.protocol.detach(CLIENT_ID, &attachment_id).await
                }
                // Terminal effects are daemon-owned commands; the double builds the inner request
                // with the daemon's own builder and answers it with the real protocol.
                CoreRequest::CommandExecute { request } => {
                    let inner = match crate::command_route::inner_request_for_test(&request) {
                        Some(inner) => inner,
                        None => {
                            return Ok(CoreResponse::Error {
                                code: "fixture_unsupported".to_string(),
                                message: format!("{} has no daemon row", request.command_id),
                            })
                        }
                    };
                    let inner_response = match inner {
                        CoreRequest::InteractiveProcessList {
                            workspace_id,
                            limit,
                        } => {
                            self.protocol
                                .list(CLIENT_ID, workspace_id.as_deref(), limit)
                                .await
                        }
                        CoreRequest::InteractiveProcessAttach {
                            handle,
                            from_seq,
                            max_bytes,
                        } => {
                            self.protocol
                                .attach(CLIENT_ID, &handle, from_seq, max_bytes)
                                .await
                        }
                        CoreRequest::InteractiveProcessResume {
                            attachment_id,
                            from_seq,
                            max_bytes,
                        } => {
                            self.protocol
                                .resume(CLIENT_ID, &attachment_id, from_seq, max_bytes)
                                .await
                        }
                        other => CoreResponse::Error {
                            code: "fixture_unsupported".to_string(),
                            message: format!("{other:?}"),
                        },
                    };
                    // Inner response travels verbatim as the daemon's executor returns it.
                    crate::command_route::command_execute_response_for_test(
                        &request,
                        inner_response,
                    )
                }
                other => CoreResponse::Error {
                    code: "fixture_unsupported".to_string(),
                    message: format!("{other:?}"),
                },
            };
            Ok(response)
        }

        fn subscribe(
            &self,
        ) -> tokio::sync::mpsc::Receiver<
            codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
        > {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    async fn pull_test_context(root: &Path) -> Arc<ExecutionContext> {
        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.expect("registry");
        let record = registry.get_or_register(root).await.expect("register");
        let _services = WorkspaceServiceRegistry::new(
            registry,
            Arc::new(ProductionWorkspaceServicesFactory),
            WorkspaceServicePolicy::default(),
        );
        ExecutionContext::new(
            record,
            Some("session-c001".to_string()),
            CancellationToken::new(),
        )
    }

    /// A bound session so workspace resolution has a canonical identity, never cwd.
    fn bind_workspace_session(app: &mut App, workspace_id: &str, directory: &Path) {
        let session = codegg::session::models::Session {
            id: "s-c001".to_string(),
            project_id: "p-c001".to_string(),
            workspace_id: Some(workspace_id.to_string()),
            directory: directory.display().to_string(),
            ..Default::default()
        };
        app.session_state.session = Some(session);
    }

    /// Apply every `TuiCommand` published by spawned terminal tasks, as the event loop does.
    async fn drain_tui_commands(app: &mut App) -> usize {
        let mut applied = 0usize;
        while let Some(rx) = app.tui_cmd_rx.as_mut() {
            match tokio::time::timeout(Duration::from_millis(25), rx.recv()).await {
                Ok(Some(cmd)) => {
                    crate::runtime::command_dispatch::dispatch_tui_command(app, cmd).await;
                    applied += 1;
                }
                _ => break,
            }
        }
        applied
    }

    fn render_buffer_text(app: &mut App, width: u16, height: u16) -> String {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| app.render(frame))
            .expect("render must stay panic-free");
        let buffer = terminal.backend().buffer().clone();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn key(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE)
    }

    /// Type `text` then `Enter` through the real key router, one `on_key` per
    /// keystroke; no test-side shortcut into input.
    fn type_through_app(app: &mut App, text: &str) {
        for ch in text.chars() {
            app.on_key(key(crossterm::event::KeyCode::Char(ch)));
        }
        app.on_key(key(crossterm::event::KeyCode::Enter));
    }

    /// Spin the production cadence until `marker` is visible; returns the buffer.
    async fn pull_until_rendered(
        app: &mut App,
        handle: &str,
        marker: &str,
        width: u16,
        height: u16,
    ) -> String {
        let started = Instant::now();
        loop {
            // The cadence service plus the same command drain the event loop performs.
            service_terminal_output_pull(app);
            drain_tui_commands(app).await;
            // Clear transient toasts so they do not cover the output under test; production expiry is wall-clock.
            app.messages_state.toasts = crate::components::toast::ToastManager::new();
            let rendered = render_buffer_text(app, width, height);
            if rendered.contains(marker) {
                return rendered;
            }
            if started.elapsed() > PULL_TIMEOUT {
                // Include projected state in a failure: an empty box and unlearned bytes look identical in a buffer dump.
                let projected = app
                    .interactive_terminals
                    .view(handle)
                    .map(|view| {
                        format!(
                            "{}\nprojected rows: {:#?}",
                            view.status_line(),
                            app.interactive_terminals.render_lines(handle, 40)
                        )
                    })
                    .unwrap_or_else(|| "<no view>".to_string());
                panic!(
                    "the cadence never made {marker:?} visible in the rendered buffer.\n\
                 view: {projected}\n\
                 focus_manager={} dialog={:?} sidebar={} panel={:?} area={:?}\n\
                 last_render_error={:?}\n\
                 last rendered surface:\n{rendered}",
                    app.focus_manager.len(),
                    app.ui_state.dialog,
                    app.ui_state.sidebar_visible,
                    app.panel_host.active(),
                    app.dialog_area,
                    app.ui_state.last_render_error,
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// An echo-free `cat`: the marker can only appear if the TUI read PTY output and projected it.
    fn marker_shell() -> Vec<String> {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            "stty raw -echo; exec cat".to_string(),
        ]
    }

    async fn pull_test_app(dir: &Path, argv: Vec<String>) -> App {
        let mut app = pull_app(dir).await;
        start_terminal_create(&mut app, argv);
        app
    }

    /// Build the panel-route fixture; `terminal_panel_spawn` is the panel correlation bit.
    async fn pull_test_panel_app(dir: &Path, argv: Vec<String>) -> App {
        let mut app = pull_app(dir).await;
        app.ui_state.sidebar_visible = true;
        app.terminal_panel_spawn = true;
        start_terminal_create(&mut app, argv);
        app
    }

    async fn pull_app(dir: &Path) -> App {
        let ctx = pull_test_context(dir).await;
        let mut config = codegg::scheduler::config::ResolvedSchedulerConfig::default();
        config.resources.max_process_slots = 8;
        let protocol = InteractiveProcessProtocol::new(Arc::new(
            codegg::scheduler::admission::AdmissionController::new(config),
        ));
        let mut app = test_app();
        app.set_core_client(Arc::new(PtyCoreClient {
            protocol,
            ctx: ctx.clone(),
        }));
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        app.tui_cmd_tx = Some(tx);
        app.tui_cmd_rx = Some(rx);
        bind_workspace_session(&mut app, ctx.workspace_id.as_str(), dir);
        app
    }

    /// Select the terminal panel through the real panel-manager keys and return
    /// the created handle.
    ///
    /// Waits for the create completion to be applied: a single drain can stop in
    /// the 25ms quiet gap before the create materializes the view.
    async fn await_terminal_create(app: &mut App) -> String {
        let started = Instant::now();
        loop {
            if let Some(handle) = app.interactive_terminals.active_handle() {
                return handle.to_string();
            }
            assert!(
                started.elapsed() <= PULL_TIMEOUT,
                "the terminal create never landed; toasts={:?}",
                toast_messages(app)
            );
            drain_tui_commands(app).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Wait until `handle` holds a live attachment.
    ///
    /// One drain is not enough: attach is spawned by the create completion, so
    /// waiting avoids asserting against a view nobody was typing into.
    async fn await_live_attachment(app: &mut App, handle: &str) {
        let started = Instant::now();
        while app.interactive_terminals.attachment_id(handle).is_none() {
            assert!(
                started.elapsed() <= PULL_TIMEOUT,
                "the attachment for {handle} never landed; view={:?}",
                app.interactive_terminals
                    .view(handle)
                    .map(|view| view.status_line())
            );
            service_terminal_output_pull(app);
            drain_tui_commands(app).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn select_terminal_panel(app: &mut App) {
        use crate::panels::SidePanelId;
        app.ui_state.input_mode = crate::input::InputMode::Normal;
        let from = app.panel_host.active().index();
        let to = SidePanelId::Terminal.index();
        app.on_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('S'),
            crossterm::event::KeyModifiers::SHIFT,
        ));
        for _ in 0..(to + SidePanelId::ALL.len() - from) % SidePanelId::ALL.len() {
            app.on_key(key(crossterm::event::KeyCode::Char('j')));
        }
        app.on_key(key(crossterm::event::KeyCode::Enter));
        app.ui_state.input_mode = crate::input::InputMode::Normal;
        assert_eq!(
            app.panel_host.active(),
            SidePanelId::Terminal,
            "the terminal panel must be the live panel before its keys mean anything"
        );
        assert!(
            app.panel_host.is_focused(),
            "the terminal panel must hold the keyboard before its keys reach it"
        );
    }

    /// Box acceptance: create, attach, type, pull, read the rendered buffer with
    /// echo disabled so only TUI output can show the marker.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn box_rendered_buffer_shows_live_pty_output() {
        let dir = tempfile::tempdir().expect("workspace");
        let marker = "CODEGG-LIVE-PULL-BOX";
        let mut app = pull_test_app(dir.path(), marker_shell()).await;

        await_terminal_create(&mut app).await;
        assert_eq!(
            app.ui_state.dialog,
            crate::Dialog::Terminal,
            "the box must be mounted before its output can be asserted on"
        );
        let handle = app
            .dialog_state
            .terminal_detail_handle
            .clone()
            .expect("the box is showing a terminal");
        assert!(
            app.interactive_terminals.is_focused(&handle),
            "the box opens in insert, so the keystrokes below are meaningful"
        );
        assert!(
            !app.focus_manager.is_empty(),
            "the box owns a pushed dialog; without one there is nothing to render"
        );

        // Let the viewport resize land before typing; a resize flushes pending tty input.
        service_terminal_output_pull(&mut app);
        drain_tui_commands(&mut app).await;
        assert_eq!(
            app.ui_state.dialog,
            crate::Dialog::Terminal,
            "one cadence pass must not unmount the box it is reading for"
        );

        type_through_app(&mut app, marker);
        assert_eq!(
            app.ui_state.dialog,
            crate::Dialog::Terminal,
            "typing at the PTY must not unmount the box either"
        );
        let rendered = pull_until_rendered(&mut app, &handle, marker, 120, 40).await;

        assert!(
            rendered.contains(marker),
            "the box must show live PTY output; rendered surface:\n{rendered}"
        );
    }

    /// Opening the panel is the load: no keypress, and the shell is adopted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn selecting_the_terminal_panel_starts_the_shell_it_exists_for() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_app(dir.path()).await;
        app.ui_state.sidebar_visible = true;
        assert!(
            app.panel_host.terminal_handle().is_none(),
            "the fixture must start with no terminal attached"
        );

        select_terminal_panel(&mut app);

        assert!(
            app.terminal_panel_spawn,
            "selection must start the shell the panel exists for, not wait for a key"
        );
        let handle = await_terminal_create(&mut app).await;
        assert_eq!(
            app.panel_host.terminal_handle(),
            Some(handle.as_str()),
            "the panel must adopt the shell it started"
        );
        assert!(
            app.interactive_terminals.view(&handle).is_some(),
            "the adopted handle must have a view the panel can render"
        );
    }

    /// Docking *shows* the edge, so it must start the shell, not sit empty.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn docking_the_terminal_panel_starts_the_shell_it_exists_for() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_app(dir.path()).await;
        app.ui_state.sidebar_visible = true;
        assert!(
            app.panel_host.terminal_handle().is_none(),
            "the fixture must start with no terminal attached"
        );

        crate::commands::panels::move_manager_panel(
            &mut app,
            crate::panels::SidePanelId::Terminal,
            crate::panels::PanelPlacement::Left,
        );

        assert!(
            app.terminal_panel_spawn,
            "docking the panel must start the shell, not leave an empty edge"
        );
        let handle = await_terminal_create(&mut app).await;
        assert_eq!(
            app.panel_host.terminal_handle(),
            Some(handle.as_str()),
            "the docked panel must adopt the shell it started"
        );
    }

    /// Panel surface: the shell lands in the docked panel, which does not open focused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn panel_rendered_buffer_shows_live_pty_output() {
        let dir = tempfile::tempdir().expect("workspace");
        let marker = "CODEGG-LIVE-PULL-PANEL";
        let mut app = pull_test_panel_app(dir.path(), marker_shell()).await;

        drain_tui_commands(&mut app).await;
        let handle = app
            .panel_host
            .terminal_handle()
            .expect("the panel adopted the new terminal")
            .to_string();
        assert!(
            !app.interactive_terminals.is_focused(&handle),
            "the panel never steals the keyboard: `i` is the documented way in"
        );

        select_terminal_panel(&mut app);
        app.on_key(key(crossterm::event::KeyCode::Char('i')));
        assert!(
            app.interactive_terminals.is_focused(&handle),
            "`i` on a docked live terminal is the documented route into INS mode"
        );

        // Let the panel's geometry resize land before typing for the same reason.
        service_terminal_output_pull(&mut app);
        drain_tui_commands(&mut app).await;

        type_through_app(&mut app, marker);
        let rendered = pull_until_rendered(&mut app, &handle, marker, 120, 40).await;

        assert!(
            rendered.contains(marker),
            "the panel must show live PTY output; rendered surface:\n{rendered}"
        );
    }

    // The loop has to actually reach the pull: `service_terminal_output_pull`'s
    // only call site is the timed `select!` arm, which parks on `pending()` when
    // `animation_interval` returns None. The tests below assert the arm is enabled
    // for a mounted terminal.

    /// Assert the frame is idle except for the terminal so a passing
    /// [`animation_interval`] is the terminal's doing.
    fn assert_the_frame_is_idle_except_for_the_terminal(app: &App) {
        assert!(
            !app.streaming_active,
            "a streaming turn is one of the loop's pre-existing wake sources; it would \
             mask the terminal's"
        );
        assert!(
            !matches!(
                app.session_state.session_status,
                crate::app::SessionStatus::Working
            ),
            "a working turn is one of the loop's pre-existing wake sources; it would \
             mask the terminal's"
        );
        assert!(
            app.messages_state.toasts.is_empty(),
            "a live toast is one of the loop's pre-existing wake sources; it would \
             mask the terminal's"
        );
        assert!(
            app.ui_state.resize_debounce.is_none(),
            "a pending resize debounce is a pre-existing wake source; it would mask \
             the terminal's"
        );
    }

    /// Spin the production arming decision plus pull until `marker` is visible.
    ///
    /// Each pass asserts [`animation_interval`] with pre-existing contributors
    /// absent, so a pull without an arming reason cannot pass.
    async fn pull_until_rendered_armed(
        app: &mut App,
        handle: &str,
        marker: &str,
        width: u16,
        height: u16,
    ) -> String {
        let started = Instant::now();
        loop {
            // Clear toasts before asserting so a previous toast cannot arm this pass.
            app.messages_state.toasts = crate::components::toast::ToastManager::new();
            assert_the_frame_is_idle_except_for_the_terminal(app);
            assert!(
                crate::runtime::event_loop::animation_interval(app).is_some(),
                "the event loop is not armed for a mounted live terminal surface.\n\
                 `animation_interval` returned None, so the loop's timed arm selects \
                 `futures_util::future::pending()` and `service_terminal_output_pull` \
                 is never reached: output can only appear when the user presses the \
                 next key, a toast happens to be alive, or a resize debounces.\n\
                 streaming_active={} status={:?} toasts={} resize_debounce={:?} \
                 mounted={:?}",
                app.streaming_active,
                app.session_state.session_status,
                app.messages_state.toasts.len(),
                app.ui_state.resize_debounce,
                mounted_terminal_surface(app),
            );

            service_terminal_output_pull(app);
            drain_tui_commands(app).await;
            // Clear transient notifications before rendering for the same reason as the sibling helper.
            app.messages_state.toasts = crate::components::toast::ToastManager::new();
            let rendered = render_buffer_text(app, width, height);
            if rendered.contains(marker) {
                return rendered;
            }
            if started.elapsed() > PULL_TIMEOUT {
                let projected = app
                    .interactive_terminals
                    .view(handle)
                    .map(|view| {
                        format!(
                            "{}\nprojected rows: {:#?}",
                            view.status_line(),
                            app.interactive_terminals.render_lines(handle, 40)
                        )
                    })
                    .unwrap_or_else(|| "<no view>".to_string());
                panic!(
                    "the armed cadence never made {marker:?} visible in the rendered \
                     buffer.\nview: {projected}\nlast rendered surface:\n{rendered}"
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Headline acceptance: attached shell, real typed command, then no further
    /// input; output must still reach the screen via loop arming and pull.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_live_terminal_surface_repaints_with_no_further_user_input() {
        let dir = tempfile::tempdir().expect("workspace");
        let marker = "CODEGG-IDLE-LIVENESS";
        let mut app = pull_test_app(dir.path(), marker_shell()).await;

        // Create and attach are two round trips; wait for both.
        let created = await_terminal_create(&mut app).await;
        await_live_attachment(&mut app, &created).await;
        drain_tui_commands(&mut app).await;
        let handle = app
            .dialog_state
            .terminal_detail_handle
            .clone()
            .expect("the box is showing a terminal");
        assert!(
            app.interactive_terminals.is_focused(&handle),
            "the box opens in insert, so the keystrokes below are meaningful"
        );

        // Let the viewport resize land before typing; a resize flushes pending tty input.
        service_terminal_output_pull(&mut app);
        drain_tui_commands(&mut app).await;

        type_through_app(&mut app, marker);
        // Assert the surface took input so a composer turn cannot masquerade as a cadence failure.
        assert!(
            app.interactive_terminals.is_focused(&handle),
            "the box must still hold the keyboard for the process, or the marker was \
             typed into the composer instead of the PTY"
        );
        app.messages_state.toasts = crate::components::toast::ToastManager::new();

        let rendered = pull_until_rendered_armed(&mut app, &handle, marker, 120, 40).await;
        assert!(
            rendered.contains(marker),
            "a live mounted terminal must show its output without the user touching \
             anything; rendered surface:\n{rendered}"
        );
    }

    /// A docked panel that handed back the keyboard stays live; arming is keyed
    /// on mount, not focus.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_docked_terminal_keeps_output_after_the_keyboard_leaves_the_panel() {
        let dir = tempfile::tempdir().expect("workspace");
        // Short marker so the narrow docked column does not wrap it.
        let marker = "IDLE-PANEL-LIVE";
        let mut app = pull_test_panel_app(dir.path(), marker_shell()).await;

        await_terminal_create(&mut app).await;
        select_terminal_panel(&mut app);
        let handle = app
            .panel_host
            .terminal_handle()
            .expect("the panel adopted the new terminal")
            .to_string();

        app.on_key(key(crossterm::event::KeyCode::Char('i')));
        service_terminal_output_pull(&mut app);
        drain_tui_commands(&mut app).await;
        type_through_app(&mut app, marker);
        assert!(
            app.interactive_terminals.is_focused(&handle),
            "the panel must still hold the keyboard for the process, or the marker was \
             typed into the composer — which would submit a turn, park the session in \
             `Working`, and make the arming assertion below report a fixture problem \
             as a cadence problem"
        );
        app.messages_state.toasts = crate::components::toast::ToastManager::new();

        // Esc leaves Insert, then Shift+Left returns the keyboard to the main buffer.
        app.on_key(key(crossterm::event::KeyCode::Esc));
        app.on_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('H'),
            crossterm::event::KeyModifiers::SHIFT,
        ));
        assert!(
            !app.panel_host.is_focused(),
            "the main buffer owns the keyboard again"
        );
        assert!(
            app.panel_host
                .terminal_handle()
                .is_some_and(|h| mounted_terminal_surface(&app).as_deref() == Some(h)),
            "and the terminal is still on the panel"
        );

        // No keystroke, toast, resize or turn event between here and the assertion.
        let rendered = pull_until_rendered_armed(&mut app, &handle, marker, 120, 40).await;
        assert!(
            rendered.contains(marker),
            "a docked terminal must keep producing output after the keyboard leaves it; \
             rendered surface:\n{rendered}"
        );
    }

    /// An attached terminal on nobody's screen must not arm the loop; adopted is
    /// not mounted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_hidden_terminal_surface_does_not_arm_the_loop() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), marker_shell()).await;

        // Wait for both create and attach round trips.
        let handle = await_terminal_create(&mut app).await;
        await_live_attachment(&mut app, &handle).await;
        assert!(
            mounted_terminal_surface(&app).is_some(),
            "the fixture must start with a mounted surface"
        );

        app.ui_state.dialog = crate::Dialog::None;
        app.dialog_state.terminal_detail_handle = None;
        assert!(
            mounted_terminal_surface(&app).is_none(),
            "a closed box is not on anyone's screen"
        );
        assert!(
            crate::runtime::event_loop::animation_interval(&app).is_none(),
            "an unmounted surface must cost nothing: the loop parks exactly as it \
             did before any terminal existed"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_badge_names_insert_while_the_terminal_box_takes_keystrokes() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), marker_shell()).await;

        // Wait for create and attach round trips.
        let handle = await_terminal_create(&mut app).await;
        await_live_attachment(&mut app, &handle).await;
        assert!(
            app.interactive_terminals.is_focused(&handle),
            "the box opens in insert, so this is a surface with live input"
        );

        assert_eq!(
            app.composer_input_mode(),
            crate::input::InputMode::Insert,
            "a surface taking keystrokes for a process is in Insert"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_badge_returns_to_normal_after_esc_even_though_the_composer_forgot() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), marker_shell()).await;

        let handle = await_terminal_create(&mut app).await;
        await_live_attachment(&mut app, &handle).await;
        assert!(
            app.terminal_box_owns_keyboard(),
            "the premise is a live box holding the keyboard: the box is mounted \
             by the attach completion, so one drain can return with no surface \
             at all, and Esc would then prove nothing about the badge"
        );

        app.on_key(key(crossterm::event::KeyCode::Esc));

        // Composer's private mode is untouched by the box, so it still claims Insert.
        assert_eq!(
            app.ui_state.input_mode,
            crate::input::InputMode::Insert,
            "the box never writes the composer's mode, so this stale field is the trap"
        );
        assert!(
            app.terminal_box_has_keyboard(),
            "Esc leaves the box open on its reader; a closed box would answer for no surface"
        );
        assert_eq!(
            app.composer_input_mode(),
            crate::input::InputMode::Normal,
            "Esc handed the keyboard to the reader, and Normal is then the honest answer"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_docked_terminal_in_insert_is_reported_as_insert() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_panel_app(dir.path(), marker_shell()).await;

        await_terminal_create(&mut app).await;
        select_terminal_panel(&mut app);
        app.on_key(key(crossterm::event::KeyCode::Char('i')));
        let handle = app
            .panel_host
            .terminal_handle()
            .expect("the panel adopted the new terminal")
            .to_string();
        assert!(
            app.interactive_terminals.is_focused(&handle),
            "the panel now holds the keyboard for the process"
        );
        assert_eq!(
            app.ui_state.input_mode,
            crate::input::InputMode::Normal,
            "focus_panel pinned the composer's own mode to Normal: this is the field \
             the badge used to render, and it is wrong here"
        );

        assert_eq!(
            app.composer_input_mode(),
            crate::input::InputMode::Insert,
            "a panel holding a live PTY for typing is in Insert regardless of what the \
             composer privately believes"
        );

        assert!(
            app.panel_claims_space_text(),
            "the focused PTY claims the space character as shell input"
        );
        assert!(
            app.space_menu_view().is_none(),
            "a live PTY does not open the contextual menu"
        );
        app.on_key(key(crossterm::event::KeyCode::Char(' ')));
        assert!(
            app.space_menu_view().is_none(),
            "space typed into the shell never opens the menu"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_docked_terminal_reads_normal_once_it_lets_go() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_panel_app(dir.path(), marker_shell()).await;

        await_terminal_create(&mut app).await;
        select_terminal_panel(&mut app);
        // Await the attachment rather than assuming one drain covers create+attach.
        let handle = app
            .panel_host
            .terminal_handle()
            .expect("the panel adopted the new terminal")
            .to_string();
        await_live_attachment(&mut app, &handle).await;
        app.on_key(key(crossterm::event::KeyCode::Char('i')));
        app.on_key(key(crossterm::event::KeyCode::Esc));
        assert!(
            app.panel_host.is_focused(),
            "Esc leaves the PTY, not the panel: the reader still holds the keyboard"
        );

        assert_eq!(
            app.composer_input_mode(),
            crate::input::InputMode::Normal,
            "Esc handed the keys back and the reader holds them"
        );
        assert!(
            !app.panel_claims_space_text(),
            "a reading terminal does not claim space as text"
        );
        app.on_key(key(crossterm::event::KeyCode::Char(' ')));
        let view = app
            .space_menu_view()
            .expect("space opens the terminal's contextual menu");
        let keys: Vec<&str> = view
            .entries
            .iter()
            .map(|entry| entry.key.as_str())
            .collect();
        let labels: Vec<&str> = view
            .entries
            .iter()
            .map(|entry| entry.label.as_str())
            .collect();
        assert!(
            keys.contains(&"hjkl") && labels.contains(&"move"),
            "reader navigation is in the menu now: {keys:?} {labels:?}"
        );
        assert!(
            !labels.iter().any(|label| label.contains("typing")),
            "and it must not tell someone reading a shell that they are typing into it: \
             {labels:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_badge_reports_the_composers_own_mode_when_no_surface_holds_it() {
        let mut app = test_app();
        app.ui_state.input_mode = crate::input::InputMode::Insert;

        assert_eq!(
            app.composer_input_mode(),
            crate::input::InputMode::Insert,
            "with nothing else holding the keyboard the composer's mode is the truth"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reporting_the_mode_never_moves_the_keyboard() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), marker_shell()).await;
        drain_tui_commands(&mut app).await;
        let handle = app
            .dialog_state
            .terminal_detail_handle
            .clone()
            .expect("the box is showing a terminal");

        let before = (
            app.composer_input_mode(),
            app.panel_host.is_focused(),
            app.interactive_terminals.is_focused(&handle),
            app.ui_state.input_mode,
        );

        for _ in 0..3 {
            let _ = app.composer_input_mode();
            let _ = app.space_menu_view();
        }
        let _ = render_buffer_text(&mut app, 120, 40);

        assert_eq!(
            (
                app.composer_input_mode(),
                app.panel_host.is_focused(),
                app.interactive_terminals.is_focused(&handle),
                app.ui_state.input_mode,
            ),
            before,
            "reading the effective mode must not change focus, the terminal, or the \
             composer's private mode"
        );
    }

    // The /tui attach frontend's daemon is healthy but carries no
    // interactive-process traffic, so its refusal must name the transport; the
    // companion test keeps connection wording honest where it is true.

    /// A real shell that paints a prompt and repaints after every line.
    fn prompt_shell() -> Vec<String> {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            "printf 'CLEAR-PROMPT> '; while IFS= read -r line; do printf 'CLEAR-PROMPT> '; done"
                .to_string(),
        ]
    }

    /// A newly created terminal reaches its own prompt with no keystroke via the
    /// armed cadence.
    #[tokio::test(flavor = "current_thread")]
    async fn a_new_terminal_shows_the_processes_own_prompt_without_a_keystroke() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), prompt_shell()).await;
        // Wait for create and attach round trips.
        let created = await_terminal_create(&mut app).await;
        await_live_attachment(&mut app, &created).await;
        drain_tui_commands(&mut app).await;
        let handle = app
            .dialog_state
            .terminal_detail_handle
            .clone()
            .expect("the box is showing a terminal");
        await_live_attachment(&mut app, &handle).await;

        let rendered = pull_until_rendered_armed(&mut app, &handle, "CLEAR-PROMPT", 120, 40).await;

        assert!(
            rendered.contains("CLEAR-PROMPT"),
            "a fresh terminal must show the prompt its shell printed; rendered:\n{rendered}"
        );
    }

    /// `C` clears through the process so the shell redraws its prompt.
    #[tokio::test(flavor = "current_thread")]
    async fn a_cleared_terminal_is_replaced_by_a_prompt_the_process_printed() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_panel_app(dir.path(), prompt_shell()).await;
        await_terminal_create(&mut app).await;
        select_terminal_panel(&mut app);
        let handle = app
            .panel_host
            .terminal_handle()
            .expect("the panel adopted the new terminal")
            .to_string();
        await_live_attachment(&mut app, &handle).await;
        pull_until_rendered_armed(&mut app, &handle, "CLEAR-PROMPT", 120, 40).await;

        app.on_key(key(crossterm::event::KeyCode::Char('i')));
        assert!(app.interactive_terminals.is_focused(&handle));
        // Let the panel geometry resize land before typing; a resize flushes pending input.
        service_terminal_output_pull(&mut app);
        drain_tui_commands(&mut app).await;
        // Short marker so the narrow docked column does not wrap it.
        type_through_app(&mut app, "PRECLR");
        pull_until_rendered(&mut app, &handle, "PRECLR", 120, 40).await;

        app.on_key(key(crossterm::event::KeyCode::Esc));
        assert!(!app.interactive_terminals.is_focused(&handle));
        app.on_key(key(crossterm::event::KeyCode::Char('C')));

        let rendered = pull_until_rendered_armed(&mut app, &handle, "CLEAR-PROMPT", 120, 40).await;
        assert!(
            !rendered.contains("PRECLR"),
            "clear must actually clear; rendered:\n{rendered}"
        );
    }

    /// Clear must not manufacture a resync: sequence tracking stays intact so
    /// the next honest chunk continues.
    #[tokio::test(flavor = "current_thread")]
    async fn clear_preserves_the_sequence_cursor() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), prompt_shell()).await;
        drain_tui_commands(&mut app).await;
        let handle = app
            .dialog_state
            .terminal_detail_handle
            .clone()
            .expect("the box is showing a terminal");
        await_live_attachment(&mut app, &handle).await;
        pull_until_rendered(&mut app, &handle, "CLEAR-PROMPT", 120, 40).await;

        let status = |app: &App| {
            app.interactive_terminals
                .view(&handle)
                .map(|view| view.status_line())
                .unwrap_or_default()
        };
        let before = status(&app);
        clear_terminal(&mut app, &handle);
        let after = status(&app);
        let seq = |line: &str| {
            line.split("seq=")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .map(str::to_string)
        };
        assert_eq!(
            seq(&after),
            seq(&before),
            "clear must not move the sequence cursor (before {before:?}, after {after:?})"
        );
        assert!(
            !after.contains("resync"),
            "clear must not manufacture a resync: {after:?}"
        );
    }

    /// A view with no live process still clears locally and without refusal; no
    /// process can print a prompt, and no warning is shown for an unattempted write.
    #[tokio::test(flavor = "current_thread")]
    async fn clear_on_a_detached_view_clears_locally_without_a_false_refusal() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), prompt_shell()).await;
        drain_tui_commands(&mut app).await;
        let handle = app
            .dialog_state
            .terminal_detail_handle
            .clone()
            .expect("the box is showing a terminal");
        await_live_attachment(&mut app, &handle).await;
        pull_until_rendered(&mut app, &handle, "CLEAR-PROMPT", 120, 40).await;

        // Attachment released: the process runs on, nothing can be sent from here.
        app.interactive_terminals.apply_detached(&handle);
        clear_terminal(&mut app, &handle);

        let remaining = app
            .interactive_terminals
            .render_lines(&handle, 40)
            .expect("render")
            .join("\n")
            .trim()
            .to_string();
        assert!(
            remaining.is_empty(),
            "a detached view must still be clearable, got {remaining:?}"
        );
        assert!(
            toast_messages(&app).is_empty(),
            "no write was attempted, so nothing may be reported as refused: {:?}",
            toast_messages(&app)
        );
    }

    /// A refused clear reports itself and must not blank the screen without a repaint.
    #[tokio::test(flavor = "current_thread")]
    async fn a_refused_clear_reports_itself_and_leaves_the_screen_intact() {
        let dir = tempfile::tempdir().expect("workspace");
        let mut app = pull_test_app(dir.path(), prompt_shell()).await;
        // Wait for create and attach round trips.
        let handle = await_terminal_create(&mut app).await;
        await_live_attachment(&mut app, &handle).await;
        pull_until_rendered(&mut app, &handle, "CLEAR-PROMPT", 120, 40).await;

        // Fill the coalescing buffer to within the clear's length so only the clear is refused;
        // the screen must not wipe.
        let filler = vec![b'x'; crate::interactive_terminal::MAX_TERMINAL_INPUT_BYTES - 1];
        assert!(
            app.interactive_terminals
                .queue_input(&handle, &filler)
                .is_ok(),
            "the premise: the buffer is full but not yet over the bound"
        );

        clear_terminal(&mut app, &handle);

        assert!(
            toast_messages(&app)
                .iter()
                .any(|message| message.contains("exceeds the")),
            "a refused clear must name its refusal: {:?}",
            toast_messages(&app)
        );
        let remaining = app
            .interactive_terminals
            .render_lines(&handle, 40)
            .expect("render")
            .join("\n");
        assert!(
            remaining.contains("CLEAR-PROMPT"),
            "a refused clear must leave the screen intact, got {remaining:?}"
        );
    }

    /// The `/tui` WebSocket attach frontend: RemoteCore with no `CoreClient`.
    fn ws_attach_app() -> App {
        let mut app = test_app();
        app.ui_state.mode = crate::app::state::AppMode::RemoteCore {
            endpoint: "ws://localhost:3000/tui".into(),
        };
        let (tx, _rx) = tokio::sync::mpsc::channel(4);
        app.remote_send_tx = Some(tx);
        assert!(
            app.is_ws_attach_transport(),
            "the fixture must be the attach transport or it proves nothing"
        );
        app.session_state.session = Some(codegg_core::session::Session {
            id: "s-attach".into(),
            project_id: "/tmp".into(),
            workspace_id: Some("/tmp".into()),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app
    }

    /// Socket-daemon frontend before connecting; connection wording is literally true here.
    fn socket_daemon_app_without_client() -> App {
        let mut app = test_app();
        app.ui_state.mode = crate::app::state::AppMode::RemoteCore {
            endpoint: "unix:///tmp/codegg.sock".into(),
        };
        assert!(
            app.remote_send_tx.is_none() && !app.is_ws_attach_transport(),
            "without a remote channel this is the socket path, not the attach transport"
        );
        app.session_state.session = Some(codegg_core::session::Session {
            id: "s-socket".into(),
            project_id: "/tmp".into(),
            workspace_id: Some("/tmp".into()),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app
    }

    fn toast_messages(app: &App) -> Vec<String> {
        app.messages_state
            .toasts
            .iter()
            .map(|t| t.message.clone())
            .collect()
    }

    /// On the attach frontend the refusal names the transport, not the healthy daemon.
    #[test]
    fn ws_attach_refusal_names_the_transport_not_the_daemon() {
        let mut app = ws_attach_app();
        start_terminal_create(&mut app, vec!["cat".to_string()]);
        let toasts = toast_messages(&app);
        assert!(
            !toasts.is_empty(),
            "a refused terminal command must say something (J2: no silent failure)"
        );
        assert!(
            !toasts
                .iter()
                .any(|t| t.contains("Daemon connection unavailable")),
            "the daemon is healthy on this frontend; blaming it sends the reader to restart \
             something that is working. toasts: {toasts:?}"
        );
        assert!(
            toasts
                .iter()
                .any(|t| t.contains("WebSocket") && t.contains("interactive terminals")),
            "the refusal must name the transport and what it does not carry. toasts: {toasts:?}"
        );
    }

    /// The socket-daemon frontend with no live connection keeps its connection wording.
    #[test]
    fn socket_daemon_without_a_connection_still_blames_the_connection() {
        let mut app = socket_daemon_app_without_client();
        start_terminal_create(&mut app, vec!["cat".to_string()]);
        let toasts = toast_messages(&app);
        assert!(
            toasts
                .iter()
                .any(|t| t.contains("Daemon connection unavailable")),
            "no connection on a frontend that does support terminals is still a connection \
             problem. toasts: {toasts:?}"
        );
    }

    /// A refused command leaves the app untouched: no generation consumed, no task registered.
    #[test]
    fn a_refused_terminal_command_mutates_nothing() {
        for (label, mut app) in [
            ("ws-attach", ws_attach_app()),
            ("socket-daemon", socket_daemon_app_without_client()),
        ] {
            let dialog_before = app.ui_state.dialog.clone();
            let terminals_before = app.interactive_terminals.len();

            start_terminal_create(&mut app, vec!["cat".to_string()]);
            start_terminal_list(&mut app);
            start_terminal_attach(&mut app, "h-test".to_string());

            assert_eq!(
                app.ui_state.dialog, dialog_before,
                "{label}: a refused command must not open or close a dialog"
            );
            assert_eq!(
                app.interactive_terminals.len(),
                terminals_before,
                "{label}: a refused command must not create a terminal view"
            );
            assert!(
                !app.dialog_state.terminal_request.is_loading(),
                "{label}: the refusal must run before `terminal_request.begin()`, so no \
                 request generation is left outstanding"
            );
            assert_eq!(
                app.task_registry.active_count(),
                0,
                "{label}: a refused command must not register a background task"
            );
        }
    }

    /// A refused input command must leave the app untouched; refusal runs before
    /// take_pending_input/begin_input so keystrokes are not dropped or the slot stalled.
    #[test]
    fn a_refused_flush_keeps_the_bytes_and_releases_the_input_slot() {
        let mut app = socket_daemon_app_without_client();
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-test".to_string(),
            Some("a-1".to_string()),
            Some(test_chunk("$ ")),
            None,
            None,
        );
        app.interactive_terminals.finish_input("h-test");

        send_terminal_input(&mut app, "h-test".to_string(), b"ls -la\n".to_vec());

        assert!(
            !app.interactive_terminals.input_in_flight("h-test"),
            "a refused flush must not leave the input slot claimed; nothing was sent, so nothing \
             will ever complete and release it"
        );
        let mut still_queued = Vec::new();
        while let Some(bytes) = app.interactive_terminals.take_pending_input("h-test") {
            still_queued.extend_from_slice(&bytes);
        }
        assert_eq!(
            String::from_utf8_lossy(&still_queued),
            "ls -la\n",
            "the refused keystrokes must stay queued rather than being dropped"
        );
    }

    #[test]
    fn a_refused_resize_flush_keeps_the_geometry_queued() {
        let mut app = socket_daemon_app_without_client();
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-test".to_string(),
            Some("a-1".to_string()),
            Some(test_chunk("$ ")),
            None,
            None,
        );

        start_terminal_resize(&mut app, "h-test".to_string(), 120, 40);

        assert_eq!(
            app.interactive_terminals.take_pending_resize("h-test"),
            Some((120, 40)),
            "a refused resize flush must requeue the drained geometry"
        );
        assert!(
            toast_messages(&app)
                .iter()
                .any(|t| t.contains("terminal resize dropped")),
            "the refusal must still be reported"
        );
        assert_eq!(
            app.task_registry.active_count(),
            0,
            "a refused resize must not register a background request"
        );
        assert!(!app.dialog_state.terminal_request.is_loading());
    }

    #[test]
    fn a_refused_flush_on_a_detached_terminal_drops_bytes_without_claiming_the_slot() {
        let mut app = socket_daemon_app_without_client();
        let request_id = app.dialog_state.terminal_request.begin();
        apply_terminal_attach_finished(
            &mut app,
            request_id,
            "h-test".to_string(),
            Some("a-1".to_string()),
            Some(test_chunk("$ ")),
            None,
            None,
        );
        app.interactive_terminals
            .queue_input("h-test", b"ls\n")
            .expect("bytes queue while the attachment is live");
        app.interactive_terminals.apply_detached("h-test");

        flush_terminal_input(&mut app, "h-test".to_string());

        assert!(
            !app.interactive_terminals.input_in_flight("h-test"),
            "a refused flush must not leave the input slot claimed"
        );
        assert!(
            app.interactive_terminals
                .take_pending_input("h-test")
                .is_none(),
            "a detached terminal cannot requeue the drained bytes"
        );
        assert!(
            toast_messages(&app)
                .iter()
                .any(|t| t.contains("terminal input dropped")),
            "the refusal must still be reported"
        );
        assert_eq!(app.task_registry.active_count(), 0);
    }

    #[test]
    fn a_refused_focus_leaves_the_terminal_open_for_reading() {
        let mut app = test_app();
        assert!(app.interactive_terminals.apply_created(
            "h-read".to_string(),
            "ws-1".to_string(),
            "sh".to_string(),
            80,
            24,
        ));

        handle_terminal_show(&mut app, "h-read".to_string());

        assert_eq!(app.ui_state.dialog, crate::Dialog::Terminal);
        assert_eq!(
            app.dialog_state.terminal_detail_handle.as_deref(),
            Some("h-read")
        );
        assert_eq!(app.interactive_terminals.active_handle(), Some("h-read"));
        assert!(
            !app.interactive_terminals.is_focused("h-read"),
            "an attaching terminal cannot take keystrokes yet"
        );
        assert!(
            toast_messages(&app).is_empty(),
            "best-effort focus refusal opens for reading without a new toast"
        );
    }

    /// The cadence is inert where it cannot work: on an attach frontend with a
    /// mounted terminal, no task or request is issued.
    #[test]
    fn the_pull_is_inert_on_the_unsupported_transport() {
        let mut app = ws_attach_app();
        app.ui_state.dialog = crate::Dialog::Terminal;
        app.dialog_state.terminal_detail_handle = Some("h-ghost".to_string());

        for _ in 0..50 {
            assert!(
                !service_terminal_output_pull(&mut app),
                "a pull with no client and no live view must not report work"
            );
        }
        assert_eq!(
            app.task_registry.active_count(),
            0,
            "the cadence must not register one task per tick on a transport it cannot read"
        );
        assert!(
            !app.dialog_state.terminal_request.is_loading(),
            "the cadence must not consume a request generation it will never complete"
        );
        assert!(
            toast_messages(&app).is_empty(),
            "a pull that reads nothing has nothing to report; a toast per tick would be a \
             toast storm"
        );
    }

    /// Not supporting terminals does not stop keyboard handling; `on_key` has no
    /// transport branch that would swallow keystrokes.
    #[test]
    fn the_unsupported_transport_does_not_swallow_typed_keys() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = ws_attach_app();
        for c in ['h', 'i'] {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(
            app.prompt_state.prompt.get_text(),
            "hi",
            "typing must still reach the composer on the attach frontend"
        );
    }
}
