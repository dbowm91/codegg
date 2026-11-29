//! Security review command handlers.

use crate::app::send_tui;
use crate::app::App;
use crate::app::Dialog;
use crate::app::TuiCommand;
use crate::task_lifecycle::{SecurityReviewTaskState, TuiTaskKind};

/// Legacy/back-compat security review dispatch. The slash command
/// path (`App::execute_command`'s `/security-review` branch) already
/// runs the review in a background task and posts the result via
/// `TuiCommand::SecurityReviewFinished`, so production never reaches
/// this handler. Convert it to fire-and-forget so any legacy caller
/// cannot block the TUI dispatch loop on a long-running security
/// review.
pub(crate) fn handle_security_review_run(
    app: &mut App,
    id: String,
    root: std::path::PathBuf,
    args: codegg::security::workflow::SecurityReviewCommandArgs,
    lsp_tool: Option<std::sync::Arc<codegg::tool::lsp::LspTool>>,
) {
    use crate::app::TuiCommand;
    use crate::async_cmd::spawn_registered_tui_task;
    use crate::task_lifecycle::TuiTaskKind;

    if app.core_client.is_none() {
        app.messages_state.toasts.warning("Core client unavailable");
        return;
    }

    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::SecurityReview,
        "security_review_legacy",
        async move {
            let result =
                codegg::security::workflow::run_security_review_background(root, args, lsp_tool)
                    .await;
            match result {
                Ok(receipt) => Some(TuiCommand::SecurityReviewFinished {
                    id,
                    receipt: Some(Box::new(receipt)),
                    error: None,
                }),
                Err(e) => Some(TuiCommand::SecurityReviewFinished {
                    id,
                    receipt: None,
                    error: Some(format!("Security review failed: {e}")),
                }),
            }
        },
    );
}

/// Apply a completed security review to the App: store the latest
/// receipt, push the rendered report into the message timeline, and
/// surface a success toast. Shared by the inline `SecurityReviewRun`
/// handler and the `SecurityReviewFinished` completion arm.
pub(crate) fn apply_security_review_receipt(
    app: &mut App,
    receipt: codegg::security::workflow::SecurityReviewReceipt,
) {
    use crate::components::messages::{MessageRole, MsgPart, UIMessage};
    let open_panel = receipt.args.open_panel_on_complete;
    let labeled = format!("[Security Review]\n{}", receipt.rendered_report);
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    app.messages_state.messages.messages.push(UIMessage {
        role: MessageRole::Assistant,
        parts: vec![MsgPart::Text { content: labeled }],
        timestamp: Some(timestamp),
        is_plan_mode: None,
    });
    app.messages_state.messages.scroll_to_bottom();
    app.set_latest_security_review(receipt);
    if open_panel {
        app.open_dialog(crate::Dialog::SecurityReview);
        app.messages_state
            .toasts
            .success("Security review complete — result panel opened.");
    } else {
        app.messages_state.toasts.success(
            "Security review complete — run /security-review show to open the result panel.",
        );
    }
}

pub(crate) fn handle_security_review_finished(
    app: &mut App,
    id: String,
    receipt: Option<Box<codegg::security::workflow::SecurityReviewReceipt>>,
    error: Option<String>,
) {
    // Stale completion: a different (or cancelled) run is now active.
    if app.security_review_run_id() != Some(id.as_str()) {
        return;
    }
    app.security_review_running = None;
    match (receipt, error) {
        (Some(receipt), None) => {
            apply_security_review_receipt(app, *receipt);
        }
        (_, Some(e)) => {
            app.messages_state
                .toasts
                .error(&format!("Security review failed: {e}"));
        }
        _ => {
            app.messages_state
                .toasts
                .error("Security review failed: no result returned");
        }
    }
}

pub(crate) fn dispatch_security_review(app: &mut App, argument: &str) {
    app.ui_state.command_mode = false;
    let raw_args = argument;
    let parsed_args = codegg::security::workflow::parse_security_review_args(raw_args);

    let root = match app.project_execution_context() {
        Ok(context) => context.workspace_root,
        Err(error) => {
            app.messages_state.toasts.error(&error);
            return;
        }
    };

    // Reentrancy guard: only one security review runs at a
    // time. The flag is cleared by the handler in
    // `crates/codegg-tui/src/lib.rs` on both success and failure.
    if app.security_review_running.is_some() {
        app.messages_state
            .toasts
            .warning("Security review already running. Wait for it to finish or cancel it.");
        return;
    }

    let id = codegg::security::workflow::SecurityReviewRunId::new();
    let lsp_tool = app.lsp_tool.clone();

    app.messages_state
        .toasts
        .info("Security review started. The result will appear in the message log when complete.");

    // Spawn the review in a tokio task so the renderer stays
    // responsive. The completion path sends
    // `TuiCommand::SecurityReviewFinished` back through
    // `tui_cmd_tx`. The `AbortHandle` is stored on the App
    // for the duration of the run so the user can cancel
    // via `/security-review-cancel`.
    let tx = app.tui_cmd_tx.clone();
    if let Some(tx) = tx {
        let run_id = id.0.clone();
        let task_id =
            app.task_registry
                .spawn(TuiTaskKind::SecurityReview, "security-review", async move {
                    let result = codegg::security::workflow::run_security_review_background(
                        root,
                        parsed_args,
                        lsp_tool,
                    )
                    .await;
                    let (receipt, error) = match result {
                        Ok(r) => (Some(Box::new(r)), None),
                        Err(e) => (None, Some(e)),
                    };
                    let _ = send_tui(
                        &tx,
                        TuiCommand::SecurityReviewFinished {
                            id: run_id,
                            receipt,
                            error,
                        },
                    );
                });
        app.security_review_running = Some(SecurityReviewTaskState { id: id.0, task_id });
    } else {
        // Fallback: no channel available (e.g. test fixture).
        app.messages_state
            .toasts
            .error("TUI command channel unavailable; cannot run security review");
    }
}

/// Serve `/security-review <form> [args]`.
///
/// The form is resolved against the catalog's declared paths, so a word the
/// catalog does not publish falls through to the start form rather than
/// reaching a handler it does not name. `show` and `cancel` were the retired
/// `/security-review-show` and `/security-review-cancel` ids.
pub(crate) fn dispatch_security_review_forms(app: &mut App, tail: &str) {
    let (form, rest) = crate::command_route::split_form("security_review", tail);
    match form {
        "show" => dispatch_security_review_show(app),
        "cancel" => dispatch_security_review_cancel(app),
        _ => dispatch_security_review(app, rest),
    }
}

pub(crate) fn dispatch_security_review_show(app: &mut App) {
    app.ui_state.command_mode = false;
    if app.latest_security_review.is_some() {
        app.open_dialog(Dialog::SecurityReview);
    } else {
        app.messages_state
            .toasts
            .warning("No security review result available yet. Run /security-review first.");
    }
}

pub(crate) fn dispatch_security_review_cancel(app: &mut App) {
    app.ui_state.command_mode = false;
    app.cancel_security_review();
}
