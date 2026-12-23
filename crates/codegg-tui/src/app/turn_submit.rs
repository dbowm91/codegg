//! Typed classification of one `turn.submit` outcome.
//!
//! Contention means a turn is running and the frontend must preserve active-turn
//! state; transport failure means the connection is gone and must not be reported
//! as contention. An unknown daemon refusal code maps to
//! [`TurnSubmitOutcome::Rejected`] so the prompt is restored, while an
//! uninterpretable response maps to [`TurnSubmitOutcome::Unexpected`] because the
//! submit may already have been accepted. This is unrelated to the agent loop's
//! internal `drain_follow_up` prompt drain.

use codegg::protocol::core::{CoreRequest, CoreResponse, RequestEnvelope};

/// Daemon error codes meaning a turn is already active for this session.
///
/// Deliberate allowlist, not a prefix match: both the in-memory active-turn
/// collision and the durable controller-lease conflict report
/// `turn_already_active`, and both require leaving turn state untouched.
const CONTENTION_CODES: &[&str] = &["turn_already_active"];

/// What the daemon (or the transport) did with one turn submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnSubmitOutcome {
    /// The daemon accepted the submission (receipt or plain acknowledgement).
    Accepted,
    /// A turn is already active for this session; this submit was refused.
    Contended { code: String, message: String },
    /// The daemon refused for another reason (bad agent index, unresolvable
    /// provider, lease conflict, expired promotion). Recoverable: the text comes back.
    Rejected { code: String, message: String },
    /// Transport failed before a usable answer arrived; the daemon may or may
    /// not have seen the request, so report a connection problem, not a refusal.
    TransportFailure { message: String },
    /// The transport succeeded but returned an uninterpretable response. The
    /// submit may have been accepted, so the prompt is deliberately not restored.
    Unexpected { detail: String },
}

impl TurnSubmitOutcome {
    /// Whether this outcome means no turn was started by this submission.
    pub fn is_failure(&self) -> bool {
        !matches!(self, Self::Accepted)
    }

    /// Whether an in-flight turn must be left exactly as found. True only for
    /// contention.
    pub fn preserves_active_turn(&self) -> bool {
        matches!(self, Self::Contended { .. })
    }

    /// Whether the prompt should return to the composer; every class except
    /// [`TurnSubmitOutcome::Unexpected`].
    pub fn restores_prompt(&self) -> bool {
        !matches!(self, Self::Accepted | Self::Unexpected { .. })
    }

    /// Whether this outcome latches as a turn failure. Contention is excluded
    /// because the turn is still running; it is reported as a toast instead.
    pub fn reports_as_turn_failure(&self) -> bool {
        matches!(
            self,
            Self::Rejected { .. } | Self::TransportFailure { .. } | Self::Unexpected { .. }
        )
    }

    /// One user-facing line naming what happened to the submit.
    pub fn failure_text(&self) -> Option<String> {
        match self {
            Self::Accepted => None,
            Self::Contended { message, .. } => Some(format!("Turn not submitted: {message}")),
            Self::Rejected { code, message } => {
                Some(format!("Turn not submitted: {code}: {message}"))
            }
            Self::TransportFailure { message } => Some(format!(
                "Turn not submitted: the connection to the core failed ({message})"
            )),
            Self::Unexpected { detail } => Some(format!(
                "Turn submit returned an unexpected response: {detail}"
            )),
        }
    }
}

/// Classify one submitted request's result; an unrecognised daemon error code
/// becomes [`TurnSubmitOutcome::Rejected`] rather than contention.
pub fn classify(result: Result<CoreResponse, codegg::error::AppError>) -> TurnSubmitOutcome {
    match result {
        Ok(CoreResponse::Ack) | Ok(CoreResponse::TurnAdmissionReceipt { .. }) => {
            TurnSubmitOutcome::Accepted
        }
        Ok(CoreResponse::Error { code, message }) => {
            if CONTENTION_CODES.contains(&code.as_str()) {
                TurnSubmitOutcome::Contended { code, message }
            } else {
                TurnSubmitOutcome::Rejected { code, message }
            }
        }
        Ok(other) => TurnSubmitOutcome::Unexpected {
            detail: response_variant_name(&other),
        },
        Err(error) => TurnSubmitOutcome::TransportFailure {
            message: error.to_string(),
        },
    }
}

/// Name a response variant without dumping its payload.
fn response_variant_name(response: &CoreResponse) -> String {
    let rendered = format!("{response:?}");
    rendered
        .split(['{', '(', ' '])
        .next()
        .unwrap_or("unknown")
        .to_string()
}

/// Submit a `turn.submit` and classify its result.
pub async fn submit(
    client: std::sync::Arc<dyn codegg::core::CoreClient>,
    request: RequestEnvelope<CoreRequest>,
) -> TurnSubmitOutcome {
    classify(client.request(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(code: &str) -> Result<CoreResponse, codegg::error::AppError> {
        Ok(CoreResponse::Error {
            code: code.to_string(),
            message: format!("{code} happened"),
        })
    }

    /// Every `CoreResponse::Error` code `CoreRequest::TurnSubmit` can return,
    /// sourced from the `TurnSubmit` arm in `src/core/daemon_turns.rs` and its
    /// delegated error ladders.
    const TURN_SUBMIT_CODES: &[&str] = &[
        // TurnSubmit arm, direct.
        "turn_submission_identity_conflict",
        "invalid_agent_index",
        "connection_state",
        "invalid_model_router_config",
        "semantic_router_not_found",
        "provider_not_found",
        "session_unbound",
        "turn_asset_refresh_failed",
        // Contention: the in-memory active-turn collision and the durable
        // controller-lease conflict are both reported as this one code.
        "turn_already_active",
        // `SessionControlError::code()` reachable via the receipt lookup and
        // the promotion admission.
        "session_control_conflict",
        "session_control_not_found",
        "session_control_not_controller",
        "session_control_invalid_input",
        "session_control_unavailable",
        "session_control_storage_error",
        // `HumanShellPromotionError::code()`.
        "human_shell_promotion_invalid",
        "human_shell_promotion_identity_conflict",
        "human_shell_promotion_queue_full",
        "human_shell_promotion_not_found",
        "human_shell_promotion_expired",
        "human_shell_promotion_consumed",
        "human_shell_promotion_stale_binding",
        "human_shell_promotion_unavailable",
    ];

    #[test]
    fn only_the_active_turn_code_is_contention() {
        let contended: Vec<&str> = TURN_SUBMIT_CODES
            .iter()
            .copied()
            .filter(|code| matches!(classify(err(code)), TurnSubmitOutcome::Contended { .. }))
            .collect();
        assert_eq!(
            contended,
            vec!["turn_already_active"],
            "exactly one daemon code may preserve active-turn state"
        );
    }

    #[test]
    fn every_known_daemon_code_classifies_as_a_typed_outcome() {
        for code in TURN_SUBMIT_CODES {
            let outcome = classify(err(code));
            assert!(
                outcome.is_failure(),
                "{code} must not read as an accepted submit"
            );
            assert!(
                !matches!(outcome, TurnSubmitOutcome::Accepted),
                "{code} must not default into success"
            );
        }
    }

    #[test]
    fn an_unknown_code_is_a_rejection_not_contention() {
        let outcome = classify(err("turn_scheduler_saturated"));
        assert!(
            matches!(outcome, TurnSubmitOutcome::Rejected { .. }),
            "an unrecognised refusal reason must behave like any other \
             recoverable rejection, got {outcome:?}"
        );
        assert!(!outcome.preserves_active_turn());
        assert!(outcome.restores_prompt());
    }

    #[test]
    fn a_contention_sounding_code_is_not_contention_until_the_daemon_says_so() {
        // The allowlist is exact; a contention-sounding code needs its own entry.
        let outcome = classify(err("turn_pending"));
        assert!(matches!(outcome, TurnSubmitOutcome::Rejected { .. }));
        assert!(!outcome.preserves_active_turn());
    }

    #[test]
    fn ack_and_receipt_are_accepted() {
        assert_eq!(classify(Ok(CoreResponse::Ack)), TurnSubmitOutcome::Accepted);
        assert_eq!(
            classify(Ok(CoreResponse::TurnAdmissionReceipt {
                receipt: codegg::protocol::core::TurnAdmissionReceiptDto {
                    submission_id: "s".into(),
                    session_id: "x".into(),
                    turn_id: "t".into(),
                    status: "accepted".into(),
                    accepted_at_ms: 1,
                    updated_at_ms: 1,
                },
            })),
            TurnSubmitOutcome::Accepted
        );
        assert!(!classify(Ok(CoreResponse::Ack)).is_failure());
        assert!(classify(Ok(CoreResponse::Ack)).failure_text().is_none());
    }

    #[test]
    fn a_transport_failure_is_not_reported_as_contention() {
        let outcome = TurnSubmitOutcome::TransportFailure {
            message: "connection closed".into(),
        };
        assert!(!outcome.preserves_active_turn());
        assert_ne!(
            outcome,
            TurnSubmitOutcome::Contended {
                code: "turn_already_active".into(),
                message: "connection closed".into()
            }
        );
        let text = outcome.failure_text().expect("named failure");
        assert!(
            text.contains("connection"),
            "a lost connection must name the connection, got {text:?}"
        );
    }

    #[test]
    fn an_uninterpreted_response_is_reported_and_does_not_offer_a_resubmit() {
        let outcome = classify(Ok(CoreResponse::SessionList {
            sessions: Vec::new(),
        }));
        assert!(matches!(outcome, TurnSubmitOutcome::Unexpected { .. }));
        assert!(outcome.is_failure());
        // The submit may have been accepted; restoring would risk a second
        // turn for one prompt.
        assert!(
            !outcome.restores_prompt(),
            "an unexpected response must not restore the prompt"
        );
        let text = outcome.failure_text().expect("named failure");
        assert!(
            text.contains("SessionList"),
            "names the shape, got {text:?}"
        );
    }

    #[test]
    fn contention_is_not_a_latched_turn_failure() {
        // Latching here would hide the running turn's spinner and elapsed time.
        let contended = TurnSubmitOutcome::Contended {
            code: "turn_already_active".into(),
            message: "A turn is already active for this session".into(),
        };
        assert!(!contended.reports_as_turn_failure());
        for rejected in [
            TurnSubmitOutcome::Rejected {
                code: "provider_not_found".into(),
                message: "x".into(),
            },
            TurnSubmitOutcome::TransportFailure {
                message: "x".into(),
            },
            TurnSubmitOutcome::Unexpected { detail: "x".into() },
        ] {
            assert!(
                rejected.reports_as_turn_failure(),
                "{rejected:?} must latch a turn failure"
            );
        }
    }

    #[test]
    fn failure_text_never_claims_contention_for_another_class() {
        let rejected = classify(err("provider_not_found"));
        let text = rejected.failure_text().expect("named failure");
        assert!(text.contains("provider_not_found"), "{text}");
        assert!(
            !text.contains("already active"),
            "a provider refusal must not read as contention, got {text:?}"
        );
    }

    // ---------------------------------------------------------------------
    // Completion-arm behaviour.

    use crate::app::state::AppMode;
    use crate::app::types::SessionStatus;
    use crate::app::App;
    use std::time::{Duration, Instant};

    const PROMPT: &str = "run the migration and tell me what broke";

    fn notice_text(app: &App) -> String {
        app.status_notices()
            .iter()
            .map(|notice| notice.text.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[test]
    fn a_blocked_project_is_named_in_footer_notices_even_under_a_long_failure() {
        let mut app = App::new_for_testing("/tmp".into());
        assert!(
            !notice_text(&app).contains("agents blocked"),
            "an allowed project says nothing about agents"
        );
        app.dialog_state.project_agent_trust_state =
            Some(codegg::protocol::core::ProjectAgentTrustState::Denied);
        let row = notice_text(&app);
        assert!(row.contains("agents blocked in this project"), "{row}");
        assert!(
            row.contains("Agent access"),
            "the notice names where to change it: {row}"
        );
        app.session_state.last_error = Some(format!(
            "agents are not permitted in /private/tmp/project: the directory may not run \
             agents. {}",
            "Allow agents for this project to run a turn. ".repeat(3)
        ));
        let row = notice_text(&app);
        assert!(row.contains("agents blocked in this project"), "{row}");
        assert!(
            row.contains("not permitted"),
            "the failure keeps its own notice beside the blocked fact: {row}"
        );
    }

    fn app_with_live_turn() -> App {
        let mut app = App::new_for_testing("/tmp".into());
        app.session_state.session = Some(codegg::session::Session {
            id: "s-1".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.prompt_state.pending_send = true;
        app.prompt_state.prompt.clear();
        app.session_state.active_turn_id = Some("turn-live".into());
        app.session_state.session_status = SessionStatus::Working;
        app.session_state.working_since = Some(Instant::now() - Duration::from_secs(42));
        app.status_bar.set_thinking(true, None);
        app.pending_turn_submission = Some(crate::app::PendingTurnSubmission {
            session_id: "s-1".into(),
            request_id: "req-1".into(),
            request_sha256: "sha-1".into(),
            prompt: PROMPT.into(),
        });
        app
    }

    fn begin(app: &mut App) -> u64 {
        app.turn_submit_request.begin()
    }

    fn contended() -> TurnSubmitOutcome {
        TurnSubmitOutcome::Contended {
            code: "turn_already_active".into(),
            message: "A turn is already active for this session".into(),
        }
    }

    #[test]
    fn contention_leaves_the_running_turn_exactly_as_it_found_it() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);
        let since = app.session_state.working_since;

        assert!(app.apply_turn_submission_finished("req-1", generation, contended()));

        // The turn's identity and age survive.
        assert_eq!(
            app.session_state.active_turn_id.as_deref(),
            Some("turn-live"),
            "a turn that is still running must keep its identity"
        );
        assert_eq!(app.session_state.working_since, since);
        assert_eq!(app.session_state.session_status, SessionStatus::Working);
        assert!(app.status_bar.thinking, "the spinner keeps running");
        // ...and no latched turn failure, because the row above the composer
        // gives `last_error` absolute precedence over the live status.
        assert_eq!(
            app.session_state.last_error, None,
            "contention is not a turn failure; latching it would replace the \
             running turn's status line with a stale error"
        );
        assert!(!app.prompt_state.pending_send);
        assert_eq!(app.prompt_state.prompt.get_text(), PROMPT);
        assert!(app.pending_turn_submission.is_none());
    }

    #[test]
    fn contention_with_no_active_turn_preserves_nothing_it_does_not_have() {
        let mut app = App::new_for_testing("/tmp".into());
        app.session_state.session = Some(codegg::session::Session {
            id: "s-1".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.pending_turn_submission = Some(crate::app::PendingTurnSubmission {
            session_id: "s-1".into(),
            request_id: "req-1".into(),
            request_sha256: "sha-1".into(),
            prompt: PROMPT.into(),
        });
        let generation = begin(&mut app);

        assert!(app.apply_turn_submission_finished("req-1", generation, contended()));

        // A frontend that attached late can be told a turn is running while
        // holding no turn state of its own. It must not invent one.
        assert_eq!(app.session_state.active_turn_id, None);
        assert_ne!(app.session_state.session_status, SessionStatus::Error);
        assert_eq!(app.prompt_state.prompt.get_text(), PROMPT);
    }

    #[test]
    fn a_refusal_restores_the_prompt_and_stashes_the_newer_draft() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);
        app.prompt_state
            .prompt
            .set_text("actually, also update the changelog".into());

        assert!(app.apply_turn_submission_finished(
            "req-1",
            generation,
            TurnSubmitOutcome::Rejected {
                code: "provider_not_found".into(),
                message: "Provider not found: nope".into(),
            }
        ));

        assert_eq!(
            app.prompt_state.prompt.get_text(),
            PROMPT,
            "the refused prompt comes back"
        );
        assert_eq!(
            app.prompt_state.stashed_prompts,
            vec!["actually, also update the changelog".to_string()],
            "the newer draft is preserved, not dropped"
        );
        // A refusal that started no turn still reports as one.
        assert_eq!(app.session_state.session_status, SessionStatus::Error);
        assert_eq!(app.session_state.active_turn_id, None);
        assert!(
            app.session_state
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("provider_not_found")),
            "the daemon's own reason is named, got {:?}",
            app.session_state.last_error
        );
    }

    #[test]
    fn resubmitting_a_restored_prompt_does_not_duplicate_its_transcript_entry() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);
        app.apply_turn_submission_finished(
            "req-1",
            generation,
            TurnSubmitOutcome::Rejected {
                code: "provider_not_found".into(),
                message: "x".into(),
            },
        );

        // `send_prompt` consults this before inserting a user message. A
        // restored prompt already has its transcript entry from the first
        // submit, so the retry must not add a second.
        assert!(app.prompt_state.take_retry_without_message(PROMPT.trim()));
    }

    #[test]
    fn a_lost_connection_is_reported_as_a_connection_problem() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);

        assert!(app.apply_turn_submission_finished(
            "req-1",
            generation,
            TurnSubmitOutcome::TransportFailure {
                message: "connection reset".into(),
            }
        ));

        let error = app
            .session_state
            .last_error
            .as_deref()
            .expect("a reported failure");
        assert!(
            error.contains("connection"),
            "a lost connection must not read as contention, got {error:?}"
        );
        assert!(!error.contains("already active"), "got {error:?}");
        assert_eq!(app.prompt_state.prompt.get_text(), PROMPT);
    }

    #[test]
    fn an_unexpected_response_is_reported_without_offering_a_resubmit() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);

        assert!(app.apply_turn_submission_finished(
            "req-1",
            generation,
            TurnSubmitOutcome::Unexpected {
                detail: "SessionList".into(),
            }
        ));

        assert!(
            app.session_state
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("unexpected")),
            "an uninterpreted response must be reported, not swallowed, got {:?}",
            app.session_state.last_error
        );
        assert_eq!(
            app.prompt_state.prompt.get_text(),
            "",
            "the submit may already have been accepted; offering a resubmit \
             here is how one prompt becomes two turns"
        );
    }

    #[test]
    fn a_superseded_completion_changes_nothing() {
        let mut app = app_with_live_turn();
        let stale = begin(&mut app);
        let _current = begin(&mut app);
        app.pending_turn_submission = Some(crate::app::PendingTurnSubmission {
            session_id: "s-1".into(),
            request_id: "req-2".into(),
            request_sha256: "sha-2".into(),
            prompt: "the newer prompt".into(),
        });

        assert!(
            !app.apply_turn_submission_finished(
                "req-1",
                stale,
                TurnSubmitOutcome::Rejected {
                    code: "provider_not_found".into(),
                    message: "stale".into(),
                }
            ),
            "a superseded completion is dropped"
        );

        // Nothing moved: no turn teardown, composer release, or report.
        assert_eq!(
            app.session_state.active_turn_id.as_deref(),
            Some("turn-live"),
            "a stale completion must not null a live turn's identity"
        );
        assert!(
            app.status_bar.thinking,
            "the running turn keeps its spinner"
        );
        assert_eq!(app.session_state.last_error, None);
        assert_eq!(app.prompt_state.prompt.get_text(), "");
        assert!(app.prompt_state.pending_send, "the composer guard survives");
        let pending = app
            .pending_turn_submission
            .as_ref()
            .expect("the current submission is still pending");
        assert_eq!(pending.request_id, "req-2");
    }

    #[test]
    fn a_completion_arriving_after_cancel_changes_nothing() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);
        // Tab switch / reconnect: the daemon turn is not undone, but the local
        // completion is invalidated and the prompt is handed back.
        let restored = app.cancel_turn_submit().expect("the prompt comes back");
        assert_eq!(restored, PROMPT);

        assert!(
            !app.apply_turn_submission_finished("req-1", generation, contended()),
            "a cancelled completion is dropped"
        );
        assert_eq!(
            app.session_state.active_turn_id.as_deref(),
            Some("turn-live")
        );
        assert_eq!(app.session_state.last_error, None);
        assert!(app.prompt_state.pending_send);
    }

    #[test]
    fn restoring_a_long_prompt_is_bounded_never_truncated() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);
        app.prompt_state.stashed_prompts = (0..crate::app::state::prompt::PROMPT_STASH_BOUND)
            .map(|index| format!("draft-{index}"))
            .collect();
        let oversized = "x".repeat(120_000);
        app.pending_turn_submission = Some(crate::app::PendingTurnSubmission {
            session_id: "s-1".into(),
            request_id: "req-1".into(),
            request_sha256: "sha-1".into(),
            prompt: oversized.clone(),
        });

        assert!(app.apply_turn_submission_finished(
            "req-1",
            generation,
            TurnSubmitOutcome::Rejected {
                code: "provider_not_found".into(),
                message: "x".into(),
            }
        ));

        assert_eq!(
            app.prompt_state.stashed_prompts.len(),
            crate::app::state::prompt::PROMPT_STASH_BOUND,
            "the stash stays inside its bound"
        );
        assert_eq!(
            app.prompt_state.prompt.get_text().len(),
            oversized.len(),
            "a restored prompt is never truncated: a bound that clipped the \
             user's words would change what they wrote"
        );
    }

    #[test]
    fn accepted_is_accepted_and_clears_the_pending_record() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);
        assert!(app.apply_turn_submission_finished(
            "req-1",
            generation,
            TurnSubmitOutcome::Accepted
        ));
        assert!(app.pending_turn_submission.is_none());
        // An acceptance is not a failure and must not latch anything.
        assert_eq!(app.session_state.last_error, None);
        assert!(!app.turn_submit_request.is_loading());
    }

    #[test]
    fn a_completion_whose_request_id_does_not_match_reports_but_restores_nothing() {
        let mut app = app_with_live_turn();
        let generation = begin(&mut app);

        assert!(
            !app.apply_turn_submission_finished(
                "req-someone-else",
                generation,
                TurnSubmitOutcome::Rejected {
                    code: "provider_not_found".into(),
                    message: "x".into(),
                }
            ),
            "a completion for another submission's id is not applied"
        );
        assert!(
            app.pending_turn_submission
                .as_ref()
                .is_some_and(|pending| pending.request_id == "req-1"),
            "the retained submission survives"
        );
        assert_eq!(app.session_state.last_error, None);
    }

    #[test]
    fn an_observer_is_still_refused_before_any_submission_is_attempted() {
        // A fresh app isolates the observer gate above turn state.
        let mut app = App::new_for_testing("/tmp".into());
        assert!(
            app.observer.begin_observe("proj-1", "sess-1").is_some(),
            "observation is active"
        );
        app.prompt_state.prompt.set_text(PROMPT.into());

        app.send_prompt();

        assert!(
            app.pending_turn_submission.is_none(),
            "an observer must never reach a turn submission"
        );
        assert_eq!(
            app.prompt_state.prompt.get_text(),
            "",
            "and the refused text is not treated as a turn"
        );
    }

    #[test]
    fn a_socket_daemon_frontend_reports_a_missing_connection_without_losing_the_prompt() {
        let mut app = App::new_for_testing("/tmp".into());
        app.set_session(codegg::session::Session {
            id: "s-1".into(),
            directory: "/tmp".into(),
            ..Default::default()
        });
        app.ui_state.mode = AppMode::RemoteCore {
            endpoint: "unix:///tmp/codegg-test.sock".into(),
        };
        app.prompt_state.prompt.set_text(PROMPT.into());

        app.send_prompt();

        // No core client: nothing can carry the prompt. The optimistic clear in
        // `send_prompt` must be undone, not left as a vanished message.
        assert_eq!(
            app.prompt_state.prompt.get_text(),
            PROMPT,
            "a prompt that could not be sent comes back"
        );
        assert_eq!(app.session_state.session_status, SessionStatus::Error);
        assert!(!app.prompt_state.pending_send);
    }
}
