//! Edit-checkpoint history: undo, reapply and list the checked edit service's checkpoints.

use crate::app::send_tui;
use crate::app::App;
use crate::app::TuiCommand;

pub(crate) fn dispatch_edit_undo(app: &mut App, argument: &str) {
    let arg = argument;
    app.ui_state.command_mode = false;
    let (session_id, workspace_id) = match (
        app.active_session_id().map(|s| s.to_string()),
        app.active_workspace_id().map(|s| s.to_string()),
    ) {
        (Some(sid), Some(wid)) => (sid, wid),
        _ => {
            return;
        }
    };
    if let Some(ref tx) = app.tui_cmd_tx {
        if arg.is_empty() {
            let _ = send_tui(
                tx,
                TuiCommand::EditUndoLatest {
                    session_id,
                    workspace_id,
                },
            );
        } else {
            let _ = send_tui(
                tx,
                TuiCommand::EditUndo {
                    checkpoint_id: arg.to_string(),
                    session_id,
                    workspace_id,
                },
            );
        }
    } else {
        app.messages_state
            .toasts
            .warning("TUI command channel unavailable for undo");
    }
}

pub(crate) fn dispatch_edit_reapply(app: &mut App, argument: &str) {
    let arg = argument;
    app.ui_state.command_mode = false;
    let (session_id, workspace_id) = match (
        app.active_session_id().map(|s| s.to_string()),
        app.active_workspace_id().map(|s| s.to_string()),
    ) {
        (Some(sid), Some(wid)) => (sid, wid),
        _ => {
            return;
        }
    };
    if let Some(ref tx) = app.tui_cmd_tx {
        if arg.is_empty() {
            let _ = send_tui(
                tx,
                TuiCommand::EditReapplyLatest {
                    session_id,
                    workspace_id,
                },
            );
        } else {
            let _ = send_tui(
                tx,
                TuiCommand::EditReapply {
                    checkpoint_id: arg.to_string(),
                    session_id,
                    workspace_id,
                },
            );
        }
    } else {
        app.messages_state
            .toasts
            .warning("TUI command channel unavailable for reapply");
    }
}

pub(crate) fn dispatch_edit_checkpoints(app: &mut App, argument: &str) {
    let _arg = argument;
    app.ui_state.command_mode = false;
    let (session_id, workspace_id) = match (
        app.active_session_id().map(|s| s.to_string()),
        app.active_workspace_id().map(|s| s.to_string()),
    ) {
        (Some(sid), Some(wid)) => (sid, wid),
        _ => {
            return;
        }
    };
    if let Some(ref tx) = app.tui_cmd_tx {
        let _ = send_tui(
            tx,
            TuiCommand::EditCheckpointList {
                session_id,
                workspace_id,
            },
        );
    } else {
        app.messages_state
            .toasts
            .warning("TUI command channel unavailable for checkpoints");
    }
}
