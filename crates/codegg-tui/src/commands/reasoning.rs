//! Provider reasoning control: the `/reasoning` option surface and
//! its daemon write path.
//!
//! The daemon owns the selection. `/reasoning` derives the options the
//! selected model actually accepts, advances the cycle to the next one, and
//! writes it through `CoreRequest::ReasoningPreferenceSet`. The local
//! display is updated from the daemon's **response**, never from the option
//! the user just picked: when the daemon refuses the write, or when another
//! frontend changed the selection first, the daemon's value wins and the
//! local display is corrected.
//!
//! The option set comes from the model-resolution response's effective
//! capability. A model that publishes none — or a peer that predates the
//! capability — yields the known-label fallback, which the command reports
//! as a fallback rather than as the model's full option set.

use codegg_protocol::core::{ReasoningMode, ReasoningOverride, RuntimePreferenceDto};

use crate::app::App;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::provider::{reasoning_options, ReasoningOptionSet};

/// The options the current model accepts, as the frontend sees them.
///
/// The set is always a subset of what the capability permits; the frontend
/// never widens it.
pub fn option_set(app: &App) -> ReasoningOptionSet {
    reasoning_options(app.current_reasoning_capability())
}

/// Advance the cycle to the next option the **model** accepts, not a static
/// ladder: a model that accepts no disable is never offered one, and one that
/// always reasons has no off.
///
/// A selection that is not among the model's options — the model changed under
/// it, or another frontend wrote one this model does not accept — restarts at
/// the model's first option rather than inventing a neighbouring level.
pub fn next_mode(current: &ReasoningMode, options: &ReasoningOptionSet) -> ReasoningMode {
    if options.options.is_empty() {
        return ReasoningMode::Inherit;
    }
    let Some(index) = options.options.iter().position(|option| option == current) else {
        return options.options[0].clone();
    };
    let next = (index + 1) % options.options.len();
    options.options[next].clone()
}

/// The daemon override that selects one option.
///
/// `Inherit` clears the selection, which puts the turn back on the agent /
/// model-profile default.
pub fn override_for(mode: &ReasoningMode) -> Option<ReasoningOverride> {
    match mode {
        ReasoningMode::Inherit => None,
        ReasoningMode::Effort(level) => Some(ReasoningOverride::Effort {
            level: level.clone(),
        }),
        ReasoningMode::Budget(tokens) => Some(ReasoningOverride::Budget { tokens: *tokens }),
        ReasoningMode::Off => Some(ReasoningOverride::Off),
    }
}

/// Why the model's option set is what it is.
///
/// The command explains a reduced option set rather than appearing broken:
/// a model that always reasons has no off, and a model with no published
/// capability falls back to the known-label ladder.
pub fn option_note(options: &ReasoningOptionSet) -> Option<String> {
    if options.always_reasons {
        return Some("this model always reasons, so there is no off".to_string());
    }
    if !options.allows_disable() {
        return Some("this model does not accept an off switch".to_string());
    }
    if options.fallback {
        return Some(
            "known labels only — this model publishes no reasoning capability".to_string(),
        );
    }
    None
}

/// A readable message for a daemon refusal. Every typed refusal is surfaced,
/// so the user learns which of vocabulary, capability, shape or a concurrent
/// write was refused.
pub fn refusal_message(code: &str, message: &str) -> String {
    match code {
        "preference_conflict" => format!(
            "Extended thinking: the daemon's selection changed underneath this request ({message})"
        ),
        "invalid_reasoning_selection" => {
            format!("Extended thinking: the daemon refused that selection ({message})")
        }
        "reasoning_vocabulary_unsupported" => format!(
            "Extended thinking: this daemon does not accept that reasoning label ({message})"
        ),
        "reasoning_capability_unsupported" => format!(
            "Extended thinking: the model does not accept that reasoning selection ({message})"
        ),
        "preference_unavailable" => {
            format!("Extended thinking: the daemon cannot store the selection ({message})")
        }
        _ => format!("Extended thinking: {message}"),
    }
}

fn report_preference_unavailable(app: &mut App) {
    app.messages_state.toasts.error(
        "Extended thinking unavailable: this frontend has no daemon connection, so the \
         selection cannot be stored",
    );
}

/// Write one selection through the daemon.
///
/// The completion lands as `TuiCommand::ReasoningPreferenceUpdated`; the
/// local display is updated from the daemon's response, not from the option
/// the user picked.
pub(crate) fn start_preference_update(
    app: &mut App,
    selection: Option<ReasoningOverride>,
    previous: ReasoningMode,
) {
    let Some(core_client) = app.core_client.clone() else {
        report_preference_unavailable(app);
        return;
    };
    let request_id = app.ui_state.reasoning_request.begin();
    let expected_revision = app.ui_state.reasoning_preference_revision;
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "reasoning_preference_set",
        async move {
            let preference = match core_client
                .request(codegg::core::new_request(
                    format!("reasoning-set-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ReasoningPreferenceSet {
                        selection,
                        expected_revision,
                    },
                ))
                .await
            {
                Ok(CoreResponse::ReasoningPreference { preference }) => preference,
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::ReasoningPreferenceUpdated {
                        request_id,
                        preference: None,
                        previous,
                        error: Some(refusal_message(&code, &message)),
                    });
                }
                Ok(_) => {
                    return Some(TuiCommand::ReasoningPreferenceUpdated {
                        request_id,
                        preference: None,
                        previous,
                        error: Some(
                            "Extended thinking update got an unexpected daemon response"
                                .to_string(),
                        ),
                    });
                }
                Err(error) => {
                    return Some(TuiCommand::ReasoningPreferenceUpdated {
                        request_id,
                        preference: None,
                        previous,
                        error: Some(format!("Extended thinking update request failed: {error}")),
                    });
                }
            };
            Some(TuiCommand::ReasoningPreferenceUpdated {
                request_id,
                preference: Some(preference),
                previous,
                error: None,
            })
        },
    );
}

/// Apply a write completion. Drops stale completions.
///
/// The daemon's value wins: the local display is corrected from the
/// response. A refusal puts the daemon's last known value back, so the
/// display never claims a selection the daemon did not accept.
pub(crate) fn apply_preference_updated(
    app: &mut App,
    request_id: u64,
    preference: Option<RuntimePreferenceDto>,
    previous: ReasoningMode,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .ui_state
            .reasoning_request
            .fail(request_id, error.clone())
        {
            app.ui_state.reasoning_mode = previous;
            app.messages_state.toasts.error(&error);
        }
        return;
    }
    let Some(preference) = preference else {
        if app.ui_state.reasoning_request.fail(
            request_id,
            "the daemon returned no reasoning preference".to_string(),
        ) {
            app.ui_state.reasoning_mode = previous;
            app.messages_state
                .toasts
                .error("Extended thinking: the daemon returned no preference payload");
        }
        return;
    };
    if !app.ui_state.reasoning_request.finish(request_id) {
        return;
    }
    app.adopt_runtime_preference_revision(preference.revision);
    let daemon_mode = ReasoningMode::from(preference.reasoning_selection.clone());
    let corrected = daemon_mode != app.ui_state.reasoning_mode;
    app.ui_state.reasoning_mode = daemon_mode.clone();
    if corrected {
        // The daemon's selection differs from the option the user picked —
        // another frontend wrote it, or the daemon narrowed it. Say so
        // rather than leaving the display quietly disagreeing with the
        // daemon.
        app.messages_state.toasts.warning(&format!(
            "Extended thinking: the daemon's selection is {}",
            daemon_mode.detail()
        ));
    }
}

/// Read the daemon's selection.
///
/// The selection is daemon state, so a frontend that reconnects receives it
/// from the daemon rather than from local state. The completion lands as
/// `TuiCommand::ReasoningPreferenceLoaded`.
pub(crate) fn start_preference_refresh(app: &mut App) {
    let Some(core_client) = app.core_client.clone() else {
        return;
    };
    let request_id = app.ui_state.reasoning_request.begin();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect. The selection is the catalog's
    // `reasoning` command; its request is a unit variant, so the scope
    // names where the reading is made and nothing more.
    let scope = crate::command_route::scope_for(app);
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "reasoning_preference_get",
        async move {
            let preference =
                match crate::command_route::send_command(&core_client, scope, "reasoning", "", "")
                    .await
                {
                    Ok(CoreResponse::ReasoningPreference { preference }) => Some(preference),
                    Ok(CoreResponse::Error { code, message }) => {
                        return Some(TuiCommand::ReasoningPreferenceLoaded {
                            request_id,
                            preference: None,
                            error: Some(refusal_message(&code, &message)),
                        });
                    }
                    // A refusal that never reached the effect arrives as the
                    // command execution's own result.
                    Ok(CoreResponse::CommandExecute { result }) => {
                        let (code, message) = crate::command_route::refusal_parts(&result);
                        return Some(TuiCommand::ReasoningPreferenceLoaded {
                            request_id,
                            preference: None,
                            error: Some(refusal_message(&code, &message)),
                        });
                    }
                    Ok(_) => {
                        return Some(TuiCommand::ReasoningPreferenceLoaded {
                            request_id,
                            preference: None,
                            error: Some(
                                "Extended thinking read got an unexpected daemon response"
                                    .to_string(),
                            ),
                        });
                    }
                    Err(error) => {
                        return Some(TuiCommand::ReasoningPreferenceLoaded {
                            request_id,
                            preference: None,
                            error: Some(format!("Extended thinking read request failed: {error}")),
                        });
                    }
                };
            Some(TuiCommand::ReasoningPreferenceLoaded {
                request_id,
                preference,
                error: None,
            })
        },
    );
}

/// Apply a read completion. Drops stale completions.
pub(crate) fn apply_preference_loaded(
    app: &mut App,
    request_id: u64,
    preference: Option<RuntimePreferenceDto>,
    error: Option<String>,
) {
    if let Some(error) = error {
        // A read failure is not worth a toast at startup: the selection is
        // simply not known yet, and the footer status bar shows "default"
        // rather than a wrong value.
        tracing::debug!(target: "codegg::tui::reasoning", %error, "reasoning preference read failed");
        app.ui_state.reasoning_request.fail(request_id, error);
        return;
    }
    let Some(preference) = preference else {
        app.ui_state.reasoning_request.fail(
            request_id,
            "the daemon returned no reasoning preference".to_string(),
        );
        return;
    };
    if !app.ui_state.reasoning_request.finish(request_id) {
        return;
    }
    app.adopt_runtime_preference_revision(preference.revision);
    app.ui_state.reasoning_mode = ReasoningMode::from(preference.reasoning_selection.clone());
}

pub(crate) fn dispatch_reasoning(app: &mut App) {
    // The option set is the **model's**, not a static ladder: the labels the
    // capability publishes, in its own order, a disable only when the model
    // permits one, a budget only inside its bounds. Distinct from `/thinking`,
    // which only toggles whether reasoning text is rendered.
    //
    // The daemon owns the selection, so it needs somewhere to store it.
    if app.core_client.is_none() {
        report_preference_unavailable(app);
        return;
    }
    // Ask again: the startup probe can run before a session exists.
    if app.current_reasoning_capability().is_none() && app.active_session_id().is_some() {
        app.ui_state.capability_requested_for = None;
        app.ensure_current_model_capability();
    }
    let options = crate::commands::reasoning::option_set(app);
    let previous = app.ui_state.reasoning_mode.clone();
    let next = crate::commands::reasoning::next_mode(&previous, &options);
    // The display moves immediately; the daemon's response corrects it when
    // the two differ, and a refusal puts the daemon's last known value back.
    app.ui_state.reasoning_mode = next.clone();
    let detail = next.detail();
    // An effort on a provider whose adapter deletes `reasoning_effort` is
    // silently ignored; warn instead of letting the control look broken.
    let strips = next.requests_reasoning() && app.selected_provider_strips_reasoning();
    let mut message = format!("Extended thinking: {detail}");
    if let Some(note) = crate::commands::reasoning::option_note(&options) {
        message.push_str(" — ");
        message.push_str(&note);
    }
    if strips {
        message.push_str(&format!(
            " — {} drops this setting on the wire",
            app.agent_state
                .current_model
                .split('/')
                .next()
                .unwrap_or("this provider")
        ));
        app.messages_state.toasts.warning(&message);
    }
    crate::commands::reasoning::start_preference_update(
        app,
        crate::commands::reasoning::override_for(&next),
        previous,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::core::CoreClient;
    use codegg::error::AppError;
    use codegg_protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use codegg_protocol::provider::{ReasoningCapabilityAxis, ReasoningCapabilityDto};
    use std::sync::{Arc, Mutex};

    /// The selections the daemon was asked to write, in order.
    type RecordedWrites = Arc<Mutex<Vec<Option<ReasoningOverride>>>>;

    /// A daemon that records the reasoning writes it receives and replies
    /// with a canned answer.
    struct ReasoningDaemon {
        writes: RecordedWrites,
        expected_revisions: Arc<Mutex<Vec<Option<u64>>>>,
        reply: Arc<Mutex<CoreResponse>>,
        /// How many catalog refreshes it was asked for.
        model_refreshes: Arc<Mutex<u32>>,
        /// Whether the catalog publishes a level, as the Zen gateway does.
        publish_capability: bool,
    }

    impl ReasoningDaemon {
        fn new(reply: CoreResponse) -> (Arc<Self>, RecordedWrites) {
            Self::publishing(reply, true)
        }

        fn publishing(
            reply: CoreResponse,
            publish_capability: bool,
        ) -> (Arc<Self>, RecordedWrites) {
            let writes = Arc::new(Mutex::new(Vec::new()));
            (
                Arc::new(Self {
                    writes: Arc::clone(&writes),
                    expected_revisions: Arc::new(Mutex::new(Vec::new())),
                    reply: Arc::new(Mutex::new(reply)),
                    model_refreshes: Arc::new(Mutex::new(0)),
                    publish_capability,
                }),
                writes,
            )
        }

        fn catalog(&self) -> CoreResponse {
            let model = "opencode_go/deepseek-v4.1-flash";
            let capabilities = if self.publish_capability {
                serde_json::json!({
                    model: capability(
                        ReasoningCapabilityAxis::Supported,
                        &["low", "high", "max"],
                        ReasoningCapabilityAxis::Supported,
                    )
                })
            } else {
                serde_json::json!({})
            };
            CoreResponse::Json {
                data: serde_json::json!({ "models": [model], "capabilities": capabilities }),
            }
        }
    }

    #[async_trait::async_trait]
    impl CoreClient for ReasoningDaemon {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            match request.payload {
                CoreRequest::ReasoningPreferenceSet {
                    selection,
                    expected_revision,
                } => {
                    self.writes.lock().expect("writes lock").push(selection);
                    self.expected_revisions
                        .lock()
                        .expect("revisions lock")
                        .push(expected_revision);
                    Ok(self.reply.lock().expect("reply lock").clone())
                }
                CoreRequest::CommandExecute { request } if request.command_id == "models" => {
                    *self.model_refreshes.lock().expect("refresh lock") += 1;
                    Ok(self.catalog())
                }
                _ => Ok(CoreResponse::Ack),
            }
        }

        fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    fn preference(selection: Option<ReasoningOverride>) -> RuntimePreferenceDto {
        RuntimePreferenceDto {
            principal_id: "local".to_string(),
            approval_mode: codegg::protocol::core::ApprovalModeDto::Interactive,
            sandbox_profile: codegg::protocol::core::SandboxProfileDto::WorkspaceWrite,
            network_intent: codegg::protocol::core::NetworkIntentDto::LegacyUnrestricted,
            revision: 7,
            updated_at_ms: 0,
            last_provider_connection_id: None,
            last_model_id: None,
            last_task_provider_connection_id: None,
            last_task_model_id: None,
            reasoning_selection: selection,
        }
    }

    fn capability(
        effort: ReasoningCapabilityAxis,
        labels: &[&str],
        disable: ReasoningCapabilityAxis,
    ) -> ReasoningCapabilityDto {
        ReasoningCapabilityDto {
            effort,
            accepted_effort_labels: labels.iter().map(|l| (*l).to_string()).collect(),
            disable,
            budget: ReasoningCapabilityAxis::Unsupported,
            min_budget_tokens: None,
            max_budget_tokens: None,
            always_reasons: None,
        }
    }

    /// An app wired to a daemon, with a command channel the test can drain.
    fn app_with_daemon(
        daemon: Arc<ReasoningDaemon>,
    ) -> (App, tokio::sync::mpsc::Receiver<TuiCommand>) {
        let mut app = App::new_for_testing("/tmp".to_string());
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        app.set_core_client(daemon);
        (app, rx)
    }

    /// The command sends `ReasoningPreferenceSet` and the local display is
    /// updated from the daemon's **response**, not from the option the user
    /// picked.
    #[tokio::test]
    async fn the_command_writes_the_selection_through_the_daemon() {
        let (daemon, writes) = ReasoningDaemon::new(CoreResponse::ReasoningPreference {
            preference: preference(Some(ReasoningOverride::Effort {
                level: "high".to_string(),
            })),
        });
        let (mut app, mut rx) = app_with_daemon(daemon);
        app.agent_state.current_model = "minimax/minimax-m3".to_string();
        app.record_reasoning_capability(
            "minimax-m3",
            Some(capability(
                ReasoningCapabilityAxis::Supported,
                &["low", "medium", "high"],
                ReasoningCapabilityAxis::Supported,
            )),
        );

        app.dispatch_builtin_command(crate::command::BuiltinSlashAction::Reasoning, None);

        let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("a completion arrives")
            .expect("the channel is open");
        let TuiCommand::ReasoningPreferenceUpdated {
            request_id,
            preference,
            previous,
            error,
        } = command
        else {
            panic!("expected a reasoning preference completion");
        };
        assert!(error.is_none(), "the write was refused: {error:?}");
        assert_eq!(previous, ReasoningMode::Inherit);

        // The request carried the selection the user picked.
        let written = writes.lock().expect("writes lock").clone();
        assert_eq!(
            written,
            vec![Some(ReasoningOverride::Effort {
                level: "low".to_string(),
            })],
            "the command must write the next option through the daemon"
        );

        apply_preference_updated(&mut app, request_id, preference, previous, None);
        assert_eq!(
            app.ui_state.reasoning_mode,
            ReasoningMode::Effort("high".to_string()),
            "the daemon's response drives the local display"
        );
        assert_eq!(app.ui_state.reasoning_preference_revision, Some(7));
    }

    #[tokio::test]
    async fn a_policy_update_refreshes_the_expected_revision_for_the_next_reasoning_write() {
        let mut reply_preference = preference(Some(ReasoningOverride::Effort {
            level: "max".to_string(),
        }));
        reply_preference.revision = 12;
        let (daemon, _writes) = ReasoningDaemon::new(CoreResponse::ReasoningPreference {
            preference: reply_preference,
        });
        let expected_revisions = Arc::clone(&daemon.expected_revisions);
        let (mut app, mut rx) = app_with_daemon(daemon);
        app.agent_state.current_model = "minimax/minimax-m3".to_string();
        app.record_reasoning_capability(
            "minimax-m3",
            Some(capability(
                ReasoningCapabilityAxis::Supported,
                &["low", "medium", "high"],
                ReasoningCapabilityAxis::Supported,
            )),
        );

        let request_id = app.policy_ui.request.begin();
        let mut policy_preference = preference(None);
        policy_preference.revision = 11;
        policy_preference.approval_mode = codegg::protocol::core::ApprovalModeDto::Yolo;
        crate::commands::policy::apply_policy_updated(
            &mut app,
            request_id,
            Some(policy_preference),
            None,
            None,
        );
        assert_eq!(
            app.policy_ui.cached.as_ref().and_then(|view| view.revision),
            Some(11)
        );
        assert_eq!(app.ui_state.reasoning_preference_revision, Some(11));

        app.dispatch_builtin_command(crate::command::BuiltinSlashAction::Reasoning, None);
        let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("a completion arrives")
            .expect("the channel is open");
        let TuiCommand::ReasoningPreferenceUpdated {
            request_id,
            preference,
            previous,
            error,
        } = command
        else {
            panic!("expected a reasoning preference completion");
        };
        assert!(error.is_none(), "the write was refused: {error:?}");
        assert_eq!(
            expected_revisions
                .lock()
                .expect("revisions lock")
                .as_slice(),
            &[Some(11)],
            "the reasoning write must carry the revision the policy update returned"
        );

        apply_preference_updated(&mut app, request_id, preference, previous, None);
        assert_eq!(app.ui_state.reasoning_preference_revision, Some(12));
        assert_eq!(
            app.policy_ui.cached.as_ref().and_then(|view| view.revision),
            Some(12),
            "the reasoning update's revision must reach the policy cache"
        );
    }

    #[tokio::test]
    async fn a_daemon_side_selection_wins_over_a_stale_local_display() {
        let (daemon, _writes) = ReasoningDaemon::new(CoreResponse::ReasoningPreference {
            preference: preference(Some(ReasoningOverride::Effort {
                level: "max".to_string(),
            })),
        });
        let (mut app, mut rx) = app_with_daemon(daemon);
        app.agent_state.current_model = "minimax/minimax-m3".to_string();
        // The local display is stale: another frontend already moved the
        // daemon's selection.
        app.ui_state.reasoning_mode = ReasoningMode::Effort("low".to_string());

        app.dispatch_builtin_command(crate::command::BuiltinSlashAction::Reasoning, None);
        let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("a completion arrives")
            .expect("the channel is open");
        let TuiCommand::ReasoningPreferenceUpdated {
            request_id,
            preference,
            previous,
            error,
        } = command
        else {
            panic!("expected a reasoning preference completion");
        };
        assert!(error.is_none());

        apply_preference_updated(&mut app, request_id, preference, previous, None);
        assert_eq!(
            app.ui_state.reasoning_mode,
            ReasoningMode::Effort("max".to_string()),
            "the daemon's value wins over the stale local display"
        );
    }

    /// Every typed refusal is surfaced, not swallowed, and the local display
    /// falls back to the daemon's last known value.
    #[tokio::test]
    async fn a_typed_refusal_is_surfaced_rather_than_swallowed() {
        for code in [
            "preference_conflict",
            "invalid_reasoning_selection",
            "reasoning_vocabulary_unsupported",
            "reasoning_capability_unsupported",
        ] {
            let (daemon, _writes) = ReasoningDaemon::new(CoreResponse::Error {
                code: code.to_string(),
                message: format!("{code} happened"),
            });
            let (mut app, mut rx) = app_with_daemon(daemon);
            app.agent_state.current_model = "minimax/minimax-m3".to_string();
            let previous = app.ui_state.reasoning_mode.clone();

            app.dispatch_builtin_command(crate::command::BuiltinSlashAction::Reasoning, None);
            let command = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
                .await
                .expect("a completion arrives")
                .expect("the channel is open");
            let TuiCommand::ReasoningPreferenceUpdated {
                request_id,
                preference,
                previous: carried,
                error,
            } = command
            else {
                panic!("expected a reasoning preference completion");
            };
            assert!(preference.is_none());
            let error = error.expect("the refusal must not be swallowed");
            assert!(
                error.contains(code),
                "the refusal must name its code, got {error:?}"
            );

            apply_preference_updated(&mut app, request_id, preference, carried, Some(error));
            assert_eq!(
                app.ui_state.reasoning_mode, previous,
                "a refused write leaves the daemon's last known value displayed"
            );
            let toasts: Vec<String> = app
                .messages_state
                .toasts
                .iter()
                .map(|toast| toast.message.clone())
                .collect();
            assert!(
                toasts.iter().any(|toast| toast.contains(code)),
                "the refusal must reach the user, got {toasts:?}"
            );
        }
    }

    /// An absent capability record leaves effort unknown, so it offers no
    /// effort levels; the fallback bit records that provenance only.
    #[test]
    fn an_absent_capability_offers_no_effort_options() {
        let app = App::new_for_testing("/tmp".to_string());
        let options = option_set(&app);
        assert!(
            options.fallback,
            "an absent payload records unknown provenance"
        );
        assert!(
            !options
                .options
                .iter()
                .any(|option| matches!(option, ReasoningMode::Effort(_))),
            "an absent capability cannot offer an effort label"
        );
        assert_eq!(
            next_mode(&ReasoningMode::Inherit, &options),
            ReasoningMode::Off,
            "the cycle reaches the available disable without inventing an effort level"
        );
    }

    #[test]
    fn a_model_that_permits_no_disable_is_never_offered_one() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.agent_state.current_model = "minimax/minimax-m3".to_string();
        app.record_reasoning_capability(
            "minimax-m3",
            Some(capability(
                ReasoningCapabilityAxis::Supported,
                &["low", "high"],
                ReasoningCapabilityAxis::Unsupported,
            )),
        );
        let options = option_set(&app);
        assert!(!options.options.contains(&ReasoningMode::Off));
        assert!(!options.allows_disable());
        let note = option_note(&options).expect("the reduced option set is explained");
        assert!(
            note.contains("off switch"),
            "the command must explain the missing off, got {note:?}"
        );
    }

    /// The always-reasons case is stated: the model always reasons, so there
    /// is no off.
    #[test]
    fn an_always_reasons_model_is_stated_and_has_no_off() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.agent_state.current_model = "minimax/minimax-m3".to_string();
        let mut capability = capability(
            ReasoningCapabilityAxis::Supported,
            &["low", "high"],
            ReasoningCapabilityAxis::Supported,
        );
        capability.always_reasons = Some(true);
        app.record_reasoning_capability("minimax-m3", Some(capability));

        let options = option_set(&app);
        assert!(options.always_reasons);
        assert!(!options.options.contains(&ReasoningMode::Off));
        let note = option_note(&options).expect("the always-reasons case is stated");
        assert!(
            note.contains("always reasons"),
            "the command must state the always-reasons case, got {note:?}"
        );
    }

    /// The cycle moves through the **model's** options, not a static ladder.
    #[test]
    fn the_cycle_moves_through_the_models_options() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.agent_state.current_model = "minimax/minimax-m3".to_string();
        app.record_reasoning_capability(
            "minimax-m3",
            Some(capability(
                ReasoningCapabilityAxis::Supported,
                &["low", "high"],
                ReasoningCapabilityAxis::Unsupported,
            )),
        );
        let options = option_set(&app);
        assert_eq!(
            options.options,
            vec![
                ReasoningMode::Inherit,
                ReasoningMode::Effort("low".to_string()),
                ReasoningMode::Effort("high".to_string()),
            ]
        );
        assert_eq!(
            next_mode(&ReasoningMode::Inherit, &options),
            ReasoningMode::Effort("low".to_string())
        );
        assert_eq!(
            next_mode(&ReasoningMode::Effort("low".to_string()), &options),
            ReasoningMode::Effort("high".to_string())
        );
        assert_eq!(
            next_mode(&ReasoningMode::Effort("high".to_string()), &options),
            ReasoningMode::Inherit,
            "the cycle wraps"
        );
    }

    #[test]
    fn an_openscale_model_cycles_its_published_ladder_including_disable() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.agent_state.current_model = "openscale/deepseek/deepseek-v4.1-flash".to_string();
        app.record_reasoning_capability(
            "deepseek/deepseek-v4.1-flash",
            Some(capability(
                ReasoningCapabilityAxis::Supported,
                &["low", "high", "max"],
                ReasoningCapabilityAxis::Supported,
            )),
        );
        let options = option_set(&app);
        assert_eq!(
            options.options,
            vec![
                ReasoningMode::Inherit,
                ReasoningMode::Effort("low".to_string()),
                ReasoningMode::Effort("high".to_string()),
                ReasoningMode::Effort("max".to_string()),
                ReasoningMode::Off,
            ]
        );
        assert!(
            !app.selected_provider_strips_reasoning(),
            "OpenScale forwards reasoning_effort on the wire"
        );
        assert_eq!(
            next_mode(&ReasoningMode::Effort("max".to_string()), &options),
            ReasoningMode::Off
        );
    }

    /// The catalog's ladder must reach the cycle without opening `/models`.
    #[tokio::test]
    async fn the_level_is_offered_without_opening_the_model_dialog() {
        let (daemon, _writes) = ReasoningDaemon::new(CoreResponse::Ack);
        let (mut app, mut rx) = app_with_daemon(daemon);

        app.set_models(vec!["opencode_go/deepseek-v4.1-flash".to_string()]);
        assert_eq!(
            app.agent_state.current_model, "opencode_go/deepseek-v4.1-flash",
            "the catalog's entry is adopted when nothing is selected"
        );
        let completion = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the adopted model's capability is requested")
            .expect("the channel is open");
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, completion).await;

        let options = option_set(&app);
        assert!(
            options
                .options
                .contains(&ReasoningMode::Effort("max".to_string())),
            "the published ladder must be offered without opening /models: {:?}",
            options.options
        );
        assert_eq!(
            next_mode(&ReasoningMode::Inherit, &options),
            ReasoningMode::Effort("low".to_string()),
            "the cycle starts at the model's own first label"
        );
    }

    /// A press asks for a ladder it does not have, once a session can answer.
    #[tokio::test]
    async fn a_press_asks_about_an_unknown_ladder_when_a_session_is_bound() {
        let (daemon, _writes) = ReasoningDaemon::new(CoreResponse::Ack);
        let (mut app, _rx) = app_with_daemon(Arc::clone(&daemon));
        app.agent_state.current_model = "opencode_go/deepseek-v4.1-flash".to_string();
        app.project_tabs.set_active_identities(
            Some("project-a".to_string()),
            Some("workspace-a".to_string()),
            Some("session-a".to_string()),
        );
        // The startup probe already spent its one ask.
        app.ui_state.capability_requested_for = Some("deepseek-v4.1-flash".to_string());

        app.dispatch_builtin_command(crate::command::BuiltinSlashAction::Reasoning, None);

        for _ in 0..200 {
            if *daemon.model_refreshes.lock().expect("refresh lock") == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(
            *daemon.model_refreshes.lock().expect("refresh lock"),
            1,
            "the press must re-ask for a ladder it does not have"
        );
    }
    /// A model that publishes nothing is asked about once: re-asking would
    /// repeat forever, since the answer is the same absence.
    #[tokio::test]
    async fn a_model_that_publishes_nothing_is_asked_about_once() {
        let (daemon, _writes) = ReasoningDaemon::publishing(CoreResponse::Ack, false);
        let (mut app, mut rx) = app_with_daemon(Arc::clone(&daemon));

        app.set_models(vec!["opencode_go/deepseek-v4.1-flash".to_string()]);
        let completion = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("the first catalog asks for the level")
            .expect("the channel is open");
        crate::runtime::command_dispatch::dispatch_tui_command(&mut app, completion).await;

        // The same catalog arrives twice more; neither may re-ask.
        app.set_models(vec!["opencode_go/deepseek-v4.1-flash".to_string()]);
        app.set_models(vec!["opencode_go/deepseek-v4.1-flash".to_string()]);

        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), rx.recv())
                .await
                .is_err(),
            "a model already asked about must not be requested again"
        );
        assert_eq!(
            *daemon.model_refreshes.lock().expect("refresh lock"),
            1,
            "the catalog was fetched once, not once per response"
        );
    }
}
