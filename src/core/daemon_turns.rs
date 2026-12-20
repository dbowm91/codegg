//! `Turns` request family for `CoreDaemon`.

use std::sync::Arc;

use crate::core::session_selection::ModelSelectResolveError;
use crate::error::AppError;
use crate::protocol::core::{CoreEvent, CoreRequest, CoreResponse, UserPromptQueueSendNowResult};

use super::daemon::CoreDaemon;
use super::daemon_control::{queue_error_response, ControllerScope};
use super::event_log::EventFilter;

/// The locators a turn path registers its provider registry with.
///
/// The pool's locators already cover every active connection, keyed by the name
/// it registers under. A pinned session adds its own locator for the kind the
/// pool could not speak for — a connection whose binding the read skipped — under
/// the key the pin chose. Two connections of one kind are ambiguous
/// process-wide, but the pin already chose one, so here it is a key and not a
/// refusal. `architecture/provider.md`, "Turn Credential Authority".
fn turn_registry_locators(
    mut locators: Vec<(String, crate::provider::TurnCredentialLocator)>,
    pinned_provider: Option<&str>,
    pinned_name: Option<&str>,
    pinned_locator: Option<&crate::provider::TurnCredentialLocator>,
) -> Vec<(String, crate::provider::TurnCredentialLocator)> {
    if let (Some(provider), Some(locator)) = (pinned_provider, pinned_locator) {
        let key = crate::core::session_selection::pinned_registration_key(
            &locators,
            provider,
            pinned_name.unwrap_or_default(),
        );
        if !locators.iter().any(|(existing, _)| existing == &key) {
            locators.push((key, locator.clone()));
        }
    }
    locators
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct TurnRetryPayload {
    text: String,
    plan_mode: bool,
    #[serde(default)]
    model: Option<String>,
}

fn turn_admission_receipt_response(
    receipt: codegg_core::session_control::TurnAdmissionReceipt,
) -> CoreResponse {
    CoreResponse::TurnAdmissionReceipt {
        receipt: crate::protocol::core::TurnAdmissionReceiptDto {
            submission_id: receipt.submission_id,
            session_id: receipt.session_id,
            turn_id: receipt.turn_id,
            status: receipt.status,
            accepted_at_ms: receipt.accepted_at_ms,
            updated_at_ms: receipt.updated_at_ms,
        },
    }
}

/// The outcome of admitting one reasoning
/// selection against the model's effective capability.
pub(crate) struct ReasoningCapabilityAdmission {
    /// The selection the turn carries after the policy.
    pub selection: Option<crate::protocol::core::ReasoningOverride>,
    /// The notice to record, when a dimension was dropped or is uncertain.
    /// A dropped dimension is never silent.
    pub notice: Option<String>,
}

/// The wire surface a turn's request is encoded on, when the daemon knows it.
///
/// The shared provider profile is the codebase's only wire-routing authority,
/// and it adapts one provider for routing with exact reviewed model hints. A
/// turn whose provider/model pair has no reviewed route has no surface this
/// boundary can claim.
///
/// The daemon therefore passes **no** surface rather than a guessed one: the
/// kernel reads the surface only to label the notice it returns, and CodeGG's
/// notice text names the model and the dimension instead.
fn reasoning_target_surface(model: &str) -> Option<codegg_providers::capability::WireSurface> {
    let provider = crate::core::session_selection::runtime_model_provider_segment(model);
    let model_id = match model.trim().split_once('/') {
        Some((_, id)) => id,
        None => model.trim(),
    };
    codegg_providers::provider_profile::resolve_route(provider, model_id)
        .ok()
        .map(|route| route.surface)
}

/// Narrow domain error for daemon-side prompt composition. Protocol
/// response construction belongs to the `SessionPromptSubmit` boundary.
#[derive(Debug)]
pub(crate) struct PromptCompositionError {
    code: &'static str,
    message: String,
}

impl PromptCompositionError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn into_core_response(self) -> CoreResponse {
        CoreResponse::Error {
            code: self.code.to_owned(),
            message: self.message,
        }
    }
}

impl CoreDaemon {
    /// The capability advertisement this
    /// daemon serves and enforces.
    ///
    /// The same value is served by `ReasoningCapabilities` and consulted by
    /// the turn-admission check, so "advertised" and "accepted" cannot
    /// drift apart.
    pub(crate) fn reasoning_capabilities(
        &self,
    ) -> &crate::protocol::core::ReasoningCapabilitiesDto {
        &self.reasoning_capabilities
    }

    /// Whether this daemon accepts a
    /// reasoning label.
    ///
    /// A non-enumerated label — one outside the advertised `known_labels` —
    /// is accepted only when the daemon advertised the open, provider-scoped
    /// vocabulary. A daemon that has not advertised it refuses the label
    /// with a typed error rather than folding it onto a known level: that
    /// would silently change what the model is asked to do.
    pub(crate) fn check_reasoning_label(&self, label: &str) -> Result<(), String> {
        let capabilities = self.reasoning_capabilities();
        if capabilities.accepts_open_label() || capabilities.is_enumerated_label(label) {
            return Ok(());
        }
        Err(format!(
            "this daemon does not accept an open reasoning label: {label}"
        ))
    }

    /// Resolve the effective extended-thinking selection for one turn.
    ///
    /// Precedence: **explicit turn override ▸ persisted principal preference ▸
    /// agent / model-profile default**. The agent-layer precedence
    /// (`apply_agent_config` → `apply_model_profile_defaults` →
    /// `apply_reasoning_override`) is unchanged.
    ///
    /// The principal comes from transport authority, never from the request
    /// body. A preference store that cannot be read is not authority: the turn
    /// falls back to the agent / model-profile default rather than failing the
    /// whole turn. The **loss is reported, not silent** — a store that cannot
    /// be read drops the choice the person made, and a turn that continued
    /// without saying so would hand them different model behaviour silently.
    ///
    /// `session_id` scopes the report: the WS filter drops a session-less
    /// `CoreEvent::Error` (`event_matches_raw_filter` in `src/server/ws.rs`).
    pub(crate) async fn resolve_reasoning_selection(
        &self,
        session_id: &str,
        explicit: Option<crate::protocol::core::ReasoningOverride>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Option<crate::protocol::core::ReasoningOverride> {
        if explicit.is_some() {
            return explicit;
        }
        let pool = self.pool.clone()?;
        let principal = authority.principal_id().as_str().to_owned();
        let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
        match store.get(&principal).await {
            Ok(Some(pref)) => pref.reasoning_selection,
            Ok(None) => None,
            Err(error) => {
                self.record_reasoning_selection_unreadable(session_id, &error)
                    .await;
                None
            }
        }
    }

    /// Report a persisted reasoning
    /// selection that could not be read.
    ///
    /// The code is deliberately its own — not `reasoning_capability_notice`
    /// (a capability drop), not `reasoning_capability_unsupported` (a
    /// capability refusal), and not `reasoning_vocabulary_unsupported` (a
    /// vocabulary refusal). A frontend has to be able to tell the four
    /// apart: one is a notice, two are refusals of the turn, and one is a
    /// refusal of the *label* rather than of the model.
    async fn record_reasoning_selection_unreadable(
        &self,
        session_id: &str,
        error: &codegg_core::approval::PreferenceError,
    ) {
        self.event_log
            .publish(
                Some(session_id.to_string()),
                None,
                crate::protocol::core::CoreEvent::Error {
                    code: "reasoning_selection_unreadable".to_string(),
                    message: format!(
                        "the stored reasoning selection could not be read; the agent default applies: {error}"
                    ),
                },
            )
            .await;
    }

    /// Admit one resolved reasoning selection against the model's effective reasoning capability.
    ///
    /// The effective capability comes from
    /// `codegg_core::model_profile::capability`: operator override ▸ adapter
    /// baseline ▸ discovery overlay ▸ unknown, with the configuration override
    /// applied **exactly once**.
    ///
    /// The policy is `capability::local_admission_policy()`, not the kernel's
    /// fail-closed default: that default refuses an `unknown` dimension, and
    /// four of the seven adapter families publish no capability record — so on
    /// those families every resolved selection, including a persisted `Off`,
    /// refused the turn before any provider request. The shipped policy
    /// forwards an unknown dimension (no contract is not evidence of
    /// unsupported) and drops a declared-`unsupported` one with a notice, so a
    /// preference never decides whether the call happens. An unknown **effort**
    /// axis is the one exception: the accepted set is CodeGG's own record, so
    /// an undeclared label is dropped too.
    ///
    /// The check is **read-only**: it mutates nothing.
    pub(crate) fn admit_reasoning_capability(
        &self,
        config: &crate::config::schema::Config,
        model: &str,
        selection: Option<&crate::protocol::core::ReasoningOverride>,
    ) -> Result<ReasoningCapabilityAdmission, String> {
        use codegg_core::model_profile::capability;

        let profile = codegg_core::model_profile::ModelProfileResolver::new(config).resolve(model);
        let effective = capability::resolve_reasoning_capability(
            profile.reasoning_capability.as_ref(),
            None,
            None,
        );
        let decision = capability::evaluate_reasoning_selection(
            model,
            selection,
            &effective.effective,
            &capability::local_admission_policy(),
            reasoning_target_surface(model),
        );
        match &decision {
            capability::ReasoningCapabilityDecision::Allow => Ok(ReasoningCapabilityAdmission {
                selection: selection.cloned(),
                notice: None,
            }),
            capability::ReasoningCapabilityDecision::AllowWithWarning { notice, .. } => {
                Ok(ReasoningCapabilityAdmission {
                    selection: selection.cloned(),
                    notice: Some(notice.clone()),
                })
            }
            capability::ReasoningCapabilityDecision::WarnDrop { notice, .. } => {
                Ok(ReasoningCapabilityAdmission {
                    selection: decision.effective_selection(selection),
                    notice: Some(notice.clone()),
                })
            }
            capability::ReasoningCapabilityDecision::Reject(refusal) => Err(refusal.to_string()),
        }
    }

    /// Record a capability notice on the
    /// turn's event log.
    ///
    /// The daemon's turn event log is the session-scoped channel the
    /// clients already read, and it is the only one that carries a typed
    /// code alongside the message — so the notice says both *what* was
    /// dropped and *why*.
    async fn record_reasoning_capability_notice(&self, session_id: &str, notice: String) {
        self.event_log
            .publish(
                Some(session_id.to_string()),
                None,
                crate::protocol::core::CoreEvent::Error {
                    code: "reasoning_capability_notice".to_string(),
                    message: notice,
                },
            )
            .await;
    }

    /// Resolve a principal's persisted runtime policy for turn admission,
    /// publish it into the daemon-owned live projection, and return the
    /// explicit turn values. Restart reloads the persisted preference; an
    /// absent row seeds the Interactive/WorkspaceWrite defaults at revision 0
    /// so active turns can still observe a mid-turn `/approval` change. A
    /// stale or conflicting publish is rejected by the registry's revision
    /// guard.
    pub(crate) async fn seed_live_policy_for_principal(
        &self,
        principal_id: &str,
    ) -> (
        Option<codegg_core::approval::ApprovalMode>,
        Option<codegg_core::approval::SandboxProfile>,
        Option<codegg_core::approval::NetworkIntent>,
    ) {
        let Some(pool) = self.pool.clone() else {
            return (None, None, None);
        };
        let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
        match store.get(principal_id).await {
            Ok(Some(pref)) => {
                self.live_policy.publish(principal_id, &pref);
                (
                    Some(pref.effective_approval_mode()),
                    Some(pref.effective_sandbox_profile()),
                    Some(pref.effective_network_intent()),
                )
            }
            Ok(None) => {
                self.live_policy.publish_parts(
                    principal_id,
                    codegg_core::approval::ApprovalMode::Interactive,
                    codegg_core::approval::SandboxProfile::WorkspaceWrite,
                    codegg_core::approval::NetworkIntent::LegacyUnrestricted,
                    0,
                );
                (None, None, None)
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "approval preference read failed; using defaults"
                );
                (None, None, None)
            }
        }
    }

    pub(crate) async fn handle_turns_request(
        &self,
        request: CoreRequest,
        request_id: &str,
        inherited_submission_digest: Option<String>,
        trusted_client_id: &str,
        authority: codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        let submission_digest = inherited_submission_digest.unwrap_or_else(|| {
            use sha2::Digest;
            let bytes = serde_json::to_vec(&request).unwrap_or_default();
            format!("{:x}", sha2::Sha256::digest(bytes))
        });
        // Session-control operations dispatch to the dedicated
        // session-control handler (same Turns family, separate function to keep this
        // match small). The capability gate has already run; the
        // handler enforces lease eligibility against current team
        // state.
        match &request {
            CoreRequest::SessionControlGet { .. }
            | CoreRequest::SessionControlRequest { .. }
            | CoreRequest::SessionControlTransfer { .. }
            | CoreRequest::SessionControlRelease { .. }
            | CoreRequest::SessionControlTakeover { .. } => {
                return self
                    .handle_control_request(
                        request,
                        request_id,
                        trusted_client_id,
                        authority,
                        authz_decision,
                    )
                    .await;
            }
            _ => {}
        }
        let request = match request {
            CoreRequest::SessionRetry {
                session_id,
                expected_turn_id,
            } => {
                let Some(store) = self.controller_store() else {
                    return Ok(CoreResponse::Error {
                        code: "turn_retry_storage_unavailable".to_string(),
                        message: "durable session storage is required to retry a failed turn"
                            .to_string(),
                    });
                };
                match store.get_turn_receipt(request_id).await {
                    Ok(Some(receipt)) => {
                        if receipt.session_id != session_id
                            || receipt.principal_id != authority.principal_id().as_str()
                            || receipt.request_sha256 != submission_digest
                        {
                            return Ok(CoreResponse::Error {
                                code: "turn_submission_identity_conflict".to_owned(),
                                message: "turn submission identity was reused with different content or authority".to_owned(),
                            });
                        }
                        return Ok(turn_admission_receipt_response(receipt));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: error.code().to_owned(),
                            message: error.to_string(),
                        });
                    }
                }
                if self.active_turn_id_for_session(&session_id).await.is_some() {
                    return Ok(CoreResponse::Error {
                        code: "turn_already_active".to_string(),
                        message: "A turn is already active for this session".to_string(),
                    });
                }
                let failed = match store.latest_failed_turn_receipt(&session_id).await {
                    Ok(Some(receipt)) => receipt,
                    Ok(None) => {
                        return Ok(CoreResponse::Error {
                            code: "no_failed_turn".to_string(),
                            message: "This session has no failed turn to retry".to_string(),
                        });
                    }
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: error.code().to_owned(),
                            message: error.to_string(),
                        });
                    }
                };
                if let Some(expected) = expected_turn_id.as_deref() {
                    if expected != failed.turn_id {
                        return Ok(CoreResponse::Error {
                            code: "retry_turn_changed".to_string(),
                            message: "the failed turn changed before the retry was submitted"
                                .to_string(),
                        });
                    }
                }
                let Some(payload) = failed.retry_payload_json.as_deref() else {
                    return Ok(CoreResponse::Error {
                        code: "retry_payload_unavailable".to_string(),
                        message:
                            "the failed turn was recorded before retryable prompts were captured"
                                .to_string(),
                    });
                };
                let payload: TurnRetryPayload = match serde_json::from_str(payload) {
                    Ok(payload) => payload,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "retry_payload_unavailable".to_string(),
                            message: format!("the failed turn's prompt could not be read: {error}"),
                        });
                    }
                };
                let (model, agents, messages) = match self
                    .resolve_prompt_submit_composition_with_fallback(
                        &session_id,
                        &payload.text,
                        payload.model.as_deref(),
                    )
                    .await
                {
                    Ok(composed) => composed,
                    Err(error) => return Ok(error.into_core_response()),
                };
                let reasoning = self
                    .resolve_reasoning_selection(&session_id, None, &authority)
                    .await;
                CoreRequest::TurnSubmit {
                    session_id,
                    text: payload.text,
                    plan_mode: payload.plan_mode,
                    model,
                    agents,
                    current_agent_idx: 0,
                    messages,
                    reasoning,
                    human_shell_promotion_ids: Vec::new(),
                }
            }
            other => other,
        };
        match request {
            CoreRequest::TurnSubmit {
                session_id,
                text,
                model,
                agents,
                current_agent_idx,
                mut messages,
                human_shell_promotion_ids,
                plan_mode,
                reasoning,
                ..
            } => {
                let retry_payload_json = serde_json::to_string(&TurnRetryPayload {
                    text: text.clone(),
                    plan_mode,
                    model: (!model.trim().is_empty()).then(|| model.clone()),
                })
                .ok();
                // Agent trust is the first admission decision: a blocked
                // directory must not reach any later precondition at all.
                let runtime = match self.bind_runtime_for_session(&session_id).await {
                    Ok(rt) => rt,
                    Err(e) => {
                        return Ok(CoreResponse::Error {
                            code: "session_unbound".to_string(),
                            message: format!(
                                "session {} has no resolvable workspace: {}",
                                session_id, e
                            ),
                        });
                    }
                };
                let mut remote_workspace_record: Option<
                    Arc<codegg_core::workspace::WorkspaceRecord>,
                > = None;
                let mut remote_binding: Option<
                    Arc<crate::core::remote_execution::RemoteExecutionBinding>,
                > = None;
                if runtime.is_remote() {
                    let Some(record) = self.workspaces.resolve(&runtime.workspace_id).await else {
                        return Ok(CoreResponse::Error {
                            code: "workspace_unavailable".to_string(),
                            message: "session remote workspace is not registered".to_string(),
                        });
                    };
                    match crate::core::remote_execution::RemoteExecutionBinding::resolve(
                        &self.remote_hosts,
                        &record,
                    )
                    .await
                    {
                        Ok(Some(binding)) => {
                            remote_workspace_record = Some(record);
                            remote_binding = Some(binding);
                        }
                        Ok(None) => {
                            return Ok(CoreResponse::Error {
                                code: "remote_workspace_attach_invalid_response".to_string(),
                                message: "remote session workspace resolved as a local target"
                                    .to_string(),
                            });
                        }
                        Err(error) => {
                            let message = error.message();
                            crate::bus::global::GlobalEventBus::publish(
                                crate::bus::events::AppEvent::Error {
                                    session_id: Some(session_id.clone()),
                                    message: message.clone(),
                                },
                            );
                            return Ok(CoreResponse::Error {
                                code: error.code().to_string(),
                                message,
                            });
                        }
                    }
                }
                if !runtime.is_remote() {
                    if let Some(refusal) = super::daemon_projects::agent_execution_refusal(
                        self,
                        &runtime.workspace_root,
                    )
                    .await
                    {
                        // A refused turn that leaves no trace is indistinguishable
                        // from one that never happened, so the denial is recorded
                        // where the user can read it later.
                        tracing::warn!(
                            directory = %runtime.workspace_root.display(),
                            session_id = %session_id,
                            "agent trust refused the turn: the directory may not run agents"
                        );
                        // A refusal is a turn failure and the frontend's error row
                        // is fed by this event, not by the response.
                        if let CoreResponse::Error { message, .. } = &refusal {
                            crate::bus::global::GlobalEventBus::publish(
                                crate::bus::events::AppEvent::Error {
                                    session_id: Some(session_id.clone()),
                                    message: message.clone(),
                                },
                            );
                        }
                        return Ok(refusal);
                    }
                }

                if let Some(store) = self.controller_store() {
                    match store.get_turn_receipt(request_id).await {
                        Ok(Some(receipt)) => {
                            if receipt.session_id != session_id
                                || receipt.principal_id != authority.principal_id().as_str()
                                || receipt.request_sha256 != submission_digest
                            {
                                return Ok(CoreResponse::Error {
                                    code: "turn_submission_identity_conflict".to_owned(),
                                    message: "turn submission identity was reused with different content or authority".to_owned(),
                                });
                            }
                            return Ok(turn_admission_receipt_response(receipt));
                        }
                        Ok(None) => {}
                        Err(error) => {
                            return Ok(CoreResponse::Error {
                                code: error.code().to_owned(),
                                message: error.to_string(),
                            })
                        }
                    }
                }
                // Refuse a non-enumerated label before admission, so an
                // unadvertised vocabulary answers typed instead of mis-decoding.
                if let Some(crate::protocol::core::ReasoningOverride::Effort { level }) =
                    reasoning.as_ref()
                {
                    if let Err(reason) = self.check_reasoning_label(level) {
                        return Ok(CoreResponse::Error {
                            code: "reasoning_vocabulary_unsupported".to_string(),
                            message: reason,
                        });
                    }
                }
                // Resolve the effective selection at this one admission point;
                // `resolve_reasoning_selection` owns the precedence.
                let reasoning = self
                    .resolve_reasoning_selection(&session_id, reasoning, &authority)
                    .await;
                // One config snapshot per turn: the capability check and the
                // turn input cannot read two different operator states.
                let config = super::load_config_or_default();
                // Judge the **resolved**
                // selection against the model's effective reasoning
                // capability. A selection the model does not accept is
                // refused here, before any provider request is dispatched.
                let reasoning =
                    match self.admit_reasoning_capability(&config, &model, reasoning.as_ref()) {
                        Ok(admission) => {
                            if let Some(notice) = admission.notice {
                                self.record_reasoning_capability_notice(&session_id, notice)
                                    .await;
                            }
                            admission.selection
                        }
                        Err(refusal) => {
                            return Ok(CoreResponse::Error {
                                code: "reasoning_capability_unsupported".to_string(),
                                message: refusal,
                            });
                        }
                    };
                if current_agent_idx >= agents.len() {
                    crate::bus::global::GlobalEventBus::publish(
                        crate::bus::events::AppEvent::Error {
                            session_id: Some(session_id.clone()),
                            message: format!(
                                "Invalid agent index {} for {} agents",
                                current_agent_idx,
                                agents.len()
                            ),
                        },
                    );
                    return Ok(CoreResponse::Error {
                        code: "invalid_agent_index".to_string(),
                        message: "Invalid agent index".to_string(),
                    });
                }
                // A durable session selection is authoritative for new
                // turns. Never silently route around a selected connection
                // that has entered a non-active lifecycle state.
                let mut selected_connection = None;
                let mut selected_model_info = None;
                if let Some(selection_service) = self.selection_service.as_ref() {
                    if let Ok(crate::protocol::provider::SessionSelectionDto::Selected {
                        connection,
                        model,
                        ..
                    }) = selection_service.get(&session_id).await
                    {
                        if connection.state != "active" {
                            return Ok(CoreResponse::Error {
                                code: "connection_state".to_string(),
                                message:
                                    crate::core::session_selection::pinned_connection_state_message(
                                        &connection.id,
                                        &connection.display_name,
                                        &connection.state,
                                    ),
                            });
                        }
                        selected_model_info = Some(crate::provider::ModelInfo {
                            id: model.model_id,
                            name: model.model_name,
                            provider: connection.provider_kind.clone(),
                            context_window: usize::try_from(model.context_window)
                                .unwrap_or(usize::MAX),
                            max_output_tokens: model
                                .max_output_tokens
                                .and_then(|tokens| usize::try_from(tokens).ok()),
                            supports_tools: model.supports_tools,
                            supports_vision: model.supports_vision,
                            variants: Vec::new(),
                            // The durable selection carries the resolved
                            // record, not this model's published one.
                            reasoning_capability: None,
                        });
                        // Remember the exact selected revision so the
                        // turn's terminal inference outcome can feed
                        // revision-scoped connection credential qualification.
                        selected_connection = Some(connection);
                    }
                }
                // The durable selection is also the authority for two
                // things the projected DTO cannot express — whether the
                // pinned model still exists in the connection's bounded
                // catalog, and which registry provider the connection-scoped
                // provider kind names. `SessionSelectionDto::Selected`
                // synthesises a zero-capability model row for a model the
                // connection cannot serve, so a turn that trusts it ships a
                // 404 to the user instead of naming the gone model.
                let mut durable_provider: Option<String> = None;
                // The pinned connection's own account: one connection, one authority.
                let mut pinned_credential_locator: Option<crate::provider::TurnCredentialLocator> =
                    None;
                // The pinned connection's own name: the registry keys a kind with
                // several connections by it, and the bare kind only when a single
                // connection speaks for the kind.
                let mut pinned_display_name: Option<String> = None;
                if let Some(selection_service) = self.selection_service.as_ref() {
                    // A classification that cannot be read is not authority:
                    // it must not change this path's outcome, exactly as the
                    // projection lookup above tolerates a failed read.
                    match selection_service.classify_model(&session_id).await {
                        Ok(crate::core::session_selection::DurableModelSelection::Live {
                            connection_id,
                            ..
                        }) => {
                            // The pinned connection is the authority for its
                            // provider and its account: re-resolving the model
                            // string against the catalogue is ambiguous once a
                            // second connection of one kind is active, and the
                            // `ambiguous_provider` refusal stopped every turn
                            // for a session that had already chosen. The client
                            // string still has to name a provider that exists,
                            // so an unknown provider keeps its own code.
                            // `architecture/provider.md`, "Turn Credential Authority".
                            if let Err(resolve_error) =
                                crate::core::session_selection::resolve_turn_provider(
                                    selection_service.connection_store.as_ref(),
                                    &model,
                                )
                                .await
                            {
                                // The pin already chose the connection, so an
                                // ambiguous kind is not a refusal.
                                if !matches!(
                                    resolve_error,
                                    ModelSelectResolveError::AmbiguousProvider { .. }
                                ) {
                                    return Ok(CoreResponse::Error {
                                        code: resolve_error.code().to_string(),
                                        message: resolve_error.message(),
                                    });
                                }
                            }
                            let Ok(parsed) =
                                codegg_core::identity::ProviderConnectionId::parse(&connection_id)
                            else {
                                return Ok(CoreResponse::Error {
                                    code: "connection_missing".to_string(),
                                    message: format!(
                                        "selected provider connection {connection_id} is not a valid identity"
                                    ),
                                });
                            };
                            match selection_service.connection_store.get(&parsed).await {
                                Ok(Some(connection)) => {
                                    durable_provider =
                                        Some(connection.provider_kind.as_str().to_string());
                                    pinned_display_name = Some(connection.display_name.clone());
                                    pinned_credential_locator =
                                        crate::core::session_selection::connection_credential_locator(
                                            &connection,
                                        );
                                }
                                Ok(None) => {
                                    return Ok(CoreResponse::Error {
                                        code: "connection_missing".to_string(),
                                        message: crate::core::session_selection::pinned_connection_missing_message(&connection_id),
                                    });
                                }
                                Err(error) => {
                                    return Ok(CoreResponse::Error {
                                        code: "connection_store_error".to_string(),
                                        message: error.to_string(),
                                    });
                                }
                            }
                        }
                        Ok(crate::core::session_selection::DurableModelSelection::Config {
                            provider_kind, ..
                        }) => durable_provider = Some(provider_kind),
                        Ok(crate::core::session_selection::DurableModelSelection::UnknownModel {
                            connection_id,
                            model_id,
                        }) => {
                            // Reuse the selection service's own wire shape.
                            // An unavailable model is surfaced, never
                            // replaced by a different one.
                            let outcome = crate::core::session_selection::SelectionUpdateOutcome::UnknownModel { connection_id, model_id };
                            return Ok(CoreResponse::Error {
                                code: crate::core::session_selection::selection_outcome_code(
                                    &outcome,
                                )
                                .to_string(),
                                message: crate::core::session_selection::selection_outcome_message(
                                    &outcome,
                                ),
                            });
                        }
                        Ok(crate::core::session_selection::DurableModelSelection::ConnectionNotSelectable {
                            connection_id,
                            state,
                        }) => {
                            // The user selected a connection by name; a refusal
                            // that answers with a UUID names nothing they can act
                            // on. The label is read best-effort and the id stays
                            // as the detail, so an unreadable row still refuses.
                            let label = match self
                                .selection_service
                                .as_ref()
                                .map(|service| service.connection_store.clone())
                            {
                                Some(store) => match codegg_core::identity::ProviderConnectionId::parse(&connection_id) {
                                    Ok(id) => store
                                        .get(&id)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|connection| connection.display_name)
                                        .filter(|name| !name.is_empty())
                                        .unwrap_or_else(|| connection_id.clone()),
                                    Err(_) => connection_id.clone(),
                                },
                                None => connection_id.clone(),
                            };
                            return Ok(CoreResponse::Error {
                                code: "connection_state".to_string(),
                                message: format!(
                                    "selected provider connection '{label}' ('{connection_id}') is {state}"
                                ),
                            });
                        }
                        Ok(crate::core::session_selection::DurableModelSelection::ConnectionMissing {
                            connection_id,
                        }) => {
                            // The connection the session pinned is gone. A
                            // silent fallback to the ambient store would run the
                            // turn on a provider the user never chose, so the
                            // turn refuses and names the connection that is
                            // missing. The pin survives the removal, so this
                            // is the turn's answer to it.
                            return Ok(CoreResponse::Error {
                                code: "connection_missing".to_string(),
                                message: crate::core::session_selection::pinned_connection_missing_message(
                                    &connection_id,
                                ),
                            });
                        }
                        // No durable selection, or a revision that moved past
                        // the pin: neither can speak for the model, so the
                        // client-supplied model string stays the identity. A
                        // *present* connection with a *missing* model is
                        // `UnknownModel` above and never lands here.
                        Ok(
                            crate::core::session_selection::DurableModelSelection::Unselected
                            | crate::core::session_selection::DurableModelSelection::RevisionMoved {
                                ..
                            },
                        ) => {}
                        Err(error) => {
                            tracing::debug!(
                                target: "codegg::core::daemon_turns",
                                error = %error,
                                %session_id,
                                "durable model classification unavailable; falling back to the submitted model"
                            );
                        }
                    }
                }
                // When present, a selected connection's `secret_binding` pins the turn's account.
                // Unbound sessions use the ambiguity-checked locator when available;
                // see `architecture/provider.md`, "Turn Credential Authority".
                let credential_locator = match (
                    selected_connection.as_ref(),
                    self.selection_service.as_ref(),
                ) {
                    (Some(selected), Some(selection_service)) => {
                        match codegg_core::identity::ProviderConnectionId::parse(
                            selected.id.as_str(),
                        ) {
                            Ok(connection_id) => {
                                match selection_service.connection_store.get(&connection_id).await {
                                    Ok(Some(connection)) => crate::core::session_selection::connection_credential_locator(
                                        &connection,
                                    ),
                                    Ok(None) => None,
                                    Err(error) => {
                                        tracing::debug!(
                                            target: "codegg::core::daemon_turns",
                                            error = %error,
                                            connection_id = %connection_id,
                                            "selected connection binding unreadable; the turn resolves its credential without connection authority"
                                        );
                                        None
                                    }
                                }
                            }
                            Err(_) => None,
                        }
                    }
                    // No durable model selection. The provider may still have
                    // exactly one `active` connection, and that connection is
                    // the credential authority for this turn. Without it the
                    // turn falls through to the ambiguity-checked store
                    // fallback, where the live record sits beside the orphan
                    // its rotation replaced.
                    (_, Some(selection_service)) => {
                        let provider_name =
                            crate::core::session_selection::runtime_model_provider_segment(&model);
                        crate::core::session_selection::unbound_turn_credential_locator(
                            selection_service.connection_store.as_ref(),
                            provider_name,
                        )
                        .await
                    }
                    _ => None,
                };
                // The classified pin is the row the projection names: one account for the turn.
                let credential_locator = pinned_credential_locator.take().or(credential_locator);
                // Preserve the daemon's `provider_not_found` response shape.
                let mut registry = crate::provider::ProviderRegistry::new();
                // Match the turn runtime's credential authority; see
                // `architecture/provider.md`, "Turn Credential Authority".
                let locators = match self.pool.clone() {
                    Some(pool) => {
                        crate::core::session_selection::pool_connection_credential_locators(&pool)
                            .await
                    }
                    None => Vec::new(),
                };
                // A pinned connection is the authority for its own provider even
                // when a second of that kind is active: the pin can choose.
                let locators = turn_registry_locators(
                    locators,
                    durable_provider.as_deref(),
                    pinned_display_name.as_deref(),
                    credential_locator.as_ref(),
                );
                // The key the registry holds for this turn's provider, which is
                // not the implementation id: a kind with several active
                // connections registers each under `KIND:NAME`. `architecture/provider.md`,
                // "Turn Credential Authority".
                let registry_key = durable_provider.as_deref().map(|kind| {
                    crate::core::session_selection::pinned_registration_key(
                        &locators,
                        kind,
                        pinned_display_name.as_deref().unwrap_or_default(),
                    )
                });
                crate::provider::register_builtin_with_config_connections(
                    &mut registry,
                    &config,
                    &locators,
                    None,
                );
                let semantic_router =
                    match crate::agent::semantic_router::SemanticRouter::from_config(&config) {
                        Ok(router) => router,
                        Err(error) => {
                            return Ok(CoreResponse::Error {
                                code: "invalid_model_router_config".to_string(),
                                message: error.to_string(),
                            });
                        }
                    };
                let is_virtual_model = codegg_core::model_routing::is_virtual_model(&model);
                if is_virtual_model && !semantic_router.has_virtual_model(&model) {
                    return Ok(CoreResponse::Error {
                        code: "semantic_router_not_found".to_string(),
                        message: format!("Semantic model router not found: {}", model),
                    });
                }
                if !is_virtual_model {
                    // The check runs against the *resolved* provider: a durable
                    // selection's own connection kind, which is neither the
                    // storage key nor a bare string split of the model id.
                    let provider_name = match registry_key.as_deref() {
                        Some(key) => key.to_owned(),
                        None => {
                            crate::core::session_selection::runtime_provider_key(&model).to_owned()
                        }
                    };
                    if registry.get(&provider_name).is_none() {
                        // A bare kind with two active connections is absent by
                        // design. Ask the grammar which key was meant: it names the
                        // connection or refuses with the names that exist, instead
                        // of hiding a connection the user already has.
                        if let Some(selection_service) = self.selection_service.as_ref() {
                            if let Err(resolve_error) =
                                crate::core::session_selection::resolve_turn_provider(
                                    selection_service.connection_store.as_ref(),
                                    &model,
                                )
                                .await
                            {
                                if matches!(
                                    resolve_error,
                                    ModelSelectResolveError::AmbiguousProvider { .. }
                                        | ModelSelectResolveError::UnknownConnectionName { .. }
                                        | ModelSelectResolveError::NameNotUnique { .. }
                                ) {
                                    return Ok(CoreResponse::Error {
                                        code: resolve_error.code().to_string(),
                                        message: resolve_error.message(),
                                    });
                                }
                            }
                        }
                        crate::bus::global::GlobalEventBus::publish(
                            crate::bus::events::AppEvent::Error {
                                session_id: Some(session_id.clone()),
                                message: format!(
                                    "Provider '{}' not found. Please check your configuration.",
                                    provider_name
                                ),
                            },
                        );
                        return Ok(CoreResponse::Error {
                            code: "provider_not_found".to_string(),
                            message: format!("Provider not found: {}", provider_name),
                        });
                    }
                }

                // Session-open and manual refreshes converge here as the
                // final correctness gate: the turn captures the currently
                // published immutable generation before runtime assembly.
                let asset_refresh = match self
                    .refresh_runtime_assets(
                        &runtime,
                        &session_id,
                        crate::agent::asset_refresh::RefreshReason::SessionLifecycle,
                    )
                    .await
                {
                    Ok(report) => report,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "turn_asset_refresh_failed".to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                if let Some(error) = Self::refresh_report_error(&asset_refresh) {
                    return Ok(CoreResponse::Error {
                        code: "turn_asset_refresh_failed".to_string(),
                        message: error.to_string(),
                    });
                }
                let asset_scope = crate::agent::asset_refresh::AssetScope::new(
                    &runtime.project_id,
                    runtime.workspace_id.as_str(),
                );
                let asset_snapshot =
                    self.asset_refresh
                        .snapshot(&asset_scope)
                        .await
                        .map(|published| {
                            (
                                published.snapshot.clone(),
                                std::sync::Arc::new(std::sync::Mutex::new(
                                    published.runtime_asset_pin(),
                                )),
                            )
                        });
                let (asset_snapshot, asset_pin) = asset_snapshot
                    .map(|(snapshot, pin)| (Some(snapshot), Some(pin)))
                    .unwrap_or((None, None));
                if runtime.is_remote() {
                    let agent_name = agents
                        .get(current_agent_idx)
                        .map(|agent| agent.name.as_str())
                        .unwrap_or_default();
                    if let Some(resolved) = asset_snapshot
                        .as_deref()
                        .and_then(|snapshot| snapshot.get_agent(agent_name))
                    {
                        if matches!(
                            resolved.agent.runtime_kind.as_ref(),
                            Some(crate::agent::AgentRuntimeKind::SecurityReview)
                                | Some(crate::agent::AgentRuntimeKind::Research)
                        ) {
                            return Ok(CoreResponse::Error {
                                code: "remote_agent_unsupported".to_string(),
                                message: format!(
                                    "agent '{}' requires a local workspace and cannot run on a remote host",
                                    agent_name
                                ),
                            });
                        }
                    }
                }

                let turn_id = {
                    let mut active = runtime.active_turn.write().await;
                    if active.is_some() {
                        return Ok(CoreResponse::Error {
                            code: "turn_already_active".to_string(),
                            message: "A turn is already active for this session".to_string(),
                        });
                    }
                    let turn_id = format!("turn-{}", uuid::Uuid::new_v4());
                    *active = Some(crate::core::session_runtime::TurnHandle {
                        turn_id: turn_id.clone(),
                        cancel_tx: tokio::sync::watch::channel(false).0,
                        steer_tx: None,
                        started_at: chrono::Utc::now(),
                        asset_pin: asset_pin.clone(),
                        controller_principal: None,
                        controller_client: None,
                        controller_revision: 0,
                    });
                    turn_id
                };

                // Atomic controller acquisition with
                // accepting the turn. The durable row is written before
                // any execution starts; a store conflict rolls back the
                // in-memory turn so a failed submission leaves no lease.
                // LocalOwner broad policy still records a lease (solo
                // behavior unchanged: the submitter controls its turn)
                // so projection/presence stay coherent.
                let now_ms = chrono::Utc::now().timestamp_millis();
                let (admitted_promotions, admission_receipt) = match self
                    .acquire_turn_controller_with_promotions(
                        super::daemon_control::TurnControllerAdmission {
                            session_id: &session_id,
                            submission_id: request_id,
                            request_sha256: &submission_digest,
                            turn_id: &turn_id,
                            authority: &authority,
                            trusted_client_id,
                            project_id: &runtime.project_id,
                            workspace_id: runtime.workspace_id.as_str(),
                            promotion_ids: &human_shell_promotion_ids,
                            retry_payload_json: retry_payload_json.as_deref(),
                            now_ms,
                        },
                    )
                    .await
                {
                    Ok(admission) if admission.duplicate => {
                        if let Some(runtime) = self.sessions.get(&session_id) {
                            let mut active = runtime.active_turn.write().await;
                            if active
                                .as_ref()
                                .is_some_and(|handle| handle.turn_id == turn_id)
                            {
                                *active = None;
                            }
                            drop(active);
                            *runtime.status.write().await =
                                crate::core::session_runtime::RuntimeSessionStatus::Idle;
                        }
                        return Ok(turn_admission_receipt_response(admission.receipt));
                    }
                    Ok(admission) => {
                        self.mirror_controller_to_runtime(
                            &session_id,
                            &turn_id,
                            admission
                                .controller_principal
                                .as_deref()
                                .unwrap_or(authority.principal_id().as_str()),
                            Some(trusted_client_id),
                            admission.revision,
                        )
                        .await;
                        (admission.promotions, admission.receipt)
                    }
                    Err(error) => {
                        // Roll back: failed submissions must not leave a
                        // controller lease or a stuck active turn behind.
                        if let Some(runtime) = self.sessions.get(&session_id) {
                            let mut active = runtime.active_turn.write().await;
                            if let Some(handle) = active.as_ref() {
                                if handle.turn_id == turn_id {
                                    *active = None;
                                }
                            }
                            drop(active);
                            let mut status = runtime.status.write().await;
                            *status = crate::core::session_runtime::RuntimeSessionStatus::Idle;
                        }
                        return Ok(CoreResponse::Error {
                            code: match &error {
                                codegg_core::session_control::SessionTurnAdmissionError::Controller(_) => {
                                    "turn_already_active"
                                }
                                codegg_core::session_control::SessionTurnAdmissionError::Promotion(promotion) => {
                                    promotion.code()
                                }
                            }
                            .to_string(),
                            message: format!("turn submission could not claim session state: {error}"),
                        });
                    }
                };
                for promotion in &admitted_promotions {
                    self.record_human_shell_promotion_stage(
                        &authority,
                        &authz_decision,
                        promotion,
                        "consumed",
                    )
                    .await;
                }
                for promotion in admitted_promotions {
                    messages.push(crate::protocol::dto::ProviderMessage::User {
                        content: vec![crate::protocol::dto::ContentPart::Text {
                            text: promotion.projection,
                        }],
                    });
                }
                // The terminal transition wins over later transfer: the
                // reaper releases the lease on the first TurnCompleted /
                // TurnFailed for this exact turn id.
                self.spawn_turn_reaper(session_id.clone(), turn_id.clone());

                {
                    let mut status = runtime.status.write().await;
                    *status = crate::core::session_runtime::RuntimeSessionStatus::Running;
                }

                // Emit TurnStarted immediately so subscribers (and the bridge
                // fallback) see a coherent turn identity from the first event.
                self.event_log
                    .publish(
                        Some(session_id.clone()),
                        Some(turn_id.clone()),
                        crate::protocol::core::CoreEvent::TurnStarted {
                            session_id: session_id.clone(),
                            turn_id: turn_id.clone(),
                        },
                    )
                    .await;

                // Capture originating-principal attribution for the turn.
                self.record_origin_with_decision(
                    &authority,
                    &authz_decision,
                    "turn",
                    turn_id.as_str(),
                )
                .await;

                // Meaningful agent activity. Best-effort
                // only; turn correctness never depends on presence.
                self.note_presence_activity(
                    &authority,
                    trusted_client_id,
                    authz_decision.project_id.clone(),
                    Some(session_id.as_str()),
                    codegg_core::presence::PresenceActivity::AgentRunning,
                );

                // Build an immutable execution context from the bound
                // runtime's workspace identity. The context flows through
                // every daemon-owned execution path inside the turn.
                let workspace_record: Arc<codegg_core::workspace::WorkspaceRecord> =
                    match remote_workspace_record.clone() {
                        Some(record) => record,
                        None => Arc::new(codegg_core::workspace::WorkspaceRecord {
                            id: runtime.workspace_id.clone(),
                            target: codegg_core::workspace::WorkspaceTarget::Local,
                            canonical_root: runtime.workspace_root.clone(),
                            display_name: runtime
                                .workspace_root
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| {
                                    runtime.workspace_root.to_string_lossy().into_owned()
                                }),
                            created_at: chrono::Utc::now(),
                            last_opened_at: chrono::Utc::now(),
                            archived_at: None,
                        }),
                    };
                let execution = codegg_core::workspace::ExecutionContext::new(
                    workspace_record,
                    Some(session_id.clone()),
                    Default::default(),
                );
                if let Some(binding) = remote_binding.as_ref() {
                    if let Err(error) = binding.validate_execution(&execution) {
                        return Ok(CoreResponse::Error {
                            code: "remote_execution_binding_invalid".to_string(),
                            message: error,
                        });
                    }
                }
                // The daemon-resolved root of this
                // turn. The process admission policy is scoped to it, so the
                // scope never comes from a request payload.
                let turn_workspace_root = execution.workspace_root.clone();
                if !runtime.is_remote() {
                    let reclaimed = crate::workspace_cache::gc_workspace_caches(
                        &execution.workspace_root,
                        chrono::Utc::now().timestamp_millis(),
                    );
                    if reclaimed > 0 {
                        tracing::info!(
                            session_id = %session_id,
                            workspace_root = %execution.workspace_root.display(),
                            reclaimed,
                            "workspace caches reclaimed",
                        );
                    }
                }
                // Pin the resolved root to the log: a turn whose tools
                // all fail with "not a directory" is otherwise
                // indistinguishable from a model looping on bad paths.
                tracing::info!(
                    session_id = %session_id,
                    turn_id = %turn_id,
                    workspace_root = %runtime.display_directory(),
                    "turn execution context bound",
                );

                // Delegate to the injected turn runtime which handles tool
                // registry, agent loop construction, and background spawning.
                //
                // The plugin service is the
                // **process's one** registry, not a per-turn construction
                // that could disagree with the daemon's.
                let plugin_service = match self.plugin_registry().await {
                    Some(registry) => match registry
                        .service()
                        .for_workspace(runtime.workspace_id.to_string())
                        .await
                    {
                        Ok(mut contextual) => {
                            // Bind plugin invocation context to the
                            // authoritative workspace root rather than the
                            // daemon process CWD. A remote workspace has no
                            // local root to bind.
                            if !runtime.is_remote() {
                                contextual.set_workspace_root(execution.workspace_root.clone());
                            }
                            Some(Arc::new(contextual))
                        }
                        Err(error) => {
                            tracing::error!(%error, "failed to resolve plugin activation for workspace");
                            None
                        }
                    },
                    None => None,
                };
                // Publish the daemon's plugin catalogue
                // so the frontend's read-only forms render what it holds.
                self.publish_plugin_catalogue(
                    session_id.as_str(),
                    Some(runtime.workspace_id.as_str()),
                )
                .await;
                // Retain the daemon-owned workspace service for the detached
                // turn. This keeps its canonical lock table alive until the
                // loop exits, so checkpoint capture and native mutation share
                // one inter-session repository authority.
                let workspace_service_lease = if runtime.is_remote() {
                    None
                } else {
                    Some(
                        self.workspace_services
                            .acquire(&runtime.workspace_id)
                            .await
                            .map_err(|error| AppError::Other(anyhow::anyhow!(error.to_string())))?,
                    )
                };
                // Resolve the persisted principal approval/sandbox
                // preference for this turn and seed the daemon-owned live
                // projection. Restart reloads the last preference; explicit
                // turn overrides (none in this path) would win, then project
                // ceiling, then persisted, then Interactive/WorkspaceWrite
                // defaults. The live handle lets each permission decision and
                // pending approval observe a mid-turn /approval change; older
                // revisions can never overwrite a newer published one.
                let policy_principal_id = authority.principal_id().as_str().to_owned();
                let (approval_mode, sandbox_profile, network_intent) = self
                    .seed_live_policy_for_principal(&policy_principal_id)
                    .await;
                let credential_observer = selected_connection.as_ref().and_then(|connection| {
                    // Bind this turn's terminal inference outcome to the
                    // exact selected connection revision. A turn that is not
                    // bound to a durable connection produces no verdict.
                    self.pool.as_ref().map(|pool| {
                        std::sync::Arc::new(
                            crate::core::provider_qualification::ProviderConnectionCredentialReporter::new(
                                pool.clone(),
                                std::sync::Arc::from(connection.id.as_str()),
                                connection.revision,
                            ),
                        ) as crate::agent::provider_qualification::SharedProviderCredentialObserver
                    })
                });
                let turn_input = crate::agent::turn_runtime::TurnRunInput {
                    session_id: session_id.clone(),
                    // The turn honours the session's
                    // pending compaction request.
                    compaction_requested: Some(runtime.compaction_requested.clone()),
                    agents_dto: agents,
                    current_agent_idx,
                    model,
                    selected_model_info,
                    messages_dto: messages,
                    plan_mode,
                    reasoning_override: reasoning,
                    config,
                    pool: self.pool.clone(),
                    subagent_pool: self.deps.legacy_agent.subagent_pool.clone(),
                    memory_store: self.deps.memory_store.clone(),
                    memory_auto_consolidate: self.deps.memory_auto_consolidate,
                    event_log: Arc::clone(&self.event_log),
                    session_tool_contracts: Arc::clone(&self.session_tool_contracts),
                    turn_id: turn_id.clone(),
                    lsp_service: self.deps.lsp_service.clone(),
                    lsp_process_budget: self.deps.lsp_process_budget.clone(),
                    document_service: Some(self.documents.clone()),
                    lsp_context_input: None,
                    plugin_service,
                    execution,
                    remote_execution: remote_binding.clone(),
                    submission: self.deps.submission.clone(),
                    workspace_service_lease,
                    agent_run_store: self.deps.agent_run_store.clone(),
                    convergence_store: self.deps.convergence_store.clone(),
                    run_control: self.deps.run_control.clone(),
                    run_group_service: self.deps.run_group_service.clone(),
                    project_id: codegg_core::identity::ProjectId::parse(&runtime.project_id).ok(),
                    repository_id: None,
                    asset_snapshot,
                    asset_pin,
                    approval_mode,
                    sandbox_profile,
                    network_intent,
                    live_policy: Some(Arc::clone(&self.live_policy)),
                    policy_principal_id: Some(policy_principal_id),
                    credential_observer,
                    // Daemon singletons: every turn shares one notifier
                    // + one watcher; closing a turn leaves watchers live.
                    shared_job_notification_service: self.deps.job_notification_service.clone(),
                    shared_ci_watch_service: self.deps.ci_watch_service.clone(),
                    credential_locator,
                    // The turn's process admission
                    // policy. The scope is the daemon-resolved workspace
                    // root of this turn — never a model-supplied path — and
                    // the authority is the daemon's shared service, so the
                    // turn cannot be handed a wider profile than the
                    // checkout it is bound to.
                    process_admission: if runtime.is_remote() {
                        None
                    } else {
                        super::process_admission::build_process_admission(
                            Some(self.process_admission.clone()),
                            &turn_workspace_root,
                            None,
                        )
                    },
                };
                let turn_output = match self.deps.turn_runtime.run_turn(turn_input).await {
                    Ok(output) => output,
                    Err(error) => {
                        if let Some(store) = self.controller_store() {
                            if let Err(receipt_error) = store
                                .finish_turn_receipt(
                                    &turn_id,
                                    "failed",
                                    chrono::Utc::now().timestamp_millis(),
                                )
                                .await
                            {
                                tracing::warn!(error = %receipt_error, turn_id = %turn_id, "failed to close rejected runtime admission receipt");
                            }
                        }
                        self.event_log
                            .publish(
                                Some(session_id.clone()),
                                Some(turn_id.clone()),
                                CoreEvent::TurnFailed {
                                    session_id: session_id.clone(),
                                    turn_id: Some(turn_id.clone()),
                                    message: error.to_string(),
                                    // The turn never reached the agent loop,
                                    // so no provider response was observed
                                    // and no usage is knowable. The error
                                    // itself is typed, so the category is the
                                    // same classification the agent-loop
                                    // failure path uses.
                                    category: Some(
                                        crate::agent::turn_runtime::classify_turn_failure(&error),
                                    ),
                                    usage: None,
                                },
                            )
                            .await;
                        self.release_turn_controller(&session_id, &turn_id).await;
                        return Err(error);
                    }
                };

                // Update the TurnHandle with the runtime's cancel/steer channels.
                {
                    let mut active = runtime.active_turn.write().await;
                    if let Some(handle) = active.as_mut() {
                        handle.cancel_tx = turn_output.cancel_tx;
                        handle.steer_tx = Some(turn_output.steer_tx);
                    }
                }

                Ok(turn_admission_receipt_response(admission_receipt))
            }
            CoreRequest::SessionPromptSubmit {
                session_id,
                text,
                plan_mode,
                human_shell_promotion_ids,
            } => {
                if let Some(store) = self.controller_store() {
                    match store.get_turn_receipt(request_id).await {
                        Ok(Some(receipt)) => {
                            if receipt.session_id != session_id
                                || receipt.principal_id != authority.principal_id().as_str()
                                || receipt.request_sha256 != submission_digest
                            {
                                return Ok(CoreResponse::Error {
                                    code: "turn_submission_identity_conflict".to_owned(),
                                    message: "turn submission identity was reused with different content or authority".to_owned(),
                                });
                            }
                            return Ok(turn_admission_receipt_response(receipt));
                        }
                        Ok(None) => {}
                        Err(error) => {
                            return Ok(CoreResponse::Error {
                                code: error.code().to_owned(),
                                message: error.to_string(),
                            })
                        }
                    }
                }
                // Desktop session slice: resolve the composed
                // turn daemon-side, then submit through the identical
                // `TurnSubmit` path above (single recursion, no new
                // runtime, scheduler, or authority).
                let (model, agents, messages) = match self
                    .resolve_prompt_submit_composition(&session_id, &text)
                    .await
                {
                    Ok(composed) => composed,
                    Err(error) => return Ok(error.into_core_response()),
                };
                // A session-prompt submit
                // carries no per-turn override of its own, so the
                // daemon-owned selection applies here rather than being
                // dropped on the floor. Resolving it at this site (rather
                // than hard-coding `None`) keeps the persisted selection
                // live for this path.
                let reasoning = self
                    .resolve_reasoning_selection(&session_id, None, &authority)
                    .await;
                return Box::pin(self.handle_turns_request(
                    CoreRequest::TurnSubmit {
                        session_id,
                        text,
                        plan_mode,
                        model,
                        agents,
                        current_agent_idx: 0,
                        messages,
                        reasoning,
                        human_shell_promotion_ids,
                    },
                    request_id,
                    Some(submission_digest),
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await;
            }
            // The ask, as one request. The
            // daemon stages the evidence and admits the turn together, so
            // there is no state in which the evidence is staged and the
            // turn was not admitted.
            CoreRequest::SessionPromptSubmitWithHumanShellPromotions {
                session_id,
                text,
                plan_mode,
                human_shell_promotions,
            } => {
                return Box::pin(self.submit_prompt_with_human_shell_promotions(
                    session_id,
                    text,
                    plan_mode,
                    human_shell_promotions,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await;
            }
            CoreRequest::HumanShellPromotionStage {
                session_id,
                promotion_id,
                source_id,
                projection,
            } => {
                return Ok(self
                    .stage_human_shell_promotion(
                        &session_id,
                        &promotion_id,
                        &source_id,
                        &projection,
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            CoreRequest::HumanShellPromotionsGet { session_id } => {
                return Ok(self
                    .get_human_shell_promotions(&session_id, &authority)
                    .await);
            }
            CoreRequest::UserPromptQueueList { session_id } => {
                return Ok(self.list_user_prompt_queue(&session_id).await);
            }
            // Every queue mutation goes through one handler that runs the
            // capability gate's follow-up — the durable queue owner — before
            // any write. Routing them to a single function keeps that from being
            // re-implemented per operation.
            CoreRequest::UserPromptQueueAdd {
                session_id,
                entry_id,
                text,
                run_at_ms,
            } => {
                return Ok(self
                    .handle_user_prompt_queue_mutation(
                        session_id,
                        QueueMutation::Add {
                            entry_id: &entry_id,
                            text: &text,
                            run_at_ms,
                        },
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            CoreRequest::UserPromptQueueEdit {
                session_id,
                entry_id,
                text,
                run_at_ms,
            } => {
                return Ok(self
                    .handle_user_prompt_queue_mutation(
                        session_id,
                        QueueMutation::Edit {
                            entry_id: &entry_id,
                            text: &text,
                            run_at_ms,
                        },
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            CoreRequest::UserPromptQueueDelete {
                session_id,
                entry_id,
            } => {
                return Ok(self
                    .handle_user_prompt_queue_mutation(
                        session_id,
                        QueueMutation::Delete {
                            entry_id: &entry_id,
                        },
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            CoreRequest::UserPromptQueueReorder {
                session_id,
                entry_ids,
            } => {
                return Ok(self
                    .handle_user_prompt_queue_mutation(
                        session_id,
                        QueueMutation::Reorder {
                            entry_ids: &entry_ids,
                        },
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            CoreRequest::UserPromptQueueAdopt { session_id } => {
                return Ok(self
                    .handle_user_prompt_queue_mutation(
                        session_id,
                        QueueMutation::Adopt,
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            CoreRequest::UserPromptQueueTransfer {
                session_id,
                recipient_principal,
                expected_revision,
            } => {
                return Ok(self
                    .handle_user_prompt_queue_mutation(
                        session_id,
                        QueueMutation::Transfer {
                            recipient: &recipient_principal,
                            expected_revision,
                        },
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            // Deliberately NOT a `QueueMutation`. It reaches the
            // running turn, and ADR-0037 excludes steering from the durable owner
            // binding — so gating it here on `ControllerScope::QueueMutation`
            // would refuse the legitimate case of a caller steering its own turn
            // in a session it does not own. The turn controller is the only gate
            // that applies; the queue-side ownership check happens inside the
            // settlement write, where it is answering a different question
            // ("may this principal change this queue?").
            CoreRequest::UserPromptQueueSendNow {
                session_id,
                entry_id,
            } => {
                return Ok(self
                    .handle_user_prompt_queue_send_now(
                        &session_id,
                        &entry_id,
                        &authority,
                        &authz_decision,
                    )
                    .await);
            }
            CoreRequest::PermissionRespond { id, choice } => {
                let parsed = match choice.as_str() {
                    "allow" => crate::bus::PermissionDecision::AllowOnce,
                    "always_allow" => crate::bus::PermissionDecision::AlwaysAllow,
                    "deny" => crate::bus::PermissionDecision::DenyOnce,
                    "always_deny" => crate::bus::PermissionDecision::AlwaysDeny,
                    _ => {
                        return Ok(CoreResponse::Error {
                            code: "invalid_permission_choice".to_string(),
                            message: format!("Invalid permission choice: {}", choice),
                        });
                    }
                };
                // Extract session_id, turn_id, and simple perm_id from protocol ID:
                // perm:{session_id}:{turn_id}:{perm_id}. Reject malformed IDs
                // explicitly rather than silently using empty defaults (which
                // could route a response to the wrong session). The owning
                // session/turn is resolved before the controller check so opaque
                // IDs cannot bypass it.
                //
                // A bare simple id is also accepted. The local TUI receives
                // `AppEvent::PermissionPending` straight off the bus, where
                // `perm_id` is the unprefixed `{tool_call_id}-{tool}` form, and
                // echoes it back verbatim. Previously that reply was rejected
                // with `invalid_permission_id`, the responder's oneshot was
                // never completed, and the human wait blocked the tool forever
                // with no dialog and no error. Ownership is recovered from the
                // registry (which fails closed when the id is unknown or
                // ambiguous) so the controller check runs against the true owner.
                let (session_id, turn_id, simple_perm_id) =
                    match id.strip_prefix("perm:").and_then(|rest| {
                        let mut parts = rest.splitn(3, ':');
                        let sid = parts.next()?.to_string();
                        let turn = parts.next()?.to_string();
                        let pid = parts.next()?.to_string();
                        Some((sid, turn, pid))
                    }) {
                        Some((sid, turn, pid)) => (sid, turn, pid),
                        None => match crate::bus::PermissionRegistry::resolve_pending_owner(&id) {
                            Some((sid, turn)) => (sid, turn.unwrap_or_default(), id.clone()),
                            None => {
                                return Ok(CoreResponse::Error {
                                    code: "invalid_permission_id".to_string(),
                                    message: format!(
                                        "Permission ID '{}' matches no pending request; expected \
                                     perm:<session_id>:<turn_id>:<perm_id> or a pending simple id",
                                        id
                                    ),
                                });
                            }
                        },
                    };
                // Permission responses are in-flight human control.
                // The capability gate for this Global operation is `none`,
                // so the handler enforces the owning-session mutation
                // authority plus the controller lease here. Failures use
                // the no-pending shape when the caller lacks session
                // authority (no existence oracle) and the typed
                // controller code when an authorized member is not the
                // controller.
                if let Some(denial) = self
                    .check_control_response(&session_id, &turn_id, &authority, &authz_decision)
                    .await
                {
                    return Ok(denial);
                }
                let sent = crate::bus::PermissionRegistry::respond_scoped(
                    &session_id,
                    &simple_perm_id,
                    parsed,
                );
                if sent {
                    // Remove from session runtime's pending set
                    if let Some(runtime) = self.sessions.get(&session_id) {
                        runtime.pending_permissions.remove(&id);
                    }
                    // Emit PermissionResponded event
                    crate::bus::global::GlobalEventBus::publish(
                        crate::bus::events::AppEvent::PermissionResponded {
                            session_id,
                            tool: String::new(),
                            allowed: parsed.allowed(),
                        },
                    );
                    Ok(CoreResponse::Ack)
                } else {
                    Ok(CoreResponse::Error {
                        code: "permission_response_failed".to_string(),
                        message: "No pending permission request found".to_string(),
                    })
                }
            }
            CoreRequest::QuestionRespond { id, answers } => {
                // Extract session_id, turn_id, and simple question_id from
                // protocol ID: question:{session_id}:{turn_id}:{question_id}.
                // Reject malformed IDs explicitly.
                //
                // As with permissions, a bare simple id is accepted and its
                // owner resolved from the registry, so the local TUI's
                // verbatim echo of `AppEvent::QuestionPending` is not dropped
                // on the floor (which left the questioner waiting forever).
                let (session_id, turn_id, simple_question_id) = match id
                    .strip_prefix("question:")
                    .and_then(|rest| {
                        let mut parts = rest.splitn(3, ':');
                        let sid = parts.next()?.to_string();
                        let turn = parts.next()?.to_string();
                        let qid = parts.next()?.to_string();
                        Some((sid, turn, qid))
                    }) {
                    Some(parsed) => parsed,
                    None => match crate::bus::QuestionRegistry::resolve_pending_owner(&id) {
                        Some((sid, turn)) => (sid, turn.unwrap_or_default(), id.clone()),
                        None => {
                            return Ok(CoreResponse::Error {
                                code: "invalid_question_id".to_string(),
                                message: format!(
                                    "Question ID '{}' matches no pending request; expected \
                                     question:<session_id>:<turn_id>:<question_id> or a pending simple id",
                                    id
                                ),
                            });
                        }
                    },
                };
                // Same in-flight control predicate as permissions.
                if let Some(denial) = self
                    .check_control_response(&session_id, &turn_id, &authority, &authz_decision)
                    .await
                {
                    return Ok(denial);
                }
                let sent = crate::bus::QuestionRegistry::answer_question_scoped(
                    &session_id,
                    &simple_question_id,
                    answers.to_string(),
                );
                if sent {
                    // Remove from session runtime's pending set
                    if let Some(runtime) = self.sessions.get(&session_id) {
                        runtime.pending_questions.remove(&id);
                    }
                    // Emit QuestionAnswered event
                    crate::bus::global::GlobalEventBus::publish(
                        crate::bus::events::AppEvent::QuestionAnswered {
                            session_id,
                            answers: answers.to_string(),
                        },
                    );
                    Ok(CoreResponse::Ack)
                } else {
                    Ok(CoreResponse::Error {
                        code: "question_response_failed".to_string(),
                        message: "No pending question found".to_string(),
                    })
                }
            }
            CoreRequest::ModelsRefresh => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_pool".to_string(),
                        message: "Core client missing database pool".to_string(),
                    });
                };
                let config = super::load_config_or_default();
                let mut registry = crate::provider::ProviderRegistry::new();
                // A live connection is the authority for its own provider, so
                // the picker sees what a turn would use.
                let locators =
                    crate::core::session_selection::pool_connection_credential_locators(&pool)
                        .await;
                crate::provider::register_builtin_with_config_connections(
                    &mut registry,
                    &config,
                    &locators,
                    None,
                );
                let discovery = crate::provider::discovery::ModelDiscoveryService::new(
                    std::path::PathBuf::new(),
                )
                .with_pool(pool);
                let models = discovery.refresh(&registry).await;
                let resolved =
                    crate::core::session_selection::discovered_model_capabilities(&config, &models);
                let mut model_ids: Vec<String> = Vec::with_capacity(resolved.len());
                let mut capabilities = serde_json::Map::new();
                for (name, capability) in resolved {
                    capabilities.insert(
                        name.clone(),
                        serde_json::to_value(capability).unwrap_or(serde_json::Value::Null),
                    );
                    model_ids.push(name);
                }
                Ok(CoreResponse::Json {
                    data: serde_json::json!({ "models": model_ids, "capabilities": capabilities }),
                })
            }
            CoreRequest::Subscribe { session_id } => {
                let current_seq = self.event_log.current_seq();
                Ok(CoreResponse::Json {
                    data: serde_json::json!({
                        "current_seq": current_seq,
                        "session_id": session_id,
                    }),
                })
            }
            CoreRequest::Resume {
                session_id,
                from_event_seq,
            } => {
                let filter = EventFilter {
                    session_id: session_id.clone(),
                    client_id: None,
                    include_global: true,
                };

                let current_seq = self.event_log.current_seq();

                // `ResyncRequired` means "the requested sequence is too old
                // to replay from available event storage" -- not "there are
                // no new events". A client that is already caught up
                // (from_event_seq >= current_seq) gets an empty `Events`
                // response so the resume handshake always completes for
                // in-sync clients.
                if !self.event_log.covers_from(from_event_seq).await {
                    return Ok(CoreResponse::ResyncRequired {
                        from_event_seq,
                        current_seq,
                        session_id,
                    });
                }

                // Already caught up (or covered by the ring/DB): return
                // an empty events vector. A future `from_event_seq` (above
                // `current_seq`) also returns empty here rather than
                // erroring; clients treat that as a no-op resume.
                if from_event_seq >= current_seq {
                    return Ok(CoreResponse::Events {
                        events: Vec::new(),
                        current_seq,
                    });
                }

                let events = self.event_log.replay_from(from_event_seq, &filter).await;
                Ok(CoreResponse::Events {
                    events,
                    current_seq,
                })
            }
            CoreRequest::TurnCancel {
                session_id,
                turn_id,
            } => {
                if self.security_reviews.cancel_by_turn(&session_id, &turn_id) {
                    return Ok(CoreResponse::Ack);
                }
                let Some(runtime) = self.sessions.get(&session_id) else {
                    return Ok(CoreResponse::Error {
                        code: "session_not_found".to_string(),
                        message: format!("No runtime for session: {}", session_id),
                    });
                };
                // Controller authorization runs after the
                // capability gate. Only the submitting principal (any
                // of its devices) may cancel the active turn; an
                // eligible Maintainer/Owner recovers via explicit
                // takeover, never by direct cancel.
                if let Some(denial) = self
                    .check_turn_controller(&session_id, &turn_id, &authority, &authz_decision)
                    .await
                {
                    return Ok(denial);
                }
                let active = runtime.active_turn.read().await;
                match active.as_ref() {
                    Some(handle) if handle.turn_id == turn_id => {
                        if handle.cancel_tx.send(true).is_err() {
                            tracing::debug!(turn_id = %turn_id, "turn cancellation receiver already closed");
                        }
                        Ok(CoreResponse::Ack)
                    }
                    Some(handle) => Ok(CoreResponse::Error {
                        code: "turn_id_mismatch".to_string(),
                        message: format!(
                            "Requested turn_id '{}' does not match active turn_id '{}'",
                            turn_id, handle.turn_id
                        ),
                    }),
                    None => Ok(CoreResponse::Error {
                        code: "no_active_turn".to_string(),
                        message: "No active turn to cancel".to_string(),
                    }),
                }
            }
            CoreRequest::TurnSteer {
                session_id,
                turn_id,
                text,
            } => {
                let Some(runtime) = self.sessions.get(&session_id) else {
                    return Ok(CoreResponse::Error {
                        code: "session_not_found".to_string(),
                        message: format!("No runtime for session: {}", session_id),
                    });
                };
                // Same controller predicate as cancel. Observers
                // and non-controller Contributors cannot steer another
                // human's active turn.
                if let Some(denial) = self
                    .check_turn_controller(&session_id, &turn_id, &authority, &authz_decision)
                    .await
                {
                    return Ok(denial);
                }
                let active = runtime.active_turn.read().await;
                match active.as_ref() {
                    Some(handle) if handle.turn_id == turn_id => {
                        if let Some(ref steer_tx) = handle.steer_tx {
                            match steer_tx.try_send(text) {
                                Ok(()) => Ok(CoreResponse::Ack),
                                Err(ref error) => {
                                    // The code comes from the shared
                                    // mapping so direct steering and send-now
                                    // cannot drift apart; only the prose here.
                                    let code = steer_channel_code(error);
                                    tracing::debug!(turn_id = %turn_id, code = code, "turn steering refused");
                                    Ok(CoreResponse::Error {
                                        code: code.to_string(),
                                        message: match code {
                                            "steer_queue_full" => {
                                                "Turn steering queue is full".to_string()
                                            }
                                            _ => {
                                                "Turn steering receiver is unavailable".to_string()
                                            }
                                        },
                                    })
                                }
                            }
                        } else {
                            Ok(CoreResponse::Error {
                                code: "steer_not_supported".to_string(),
                                message: "Turn does not support steering".to_string(),
                            })
                        }
                    }
                    Some(handle) => Ok(CoreResponse::Error {
                        code: "turn_id_mismatch".to_string(),
                        message: format!(
                            "Requested turn_id '{}' does not match active turn_id '{}'",
                            turn_id, handle.turn_id
                        ),
                    }),
                    None => Ok(CoreResponse::Error {
                        code: "no_active_turn".to_string(),
                        message: "No active turn to steer".to_string(),
                    }),
                }
            }
            CoreRequest::AgentSelect {
                session_id,
                agent_name,
            } => {
                let runtime = match self.bind_runtime_for_session(&session_id).await {
                    Ok(rt) => rt,
                    Err(e) => {
                        return Ok(CoreResponse::Error {
                            code: "session_unbound".to_string(),
                            message: format!(
                                "session {} has no resolvable workspace: {}",
                                session_id, e
                            ),
                        });
                    }
                };
                let config = super::load_config_or_default();
                let agents = match crate::agent::resolve_agents_with_context(
                    &config,
                    runtime.local_workspace_root(),
                ) {
                    Ok(agents) => agents,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "agent_roster_unavailable".to_string(),
                            message: format!("could not resolve the session agent roster: {error}"),
                        });
                    }
                };
                if !agents
                    .iter()
                    .any(|agent| agent.name == agent_name && agent.resolved_axes().0)
                {
                    return Ok(CoreResponse::Error {
                        code: "agent_not_selectable".to_string(),
                        message: format!(
                            "agent '{agent_name}' is not selectable as the session agent"
                        ),
                    });
                }
                {
                    let mut selected = runtime.selected_agent.write().await;
                    *selected = Some(agent_name.clone());
                }
                self.event_log
                    .publish(
                        Some(session_id.clone()),
                        None,
                        crate::protocol::core::CoreEvent::AgentSelected {
                            session_id: session_id.clone(),
                            agent: agent_name.clone(),
                        },
                    )
                    .await;
                crate::bus::global::GlobalEventBus::publish(
                    crate::bus::events::AppEvent::SessionUpdated {
                        id: session_id.clone(),
                    },
                );
                Ok(CoreResponse::Ack)
            }
            CoreRequest::ModelSelect {
                session_id,
                model,
                reasoning,
                expected_revision,
            } => {
                // Convergence: `ModelSelect` is a compatibility
                // adapter over the durable `SelectionService`. The
                // runtime cache is only updated after durable success;
                // failures leave both durable state and the cache
                // untouched (no silent fallback, no runtime-only
                // authority).
                let Some(service) = self.selection_service.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "session_selection_unavailable".to_string(),
                        message: "Model selection requires a daemon SQLite catalog".to_string(),
                    });
                };
                let config = super::load_config_or_default();
                let target = match crate::core::session_selection::resolve_model_select_target(
                    service.connection_store.as_ref(),
                    &model,
                    &config,
                )
                .await
                {
                    Ok(target) => target,
                    Err(resolve_error) => {
                        return Ok(CoreResponse::Error {
                            code: resolve_error.code().to_string(),
                            message: resolve_error.message(),
                        });
                    }
                };
                let (model_id, connection_id, update) = match target {
                    crate::core::session_selection::ModelSelectTarget::Connection {
                        connection_id,
                        model_id,
                    } => {
                        // Resolve the current connection/catalog revision first
                        // and perform a CAS update so a concurrent catalog bump
                        // surfaces a stale diagnostic instead of overwriting.
                        let (expected_connection_revision, expected_catalog_revision) =
                            match service.connection_store.get(&connection_id).await {
                                Ok(Some(connection)) => {
                                    let catalog = service
                                        .models(&session_id, &connection_id)
                                        .await
                                        .map(|(revision, _)| revision)
                                        .unwrap_or(None);
                                    (Some(connection.revision), catalog)
                                }
                                Ok(None) => (None, None),
                                Err(error) => {
                                    return Ok(CoreResponse::Error {
                                        code: "connection_store_error".to_string(),
                                        message: error.to_string(),
                                    });
                                }
                            };
                        let update = service
                            .update(
                                &session_id,
                                &connection_id,
                                &model_id,
                                expected_connection_revision,
                                expected_catalog_revision,
                            )
                            .await;
                        (model_id, Some(connection_id), update)
                    }
                    crate::core::session_selection::ModelSelectTarget::Config {
                        provider_kind,
                        model_id,
                    } => {
                        let update = service
                            .update_config(&session_id, &provider_kind, &model_id)
                            .await;
                        (model_id, None, update)
                    }
                };
                match update {
                    Ok(crate::core::session_selection::SelectionUpdateOutcome::Updated(
                        selection,
                    )) => {
                        // Durable success: project the canonical
                        // `provider/model` string into the runtime cache.
                        // Best-effort only; the durable row is canonical
                        // and `SnapshotSession` lazily reconciles on read.
                        let canonical =
                            crate::core::session_selection::durable_selected_runtime_model(
                                &selection,
                            )
                            .unwrap_or_else(|| model.clone());
                        if let Some(runtime) = self.sessions.get(&session_id) {
                            let mut selected = runtime.selected_model.write().await;
                            *selected = Some(canonical);
                        }
                        // The model identity and the thinking level are one
                        // preference write under the revision the client sent.
                        // The model write used to bump the row and the reasoning
                        // write then compared its own stale cache against that
                        // bump, so the user's selection conflicted with itself.
                        // One row, one compare-and-set.
                        //
                        // A conflict is the honest answer: the explicit session
                        // selection already landed (it has its own durable
                        // authority), and the caller must re-read the preference
                        // row rather than overwrite another writer's change.
                        let preference = if let Some(pool) = self.pool.clone() {
                            let principal_id = authority.principal_id().as_str().to_owned();
                            let preference_store =
                                codegg_core::approval::RuntimePreferenceStore::new(pool);
                            match preference_store
                                .set_model_and_reasoning_preference(
                                    &principal_id,
                                    connection_id.as_ref().map(|id| id.as_str()),
                                    Some(&model_id),
                                    reasoning.as_ref(),
                                    expected_revision,
                                )
                                .await
                            {
                                Ok(preference) => Some(preference),
                                Err(
                                    error @ codegg_core::approval::PreferenceError::Conflict {
                                        ..
                                    },
                                ) => {
                                    return Ok(CoreResponse::Error {
                                        code: "preference_conflict".to_string(),
                                        message: error.to_string(),
                                    });
                                }
                                Err(codegg_core::approval::PreferenceError::Validation(
                                    message,
                                )) => {
                                    return Ok(CoreResponse::Error {
                                        code: "preference_validation".to_string(),
                                        message,
                                    });
                                }
                                Err(error) => {
                                    tracing::warn!(
                                        error = %error,
                                        session_id = %session_id,
                                        "model selection persisted but last-used preference was not saved"
                                    );
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        crate::bus::global::GlobalEventBus::publish(
                            crate::bus::events::AppEvent::SessionUpdated {
                                id: session_id.clone(),
                            },
                        );
                        match preference {
                            Some(preference) => Ok(CoreResponse::ModelPreference {
                                preference: crate::core::daemon_ops::approval_preference_to_dto(
                                    &preference,
                                ),
                            }),
                            // No preference store: the durable selection is
                            // still the authority for this session.
                            None => Ok(CoreResponse::Ack),
                        }
                    }
                    Ok(other) => Ok(CoreResponse::Error {
                        code: crate::core::session_selection::selection_outcome_code(&other)
                            .to_string(),
                        message: crate::core::session_selection::selection_outcome_message(&other),
                    }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: crate::core::session_selection::selection_error_code(&error)
                            .to_string(),
                        message: crate::core::session_selection::selection_error_message(&error),
                    }),
                }
            }
            CoreRequest::SnapshotSession { session_id } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_pool".to_string(),
                        message: "Core client missing database pool".to_string(),
                    });
                };
                let store = crate::session::SessionStore::new(pool.clone());
                let msg_store = crate::session::MessageStore::new(pool);

                let session = match store.get(&session_id).await {
                    Ok(Some(s)) => s,
                    Ok(None) => {
                        return Ok(CoreResponse::Error {
                            code: "session_not_found".to_string(),
                            message: format!("Session not found: {}", session_id),
                        })
                    }
                    Err(e) => {
                        return Ok(CoreResponse::Error {
                            code: "session_load_failed".to_string(),
                            message: e.to_string(),
                        })
                    }
                };

                let messages = match msg_store.list(&session_id).await {
                    Ok(messages) => messages,
                    Err(error) => {
                        tracing::warn!(error = %error, session_id = %session_id, "message replay query failed");
                        Vec::new()
                    }
                };

                // The runtime `selected_model` cache is a
                // projection of the durable selection row. When the
                // durable row is `Selected`, its canonical
                // `provider/model` string wins over any stale cache and
                // the cache is repaired in place (restart
                // reconstruction). Unselected/legacy states keep the
                // existing cache (e.g. a turn-level override).
                let durable_canonical = if let Some(service) = self.selection_service.as_ref() {
                    match service.get(&session_id).await {
                        Ok(selection) => {
                            crate::core::session_selection::durable_selected_runtime_model(
                                &selection,
                            )
                        }
                        Err(error) => {
                            tracing::debug!(
                                session_id = %session_id,
                                error = %error,
                                "durable selection read failed during snapshot; using runtime cache"
                            );
                            None
                        }
                    }
                } else {
                    None
                };
                if let Some(canonical) = durable_canonical.clone() {
                    if let Some(runtime) = self.sessions.get(&session_id) {
                        let cached = runtime.selected_model.read().await.clone();
                        if cached.as_deref() != Some(canonical.as_str()) {
                            let mut selected = runtime.selected_model.write().await;
                            *selected = Some(canonical.clone());
                        }
                    }
                }
                let (
                    status,
                    selected_model,
                    selected_agent,
                    pending_permissions,
                    pending_questions,
                    input_tokens,
                    output_tokens,
                    active_subagents,
                    controller_principal,
                    controller_revision,
                ) = if let Some(runtime) = self.sessions.get(&session_id) {
                    let status = format!("{:?}", *runtime.status.read().await);
                    let cached = runtime.selected_model.read().await.clone();
                    // Durable `Selected` always wins over the cache.
                    let model = durable_canonical.or(cached);
                    let agent = runtime.selected_agent.read().await.clone();
                    let pending_permissions: Vec<String> = runtime
                        .pending_permissions
                        .iter()
                        .map(|r| r.key().clone())
                        .collect();
                    let pending_questions: Vec<String> = runtime
                        .pending_questions
                        .iter()
                        .map(|r| r.key().clone())
                        .collect();
                    let input_tokens = *runtime.last_input_tokens.read().await;
                    let output_tokens = *runtime.last_output_tokens.read().await;
                    let active_subagents = runtime
                        .active_subagent_count
                        .load(std::sync::atomic::Ordering::Relaxed);
                    // Safe controller projection (principal id plus
                    // coarse revision only; never credentials or device
                    // secrets). Prefers the durable lease; falls back to
                    // the in-memory handle for pool-less daemons.
                    let (controller_principal, controller_revision) =
                        if let Some(store) = self.controller_store() {
                            match store.get(&session_id).await {
                                Ok(Some(record)) => (
                                    Some(record.controller_principal.as_str().to_owned()),
                                    Some(record.revision),
                                ),
                                _ => (None, None),
                            }
                        } else {
                            let active = runtime.active_turn.read().await;
                            match active.as_ref() {
                                Some(handle) => (
                                    handle.controller_principal.clone(),
                                    Some(handle.controller_revision),
                                ),
                                None => (None, None),
                            }
                        };
                    (
                        status,
                        model,
                        agent,
                        pending_permissions,
                        pending_questions,
                        input_tokens,
                        output_tokens,
                        active_subagents,
                        controller_principal,
                        controller_revision,
                    )
                } else {
                    (
                        "idle".to_string(),
                        None,
                        None,
                        Vec::new(),
                        Vec::new(),
                        None,
                        None,
                        0,
                        None,
                        None,
                    )
                };

                let event_seq = self.event_log.current_seq();

                Ok(CoreResponse::SnapshotSession {
                    event_seq,
                    session: crate::protocol_conversions::session_to_dto(session).unwrap_or_else(
                        |e| {
                            tracing::error!(error = %e, "session_to_dto conversion failed");
                            Default::default()
                        },
                    ),
                    messages: crate::protocol_conversions::messages_to_dtos(messages)
                        .unwrap_or_else(|e| {
                            tracing::error!(error = %e, "messages_to_dtos conversion failed");
                            Default::default()
                        }),
                    status,
                    selected_model,
                    selected_agent,
                    pending_permissions,
                    pending_questions,
                    input_tokens,
                    output_tokens,
                    active_subagents,
                    controller_principal,
                    controller_revision,
                })
            }
            CoreRequest::SnapshotModels => {
                let config = super::load_config_or_default();
                let mut registry = crate::provider::ProviderRegistry::new();
                let locators = match self.pool.clone() {
                    Some(pool) => {
                        crate::core::session_selection::pool_connection_credential_locators(&pool)
                            .await
                    }
                    None => Vec::new(),
                };
                crate::provider::register_builtin_with_config_connections(
                    &mut registry,
                    &config,
                    &locators,
                    None,
                );
                let model_ids: Vec<String> = if let Some(pool) = self.pool.clone() {
                    let discovery = crate::provider::discovery::ModelDiscoveryService::new(
                        std::path::PathBuf::new(),
                    )
                    .with_pool(pool);
                    // Seed from the persisted cache, then hit the network only
                    // when the cache is missing or stale. This used to call
                    // `refresh()` unconditionally on a fresh service, so every
                    // `SnapshotModels` request re-queried all providers and
                    // returned `[]` whenever any of them was slow — the TUI
                    // picker then rendered permanently empty. Mirrors the
                    // standalone path in `crates/codegg-cli/src/main.rs`.
                    discovery.initialize().await;
                    if discovery.needs_refresh().await {
                        let models = discovery.refresh(&registry).await;
                        models
                            .iter()
                            .map(|m| format!("{}/{}", m.provider, m.id))
                            .collect()
                    } else {
                        discovery.get_model_ids().await
                    }
                } else {
                    let mut ids = Vec::new();
                    for provider in registry.list() {
                        if let Ok(models) = provider.models().await {
                            for m in models {
                                ids.push(format!("{}/{}", provider.id(), m.id));
                            }
                        }
                    }
                    ids
                };
                Ok(CoreResponse::ModelsSnapshot {
                    current_model: None,
                    models: model_ids,
                })
            }
            _ => {
                tracing::warn!("Unhandled CoreRequest variant");
                Ok(CoreResponse::Error {
                    code: "unimplemented".to_string(),
                    message: "This request type is not yet implemented".to_string(),
                })
            }
        }
    }

    /// Desktop session slice: daemon-side composition for `SessionPromptSubmit`.
    ///
    /// Resolves model/agents/messages the narrow desktop client must not assert:
    ///
    /// - model comes only from the durable session selection (`Selected`);
    ///   `Unselected`/`LegacyUnresolved`/lookup failure fail closed, so the
    ///   daemon never invents provider identity;
    /// - agents come from daemon-owned configuration resolved against the
    ///   session-bound workspace root (the ACP `session/prompt` root);
    /// - messages carry the single user prompt (ACP precedent); the desktop
    ///   owns no history store to replay.
    ///
    /// At-most-once across reconnect derives from the shared `TurnSubmit` body:
    /// a still-active turn rejects the duplicate with `turn_already_active`.
    pub(crate) const SESSION_PROMPT_MAX_TEXT_CHARS: usize = 200_000;

    /// The ask, as one request.
    ///
    /// The daemon owns both halves. It reads the evidence from its **own**
    /// run bytes, stages every promotion in one transaction, and admits the
    /// turn. If the admission fails, the staged evidence is expired in the
    /// same request, so a failed ask leaves no `pending` row behind.
    #[allow(clippy::too_many_arguments)]
    async fn submit_prompt_with_human_shell_promotions(
        &self,
        session_id: String,
        text: String,
        plan_mode: bool,
        human_shell_promotions: Vec<codegg_protocol::human_shell::HumanShellPromotionStageDto>,
        request_id: &str,
        trusted_client_id: &str,
        authority: codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        let Some(pool) = self.pool.clone() else {
            return Ok(promotion_error_response(
                "human_shell_promotion_unavailable",
                "durable session storage is required for promotion staging",
            ));
        };
        if human_shell_promotions.is_empty() {
            return Ok(promotion_error_response(
                "human_shell_promotion_invalid",
                "the ask names no shell evidence",
            ));
        }
        // The runtime binding resolves the project and workspace the
        // evidence belongs to. It fails before anything is staged.
        let runtime = match self.bind_runtime_for_session(&session_id).await {
            Ok(runtime) => runtime,
            Err(error) => {
                return Ok(promotion_error_response(
                    "human_shell_promotion_stale_binding",
                    &error.to_string(),
                ))
            }
        };
        // The evidence is assembled from the daemon's own run bytes, and
        // the redaction happens in the staging path below.
        let created_at_ms = chrono::Utc::now().timestamp_millis();
        let mut inputs = Vec::with_capacity(human_shell_promotions.len());
        for promotion in &human_shell_promotions {
            let projection = match self
                .human_shell_runs
                .evidence_text(&promotion.source_id, &promotion.question)
                .await
            {
                Ok(projection) => projection,
                Err(message) => {
                    return Ok(promotion_error_response(
                        "human_shell_promotion_invalid",
                        &message,
                    ))
                }
            };
            inputs.push(codegg_core::session::NewHumanShellPromotion {
                id: promotion.promotion_id.clone(),
                source_id: promotion.source_id.clone(),
                session_id: session_id.clone(),
                principal_id: authority.principal_id().as_str().to_owned(),
                project_id: runtime.project_id.clone(),
                workspace_id: runtime.workspace_id.as_str().to_owned(),
                projection,
                created_at_ms,
            });
        }
        let store = codegg_core::session::HumanShellPromotionStore::new(pool);
        let outcomes = match store.stage_many(inputs).await {
            Ok(outcomes) => outcomes,
            Err(error) => return Ok(promotion_error_response(error.code(), &error.to_string())),
        };
        let promotion_ids: Vec<String> = outcomes
            .iter()
            .map(|outcome| match outcome {
                codegg_core::session::StageHumanShellPromotionOutcome::Staged(record) => {
                    record.id.clone()
                }
                codegg_core::session::StageHumanShellPromotionOutcome::Duplicate(record) => {
                    record.id.clone()
                }
            })
            .collect();
        for outcome in &outcomes {
            if let codegg_core::session::StageHumanShellPromotionOutcome::Staged(record) = outcome {
                self.record_human_shell_promotion_stage(
                    &authority,
                    &authz_decision,
                    record,
                    "staged",
                )
                .await;
            }
        }
        // The turn's composition is resolved daemon-side, exactly as the
        // prompt submit it replaces does.
        let (model, agents, messages) = match self
            .resolve_prompt_submit_composition(&session_id, &text)
            .await
        {
            Ok(composed) => composed,
            Err(error) => {
                let _ = store.expire_pending(&session_id, &promotion_ids).await;
                return Ok(error.into_core_response());
            }
        };
        let reasoning = self
            .resolve_reasoning_selection(&session_id, None, &authority)
            .await;
        let admission = Box::pin(self.handle_turns_request(
            CoreRequest::TurnSubmit {
                session_id: session_id.clone(),
                text,
                plan_mode,
                model,
                agents,
                current_agent_idx: 0,
                messages,
                reasoning,
                human_shell_promotion_ids: promotion_ids.clone(),
            },
            request_id,
            None,
            trusted_client_id,
            authority,
            authz_decision,
        ))
        .await;
        let admitted = match &admission {
            Ok(CoreResponse::Error { .. }) => false,
            Err(_) => false,
            Ok(_) => true,
        };
        if !admitted {
            // The turn was not admitted, so the evidence must not stay
            // staged: a `pending` row no turn will consume is the seam this
            // request exists to close.
            let _ = store.expire_pending(&session_id, &promotion_ids).await;
        }
        admission
    }

    async fn stage_human_shell_promotion(
        &self,
        session_id: &str,
        promotion_id: &str,
        source_id: &str,
        projection: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> CoreResponse {
        let Some(pool) = self.pool.clone() else {
            return promotion_error_response(
                "human_shell_promotion_unavailable",
                "durable session storage is required for promotion staging",
            );
        };
        if projection.len() > codegg_core::session::HUMAN_SHELL_PROMOTION_MAX_BYTES {
            return promotion_error_response(
                "human_shell_promotion_invalid",
                "projection exceeds the 32 KiB storage bound",
            );
        }
        let runtime = match self.bind_runtime_for_session(session_id).await {
            Ok(runtime) => runtime,
            Err(_) => {
                return promotion_error_response(
                    "human_shell_promotion_stale_binding",
                    "session has no current workspace binding",
                )
            }
        };
        let sanitized =
            crate::shell::sanitize_ansi(projection, crate::config::schema::AnsiMode::Strip);
        let redacted = crate::shell::redactor::Redactor::default().redact(&sanitized);
        if redacted.text.trim().is_empty()
            || redacted.text.len() > codegg_core::session::HUMAN_SHELL_PROMOTION_MAX_BYTES
        {
            return promotion_error_response(
                "human_shell_promotion_invalid",
                "redacted projection is empty or exceeds the 32 KiB storage bound",
            );
        }
        let input = codegg_core::session::NewHumanShellPromotion {
            id: promotion_id.to_owned(),
            source_id: source_id.to_owned(),
            session_id: session_id.to_owned(),
            principal_id: authority.principal_id().as_str().to_owned(),
            project_id: runtime.project_id.clone(),
            workspace_id: runtime.workspace_id.as_str().to_owned(),
            projection: redacted.text,
            created_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        match codegg_core::session::HumanShellPromotionStore::new(pool)
            .stage(input)
            .await
        {
            Ok(codegg_core::session::StageHumanShellPromotionOutcome::Staged(record)) => {
                self.record_human_shell_promotion_stage(
                    authority,
                    authz_decision,
                    &record,
                    "staged",
                )
                .await;
                CoreResponse::HumanShellPromotionStaged {
                    promotion: promotion_record_to_dto(record),
                    duplicate: false,
                }
            }
            Ok(codegg_core::session::StageHumanShellPromotionOutcome::Duplicate(record)) => {
                CoreResponse::HumanShellPromotionStaged {
                    promotion: promotion_record_to_dto(record),
                    duplicate: true,
                }
            }
            Err(error) => promotion_error_response(error.code(), &error.to_string()),
        }
    }

    async fn record_human_shell_promotion_stage(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        decision: &codegg_core::authorization::AuthorizationDecision,
        record: &codegg_core::session::HumanShellPromotionRecord,
        outcome: &str,
    ) {
        let provenance = codegg_core::authorization::audit_provenance(decision);
        let mut chain = codegg_core::audit_instrumentation::AuditChainContext::new();
        chain.project = decision.project_id.clone();
        chain.session_id = Some(record.session_id.clone());
        let builder = codegg_core::audit::AuditEventBuilder::new(
            codegg_core::audit::AuditAction::PromptSubmit,
            authority.principal(),
            &provenance,
        )
        .with_visibility(codegg_core::audit::AuditVisibility::Project)
        .with_metadata("human_shell_promotion.id", &record.id)
        .with_metadata("human_shell_promotion.outcome", outcome)
        .with_metadata(
            "human_shell_promotion.projection_bytes",
            record.projection_bytes.to_string().as_str(),
        )
        .with_metadata("decision.id", provenance.decision_id())
        .with_metadata("decision.outcome", "allow");
        let builder = codegg_core::audit_instrumentation::apply_chain(
            builder,
            &chain,
            chain.project.as_ref(),
        );
        self.append_audit_event(builder).await;
    }

    async fn get_human_shell_promotions(
        &self,
        session_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> CoreResponse {
        let Some(pool) = self.pool.clone() else {
            return promotion_error_response(
                "human_shell_promotion_unavailable",
                "durable session storage is required for promotion recovery",
            );
        };
        let runtime = match self.bind_runtime_for_session(session_id).await {
            Ok(runtime) => runtime,
            Err(_) => {
                return promotion_error_response(
                    "human_shell_promotion_stale_binding",
                    "session has no current workspace binding",
                )
            }
        };
        match codegg_core::session::HumanShellPromotionStore::new(pool)
            .list_pending(
                session_id,
                authority.principal_id().as_str(),
                &runtime.project_id,
                runtime.workspace_id.as_str(),
                chrono::Utc::now().timestamp_millis(),
            )
            .await
        {
            Ok(records) => CoreResponse::HumanShellPromotions {
                promotions: records.into_iter().map(promotion_record_to_dto).collect(),
            },
            Err(error) => promotion_error_response(error.code(), &error.to_string()),
        }
    }

    /// Read the durable user prompt queue projection.
    ///
    /// Read-only. Authority is enforced by the `operation_descriptor` seam
    /// (`ScopeKind::ViaSession` + `Capability::SessionRead`) before this
    /// handler runs — there is no hand-rolled check here and deliberately no
    /// `is_controller_bypass` path: a read needs session read authority, not
    /// an identity bypass.
    async fn list_user_prompt_queue(&self, session_id: &str) -> CoreResponse {
        let Some(pool) = self.pool.clone() else {
            return promotion_error_response(
                "user_prompt_queue_unavailable",
                "durable session storage is required for the prompt queue",
            );
        };
        match codegg_core::session::UserPromptQueueStore::new(pool)
            .list_live(session_id, chrono::Utc::now().timestamp_millis())
            .await
        {
            Ok(entries) => CoreResponse::UserPromptQueue {
                session_id: session_id.to_owned(),
                entries: entries
                    .into_iter()
                    .map(user_prompt_queue_entry_to_dto)
                    .collect(),
            },
            // `UserPromptQueueError`'s Display never carries entry text: the
            // typed variants are about identity, bounds, and availability.
            Err(error) => promotion_error_response(error.code(), &error.to_string()),
        }
    }
}

/// One queue mutation, after the capability gate has run.
///
/// The capability gate is necessary but not sufficient: `AgentInvoke` says the
/// caller may act on this project, not that this caller owns this session's
/// queue. The durable owner row answers the second question, and the store
/// re-reads it inside the mutation's own transaction, so authorization and
/// mutation are never separable by a crash.
#[derive(Debug)]
enum QueueMutation<'a> {
    Add {
        entry_id: &'a str,
        text: &'a str,
        /// The requested due time, or `None` for an immediate
        /// entry. Carried through to the store, which owns the expiry check —
        /// the daemon does not second-guess it with a duplicate rule.
        run_at_ms: Option<i64>,
    },
    Edit {
        entry_id: &'a str,
        text: &'a str,
        /// `None` clears an existing schedule.
        run_at_ms: Option<i64>,
    },
    Delete {
        entry_id: &'a str,
    },
    Reorder {
        entry_ids: &'a [String],
    },
    Adopt,
    Transfer {
        recipient: &'a str,
        expected_revision: u64,
    },
}

impl QueueMutation<'_> {
    /// Stable operation label for the audit record. It mirrors the protocol
    /// variant name, not the descriptor name, so one label is unambiguous.
    const fn operation(&self) -> &'static str {
        match self {
            Self::Add { .. } => "add",
            Self::Edit { .. } => "edit",
            Self::Delete { .. } => "delete",
            Self::Reorder { .. } => "reorder",
            Self::Adopt => "adopt",
            Self::Transfer { .. } => "transfer",
        }
    }

    /// The entry this mutation targets, when it targets exactly one.
    const fn entry_id(&self) -> Option<&str> {
        match self {
            Self::Add { entry_id, .. }
            | Self::Edit { entry_id, .. }
            | Self::Delete { entry_id } => Some(entry_id),
            Self::Reorder { .. } | Self::Adopt | Self::Transfer { .. } => None,
        }
    }
}

impl CoreDaemon {
    /// Execute one authorized queue mutation, then audit it.
    async fn handle_user_prompt_queue_mutation(
        &self,
        session_id: String,
        mutation: QueueMutation<'_>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> CoreResponse {
        let Some(pool) = self.pool.clone() else {
            return promotion_error_response(
                "user_prompt_queue_unavailable",
                "durable session storage is required for the prompt queue",
            );
        };
        let store = codegg_core::session::UserPromptQueueStore::new(pool.clone());
        let caller = authority.principal_id().as_str();
        let now_ms = chrono::Utc::now().timestamp_millis();

        // Adoption answers a different question from the other five: it repairs
        // a queue that has no owner, so the queue-owner term is absent by
        // definition. Every other mutation requires ownership.
        let scope = match mutation {
            QueueMutation::Adopt => ControllerScope::QueueAdoption {
                session_id: &session_id,
            },
            _ => ControllerScope::QueueMutation {
                session_id: &session_id,
            },
        };
        if let Some(denial) = self
            .check_controller(scope, authority, authz_decision)
            .await
        {
            return denial;
        }

        // Resolved before the write so a refusal can name the entry it refused
        // to change, without ever naming the owner to a non-owner.
        let operation = mutation.operation();
        let entry_id = mutation.entry_id().map(str::to_owned);

        let result = match mutation {
            QueueMutation::Add {
                entry_id,
                text,
                run_at_ms,
            } => {
                let stored = store
                    .add(caller, &session_id, entry_id, text, run_at_ms, now_ms)
                    .await;
                let bytes = stored.as_ref().ok().map(|entry| entry.text_bytes);
                match self
                    .queue_projection(&store, &session_id, now_ms, stored.err())
                    .await
                {
                    Ok(response) => Ok((response, bytes)),
                    Err(error) => Err(error),
                }
            }
            QueueMutation::Edit {
                entry_id,
                text,
                run_at_ms,
            } => {
                let stored = store
                    .edit(caller, &session_id, entry_id, text, run_at_ms, now_ms)
                    .await;
                let bytes = stored.as_ref().ok().map(|entry| entry.text_bytes);
                match self
                    .queue_projection(&store, &session_id, now_ms, stored.err())
                    .await
                {
                    Ok(response) => Ok((response, bytes)),
                    Err(error) => Err(error),
                }
            }
            QueueMutation::Delete { entry_id } => {
                let stored = store.delete(caller, &session_id, entry_id, now_ms).await;
                self.queue_projection(&store, &session_id, now_ms, stored.err())
                    .await
                    .map(|response| (response, None))
            }
            QueueMutation::Reorder { entry_ids } => {
                let stored = store.reorder(caller, &session_id, entry_ids, now_ms).await;
                self.queue_projection(&store, &session_id, now_ms, stored.err())
                    .await
                    .map(|response| (response, None))
            }
            QueueMutation::Adopt => match store.adopt(caller, &session_id, now_ms).await {
                Ok(record) => Ok((
                    CoreResponse::UserPromptQueueOwner {
                        session_id: record.session_id,
                        owner_principal: record.owner_principal,
                        revision: record.revision,
                    },
                    None,
                )),
                Err(error) => Err(error),
            },
            QueueMutation::Transfer {
                recipient,
                expected_revision,
            } => {
                let Ok(recipient) = codegg_core::identity::PrincipalId::parse(recipient) else {
                    return promotion_error_response(
                        "user_prompt_queue_invalid",
                        "transfer recipient is not a valid principal",
                    );
                };
                // Mirrors `session_control_transfer`: the recipient must already
                // be eligible for in-flight control, so a transfer never mints
                // authority the recipient did not already hold.
                if !self
                    .principal_holds_invoke(
                        &pool,
                        authz_decision.project_id.as_ref(),
                        recipient.as_str(),
                    )
                    .await
                {
                    return promotion_error_response(
                        "user_prompt_queue_invalid",
                        "transfer recipient is not eligible to own this queue",
                    );
                }
                match store
                    .transfer(
                        caller,
                        recipient.as_str(),
                        expected_revision,
                        &session_id,
                        now_ms,
                    )
                    .await
                {
                    Ok(record) => Ok((
                        CoreResponse::UserPromptQueueOwner {
                            session_id: record.session_id,
                            owner_principal: record.owner_principal,
                            revision: record.revision,
                        },
                        None,
                    )),
                    Err(error) => Err(error),
                }
            }
        };

        match result {
            Ok((response, bytes)) => {
                self.audit_queue_mutation(
                    authority,
                    authz_decision,
                    &session_id,
                    operation,
                    entry_id.as_deref(),
                    bytes,
                    "applied",
                )
                .await;
                // Tell the advance task the schedule may have
                // moved. It is parked with no timer when nothing is scheduled,
                // so without this a newly scheduled entry would have nothing to
                // wake it.
                //
                // Deliberately unconditional over add and edit rather than
                // "only when `run_at_ms` is `Some`": clearing the last schedule
                // must also wake the task so it can go back to parking, and
                // tracking the prior value would mean reading the row the store
                // has already replaced. The cost is one indexed `MIN()` per
                // queue mutation.
                if matches!(operation, "add" | "edit") {
                    self.queue_schedule_changed.notify_one();
                }
                response
            }
            Err(error) => {
                // The store refused. `authorize_request` already audited a
                // controller-level denial upstream; this records the store-level
                // refusal so a rejected mutation is not invisible.
                self.audit_queue_mutation(
                    authority,
                    authz_decision,
                    &session_id,
                    operation,
                    entry_id.as_deref(),
                    None,
                    "refused",
                )
                .await;
                queue_error_response(&error)
            }
        }
    }

    /// Read back the resulting projection for a mutation that already succeeded.
    ///
    /// `store_error` short-circuits the read when the mutation itself was
    /// refused, so a refusal never costs an extra query and never reports a
    /// projection that did not result from this call.
    async fn queue_projection(
        &self,
        store: &codegg_core::session::UserPromptQueueStore,
        session_id: &str,
        now_ms: i64,
        store_error: Option<codegg_core::session::UserPromptQueueError>,
    ) -> Result<CoreResponse, codegg_core::session::UserPromptQueueError> {
        if let Some(error) = store_error {
            return Err(error);
        }
        let entries = store.list_live(session_id, now_ms).await?;
        Ok(CoreResponse::UserPromptQueue {
            session_id: session_id.to_owned(),
            entries: entries
                .into_iter()
                .map(user_prompt_queue_entry_to_dto)
                .collect(),
        })
    }

    /// Hand one queued prompt to the turn that is running now.
    ///
    /// **Not a `QueueMutation`** — see the dispatch arm for why the durable owner
    /// binding does not gate this. The order below *is* the safety argument:
    /// pre-flight the entry, steer the active turn through the same controller
    /// predicate `TurnSteer` uses and against the `turn_id` the daemon resolves
    /// itself, then settle the row in the store, which re-checks queue ownership
    /// inside its transaction and is guarded on `status = 'pending'`.
    ///
    /// Settling can still fail after steering succeeded: the turn holds the text
    /// and the row did not move. That is `AcceptedNotSettled`, never an error —
    /// an error would invite a resend of a prompt that has already run, which is
    /// exactly the duplication ADR-0036 forbids.
    async fn handle_user_prompt_queue_send_now(
        &self,
        session_id: &str,
        entry_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> CoreResponse {
        let Some(pool) = self.pool.clone() else {
            return self
                .send_now_unavailable(authority, authz_decision, session_id, entry_id)
                .await;
        };
        let store = codegg_core::session::UserPromptQueueStore::new(pool.clone());
        let caller = authority.principal_id().as_str();
        let now_ms = chrono::Utc::now().timestamp_millis();

        let preflight = match store.get_live(entry_id, now_ms).await {
            Ok(record) if record.session_id == session_id => record,
            // `get_live` reads by identity alone, so a row in another session is
            // indistinguishable from a row that never existed. Reported as the
            // latter on purpose: telling a caller that an id exists in a session
            // it cannot see would leak that session's queue.
            Ok(_) | Err(codegg_core::session::UserPromptQueueError::NotFound) => {
                return self
                    .finish_send_now(
                        authority,
                        authz_decision,
                        &store,
                        session_id,
                        entry_id,
                        now_ms,
                        UserPromptQueueSendNowResult::EntryNotFound,
                    )
                    .await
            }
            Err(error) => {
                let code = error.code().to_owned();
                return self
                    .finish_send_now(
                        authority,
                        authz_decision,
                        &store,
                        session_id,
                        entry_id,
                        now_ms,
                        UserPromptQueueSendNowResult::Refused { code },
                    )
                    .await;
            }
        };

        // A `delivering` row is already running as its own turn, and any other
        // non-pending status is terminal. Both refuse before the steer, so the
        // only prompt this path can hand over is one still waiting its turn.
        if preflight.status != codegg_core::session::UserPromptQueueStatus::Pending {
            let code = match preflight.status {
                codegg_core::session::UserPromptQueueStatus::Delivering => {
                    "user_prompt_queue_entry_delivering"
                }
                _ => "user_prompt_queue_expired",
            };
            return self
                .finish_send_now(
                    authority,
                    authz_decision,
                    &store,
                    session_id,
                    entry_id,
                    now_ms,
                    UserPromptQueueSendNowResult::Refused {
                        code: code.to_owned(),
                    },
                )
                .await;
        }

        let turn_id = match self
            .steer_running_turn(session_id, preflight.text, authority, authz_decision)
            .await
        {
            Ok(turn_id) => turn_id,
            Err(code) => {
                return self
                    .finish_send_now(
                        authority,
                        authz_decision,
                        &store,
                        session_id,
                        entry_id,
                        now_ms,
                        UserPromptQueueSendNowResult::Refused { code },
                    )
                    .await
            }
        };

        // The turn has the prompt. From here the settlement cannot be allowed to
        // fail into silence, which is why this is a reported outcome rather than
        // a discarded error.
        match store
            .mark_steer_delivered(caller, session_id, entry_id, &turn_id, now_ms)
            .await
        {
            Ok(()) => {
                self.finish_send_now(
                    authority,
                    authz_decision,
                    &store,
                    session_id,
                    entry_id,
                    now_ms,
                    UserPromptQueueSendNowResult::Accepted {
                        turn_id: turn_id.clone(),
                    },
                )
                .await
            }
            Err(error) => {
                self.finish_send_now(
                    authority,
                    authz_decision,
                    &store,
                    session_id,
                    entry_id,
                    now_ms,
                    UserPromptQueueSendNowResult::AcceptedNotSettled {
                        turn_id,
                        code: error.code().to_owned(),
                    },
                )
                .await
            }
        }
    }

    /// Audit the attempt and attach the post-attempt projection.
    #[allow(clippy::too_many_arguments)]
    async fn finish_send_now(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
        store: &codegg_core::session::UserPromptQueueStore,
        session_id: &str,
        entry_id: &str,
        now_ms: i64,
        outcome: UserPromptQueueSendNowResult,
    ) -> CoreResponse {
        let audit_outcome = match &outcome {
            UserPromptQueueSendNowResult::Accepted { .. } => "applied",
            UserPromptQueueSendNowResult::AcceptedNotSettled { .. } => "accepted_unsettled",
            UserPromptQueueSendNowResult::Refused { .. }
            | UserPromptQueueSendNowResult::EntryNotFound => "refused",
        };
        self.audit_queue_mutation(
            authority,
            authz_decision,
            session_id,
            "send_now",
            Some(entry_id),
            // Deliberately absent: the audit records that a prompt was handed to
            // a turn, never what the prompt said. The byte count was recorded by
            // the `add` that stored it.
            None,
            audit_outcome,
        )
        .await;

        let entries = store
            .list_live(session_id, now_ms)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(user_prompt_queue_entry_to_dto)
            .collect();
        CoreResponse::UserPromptQueueSendNowOutcome {
            session_id: session_id.to_owned(),
            entry_id: entry_id.to_owned(),
            outcome,
            entries,
        }
    }

    /// Send-now with no durable store at all.
    ///
    /// The entry's text lives only in the queue, so with no queue there is
    /// nothing to steer and nothing honest to report as accepted. Audited like
    /// every other outcome — a refused attempt that left no record would make
    /// this path the one hole in the trail.
    async fn send_now_unavailable(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
        session_id: &str,
        entry_id: &str,
    ) -> CoreResponse {
        self.audit_queue_mutation(
            authority,
            authz_decision,
            session_id,
            "send_now",
            Some(entry_id),
            None,
            "refused",
        )
        .await;
        CoreResponse::UserPromptQueueSendNowOutcome {
            session_id: session_id.to_owned(),
            entry_id: entry_id.to_owned(),
            outcome: UserPromptQueueSendNowResult::Refused {
                code: "user_prompt_queue_unavailable".to_owned(),
            },
            entries: Vec::new(),
        }
    }

    /// Put one prompt into the session's active turn.
    ///
    /// Resolves `turn_id` from the daemon's **own** runtime handle rather than
    /// from the caller, then applies the same controller predicate `TurnSteer`
    /// applies, and returns the turn that accepted or a stable code.
    ///
    /// The handle is read once, under a short lock, and the `(turn_id, sender)`
    /// pair is cloned out before any database work — a read lock across the
    /// controller check would serialise every turn's steering behind one storage
    /// round trip. A sender cloned from a handle whose turn has since ended is
    /// not a hazard: its receiver is dropped with the turn, so `try_send` reports
    /// `Closed` and the prompt stays queued.
    async fn steer_running_turn(
        &self,
        session_id: &str,
        text: String,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> Result<String, String> {
        let Some(runtime) = self.sessions.get(session_id) else {
            return Err("session_not_found".to_owned());
        };
        let resolved = {
            let active = runtime.active_turn.read().await;
            active.as_ref().map(|handle| {
                (
                    handle.turn_id.clone(),
                    handle
                        .steer_tx
                        .clone()
                        .ok_or_else(|| "steer_not_supported".to_owned()),
                )
            })
        };
        let Some((turn_id, sender)) = resolved else {
            return Err("no_active_turn".to_owned());
        };
        let sender = sender?;

        if let Some(denial) = self
            .check_turn_controller(session_id, &turn_id, authority, authz_decision)
            .await
        {
            return Err(controller_denial_code(&denial));
        }

        match sender.try_send(text) {
            Ok(()) => Ok(turn_id),
            Err(error) => Err(steer_channel_code(&error).to_owned()),
        }
    }

    /// Audit one queue mutation with entry and owner identity, never text.
    ///
    /// Uses the `prompt_submit` action ADR-0037 selected, with queue-shaped
    /// metadata. The owner is recorded only on an applied action by its own
    /// actor; a refusal never carries an owner identity, because telling a
    /// refused caller who owns the queue would itself be the leak.
    async fn audit_queue_mutation(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
        session_id: &str,
        operation: &'static str,
        entry_id: Option<&str>,
        entry_bytes: Option<usize>,
        outcome: &str,
    ) {
        use codegg_core::audit_instrumentation as instr;
        let provenance = codegg_core::authorization::audit_provenance(authz_decision);
        let mut chain = instr::AuditChainContext::new();
        chain.project = authz_decision.project_id.clone();
        chain.session_id = Some(session_id.to_owned());
        // Only the actor's own identity, never a third party's owner row.
        let owner = (outcome == "applied").then(|| authority.principal_id().as_str());
        let builder = instr::user_prompt_queue_mutation_event(
            authority.principal(),
            &provenance,
            &chain,
            session_id,
            codegg_core::audit_instrumentation::UserPromptQueueAudit {
                operation,
                entry_id,
                owner_principal: owner,
                entry_bytes,
                outcome,
            },
        );
        self.append_audit_event(builder).await;
    }

    pub(crate) async fn resolve_prompt_submit_composition(
        &self,
        session_id: &str,
        text: &str,
    ) -> Result<
        (
            String,
            Vec<crate::protocol::dto::Agent>,
            Vec<crate::protocol::dto::ProviderMessage>,
        ),
        PromptCompositionError,
    > {
        self.resolve_prompt_submit_composition_with_fallback(session_id, text, None)
            .await
    }

    async fn resolve_prompt_submit_composition_with_fallback(
        &self,
        session_id: &str,
        text: &str,
        retry_model: Option<&str>,
    ) -> Result<
        (
            String,
            Vec<crate::protocol::dto::Agent>,
            Vec<crate::protocol::dto::ProviderMessage>,
        ),
        PromptCompositionError,
    > {
        if text.trim().is_empty() {
            return Err(PromptCompositionError::new(
                "prompt_text_empty",
                "Prompt text must not be empty",
            ));
        }
        if text.chars().count() > Self::SESSION_PROMPT_MAX_TEXT_CHARS {
            return Err(PromptCompositionError::new(
                "prompt_text_too_long",
                format!(
                    "Prompt text exceeds {} characters",
                    Self::SESSION_PROMPT_MAX_TEXT_CHARS
                ),
            ));
        }
        let selected_model = match self.selection_service.as_ref() {
            Some(selection_service) => {
                let selection = selection_service.get(session_id).await.map_err(|error| {
                    PromptCompositionError::new(
                        "selection_lookup_failed",
                        format!("Session selection lookup failed: {error}"),
                    )
                })?;
                match crate::core::session_selection::durable_selected_runtime_model(&selection) {
                    Some(model) => Some(model),
                    None => match &selection {
                        crate::protocol::provider::SessionSelectionDto::LegacyUnresolved {
                            reason,
                            ..
                        } => {
                            return Err(PromptCompositionError::new(
                                "model_unresolved",
                                format!(
                                    "Session {session_id} carries a legacy model reference that cannot be resolved: {reason}"
                                ),
                            ));
                        }
                        _ => None,
                    },
                }
            }
            None => None,
        };
        let Some(model) = selected_model.or_else(|| retry_model.map(str::to_owned)) else {
            return Err(PromptCompositionError::new(
                "model_unselected",
                format!(
                    "No model selected for session {session_id}; choose one via SessionSelectionUpdate"
                ),
            ));
        };
        // Bind the session to learn its authoritative workspace root
        // for agent resolution. Unknown sessions fail here with
        // `session_unbound` before any composition occurs.
        let runtime = self
            .bind_runtime_for_session(session_id)
            .await
            .map_err(|error| {
                PromptCompositionError::new(
                    "session_unbound",
                    format!("session {session_id} has no resolvable workspace: {error}"),
                )
            })?;
        let config = super::load_config_or_default();
        let agents =
            crate::agent::resolve_agents_with_context(&config, runtime.local_workspace_root())
                .map_err(|error| {
                    PromptCompositionError::new(
                        "agents_unresolvable",
                        format!("Agent configuration cannot be resolved: {error}"),
                    )
                })?;
        if agents.is_empty() {
            return Err(PromptCompositionError::new(
                "agents_unresolvable",
                "No agents available from daemon configuration",
            ));
        }
        let agents = crate::protocol_conversions::agents_to_dtos(agents).map_err(|error| {
            PromptCompositionError::new(
                "agents_invalid",
                format!("Resolved agents cannot be submitted: {error}"),
            )
        })?;
        let messages = vec![crate::protocol::dto::ProviderMessage::User {
            content: vec![crate::protocol::dto::ContentPart::Text {
                text: text.to_owned(),
            }],
        }];
        Ok((model, agents, messages))
    }
}

fn promotion_error_response(code: &str, message: &str) -> CoreResponse {
    CoreResponse::Error {
        code: code.to_owned(),
        message: message.to_owned(),
    }
}

/// The three conditions a steering channel can present, as stable codes.
///
/// Shared by `TurnSteer` and the send-now path so the two cannot disagree
/// about what a full or closed channel means — both push into the same channel
/// on the same turn, and a divergence here would show as one user getting an
/// inexplicable refusal where the other gets a clear one.
fn steer_channel_code(error: &tokio::sync::mpsc::error::TrySendError<String>) -> &'static str {
    match error {
        tokio::sync::mpsc::error::TrySendError::Closed(_) => "steer_unavailable",
        tokio::sync::mpsc::error::TrySendError::Full(_) => "steer_queue_full",
    }
}

/// Reduce a controller refusal to its stable code.
///
/// A denial is a `CoreResponse::Error` already carrying the code a client
/// depends on. Send-now reports the code rather than the whole response so its
/// frontend owns the wording, and so it cannot inherit prose that interpolates
/// ids a queue box has no reason to parse. A denial of any other shape cannot
/// occur — the controller check returns exactly this — but it degrades to a
/// named refusal rather than to an empty string a client would present as a
/// blank reason.
fn controller_denial_code(denial: &CoreResponse) -> String {
    match denial {
        CoreResponse::Error { code, .. } => code.clone(),
        _ => "session_control_not_controller".to_owned(),
    }
}

fn promotion_record_to_dto(
    record: codegg_core::session::HumanShellPromotionRecord,
) -> crate::protocol::core::HumanShellPromotionDto {
    crate::protocol::core::HumanShellPromotionDto {
        id: record.id,
        source_id: record.source_id,
        session_id: record.session_id,
        projection: record.projection,
        projection_bytes: record.projection_bytes,
        status: record.status.as_str().to_owned(),
        created_at_ms: record.created_at_ms,
        expires_at_ms: record.expires_at_ms,
        consumed_turn_id: record.consumed_turn_id,
    }
}

/// Project one live queue entry.
///
/// **The status is the entry's own, not a constant.** This mapper used to hardcode
/// `"pending"` on the reasoning that every row in `list_live` was pending by
/// construction — true only while nothing set `delivering`. Once an entry
/// starts delivering it still appears in the projection (so a client can see an
/// entry it must not edit), and a hardcoded `pending` would tell the client it
/// may edit it.
pub(crate) fn user_prompt_queue_entry_to_dto(
    entry: codegg_core::session::user_prompt_queue::UserPromptQueueLiveEntry,
) -> crate::protocol::core::UserPromptQueueEntryDto {
    crate::protocol::core::UserPromptQueueEntryDto {
        id: entry.id,
        ordinal: entry.ordinal,
        text: entry.text,
        text_bytes: entry.text_bytes,
        status: entry.status.as_str().to_owned(),
        created_at_ms: entry.created_at_ms,
        expires_at_ms: entry.expires_at_ms,
        run_at_ms: entry.run_at_ms,
    }
}

#[cfg(test)]
mod tests {
    //! Turn-path provider resolution and durable-model validation.
    //!
    //! These are in-crate tests because both entry points
    //! (`classify_durable_model_selection`, `resolve_turn_provider`) are
    //! `pub` crate-module seams that a `tests/` integration binary cannot
    //! observe through the daemon's private plumbing.

    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use codegg_core::identity::{PrincipalId, ProviderConnectionId};
    use codegg_core::provider_connections::{
        Endpoint, NewProviderConnection, ProviderConnectionStore, ProviderKind, ProviderScope,
        SecretBindingLocator, SecretRef, TlsPolicy,
    };
    use codegg_core::session::{SessionStore, UpdateSession};
    use codegg_protocol::core::{CoreRequest, CoreResponse, RequestEnvelope};

    use super::turn_registry_locators;
    use crate::core::daemon::CoreDaemon;
    use crate::core::runtime_deps::CoreRuntimeDeps;
    use crate::core::session_selection::{
        classify_durable_model_selection, resolve_turn_provider, DurableModelSelection,
    };

    #[derive(Debug, Clone)]
    struct CapturedRemoteBinding {
        workspace_id: String,
        host: String,
        root: String,
        attachment_host: String,
        attachment_root: String,
        attachment_tools: usize,
    }

    #[derive(Debug, Clone)]
    struct CapturedTurn {
        model: String,
        workspace_id: String,
        target: codegg_core::workspace::WorkspaceTarget,
        workspace_root: std::path::PathBuf,
        working_directory: std::path::PathBuf,
        remote_working_directory: Option<String>,
        remote_binding: Option<CapturedRemoteBinding>,
        has_workspace_service_lease: bool,
        has_process_admission: bool,
        project_id: Option<String>,
    }

    /// Records that the turn actually reached the injected runtime, so a
    /// test can tell "accepted" from "rejected early" without a provider
    /// call ever leaving the process.
    struct RecordingTurnRuntime {
        called: AtomicBool,
        /// The selection the daemon
        /// resolved for the admitted turn.
        reasoning_override: std::sync::Mutex<Option<crate::protocol::core::ReasoningOverride>>,
        selected_model_info: std::sync::Mutex<Option<crate::provider::ModelInfo>>,
        captured: std::sync::Mutex<Option<CapturedTurn>>,
    }

    impl RecordingTurnRuntime {
        fn new() -> Self {
            Self {
                called: AtomicBool::new(false),
                reasoning_override: std::sync::Mutex::new(None),
                selected_model_info: std::sync::Mutex::new(None),
                captured: std::sync::Mutex::new(None),
            }
        }

        fn reasoning_override(&self) -> Option<crate::protocol::core::ReasoningOverride> {
            self.reasoning_override
                .lock()
                .expect("reasoning override lock")
                .clone()
        }

        fn selected_model_info(&self) -> Option<crate::provider::ModelInfo> {
            self.selected_model_info
                .lock()
                .expect("selected model info lock")
                .clone()
        }

        fn captured(&self) -> Option<CapturedTurn> {
            self.captured.lock().expect("captured turn lock").clone()
        }
    }

    #[async_trait::async_trait]
    impl crate::agent::turn_runtime::TurnRuntime for RecordingTurnRuntime {
        async fn run_turn(
            &self,
            input: crate::agent::turn_runtime::TurnRunInput,
        ) -> Result<crate::agent::turn_runtime::TurnRunOutput, crate::error::AppError> {
            self.called.store(true, Ordering::SeqCst);
            *self
                .reasoning_override
                .lock()
                .expect("reasoning override lock") = input.reasoning_override.clone();
            *self
                .selected_model_info
                .lock()
                .expect("selected model info lock") = input.selected_model_info.clone();
            *self.captured.lock().expect("captured turn lock") = Some(CapturedTurn {
                model: input.model.clone(),
                workspace_id: input.execution.workspace_id.as_str().to_owned(),
                target: input.execution.target.clone(),
                workspace_root: input.execution.workspace_root.clone(),
                working_directory: input.execution.working_directory.clone(),
                remote_working_directory: input
                    .execution
                    .remote_working_directory
                    .as_ref()
                    .map(|root| root.as_str().to_owned()),
                remote_binding: input.remote_execution.as_ref().map(|binding| {
                    CapturedRemoteBinding {
                        workspace_id: binding.workspace_id.as_str().to_owned(),
                        host: binding.host.as_str().to_owned(),
                        root: binding.root.as_str().to_owned(),
                        attachment_host: binding.attachment.host_id.clone(),
                        attachment_root: binding.attachment.canonical_root.as_str().to_owned(),
                        attachment_tools: binding.attachment.tools.len(),
                    }
                }),
                has_workspace_service_lease: input.workspace_service_lease.is_some(),
                has_process_admission: input.process_admission.is_some(),
                project_id: input.project_id.as_ref().map(|id| id.as_str().to_owned()),
            });
            let (cancel_tx, _cancel_rx) = tokio::sync::watch::channel(false);
            let (steer_tx, _steer_rx) = tokio::sync::mpsc::channel(32);
            Ok(crate::agent::turn_runtime::TurnRunOutput {
                cancel_tx,
                steer_tx,
            })
        }
    }

    async fn pool() -> sqlx::SqlitePool {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let url = format!(
            "file:turns_test_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let opts = SqliteConnectOptions::from_str(&url)
            .expect("valid sqlite options")
            .create_if_missing(true)
            .busy_timeout(std::time::Duration::from_secs(5))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .expect("connect in-memory sqlite");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate");
        pool
    }

    async fn daemon(pool: sqlx::SqlitePool) -> (CoreDaemon, Arc<RecordingTurnRuntime>) {
        let runtime = Arc::new(RecordingTurnRuntime::new());
        let deps = CoreRuntimeDeps::new(Some(pool), None, None)
            .with_turn_runtime(
                Arc::clone(&runtime) as Arc<dyn crate::agent::turn_runtime::TurnRuntime>
            );
        let daemon = CoreDaemon::with_deps(deps);
        daemon.hydrate_workspace_registry().await.expect("hydrate");
        (daemon, runtime)
    }

    async fn create_session(daemon: &CoreDaemon) -> String {
        let workspace_dir = tempfile::tempdir().expect("workspace temp dir");
        // Keep the temp dir alive for the lifetime of the session row.
        let path = workspace_dir.path().to_path_buf();
        std::mem::forget(workspace_dir);
        let session_id = create_session_at(daemon, &path).await;
        let workspace = session_workspace(daemon, &session_id).await;
        record_trust(
            daemon,
            &workspace.canonical_root,
            codegg_core::AgentTrustState::Allowed,
            None,
        )
        .await;
        session_id
    }

    /// Create a session bound to `root`, which the caller keeps alive.
    async fn create_session_at(daemon: &CoreDaemon, root: &std::path::Path) -> String {
        let workspace = daemon
            .workspaces
            .get_or_register(root)
            .await
            .expect("register workspace");
        let project = codegg_core::project_catalog::ProjectCatalog::new(
            daemon.pool.clone().expect("daemon pool"),
        )
        .register_local_project(
            codegg_core::project_catalog::RegisterLocalProject {
                display_name: "Turns test project".to_string(),
                description: None,
                tags: Vec::new(),
                primary_repository_id: None,
            },
            &workspace.id,
            "turns-test",
        )
        .await
        .expect("register project");
        let request = crate::core::new_request(
            "req-create".into(),
            CoreRequest::SessionCreate {
                directory: root.to_string_lossy().into_owned(),
                title: None,
                project_id: Some(project.project_id.as_str().to_string()),
                workspace_id: Some(workspace.id.as_str().to_string()),
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        match daemon
            .handle_request(request)
            .await
            .expect("session create")
        {
            CoreResponse::Session { session } => session.id,
            other => panic!("expected Session, got {other:?}"),
        }
    }

    async fn session_workspace(
        daemon: &CoreDaemon,
        session_id: &str,
    ) -> Arc<codegg_core::workspace::WorkspaceRecord> {
        let session = SessionStore::new(daemon.pool.clone().expect("daemon pool"))
            .get(session_id)
            .await
            .expect("session row")
            .expect("session row");
        let workspace_id = codegg_core::workspace::WorkspaceId::parse(
            session.workspace_id.expect("session workspace").as_str(),
        )
        .expect("workspace id");
        daemon
            .workspaces
            .resolve(&workspace_id)
            .await
            .expect("workspace record")
    }

    async fn record_trust(
        daemon: &CoreDaemon,
        canonical_root: &std::path::Path,
        state: codegg_core::AgentTrustState,
        git_common_dir: Option<&std::path::Path>,
    ) {
        let common = git_common_dir.map(|path| path.to_string_lossy().into_owned());
        codegg_core::ProjectAgentTrustStore::new(daemon.pool.clone().expect("daemon pool"))
            .record(&canonical_root.to_string_lossy(), common.as_deref(), state)
            .await
            .expect("record the trust decision");
    }

    async fn record_session_trust(
        daemon: &CoreDaemon,
        session_id: &str,
        state: codegg_core::AgentTrustState,
    ) {
        let workspace = session_workspace(daemon, session_id).await;
        record_trust(daemon, &workspace.canonical_root, state, None).await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_blocked_directory_refuses_the_ordinary_turn_before_the_agent_run() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        record_session_trust(&daemon, &session_id, codegg_core::AgentTrustState::Denied).await;
        let directory = session_workspace(&daemon, &session_id)
            .await
            .canonical_root
            .to_string_lossy()
            .into_owned();
        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        let (code, message) = match response {
            CoreResponse::Error { code, message } => (code, message),
            other => panic!("expected the typed refusal, got {other:?}"),
        };
        assert_eq!(code, "agent_trust_denied");
        assert!(
            message.contains(&directory),
            "the refusal must name the directory: {message}"
        );
        assert!(
            message.contains("agents are not permitted"),
            "the refusal must say what it withholds: {message}"
        );
        assert!(
            !runtime.called.load(Ordering::SeqCst),
            "no agent run may start in a blocked directory"
        );
        let bound = daemon.sessions.get(&session_id).expect("the bound runtime");
        assert!(
            bound.active_turn.read().await.is_none(),
            "a refused turn must not claim the session"
        );
        assert_eq!(
            *bound.status.read().await,
            crate::core::session_runtime::RuntimeSessionStatus::Idle,
            "a refused turn must leave the session idle"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_unanswered_directory_refuses_the_ordinary_turn() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        record_session_trust(
            &daemon,
            &session_id,
            codegg_core::AgentTrustState::Unanswered,
        )
        .await;
        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        match response {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "agent_trust_unanswered");
                assert!(
                    message.contains("no trust decision"),
                    "the refusal must say why it refuses: {message}"
                );
            }
            other => panic!("expected the typed refusal, got {other:?}"),
        }
        assert!(
            !runtime.called.load(Ordering::SeqCst),
            "an unanswered directory runs no agent"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_stored_grant_alone_decides_whether_the_turn_runs() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        record_session_trust(&daemon, &session_id, codegg_core::AgentTrustState::Denied).await;
        let refused = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            matches!(&refused, CoreResponse::Error { code, .. } if code == "agent_trust_denied"),
            "a blocked directory must refuse, got {refused:?}"
        );
        assert!(!runtime.called.load(Ordering::SeqCst));
        record_session_trust(&daemon, &session_id, codegg_core::AgentTrustState::Allowed).await;
        let admitted = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(admitted, CoreResponse::Error { .. }),
            "the same session must run once its directory is allowed, got {admitted:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the admitted turn reaches the runtime"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_blocked_directory_refuses_a_session_prompt_submit() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        record_session_trust(&daemon, &session_id, codegg_core::AgentTrustState::Denied).await;
        let response = daemon
            .handle_request(crate::core::new_request(
                "req-session-prompt".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id: session_id.clone(),
                    text: "hello".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .expect("session prompt submit");
        match response {
            CoreResponse::Error { code, .. } => assert_eq!(code, "agent_trust_denied"),
            other => panic!("expected the typed refusal, got {other:?}"),
        }
        assert!(
            !runtime.called.load(Ordering::SeqCst),
            "the prompt must never reach the runtime"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_blocked_directory_refuses_before_every_other_admission_check() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        record_session_trust(&daemon, &session_id, codegg_core::AgentTrustState::Denied).await;
        // The label is not in the enumerated vocabulary, so the reasoning check
        // would refuse this turn on its own. Trust is the *first* decision, so
        // the block has to answer first: a gate placed behind any other
        // precondition reports that precondition and silently admits the
        // directory it was supposed to refuse.
        let response = daemon
            .handle_request(turn_request_with_reasoning(
                &session_id,
                "minimax/minimax-m3",
                Some(crate::protocol::core::ReasoningOverride::Effort {
                    level: "not-an-enumerated-level".into(),
                }),
            ))
            .await
            .expect("turn submit");
        match response {
            CoreResponse::Error { code, .. } => assert_eq!(
                code, "agent_trust_denied",
                "the trust decision must precede the reasoning vocabulary check"
            ),
            other => panic!("expected the typed refusal, got {other:?}"),
        }
        assert!(
            !runtime.called.load(Ordering::SeqCst),
            "a refused turn never reaches the runtime"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_linked_worktree_inherits_the_allowed_launch_directory() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        let repository = session_workspace(&daemon, &session_id)
            .await
            .canonical_root
            .clone();
        let common = repository.join(".git");
        let worktree_meta = common.join("worktrees").join("feature");
        std::fs::create_dir_all(&worktree_meta).expect("worktree metadata");
        std::fs::write(worktree_meta.join("commondir"), "../..\n").expect("commondir");
        let allowed = daemon
            .handle_request(crate::core::new_request(
                "req-allow".into(),
                CoreRequest::ProjectAgentTrustRecord {
                    workspace_id: session_workspace(&daemon, &session_id)
                        .await
                        .id
                        .as_str()
                        .to_owned(),
                    allowed: true,
                },
            ))
            .await
            .expect("record agent trust");
        assert!(
            matches!(
                allowed,
                CoreResponse::ProjectAgentTrust {
                    state: crate::protocol::core::ProjectAgentTrustState::Allowed
                }
            ),
            "the launch directory must be allowed, got {allowed:?}"
        );
        let worktree = repository.join("feature");
        std::fs::create_dir_all(&worktree).expect("worktree dir");
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", worktree_meta.display()),
        )
        .expect("gitdir pointer");
        let worktree_session = create_session_at(&daemon, &worktree).await;
        let response = daemon
            .handle_request(turn_request(&worktree_session, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "an allowed repository's worktree must run, got {response:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the inherited grant admits the turn"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_blocked_directory_leaves_the_project_surfaces_working() {
        let (_env, daemon, _runtime, _pool, session_id) = daemon_with_selected_model().await;
        record_session_trust(&daemon, &session_id, codegg_core::AgentTrustState::Denied).await;
        let projects = daemon
            .handle_request(crate::core::new_request(
                "req-projects".into(),
                CoreRequest::ProjectList {
                    include_archived: false,
                    limit: 10,
                },
            ))
            .await
            .expect("project list");
        assert!(
            !matches!(projects, CoreResponse::Error { .. }),
            "the project list must not depend on the grant, got {projects:?}"
        );
        let trust = daemon
            .handle_request(crate::core::new_request(
                "req-trust".into(),
                CoreRequest::ProjectAgentTrustRead {
                    workspace_id: session_workspace(&daemon, &session_id)
                        .await
                        .id
                        .as_str()
                        .to_owned(),
                },
            ))
            .await
            .expect("trust read");
        assert!(
            matches!(
                trust,
                CoreResponse::ProjectAgentTrust {
                    state: crate::protocol::core::ProjectAgentTrustState::Denied
                }
            ),
            "the box must keep its recorded answer, got {trust:?}"
        );
    }

    async fn seed_connection(pool: &sqlx::SqlitePool, kind: ProviderKind) -> ProviderConnectionId {
        let store = ProviderConnectionStore::new(pool.clone());
        let secret_ref = SecretRef::new();
        let account = secret_ref.as_str().to_string();
        store
            .create(NewProviderConnection {
                provider_kind: kind,
                display_name: "Turns test connection".to_string(),
                endpoint: Endpoint::new("https://example.test/v1", TlsPolicy::Required)
                    .expect("endpoint"),
                tls_policy: TlsPolicy::Required,
                scope: ProviderScope::personal(
                    PrincipalId::parse("turns-user").expect("principal"),
                ),
                secret_binding: Some(
                    SecretBindingLocator::new(secret_ref, "turns-test", &account)
                        .expect("secret binding"),
                ),
            })
            .await
            .expect("create connection")
            .id
    }

    /// Persist the bounded catalog rows a successful probe would write, at
    /// the connection's current revision.
    async fn seed_catalog(
        pool: &sqlx::SqlitePool,
        connection_id: &ProviderConnectionId,
        models: &[&str],
    ) {
        for model_id in models {
            sqlx::query(
                "INSERT INTO provider_connection_models \
                 (connection_id, revision, model_id, model_name, context_window, \
                  max_output_tokens, supports_tools, supports_vision) \
                 VALUES (?, 1, ?, ?, 128000, 16384, 1, 1)",
            )
            .bind(connection_id.as_str())
            .bind(model_id)
            .bind(*model_id)
            .execute(pool)
            .await
            .expect("seed model row");
        }
    }

    /// Write a durable selection straight onto the session row. This is how
    /// a *stale* selection — one whose model left the catalog — exists in
    /// production: `update_selection` refuses to write one.
    async fn write_durable_selection(
        pool: &sqlx::SqlitePool,
        session_id: &str,
        connection_id: &ProviderConnectionId,
        revision: u64,
        model_id: &str,
    ) {
        SessionStore::new(pool.clone())
            .update(
                session_id,
                UpdateSession {
                    provider_connection_id: Some(Some(connection_id.as_str().to_string())),
                    provider_connection_revision: Some(Some(revision)),
                    model_catalog_revision: Some(Some("cat-1".to_string())),
                    selected_model_id: Some(Some(model_id.to_string())),
                    ..UpdateSession::default()
                },
            )
            .await
            .expect("write durable selection");
    }

    fn turn_request(session_id: &str, model: &str) -> RequestEnvelope<CoreRequest> {
        turn_request_with_reasoning(session_id, model, None)
    }

    /// A turn request that carries an explicit reasoning selection.
    fn turn_request_with_reasoning(
        session_id: &str,
        model: &str,
        reasoning: Option<crate::protocol::core::ReasoningOverride>,
    ) -> RequestEnvelope<CoreRequest> {
        let agent = crate::agent::Agent {
            git_read_only: false,
            name: "test".into(),
            description: "test agent".into(),
            ..Default::default()
        };
        crate::core::new_request(
            "req-submit".into(),
            CoreRequest::TurnSubmit {
                session_id: session_id.to_string(),
                text: "hello".into(),
                plan_mode: false,
                human_shell_promotion_ids: vec![],
                model: model.to_string(),
                agents: vec![crate::protocol_conversions::agent_to_dto(agent).expect("agent dto")],
                current_agent_idx: 0,
                messages: vec![],
                reasoning,
            },
        )
    }

    fn error_of(response: &CoreResponse) -> (&str, &str) {
        match response {
            CoreResponse::Error { code, message } => (code.as_str(), message.as_str()),
            other => panic!("expected CoreResponse::Error, got {other:?}"),
        }
    }

    /// Persist the daemon-owned reasoning selection for `principal_id`.
    async fn persist_reasoning_selection(pool: &sqlx::SqlitePool, principal_id: &str, label: &str) {
        let store = codegg_core::approval::RuntimePreferenceStore::new(pool.clone());
        store
            .set_reasoning_selection(
                principal_id,
                Some(&crate::protocol::core::ReasoningOverride::Effort {
                    level: label.to_string(),
                }),
                None,
            )
            .await
            .expect("persist reasoning selection");
    }

    /// Hold the process-global environment lock and make the `minimax`
    /// provider registrable for the duration of one test.
    ///
    /// The reasoning tests need a provider whose model family ships a
    /// reasoning capability baseline, because the admission policy is
    /// fail-closed: a family with no baseline leaves every dimension
    /// `unknown`, and an unknown dimension is refused. `minimax` is the
    /// shipped baseline that publishes an effort ladder.
    ///
    /// Environment mutation is process-global, so the lock serializes it
    /// against every other test that touches the same variable.
    struct MiniMaxEnv {
        _guard: std::sync::MutexGuard<'static, ()>,
        previous: Option<String>,
        previous_config: Option<String>,
        previous_extra: Vec<(String, Option<String>)>,
        _config_dir: Option<tempfile::TempDir>,
    }

    impl MiniMaxEnv {
        fn acquire() -> Self {
            let guard = crate::auth::test_support::lock_env();
            let previous = std::env::var("MINIMAX_API_KEY").ok();
            std::env::set_var("MINIMAX_API_KEY", "test-key-not-used");
            Self {
                _guard: guard,
                previous,
                previous_config: std::env::var("CODEGG_TUI_CONFIG").ok(),
                previous_extra: Vec::new(),
                _config_dir: None,
            }
        }

        fn set_provider_key(&mut self, name: &str, value: &str) {
            let previous = std::env::var(name).ok();
            std::env::set_var(name, value);
            self.previous_extra.push((name.to_owned(), previous));
        }

        /// Install a temporary configuration file for the duration of the
        /// test.
        fn install_config(&mut self, contents: &str) {
            let dir = tempfile::tempdir().expect("config temp dir");
            let path = dir.path().join("codegg.json");
            std::fs::write(&path, contents).expect("write config");
            std::env::set_var("CODEGG_TUI_CONFIG", &path);
            self._config_dir = Some(dir);
        }
    }

    impl Drop for MiniMaxEnv {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => std::env::set_var("MINIMAX_API_KEY", value),
                None => std::env::remove_var("MINIMAX_API_KEY"),
            }
            match self.previous_config.take() {
                Some(value) => std::env::set_var("CODEGG_TUI_CONFIG", value),
                None => std::env::remove_var("CODEGG_TUI_CONFIG"),
            }
            for (name, previous) in self.previous_extra.drain(..).rev() {
                match previous {
                    Some(value) => std::env::set_var(&name, value),
                    None => std::env::remove_var(&name),
                }
            }
        }
    }

    /// A daemon whose session already carries a durable model selection, so
    /// the turn-admission path can resolve a provider. Returns the daemon,
    /// the recording runtime, and the session id.
    async fn daemon_with_selected_model() -> (
        MiniMaxEnv,
        CoreDaemon,
        Arc<RecordingTurnRuntime>,
        sqlx::SqlitePool,
        String,
    ) {
        let env = MiniMaxEnv::acquire();
        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;
        let connection_id =
            seed_connection(&pool, ProviderKind::Other("minimax".to_string())).await;
        seed_catalog(&pool, &connection_id, &["minimax-m3"]).await;
        let connection = ProviderConnectionStore::new(pool.clone())
            .get(&connection_id)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &connection_id,
            connection.revision,
            "minimax-m3",
        )
        .await;
        (env, daemon, runtime, pool, session_id)
    }

    /// The persisted, principal-scoped
    /// selection reaches a turn that carries no explicit override.
    #[tokio::test(flavor = "current_thread")]
    async fn the_persisted_selection_reaches_a_direct_turn_submit() {
        let (_env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        persist_reasoning_selection(&pool, "local-owner", "xhigh").await;
        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "the turn must be admitted, got {response:?}"
        );
        assert_eq!(
            runtime.reasoning_override(),
            Some(crate::protocol::core::ReasoningOverride::Effort {
                level: "xhigh".to_string()
            }),
            "the daemon-owned selection must reach the turn verbatim"
        );
        assert!(
            runtime
                .selected_model_info()
                .expect("durable model selection reaches the turn")
                .supports_vision,
            "the selected model's positive vision fact must reach the turn"
        );
    }

    /// The same selection reaches a
    /// **session-prompt submit**, the first of the three paths that used to
    /// drop it on the floor.
    #[tokio::test(flavor = "current_thread")]
    async fn the_persisted_selection_reaches_a_session_prompt_submit() {
        let (_env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        persist_reasoning_selection(&pool, "local-owner", "max").await;
        let response = daemon
            .handle_request(crate::core::new_request(
                "req-session-prompt".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id: session_id.clone(),
                    text: "hello".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .expect("session prompt submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "the prompt must be admitted, got {response:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the turn must have reached the runtime"
        );
        assert_eq!(
            runtime.reasoning_override(),
            Some(crate::protocol::core::ReasoningOverride::Effort {
                level: "max".to_string()
            }),
            "a session-prompt submit must apply the daemon-owned selection"
        );
    }

    /// An explicit per-turn override wins
    /// over the persisted principal preference.
    #[tokio::test(flavor = "current_thread")]
    async fn an_explicit_turn_override_beats_the_persisted_selection() {
        let (_env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        persist_reasoning_selection(&pool, "local-owner", "max").await;
        let request = crate::core::new_request(
            "req-submit-explicit".into(),
            CoreRequest::TurnSubmit {
                session_id: session_id.clone(),
                text: "hello".into(),
                plan_mode: false,
                human_shell_promotion_ids: vec![],
                model: "minimax/minimax-m3".to_string(),
                agents: vec![
                    crate::protocol_conversions::agent_to_dto(crate::agent::Agent {
                        git_read_only: false,
                        name: "test".into(),
                        description: "test agent".into(),
                        ..Default::default()
                    })
                    .expect("agent dto"),
                ],
                current_agent_idx: 0,
                messages: vec![],
                reasoning: Some(crate::protocol::core::ReasoningOverride::Effort {
                    level: "low".to_string(),
                }),
            },
        );
        let response = daemon.handle_request(request).await.expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "the turn must be admitted, got {response:?}"
        );
        assert_eq!(
            runtime.reasoning_override(),
            Some(crate::protocol::core::ReasoningOverride::Effort {
                level: "low".to_string()
            }),
            "the explicit override must win over the persisted preference"
        );
    }

    /// With no persisted selection the turn
    /// inherits the agent / model-profile default (no override at all).
    #[tokio::test(flavor = "current_thread")]
    async fn no_persisted_selection_means_no_override() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "the turn must be admitted, got {response:?}"
        );
        assert_eq!(
            runtime.reasoning_override(),
            None,
            "no persisted selection means the agent / model-profile default stands"
        );
    }

    /// The selection is principal-scoped, so
    /// another principal's preference never leaks into this turn.
    #[tokio::test(flavor = "current_thread")]
    async fn the_selection_is_principal_scoped() {
        let (_env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        persist_reasoning_selection(&pool, "some-other-principal", "xhigh").await;
        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "the turn must be admitted, got {response:?}"
        );
        assert_eq!(
            runtime.reasoning_override(),
            None,
            "another principal's selection must not apply"
        );
    }

    /// A daemon that has not advertised the
    /// open vocabulary refuses a non-enumerated label with a typed error
    /// instead of failing the daemon or mis-decoding the label.
    #[tokio::test(flavor = "current_thread")]
    async fn a_daemon_without_the_open_vocabulary_refuses_a_non_enumerated_label() {
        let (_env, daemon, _runtime, _pool, session_id) = daemon_with_selected_model().await;
        let mut daemon = daemon;
        daemon.reasoning_capabilities.open_label_vocabulary = false;
        let request = crate::core::new_request(
            "req-submit-open-label".into(),
            CoreRequest::TurnSubmit {
                session_id: session_id.clone(),
                text: "hello".into(),
                plan_mode: false,
                human_shell_promotion_ids: vec![],
                model: "minimax/minimax-m3".to_string(),
                agents: vec![
                    crate::protocol_conversions::agent_to_dto(crate::agent::Agent {
                        git_read_only: false,
                        name: "test".into(),
                        description: "test agent".into(),
                        ..Default::default()
                    })
                    .expect("agent dto"),
                ],
                current_agent_idx: 0,
                messages: vec![],
                reasoning: Some(crate::protocol::core::ReasoningOverride::Effort {
                    level: "xhigh".to_string(),
                }),
            },
        );
        let response = daemon.handle_request(request).await.expect("turn submit");
        let (code, message) = error_of(&response);
        assert_eq!(code, "reasoning_vocabulary_unsupported");
        assert!(
            message.contains("xhigh"),
            "the refusal must name the refused label, got {message}"
        );
    }

    /// The daemon advertises the open
    /// vocabulary, and a known label is accepted by any daemon.
    #[tokio::test(flavor = "current_thread")]
    async fn the_daemon_advertises_the_open_vocabulary() {
        let pool = pool().await;
        let (daemon, _runtime) = daemon(pool).await;
        let capabilities = daemon.reasoning_capabilities();
        assert!(
            capabilities.accepts_open_label(),
            "this build advertises the open, provider-scoped vocabulary"
        );
        assert_eq!(
            capabilities.known_labels,
            vec!["minimal", "low", "medium", "high"],
            "the advertised known labels are the fallback ladder"
        );
        assert_eq!(capabilities.max_label_bytes, 64);
    }

    /// Corrective: a label the model does not accept is **dropped**, not a
    /// refusal.
    ///
    /// `minimax/minimax-m3` publishes a closed ladder (`low`, `medium`,
    /// `high`, `xhigh`, `max`), so `turbo` is outside it. The shipped
    /// policy drops the selection, records the drop, and dispatches the
    /// turn: a preference about *how* to think must not decide whether a
    /// model call can happen.
    #[tokio::test(flavor = "current_thread")]
    async fn an_unaccepted_reasoning_label_is_dropped_and_the_turn_still_dispatches() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        let mut events = daemon.event_log.subscribe();
        let response = daemon
            .handle_request(turn_request_with_reasoning(
                &session_id,
                "minimax/minimax-m3",
                Some(crate::protocol::core::ReasoningOverride::Effort {
                    level: "turbo".to_string(),
                }),
            ))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "an unaccepted label must not refuse the turn, got {response:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the turn must dispatch without the dropped selection"
        );
        assert_eq!(
            runtime.reasoning_override(),
            None,
            "the unaccepted label must not reach the request"
        );
        let mut notice = None;
        while let Ok(envelope) = events.try_recv() {
            if let crate::protocol::core::CoreEvent::Error { code, message } = &envelope.payload {
                if code == "reasoning_capability_notice" {
                    notice = Some(message.clone());
                    break;
                }
            }
        }
        let notice = notice.expect("the dropped label must be recorded as a notice");
        assert!(
            notice.contains("effort"),
            "the notice must name what was dropped, got {notice}"
        );
    }

    /// Corrective: an explicit disable on a model that always reasons is
    /// **dropped**, not refused.
    ///
    /// The MiniMax baseline declares `disable_status = "unsupported"` and
    /// `always_reasons = true`, so the disable cannot be expressed. The
    /// turn runs on the model's own default and the drop is recorded. A
    /// persisted `Off` is the most common selection there is, and it used
    /// to refuse every MiniMax turn.
    #[tokio::test(flavor = "current_thread")]
    async fn an_explicit_disable_on_an_always_reasons_model_is_dropped_and_runs() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        let mut events = daemon.event_log.subscribe();
        let response = daemon
            .handle_request(turn_request_with_reasoning(
                &session_id,
                "minimax/minimax-m3",
                Some(crate::protocol::core::ReasoningOverride::Off),
            ))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "an inexpressible disable must not refuse the turn, got {response:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the turn must dispatch without the dropped disable"
        );
        assert_eq!(
            runtime.reasoning_override(),
            None,
            "a dropped disable must not reach the request"
        );
        let mut notice = None;
        while let Ok(envelope) = events.try_recv() {
            if let crate::protocol::core::CoreEvent::Error { code, message } = &envelope.payload {
                if code == "reasoning_capability_notice" {
                    notice = Some(message.clone());
                    break;
                }
            }
        }
        let notice = notice.expect("a dropped disable must be recorded as a notice");
        assert!(
            notice.contains("disable"),
            "the notice must name what was dropped, got {notice}"
        );
    }

    /// A selection the model accepts
    /// proceeds and reaches the request **unchanged**.
    #[tokio::test(flavor = "current_thread")]
    async fn a_supported_reasoning_selection_reaches_the_turn_unchanged() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        let response = daemon
            .handle_request(turn_request_with_reasoning(
                &session_id,
                "minimax/minimax-m3",
                Some(crate::protocol::core::ReasoningOverride::Effort {
                    level: "xhigh".to_string(),
                }),
            ))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "the turn must be admitted, got {response:?}"
        );
        assert_eq!(
            runtime.reasoning_override(),
            Some(crate::protocol::core::ReasoningOverride::Effort {
                level: "xhigh".to_string()
            }),
            "a supported selection must reach the request unchanged"
        );
    }

    /// Corrective: a family with no capability baseline declares no
    /// record, so every dimension is `Unknown` — and an **effort** choice
    /// is dropped while the turn still dispatches.
    ///
    /// `opencode_go` ships no model adapter, so it resolves to the generic
    /// adapter, which declares no reasoning capability record. An effort
    /// *label* is not a preference a provider can honour when no axis is
    /// declared: the accepted set is CodeGG's own record, and there is
    /// none, so the label is dropped with a notice.
    #[tokio::test(flavor = "current_thread")]
    async fn an_effort_on_an_unknown_dimension_is_dropped_and_the_turn_still_dispatches() {
        let (mut env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        env.set_provider_key("GENERALCOMPUTE_API_KEY", "test-key-not-used");
        // The provider needs a live connection, a catalog entry and a
        // credential, so the turn reaches provider resolution.
        let connection_id =
            seed_connection(&pool, ProviderKind::Other("generalcompute".to_string())).await;
        seed_catalog(
            &pool,
            &connection_id,
            &["a-model-without-a-capability-baseline"],
        )
        .await;
        let response = daemon
            .handle_request(turn_request_with_reasoning(
                &session_id,
                "generalcompute/a-model-without-a-capability-baseline",
                Some(crate::protocol::core::ReasoningOverride::Effort {
                    level: "high".to_string(),
                }),
            ))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "an unknown capability must not refuse the turn, got {response:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the turn must dispatch without the dropped selection"
        );
        assert_eq!(
            runtime.reasoning_override(),
            None,
            "an undeclared effort axis must not carry an invented label to the provider"
        );
    }

    /// The other half of an unknown dimension: a **budget** is forwarded.
    #[tokio::test(flavor = "current_thread")]
    async fn a_budget_on_an_unknown_dimension_is_forwarded_unchanged() {
        let (mut env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        env.set_provider_key("GENERALCOMPUTE_API_KEY", "test-key-not-used");
        let connection_id =
            seed_connection(&pool, ProviderKind::Other("generalcompute".to_string())).await;
        seed_catalog(
            &pool,
            &connection_id,
            &["a-model-without-a-capability-baseline"],
        )
        .await;
        let response = daemon
            .handle_request(turn_request_with_reasoning(
                &session_id,
                "generalcompute/a-model-without-a-capability-baseline",
                Some(crate::protocol::core::ReasoningOverride::Budget { tokens: 2048 }),
            ))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "an unknown capability must not refuse the turn, got {response:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the turn must dispatch with the forwarded selection"
        );
        assert_eq!(
            runtime.reasoning_override(),
            Some(crate::protocol::core::ReasoningOverride::Budget { tokens: 2048 }),
            "an unknown dimension must forward a budget unchanged"
        );
    }

    /// A turn with **no** reasoning
    /// selection is never gated by the capability check — the check exists
    /// to refuse a selection the model does not accept, not to gate
    /// ordinary turns.
    ///
    /// The model here is the MiniMax family, whose baseline is deliberately
    /// restrictive: it always reasons and refuses an explicit disable. A
    /// plain turn still runs, because a turn that asks for nothing must not
    /// be refused for what it did not ask for.
    #[tokio::test(flavor = "current_thread")]
    async fn a_turn_without_a_reasoning_selection_is_not_gated() {
        let (_env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "a turn without a selection must not be refused, got {response:?}"
        );
        assert!(runtime.called.load(Ordering::SeqCst));
    }

    /// A dimension the capability says is
    /// only partly supported is **dropped**, and the drop is recorded as a
    /// notice that names what was dropped. A silently dropped dimension is
    /// the defect this workstream exists to remove.
    #[tokio::test(flavor = "current_thread")]
    async fn a_dropped_reasoning_dimension_is_recorded_as_a_notice() {
        let (mut env, daemon, runtime, _pool, session_id) = daemon_with_selected_model().await;
        // The operator's override narrows the shipped MiniMax baseline to
        // a `mixed` effort dimension, which the shipped policy drops with
        // a notice rather than refusing.
        env.install_config(
            r#"{"model_profile":{"minimax/minimax-m3":{"reasoning_capability":{"effort_status":"mixed"}}}}"#,
        );
        let mut events = daemon.event_log.subscribe();
        let response = daemon
            .handle_request(turn_request_with_reasoning(
                &session_id,
                "minimax/minimax-m3",
                Some(crate::protocol::core::ReasoningOverride::Effort {
                    level: "xhigh".to_string(),
                }),
            ))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "a dropped dimension must not refuse the turn, got {response:?}"
        );
        assert_eq!(
            runtime.reasoning_override(),
            None,
            "the dropped dimension must not reach the request"
        );
        let mut notice = None;
        while let Ok(envelope) = events.try_recv() {
            if let crate::protocol::core::CoreEvent::Error { code, message } = &envelope.payload {
                if code == "reasoning_capability_notice" {
                    notice = Some(message.clone());
                    break;
                }
            }
        }
        let notice = notice.expect("a dropped dimension must be recorded as a notice");
        assert!(
            notice.contains("effort"),
            "the notice must name what was dropped, got {notice}"
        );
    }

    /// A persisted reasoning selection that **cannot be read** is reported,
    /// not silently dropped.
    ///
    /// A store that cannot be read is not authority, so the turn continues on
    /// the agent / model-profile default. But the person who chose a label
    /// would otherwise get a different model behaviour with no indication that
    /// their stored choice was gone. The loss is published as a typed notice
    /// on the session's event channel.
    ///
    /// The code is its own: a frontend has to tell this apart from
    /// `reasoning_capability_notice` (a drop), `reasoning_capability_unsupported`
    /// (a refusal), and `reasoning_vocabulary_unsupported` (a vocabulary refusal).
    #[tokio::test(flavor = "current_thread")]
    async fn an_unreadable_reasoning_selection_is_reported_as_a_notice() {
        let (_env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        // The preference store's table is gone, so the read fails with a
        // storage error instead of returning "no preference".
        sqlx::query("DROP TABLE runtime_preferences")
            .execute(&pool)
            .await
            .expect("drop the preference table");
        let mut events = daemon.event_log.subscribe();
        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "an unreadable store must not refuse the turn, got {response:?}"
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "an unreadable store must not stop the turn"
        );
        let mut notice = None;
        while let Ok(envelope) = events.try_recv() {
            if let crate::protocol::core::CoreEvent::Error { code, message } = &envelope.payload {
                if code == "reasoning_selection_unreadable" {
                    notice = Some(message.clone());
                    break;
                }
            }
        }
        let notice = notice.expect("an unreadable selection must be reported as a notice");
        assert!(
            notice.contains("the stored reasoning selection could not be read"),
            "the notice must say what was lost, got {notice}"
        );
        assert!(
            notice.contains("the agent default applies"),
            "the notice must say what applies instead, got {notice}"
        );
        assert!(
            notice.contains("runtime_preferences"),
            "the notice must carry the underlying error text, got {notice}"
        );
    }

    /// The capability check is read-only.
    ///
    /// It resolves the profile and judges the selection; it never mutates
    /// the adapter baseline, the configuration, or the in-flight turn.
    #[tokio::test(flavor = "current_thread")]
    async fn the_capability_check_does_not_mutate_the_profile_or_the_config() {
        let (_env, daemon, _runtime, _pool, _session_id) = daemon_with_selected_model().await;
        let config = crate::config::schema::Config::default();
        let model = "minimax/minimax-m3";
        let before = codegg_core::model_profile::ModelProfileResolver::new(&config)
            .resolve(model)
            .reasoning_capability
            .clone();
        let selection = crate::protocol::core::ReasoningOverride::Effort {
            level: "xhigh".to_string(),
        };
        let first = daemon
            .admit_reasoning_capability(&config, model, Some(&selection))
            .expect("the selection is supported");
        let second = daemon
            .admit_reasoning_capability(&config, model, Some(&selection))
            .expect("the selection is supported");
        assert_eq!(
            first.selection, second.selection,
            "the check must be deterministic"
        );
        assert_eq!(first.selection, Some(selection.clone()));
        let after = codegg_core::model_profile::ModelProfileResolver::new(&config)
            .resolve(model)
            .reasoning_capability
            .clone();
        assert_eq!(
            before, after,
            "the check must not mutate the resolved profile"
        );
        assert_eq!(
            config.model_profile, None,
            "the check must not mutate the configuration"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn openscale_max_reasoning_is_admitted_without_a_notice() {
        let (_env, daemon, _runtime, _pool, _session_id) = daemon_with_selected_model().await;
        let config = crate::config::schema::Config::default();
        let selection = crate::protocol::core::ReasoningOverride::Effort {
            level: "max".to_string(),
        };
        for model in [
            "openscale/deepseek/deepseek-v4.1-flash",
            "openscale:live/deepseek/deepseek-v4.1-flash",
        ] {
            let admitted = daemon
                .admit_reasoning_capability(&config, model, Some(&selection))
                .expect("a declared OpenScale effort must be admitted");
            assert_eq!(admitted.selection, Some(selection.clone()), "{model}");
            assert!(
                admitted.notice.is_none(),
                "{model} was admitted with a drop notice: {:?}",
                admitted.notice
            );
        }
        let dropped = daemon
            .admit_reasoning_capability(
                &config,
                "openscale/deepseek/deepseek-v4.1-flash",
                Some(&crate::protocol::core::ReasoningOverride::Effort {
                    level: "medium".to_string(),
                }),
            )
            .expect("an undeclared label is dropped with a notice, not refused");
        assert!(
            dropped.notice.is_some(),
            "an undeclared OpenScale label must produce a drop notice"
        );
        let unknown = daemon
            .admit_reasoning_capability(&config, "unknown/thing", Some(&selection))
            .expect("unknown models keep the shipped admission policy");
        assert!(
            unknown.notice.is_some(),
            "an undeclared effort on an unknown model keeps the shipped drop notice"
        );
    }

    /// The same selection reaches a
    /// **queued-prompt delivery**, the second of the three paths that used
    /// to drop it on the floor.
    ///
    /// The ordering is the proof. The entry is enqueued while **no**
    /// selection is persisted at all, and the selection is written only
    /// afterwards, before the delivery. An implementation that captured the
    /// selection into the entry at enqueue time would deliver no selection,
    /// so this test distinguishes the two resolution points instead of
    /// passing under either.
    #[tokio::test(flavor = "current_thread")]
    async fn the_persisted_selection_reaches_a_queued_prompt_delivery() {
        let (_env, daemon, runtime, pool, session_id) = daemon_with_selected_model().await;
        let team = codegg_core::team::TeamStore::new(pool.clone());
        // The queue attributes the entry to a principal, and the queue
        // owner needs `agent.invoke` on the owning project.
        let project_id: String = sqlx::query_scalar("SELECT project_id FROM session WHERE id = ?1")
            .bind(&session_id)
            .fetch_one(&pool)
            .await
            .expect("session project");
        let project = codegg_core::identity::ProjectId::parse(&project_id).expect("project id");
        let tokens =
            codegg_core::transport_auth::PersonalTokenStore::with_team(pool.clone(), team.clone());
        let record = team
            .create_principal(codegg_core::team::PrincipalKind::Human, "QueueOwner")
            .await
            .expect("queue owner principal");
        let (plaintext, _) = tokens
            .create_personal_token(&record.id, "device", None)
            .await
            .expect("personal token");
        let principal = tokens
            .verify_for_client(&plaintext, "client-queue-owner")
            .await
            .expect("verified principal");
        team.create_membership(
            &project,
            &record.id,
            codegg_core::team::ProjectRole::Contributor,
        )
        .await
        .expect("queue owner membership");
        daemon.clients.register_with_principal(
            "client-queue-owner".to_owned(),
            "client-queue-owner-name".to_owned(),
            None,
            principal,
        );
        // The entry is enqueued **before** any selection is persisted, so
        // the delivered turn can only observe a selection that was resolved
        // at delivery time. An implementation that captured the selection
        // into the queue entry at enqueue time would deliver no selection
        // at all, because none existed yet.
        let response = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    "req-queue-add".into(),
                    CoreRequest::UserPromptQueueAdd {
                        session_id: session_id.clone(),
                        entry_id: "entry-1".into(),
                        text: "queued while idle".into(),
                        run_at_ms: None,
                    },
                ),
                "client-queue-owner",
            )
            .await
            .expect("queue add");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "the queue entry must be accepted, got {response:?}"
        );

        // The stored entry carries no selection of its own: the selection is
        // resolved at delivery time, so a captured one would be stale
        // against the model chosen at delivery. This is the behavioural
        // counterpart of `the_queue_entry_captures_no_selection`, which
        // proves the shape is selection-free by reading the source.
        let stored = codegg_core::session::UserPromptQueueStore::new(pool.clone())
            .list_all_for_session(&session_id)
            .await
            .expect("the stored queue entries");
        let entry = stored
            .iter()
            .find(|entry| entry.id == "entry-1")
            .expect("the queued entry");
        assert!(
            !format!("{entry:?}").to_lowercase().contains("reasoning"),
            "the queued entry must carry no reasoning selection: {entry:?}"
        );

        // The selection is the queue owner's, because the delivery resolves
        // it against the entry's owner principal. It is persisted **after**
        // the entry was enqueued and **before** the delivery.
        persist_reasoning_selection(&pool, record.id.as_str(), "xhigh").await;

        // The delivery is driven through the daemon's **permitted**
        // post-terminal-wake entry, not by calling the delivery entry
        // directly. ADR-0038 fixes that entry's caller set to three recorded
        // callers, and `scripts/check_queue_delivery_callsites.py` fails a
        // fourth — including a test. A test that called the entry directly
        // would make the guard describe the tree it is supposed to police.
        daemon.deliver_next_queued_prompt(&session_id).await;
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the queued prompt must be delivered"
        );
        assert_eq!(
            runtime.reasoning_override(),
            Some(crate::protocol::core::ReasoningOverride::Effort {
                level: "xhigh".to_string()
            }),
            "a queued-prompt delivery must apply the daemon-owned selection"
        );
    }

    /// The queue entry carries **no**
    /// selection, so a selection written after the entry was enqueued still
    /// applies at delivery time.
    ///
    /// A captured selection would be stale against the model chosen at
    /// delivery, so the entry's wire shape and its durable row must both
    /// stay selection-free.
    #[test]
    fn the_queue_entry_captures_no_selection() {
        let dto = include_str!("../../crates/codegg-protocol/src/core.rs");
        let entry = dto
            .split("pub struct UserPromptQueueEntryDto {")
            .nth(1)
            .expect("the queue entry DTO exists")
            .split('}')
            .next()
            .expect("the queue entry DTO body is bounded");
        assert!(
            !entry.contains("reasoning"),
            "the queue entry must not carry a reasoning selection: the selection \
             is resolved at delivery time, so a captured one would be stale \
             against the model chosen at delivery"
        );
        let store = include_str!("../../crates/codegg-core/src/session/user_prompt_queue.rs");
        assert!(
            !store.to_lowercase().contains("reasoning"),
            "the durable queue row must not carry a reasoning selection either"
        );
    }

    /// Drive one concrete model string for a session whose durable selection
    /// is pinned to an `other:opencode_go` connection, and report the
    /// daemon's answer. Each call owns its own daemon and session: a session
    /// admits one turn at a time, so two submits would collide on the turn
    /// controller.
    async fn submit_with_scoped_opencode_go(model: &str) -> (CoreResponse, bool) {
        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;
        let connection_id =
            seed_connection(&pool, ProviderKind::Other("opencode_go".to_string())).await;
        seed_catalog(&pool, &connection_id, &["minimax-m3"]).await;
        let connection = ProviderConnectionStore::new(pool.clone())
            .get(&connection_id)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &connection_id,
            connection.revision,
            "minimax-m3",
        )
        .await;
        let response = daemon
            .handle_request(turn_request(&session_id, model))
            .await
            .expect("turn submit");
        (response, runtime.called.load(Ordering::SeqCst))
    }

    /// `opencode_go` is stored as `other:opencode_go`, the storage-key form
    /// of `ProviderKind::Other`. A durable model id therefore carries a
    /// connection-scoped kind, and the daemon must resolve it to the
    /// registry provider `opencode_go` instead of rejecting a perfectly
    /// valid model as `provider_not_found`.
    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn connection_scoped_provider_kind_resolves_to_the_registry_provider() {
        let _env_guard = crate::auth::test_support::lock_env();
        let previous = std::env::var("OPENCODE_GO_API_KEY").ok();
        std::env::set_var("OPENCODE_GO_API_KEY", "test-key-not-used");

        let pool = pool().await;
        let connection_store = ProviderConnectionStore::new(pool.clone());
        seed_connection(&pool, ProviderKind::Other("opencode_go".to_string())).await;
        assert_eq!(
            resolve_turn_provider(&connection_store, "opencode_go/minimax-m3")
                .await
                .expect("durable model resolves"),
            "opencode_go",
        );
        assert_eq!(
            resolve_turn_provider(&connection_store, "other:opencode_go/minimax-m3")
                .await
                .expect("storage-key form resolves"),
            "opencode_go",
        );

        // The durable projection spells the provider with the bare registry
        // id, but a connection-scoped kind also legitimately arrives in its
        // storage-key form. Neither may read as `provider_not_found`, and a
        // naive `split('/').next()` gets the storage-key form wrong because
        // `other:opencode_go` is not a registry id.
        for model in ["opencode_go/minimax-m3", "other:opencode_go/minimax-m3"] {
            let (response, called) = submit_with_scoped_opencode_go(model).await;
            assert!(
                matches!(
                    &response,
                    CoreResponse::TurnAdmissionReceipt { receipt }
                        if receipt.status == "accepted"
                ),
                "a connection-scoped kind ({model}) must not be reported as \
                 provider_not_found: {response:?}",
            );
            assert!(
                called,
                "the turn must reach the runtime for {model} once the provider resolves",
            );
        }

        if let Some(value) = previous {
            std::env::set_var("OPENCODE_GO_API_KEY", value);
        } else {
            std::env::remove_var("OPENCODE_GO_API_KEY");
        }
    }

    /// A provider name that matches no connection is its own diagnostic.
    /// `provider_not_found` means "no registered implementation", which is
    /// a different user-facing failure, so the two must not collapse.
    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn unknown_provider_gets_its_own_code_not_provider_not_found() {
        let _env_guard = crate::auth::test_support::lock_env();
        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;
        let connection_id = seed_connection(&pool, ProviderKind::OpenAi).await;
        seed_catalog(&pool, &connection_id, &["gpt-4o"]).await;
        let connection = ProviderConnectionStore::new(pool.clone())
            .get(&connection_id)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &connection_id,
            connection.revision,
            "gpt-4o",
        )
        .await;

        let response = daemon
            .handle_request(turn_request(&session_id, "no_such_provider/some-model"))
            .await
            .expect("turn submit");
        let (code, message) = error_of(&response);
        assert_eq!(
            code, "unknown_provider",
            "an unresolvable provider must not be reported as provider_not_found ({message})",
        );
        assert!(
            !runtime.called.load(Ordering::SeqCst),
            "an unresolvable provider must be rejected before the turn runs",
        );
    }

    /// A session pinned to one connection must run its turn even when a second
    /// connection of the same kind is active: the pinned row is the authority,
    /// and re-resolving by provider kind is ambiguous.
    #[tokio::test(flavor = "current_thread")]
    async fn a_pinned_connection_runs_its_turn_beside_a_second_connection_of_that_kind() {
        let _env = MiniMaxEnv::acquire();
        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;

        let pinned = seed_connection(&pool, ProviderKind::Other("minimax".to_string())).await;
        let peer = seed_connection(&pool, ProviderKind::Other("minimax".to_string())).await;
        assert_ne!(
            pinned.as_str(),
            peer.as_str(),
            "the two connections must be distinct rows, or there is no ambiguity to survive",
        );
        seed_catalog(&pool, &pinned, &["minimax-m3"]).await;

        let connection = ProviderConnectionStore::new(pool.clone())
            .get(&pinned)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &pinned,
            connection.revision,
            "minimax-m3",
        )
        .await;

        let response = daemon
            .handle_request(turn_request(&session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            matches!(
                response,
                CoreResponse::TurnAdmissionReceipt { ref receipt } if receipt.status == "accepted"
            ),
            "a pinned connection must reach turn admission beside a second of its kind, got {response:?}",
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the pinned turn must dispatch to the runtime",
        );
    }

    /// The turn's own pin is the authority for its provider, and never displaces
    /// an answer the pool already resolved.
    #[test]
    fn the_pinned_locator_is_added_only_when_the_pool_did_not_resolve_it() {
        let pinned = crate::provider::TurnCredentialLocator {
            provider_ref: "provider-ref".to_string(),
            account_ref: "pinned-account".to_string(),
            connection: None,
        };
        let pooled = crate::provider::TurnCredentialLocator {
            provider_ref: "provider-ref".to_string(),
            account_ref: "pooled-account".to_string(),
            connection: None,
        };

        let seeded = turn_registry_locators(Vec::new(), Some("minimax"), None, Some(&pinned));
        assert_eq!(
            seeded,
            vec![("minimax".to_string(), pinned.clone())],
            "a pinned provider the pool could not resolve must be seeded with its own locator",
        );

        let peer = crate::provider::TurnCredentialLocator {
            provider_ref: "provider-ref".to_string(),
            account_ref: "peer-account".to_string(),
            connection: None,
        };
        let named = turn_registry_locators(
            vec![("minimax:peer".to_string(), peer)],
            Some("minimax"),
            Some("work"),
            Some(&pinned),
        );
        assert_eq!(
            named.get(1),
            Some(&("minimax:work".to_string(), pinned.clone())),
            "a pin whose kind the pool speaks for by name registers under its own name, so a \
             second connection of that kind cannot collide with it",
        );

        let already_resolved = turn_registry_locators(
            vec![("minimax".to_string(), pooled.clone())],
            Some("minimax"),
            Some("work"),
            Some(&pinned),
        );
        assert_eq!(
            already_resolved,
            vec![("minimax".to_string(), pooled)],
            "the pool's own answer must not be displaced by the pin, and a kind the pool already \
             registers bare keeps that key",
        );

        assert!(
            turn_registry_locators(Vec::new(), None, None, Some(&pinned)).is_empty(),
            "a locator without a provider names no provider and must seed nothing",
        );
        assert!(
            turn_registry_locators(Vec::new(), Some("minimax"), None, None).is_empty(),
            "a provider without a locator has no account to seed",
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn model_select_uses_config_registration_only_when_no_connection_is_selectable() {
        let mut env = MiniMaxEnv::acquire();
        env.install_config("{}");
        env.set_provider_key("OPENAI_API_KEY", "test-key-not-used");
        let pool = pool().await;
        let store = ProviderConnectionStore::new(pool.clone());
        let config = crate::config::schema::Config::default();

        let config_target = crate::core::session_selection::resolve_model_select_target(
            &store,
            "openai/gpt-4o",
            &config,
        )
        .await
        .expect("registered config provider resolves without a connection");
        assert_eq!(
            config_target,
            crate::core::session_selection::ModelSelectTarget::Config {
                provider_kind: "openai".to_string(),
                model_id: "gpt-4o".to_string(),
            },
        );

        let unknown = crate::core::session_selection::resolve_model_select_target(
            &store,
            "no_such_provider/model",
            &config,
        )
        .await
        .expect_err("unregistered provider must be refused");
        assert_eq!(unknown.code(), "unknown_provider");

        let disabled_id = seed_connection(&pool, ProviderKind::OpenAi).await;
        let disabled = store
            .get(&disabled_id)
            .await
            .expect("read connection")
            .expect("connection exists");
        store
            .disable(&disabled_id, disabled.revision)
            .await
            .expect("disable connection");
        assert_eq!(
            crate::core::session_selection::resolve_model_select_target(
                &store,
                "openai/gpt-4o",
                &config,
            )
            .await,
            Err(
                crate::core::session_selection::ModelSelectResolveError::ConnectionNotSelectable {
                    connection_id: disabled_id.as_str().to_string(),
                    name: String::new(),
                    state: "disabled".to_string(),
                }
            ),
            "runtime registration must not mask a named disabled connection",
        );

        seed_connection(&pool, ProviderKind::OpenAi).await;
        seed_connection(&pool, ProviderKind::OpenAi).await;
        assert_eq!(
            crate::core::session_selection::resolve_model_select_target(
                &store,
                "openai/gpt-4o",
                &config,
            )
            .await,
            Err(
                crate::core::session_selection::ModelSelectResolveError::AmbiguousProvider {
                    provider_kind: "openai".to_string(),
                    count: 2,
                }
            ),
            "two active connections remain ambiguous despite config registration",
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn config_backed_model_select_persists_and_reaches_turn_runtime() {
        let mut env = MiniMaxEnv::acquire();
        env.install_config("{}");
        env.set_provider_key("OPENAI_API_KEY", "test-key-not-used");
        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;

        let response = daemon
            .handle_request(crate::core::new_request(
                "req-model-select-config".into(),
                CoreRequest::ModelSelect {
                    session_id: session_id.clone(),
                    model: "openai/gpt-4o".to_string(),
                    reasoning: None,
                    expected_revision: None,
                },
            ))
            .await
            .expect("config-backed model selection");
        assert!(
            matches!(
                response,
                CoreResponse::ModelPreference { .. } | CoreResponse::Ack
            ),
            "config-backed durable selection should be accepted: {response:?}",
        );

        let session = SessionStore::new(pool.clone())
            .get(&session_id)
            .await
            .expect("read session")
            .expect("session exists");
        assert_eq!(session.model.as_deref(), Some("openai/gpt-4o"));
        assert_eq!(session.selected_model_id.as_deref(), Some("gpt-4o"));
        assert!(session.provider_connection_id.is_none());
        assert!(session.provider_connection_revision.is_none());
        assert!(session.model_catalog_revision.is_none());
        assert!(crate::core::session_selection::has_explicit_selection(
            &session
        ));

        let selection_service = daemon
            .selection_service
            .as_ref()
            .expect("selection service");
        let selection = selection_service
            .get(&session_id)
            .await
            .expect("read selection");
        assert_eq!(
            crate::core::session_selection::durable_selected_runtime_model(&selection).as_deref(),
            Some("openai/gpt-4o"),
        );
        assert_eq!(
            selection_service
                .classify_model(&session_id)
                .await
                .expect("classify selection"),
            crate::core::session_selection::DurableModelSelection::Config {
                provider_kind: "openai".to_string(),
                model_id: "gpt-4o".to_string(),
            },
        );

        let turn = daemon
            .handle_request(turn_request(&session_id, "openai/gpt-4o"))
            .await
            .expect("turn submit");
        assert!(
            matches!(
                turn,
                CoreResponse::TurnAdmissionReceipt { ref receipt }
                    if receipt.status == "accepted"
            ),
            "config-backed provider must reach normal turn admission: {turn:?}",
        );
        assert!(runtime.called.load(Ordering::SeqCst));
    }

    /// A durable selection whose model left the catalog must surface as
    /// `unknown_model`. Previously `get_selection` synthesised a fully
    /// populated `Selected` DTO for it (`context_window: 0`), the turn
    /// accepted it, and the provider 404'd.
    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn stale_durable_model_is_rejected_as_unknown_model() {
        let _env_guard = crate::auth::test_support::lock_env();
        let previous = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");

        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;
        let connection_id = seed_connection(&pool, ProviderKind::OpenAi).await;
        seed_catalog(&pool, &connection_id, &["gpt-4o"]).await;
        let connection = ProviderConnectionStore::new(pool.clone())
            .get(&connection_id)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &connection_id,
            connection.revision,
            "retired-model",
        )
        .await;

        // The projection still reports a synthesised zero-capability model
        // row; the turn path must not trust it.
        let selection = daemon
            .selection_service
            .as_ref()
            .expect("selection service")
            .get(&session_id)
            .await
            .expect("selection lookup");
        if let codegg_protocol::provider::SessionSelectionDto::Selected { model, .. } = &selection {
            assert_eq!(
                model.context_window, 0,
                "precondition: the stale selection projects a synthesised row",
            );
        } else {
            panic!("expected a synthesised Selected DTO, got {selection:?}");
        }

        let response = daemon
            .handle_request(turn_request(&session_id, "openai/retired-model"))
            .await
            .expect("turn submit");
        let (code, message) = error_of(&response);
        assert_eq!(
            code, "unknown_model",
            "a model absent from the connection catalog must surface, got: {message}",
        );
        assert!(
            message.contains("retired-model") && message.contains(connection_id.as_str()),
            "the diagnostic must name the gone model and its connection: {message}",
        );
        assert!(
            !runtime.called.load(Ordering::SeqCst),
            "an unavailable model must never be replaced by another one",
        );

        if let Some(value) = previous {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    /// The counterpart guard: a durable selection whose model *is* in the
    /// catalog is unchanged. This is what stops the previous fix from
    /// becoming an over-rejection.
    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::await_holding_lock)]
    async fn live_durable_selection_is_unchanged() {
        let _env_guard = crate::auth::test_support::lock_env();
        let previous = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");

        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;
        let connection_id = seed_connection(&pool, ProviderKind::OpenAi).await;
        seed_catalog(&pool, &connection_id, &["gpt-4o"]).await;
        let connection = ProviderConnectionStore::new(pool.clone())
            .get(&connection_id)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &connection_id,
            connection.revision,
            "gpt-4o",
        )
        .await;

        let classified = classify_durable_model_selection(
            daemon
                .selection_service
                .as_ref()
                .expect("service")
                .session_store
                .as_ref(),
            daemon
                .selection_service
                .as_ref()
                .expect("service")
                .connection_store
                .as_ref(),
            &session_id,
        )
        .await
        .expect("classify");
        assert_eq!(
            classified,
            DurableModelSelection::Live {
                connection_id: connection_id.as_str().to_string(),
                model_id: "gpt-4o".to_string(),
            },
        );

        let response = daemon
            .handle_request(turn_request(&session_id, "openai/gpt-4o"))
            .await
            .expect("turn submit");
        assert!(
            matches!(
                &response,
                CoreResponse::TurnAdmissionReceipt { receipt }
                    if receipt.status == "accepted"
            ),
            "a live durable selection must be accepted: {response:?}",
        );
        assert!(
            runtime.called.load(Ordering::SeqCst),
            "the turn must run for a live selection",
        );

        if let Some(value) = previous {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    /// A *missing connection* is not a missing model. The two failures need
    /// different diagnostics, so the classification must keep them apart.
    #[tokio::test(flavor = "current_thread")]
    async fn missing_connection_is_not_reported_as_an_unknown_model() {
        let pool = pool().await;
        let (daemon, _runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;
        let connection_id = seed_connection(&pool, ProviderKind::OpenAi).await;
        write_durable_selection(&pool, &session_id, &connection_id, 1, "gpt-4o").await;

        sqlx::query("DELETE FROM provider_connections WHERE id = ?")
            .bind(connection_id.as_str())
            .execute(&pool)
            .await
            .expect("delete connection");

        let classified = classify_durable_model_selection(
            daemon
                .selection_service
                .as_ref()
                .expect("service")
                .session_store
                .as_ref(),
            daemon
                .selection_service
                .as_ref()
                .expect("service")
                .connection_store
                .as_ref(),
            &session_id,
        )
        .await
        .expect("classify");
        assert_eq!(
            classified,
            DurableModelSelection::ConnectionMissing {
                connection_id: connection_id.as_str().to_string(),
            },
        );
    }

    /// A removal is visible to the session that was pinned to it. The pin
    /// survives the removal, so the next turn reports the connection as
    /// missing and refuses — it never falls back to the ambient store, which
    /// would run the turn on a provider the user never chose.
    #[tokio::test(flavor = "current_thread")]
    async fn a_session_pinned_to_a_removed_connection_refuses_the_turn() {
        let pool = pool().await;
        let (daemon, runtime) = daemon(pool.clone()).await;
        let session_id = create_session(&daemon).await;
        let connection_id = seed_connection(&pool, ProviderKind::OpenAi).await;
        seed_catalog(&pool, &connection_id, &["gpt-4o"]).await;
        let connection = ProviderConnectionStore::new(pool.clone())
            .get(&connection_id)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &connection_id,
            connection.revision,
            "gpt-4o",
        )
        .await;

        // The removal path: the row is tombstoned and purged, and the
        // session's own pin is left dangling.
        ProviderConnectionStore::new(pool.clone())
            .delete_permanently(&connection_id, connection.revision)
            .await
            .expect("remove the connection");

        let bound: Option<String> =
            sqlx::query_scalar("SELECT provider_connection_id FROM session WHERE id = ?")
                .bind(&session_id)
                .fetch_one(&pool)
                .await
                .expect("read the session pin");
        assert_eq!(
            bound.as_deref(),
            Some(connection_id.as_str()),
            "the removal must leave the pin dangling so the next turn refuses"
        );

        let classified = classify_durable_model_selection(
            daemon
                .selection_service
                .as_ref()
                .expect("service")
                .session_store
                .as_ref(),
            daemon
                .selection_service
                .as_ref()
                .expect("service")
                .connection_store
                .as_ref(),
            &session_id,
        )
        .await
        .expect("classify");
        assert_eq!(
            classified,
            DurableModelSelection::ConnectionMissing {
                connection_id: connection_id.as_str().to_string(),
            },
        );

        let response = daemon
            .handle_request(turn_request(&session_id, "openai/gpt-4o"))
            .await
            .expect("turn submit");
        assert!(
            matches!(
                &response,
                CoreResponse::Error { code, message }
                    if code == "connection_missing" && message.contains(connection_id.as_str())
            ),
            "a removed connection must refuse the turn: {response:?}",
        );
        assert!(
            !runtime.called.load(Ordering::SeqCst),
            "the turn must not run against the ambient store"
        );
    }

    struct RemoteTestConnection {
        closed: tokio::sync::watch::Sender<Option<crate::remote::RemoteFailureCode>>,
        attach_results:
            parking_lot::Mutex<VecDeque<Result<serde_json::Value, crate::remote::NodeClientError>>>,
        requests: parking_lot::Mutex<Vec<(String, serde_json::Value)>>,
    }

    impl RemoteTestConnection {
        fn new() -> Arc<Self> {
            let (closed, _) = tokio::sync::watch::channel(None);
            Arc::new(Self {
                closed,
                attach_results: parking_lot::Mutex::new(VecDeque::new()),
                requests: parking_lot::Mutex::new(Vec::new()),
            })
        }

        fn queue_attach(&self, result: Result<serde_json::Value, crate::remote::NodeClientError>) {
            self.attach_results.lock().push_back(result);
        }

        fn clear_attaches(&self) {
            self.attach_results.lock().clear();
        }

        fn requests(&self) -> Vec<(String, serde_json::Value)> {
            self.requests.lock().clone()
        }

        fn attach_roots(&self) -> Vec<String> {
            self.requests()
                .into_iter()
                .filter(|(method, _)| method == "attach")
                .filter_map(|(_, params)| {
                    params
                        .get("root")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        }
    }

    #[async_trait::async_trait]
    impl crate::remote::RemoteNodeConnection for RemoteTestConnection {
        async fn request(
            &self,
            method: &str,
            params: serde_json::Value,
            _timeout: std::time::Duration,
        ) -> Result<serde_json::Value, crate::remote::NodeClientError> {
            self.requests.lock().push((method.to_string(), params));
            if method == "attach" {
                if let Some(result) = self.attach_results.lock().pop_front() {
                    return result;
                }
            }
            Err(crate::remote::NodeClientError::Closed(
                crate::remote::RemoteFailureCode::TransportFailure,
            ))
        }

        async fn wait_closed(&self) -> crate::remote::RemoteFailureCode {
            let mut closed = self.closed.subscribe();
            loop {
                if let Some(code) = *closed.borrow() {
                    return code;
                }
                if closed.changed().await.is_err() {
                    return crate::remote::RemoteFailureCode::TransportFailure;
                }
            }
        }

        async fn shutdown(&self) {}
    }

    struct RemoteTestConnector {
        connection: Arc<RemoteTestConnection>,
    }

    #[async_trait::async_trait]
    impl crate::core::remote_hosts::RemoteHostConnector for RemoteTestConnector {
        async fn connect(
            &self,
            _host: &codegg_core::remote_host::RemoteHostRecord,
            _password: Option<&str>,
            _handshake_timeout: std::time::Duration,
        ) -> Result<Arc<dyn crate::remote::RemoteNodeConnection>, crate::remote::RemoteFailure>
        {
            let connection: Arc<dyn crate::remote::RemoteNodeConnection> = self.connection.clone();
            Ok(connection)
        }
    }

    struct ImmediateRetrySleeper;

    impl crate::core::remote_hosts::RetrySleeper for ImmediateRetrySleeper {
        fn sleep(
            &self,
            _duration: std::time::Duration,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
            Box::pin(std::future::ready(()))
        }
    }

    fn remote_attach_result(root: &str) -> serde_json::Value {
        serde_json::to_value(codegg_node_protocol::AttachResult {
            canonical_root: root.to_owned(),
            working_directory: root.to_owned(),
            tool_count: 1,
            requested_isolation: codegg_node_protocol::IsolationProfile::WorkspaceWrite,
            obtained_isolation: codegg_node_protocol::IsolationFacts {
                backend: "none".to_owned(),
                abi: None,
                guarantees: Vec::new(),
                limits: Vec::new(),
            },
            tools: vec![codegg_node_protocol::RemoteToolDescriptor {
                name: "read".to_owned(),
                description: "Read a remote file".to_owned(),
                parameters: serde_json::json!({
                    "type": "object",
                    "properties": {"path": {"type": "string"}}
                }),
                category: "read_only".to_owned(),
                remote_class: "forwarded".to_owned(),
                contract: None,
                expose_in_definitions: true,
                defer_loading: false,
                has_functional_backend: true,
            }],
        })
        .expect("attach result serializes")
    }

    async fn remote_daemon(
        pool: sqlx::SqlitePool,
        data_dir: &std::path::Path,
        connection: &Arc<RemoteTestConnection>,
    ) -> (CoreDaemon, Arc<RecordingTurnRuntime>) {
        let runtime = Arc::new(RecordingTurnRuntime::new());
        let deps = CoreRuntimeDeps::new(Some(pool.clone()), None, None)
            .with_daemon_data_root(data_dir.to_path_buf())
            .with_turn_runtime(
                Arc::clone(&runtime) as Arc<dyn crate::agent::turn_runtime::TurnRuntime>
            );
        let mut daemon = CoreDaemon::with_deps(deps);
        let connector: Arc<dyn crate::core::remote_hosts::RemoteHostConnector> =
            Arc::new(RemoteTestConnector {
                connection: Arc::clone(connection),
            });
        daemon.remote_hosts = Arc::new(crate::core::remote_hosts::RemoteHostSupervisor::for_tests(
            Some(pool),
            data_dir.to_path_buf(),
            daemon.event_log.clone(),
            connector,
            crate::core::remote_hosts::RemoteRetryPolicy::default(),
            Arc::new(ImmediateRetrySleeper),
            std::time::Duration::from_secs(2),
        ));
        daemon.workspaces.set_remote_host_gate(Some(Arc::new(
            crate::core::remote_hosts::SupervisorRemoteHostGate::new(Arc::clone(
                &daemon.remote_hosts,
            )),
        )));
        daemon.hydrate_workspace_registry().await.expect("hydrate");
        (daemon, runtime)
    }

    struct RemoteSessionSetup {
        _env: MiniMaxEnv,
        daemon: CoreDaemon,
        runtime: Arc<RecordingTurnRuntime>,
        connection: Arc<RemoteTestConnection>,
        host_id: String,
        workspace_id: String,
        project_id: String,
        session_id: String,
        root: String,
        _data_dir: tempfile::TempDir,
    }

    async fn remote_session_setup(label: &str) -> RemoteSessionSetup {
        let env = MiniMaxEnv::acquire();
        let pool = pool().await;
        let data_dir = tempfile::tempdir().expect("remote data dir");
        let connection = RemoteTestConnection::new();
        let root = format!(
            "/nonexistent-codegg-{label}-{}",
            uuid::Uuid::new_v4().simple()
        );
        connection.queue_attach(Ok(remote_attach_result(&root)));
        let (daemon, runtime) = remote_daemon(pool.clone(), data_dir.path(), &connection).await;

        let added = daemon
            .handle_request(crate::core::new_request(
                "req-remote-add".into(),
                CoreRequest::RemoteHostAdd {
                    request: codegg_protocol::dto::RemoteHostAddRequestDto {
                        display_name: "Builder".to_string(),
                        host: "builder.example.com".to_string(),
                        port: 22,
                        user: None,
                        config_source: "codegg".to_string(),
                        identity_kind: None,
                        identity_path: None,
                        node_binary: None,
                        password: None,
                    },
                },
            ))
            .await
            .expect("add remote host");
        let host_id = match added {
            CoreResponse::RemoteHostAdded { host } => host.host_id,
            other => panic!("expected RemoteHostAdded, got {other:?}"),
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if daemon.remote_hosts.status(&host_id)
                == crate::core::remote_hosts::RemoteHostStatus::Connected
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for the remote host to connect"
            );
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }

        let registered = daemon
            .handle_request(crate::core::new_request(
                "req-remote-register".into(),
                CoreRequest::WorkspaceRegisterRemote {
                    request: codegg_protocol::dto::WorkspaceRegisterRemoteRequestDto {
                        host_id: host_id.clone(),
                        root: root.clone(),
                    },
                },
            ))
            .await
            .expect("register remote workspace");
        let (workspace_id, project_id) = match registered {
            CoreResponse::WorkspaceRegisteredRemote { workspace, project } => {
                assert_eq!(workspace.target_kind, "ssh");
                assert_eq!(workspace.canonical_root, "");
                assert_eq!(workspace.remote_host_id.as_deref(), Some(host_id.as_str()));
                assert_eq!(workspace.remote_root.as_deref(), Some(root.as_str()));
                (workspace.workspace_id, project.project_id)
            }
            other => panic!("expected WorkspaceRegisteredRemote, got {other:?}"),
        };

        connection.queue_attach(Ok(remote_attach_result(&root)));
        let created = daemon
            .handle_request(crate::core::new_request(
                "req-remote-session".into(),
                CoreRequest::SessionCreate {
                    directory: root.clone(),
                    title: Some("Remote session".to_string()),
                    project_id: Some(project_id.clone()),
                    workspace_id: Some(workspace_id.clone()),
                    origin: crate::protocol::core::SessionOrigin::Explicit,
                },
            ))
            .await
            .expect("create remote session");
        let session = match created {
            CoreResponse::Session { session } => session,
            other => panic!("expected Session, got {other:?}"),
        };
        assert_eq!(session.directory, root);
        assert_eq!(session.workspace_id.as_deref(), Some(workspace_id.as_str()));
        assert_eq!(
            session
                .binding
                .as_ref()
                .and_then(|binding| binding.compatibility_directory.as_deref()),
            Some(root.as_str())
        );
        let session_id = session.id;

        let connection_id =
            seed_connection(&pool, ProviderKind::Other("minimax".to_string())).await;
        seed_catalog(&pool, &connection_id, &["minimax-m3"]).await;
        let connection_row = ProviderConnectionStore::new(pool.clone())
            .get(&connection_id)
            .await
            .expect("get connection")
            .expect("connection row");
        write_durable_selection(
            &pool,
            &session_id,
            &connection_id,
            connection_row.revision,
            "minimax-m3",
        )
        .await;

        RemoteSessionSetup {
            _env: env,
            daemon,
            runtime,
            connection,
            host_id,
            workspace_id,
            project_id,
            session_id,
            root,
            _data_dir: data_dir,
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_turn_binds_remote_execution_without_local_trust_and_attaches_live_node() {
        let setup = remote_session_setup("turn").await;
        assert!(
            !std::path::Path::new(&setup.root).exists(),
            "the remote root must never be created or canonicalized on the coordinator"
        );

        let loaded = setup
            .daemon
            .handle_request(crate::core::new_request(
                "req-remote-load".into(),
                CoreRequest::SessionLoad {
                    session_id: setup.session_id.clone(),
                },
            ))
            .await
            .expect("session load");
        match loaded {
            CoreResponse::Session { session } => {
                assert_eq!(session.directory, setup.root);
                assert_eq!(
                    session
                        .binding
                        .as_ref()
                        .and_then(|binding| binding.compatibility_directory.as_deref()),
                    Some(setup.root.as_str())
                );
            }
            other => panic!("expected Session, got {other:?}"),
        }

        let response = setup
            .daemon
            .handle_request(turn_request(&setup.session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        assert!(
            !matches!(response, CoreResponse::Error { .. }),
            "an untrusted remote workspace must admit the turn, got {response:?}"
        );
        assert!(
            setup.runtime.called.load(Ordering::SeqCst),
            "the remote turn must reach the runtime"
        );
        let captured = setup
            .runtime
            .captured()
            .expect("the admitted turn must be captured");
        assert_eq!(captured.model, "minimax/minimax-m3");
        assert_eq!(captured.workspace_id, setup.workspace_id);
        assert_eq!(
            captured.target,
            codegg_core::workspace::WorkspaceTarget::Ssh {
                host: codegg_core::workspace::RemoteHostRef::parse(&setup.host_id)
                    .expect("host ref"),
                root: codegg_core::workspace::TargetRoot::new(setup.root.clone()).expect("root"),
            }
        );
        assert!(
            captured.workspace_root.as_os_str().is_empty(),
            "a remote execution must carry no local workspace root"
        );
        assert!(
            captured.working_directory.as_os_str().is_empty(),
            "a remote execution must carry no local working directory"
        );
        assert_eq!(
            captured.remote_working_directory.as_deref(),
            Some(setup.root.as_str())
        );
        let binding = captured
            .remote_binding
            .expect("the remote execution binding must reach the runtime");
        assert_eq!(binding.workspace_id, setup.workspace_id);
        assert_eq!(binding.host, setup.host_id);
        assert_eq!(binding.root, setup.root);
        assert_eq!(binding.attachment_host, setup.host_id);
        assert_eq!(binding.attachment_root, setup.root);
        assert_eq!(binding.attachment_tools, 1);
        assert!(
            !captured.has_workspace_service_lease,
            "a remote turn must not hold a local workspace service lease"
        );
        assert!(
            !captured.has_process_admission,
            "a remote turn must not hold local process admission"
        );
        assert_eq!(
            captured.project_id.as_deref(),
            Some(setup.project_id.as_str())
        );
        assert!(
            setup.runtime.selected_model_info().is_some(),
            "the coordinator resolves the durable model selection for a remote turn"
        );
        assert_eq!(
            setup.connection.attach_roots(),
            vec![setup.root.clone(), setup.root.clone()],
            "registration and turn admission each attach the remote root once"
        );
        assert!(
            !std::path::Path::new(&setup.root).exists(),
            "neither admission nor attachment may touch a local path for the remote root"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_turn_refuses_when_the_node_attach_fails_before_the_agent_run() {
        let setup = remote_session_setup("attachfail").await;
        setup.connection.clear_attaches();
        setup
            .connection
            .queue_attach(Err(crate::remote::NodeClientError::Node(
                codegg_node_protocol::NodeError::new(
                    codegg_node_protocol::ErrorClass::WorkspaceUnavailable,
                    "root disappeared",
                ),
            )));
        let response = setup
            .daemon
            .handle_request(turn_request(&setup.session_id, "minimax/minimax-m3"))
            .await
            .expect("turn submit");
        let (code, message) = error_of(&response);
        assert_eq!(code, "remote_workspace_root_unavailable");
        assert!(
            message.contains("could not attach"),
            "the refusal must name the failed attach: {message}"
        );
        assert!(
            !setup.runtime.called.load(Ordering::SeqCst),
            "no agent run may start without a live node attachment"
        );
        let bound = setup
            .daemon
            .sessions
            .get(&setup.session_id)
            .expect("bound runtime");
        assert!(
            bound.active_turn.read().await.is_none(),
            "a refused remote turn must not claim the session"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_turn_refuses_specialized_agent_before_claiming_the_session() {
        let setup = remote_session_setup("specialized").await;
        let research = crate::agent::builtins::generated_builtin_agents()
            .into_iter()
            .find(|agent| agent.name == "research")
            .expect("research builtin agent");
        let response = setup
            .daemon
            .handle_request(crate::core::new_request(
                "req-remote-specialized".into(),
                CoreRequest::TurnSubmit {
                    session_id: setup.session_id.clone(),
                    text: "research the repository".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                    model: "minimax/minimax-m3".into(),
                    agents: vec![
                        crate::protocol_conversions::agent_to_dto(research).expect("agent dto")
                    ],
                    current_agent_idx: 0,
                    messages: vec![],
                    reasoning: None,
                },
            ))
            .await
            .expect("turn submit");
        let (code, message) = error_of(&response);
        assert_eq!(code, "remote_agent_unsupported");
        assert!(
            message.contains("local workspace"),
            "the refusal must say why the agent cannot run remotely: {message}"
        );
        assert!(
            !setup.runtime.called.load(Ordering::SeqCst),
            "a specialized agent must not reach the runtime on a remote workspace"
        );
        let bound = setup
            .daemon
            .sessions
            .get(&setup.session_id)
            .expect("bound runtime");
        assert!(
            bound.active_turn.read().await.is_none(),
            "a refused specialized remote turn must not claim the session"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remote_repository_options_and_launch_use_remote_root_without_local_paths() {
        let setup = remote_session_setup("repos").await;
        let snapshot = setup
            .daemon
            .repos_panel_snapshot()
            .await
            .expect("repos panel snapshot");
        assert!(
            snapshot.repositories.is_empty(),
            "a remote project must not appear in the local repository list"
        );
        assert_eq!(snapshot.remote_hosts.len(), 1);
        let host_group = &snapshot.remote_hosts[0];
        assert_eq!(host_group.host_id, setup.host_id);
        assert_eq!(host_group.repos.len(), 1);
        let remote_repo = &host_group.repos[0];
        assert_eq!(remote_repo.project_id, setup.project_id);
        assert_eq!(remote_repo.kind, codegg_protocol::dto::RepoKindDto::Remote);
        assert_eq!(
            remote_repo.remote_host_id.as_deref(),
            Some(setup.host_id.as_str())
        );
        assert_eq!(
            remote_repo.root_workspace_id.as_deref(),
            Some(setup.workspace_id.as_str())
        );
        assert_eq!(remote_repo.root, setup.root);
        assert_eq!(
            remote_repo
                .sessions
                .iter()
                .map(|session| session.session_id.as_str())
                .collect::<Vec<_>>(),
            vec![setup.session_id.as_str()]
        );
        let options = setup
            .daemon
            .handle_request(crate::core::new_request(
                "req-remote-repos-options".into(),
                CoreRequest::ReposNewSessionOptions {
                    project_id: setup.project_id.clone(),
                },
            ))
            .await
            .expect("repos options");
        let options = match options {
            CoreResponse::ReposNewSessionOptions { options } => options,
            other => panic!("expected ReposNewSessionOptions, got {other:?}"),
        };
        assert_eq!(options.project_id, setup.project_id);
        assert_eq!(options.root, setup.root);
        assert_eq!(
            options.root_workspace_id.as_deref(),
            Some(setup.workspace_id.as_str())
        );
        assert_eq!(options.worktrees.len(), 1);
        assert_eq!(options.worktrees[0].kind, "local");
        assert_eq!(options.worktrees[0].label, "Remote root");
        assert_eq!(
            options.worktrees[0].path.as_deref(),
            Some(setup.root.as_str())
        );
        assert_eq!(
            options.worktrees[0].workspace_id.as_deref(),
            Some(setup.workspace_id.as_str())
        );
        assert!(options.worktrees[0].worktree_id.is_none());
        assert!(options.worktrees[0].current_branch.is_none());
        assert!(options.branches.is_empty());
        assert!(options.default_branch.is_none());
        assert_eq!(options.default_worktree_kind, "local");
        assert!(
            options
                .limitation
                .as_deref()
                .is_some_and(|text| text.contains("R006")),
            "remote options must state the R006 limitation, got {:?}",
            options.limitation
        );

        let refused = setup
            .daemon
            .handle_request(crate::core::new_request(
                "req-remote-repos-new".into(),
                CoreRequest::ReposNewSessionStart {
                    project_id: setup.project_id.clone(),
                    worktree_kind: "new".into(),
                    worktree_id: None,
                    base_branch: None,
                    target_branch: None,
                    idempotency_key: Some("remote-new-1".into()),
                },
            ))
            .await
            .expect("repos start new");
        let (code, message) = error_of(&refused);
        assert_eq!(code, "remote_worktree_r006_dependency");
        assert!(
            message.contains("R006"),
            "the refusal must name the dependency: {message}"
        );

        let started = setup
            .daemon
            .handle_request(crate::core::new_request(
                "req-remote-repos-local".into(),
                CoreRequest::ReposNewSessionStart {
                    project_id: setup.project_id.clone(),
                    worktree_kind: "local".into(),
                    worktree_id: None,
                    base_branch: None,
                    target_branch: None,
                    idempotency_key: None,
                },
            ))
            .await
            .expect("repos start local");
        let session = match started {
            CoreResponse::Session { session } => session,
            other => panic!("expected Session, got {other:?}"),
        };
        assert_eq!(session.directory, setup.root);
        assert_eq!(
            session.workspace_id.as_deref(),
            Some(setup.workspace_id.as_str())
        );
        assert_eq!(
            session
                .binding
                .as_ref()
                .and_then(|binding| binding.compatibility_directory.as_deref()),
            Some(setup.root.as_str())
        );
        assert!(
            !std::path::Path::new(&setup.root).exists(),
            "remote repository launch must not create a local path"
        );

        let removed = setup
            .daemon
            .handle_request(crate::core::new_request(
                "req-remote-repos-remove".into(),
                CoreRequest::ReposProjectRemove {
                    project_id: setup.project_id.clone(),
                },
            ))
            .await
            .expect("repos remove");
        let after_remove = match removed {
            CoreResponse::ReposPanelSnapshot { snapshot } => snapshot,
            other => panic!("expected ReposPanelSnapshot, got {other:?}"),
        };
        assert!(after_remove.repositories.is_empty());
        assert_eq!(after_remove.remote_hosts.len(), 1);
        assert!(
            after_remove.remote_hosts[0].repos.is_empty(),
            "removing a remote repository archives its project and hides it from the host group"
        );
        assert!(after_remove.pinned.is_empty());

        setup
            .connection
            .queue_attach(Ok(remote_attach_result(&setup.root)));
        let restored = setup
            .daemon
            .handle_request(crate::core::new_request(
                "req-remote-repos-reregister".into(),
                CoreRequest::WorkspaceRegisterRemote {
                    request: codegg_protocol::dto::WorkspaceRegisterRemoteRequestDto {
                        host_id: setup.host_id.clone(),
                        root: setup.root.clone(),
                    },
                },
            ))
            .await
            .expect("re-register remote workspace");
        match restored {
            CoreResponse::WorkspaceRegisteredRemote { workspace, project } => {
                assert_eq!(workspace.workspace_id, setup.workspace_id);
                assert_eq!(project.project_id, setup.project_id);
            }
            other => panic!("expected WorkspaceRegisteredRemote, got {other:?}"),
        }
        let restored_snapshot = setup
            .daemon
            .repos_panel_snapshot()
            .await
            .expect("repos panel snapshot after restore");
        assert!(restored_snapshot.repositories.is_empty());
        assert_eq!(restored_snapshot.remote_hosts.len(), 1);
        assert_eq!(restored_snapshot.remote_hosts[0].repos.len(), 1);
        let restored_repo = &restored_snapshot.remote_hosts[0].repos[0];
        assert_eq!(restored_repo.project_id, setup.project_id);
        let restored_sessions: Vec<&str> = restored_repo
            .sessions
            .iter()
            .map(|session| session.session_id.as_str())
            .collect();
        assert!(restored_sessions.contains(&setup.session_id.as_str()));
        assert!(restored_sessions.contains(&session.id.as_str()));
    }
}
