//! `Ops` request family for `CoreDaemon`.

use crate::error::AppError;
use crate::protocol::core::{CoreRequest, CoreResponse, SnippetErrorDto};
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
        let _ = (trusted_client_id, &authority, &authz_decision);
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
            // ── Presence and observation ──
            //
            // Presence is ephemeral and never authorizes. The gate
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
                // The gate above already enforced `audit.read`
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
                        // Self-describing audit-read event with the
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
                // The gate above already enforced `audit.read`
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
                        // Self-describing export event with digest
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
            CoreRequest::McpServersGet => {
                let Some(runtime) = self.deps.search_runtime.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "mcp_unavailable".into(),
                        message: "daemon MCP service is unavailable".into(),
                    });
                };
                let Some(service) = runtime.mcp() else {
                    return Ok(CoreResponse::Error {
                        code: "mcp_unavailable".into(),
                        message: "daemon MCP service is unavailable".into(),
                    });
                };
                let service = service.read().await;
                let (summaries, total_count) = service.server_summaries();
                let servers = summaries
                    .into_iter()
                    .map(|server| crate::protocol::core::McpServerDto {
                        name: server.name,
                        origin: match server.origin {
                            crate::mcp::McpServerOrigin::Configured => {
                                crate::protocol::core::McpServerOriginDto::Configured
                            }
                            crate::mcp::McpServerOrigin::Plugin {
                                plugin_id,
                                plugin_version,
                            } => crate::protocol::core::McpServerOriginDto::Plugin {
                                plugin_id,
                                plugin_version,
                            },
                        },
                        status: match server.status {
                            crate::mcp::McpServerStatus::Disabled => {
                                crate::protocol::core::McpServerStatusDto::Disabled
                            }
                            crate::mcp::McpServerStatus::Disconnected => {
                                crate::protocol::core::McpServerStatusDto::Disconnected
                            }
                            crate::mcp::McpServerStatus::Connecting => {
                                crate::protocol::core::McpServerStatusDto::Connecting
                            }
                            crate::mcp::McpServerStatus::Connected => {
                                crate::protocol::core::McpServerStatusDto::Connected
                            }
                            crate::mcp::McpServerStatus::Error(message) => {
                                crate::protocol::core::McpServerStatusDto::Error(message)
                            }
                        },
                        tool_count: server.tool_count,
                    })
                    .collect();
                Ok(CoreResponse::McpServers {
                    snapshot: crate::protocol::core::McpServerListDto {
                        servers,
                        total_count,
                    },
                })
            }
            CoreRequest::SnippetList => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(snippet_failure(SnippetErrorDto::Unavailable {
                        message: "snippets unavailable".to_string(),
                    }));
                };
                match codegg_core::storage::snippets::SnippetStore::new(pool)
                    .list()
                    .await
                {
                    Ok(snippets) => Ok(CoreResponse::SnippetList {
                        snippets: snippets.into_iter().map(snippet_to_dto).collect(),
                    }),
                    Err(error) => Ok(snippet_failure(snippet_error_to_dto(error))),
                }
            }
            CoreRequest::SnippetUpsert { request } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(snippet_failure(SnippetErrorDto::Unavailable {
                        message: "snippets unavailable".to_string(),
                    }));
                };
                let input = codegg_core::storage::snippets::SnippetUpsert {
                    id: request.id,
                    description: request.description,
                    command: request.command,
                    tag: request.tag,
                    output: request.output,
                    folders: request.folders,
                    favorite: request.favorite,
                    request_id: Some(request_id.to_string()),
                };
                match codegg_core::storage::snippets::SnippetStore::new(pool)
                    .upsert(input, request.expected_revision)
                    .await
                {
                    Ok(snippet) => Ok(CoreResponse::SnippetUpsert {
                        snippet: snippet_to_dto(snippet),
                    }),
                    Err(error) => Ok(snippet_failure(snippet_error_to_dto(error))),
                }
            }
            CoreRequest::SnippetDelete { request } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(snippet_failure(SnippetErrorDto::Unavailable {
                        message: "snippets unavailable".to_string(),
                    }));
                };
                match codegg_core::storage::snippets::SnippetStore::new(pool)
                    .delete(&request.id, request.expected_revision)
                    .await
                {
                    Ok(snippet) => Ok(CoreResponse::SnippetDelete {
                        snippet: snippet_to_dto(snippet),
                    }),
                    Err(error) => Ok(snippet_failure(snippet_error_to_dto(error))),
                }
            }
            CoreRequest::SnippetImport { request } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(snippet_library_unavailable());
                };
                let store = codegg_core::storage::snippets::SnippetStore::new(pool);
                match codegg_core::storage::snippets::interop::import_library(
                    &store,
                    std::path::Path::new(&request.path),
                    &request.origin_library,
                )
                .await
                {
                    Ok(report) => Ok(CoreResponse::SnippetImport {
                        report: snippet_import_report_to_dto(report),
                    }),
                    Err(error) => Ok(snippet_library_failure_dto(error)),
                }
            }
            CoreRequest::SnippetExport { request } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(snippet_library_unavailable());
                };
                let Some(checkouts) = self.snippet_checkout_roots().await else {
                    return Ok(snippet_library_unavailable());
                };
                let store = codegg_core::storage::snippets::SnippetStore::new(pool);
                match codegg_core::storage::snippets::interop::export_library(
                    &store,
                    std::path::Path::new(&request.path),
                    request.overwrite,
                    &checkouts,
                )
                .await
                {
                    Ok(report) => Ok(CoreResponse::SnippetExport {
                        report: snippet_export_report_to_dto(report),
                    }),
                    Err(error) => Ok(snippet_library_failure_dto(error)),
                }
            }
            // ── Approval / Sandbox / Policy ──
            //
            // Principal-scoped daemon-owned preferences. The principal is
            // derived from transport authority; payloads carry no identity.
            // Mode changes never override explicit deny or project/admin
            // ceilings (deny/ceiling enforcement lives in the router and
            // Policy wiring, not in this persistence seam).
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
                    Ok(pref) => {
                        self.live_policy.publish(&principal_id, &pref);
                        Ok(CoreResponse::ApprovalPreference {
                            preference: approval_preference_to_dto(&pref),
                        })
                    }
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
                    Ok(pref) => {
                        self.live_policy.publish(&principal_id, &pref);
                        Ok(CoreResponse::ApprovalPreference {
                            preference: approval_preference_to_dto(&pref),
                        })
                    }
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
                    Ok(pref) => {
                        self.live_policy.publish(&principal_id, &pref);
                        Ok(CoreResponse::ApprovalPreference {
                            preference: approval_preference_to_dto(&pref),
                        })
                    }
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
                // Validate every named dimension before writing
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
                    Ok(pref) => {
                        self.live_policy.publish(&principal_id, &pref);
                        Ok(CoreResponse::ApprovalPreference {
                            preference: approval_preference_to_dto(&pref),
                        })
                    }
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
                // Task-composer model preference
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
            // ── Provider reasoning control ──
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
            CoreRequest::ModelFavoritesGet => {
                let principal_id = authority.principal_id().as_str().to_owned();
                match self.pool.clone() {
                    None => Ok(CoreResponse::ModelFavorites {
                        favorites: Vec::new(),
                        revision: 0,
                    }),
                    Some(pool) => {
                        let store = codegg_core::approval::ModelFavoriteStore::new(pool);
                        match store.get(&principal_id).await {
                            Ok(state) => Ok(CoreResponse::ModelFavorites {
                                favorites: state
                                    .favorites
                                    .iter()
                                    .map(model_favorite_to_dto)
                                    .collect(),
                                revision: state.revision,
                            }),
                            Err(error) => Ok(CoreResponse::Error {
                                code: "preference_read_failed".to_string(),
                                message: error.to_string(),
                            }),
                        }
                    }
                }
            }
            CoreRequest::ModelFavoritesSet {
                favorites,
                expected_revision,
            } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "preference_unavailable".to_string(),
                        message: "model favorites require a daemon SQLite catalog".to_string(),
                    });
                };
                let principal_id = authority.principal_id().as_str().to_owned();
                let store = codegg_core::approval::ModelFavoriteStore::new(pool);
                let favorites: Vec<codegg_core::approval::ModelFavorite> =
                    favorites.into_iter().map(model_favorite_from_dto).collect();
                match store
                    .set(&principal_id, &favorites, expected_revision)
                    .await
                {
                    Ok(state) => Ok(CoreResponse::ModelFavorites {
                        favorites: state.favorites.iter().map(model_favorite_to_dto).collect(),
                        revision: state.revision,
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
                            code: "invalid_model_favorites".to_string(),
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
    async fn snippet_checkout_roots(&self) -> Option<Vec<std::path::PathBuf>> {
        let records = self.workspaces.list(true).await.ok()?;
        let mut roots: Vec<std::path::PathBuf> = records
            .iter()
            .filter(|record| record.target.is_local())
            .map(|record| record.canonical_root.clone())
            .collect();
        roots.extend(
            self.worktree_service
                .list_authority_candidates()
                .await
                .ok()?
                .into_iter()
                .map(|record| record.path),
        );
        Some(roots)
    }
}

fn snippet_failure(error: crate::protocol::core::SnippetErrorDto) -> CoreResponse {
    CoreResponse::SnippetFailure { error }
}

fn snippet_to_dto(
    snippet: codegg_core::storage::snippets::Snippet,
) -> crate::protocol::core::SnippetDto {
    crate::protocol::core::SnippetDto {
        id: snippet.id,
        description: snippet.description,
        command: snippet.command,
        tag: snippet.tag,
        output: snippet.output,
        folders: snippet.folders,
        favorite: snippet.favorite,
        created_at: snippet.created_at,
        updated_at: snippet.updated_at,
        device_id: snippet.device_id,
        deleted: snippet.deleted,
        revision: snippet.revision,
    }
}

fn snippet_error_to_dto(
    error: codegg_core::storage::snippets::SnippetError,
) -> crate::protocol::core::SnippetErrorDto {
    use crate::protocol::core::SnippetErrorDto as WireError;
    use codegg_core::storage::snippets::SnippetError as StoreError;
    match error {
        StoreError::DescriptionBound { max_bytes } => WireError::DescriptionBound { max_bytes },
        StoreError::CommandBound { max_bytes } => WireError::CommandBound { max_bytes },
        StoreError::TagCountBound { max_tags } => WireError::TagCountBound { max_tags },
        StoreError::TagBound { max_bytes } => WireError::TagBound { max_bytes },
        StoreError::RecordCountBound { max_records } => WireError::RecordCountBound { max_records },
        StoreError::TotalCommandBytesBound { max_bytes } => {
            WireError::TotalCommandBytesBound { max_bytes }
        }
        StoreError::RevisionConflict {
            id,
            expected,
            current,
        } => WireError::RevisionConflict {
            id,
            expected,
            current,
        },
        StoreError::CreateWithRevision => WireError::CreateWithRevision,
        StoreError::RequestIdConflict => WireError::Unavailable {
            message: "snippets unavailable".to_string(),
        },
        StoreError::RevisionOutOfRange => WireError::RevisionOutOfRange,
        StoreError::RevisionExhausted => WireError::RevisionExhausted,
        StoreError::NotFound { id } => WireError::NotFound { id },
        StoreError::AlreadyDeleted { id } => WireError::AlreadyDeleted { id },
        StoreError::AmbiguousDescription { description, ids } => {
            WireError::AmbiguousDescription { description, ids }
        }
        StoreError::CorruptRecord(_) | StoreError::Database(_) | StoreError::Encoding(_) => {
            WireError::Unavailable {
                message: "snippets unavailable".to_string(),
            }
        }
    }
}

const MAX_WIRE_REFUSAL_NAME_BYTES: usize = 256;
const MAX_WIRE_REFUSAL_MESSAGE_BYTES: usize = 1024;
const MAX_WIRE_LIBRARY_FAILURE_BYTES: usize = 1024;

fn snippet_library_unavailable() -> CoreResponse {
    CoreResponse::SnippetLibraryFailure {
        code: "unavailable".to_string(),
        message: "snippets unavailable".to_string(),
    }
}

fn snippet_library_failure_dto(
    error: codegg_core::storage::snippets::interop::InteropError,
) -> CoreResponse {
    use codegg_core::snippet_codec::CodecError;
    use codegg_core::storage::snippets::interop::InteropError;
    let code = match &error {
        InteropError::MissingPath => "missing_path",
        InteropError::RelativePath(_) => "relative_path",
        InteropError::InsideCheckout { .. } => "inside_checkout",
        InteropError::Codec(CodecError::Read { .. }) => "read",
        InteropError::Codec(CodecError::InvalidToml { .. }) => "invalid_toml",
        InteropError::Codec(CodecError::MixedContainer) => "mixed_container",
        InteropError::Codec(CodecError::InvalidLibrary { .. }) => "invalid_library",
        InteropError::Codec(CodecError::OverwriteRefused { .. }) => "overwrite_refused",
        InteropError::Codec(CodecError::Write { .. }) => "write",
        InteropError::Codec(CodecError::Serialize { .. }) => "serialize",
        InteropError::Store(_) => "store",
    };
    CoreResponse::SnippetLibraryFailure {
        code: code.to_string(),
        message: bound_wire_text(error.to_string(), MAX_WIRE_LIBRARY_FAILURE_BYTES),
    }
}

fn snippet_import_report_to_dto(
    report: codegg_core::storage::snippets::interop::ImportReport,
) -> crate::protocol::core::SnippetImportReportDto {
    crate::protocol::core::SnippetImportReportDto {
        path: report.path.display().to_string(),
        imported: u32::try_from(report.imported).unwrap_or(u32::MAX),
        skipped: u32::try_from(report.skipped).unwrap_or(u32::MAX),
        refused: u32::try_from(report.refused_total).unwrap_or(u32::MAX),
        refusals: report
            .refusals
            .into_iter()
            .map(|refusal| crate::protocol::core::SnippetImportRefusalDto {
                name: bound_wire_text(refusal.name, MAX_WIRE_REFUSAL_NAME_BYTES),
                field: refusal.field.as_str().to_string(),
                message: bound_wire_text(refusal.message, MAX_WIRE_REFUSAL_MESSAGE_BYTES),
            })
            .collect(),
        omitted_refusals: u32::try_from(report.omitted_refusals).unwrap_or(u32::MAX),
    }
}

fn snippet_export_report_to_dto(
    report: codegg_core::storage::snippets::interop::ExportReport,
) -> crate::protocol::core::SnippetExportReportDto {
    crate::protocol::core::SnippetExportReportDto {
        path: report.path.display().to_string(),
        records: u32::try_from(report.records).unwrap_or(u32::MAX),
        folders: u32::try_from(report.folders).unwrap_or(u32::MAX),
    }
}

fn bound_wire_text(mut text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("...");
    text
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

fn model_favorite_to_dto(
    favorite: &codegg_core::approval::ModelFavorite,
) -> crate::protocol::core::ModelFavoriteDto {
    crate::protocol::core::ModelFavoriteDto {
        connection_id: favorite.connection_id.clone(),
        model_id: favorite.model_id.clone(),
        reasoning: favorite.reasoning.clone(),
    }
}

fn model_favorite_from_dto(
    favorite: crate::protocol::core::ModelFavoriteDto,
) -> codegg_core::approval::ModelFavorite {
    codegg_core::approval::ModelFavorite {
        connection_id: favorite.connection_id,
        model_id: favorite.model_id,
        reasoning: favorite.reasoning,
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

/// Reviewer availability for the effective-policy snapshot.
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
    // Obtained enforcement on the current host. Frontends render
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
        // Daemon-resolved reviewer availability. A configured
        // reviewer model advertises a stable config id; otherwise the id
        // stays absent and frontends render Automatic as degraded.
        reviewer_config_id: reviewer.2,
        captured_at_ms: snapshot.captured_at_ms(),
        sandbox_enforcement: Some(enforcement),
        reviewer_available: reviewer.0,
        reviewer_detail: reviewer.1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_core::snippet_codec::CodecError;
    use codegg_core::storage::snippets::interop::{
        ImportReport, InteropError, RefusedSnippet, ReportField,
    };

    fn code_and_message(response: CoreResponse) -> (String, String) {
        let CoreResponse::SnippetLibraryFailure { code, message } = response else {
            panic!("expected a library failure");
        };
        (code, message)
    }

    #[test]
    fn every_library_failure_names_its_own_code() {
        let cases = [
            (
                CodecError::Read {
                    path: "/tmp/a".into(),
                    detail: "missing".into(),
                },
                "read",
            ),
            (
                CodecError::InvalidToml {
                    detail: "bad".into(),
                },
                "invalid_toml",
            ),
            (CodecError::MixedContainer, "mixed_container"),
            (
                CodecError::InvalidLibrary {
                    detail: "shape".into(),
                },
                "invalid_library",
            ),
            (
                CodecError::OverwriteRefused {
                    path: "/tmp/b".into(),
                },
                "overwrite_refused",
            ),
            (
                CodecError::Write {
                    path: "/tmp/c".into(),
                    detail: "denied".into(),
                },
                "write",
            ),
            (
                CodecError::Serialize {
                    detail: "bad".into(),
                },
                "serialize",
            ),
        ];
        for (error, expected) in cases {
            let sentence = error.to_string();
            let (code, message) =
                code_and_message(snippet_library_failure_dto(InteropError::Codec(error)));
            assert_eq!(code, expected);
            assert_eq!(
                message, sentence,
                "a file-level sentence is carried verbatim"
            );
        }
        let (code, message) =
            code_and_message(snippet_library_failure_dto(InteropError::MissingPath));
        assert_eq!(code, "missing_path");
        assert!(message.contains("needs a file path"), "{message}");
        let (code, _) = code_and_message(snippet_library_failure_dto(InteropError::RelativePath(
            "/x".into(),
        )));
        assert_eq!(code, "relative_path");
        let (code, _) =
            code_and_message(snippet_library_failure_dto(InteropError::InsideCheckout {
                path: "/x/y".into(),
                root: "/x".into(),
            }));
        assert_eq!(code, "inside_checkout");
    }

    #[test]
    fn a_wire_string_is_clamped_on_a_character_boundary() {
        let exact = "a".repeat(8);
        assert_eq!(bound_wire_text(exact.clone(), 8), exact);
        let clamped = bound_wire_text("é".repeat(100), 9);
        assert_eq!(clamped, "éééé...");
    }

    #[test]
    fn a_report_clamps_each_row_and_keeps_exact_counts() {
        let report = ImportReport {
            path: "/tmp/lib.toml".into(),
            imported: 1,
            skipped: 0,
            refused_total: 2,
            refusals: vec![RefusedSnippet {
                name: "n".repeat(400),
                field: ReportField::Command,
                message: "m".repeat(2000),
            }],
            omitted_refusals: 1,
        };
        let dto = snippet_import_report_to_dto(report);
        assert_eq!(dto.path, "/tmp/lib.toml");
        assert_eq!(dto.imported, 1);
        assert_eq!(dto.refused, 2);
        assert_eq!(dto.omitted_refusals, 1);
        assert_eq!(dto.refusals[0].field, "command");
        assert!(dto.refusals[0].name.len() <= MAX_WIRE_REFUSAL_NAME_BYTES + 3);
        assert!(dto.refusals[0].message.len() <= MAX_WIRE_REFUSAL_MESSAGE_BYTES + 3);
    }
}
