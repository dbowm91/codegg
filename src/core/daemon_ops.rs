//! M002: `ops` request family for `CoreDaemon`.

use crate::error::AppError;
use crate::protocol::core::{CoreRequest, CoreResponse};
use chrono::Utc;

use super::daemon::CoreDaemon;

impl CoreDaemon {
    pub(crate) async fn handle_ops_request(
        &self,
        request: CoreRequest,
        request_id: &str,
        trusted_client_id: &str,
        authority: codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        let _ = (request_id, trusted_client_id, &authority, &authz_decision);
        match request {
            CoreRequest::MemoryList { namespace } => {
                let Some(memory_store) = self.deps.memory_store.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_memory_store".to_string(),
                        message: "Core client missing memory store".to_string(),
                    });
                };
                let memories = memory_store.list(&namespace);
                Ok(CoreResponse::Json {
                    data: serde_json::json!({ "memories": memories }),
                })
            }
            CoreRequest::MemorySearch { query } => {
                let Some(memory_store) = self.deps.memory_store.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_memory_store".to_string(),
                        message: "Core client missing memory store".to_string(),
                    });
                };
                let memories = memory_store.search(&query);
                Ok(CoreResponse::Json {
                    data: serde_json::json!({ "memories": memories }),
                })
            }
            CoreRequest::MemoryRemember { text, namespace } => {
                let Some(memory_store) = self.deps.memory_store.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_memory_store".to_string(),
                        message: "Core client missing memory store".to_string(),
                    });
                };
                let ns = namespace.unwrap_or_else(|| "user/preferences".to_string());
                let memory = crate::memory::Memory::new(ns, text);
                if let Err(error) = memory_store.add(memory.clone()) {
                    return Ok(CoreResponse::Error {
                        code: "memory_write_failed".to_string(),
                        message: error.to_string(),
                    });
                }
                Ok(CoreResponse::Json {
                    data: serde_json::json!({ "memory": memory }),
                })
            }
            CoreRequest::MemoryForget { id } => {
                let Some(memory_store) = self.deps.memory_store.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_memory_store".to_string(),
                        message: "Core client missing memory store".to_string(),
                    });
                };
                let deleted = match memory_store.delete(&id) {
                    Ok(deleted) => deleted.is_some(),
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "memory_write_failed".to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                Ok(CoreResponse::Json {
                    data: serde_json::json!({ "deleted": deleted }),
                })
            }
            CoreRequest::MemoryConsolidate { session_id } => {
                let Some(memory_store) = self.deps.memory_store.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_memory_store".to_string(),
                        message: "Core client missing memory store".to_string(),
                    });
                };
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_pool".to_string(),
                        message: "Memory consolidation requires durable session storage"
                            .to_string(),
                    });
                };
                let storage = codegg_core::project_storage::ProjectStorage::new(pool.clone());
                let binding = match storage.session_binding(&session_id).await {
                    Ok(Some(binding))
                        if binding.status
                            == codegg_core::project_storage::BindingStatus::Resolved =>
                    {
                        binding
                    }
                    Ok(_) => {
                        return Ok(CoreResponse::Error {
                            code: "memory_project_unbound".to_string(),
                            message: "The session has no resolved durable project binding"
                                .to_string(),
                        });
                    }
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "memory_project_binding_failed".to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                let Some(project_id) = binding.project_id else {
                    return Ok(CoreResponse::Error {
                        code: "memory_project_unbound".to_string(),
                        message: "The session has no durable ProjectId binding".to_string(),
                    });
                };
                let message_store = crate::session::MessageStore::new(pool);
                let messages = match message_store.list(&session_id).await {
                    Ok(messages) => messages,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "memory_messages_failed".to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                let memories = match memory_store.consolidate_session(&messages, &project_id) {
                    Ok(memories) => memories,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "memory_write_failed".to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                Ok(CoreResponse::Json {
                    data: serde_json::json!({ "memories": memories, "count": memories.len() }),
                })
            }
            CoreRequest::AuditCapabilities => Ok(CoreResponse::AuditCapabilities {
                capabilities: codegg_core::audit::audit_capabilities_dto(),
            }),
            // ── Presence and Observation M001 ──
            //
            // Presence is ephemeral and never authorizes. The M003 gate
            // above already enforced `project.observe`; these arms only
            // record/read the caller's own liveness projection.
            CoreRequest::AuditQuery { query } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_pool".into(),
                        message: "audit query requires a durable database pool".into(),
                    });
                };
                let project = match codegg_core::identity::ProjectId::parse(&query.project_id) {
                    Ok(id) => id,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "audit_invalid_project".into(),
                            message: error.to_string(),
                        });
                    }
                };
                let action_filter = query
                    .action_filter
                    .clone()
                    .filter(|value| !value.is_empty());
                if let Some(action) = action_filter.as_deref() {
                    let unknown = codegg_core::audit::AuditAction::parse_lenient(action)
                        == codegg_core::audit::AuditAction::Unknown
                        && !action.eq_ignore_ascii_case("unknown");
                    if unknown {
                        return Ok(CoreResponse::AuditPage {
                            events: Vec::new(),
                            next_cursor: None,
                            truncated: false,
                        });
                    }
                }
                let principal_filter =
                    match query.principal_filter.clone().filter(|v| !v.is_empty()) {
                        Some(raw) => match codegg_core::identity::PrincipalId::parse(&raw) {
                            Ok(id) => Some(id),
                            Err(_) => {
                                return Ok(CoreResponse::AuditPage {
                                    events: Vec::new(),
                                    next_cursor: None,
                                    truncated: false,
                                });
                            }
                        },
                        None => None,
                    };
                // M004: the M003 gate above already enforced `audit.read`
                // for this project; the store read is coordinator-internal.
                let mut filter = codegg_core::audit::AuditQueryFilter::new(Some(project));
                if let Some(action) = action_filter {
                    filter = filter.with_action(action);
                }
                if let Some(principal) = principal_filter {
                    filter = filter.with_principal(principal);
                }
                if let Some(from_seq) = query.from_seq {
                    filter = filter.with_from_seq(from_seq);
                }
                if let Some(limit) = query.limit {
                    filter = filter.with_limit(limit);
                }
                let store = codegg_core::audit::AuditStore::new(pool);
                match store.query(&filter).await {
                    Ok(page) => {
                        // M005: self-describing audit-read event with the
                        // returned count. Emitted post-read so the envelope
                        // just returned never contains its own event.
                        {
                            let provenance =
                                codegg_core::authorization::audit_provenance(&authz_decision);
                            let mut chain =
                                codegg_core::audit_instrumentation::AuditChainContext::new();
                            chain.project = authz_decision.project_id.clone();
                            let limit = query
                                .limit
                                .unwrap_or(codegg_core::audit::DEFAULT_QUERY_LIMIT);
                            let builder = codegg_core::audit_instrumentation::audit_query_event(
                                authority.principal(),
                                &provenance,
                                &chain,
                                limit,
                                page.events.len(),
                                "allow",
                            );
                            self.append_audit_event(builder).await;
                        }
                        Ok(CoreResponse::AuditPage {
                            events: page.events.iter().map(|event| event.to_dto()).collect(),
                            next_cursor: page.next_cursor,
                            truncated: page.truncated,
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: error.code().to_owned(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::AuditExport { request } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "missing_pool".into(),
                        message: "audit export requires a durable database pool".into(),
                    });
                };
                let project = match codegg_core::identity::ProjectId::parse(&request.project_id) {
                    Ok(id) => id,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "audit_invalid_project".into(),
                            message: error.to_string(),
                        });
                    }
                };
                let action_filter = request.action_filter.clone().filter(|v| !v.is_empty());
                if let Some(action) = action_filter.as_deref() {
                    let unknown = codegg_core::audit::AuditAction::parse_lenient(action)
                        == codegg_core::audit::AuditAction::Unknown
                        && !action.eq_ignore_ascii_case("unknown");
                    if unknown {
                        let digest = codegg_core::audit::export_digest(&[]);
                        return Ok(CoreResponse::AuditExport {
                            events: Vec::new(),
                            digest,
                            count: 0,
                        });
                    }
                }
                let principal_filter =
                    match request.principal_filter.clone().filter(|v| !v.is_empty()) {
                        Some(raw) => match codegg_core::identity::PrincipalId::parse(&raw) {
                            Ok(id) => Some(id),
                            Err(_) => {
                                let digest = codegg_core::audit::export_digest(&[]);
                                return Ok(CoreResponse::AuditExport {
                                    events: Vec::new(),
                                    digest,
                                    count: 0,
                                });
                            }
                        },
                        None => None,
                    };
                // M004: the M003 gate above already enforced `audit.read`
                // for this project; the store read is coordinator-internal.
                let mut filter = codegg_core::audit::AuditQueryFilter::new(Some(project));
                if let Some(action) = action_filter {
                    filter = filter.with_action(action);
                }
                if let Some(principal) = principal_filter {
                    filter = filter.with_principal(principal);
                }
                if let Some(from_seq) = request.from_seq {
                    filter = filter.with_from_seq(from_seq);
                }
                if let Some(limit) = request.limit {
                    filter = filter.with_limit(limit);
                }
                let store = codegg_core::audit::AuditStore::new(pool);
                match store.export(&filter).await {
                    Ok(export) => {
                        // M005: self-describing export event with digest
                        // count. Post-read so the envelope never contains
                        // its own event.
                        {
                            let provenance =
                                codegg_core::authorization::audit_provenance(&authz_decision);
                            let mut chain =
                                codegg_core::audit_instrumentation::AuditChainContext::new();
                            chain.project = authz_decision.project_id.clone();
                            let limit = request
                                .limit
                                .unwrap_or(codegg_core::audit::MAX_EXPORT_EVENTS);
                            let builder = codegg_core::audit_instrumentation::audit_export_event(
                                authority.principal(),
                                &provenance,
                                &chain,
                                limit,
                                export.count,
                                "allow",
                            );
                            self.append_audit_event(builder).await;
                        }
                        Ok(CoreResponse::AuditExport {
                            events: export.events.iter().map(|event| event.to_dto()).collect(),
                            digest: export.digest,
                            count: export.count,
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: error.code().to_owned(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::NotificationSpeak {
                text,
                kind,
                priority,
                session_id,
            } => {
                use super::notification::*;
                let kind = match kind.as_deref() {
                    Some("turn_completed") => NotificationKind::TurnCompleted,
                    Some("turn_failed") => NotificationKind::TurnFailed,
                    Some("awaiting_input") => NotificationKind::AwaitingInput,
                    Some("permission_required") => NotificationKind::PermissionRequired,
                    Some("question_required") => NotificationKind::QuestionRequired,
                    Some("subagent_completed") => NotificationKind::SubagentCompleted,
                    Some("subagent_failed") => NotificationKind::SubagentFailed,
                    Some("error") => NotificationKind::Error,
                    _ => NotificationKind::AwaitingInput,
                };
                let priority = match priority.as_deref() {
                    Some("urgent") => NotificationPriority::Urgent,
                    Some("high") => NotificationPriority::High,
                    Some("low") => NotificationPriority::Low,
                    _ => NotificationPriority::Normal,
                };
                let event = NotificationEvent {
                    id: format!("notif-{}", uuid::Uuid::new_v4()),
                    session_id,
                    turn_id: None,
                    kind,
                    priority,
                    message: text,
                    dedupe_key: None,
                    created_at: Utc::now(),
                    session_title: None,
                };
                self.notification_router.emit(event.clone()).await;
                if let Some(ref pool) = self.pool {
                    self.notification_router
                        .persist_notification(pool, &event)
                        .await;
                }
                Ok(CoreResponse::Ack)
            }
            CoreRequest::NotificationStop => {
                if let Some(ref arbiter) = self.audio_arbiter {
                    arbiter.request_interrupt();
                }
                Ok(CoreResponse::Ack)
            }
            // ── Execution Reliability M003: Approval / Sandbox / Policy ──
            //
            // Principal-scoped daemon-owned preferences. The principal is
            // derived from transport authority; payloads carry no identity.
            // Mode changes never override explicit deny or project/admin
            // ceilings (deny/ceiling enforcement lives in the router and
            // M005 policy wiring, not in this persistence seam).
            CoreRequest::ApprovalPreferenceGet => {
                let principal_id = authority.principal_id().as_str().to_owned();
                match self.pool.clone() {
                    None => Ok(CoreResponse::ApprovalPreference {
                        preference: crate::protocol::core::RuntimePreferenceDto {
                            principal_id,
                            approval_mode: crate::protocol::core::ApprovalModeDto::Interactive,
                            sandbox_profile:
                                crate::protocol::core::SandboxProfileDto::WorkspaceWrite,
                            network_intent:
                                crate::protocol::core::NetworkIntentDto::LegacyUnrestricted,
                            revision: 0,
                            updated_at_ms: chrono::Utc::now().timestamp_millis(),
                            last_provider_connection_id: None,
                            last_model_id: None,
                            last_task_provider_connection_id: None,
                            last_task_model_id: None,
                            reasoning_selection: None,
                        },
                    }),
                    Some(pool) => {
                        let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                        match store.get(&principal_id).await {
                            Ok(Some(pref)) => Ok(CoreResponse::ApprovalPreference {
                                preference: approval_preference_to_dto(&pref),
                            }),
                            Ok(None) => Ok(CoreResponse::ApprovalPreference {
                                preference: crate::protocol::core::RuntimePreferenceDto {
                                    principal_id,
                                    approval_mode:
                                        crate::protocol::core::ApprovalModeDto::Interactive,
                                    sandbox_profile:
                                        crate::protocol::core::SandboxProfileDto::WorkspaceWrite,
                                    network_intent:
                                        crate::protocol::core::NetworkIntentDto::LegacyUnrestricted,
                                    revision: 0,
                                    updated_at_ms: chrono::Utc::now().timestamp_millis(),
                                    last_provider_connection_id: None,
                                    last_model_id: None,
                                    last_task_provider_connection_id: None,
                                    last_task_model_id: None,
                                    reasoning_selection: None,
                                },
                            }),
                            Err(error) => Ok(CoreResponse::Error {
                                code: "preference_read_failed".to_string(),
                                message: error.to_string(),
                            }),
                        }
                    }
                }
            }
            CoreRequest::ApprovalModeSet {
                approval_mode,
                expected_revision,
            } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "preference_unavailable".to_string(),
                        message: "approval preference requires a daemon SQLite catalog".to_string(),
                    });
                };
                let Some(mode) = codegg_core::approval::ApprovalMode::parse(&approval_mode) else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_approval_mode".to_string(),
                        message: format!("unknown approval mode: {approval_mode}"),
                    });
                };
                let principal_id = authority.principal_id().as_str().to_owned();
                let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                match store
                    .set_approval_mode(&principal_id, mode, expected_revision)
                    .await
                {
                    Ok(pref) => Ok(CoreResponse::ApprovalPreference {
                        preference: approval_preference_to_dto(&pref),
                    }),
                    Err(codegg_core::approval::PreferenceError::Conflict { expected, current }) => {
                        Ok(CoreResponse::Error {
                            code: "preference_conflict".to_string(),
                            message: format!(
                                "stale preference revision: expected {expected}, current {current}"
                            ),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "preference_write_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::SandboxProfileSet {
                sandbox_profile,
                expected_revision,
            } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "preference_unavailable".to_string(),
                        message: "sandbox preference requires a daemon SQLite catalog".to_string(),
                    });
                };
                let Some(profile) = codegg_core::approval::SandboxProfile::parse(&sandbox_profile)
                else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_sandbox_profile".to_string(),
                        message: format!("unknown sandbox profile: {sandbox_profile}"),
                    });
                };
                let principal_id = authority.principal_id().as_str().to_owned();
                let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                match store
                    .set_sandbox_profile(&principal_id, profile, expected_revision)
                    .await
                {
                    Ok(pref) => Ok(CoreResponse::ApprovalPreference {
                        preference: approval_preference_to_dto(&pref),
                    }),
                    Err(codegg_core::approval::PreferenceError::Conflict { expected, current }) => {
                        Ok(CoreResponse::Error {
                            code: "preference_conflict".to_string(),
                            message: format!(
                                "stale preference revision: expected {expected}, current {current}"
                            ),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "preference_write_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::NetworkIntentSet {
                network_intent,
                expected_revision,
            } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "preference_unavailable".to_string(),
                        message: "network policy requires a daemon SQLite catalog".to_string(),
                    });
                };
                let Some(intent) = codegg_core::approval::NetworkIntent::parse(&network_intent)
                else {
                    return Ok(CoreResponse::Error {
                        code: "invalid_network_intent".to_string(),
                        message: format!("unknown network intent: {network_intent}"),
                    });
                };
                let principal_id = authority.principal_id().as_str().to_owned();
                let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                match store
                    .set_network_intent(&principal_id, intent, expected_revision)
                    .await
                {
                    Ok(pref) => Ok(CoreResponse::ApprovalPreference {
                        preference: approval_preference_to_dto(&pref),
                    }),
                    Err(codegg_core::approval::PreferenceError::Conflict { expected, current }) => {
                        Ok(CoreResponse::Error {
                            code: "preference_conflict".to_string(),
                            message: format!(
                                "stale preference revision: expected {expected}, current {current}"
                            ),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "preference_write_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::RuntimePolicySet {
                approval_mode,
                sandbox_profile,
                expected_revision,
            } => {
                // M007: validate every named dimension before writing
                // anything, so a failed update leaves the previous
                // effective policy untouched.
                let mode = match approval_mode.as_deref() {
                    None => None,
                    Some(raw) => match codegg_core::approval::ApprovalMode::parse(raw) {
                        Some(mode) => Some(mode),
                        None => {
                            return Ok(CoreResponse::Error {
                                code: "invalid_approval_mode".to_string(),
                                message: format!("unknown approval mode: {raw}"),
                            });
                        }
                    },
                };
                let profile = match sandbox_profile.as_deref() {
                    None => None,
                    Some(raw) => match codegg_core::approval::SandboxProfile::parse(raw) {
                        Some(profile) => Some(profile),
                        None => {
                            return Ok(CoreResponse::Error {
                                code: "invalid_sandbox_profile".to_string(),
                                message: format!("unknown sandbox profile: {raw}"),
                            });
                        }
                    },
                };
                if mode.is_none() && profile.is_none() {
                    return Ok(CoreResponse::Error {
                        code: "empty_policy_update".to_string(),
                        message:
                            "runtime policy update names neither an approval mode nor a sandbox profile"
                                .to_string(),
                    });
                }
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "preference_unavailable".to_string(),
                        message: "runtime policy requires a daemon SQLite catalog".to_string(),
                    });
                };
                let principal_id = authority.principal_id().as_str().to_owned();
                let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                match store
                    .set_policy(&principal_id, mode, profile, expected_revision)
                    .await
                {
                    Ok(pref) => Ok(CoreResponse::ApprovalPreference {
                        preference: approval_preference_to_dto(&pref),
                    }),
                    Err(codegg_core::approval::PreferenceError::Conflict { expected, current }) => {
                        Ok(CoreResponse::Error {
                            code: "preference_conflict".to_string(),
                            message: format!(
                                "stale preference revision: expected {expected}, current {current}"
                            ),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "preference_write_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::TaskModelPreferenceSet {
                connection_id,
                model_id,
                expected_revision,
            } => {
                // Project Work Orders M003: Task-composer model preference
                // in its own daemon-owned scope. The principal is derived
                // from transport authority; payloads carry no identity.
                // This never touches the ordinary session preference and
                // never overrides explicit session selection: it is a
                // convenience default snapshotted at WorkOrder creation.
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "preference_unavailable".to_string(),
                        message: "task model preference requires a daemon SQLite catalog"
                            .to_string(),
                    });
                };
                let principal_id = authority.principal_id().as_str().to_owned();
                let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                match store
                    .set_task_model_preference(
                        &principal_id,
                        connection_id.as_deref(),
                        model_id.as_deref(),
                        expected_revision,
                    )
                    .await
                {
                    Ok(pref) => Ok(CoreResponse::ApprovalPreference {
                        preference: approval_preference_to_dto(&pref),
                    }),
                    Err(codegg_core::approval::PreferenceError::Conflict { expected, current }) => {
                        Ok(CoreResponse::Error {
                            code: "preference_conflict".to_string(),
                            message: format!(
                                "stale preference revision: expected {expected}, current {current}"
                            ),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "preference_write_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            // ── Provider Reasoning Control M002 ──
            //
            // The daemon owns the durable extended-thinking selection. It
            // is principal-scoped: the principal comes from transport
            // authority, never from the request body, and the payload
            // carries no identity field.
            CoreRequest::ReasoningCapabilities => Ok(CoreResponse::ReasoningCapabilities {
                capabilities: self.reasoning_capabilities().clone(),
            }),
            CoreRequest::ReasoningPreferenceGet => {
                let principal_id = authority.principal_id().as_str().to_owned();
                match self.pool.clone() {
                    None => Ok(CoreResponse::ReasoningPreference {
                        preference: default_preference_dto(principal_id),
                    }),
                    Some(pool) => {
                        let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                        match store.get(&principal_id).await {
                            Ok(Some(pref)) => Ok(CoreResponse::ReasoningPreference {
                                preference: approval_preference_to_dto(&pref),
                            }),
                            Ok(None) => Ok(CoreResponse::ReasoningPreference {
                                preference: default_preference_dto(principal_id),
                            }),
                            Err(error) => Ok(CoreResponse::Error {
                                code: "preference_read_failed".to_string(),
                                message: error.to_string(),
                            }),
                        }
                    }
                }
            }
            CoreRequest::ReasoningPreferenceSet {
                selection,
                expected_revision,
            } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "preference_unavailable".to_string(),
                        message: "reasoning selection requires a daemon SQLite catalog".to_string(),
                    });
                };
                // A non-enumerated label is only accepted by a daemon that
                // advertised the open vocabulary. A daemon that has not
                // advertised it refuses the write with a typed error
                // rather than folding the label onto a known level.
                if let Some(crate::protocol::core::ReasoningOverride::Effort { level }) =
                    selection.as_ref()
                {
                    if let Err(reason) = self.check_reasoning_label(level) {
                        return Ok(CoreResponse::Error {
                            code: "reasoning_vocabulary_unsupported".to_string(),
                            message: reason,
                        });
                    }
                }
                let principal_id = authority.principal_id().as_str().to_owned();
                let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                match store
                    .set_reasoning_selection(&principal_id, selection.as_ref(), expected_revision)
                    .await
                {
                    Ok(pref) => Ok(CoreResponse::ReasoningPreference {
                        preference: approval_preference_to_dto(&pref),
                    }),
                    Err(codegg_core::approval::PreferenceError::Conflict { expected, current }) => {
                        Ok(CoreResponse::Error {
                            code: "preference_conflict".to_string(),
                            message: format!(
                                "stale preference revision: expected {expected}, current {current}"
                            ),
                        })
                    }
                    Err(codegg_core::approval::PreferenceError::Validation(message)) => {
                        Ok(CoreResponse::Error {
                            code: "invalid_reasoning_selection".to_string(),
                            message,
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "preference_write_failed".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::ExecutionPolicyGet { session_id } => {
                let principal_id = authority.principal_id().as_str().to_owned();
                let (mode, profile, network_intent, revision) = match self.pool.clone() {
                    None => (
                        codegg_core::approval::ApprovalMode::Interactive,
                        codegg_core::approval::SandboxProfile::WorkspaceWrite,
                        codegg_core::approval::NetworkIntent::LegacyUnrestricted,
                        None,
                    ),
                    Some(pool) => {
                        let store = codegg_core::approval::RuntimePreferenceStore::new(pool);
                        match store.get(&principal_id).await {
                            Ok(Some(pref)) => (
                                pref.effective_approval_mode(),
                                pref.effective_sandbox_profile(),
                                pref.effective_network_intent(),
                                Some(pref.revision.to_string()),
                            ),
                            Ok(None) => (
                                codegg_core::approval::ApprovalMode::Interactive,
                                codegg_core::approval::SandboxProfile::WorkspaceWrite,
                                codegg_core::approval::NetworkIntent::LegacyUnrestricted,
                                None,
                            ),
                            Err(error) => {
                                return Ok(CoreResponse::Error {
                                    code: "preference_read_failed".to_string(),
                                    message: error.to_string(),
                                });
                            }
                        }
                    }
                };
                let snapshot = codegg_core::approval::ExecutionPolicySnapshot::capture(
                    mode,
                    profile,
                    Some(principal_id.clone()),
                    session_id.clone(),
                    None,
                    revision,
                    None,
                )
                .with_network_intent(network_intent)
                .expect("captured principal network intent is a valid policy root");
                Ok(CoreResponse::ExecutionPolicy {
                    snapshot: execution_snapshot_to_dto(&snapshot),
                })
            }
            // ── Session Projections M2: Replay Protocol ──────────────────────
            _ => {
                tracing::warn!("Unhandled CoreRequest variant");
                Ok(CoreResponse::Error {
                    code: "unimplemented".to_string(),
                    message: "This request type is not yet implemented".to_string(),
                })
            }
        }
    }
}

/// The effective-default preference projection for a principal that has no
/// stored row yet.
fn default_preference_dto(principal_id: String) -> crate::protocol::core::RuntimePreferenceDto {
    crate::protocol::core::RuntimePreferenceDto {
        principal_id,
        approval_mode: crate::protocol::core::ApprovalModeDto::Interactive,
        sandbox_profile: crate::protocol::core::SandboxProfileDto::WorkspaceWrite,
        // A principal with no stored row has never opted into an offline
        // network boundary, so the legacy unrestricted behaviour applies.
        network_intent: crate::protocol::core::NetworkIntentDto::LegacyUnrestricted,
        revision: 0,
        updated_at_ms: chrono::Utc::now().timestamp_millis(),
        last_provider_connection_id: None,
        last_model_id: None,
        last_task_provider_connection_id: None,
        last_task_model_id: None,
        reasoning_selection: None,
    }
}

pub(crate) fn approval_preference_to_dto(
    pref: &codegg_core::approval::RuntimePreference,
) -> crate::protocol::core::RuntimePreferenceDto {
    crate::protocol::core::RuntimePreferenceDto {
        principal_id: pref.principal_id.clone(),
        approval_mode: match pref.effective_approval_mode() {
            codegg_core::approval::ApprovalMode::Interactive => {
                crate::protocol::core::ApprovalModeDto::Interactive
            }
            codegg_core::approval::ApprovalMode::Automatic => {
                crate::protocol::core::ApprovalModeDto::Automatic
            }
            codegg_core::approval::ApprovalMode::Yolo => {
                crate::protocol::core::ApprovalModeDto::Yolo
            }
        },
        sandbox_profile: match pref.effective_sandbox_profile() {
            codegg_core::approval::SandboxProfile::ReadOnly => {
                crate::protocol::core::SandboxProfileDto::ReadOnly
            }
            codegg_core::approval::SandboxProfile::WorkspaceWrite => {
                crate::protocol::core::SandboxProfileDto::WorkspaceWrite
            }
            codegg_core::approval::SandboxProfile::FullHost => {
                crate::protocol::core::SandboxProfileDto::FullHost
            }
        },
        network_intent: match pref.effective_network_intent() {
            codegg_core::approval::NetworkIntent::LegacyUnrestricted => {
                crate::protocol::core::NetworkIntentDto::LegacyUnrestricted
            }
            codegg_core::approval::NetworkIntent::OfflineRequired => {
                crate::protocol::core::NetworkIntentDto::OfflineRequired
            }
        },
        revision: pref.revision,
        updated_at_ms: pref.updated_at_ms,
        last_provider_connection_id: pref.last_provider_connection_id.clone(),
        last_model_id: pref.last_model_id.clone(),
        last_task_provider_connection_id: pref.last_task_provider_connection_id.clone(),
        last_task_model_id: pref.last_task_model_id.clone(),
        reasoning_selection: pref.reasoning_selection.clone(),
    }
}

/// M007: reviewer availability for the effective-policy snapshot.
///
/// The daemon owns the `[approval_reviewer]` config, so it — not the
/// frontend — decides whether `Automatic` can reach the reviewer. The
/// model id itself is not projected (frontends need availability, not
/// credentials-adjacent routing detail).
fn reviewer_availability() -> (bool, String, Option<String>) {
    let config = super::load_config_or_default();
    match config
        .approval_reviewer
        .as_ref()
        .and_then(|reviewer| reviewer.resolved_model())
    {
        Some(_) => (true, String::new(), Some("approval_reviewer".to_string())),
        None => {
            let detail = if config.approval_reviewer.is_some() {
                "reviewer model not configured ([approval_reviewer].model is absent)"
            } else {
                "no reviewer configured ([approval_reviewer] section absent)"
            };
            (false, detail.to_string(), None)
        }
    }
}

fn execution_snapshot_to_dto(
    snapshot: &codegg_core::approval::ExecutionPolicySnapshot,
) -> crate::protocol::core::ExecutionPolicySnapshotDto {
    let sandbox_profile = match snapshot.sandbox_profile() {
        codegg_core::approval::SandboxProfile::ReadOnly => {
            crate::protocol::core::SandboxProfileDto::ReadOnly
        }
        codegg_core::approval::SandboxProfile::WorkspaceWrite => {
            crate::protocol::core::SandboxProfileDto::WorkspaceWrite
        }
        codegg_core::approval::SandboxProfile::FullHost => {
            crate::protocol::core::SandboxProfileDto::FullHost
        }
    };
    // M005: obtained enforcement on the current host. Frontends render
    // `summary`/filesystem/network but never choose a stronger profile
    // without a daemon-authorized mode update.
    let enforcement = {
        // The host's real capability, over every registered backend. Naming
        // one backend's probe here would report "Landlock is Linux-only" on a
        // macOS host that is in fact fully contained.
        let capability = crate::security::sandbox::platform_sandbox_capability();
        let reason = capability.reason().map(str::to_string);
        let mut enforcement = crate::protocol::core::SandboxEnforcementDto::for_profile_on_host(
            sandbox_profile,
            capability.is_available(),
            reason,
        );
        if snapshot.network_intent() == codegg_core::approval::NetworkIntent::OfflineRequired {
            // The snapshot cannot report an obtained network boundary — that
            // fact belongs to a launch. It says so rather than implying one,
            // and the summary is rebuilt from the field so the two cannot
            // contradict each other.
            enforcement =
                enforcement
                    .with_network(crate::protocol::core::NetworkEnforcementDto::Unavailable {
                    reason:
                        "OfflineRequired is verified per child launch, not by the policy snapshot"
                            .into(),
                });
        }
        enforcement
    };
    let reviewer = reviewer_availability();
    crate::protocol::core::ExecutionPolicySnapshotDto {
        approval_mode: match snapshot.approval_mode() {
            codegg_core::approval::ApprovalMode::Interactive => {
                crate::protocol::core::ApprovalModeDto::Interactive
            }
            codegg_core::approval::ApprovalMode::Automatic => {
                crate::protocol::core::ApprovalModeDto::Automatic
            }
            codegg_core::approval::ApprovalMode::Yolo => {
                crate::protocol::core::ApprovalModeDto::Yolo
            }
        },
        sandbox_profile,
        network_intent: match snapshot.network_intent() {
            codegg_core::approval::NetworkIntent::LegacyUnrestricted => {
                crate::protocol::core::NetworkIntentDto::LegacyUnrestricted
            }
            codegg_core::approval::NetworkIntent::OfflineRequired => {
                crate::protocol::core::NetworkIntentDto::OfflineRequired
            }
        },
        principal_id: snapshot.principal_id().map(str::to_owned),
        session_id: snapshot.session_id().map(str::to_owned),
        agent_id: snapshot.agent_id().map(str::to_owned),
        policy_revision: snapshot.policy_revision().map(str::to_owned),
        // M007: daemon-resolved reviewer availability. A configured
        // reviewer model advertises a stable config id; otherwise the id
        // stays absent and frontends render Automatic as degraded.
        reviewer_config_id: reviewer.2,
        captured_at_ms: snapshot.captured_at_ms(),
        sandbox_enforcement: Some(enforcement),
        reviewer_available: reviewer.0,
        reviewer_detail: reviewer.1,
    }
}
