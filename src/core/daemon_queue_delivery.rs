use codegg_core::session::user_prompt_queue::{
    UserPromptQueueDeliveryResolution, UserPromptQueueStore,
};
use sha2::Digest;

use crate::error::AppError;
use crate::protocol::core::{CoreRequest, CoreResponse};

use super::daemon::CoreDaemon;

/// Audit metadata only; the queue owner remains the authority.
pub fn queued_delivery_client_id(entry_id: &str) -> String {
    format!("queue:{entry_id}")
}

/// Stable per-entry ID lets the admission receipt enforce at-most-once delivery.
pub fn queued_delivery_submission_id(entry_id: &str) -> String {
    format!(
        "queue-{:x}",
        sha2::Sha256::digest(format!("user-prompt-queue|{entry_id}").as_bytes())
    )
}

/// Receipt digest binds an entry to its session, owner, and prompt text.
pub fn queued_delivery_request_digest(
    entry_id: &str,
    session_id: &str,
    owner_principal: &str,
    text: &str,
) -> String {
    format!(
        "{:x}",
        sha2::Sha256::digest(
            format!("user-prompt-queue|{entry_id}|{session_id}|{owner_principal}|{text}")
                .as_bytes()
        )
    )
}

/// Result of one delivery attempt; every variant resolves its claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueDeliveryOutcome {
    Delivered { turn_id: String },
    AlreadyDelivered { turn_id: String },
    Released { reason: &'static str },
    Failed { reason: &'static str },
    NothingToDo,
}

/// Stored refusal codes are bounded; provider errors may contain prompt text.
const REASON_OWNER_UNKNOWN: &str = "owner_unknown";
const REASON_SESSION_UNAVAILABLE: &str = "session_unavailable";
const REASON_AUTHORIZATION_REFUSED: &str = "authorization_refused";
const REASON_SESSION_BUSY: &str = "session_busy";
const REASON_COMPOSITION_REFUSED: &str = "composition_refused";
const REASON_TRANSIENT: &str = "transient";

/// Dampens retries for a still-due entry; terminal-turn wakeups remain immediate.
const SAME_DUE_RETRY_FLOOR_MS: i64 = 30_000;

impl CoreDaemon {
    /// Delivers one claimed prompt under its current queue-owner authority.
    pub async fn submit_queued_prompt_turn(&self, session_id: &str) -> QueueDeliveryOutcome {
        let Some(pool) = self.pool.clone() else {
            return QueueDeliveryOutcome::NothingToDo;
        };
        let store = UserPromptQueueStore::new(pool.clone());
        let now = chrono::Utc::now().timestamp_millis();

        let claim = match store.claim_next_for_delivery(session_id, now).await {
            Ok(Some(claim)) => claim,
            Ok(None) => return QueueDeliveryOutcome::NothingToDo,
            Err(error) => {
                tracing::warn!(%session_id, %error, "queue delivery claim failed");
                return QueueDeliveryOutcome::NothingToDo;
            }
        };
        let entry_id = claim.entry.id.clone();
        let text = claim.entry.text.clone();

        // Resolve the owner from durable rows; reauthorize it before admission.
        let owner_id = match codegg_core::identity::PrincipalId::parse(&claim.owner_principal) {
            Ok(id) => id,
            Err(_) => {
                return self
                    .resolve_delivery(&store, &entry_id, false, REASON_OWNER_UNKNOWN, now)
                    .await;
            }
        };
        let team_store = codegg_core::team::TeamStore::new(pool.clone());
        let kind = match team_store.get_principal(&owner_id).await {
            Ok(Some(record)) => record.kind,
            Ok(None) => {
                return self
                    .resolve_delivery(&store, &entry_id, false, REASON_OWNER_UNKNOWN, now)
                    .await
            }
            Err(_) => {
                return self
                    .resolve_delivery(&store, &entry_id, false, REASON_TRANSIENT, now)
                    .await
            }
        };

        let delivery_client = queued_delivery_client_id(&entry_id);
        let owner = codegg_core::transport_auth::AuthenticatedPrincipal::reconstructed(
            owner_id,
            kind,
            codegg_core::transport_auth::AuthMethod::QueueDelivery,
            codegg_core::transport_auth::TransportClass::DaemonDelivery,
            delivery_client.clone(),
        );

        // Missing or archived sessions fail closed before admission.
        let session_store = codegg_core::session::SessionStore::new(pool.clone());
        match session_store.get(session_id).await {
            Ok(Some(session)) if session.time_archived.is_none() => {}
            _ => {
                return self
                    .resolve_delivery(&store, &entry_id, false, REASON_SESSION_UNAVAILABLE, now)
                    .await
            }
        }

        // Queue ownership does not preserve permission; authorize against current team state.
        let project = self.session_project(&pool, session_id).await;
        let correlation = format!("user-prompt-queue:{entry_id}");
        let decision = {
            use codegg_core::authorization::{
                AuthorizationRequest, AuthorizationService, Capability, OperationDescriptor,
                ScopeKind,
            };
            let service = AuthorizationService::new(team_store);
            match service
                .authorize(&AuthorizationRequest::new(
                    owner.clone(),
                    OperationDescriptor::new(
                        "user_prompt_queue_deliver",
                        ScopeKind::ViaSession,
                        Some(Capability::AgentInvoke),
                    ),
                    project,
                    correlation.clone(),
                ))
                .await
            {
                Ok(decision) => decision,
                Err(_) => {
                    return self
                        .resolve_delivery(
                            &store,
                            &entry_id,
                            false,
                            REASON_AUTHORIZATION_REFUSED,
                            now,
                        )
                        .await
                }
            }
        };

        // Release rather than claim while the session has an active turn.
        if let Some(runtime) = self.sessions.get(session_id) {
            if runtime.active_turn.read().await.is_some() {
                return self
                    .resolve_delivery(&store, &entry_id, false, REASON_SESSION_BUSY, now)
                    .await;
            }
        }

        let (model, agents, messages) = match self
            .resolve_prompt_submit_composition(session_id, &text)
            .await
        {
            Ok(composed) => composed,
            Err(_) => {
                return self
                    .resolve_delivery(&store, &entry_id, false, REASON_COMPOSITION_REFUSED, now)
                    .await
            }
        };

        let submission_id = queued_delivery_submission_id(&entry_id);
        let digest =
            queued_delivery_request_digest(&entry_id, session_id, &claim.owner_principal, &text);
        let authority =
            codegg_core::transport_auth::RequestAuthorityContext::new(owner.clone(), correlation);

        // Internal recursion needs an explicit audit record from this decision.
        let delivery_audit = {
            let provenance = codegg_core::authorization::audit_provenance(&decision);
            let mut chain = codegg_core::audit_instrumentation::AuditChainContext::new();
            chain.project = decision.project_id.clone();
            chain.session_id = Some(session_id.to_owned());
            let bytes = text.len();
            (owner, provenance, chain, bytes)
        };

        let reasoning = self
            .resolve_reasoning_selection(session_id, None, &authority)
            .await;

        let admission = Box::pin(self.handle_turns_request(
            CoreRequest::TurnSubmit {
                session_id: session_id.to_owned(),
                text,
                plan_mode: false,
                model,
                agents,
                current_agent_idx: 0,
                messages,
                reasoning,
                human_shell_promotion_ids: Vec::new(),
            },
            &submission_id,
            Some(digest),
            &delivery_client,
            authority,
            decision,
        ))
        .await;

        let outcome = match admission {
            Ok(CoreResponse::TurnAdmissionReceipt { receipt }) => {
                let bound = store
                    .mark_delivered(
                        &entry_id,
                        &receipt.turn_id,
                        chrono::Utc::now().timestamp_millis(),
                    )
                    .await
                    .unwrap_or(false);
                if bound {
                    QueueDeliveryOutcome::Delivered {
                        turn_id: receipt.turn_id,
                    }
                } else {
                    // The receipt proves admission; never release an unbound entry for redelivery.
                    tracing::warn!(
                        %session_id,
                        %entry_id,
                        turn_id = %receipt.turn_id,
                        "queue delivery receipt admitted but entry binding did not land; \
                         startup reconciliation will resolve it from the receipt"
                    );
                    QueueDeliveryOutcome::AlreadyDelivered {
                        turn_id: receipt.turn_id,
                    }
                }
            }
            Ok(_) => {
                self.resolve_delivery(&store, &entry_id, false, REASON_TRANSIENT, now)
                    .await
            }
            Err(error) => {
                // Storage/IO failures are retryable; policy and execution refusals are terminal.
                let transient = matches!(error, AppError::Storage(_) | AppError::Io(_));
                let reason = if transient {
                    REASON_TRANSIENT
                } else {
                    "submission_refused"
                };
                self.resolve_delivery(&store, &entry_id, !transient, reason, now)
                    .await
            }
        };

        // Delivery record: owner + entry + turn bound at admission. Byte count
        // only — never prompt text, never a digest of it.
        match &outcome {
            QueueDeliveryOutcome::Delivered { turn_id }
            | QueueDeliveryOutcome::AlreadyDelivered { turn_id } => {
                let (audit_owner, provenance, mut chain, bytes) = delivery_audit;
                chain.turn_id = Some(turn_id.clone());
                let builder = codegg_core::audit_instrumentation::user_prompt_queue_delivery_event(
                    &audit_owner,
                    &provenance,
                    &chain,
                    session_id,
                    &entry_id,
                    bytes,
                    "delivered",
                );
                self.append_audit_event(builder).await;
            }
            QueueDeliveryOutcome::Failed { reason } => {
                let (audit_owner, provenance, chain, bytes) = delivery_audit;
                let builder = codegg_core::audit_instrumentation::user_prompt_queue_delivery_event(
                    &audit_owner,
                    &provenance,
                    &chain,
                    session_id,
                    &entry_id,
                    bytes,
                    reason,
                );
                self.append_audit_event(builder).await;
            }
            QueueDeliveryOutcome::Released { .. } | QueueDeliveryOutcome::NothingToDo => {
                tracing::debug!(
                    %session_id,
                    %entry_id,
                    outcome = ?outcome,
                    "queue delivery attempt released the claim"
                );
            }
        }

        outcome
    }

    /// Resolve the claim; a store failure remains recoverable by the startup sweep.
    async fn resolve_delivery(
        &self,
        store: &UserPromptQueueStore,
        entry_id: &str,
        terminal: bool,
        reason: &'static str,
        now_ms: i64,
    ) -> QueueDeliveryOutcome {
        let applied = if terminal {
            store.mark_delivery_failed(entry_id, reason, now_ms).await
        } else {
            store.release_delivery(entry_id, now_ms).await
        };
        match applied {
            Ok(true) if terminal => QueueDeliveryOutcome::Failed { reason },
            // `Ok(false)` means another attempt resolved the row; non-terminal `Ok(true)` releases it.
            Ok(_) => QueueDeliveryOutcome::Released { reason },
            Err(error) => {
                tracing::warn!(%entry_id, %error, "queue delivery claim could not be resolved here");
                QueueDeliveryOutcome::Released {
                    reason: REASON_TRANSIENT,
                }
            }
        }
    }

    /// Reconcile stranded claims from receipts, then attempt one delivery per session.
    pub async fn reconcile_stranded_queue_deliveries(&self) {
        let Some(pool) = self.pool.clone() else {
            return;
        };
        let store = UserPromptQueueStore::new(pool.clone());
        let now = chrono::Utc::now().timestamp_millis();

        let stranded = match store.list_delivering_for_reconcile(None).await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "queue delivery reconciliation could not list stranded rows");
                return;
            }
        };
        if stranded.is_empty() {
            return;
        }

        let mut sessions: Vec<String> = Vec::new();
        for row in &stranded {
            let resolution = self.receipt_resolution(&row.id).await;
            match store
                .resolve_stranded_delivery(&row.id, &resolution, now)
                .await
            {
                Ok(true) => {}
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(
                        entry_id = %row.id,
                        %error,
                        "queue delivery reconciliation could not resolve a stranded row"
                    );
                }
            }
            if !sessions.contains(&row.session_id) {
                sessions.push(row.session_id.clone());
            }
        }

        for session_id in sessions {
            self.submit_queued_prompt_turn(&session_id).await;
        }
    }

    /// Nominates due sessions; delivery still uses the ordinary per-session path.
    pub async fn advance_due_queue_entries(&self) {
        let Some(pool) = self.pool.clone() else {
            return;
        };
        let store = UserPromptQueueStore::new(pool);
        let now_ms = chrono::Utc::now().timestamp_millis();
        let sessions = match store
            .sessions_with_due_entries(
                now_ms,
                codegg_core::session::user_prompt_queue::USER_PROMPT_QUEUE_MAX_RECONCILE,
            )
            .await
        {
            Ok(sessions) => sessions,
            Err(error) => {
                tracing::warn!(%error, "queue advance could not list due sessions");
                return;
            }
        };
        for session_id in sessions {
            self.submit_queued_prompt_turn(&session_id).await;
        }
    }

    /// Parks without polling until the next due time or schedule notification.
    pub async fn run_queue_advance_task(&self) {
        let mut last_attempt: Option<(i64, i64)> = None;
        loop {
            let Some(pool) = self.pool.clone() else {
                std::future::pending::<()>().await;
                return;
            };
            let store = UserPromptQueueStore::new(pool);
            let next_due = match store.next_scheduled_due_at_ms().await {
                Ok(next) => next,
                Err(error) => {
                    tracing::warn!(%error, "queue advance could not read the next due time");
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    continue;
                }
            };

            match next_due {
                None => {
                    last_attempt = None;
                    self.queue_schedule_changed.notified().await;
                }
                Some(due_at_ms) => {
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    // How long ago this task last tried *this* due instant.
                    let since_same_due = last_attempt
                        .filter(|(attempted, _)| *attempted == due_at_ms)
                        .map(|(_, at)| now_ms.saturating_sub(at));
                    let wait = if due_at_ms > now_ms {
                        due_at_ms - now_ms
                    } else if since_same_due.is_none() {
                        0
                    } else {
                        // Prevent a stuck due row from spinning; terminal wakes stay immediate.
                        SAME_DUE_RETRY_FLOOR_MS.saturating_sub(since_same_due.unwrap_or(0))
                    };
                    tokio::select! {
                        _ = self.queue_schedule_changed.notified() => { last_attempt = None; }
                        _ = tokio::time::sleep(std::time::Duration::from_millis(wait as u64)) => {
                            self.advance_due_queue_entries().await;
                            last_attempt = Some((
                                due_at_ms,
                                chrono::Utc::now().timestamp_millis(),
                            ));
                        }
                    }
                }
            }
        }
    }

    /// Decide a stranded row's fate from its durable receipt.
    async fn receipt_resolution(&self, entry_id: &str) -> UserPromptQueueDeliveryResolution {
        let Some(pool) = self.pool.as_ref() else {
            return UserPromptQueueDeliveryResolution::Failed {
                reason: "storage_unavailable".to_owned(),
            };
        };
        let submission_id = queued_delivery_submission_id(entry_id);
        let turn_id: Option<String> = sqlx::query_scalar(
            "SELECT turn_id FROM turn_admission_receipt WHERE submission_id = ?",
        )
        .bind(&submission_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();

        // Receipt presence distinguishes admitted work from a retryable claim.
        match turn_id {
            Some(turn_id) => UserPromptQueueDeliveryResolution::Delivered { turn_id },
            None => UserPromptQueueDeliveryResolution::Retry,
        }
    }
}
