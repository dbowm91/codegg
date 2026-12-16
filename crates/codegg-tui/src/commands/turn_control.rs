//! Stopping and carrying on with the agent turn in flight.
//!
//! A turn that cannot be interrupted is a turn the user can only wait out. A
//! multi-minute `bash` build looks exactly like a disconnect: nothing moves,
//! nothing says why, and the only honest reaction is to kill the terminal.
//! This module gives that state three answers — `/stop` to interrupt it, a
//! visible stopped state, and `/start` to carry on.
//!
//! Both directions are thin by design. `CoreRequest::TurnCancel` already
//! exists and the daemon already honours it (it sets the turn's cancel
//! channel); the only thing the TUI was missing was the turn id needed to
//! address it. There is no protocol-level "resume a stopped turn", so
//! [`start`] re-submits rather than reviving a dead one.
//!
//! The spelling is `/start` rather than `/resume` because `/sessions` owns
//! the `resume` alias for session switching; see `BuiltinSlashAction::StartTurn`.

use crate::app::state::prompt::STOP_ARM_WINDOW;
use crate::app::TuiCommand;
use crate::app::{App, SessionStatus};
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::CoreResponse;

/// The prompt `/start` submits when the user has not typed one.
///
/// Deliberately empty of instructions: the agent already has the whole
/// transcript, including the turn the user just stopped, so "continue" asks
/// it to pick up where it left off rather than re-deriving what to do.
const START_PROMPT: &str = "Continue where you left off.";

/// How the stop/resume key is written wherever the user is told about it.
///
/// One spelling shared by the strip, the confirmation and the dispatch call:
/// three independently typed labels are three chances to name a key the user
/// cannot find. It is the chord, not the old bare `x`: ADR-0042 gave the bare
/// letter to the composer, so the action moved to `Ctrl+Alt+X` and the hint
/// names the key that works.
pub(crate) const STOP_KEY_LABEL: &str = "Ctrl+Alt+X";

/// Stop the running turn.
///
/// Refuses rather than guessing when there is nothing to stop, and does so
/// silently: the idle badge is the explanation, so a dialog restates it.
pub(crate) fn stop(app: &mut App) {
    if !matches!(app.session_state.session_status, SessionStatus::Working) {
        return;
    }
    let Some(session_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) else {
        crate::commands::session_seam::with_session(
            app,
            crate::commands::session_seam::DeferredAction::StopTurn,
        );
        return;
    };
    // `TurnCancel` is addressed by `(session_id, turn_id)` and the daemon
    // rejects a mismatch outright, so without the id there is nothing to send.
    // This is the honest failure rather than a turn that looks stopped and
    // keeps running.
    let Some(turn_id) = app.session_state.active_turn_id.clone() else {
        app.messages_state.toasts.error(
            "Cannot stop the agent: this turn has not reported an id yet. Try again in a moment.",
        );
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("Cannot stop the agent: the codegg core is unavailable.");
        return;
    };

    // The daemon owns the effect. The turn id travels as the
    // command's argument; the session travels in the scope.
    let scope = crate::command_route::scope_for(app);

    // Mark stopped immediately. The daemon's cooperative cancel means the turn
    // unwinds over its next poll, so waiting for `TurnCompleted` would leave a
    // visible lag between the keypress and the badge — and a user who pressed
    // stop twice needs the second press to be a no-op, not a second request.
    app.session_state.stopped_turn = true;
    clear_pending_stop_armed(app);

    spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "turn_cancel",
        async move {
            let response =
                crate::command_route::send_command(&core_client, scope, "stop", "", &turn_id).await;
            let error = match response {
                Ok(CoreResponse::Ack) => None,
                Ok(CoreResponse::Error { code, message }) => Some(format!("{code}: {message}")),
                // A refusal carries no inner response: the daemon declined to
                // run the effect at all, and its summary is the reason.
                Ok(CoreResponse::CommandExecute { result }) => Some(result.summary),
                Ok(other) => Some(format!("unexpected core response: {other:?}")),
                Err(error) => Some(error.to_string()),
            };
            Some(TuiCommand::TurnCancelRequested {
                session_id,
                turn_id,
                error,
            })
        },
    );
}

/// Apply a `TurnCancelRequested` completion.
///
/// `no_active_turn` and `turn_id_mismatch` mean the turn already finished on
/// its own between the keypress and the request — the outcome the user asked
/// for, reached without us. Reporting those as errors would punish the common
/// race, so they are absorbed and only a genuine transport failure is surfaced.
pub(crate) fn apply_cancel_result(
    app: &mut App,
    session_id: &str,
    turn_id: &str,
    error: Option<String>,
) {
    // Stale completion: a newer turn (or a session switch) owns the state now.
    if app.session_state.active_turn_id.as_deref() != Some(turn_id)
        || app.session_state.session.as_ref().map(|s| s.id.as_str()) != Some(session_id)
    {
        return;
    }
    let Some(error) = error else {
        return;
    };
    if error.starts_with("no_active_turn") || error.starts_with("turn_id_mismatch") {
        app.session_state.active_turn_id = None;
        app.session_state.stopped_turn = true;
        app.messages_state
            .toasts
            .info("The agent had already finished - nothing to stop");
        return;
    }
    // The request failed, so the turn is still running: undo the optimistic
    // badge rather than leaving a stopped agent that is not stopped.
    app.session_state.stopped_turn = false;
    app.messages_state
        .toasts
        .error(&format!("Could not stop the agent: {error}"));
}

/// Carry on after a stopped agent by starting a fresh turn.
///
/// This is a new turn, not a resurrected one: the daemon has no
/// resume-a-cancelled-turn request, and the cancelled turn's work is gone.
/// The daemon replays the stored transcript and appends the draft, so the
/// context the user means by "carry on" is carried by the daemon.
pub(crate) fn start(app: &mut App) {
    if !app.session_state.stopped_turn {
        return;
    }
    if matches!(app.session_state.session_status, SessionStatus::Working) {
        return;
    }
    // The stopped turn can no longer be cancelled, and the next turn must not
    // inherit that badge.
    app.session_state.stopped_turn = false;
    clear_pending_stop_armed(app);

    // Reached by stopping a session that has since been closed. Creating
    // one here is better than submitting into nothing.
    let Some(session_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) else {
        crate::commands::sessions::start_new_session(app);
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("Cannot carry on: the codegg core is unavailable.");
        return;
    };
    // A draft the user typed while the agent was stopped is what they meant to
    // send, so it wins over the generic continuation prompt.
    let draft = {
        let text = app.prompt_state.prompt.get_text();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            START_PROMPT.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let scope = crate::command_route::scope_for(app);

    // The daemon owns the durable transcript; this view owns its own copy.
    app.messages_state
        .messages
        .add_user_message(draft.clone(), Some(app.agent_state.plan_mode));
    app.prompt_state.prompt.clear();
    app.prompt_state.show_completions = false;

    // The daemon owns the effect: the draft travels as the command's argument.
    spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "turn_start",
        async move {
            let response =
                crate::command_route::send_command(&core_client, scope, "start_turn", "", &draft)
                    .await;
            let error = match response {
                Ok(CoreResponse::TurnAdmissionReceipt { .. }) => None,
                Ok(CoreResponse::Error { code, message }) => Some(format!("{code}: {message}")),
                Ok(CoreResponse::CommandExecute { result }) => Some(result.summary),
                Ok(other) => Some(format!("unexpected core response: {other:?}")),
                Err(error) => Some(error.to_string()),
            };
            Some(TuiCommand::TurnStartRequested { session_id, error })
        },
    );
}

pub(crate) fn retry(app: &mut App) {
    let Some(session_id) = app.session_state.session.as_ref().map(|s| s.id.clone()) else {
        app.messages_state
            .toasts
            .warning("Cannot retry: there is no failed turn.");
        return;
    };
    if matches!(app.session_state.session_status, SessionStatus::Working) {
        app.messages_state
            .toasts
            .warning("A turn is already running; retry is unavailable until it finishes.");
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("Cannot retry: the codegg core is unavailable.");
        return;
    };
    let expected_turn_id = app.session_state.failed_turn_id.clone().unwrap_or_default();
    let scope = crate::command_route::scope_for(app);

    spawn_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "turn_retry",
        async move {
            let response = crate::command_route::send_command(
                &core_client,
                scope,
                "retry",
                "",
                &expected_turn_id,
            )
            .await;
            let (turn_id, error) = match response {
                Ok(CoreResponse::TurnAdmissionReceipt { receipt }) => (Some(receipt.turn_id), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(format!("{code}: {message}")))
                }
                Ok(CoreResponse::CommandExecute { result }) => (None, Some(result.summary)),
                Ok(other) => (None, Some(format!("unexpected core response: {other:?}"))),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::TurnRetryRequested {
                session_id,
                turn_id,
                error,
            })
        },
    );
}

pub(crate) fn apply_retry_result(
    app: &mut App,
    session_id: &str,
    turn_id: Option<String>,
    error: Option<String>,
) {
    if app.session_state.session.as_ref().map(|s| s.id.as_str()) != Some(session_id) {
        return;
    }
    if let (Some(turn_id), None) = (turn_id, error.as_deref()) {
        app.session_state.active_turn_id = Some(turn_id);
        app.session_state.failed_turn_id = None;
        app.session_state.stopped_turn = false;
        app.session_state.last_error = None;
        app.set_session_status(SessionStatus::Working);
        return;
    }
    let Some(error) = error else {
        return;
    };
    if error.starts_with("no_failed_turn") {
        app.messages_state.toasts.info("No failed turn to retry.");
    } else if error.starts_with("turn_already_active") {
        app.messages_state
            .toasts
            .warning("A turn is already running; retry is unavailable until it finishes.");
    } else if error.starts_with("retry_turn_changed") {
        app.messages_state
            .toasts
            .warning("The failed turn changed; run /retry again to retry the latest failure.");
    } else if error.starts_with("retry_payload_unavailable") {
        app.messages_state
            .toasts
            .warning("This failed turn was recorded without a retryable prompt.");
    } else {
        app.messages_state
            .toasts
            .error(&format!("Could not retry: {error}"));
    }
}

/// Apply a `TurnStartRequested` completion: the daemon admitted the turn or refused it.
pub(crate) fn apply_start_result(app: &mut App, session_id: &str, error: Option<String>) {
    if app.session_state.session.as_ref().map(|s| s.id.as_str()) != Some(session_id) {
        return;
    }
    match error {
        None => app.set_session_status(SessionStatus::Working),
        Some(error) => {
            app.set_session_status(SessionStatus::Error);
            app.messages_state
                .toasts
                .error(&format!("Could not carry on: {error}"));
        }
    }
}

/// Clear an armed stop confirmation.
pub(crate) fn clear_pending_stop_armed(app: &mut App) {
    app.prompt_state.stop_armed_at = None;
}

/// Handle the stop/resume key.
///
/// One key, two meanings, chosen by state: a stopped agent carries on, a
/// working one stops. Stop is the destructive direction, so it takes a
/// confirmed second press inside [`STOP_ARM_WINDOW`] — an accidental `x` while
/// reaching for a chord must not kill a turn.
pub(crate) fn toggle_stop_or_resume(app: &mut App, key_label: &str) {
    if app.session_state.stopped_turn {
        clear_pending_stop_armed(app);
        start(app);
        return;
    }
    if !matches!(app.session_state.session_status, SessionStatus::Working) {
        clear_pending_stop_armed(app);
        return;
    }
    // Second press inside the window: commit.
    if app
        .prompt_state
        .stop_armed_at
        .is_some_and(|armed| armed.elapsed() < STOP_ARM_WINDOW)
    {
        stop(app);
        return;
    }
    // First press (or a lapsed arm): arm, and say exactly what to press.
    app.prompt_state.stop_armed_at = Some(std::time::Instant::now());
    app.messages_state
        .toasts
        .info(&format!("press {key_label} again to stop agent"));
}

/// Drop an armed confirmation that has outlived its window.
///
/// Called from the render pump so the prompt disappears on its own even if no
/// further key is pressed.
pub(crate) fn expire_pending_stop_armed(app: &mut App) {
    if app
        .prompt_state
        .stop_armed_at
        .is_some_and(|armed| armed.elapsed() >= STOP_ARM_WINDOW)
    {
        app.prompt_state.stop_armed_at = None;
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    fn app_with_failed_turn() -> App {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-retry".to_string(),
            ..Default::default()
        });
        app.session_state.failed_turn_id = Some("turn-failed-1".to_string());
        app.session_state.stopped_turn = true;
        app.session_state.last_error = Some("provider timeout".to_string());
        app.session_state.session_status = SessionStatus::Error;
        app
    }

    #[test]
    fn retry_result_admits_a_new_turn_and_clears_the_stopped_state() {
        let mut app = app_with_failed_turn();
        apply_retry_result(
            &mut app,
            "session-retry",
            Some("turn-retried".to_string()),
            None,
        );
        assert_eq!(
            app.session_state.active_turn_id.as_deref(),
            Some("turn-retried")
        );
        assert!(app.session_state.failed_turn_id.is_none());
        assert!(!app.session_state.stopped_turn);
        assert!(app.session_state.last_error.is_none());
        assert_eq!(app.session_state.session_status, SessionStatus::Working);
    }

    #[test]
    fn retry_result_from_another_session_is_ignored() {
        let mut app = app_with_failed_turn();
        apply_retry_result(
            &mut app,
            "other-session",
            Some("turn-retried".to_string()),
            None,
        );
        assert!(app.session_state.active_turn_id.is_none());
        assert_eq!(
            app.session_state.failed_turn_id.as_deref(),
            Some("turn-failed-1")
        );
        assert!(app.session_state.stopped_turn);
        assert_eq!(app.session_state.session_status, SessionStatus::Error);
    }

    #[test]
    fn retry_refusals_keep_the_failed_turn_and_say_why() {
        for (error, expected) in [
            ("no_failed_turn: nothing failed", "No failed turn to retry."),
            (
                "turn_already_active: busy",
                "A turn is already running; retry is unavailable until it finishes.",
            ),
            (
                "retry_turn_changed: newer failure",
                "The failed turn changed; run /retry again to retry the latest failure.",
            ),
            (
                "retry_payload_unavailable: old receipt",
                "This failed turn was recorded without a retryable prompt.",
            ),
        ] {
            let mut app = app_with_failed_turn();
            apply_retry_result(&mut app, "session-retry", None, Some(error.to_string()));
            assert_eq!(
                app.session_state.failed_turn_id.as_deref(),
                Some("turn-failed-1"),
                "a refused retry must keep the failed turn selectable"
            );
            assert!(app.session_state.stopped_turn);
            assert_eq!(app.session_state.session_status, SessionStatus::Error);
            let toast = app
                .messages_state
                .toasts
                .iter()
                .last()
                .expect("a refusal must be reported");
            assert!(
                toast.message.contains(expected),
                "expected {expected:?}, got {:?}",
                toast.message
            );
        }
    }

    #[test]
    fn a_failed_turn_advertises_retry_in_the_key_hint() {
        let mut app = app_with_failed_turn();
        let hint = app.composer_hint_text_bounded(240).expect("a key hint");
        assert!(hint.contains("/retry"), "missing retry hint: {hint}");
        assert!(hint.contains("/start"), "missing start hint: {hint}");

        app.session_state.failed_turn_id = None;
        let hint = app.composer_hint_text_bounded(240).expect("a key hint");
        assert!(
            !hint.contains("/retry"),
            "only a failed turn can be retried: {hint}"
        );
    }

    #[test]
    fn a_working_turn_refuses_retry_without_sending() {
        let mut app = app_with_failed_turn();
        app.session_state.session_status = SessionStatus::Working;
        retry(&mut app);
        let toast = app
            .messages_state
            .toasts
            .iter()
            .last()
            .expect("the refusal must be reported");
        assert!(
            toast.message.contains("already running"),
            "{}",
            toast.message
        );
    }
}

#[cfg(test)]
mod sessionless_stop_tests {
    use super::*;

    #[test]
    fn stopping_a_working_turn_is_queued_during_session_creation() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session_status = SessionStatus::Working;
        app.session_seam_create_started = true;

        stop(&mut app);

        assert_eq!(
            app.pending_session_actions.back(),
            Some(&crate::commands::session_seam::DeferredAction::StopTurn)
        );
        assert_eq!(app.messages_state.toasts.len(), 0);
    }
}

/// Whether the stop confirmation is currently showing.
pub(crate) fn stop_armed(app: &App) -> bool {
    app.prompt_state.stop_armed_at.is_some_and(|armed| {
        armed.elapsed() < STOP_ARM_WINDOW
            && matches!(app.session_state.session_status, SessionStatus::Working)
            && !app.session_state.stopped_turn
    })
}
