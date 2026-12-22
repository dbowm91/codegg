use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::mpsc;

use crate::error::AppError;
use crate::protocol::core::{
    CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope, SnippetDeleteDto,
    SnippetDto, SnippetErrorDto, SnippetExportDto, SnippetExportReportDto, SnippetImportDto,
    SnippetImportReportDto, SnippetUpsertDto, PROTOCOL_VERSION,
};

pub mod attention;
pub mod checkout_mediation;
pub mod client_registry;
pub mod daemon;
pub mod daemon_assets;
pub mod daemon_bootstrap;
pub mod daemon_commands;
pub mod daemon_construct;
pub mod daemon_continuation;
pub mod daemon_control;
pub mod daemon_debug;
pub mod daemon_documents;
pub mod daemon_editor_inline;
pub mod daemon_family;
pub mod daemon_git;
pub mod daemon_git_commit_message;
pub mod daemon_goals;
pub mod daemon_human_shell;
pub mod daemon_jobs;
pub mod daemon_lsp;
pub mod daemon_lsp_completion;
pub mod daemon_ops;
pub mod daemon_plugins;
pub mod daemon_project_init;
pub mod daemon_projection;
pub mod daemon_projects;
pub mod daemon_providers;
pub mod daemon_queue_delivery;
pub mod daemon_reads;
pub mod daemon_refresh;
pub mod daemon_repos;
pub mod daemon_scratch;
pub mod daemon_sessions;
pub mod daemon_shutdown;
pub mod daemon_skills;
pub mod daemon_team;
pub mod daemon_turns;
pub mod daemon_work_orders;
pub mod daemon_workspace_dashboard;
pub mod daemon_workspace_files;
pub mod daemon_workspace_trash;
pub mod eggpool;
pub mod event_log;
pub mod global_agent_authority;
pub mod instance;
pub mod lsp_diagnostics_store;
pub mod lsp_preview_store;
pub mod node_telemetry;
pub mod notification;
pub mod process_admission;
pub mod project_activation;
pub mod project_init;
pub mod provider_connections;
pub mod provider_qualification;
pub mod remote_execution;
pub mod remote_hosts;
pub mod remote_targets;
pub mod repos_activity;
pub mod runtime_deps;
pub mod scratch_sweep;
pub mod security_review_store;
pub mod session_launch;
pub mod session_runtime;
pub mod session_selection;
pub mod session_summary;
pub mod session_tool_contracts;
pub mod transport;
pub mod work_order_coordinator;
pub mod worktree_session_bindings;
pub mod writer_fence;
pub mod writer_permit;

const CORE_EVENT_CHANNEL_CAPACITY: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetClientResult<T> {
    Success(T),
    Refused(SnippetErrorDto),
    Unavailable { code: String, message: String },
}

fn snippet_failure_result<T>(error: SnippetErrorDto) -> SnippetClientResult<T> {
    if let SnippetErrorDto::Unavailable { message } = &error {
        return SnippetClientResult::Unavailable {
            code: "snippet_unavailable".to_string(),
            message: message.clone(),
        };
    }
    SnippetClientResult::Refused(error)
}

fn unexpected_snippet_response<T>(
    response: &CoreResponse,
    message: &str,
) -> SnippetClientResult<T> {
    if let CoreResponse::SnippetFailure { error } = response {
        return snippet_failure_result(error.clone());
    }
    if let CoreResponse::Error { code, message } = response {
        return SnippetClientResult::Unavailable {
            code: code.clone(),
            message: message.clone(),
        };
    }
    SnippetClientResult::Unavailable {
        code: "unexpected_response".to_string(),
        message: message.to_string(),
    }
}

/// The answer to a library import or export. A refused file is a failure,
/// never an empty report, so a frontend cannot paint it as an empty corpus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetLibraryClientResult<T> {
    Success(T),
    Failed { code: String, message: String },
}

fn unexpected_snippet_library_response<T>(
    response: &CoreResponse,
    message: &str,
) -> SnippetLibraryClientResult<T> {
    if let CoreResponse::SnippetLibraryFailure { code, message } = response {
        return SnippetLibraryClientResult::Failed {
            code: code.clone(),
            message: message.clone(),
        };
    }
    if let CoreResponse::Error { code, message } = response {
        return SnippetLibraryClientResult::Failed {
            code: code.clone(),
            message: message.clone(),
        };
    }
    SnippetLibraryClientResult::Failed {
        code: "unexpected_response".to_string(),
        message: message.to_string(),
    }
}
pub(crate) fn load_config_or_default() -> crate::config::schema::Config {
    crate::config::schema::Config::load().unwrap_or_else(|error| {
        tracing::warn!(error = %error, "failed to load config; using defaults");
        crate::config::schema::Config::default()
    })
}

#[async_trait]
// Stable >=1.99 flags the #[must_use] injected by the async-trait expansion
// (the desugared future is already must_use). Suppressed at the macro site;
// no behavior change.
#[allow(clippy::double_must_use)]
pub trait CoreClient: Send + Sync {
    async fn request(
        &self,
        request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError>;
    async fn list_snippets(
        &self,
        request_id: String,
    ) -> Result<SnippetClientResult<Vec<SnippetDto>>, AppError> {
        let response = self
            .request(crate::core::new_request(
                request_id,
                CoreRequest::SnippetList,
            ))
            .await?;
        if let CoreResponse::SnippetList { snippets } = &response {
            return Ok(SnippetClientResult::Success(snippets.clone()));
        }
        Ok(unexpected_snippet_response(
            &response,
            "daemon did not return a snippet list",
        ))
    }
    async fn upsert_snippet(
        &self,
        request_id: String,
        request: SnippetUpsertDto,
    ) -> Result<SnippetClientResult<SnippetDto>, AppError> {
        let response = self
            .request(crate::core::new_request(
                request_id,
                CoreRequest::SnippetUpsert { request },
            ))
            .await?;
        if let CoreResponse::SnippetUpsert { snippet } = &response {
            return Ok(SnippetClientResult::Success(snippet.clone()));
        }
        Ok(unexpected_snippet_response(
            &response,
            "daemon did not return a snippet write result",
        ))
    }
    async fn delete_snippet(
        &self,
        request_id: String,
        request: SnippetDeleteDto,
    ) -> Result<SnippetClientResult<SnippetDto>, AppError> {
        let response = self
            .request(crate::core::new_request(
                request_id,
                CoreRequest::SnippetDelete { request },
            ))
            .await?;
        if let CoreResponse::SnippetDelete { snippet } = &response {
            return Ok(SnippetClientResult::Success(snippet.clone()));
        }
        Ok(unexpected_snippet_response(
            &response,
            "daemon did not return a snippet delete result",
        ))
    }
    async fn import_snippet_library(
        &self,
        request_id: String,
        request: SnippetImportDto,
    ) -> Result<SnippetLibraryClientResult<SnippetImportReportDto>, AppError> {
        let response = self
            .request(crate::core::new_request(
                request_id,
                CoreRequest::SnippetImport { request },
            ))
            .await?;
        if let CoreResponse::SnippetImport { report } = &response {
            return Ok(SnippetLibraryClientResult::Success(report.clone()));
        }
        Ok(unexpected_snippet_library_response(
            &response,
            "daemon did not return a snippet import report",
        ))
    }
    async fn export_snippet_library(
        &self,
        request_id: String,
        request: SnippetExportDto,
    ) -> Result<SnippetLibraryClientResult<SnippetExportReportDto>, AppError> {
        let response = self
            .request(crate::core::new_request(
                request_id,
                CoreRequest::SnippetExport { request },
            ))
            .await?;
        if let CoreResponse::SnippetExport { report } = &response {
            return Ok(SnippetLibraryClientResult::Success(report.clone()));
        }
        Ok(unexpected_snippet_library_response(
            &response,
            "daemon did not return a snippet export report",
        ))
    }
    fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>>;
    /// Loss-aware event stream for clients that can surface transport gaps.
    /// Adapters without transport gap reporting inherit the ordinary stream.
    fn subscribe_loss_aware(&self) -> mpsc::Receiver<codegg_client::ClientEvent> {
        let (tx, rx) = mpsc::channel(CORE_EVENT_CHANNEL_CAPACITY);
        let mut events = self.subscribe();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if tx
                    .send(codegg_client::ClientEvent::Event(Box::new(event)))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            let _ = tx.send(codegg_client::ClientEvent::Closed).await;
        });
        rx
    }
    /// Connection identity used to fence asynchronous request results.
    /// In-process clients have one stable connection for their lifetime.
    fn connection_generation(&self) -> u64 {
        0
    }
    /// Narrow this connection to a session-scoped event filter.
    ///
    /// The handshake subscription uses `session_id: None`, which the daemon
    /// treats as *global only* — it matches just the events that carry no
    /// session id. Turn lifecycle events always carry one, so without this a
    /// client never receives `TurnStarted`/`TurnCompleted` and cannot tell a
    /// finished turn from a running one.
    ///
    /// Filters accumulate per connection, so calling this narrows delivery
    /// without disturbing anything already subscribed.
    async fn subscribe_session_events(
        &self,
        _session_id: String,
        _from_event_seq: Option<u64>,
    ) -> Result<(), AppError> {
        // Clients whose transport does not model session-scoped filters (and
        // in-process cores that deliver through the local bus) keep their
        // existing behaviour.
        Ok(())
    }
}

/// In-process core client. Now delegates to CoreDaemon.
/// Kept for backward compatibility with embedded/inproc mode.
/// New code should use CoreDaemon directly or socket transport.
#[derive(Clone, Default)]
pub struct InprocCoreClient {
    daemon: Option<Arc<daemon::CoreDaemon>>,
    pub pool: Option<sqlx::SqlitePool>,
}

impl InprocCoreClient {
    /// Construct from a bundled [`runtime_deps::CoreRuntimeDeps`].
    pub fn with_deps(
        deps: runtime_deps::CoreRuntimeDeps,
        config: crate::config::schema::Config,
    ) -> Self {
        let memory_auto_consolidate = config
            .experimental
            .as_ref()
            .and_then(|experimental| experimental.memory_auto_consolidate)
            .unwrap_or(false);
        let deps = deps.with_memory_auto_consolidate(memory_auto_consolidate);
        let pool = deps.pool.clone();
        let daemon = Arc::new(daemon::CoreDaemon::with_deps(deps));
        // The in-process daemon owns its fanout wake.
        daemon.attach_idle_wake();
        Self {
            daemon: Some(daemon),
            pool,
        }
    }

    /// Initialize durable daemon state before serving requests.
    ///
    /// Every transport, including the hidden stdio transport used by local
    /// process isolation, must run the same workspace hydration and job
    /// generation recovery sequence. Canonical order lives in
    /// `CoreDaemon::initialize_recovery_sequence`
    /// (`src/core/daemon_bootstrap.rs`); this is a thin delegate so there is
    /// exactly one bootstrap implementation.
    pub async fn initialize_recovery(&self) -> Result<(), AppError> {
        if let Some(daemon) = &self.daemon {
            daemon.initialize_recovery_sequence().await?;
        }
        Ok(())
    }

    pub async fn shutdown_jobs(&self) {
        if let Some(daemon) = &self.daemon {
            daemon.shutdown_jobs().await;
        }
    }

    /// Legacy constructor for backward compatibility. Prefer `with_deps`.
    pub fn new(
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
        memory_store: Option<Arc<crate::memory::MemoryStore>>,
        pool: Option<sqlx::SqlitePool>,
        config: crate::config::schema::Config,
        lsp_service: Option<Arc<crate::lsp::service::LspService>>,
    ) -> Self {
        let mut deps =
            runtime_deps::CoreRuntimeDeps::new(pool.clone(), subagent_pool, memory_store);
        if let Some(svc) = lsp_service {
            deps = deps.with_lsp_service(svc);
        }
        Self::with_deps(deps, config)
    }
}

/// Publish a `GoalUpdated` bus event so the TUI (and any remote
/// subscribers) can reflect the latest goal state. Always pair with a
/// successful goal store write.
fn publish_goal_updated(session_id: &str, goal: Option<crate::goal::model::Goal>) {
    let snap = goal.map(|g| g.to_snapshot());
    crate::bus::global::GlobalEventBus::publish(crate::bus::events::AppEvent::GoalUpdated {
        session_id: session_id.to_string(),
        goal: Box::new(snap),
    });
}

#[async_trait]
impl CoreClient for InprocCoreClient {
    async fn request(
        &self,
        request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError> {
        match &self.daemon {
            Some(daemon) => daemon.handle_request(request).await,
            None => Ok(CoreResponse::Error {
                code: "not_initialized".to_string(),
                message: "CoreDaemon not initialized".to_string(),
            }),
        }
    }

    fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
        let (tx, rx) = mpsc::channel(CORE_EVENT_CHANNEL_CAPACITY);

        if let Some(ref daemon) = self.daemon {
            let mut event_rx = daemon.event_log.subscribe();
            tokio::spawn(async move {
                while let Ok(event) = event_rx.recv().await {
                    if tx.send(event).await.is_err() {
                        break;
                    }
                }
            });
        } else {
            tokio::spawn(async move {
                let mut bus_rx = crate::bus::global::GlobalEventBus::subscribe();
                let mut seq: u64 = 1;
                loop {
                    match bus_rx.recv().await {
                        Ok(event) => {
                            let app_event_session_id = app_event_session_scope(&event);
                            if let Some(core_event) = map_app_event_to_core_event(event) {
                                let (env_session_id, env_turn_id) = match &core_event {
                                    CoreEvent::TodoListUpdated { session_id, .. } => {
                                        (Some(session_id.clone()), None)
                                    }
                                    CoreEvent::PermissionPending {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), turn_id.clone()),
                                    CoreEvent::QuestionPending {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), turn_id.clone()),
                                    CoreEvent::TurnStarted {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), Some(turn_id.clone())),
                                    CoreEvent::TurnTextDelta {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), Some(turn_id.clone())),
                                    CoreEvent::TurnReasoningDelta {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), Some(turn_id.clone())),
                                    CoreEvent::ToolStarted {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), turn_id.clone()),
                                    CoreEvent::ToolCompleted {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), turn_id.clone()),
                                    CoreEvent::TurnCompleted {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), Some(turn_id.clone())),
                                    CoreEvent::TurnFailed {
                                        session_id,
                                        turn_id,
                                        ..
                                    } => (Some(session_id.clone()), turn_id.clone()),
                                    CoreEvent::Error { .. } => (app_event_session_id, None),
                                    _ => (None, None),
                                };
                                let envelope = EventEnvelope {
                                    protocol_version: PROTOCOL_VERSION,
                                    event_seq: seq,
                                    timestamp_ms: chrono::Utc::now().timestamp_millis(),
                                    session_id: env_session_id,
                                    turn_id: env_turn_id,
                                    payload: core_event,
                                };
                                seq = seq.saturating_add(1);
                                if tx.send(envelope).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            tracing::warn!("Core event bus lagged, {} events dropped", n);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            break;
                        }
                    }
                }
            });
        }

        rx
    }
}

pub(crate) fn app_event_session_scope(event: &crate::bus::events::AppEvent) -> Option<String> {
    match event {
        crate::bus::events::AppEvent::Error { session_id, .. } => session_id.clone(),
        _ => None,
    }
}

pub(crate) fn core_event_metadata(
    event: &crate::protocol::core::CoreEvent,
) -> (Option<String>, Option<String>) {
    use crate::protocol::core::CoreEvent;
    match event {
        CoreEvent::TurnStarted {
            session_id,
            turn_id,
        } => (Some(session_id.clone()), Some(turn_id.clone())),
        CoreEvent::TurnTextDelta {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), Some(turn_id.clone())),
        CoreEvent::TurnReasoningDelta {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), Some(turn_id.clone())),
        CoreEvent::ToolStarted {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), turn_id.clone()),
        CoreEvent::ToolCompleted {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), turn_id.clone()),
        CoreEvent::TodoListUpdated { session_id, .. } => (Some(session_id.clone()), None),
        CoreEvent::PermissionPending {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), turn_id.clone()),
        CoreEvent::QuestionPending {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), turn_id.clone()),
        CoreEvent::TurnCompleted {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), Some(turn_id.clone())),
        CoreEvent::TurnFailed {
            session_id,
            turn_id,
            ..
        } => (Some(session_id.clone()), turn_id.clone()),
        CoreEvent::SessionUpdated { session_id, .. } => (Some(session_id.clone()), None),
        CoreEvent::SubagentStarted { session_id, .. }
        | CoreEvent::SubagentProgress { session_id, .. }
        | CoreEvent::SubagentCompleted { session_id, .. }
        | CoreEvent::SubagentFailed { session_id, .. } => (Some(session_id.clone()), None),
        CoreEvent::AgentRunUpserted { session_id, .. }
        | CoreEvent::AgentRunProgress { session_id, .. }
        | CoreEvent::AgentRunTerminal { session_id, .. }
        | CoreEvent::AgentRunControlUpdated { session_id, .. }
        | CoreEvent::WorktreeUpserted { session_id, .. }
        | CoreEvent::AgentRunGroupUpserted { session_id, .. }
        | CoreEvent::ConvergenceUpserted { session_id, .. } => (Some(session_id.clone()), None),
        // The published plan is session-scoped, so the event
        // log attributes it to the session that owns it.
        CoreEvent::WorkPlanUpdated { session_id, .. } => (Some(session_id.clone()), None),
        CoreEvent::AttentionNotification { session_id, .. } => (Some(session_id.clone()), None),
        CoreEvent::PluginUiEffect { envelope } => (envelope.session_id.clone(), None),
        CoreEvent::ToolProgramCompleted { session_id, .. }
        | CoreEvent::ToolProgramFailed { session_id, .. }
        | CoreEvent::ToolProgramUpdated { session_id, .. } => (session_id.clone(), None),
        _ => (None, None),
    }
}

/// Re-construct a `CoreEvent` with a new `turn_id`. Variants that carry
/// `turn_id` as a `String` (e.g. `TurnTextDelta`) are immutable after
/// `map_app_event_to_core_event` returns, so the bridge has to rebuild
/// them here when it discovers the active `turn_id` from the runtime.
/// Variants that carry `turn_id: Option<String>` are reconstructed by
/// taking the new value (overwriting the prior `None` or empty). All
/// other variants are returned unchanged.
pub(crate) fn set_turn_id_on_event(
    event: crate::protocol::core::CoreEvent,
    turn_id: String,
) -> crate::protocol::core::CoreEvent {
    use crate::protocol::core::CoreEvent;
    match event {
        CoreEvent::TurnStarted { session_id, .. } => CoreEvent::TurnStarted {
            session_id,
            turn_id,
        },
        CoreEvent::TurnTextDelta {
            session_id, delta, ..
        } => CoreEvent::TurnTextDelta {
            session_id,
            turn_id,
            delta,
        },
        CoreEvent::TurnReasoningDelta {
            session_id, delta, ..
        } => CoreEvent::TurnReasoningDelta {
            session_id,
            turn_id,
            delta,
        },
        CoreEvent::TurnCompleted {
            session_id,
            stop_reason,
            input_tokens,
            output_tokens,
            cached_tokens,
            reasoning_tokens,
            provider_allowance_micros,
            context_limit,
            ..
        } => CoreEvent::TurnCompleted {
            session_id,
            turn_id,
            stop_reason,
            input_tokens,
            output_tokens,
            cached_tokens,
            reasoning_tokens,
            provider_allowance_micros,
            context_limit,
        },
        CoreEvent::TurnFailed {
            session_id,
            message,
            category,
            usage,
            ..
        } => CoreEvent::TurnFailed {
            session_id,
            turn_id: Some(turn_id),
            message,
            // The failure class and the usage provenance must survive the
            // rebuild: dropping them here would turn every classified
            // failure back into an unclassified one.
            category,
            usage,
        },
        CoreEvent::ToolStarted {
            session_id,
            tool_name,
            tool_id,
            arguments,
            ..
        } => CoreEvent::ToolStarted {
            session_id,
            turn_id: Some(turn_id),
            tool_name,
            tool_id,
            arguments,
        },
        CoreEvent::ToolCompleted {
            session_id,
            tool_id,
            output,
            success,
            ..
        } => CoreEvent::ToolCompleted {
            session_id,
            turn_id: Some(turn_id),
            tool_id,
            output,
            success,
        },
        other => other,
    }
}

pub fn core_event_type(event: &crate::protocol::core::CoreEvent) -> &'static str {
    use crate::protocol::core::CoreEvent;
    match event {
        CoreEvent::TurnStarted { .. } => "turn_started",
        CoreEvent::TurnCompleted { .. } => "turn_completed",
        CoreEvent::TurnFailed { .. } => "turn_failed",
        CoreEvent::ToolStarted { .. } => "tool_started",
        CoreEvent::ToolCompleted { .. } => "tool_completed",
        CoreEvent::TodoListUpdated { .. } => "todo_list_updated",
        CoreEvent::PermissionPending { .. } => "permission_pending",
        CoreEvent::QuestionPending { .. } => "question_pending",
        CoreEvent::SessionUpdated { .. } => "session_updated",
        CoreEvent::AssetRefreshCompleted { .. } => "asset_refresh_completed",
        CoreEvent::SubagentStarted { .. } => "subagent_started",
        CoreEvent::SubagentCompleted { .. } => "subagent_completed",
        CoreEvent::SubagentFailed { .. } => "subagent_failed",
        CoreEvent::AgentRunUpserted { .. } => "agent_run_upserted",
        CoreEvent::AgentRunProgress { .. } => "agent_run_progress",
        CoreEvent::AgentRunTerminal { .. } => "agent_run_terminal",
        CoreEvent::AgentRunControlUpdated { .. } => "agent_run_control_updated",
        CoreEvent::WorktreeUpserted { .. } => "worktree_upserted",
        CoreEvent::AgentRunGroupUpserted { .. } => "agent_run_group_upserted",
        CoreEvent::ConvergenceUpserted { .. } => "convergence_upserted",
        CoreEvent::ToolProgramCompleted { .. } => "tool_program_completed",
        CoreEvent::ToolProgramFailed { .. } => "tool_program_failed",
        CoreEvent::ToolProgramUpdated { .. } => "tool_program_updated",
        CoreEvent::BackgroundJobCompleted { .. } => "background_job_completed",
        CoreEvent::AttentionNotification { .. } => "attention_notification",
        CoreEvent::Error { .. } => "error",
        _ => "other",
    }
}

pub(crate) fn map_app_event_to_core_event(
    event: crate::bus::events::AppEvent,
) -> Option<CoreEvent> {
    match event {
        crate::bus::events::AppEvent::TextDelta { delta, session_id } => {
            Some(CoreEvent::TurnTextDelta {
                session_id: session_id.to_string(),
                turn_id: String::new(),
                delta: delta.to_string(),
            })
        }
        crate::bus::events::AppEvent::ReasoningDelta { delta, session_id } => {
            Some(CoreEvent::TurnReasoningDelta {
                session_id: session_id.to_string(),
                turn_id: String::new(),
                delta,
            })
        }
        crate::bus::events::AppEvent::ToolCallStarted {
            session_id,
            tool_name,
            tool_id,
            arguments,
        } => Some(CoreEvent::ToolStarted {
            session_id,
            turn_id: None,
            tool_name,
            tool_id,
            arguments,
        }),
        crate::bus::events::AppEvent::ToolResult {
            session_id,
            tool_id,
            output,
            success,
            ..
        } => Some(CoreEvent::ToolCompleted {
            session_id,
            turn_id: None,
            tool_id,
            output,
            success,
        }),
        crate::bus::events::AppEvent::PermissionPending {
            perm_id,
            session_id,
            turn_id,
            tool,
            path,
            ..
        } => Some(CoreEvent::PermissionPending {
            id: format!(
                "perm:{}:{}:{}",
                session_id,
                turn_id.as_deref().unwrap_or(""),
                perm_id
            ),
            session_id,
            turn_id,
            tool,
            path,
        }),
        crate::bus::events::AppEvent::QuestionPending {
            session_id,
            question_id,
            turn_id,
            questions,
        } => Some(CoreEvent::QuestionPending {
            id: format!(
                "question:{}:{}:{}",
                session_id,
                turn_id.as_deref().unwrap_or(""),
                question_id
            ),
            session_id,
            turn_id,
            questions: serde_json::from_str(&questions).unwrap_or(serde_json::Value::Null),
        }),
        // `TodoUpdated` is published on the process-local `GlobalEventBus`,
        // so a TUI connected to the daemon never observes it. Forwarding it
        // as a CoreEvent is what makes the todo strip live in daemon mode.
        crate::bus::events::AppEvent::TodoUpdated {
            session_id,
            revision,
            items,
        } => Some(CoreEvent::TodoListUpdated {
            session_id,
            revision,
            items: items
                .into_iter()
                .map(|item| {
                    serde_json::json!({
                        "id": item.id,
                        "content": item.content,
                        "status": item.status,
                        "priority": item.priority,
                    })
                })
                .collect(),
        }),
        // AgentFinished is intentionally NOT mapped to a CoreEvent here.
        // The TurnSubmit spawned task publishes `CoreEvent::TurnCompleted`
        // or `CoreEvent::TurnFailed` directly with the captured turn_id,
        // so the bridge must not produce a second lifecycle event. The
        // bus event is still used (via `start_event_bridge`) to update
        // runtime token counts and to emit a notification, neither of
        // which goes through `map_app_event_to_core_event`.
        crate::bus::events::AppEvent::AgentFinished { .. } => None,
        crate::bus::events::AppEvent::Error { message, .. } => Some(CoreEvent::Error {
            code: "agent_error".to_string(),
            message,
        }),
        crate::bus::events::AppEvent::SubagentStarted {
            session_id,
            child_instance_id,
            originating_turn_id,
            task_id,
            agent,
            description,
            display_name,
            profile,
            usefulness,
            run_id,
        } => Some(CoreEvent::SubagentStarted {
            session_id,
            child_instance_id,
            originating_turn_id,
            task_id,
            agent,
            description,
            display_name,
            profile,
            usefulness,
            run_id,
        }),
        crate::bus::events::AppEvent::SubagentProgress {
            session_id,
            child_instance_id,
            task_id,
            agent,
            message,
        } => Some(CoreEvent::SubagentProgress {
            session_id,
            child_instance_id,
            task_id,
            agent,
            message,
        }),
        crate::bus::events::AppEvent::SubagentCompleted {
            session_id,
            child_instance_id,
            task_id,
            agent,
            result_summary,
        } => Some(CoreEvent::SubagentCompleted {
            session_id,
            child_instance_id,
            task_id,
            agent,
            result_summary,
        }),
        crate::bus::events::AppEvent::SubagentFailed {
            session_id,
            child_instance_id,
            task_id,
            agent,
            error,
        } => Some(CoreEvent::SubagentFailed {
            session_id,
            child_instance_id,
            task_id,
            agent,
            error,
        }),
        crate::bus::events::AppEvent::AgentRunUpdated { session_id, run } => {
            Some(CoreEvent::AgentRunUpserted { session_id, run })
        }
        crate::bus::events::AppEvent::AgentRunProgress {
            session_id,
            run_id,
            status,
            progress,
        } => Some(CoreEvent::AgentRunProgress {
            session_id,
            run_id,
            status,
            progress,
        }),
        crate::bus::events::AppEvent::AgentRunTerminal {
            session_id,
            run_id,
            status,
            terminal_summary,
            result_commit,
            validation_summary,
            attention_required,
        } => Some(CoreEvent::AgentRunTerminal {
            session_id,
            run_id,
            status,
            terminal_summary,
            result_commit,
            validation_summary,
            attention_required,
        }),
        crate::bus::events::AppEvent::AgentRunControlUpdated {
            session_id,
            run_id,
            control_status,
            cancellation_requested,
        } => Some(CoreEvent::AgentRunControlUpdated {
            session_id,
            run_id,
            control_status,
            cancellation_requested,
        }),
        crate::bus::events::AppEvent::WorktreeUpdated {
            session_id,
            worktree,
        } => Some(CoreEvent::WorktreeUpserted {
            session_id,
            worktree,
        }),
        crate::bus::events::AppEvent::AgentRunGroupUpdated { session_id, group } => {
            Some(CoreEvent::AgentRunGroupUpserted { session_id, group })
        }
        crate::bus::events::AppEvent::WorkstreamClaimUpdated { .. } => None,
        // In-process, same-group only: the group projection learns the
        // job's authoritative state from the durable record, not a hint.
        crate::bus::events::AppEvent::JobStatusObserved { .. } => None,
        crate::bus::events::AppEvent::AgentRunEvidenceObserved { .. } => None,
        crate::bus::events::AppEvent::ConvergenceUpdated {
            session_id,
            convergence,
        } => Some(CoreEvent::ConvergenceUpserted {
            session_id,
            convergence,
        }),
        // The daemon owns the plan, so it publishes the plan on
        // the session projection and every frontend reads that answer.
        crate::bus::events::AppEvent::WorkPlanUpdated { session_id, plan } => {
            Some(CoreEvent::WorkPlanUpdated {
                session_id,
                plan: crate::protocol::projection::dto::WorkPlanProjection {
                    plan_id: plan.plan_id,
                    revision: plan.revision,
                    status: plan.status,
                    objective_preview: plan.objective_preview,
                    current_phase: plan.current_phase,
                    current_item_id: plan.current_item_id,
                    total_items: plan.total_items,
                    actionable_count: plan.actionable_count,
                    blocked_count: plan.blocked_count,
                    in_progress_count: plan.in_progress_count,
                    assessment: plan.assessment,
                    updated_at_ms: plan.updated_at_ms,
                    items: plan
                        .items
                        .into_iter()
                        .map(
                            |item| crate::protocol::projection::dto::WorkPlanItemProjection {
                                item_id: item.item_id,
                                description: item.description,
                                status: item.status,
                                blocker: item.blocker,
                                next_action: item.next_action,
                            },
                        )
                        .collect(),
                },
            })
        }
        crate::bus::events::AppEvent::PluginUiEffect {
            session_id,
            plugin_id,
            invocation_id,
            effect,
        } => Some(CoreEvent::PluginUiEffect {
            envelope: crate::protocol::ui::UiEffectEnvelope {
                session_id,
                source: crate::protocol::ui::UiEffectSource::Plugin { plugin_id },
                invocation_id,
                effect,
            },
        }),
        crate::bus::events::AppEvent::SessionCreated { id, .. } => {
            Some(CoreEvent::SessionUpdated {
                session_id: id,
                title: None,
                summary: None,
            })
        }
        crate::bus::events::AppEvent::SessionUpdated { id } => Some(CoreEvent::SessionUpdated {
            session_id: id,
            title: None,
            summary: None,
        }),
        crate::bus::events::AppEvent::FileChanged { path, action, .. } => {
            Some(CoreEvent::FileChanged {
                path,
                action,
                workspace_id: None,
            })
        }
        crate::bus::events::AppEvent::TestRunStarted {
            session_id,
            job_id,
            command,
            cwd,
        } => Some(CoreEvent::TestRunStarted {
            session_id,
            job_id,
            command,
            cwd,
        }),
        crate::bus::events::AppEvent::TestRunProgress {
            session_id,
            job_id,
            message,
        } => Some(CoreEvent::TestRunProgress {
            session_id,
            job_id,
            message,
        }),
        crate::bus::events::AppEvent::TestRunCompleted {
            session_id,
            job_id,
            status,
            summary,
            log_dir,
            ..
        } => Some(CoreEvent::TestRunCompleted {
            session_id,
            job_id,
            status,
            summary,
            log_dir,
        }),
        crate::bus::events::AppEvent::RunRerunLinked {
            session_id,
            parent_run_id,
            child_run_id,
        } => Some(CoreEvent::RunRerunLinked {
            session_id,
            parent_run_id,
            child_run_id,
        }),
        _ => None,
    }
}

pub fn new_request<T>(request_id: String, payload: T) -> RequestEnvelope<T> {
    RequestEnvelope {
        protocol_version: PROTOCOL_VERSION,
        request_id,
        payload,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::schema::migrate;

    fn test_config() -> crate::config::schema::Config {
        crate::config::schema::Config::load().unwrap_or_default()
    }

    async fn test_pool() -> sqlx::SqlitePool {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let url = format!(
            "file:core_test_{}?mode=memory&cache=shared",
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
        migrate(&pool).await.expect("migrate");
        let now = chrono::Utc::now();
        let workspace = codegg_core::workspace::WorkspaceRecord {
            id: codegg_core::workspace::WorkspaceId::new(),
            target: codegg_core::workspace::WorkspaceTarget::Local,
            canonical_root: tokio::fs::canonicalize("/tmp").await.unwrap(),
            display_name: "Core test workspace".to_string(),
            created_at: now,
            last_opened_at: now,
            archived_at: None,
        };
        let workspace_store = codegg_core::workspace::SqliteWorkspaceStore::new(pool.clone());
        codegg_core::workspace::WorkspaceStore::upsert(&workspace_store, &workspace)
            .await
            .expect("test workspace registration");
        codegg_core::project_catalog::ProjectCatalog::new(pool.clone())
            .register_local_project(
                codegg_core::project_catalog::RegisterLocalProject {
                    display_name: "Core test project".to_string(),
                    description: None,
                    tags: Vec::new(),
                    primary_repository_id: None,
                },
                &workspace.id,
                "core-test",
            )
            .await
            .expect("test project registration");
        pool
    }

    #[tokio::test(flavor = "current_thread")]
    async fn session_create_returns_session() {
        let pool = test_pool().await;
        let client = InprocCoreClient::new(None, None, Some(pool), test_config(), None);
        let req = new_request(
            "req-1".into(),
            CoreRequest::SessionCreate {
                directory: "/tmp".into(),
                title: Some("Test Session".into()),
                project_id: None,
                workspace_id: None,
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let resp = client.request(req).await.unwrap();
        assert!(
            matches!(resp, CoreResponse::Session { .. }),
            "expected Session, got {:?}",
            resp
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn session_load_existing() {
        let pool = test_pool().await;
        let client = InprocCoreClient::new(None, None, Some(pool.clone()), test_config(), None);

        // Create a session first
        let create_req = new_request(
            "req-1".into(),
            CoreRequest::SessionCreate {
                directory: "/tmp".into(),
                title: Some("Load Me".into()),
                project_id: None,
                workspace_id: None,
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let session_id = match client.request(create_req).await.unwrap() {
            CoreResponse::Session { session } => session.id,
            other => panic!("expected Session, got {:?}", other),
        };

        // Load it back
        let load_req = new_request(
            "req-2".into(),
            CoreRequest::SessionLoad {
                session_id: session_id.clone(),
            },
        );
        let resp = client.request(load_req).await.unwrap();
        match resp {
            CoreResponse::Session { session } => assert_eq!(session.id, session_id),
            other => panic!("expected Session, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn session_load_not_found() {
        let pool = test_pool().await;
        let client = InprocCoreClient::new(None, None, Some(pool), test_config(), None);
        let req = new_request(
            "req-1".into(),
            CoreRequest::SessionLoad {
                session_id: "nonexistent".into(),
            },
        );
        let resp = client.request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => assert_eq!(code, "session_not_found"),
            other => panic!("expected Error(session_not_found), got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn session_messages_load_empty() {
        let pool = test_pool().await;
        let client = InprocCoreClient::new(None, None, Some(pool.clone()), test_config(), None);

        // Create a session
        let create_req = new_request(
            "req-1".into(),
            CoreRequest::SessionCreate {
                directory: "/tmp".into(),
                title: Some("Msg Test".into()),
                project_id: None,
                workspace_id: None,
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let session_id = match client.request(create_req).await.unwrap() {
            CoreResponse::Session { session } => session.id,
            other => panic!("expected Session, got {:?}", other),
        };

        // Load messages
        let msg_req = new_request(
            "req-2".into(),
            CoreRequest::SessionMessagesLoad {
                session_id: session_id.clone(),
            },
        );
        let resp = client.request(msg_req).await.unwrap();
        match resp {
            CoreResponse::SessionMessages {
                session_id: sid,
                messages,
            } => {
                assert_eq!(sid, session_id);
                assert!(messages.is_empty());
            }
            other => panic!("expected SessionMessages, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn permission_respond_no_pending() {
        let client = InprocCoreClient::new(None, None, None, test_config(), None);
        let req = new_request(
            "req-1".into(),
            CoreRequest::PermissionRespond {
                id: "perm:nonexistent-session:turn-1:perm-1".into(),
                choice: "allow".into(),
            },
        );
        let resp = client.request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => assert_eq!(code, "permission_response_failed"),
            other => panic!("expected Error, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn permission_respond_invalid_choice() {
        let client = InprocCoreClient::new(None, None, None, test_config(), None);
        let req = new_request(
            "req-1".into(),
            CoreRequest::PermissionRespond {
                id: "perm-1".into(),
                choice: "bogus".into(),
            },
        );
        let resp = client.request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => assert_eq!(code, "invalid_permission_choice"),
            other => panic!("expected Error, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn question_respond_no_pending() {
        let client = InprocCoreClient::new(None, None, None, test_config(), None);
        let req = new_request(
            "req-1".into(),
            CoreRequest::QuestionRespond {
                id: "question:nonexistent-session:turn-1:q-1".into(),
                answers: serde_json::json!("yes"),
            },
        );
        let resp = client.request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => assert_eq!(code, "question_response_failed"),
            other => panic!("expected Error, got {:?}", other),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn missing_pool_returns_error() {
        let client = InprocCoreClient::new(None, None, None, test_config(), None);
        let req = new_request(
            "req-1".into(),
            CoreRequest::SessionCreate {
                directory: "/tmp".into(),
                title: None,
                project_id: None,
                workspace_id: None,
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let resp = client.request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => assert_eq!(code, "missing_pool"),
            other => panic!("expected Error(missing_pool), got {:?}", other),
        }
    }

    #[test]
    fn set_turn_id_on_event_replaces_empty_string_variants() {
        use crate::protocol::core::CoreEvent;
        let new_turn = "turn-fresh".to_string();

        // TurnTextDelta with an empty turn_id should be rewritten.
        let ev = CoreEvent::TurnTextDelta {
            session_id: "s1".into(),
            turn_id: String::new(),
            delta: "hi".into(),
        };
        let out = set_turn_id_on_event(ev, new_turn.clone());
        match out {
            CoreEvent::TurnTextDelta { turn_id, .. } => assert_eq!(turn_id, new_turn),
            other => panic!("expected TurnTextDelta, got {:?}", other),
        }

        // TurnReasoningDelta
        let ev = CoreEvent::TurnReasoningDelta {
            session_id: "s1".into(),
            turn_id: String::new(),
            delta: "hmm".into(),
        };
        let out = set_turn_id_on_event(ev, new_turn.clone());
        match out {
            CoreEvent::TurnReasoningDelta { turn_id, .. } => assert_eq!(turn_id, new_turn),
            other => panic!("expected TurnReasoningDelta, got {:?}", other),
        }

        // TurnCompleted
        let ev = CoreEvent::TurnCompleted {
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: None,
            session_id: "s1".into(),
            turn_id: String::new(),
            stop_reason: "ok".into(),
        };
        let out = set_turn_id_on_event(ev, new_turn.clone());
        match out {
            CoreEvent::TurnCompleted { turn_id, .. } => assert_eq!(turn_id, new_turn),
            other => panic!("expected TurnCompleted, got {:?}", other),
        }
    }

    #[test]
    fn set_turn_id_on_event_replaces_option_variants() {
        use crate::protocol::core::CoreEvent;
        let new_turn = "turn-fresh".to_string();

        // TurnFailed with None
        let ev = CoreEvent::TurnFailed {
            session_id: "s1".into(),
            turn_id: None,
            message: "boom".into(),
            category: None,
            usage: None,
        };
        let out = set_turn_id_on_event(ev, new_turn.clone());
        match out {
            CoreEvent::TurnFailed { turn_id, .. } => {
                assert_eq!(turn_id.as_deref(), Some(new_turn.as_str()));
            }
            other => panic!("expected TurnFailed, got {:?}", other),
        }

        // ToolStarted
        let ev = CoreEvent::ToolStarted {
            session_id: "s1".into(),
            turn_id: None,
            tool_name: "bash".into(),
            tool_id: "t1".into(),
            arguments: "[]".into(),
        };
        let out = set_turn_id_on_event(ev, new_turn.clone());
        match out {
            CoreEvent::ToolStarted { turn_id, .. } => {
                assert_eq!(turn_id.as_deref(), Some(new_turn.as_str()));
            }
            other => panic!("expected ToolStarted, got {:?}", other),
        }

        // ToolCompleted
        let ev = CoreEvent::ToolCompleted {
            session_id: "s1".into(),
            turn_id: None,
            tool_id: "t1".into(),
            output: "ok".into(),
            success: true,
        };
        let out = set_turn_id_on_event(ev, new_turn.clone());
        match out {
            CoreEvent::ToolCompleted { turn_id, .. } => {
                assert_eq!(turn_id.as_deref(), Some(new_turn.as_str()));
            }
            other => panic!("expected ToolCompleted, got {:?}", other),
        }
    }

    #[test]
    fn test_run_started_maps_to_core_event() {
        let ev = map_app_event_to_core_event(crate::bus::events::AppEvent::TestRunStarted {
            session_id: "s1".into(),
            job_id: "job-1".into(),
            command: "cargo test".into(),
            cwd: "/tmp".into(),
        });
        match ev {
            Some(crate::protocol::core::CoreEvent::TestRunStarted {
                session_id,
                job_id,
                command,
                cwd,
            }) => {
                assert_eq!(session_id, "s1");
                assert_eq!(job_id, "job-1");
                assert_eq!(command, "cargo test");
                assert_eq!(cwd, "/tmp");
            }
            other => panic!("expected Some(TestRunStarted), got {:?}", other),
        }
    }

    /// The daemon owns the plan, so its own work-plan snapshot
    /// is published as a core event and reaches the session projection.
    #[test]
    fn the_work_plan_update_maps_to_a_core_event() {
        let ev = map_app_event_to_core_event(crate::bus::events::AppEvent::WorkPlanUpdated {
            session_id: "s1".into(),
            plan: crate::bus::events::WorkPlanSnapshot {
                plan_id: "wp-1".into(),
                revision: 2,
                status: "active".into(),
                objective_preview: "land the daemon's plan".into(),
                current_phase: Some("implement".into()),
                current_item_id: Some("wi-1".into()),
                total_items: 1,
                actionable_count: 1,
                blocked_count: 0,
                in_progress_count: 0,
                assessment: "actionable".into(),
                updated_at_ms: 1_700_000_000_000,
                items: vec![crate::bus::events::WorkPlanItemSnapshot {
                    item_id: "wi-1".into(),
                    description: "publish the plan".into(),
                    status: "in_progress".into(),
                    blocker: None,
                    next_action: Some("publish it".into()),
                }],
            },
        });
        match ev {
            Some(crate::protocol::core::CoreEvent::WorkPlanUpdated { session_id, plan }) => {
                assert_eq!(session_id, "s1");
                assert_eq!(plan.plan_id, "wp-1");
                assert_eq!(plan.revision, 2);
                assert_eq!(plan.items.len(), 1);
                assert_eq!(plan.items[0].item_id, "wi-1");
                assert_eq!(plan.items[0].status, "in_progress");
            }
            other => panic!("expected Some(WorkPlanUpdated), got {:?}", other),
        }
    }

    #[test]
    fn failed_tool_result_maps_to_failed_core_terminal() {
        let event = map_app_event_to_core_event(crate::bus::events::AppEvent::ToolResult {
            session_id: "session-failure".into(),
            tool_id: "tool-call-failure".into(),
            tool_name: "read".into(),
            output: "Error: file not found".into(),
            success: false,
        })
        .expect("tool result maps to a core event");
        assert!(matches!(
            event,
            CoreEvent::ToolCompleted {
                tool_id,
                success: false,
                ..
            } if tool_id == "tool-call-failure"
        ));
    }

    #[test]
    fn test_run_progress_maps_to_core_event() {
        let ev = map_app_event_to_core_event(crate::bus::events::AppEvent::TestRunProgress {
            session_id: "s1".into(),
            job_id: "job-1".into(),
            message: "running".into(),
        });
        match ev {
            Some(crate::protocol::core::CoreEvent::TestRunProgress {
                session_id,
                job_id,
                message,
            }) => {
                assert_eq!(session_id, "s1");
                assert_eq!(job_id, "job-1");
                assert_eq!(message, "running");
            }
            other => panic!("expected Some(TestRunProgress), got {:?}", other),
        }
    }

    #[test]
    fn test_run_completed_maps_to_core_event() {
        let ev = map_app_event_to_core_event(crate::bus::events::AppEvent::TestRunCompleted {
            session_id: "s1".into(),
            job_id: "job-1".into(),
            status: "passed".into(),
            summary: "5 passed".into(),
            log_dir: Some("/tmp/logs".into()),
            run_id: None,
            parent_run_id: None,
        });
        match ev {
            Some(crate::protocol::core::CoreEvent::TestRunCompleted {
                session_id,
                job_id,
                status,
                summary,
                log_dir,
            }) => {
                assert_eq!(session_id, "s1");
                assert_eq!(job_id, "job-1");
                assert_eq!(status, "passed");
                assert_eq!(summary, "5 passed");
                assert_eq!(log_dir.as_deref(), Some("/tmp/logs"));
            }
            other => panic!("expected Some(TestRunCompleted), got {:?}", other),
        }
    }

    #[test]
    fn session_scoped_app_errors_keep_their_session_identity() {
        let event = crate::bus::events::AppEvent::Error {
            session_id: Some("session-owned".into()),
            message: "turn failed".into(),
        };
        assert_eq!(
            app_event_session_scope(&event).as_deref(),
            Some("session-owned")
        );
        assert!(matches!(
            map_app_event_to_core_event(event),
            Some(CoreEvent::Error { code, .. }) if code == "agent_error"
        ));
    }

    #[test]
    fn set_turn_id_on_event_passes_through_unrelated_variants() {
        use crate::protocol::core::CoreEvent;
        // SessionUpdated has no turn_id and should be returned unchanged.
        let ev = CoreEvent::SessionUpdated {
            session_id: "s1".into(),
            title: Some("Titled".into()),
            summary: None,
        };
        let out = set_turn_id_on_event(ev.clone(), "turn-x".into());
        match out {
            CoreEvent::SessionUpdated {
                session_id, title, ..
            } => {
                assert_eq!(session_id, "s1");
                assert_eq!(title.as_deref(), Some("Titled"));
            }
            other => panic!("expected SessionUpdated, got {:?}", other),
        }

        // Error variant has no turn_id.
        let ev = CoreEvent::Error {
            code: "x".into(),
            message: "y".into(),
        };
        let out = set_turn_id_on_event(ev.clone(), "turn-x".into());
        match out {
            CoreEvent::Error { code, message } => {
                assert_eq!(code, "x");
                assert_eq!(message, "y");
            }
            other => panic!("expected Error, got {:?}", other),
        }
    }

    /// The identity fields cross the daemon boundary on this mapping.
    ///
    /// This is the hop a **daemon-mode** TUI depends on, and it is the default
    /// configuration: the sole publisher writes an `AppEvent`, and this is what
    /// turns it into the `CoreEvent` the projection adapter reads.
    ///
    /// It was the one link in the naming chain with no named test, and the gap
    /// was invisible by construction — the adapter's test builds a `CoreEvent`
    /// directly and never arrives here, while every TUI test hand-seeds a row.
    /// Dropping `display_name` from this single match arm would therefore
    /// remove every name from the default configuration with the suite green.
    #[test]
    fn subagent_started_maps_its_identity_fields_onto_the_core_event() {
        let ev = map_app_event_to_core_event(crate::bus::events::AppEvent::SubagentStarted {
            session_id: "s1".into(),
            child_instance_id: "child-1".into(),
            originating_turn_id: Some("turn-1".into()),
            task_id: 7,
            agent: "explore".into(),
            description: "walking the tree".into(),
            display_name: Some("Sally".into()),
            profile: Some("Reconnaissance generalist.".into()),
            usefulness: Some("Useful for broad recon.".into()),
            run_id: Some("018f-run-7".into()),
        })
        .expect("SubagentStarted maps to a CoreEvent");

        match ev {
            CoreEvent::SubagentStarted {
                task_id,
                child_instance_id,
                originating_turn_id,
                display_name,
                profile,
                usefulness,
                run_id,
                ..
            } => {
                assert_eq!(task_id, 7);
                assert_eq!(child_instance_id, "child-1");
                assert_eq!(originating_turn_id.as_deref(), Some("turn-1"));
                assert_eq!(
                    display_name.as_deref(),
                    Some("Sally"),
                    "display_name dropped on the AppEvent -> CoreEvent mapping"
                );
                assert_eq!(
                    profile.as_deref(),
                    Some("Reconnaissance generalist."),
                    "profile dropped on the AppEvent -> CoreEvent mapping"
                );
                assert_eq!(
                    usefulness.as_deref(),
                    Some("Useful for broad recon."),
                    "usefulness dropped on the AppEvent -> CoreEvent mapping"
                );
                assert_eq!(
                    run_id.as_deref(),
                    Some("018f-run-7"),
                    "run_id dropped on the AppEvent -> CoreEvent mapping"
                );
            }
            other => panic!("expected SubagentStarted, got {other:?}"),
        }
    }
}
