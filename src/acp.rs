//! ACP v1 stdio adapter.
//!
//! This module intentionally owns only ACP wire framing and translation.  The
//! daemon, session store, turn runtime, permissions, and projection reducer
//! remain the authorities for execution and state.

use crate::agent;
use crate::core::instance::{connect_or_start_daemon, ConnectOrStartOptions};
use crate::core::transport::SocketCoreClient;
use crate::core::{new_request, CoreClient};
use crate::protocol::core::{CoreEvent, CoreRequest, CoreResponse, EventEnvelope};
use crate::protocol::dto::{ContentPart, ProjectRegisterRequestDto, ProviderMessage};
#[cfg(test)]
use crate::protocol::projection::dto::ToolArgumentProjection;
use crate::protocol::projection::event::ProjectionEvent;
use crate::protocol::projection::replay::{ProjectionStreamKind, ProjectionSubscriptionRequest};
use codegg_client::ClientEvent;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::time::Instant;

const ACP_PROTOCOL_VERSION: u64 = 1;
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_ACP_SESSIONS: usize = 256;
const ACP_SESSION_ID_REQUIRED: (i64, &str) = (-32602, "sessionId is required");
const ACP_SESSION_NOT_BOUND: (i64, &str) = (-32602, "session is not bound to this ACP connection");
const ACP_SESSION_LIMIT_REACHED: (i64, &str) = (-32602, "ACP connection session limit reached");
const PERMISSION_RESPONSE_TIMEOUT: Duration = Duration::from_secs(120);
const PERMISSION_FALLBACK_CHOICE: &str = "deny";

/// The JSON-RPC error code for a native turn failure.
const ACP_TURN_FAILED_CODE: i64 = -32010;

/// The namespaced session-update kind that reports a hole in the event stream.
///
/// The daemon's event log is a bounded broadcast, so a connection can fall
/// behind it and lose events. When that happens the adapter says so, on an
/// **optional** update kind that a consumer that does not know about ignores:
/// no ACP v1 field became required, and an existing consumer keeps working.
///
/// A consumer that does read it must treat the affected span as unmeasured.
/// The alternative — carrying on as though the stream were complete — is what
/// let a dropped tool completion be read as a tool that never finished.
const EVENT_GAP_SESSION_UPDATE: &str = "codegg_event_gap";

fn acp_tool_terminal_status(success: bool) -> &'static str {
    if success {
        "completed"
    } else {
        "failed"
    }
}

#[derive(Debug, serde::Deserialize)]
struct RpcRequest {
    #[serde(default)]
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, serde::Deserialize)]
struct RpcResponse {
    #[serde(default)]
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Debug, Clone)]
struct PendingPermission {
    native_id: String,
    session_id: String,
    prompt_request_id: Value,
    deadline: Instant,
}

#[derive(Debug, Clone)]
struct ActivePrompt {
    request_id: Value,
    session_id: String,
    submission_event_floor: u64,
    projection_event_floor: u64,
    projection_subscription_id:
        Option<crate::protocol::projection::replay::ProjectionSubscriptionId>,
    root: Option<PathBuf>,
    turn_id: Option<String>,
    cancel_requested: bool,
    close_requested: bool,
    cancel_sent: bool,
    /// The number of events this turn's observation is missing.
    ///
    /// A non-zero value means the turn's event stream had a hole. The turn's
    /// outcome is still reported, but the consumer is told, because a
    /// tool call whose completion was dropped must not be read as a tool
    /// that never finished.
    gap_dropped: u64,
    /// Bounded per-call metadata needed to enrich matching completions safely.
    safe_tool_metadata: HashMap<String, SafeToolMetadata>,
}

#[derive(Debug, Clone)]
struct SafeToolMetadata {
    title: String,
    action: Option<String>,
    task_agent: Option<String>,
}

impl ActivePrompt {
    fn cancel(&mut self, close: bool) {
        self.cancel_requested = true;
        self.close_requested |= close;
    }

    fn can_accept(&self, event: &EventEnvelope<CoreEvent>) -> bool {
        event.event_seq > self.submission_event_floor
            && event.session_id.as_deref() == Some(self.session_id.as_str())
    }

    fn bind_turn(&mut self, turn_id: &str) -> bool {
        if turn_id.is_empty() {
            return false;
        }
        match self.turn_id.as_deref() {
            Some(existing) => existing == turn_id,
            None => {
                self.turn_id = Some(turn_id.to_owned());
                true
            }
        }
    }
}

#[derive(Debug, Clone)]
struct SessionBinding {
    subscription_id: Option<crate::protocol::projection::replay::ProjectionSubscriptionId>,
    cursor: Option<crate::protocol::projection::replay::ProjectionCursor>,
    root: Option<PathBuf>,
    title: Option<String>,
    opened_order: usize,
}

pub async fn run(
    policy: Option<crate::policy_surface::CliPolicyOverride>,
) -> Result<(), crate::error::AppError> {
    let mut client: Option<Arc<SocketCoreClient>> = None;
    let mut policy_applied = false;
    let mut policy_lease: Option<AcpPolicyLease> = None;
    let mut policy_snapshot: Option<crate::protocol::core::ExecutionPolicySnapshotDto> = None;
    let (_event_sink, mut events) = mpsc::channel::<ClientEvent>(256);
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let stdout = Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
    let mut sessions = HashMap::<String, SessionBinding>::new();
    let mut next_session_order = 0usize;
    let mut active: Option<ActivePrompt> = None;
    let mut pending_permissions = HashMap::<String, PendingPermission>::new();
    let mut permission_timer = tokio::time::interval(Duration::from_millis(250));
    let mut initialized = false;

    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line.map_err(crate::error::AppError::Io)? else { break };
                if line.len() > MAX_FRAME_BYTES {
                    write_error(&stdout, Value::Null, -32600, "ACP frame exceeds the 1 MiB limit").await?;
                    continue;
                }
                let request = match serde_json::from_str::<RpcRequest>(&line) {
                    Ok(request) => request,
                    Err(error) => {
                        if let Ok(response) = serde_json::from_str::<RpcResponse>(&line) {
                            if response.jsonrpc.as_deref() != Some("2.0") {
                                continue;
                            }
                            let Some(response_id) = response.id.as_ref().and_then(Value::as_str) else {
                                continue;
                            };
                            if let Some(pending) = pending_permissions.remove(response_id) {
                                let (choice, cancel_turn) = permission_response_decision(
                                    response.result.as_ref(),
                                    response.error.is_some(),
                                );
                                let answered = if let Some(client) = client.as_ref() {
                                    respond_permission(client, &pending.native_id, choice).await
                                } else {
                                    false
                                };
                                if cancel_turn || !answered {
                                    if let Some(prompt) = active.as_mut().filter(|prompt| {
                                        prompt.session_id == pending.session_id
                                            && prompt.request_id == pending.prompt_request_id
                                    }) {
                                        prompt.cancel(false);
                                        cancel_if_ready(client.as_ref(), prompt).await;
                                    }
                                }
                            }
                            continue;
                        }
                        write_error(&stdout, Value::Null, -32700, &format!("invalid JSON: {error}")).await?;
                        continue;
                    }
                };
                if request.jsonrpc.as_deref() != Some("2.0") {
                    write_error(&stdout, request.id.unwrap_or(Value::Null), -32600, "jsonrpc must be 2.0").await?;
                    continue;
                }
                match request.method.as_str() {
                    "initialize" => {
                        let requested = request.params.get("protocolVersion").and_then(Value::as_u64).unwrap_or(0);
                        if requested != ACP_PROTOCOL_VERSION {
                            write_error(&stdout, request.id.unwrap_or(Value::Null), -32602, "only ACP protocol version 1 is supported").await?;
                        } else {
                            initialized = true;
                            write_result(&stdout, request.id.unwrap_or(Value::Null), json!({
                                "protocolVersion": ACP_PROTOCOL_VERSION,
                                "agentInfo": {"name": "codegg", "title": "CodeGG", "version": env!("CARGO_PKG_VERSION")},
                                "agentCapabilities": acp_agent_capabilities(),
                                "authMethods": []
                            })).await?;
                        }
                    }
                    "session/new" if initialized => {
                        if mcp_servers_unsupported(&request.params) {
                            if let Some(id) = request.id.clone() {
                                write_error(&stdout, id, -32602, "client-supplied MCP servers are not supported").await?;
                            }
                            continue;
                        }
                        if sessions.len() >= MAX_ACP_SESSIONS {
                            if let Some(id) = request.id.clone() {
                                write_error(&stdout, id, ACP_SESSION_LIMIT_REACHED.0, ACP_SESSION_LIMIT_REACHED.1).await?;
                            }
                            continue;
                        }
                        let client = match ensure_client(&mut client, &mut events, policy, &mut policy_applied, &mut policy_lease, &mut policy_snapshot).await {
                            Ok(client) => client,
                            Err(error) => { write_error(&stdout, request.id.unwrap_or(Value::Null), -32001, &error.to_string()).await?; continue; }
                        };
                        let cwd = match absolute_cwd(&request.params) {
                            Ok(cwd) => cwd,
                            Err(message) => { write_error(&stdout, request.id.unwrap_or(Value::Null), -32602, &message).await?; continue; }
                        };
                        let title = request.params.get("title").and_then(Value::as_str).map(str::to_owned);
                        let workspace = client.request(new_request(
                            uuid::Uuid::new_v4().to_string(),
                            CoreRequest::WorkspaceRegister {
                                root: cwd.to_string_lossy().into_owned(),
                            },
                        )).await?;
                        let workspace_id = match workspace {
                            CoreResponse::WorkspaceSnapshot { workspace } => workspace.workspace_id,
                            other => {
                                write_core_error(&stdout, request.id.unwrap_or(Value::Null), other).await?;
                                continue;
                            }
                        };
                        let display_name = cwd.file_name().map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| cwd.to_string_lossy().into_owned());
                        let project = client.request(new_request(
                            uuid::Uuid::new_v4().to_string(),
                            CoreRequest::ProjectRegister {
                                request: ProjectRegisterRequestDto {
                                    workspace_id: workspace_id.clone(),
                                    display_name,
                                    description: None,
                                    tags: Vec::new(),
                                    repository_id: None,
                                    source: "acp".to_string(),
                                },
                            },
                        )).await?;
                        let project_id = match project {
                            CoreResponse::ProjectRegistered { project } => project.project_id,
                            other => {
                                write_core_error(&stdout, request.id.unwrap_or(Value::Null), other).await?;
                                continue;
                            }
                        };
                        let response = client.request(new_request(uuid::Uuid::new_v4().to_string(), CoreRequest::SessionCreate {
                            directory: cwd.to_string_lossy().into_owned(), title, project_id: Some(project_id.clone()), workspace_id: Some(workspace_id.clone()),
                            origin: crate::protocol::core::SessionOrigin::Explicit,
                        })).await?;
                        match response {
                            CoreResponse::Session { session } => {
                                let id = session.id.clone();
                                let session_title = (!session.title.trim().is_empty()).then(|| session.title.clone());
                                client.subscribe_session_events(id.clone(), None).await?;
                                let subscription = subscribe(&client, &id, None).await?;
                                let opened_order = next_session_order;
                                next_session_order = next_session_order.saturating_add(1);
                                sessions.insert(id.clone(), SessionBinding {
                                    subscription_id: subscription.1, cursor: subscription.0, root: Some(cwd),
                                    title: session_title, opened_order,
                                });
                                let mut result = json!({"sessionId": id.clone(), "modes": acp_mode_state()});
                                if let (Some(requested), Some(snapshot)) = (policy, policy_snapshot.as_ref()) {
                                    result["codeggPolicy"] = json!({
                                        "requested": {
                                            "approvalMode": requested.approval_mode.map(|value| value.as_str()),
                                            "sandbox": requested.sandbox_profile.map(|value| value.as_str()),
                                        },
                                        "effective": {
                                            "approvalMode": snapshot.approval_mode.as_str(),
                                            "sandbox": snapshot.sandbox_profile.as_str(),
                                            "revision": snapshot.policy_revision,
                                        },
                                    });
                                }
                                write_result(&stdout, request.id.unwrap_or(Value::Null), result).await?;
                                emit_available_commands(&client, &stdout, &id, &project_id, &workspace_id).await?;
                            }
                            other => write_core_error(&stdout, request.id.unwrap_or(Value::Null), other).await?,
                        }
                    }
                    "session/load" | "session/resume" if initialized => {
                        let sid = match session_id(&request.params) {
                            Ok(sid) => sid,
                            Err((code, message)) => {
                                if let Some(id) = request.id.clone() {
                                    write_error(&stdout, id, code, message).await?;
                                }
                                continue;
                            }
                        };
                        if let Some((code, message)) = session_limit_error(&sid, &sessions) {
                            if let Some(id) = request.id.clone() {
                                write_error(&stdout, id, code, message).await?;
                            }
                            continue;
                        }
                        let client = match ensure_client(&mut client, &mut events, policy, &mut policy_applied, &mut policy_lease, &mut policy_snapshot).await {
                            Ok(client) => client,
                            Err(error) => { write_error(&stdout, request.id.unwrap_or(Value::Null), -32001, &error.to_string()).await?; continue; }
                        };
                        let response = client.request(new_request(uuid::Uuid::new_v4().to_string(), CoreRequest::SessionLoad { session_id: sid.clone() })).await?;
                        match response {
                            CoreResponse::Session { session } => {
                                client.subscribe_session_events(sid.clone(), None).await?;
                                let subscription = subscribe(&client, &sid, None).await?;
                                let root = PathBuf::from(&session.directory).canonicalize().ok().filter(|path| path.is_dir());
                                let title = (!session.title.trim().is_empty()).then(|| session.title.clone());
                                let project_id = session.binding.as_ref().map(|binding| binding.project_id.clone())
                                    .or_else(|| (!session.project_id.is_empty()).then(|| session.project_id.clone()));
                                let workspace_id = session.binding.as_ref().map(|binding| binding.workspace_id.clone())
                                    .or_else(|| session.workspace_id.clone());
                                let opened_order = next_session_order;
                                next_session_order = next_session_order.saturating_add(1);
                                let binding = SessionBinding {
                                    subscription_id: subscription.1, cursor: subscription.0, root, title,
                                    opened_order,
                                };
                                update_session_binding(
                                    &mut sessions,
                                    &sid,
                                    Ok(Some(binding)),
                                    |unsubscribe| async {
                                        if let Err(error) = client.request(new_request(
                                            uuid::Uuid::new_v4().to_string(),
                                            unsubscribe,
                                        )).await {
                                            tracing::debug!(%error, "projection unsubscribe failed during session rebind");
                                        }
                                    },
                                ).await?;
                                if request.method == "session/load" {
                                    replay_snapshot(&stdout, request.id.clone().unwrap_or(Value::Null), &sid, subscription.2).await?;
                                } else {
                                    write_result(&stdout, request.id.clone().unwrap_or(Value::Null), json!({"sessionId": sid, "modes": acp_mode_state()})).await?;
                                }
                                if let (Some(project_id), Some(workspace_id)) = (project_id, workspace_id) {
                                    emit_available_commands(&client, &stdout, &sid, &project_id, &workspace_id).await?;
                                }
                            }
                            other => write_core_error(&stdout, request.id.unwrap_or(Value::Null), other).await?,
                        }
                    }
                    "session/list" if initialized => {
                        let entries = acp_session_list(&sessions);
                        if let Some(id) = request.id {
                            write_result(&stdout, id, json!({"sessions": entries})).await?;
                        }
                    }
                    "session/set_mode" if initialized => {
                        let Some(sid) = request.params.get("sessionId").and_then(Value::as_str) else {
                            if let Some(id) = request.id { write_error(&stdout, id, -32602, "sessionId is required").await?; }
                            continue;
                        };
                        let Some(mode_id) = request.params.get("modeId").and_then(Value::as_str) else {
                            if let Some(id) = request.id { write_error(&stdout, id, -32602, "modeId is required").await?; }
                            continue;
                        };
                        if let Some((code, message)) = session_binding_error(sid, &sessions) {
                            if let Some(id) = request.id { write_error(&stdout, id, code, message).await?; }
                            continue;
                        }
                        if mode_id != "default" {
                            if let Some(id) = request.id { write_error(&stdout, id, -32602, "unknown ACP session mode").await?; }
                            continue;
                        }
                        update(&stdout, sid, json!({"sessionUpdate":"current_mode_update", "currentModeId":"default"})).await?;
                        if let Some(id) = request.id {
                            write_result(&stdout, id, json!({})).await?;
                        }
                    }
                    "session/prompt" if initialized => {
                        let sid = match session_id(&request.params) {
                            Ok(sid) => sid,
                            Err((code, message)) => {
                                if let Some(id) = request.id.clone() {
                                    write_error(&stdout, id, code, message).await?;
                                }
                                continue;
                            }
                        };
                        if let Some((code, message)) = session_binding_error(&sid, &sessions) {
                            if let Some(id) = request.id.clone() {
                                write_error(&stdout, id, code, message).await?;
                            }
                            continue;
                        }
                        let client = match ensure_client(&mut client, &mut events, policy, &mut policy_applied, &mut policy_lease, &mut policy_snapshot).await {
                            Ok(client) => client,
                            Err(error) => { write_error(&stdout, request.id.unwrap_or(Value::Null), -32001, &error.to_string()).await?; continue; }
                        };
                        if active.is_some() { write_error(&stdout, request.id.unwrap_or(Value::Null), -32000, "only one active ACP prompt is supported per connection").await?; continue; }
                        let text = match prompt_text(&request.params) {
                            Ok(text) => text,
                            Err(error) => {
                                write_error(&stdout, request.id.unwrap_or(Value::Null), -32602, &error.to_string()).await?;
                                continue;
                            }
                        };
                        let (agents, selectable_agents, default_agent) =
                            native_agents(&sid, sessions.get(&sid).and_then(|b| b.root.as_deref()))?;
                        let requested_model = request.params.get("model").and_then(Value::as_str);
                        let requested_agent = request.params.get("codeggAgent").and_then(Value::as_str);
                        if policy.is_some() && (requested_model.is_none() || requested_agent.is_none()) {
                            write_error(&stdout, request.id.unwrap_or(Value::Null), -32602, "unattended ACP trials require explicit model and codeggAgent fields").await?;
                            continue;
                        }
                        let model = requested_model.unwrap_or(agent::EMERGENCY_DEFAULT_MODEL).to_owned();
                        let projection_event_floor = sessions.get(&sid)
                            .and_then(|binding| binding.cursor.as_ref())
                            .map(|cursor| cursor.event_seq)
                            .unwrap_or(0);
                        let projection_subscription_id = sessions.get(&sid)
                            .and_then(|binding| binding.subscription_id.clone());
                        let session_root = sessions.get(&sid).and_then(|binding| binding.root.clone());
                        let current_agent_idx = match resolve_acp_agent_index(
                            &agents,
                            &selectable_agents,
                            default_agent.as_deref(),
                            requested_agent,
                        ) {
                            Ok(index) => index,
                            Err(message) => {
                                write_error(&stdout, request.id.unwrap_or(Value::Null), -32602, message).await?;
                                continue;
                            }
                        };
                        tracing::info!(model = %model, agent = %agents.get(current_agent_idx).map(|agent| agent.name.as_str()).unwrap_or("unknown"), "selected ACP turn identity");
                        let submission_event_floor = drain_event_floor(&mut events);
                        let response = client.request(new_request(uuid::Uuid::new_v4().to_string(), CoreRequest::TurnSubmit {
                            session_id: sid.clone(), text: text.clone(), plan_mode: false, model, agents, current_agent_idx,
                            messages: vec![ProviderMessage::User { content: vec![ContentPart::Text { text }] }],
                            reasoning: None,
                            human_shell_promotion_ids: Vec::new(),
                        })).await?;
                        match response {
                            CoreResponse::Ack => active = Some(ActivePrompt {
                                request_id: request.id.unwrap_or(Value::Null),
                                session_id: sid,
                                submission_event_floor,
                                projection_event_floor,
                                projection_subscription_id,
                                root: session_root.clone(),
                                turn_id: None,
                                cancel_requested: false,
                                close_requested: false,
                                cancel_sent: false,
                                gap_dropped: 0,
                                safe_tool_metadata: HashMap::new(),
                            }),
                            CoreResponse::TurnAdmissionReceipt { receipt }
                                if receipt.status == "accepted" =>
                            {
                                active = Some(ActivePrompt {
                                    request_id: request.id.unwrap_or(Value::Null),
                                    session_id: sid,
                                    submission_event_floor,
                                    projection_event_floor,
                                    projection_subscription_id,
                                    root: session_root,
                                    turn_id: Some(receipt.turn_id),
                                    cancel_requested: false,
                                    close_requested: false,
                                    cancel_sent: false,
                                    gap_dropped: 0,
                                    safe_tool_metadata: HashMap::new(),
                                })
                            }
                            CoreResponse::TurnAdmissionReceipt { receipt } => {
                                write_error(
                                    &stdout,
                                    request.id.unwrap_or(Value::Null),
                                    -32002,
                                    &format!("turn admission was not accepted ({})", receipt.status),
                                )
                                .await?;
                            }
                            other => write_core_error(&stdout, request.id.unwrap_or(Value::Null), other).await?,
                        }
                    }
                    "session/cancel" => {
                        let sid = match session_id(&request.params) {
                            Ok(sid) => sid,
                            Err((code, message)) => {
                                if let Some(id) = request.id.clone() { write_error(&stdout, id, code, message).await?; }
                                continue;
                            }
                        };
                        if let Some((code, message)) = session_binding_error(&sid, &sessions) {
                            if let Some(id) = request.id.clone() { write_error(&stdout, id, code, message).await?; }
                            continue;
                        }
                        deny_pending_permissions(client.as_ref(), &mut pending_permissions, Some(&sid), None).await;
                        if let Some(prompt) = active.as_mut().filter(|p| p.session_id == sid) {
                            prompt.cancel(false);
                            cancel_if_ready(client.as_ref(), prompt).await;
                        }
                        if let Some(id) = request.id {
                            write_result(&stdout, id, json!({})).await?;
                        }
                    }
                    "session/close" => {
                        let sid = match session_id(&request.params) {
                            Ok(sid) => sid,
                            Err((code, message)) => {
                                if let Some(id) = request.id.clone() { write_error(&stdout, id, code, message).await?; }
                                continue;
                            }
                        };
                        if let Some((code, message)) = session_binding_error(&sid, &sessions) {
                            if let Some(id) = request.id.clone() { write_error(&stdout, id, code, message).await?; }
                            continue;
                        }
                        deny_pending_permissions(client.as_ref(), &mut pending_permissions, Some(&sid), None).await;
                        if let Some(prompt) = active.as_mut().filter(|p| p.session_id == sid) {
                            prompt.cancel(true);
                            cancel_if_ready(client.as_ref(), prompt).await;
                        }
                        update_session_binding(
                            &mut sessions,
                            &sid,
                            Ok(None),
                            |unsubscribe| async {
                                if let Some(client) = client.as_ref() {
                                    if let Err(error) = client.request(new_request(
                                        uuid::Uuid::new_v4().to_string(),
                                        unsubscribe,
                                    )).await {
                                        tracing::debug!(%error, "projection unsubscribe failed during session close");
                                    }
                                }
                            },
                        ).await?;
                        if let Some(id) = request.id {
                            write_result(&stdout, id, json!({})).await?;
                        }
                    }
                    "shutdown" => { write_result(&stdout, request.id.unwrap_or(Value::Null), Value::Null).await?; break; }
                    "exit" => break,
                    "$/cancel_request" => {
                        let cancelled_id = request.params.get("id").cloned();
                        deny_pending_permissions(
                            client.as_ref(),
                            &mut pending_permissions,
                            None,
                            cancelled_id.as_ref(),
                        )
                        .await;
                        if let Some(prompt) = active.as_mut().filter(|p| cancelled_id.as_ref() == Some(&p.request_id)) {
                            prompt.cancel(false);
                            cancel_if_ready(client.as_ref(), prompt).await;
                        }
                    }
                    _ => {
                        if let Some(id) = request.id {
                            write_error(&stdout, id, -32601, "method not supported by CodeGG ACP v1").await?;
                        }
                    }
                }
            }
            _ = permission_timer.tick() => {
                let now = Instant::now();
                let expired = expired_permission_request_ids(&pending_permissions, now);
                for id in expired {
                    if let Some(permission) = pending_permissions.remove(&id) {
                        if let Some(client) = client.as_ref() {
                            let _ = respond_permission(
                                client,
                                &permission.native_id,
                                PERMISSION_FALLBACK_CHOICE,
                            )
                            .await;
                        }
                        if let Some(prompt) = active.as_mut().filter(|prompt| {
                            prompt.session_id == permission.session_id
                                && prompt.request_id == permission.prompt_request_id
                        }) {
                            prompt.cancel(false);
                            cancel_if_ready(client.as_ref(), prompt).await;
                        }
                    }
                }
            }
            event = events.recv() => {
                let Some(received) = event else { break };
                let event = match received {
                    ClientEvent::Event(envelope) => *envelope,
                    ClientEvent::Lagged { dropped } => {
                        // This consumer fell behind the shared broadcast. The
                        // events it is missing are not recoverable from here,
                        // so the fact is reported rather than absorbed.
                        report_event_gap(&stdout, active.as_mut(), dropped, "client_broadcast_lag")
                            .await?;
                        continue;
                    }
                    ClientEvent::Gap { dropped } => {
                        // The daemon dropped events from the stream it sends
                        // us. The consumer must know: a tool call whose
                        // completion was dropped is not a tool that never
                        // finished.
                        report_event_gap(
                            &stdout,
                            active.as_mut(),
                            dropped,
                            "daemon_event_stream_gap",
                        )
                        .await?;
                        continue;
                    }
                    ClientEvent::Closed => break,
                };
                if let Some(prompt) = active.as_mut() {
                    let accepted = handle_event(&stdout, prompt, &event).await?;
                    if accepted {
                        cancel_if_ready(client.as_ref(), prompt).await;
                    }
                }
                let permission = if active.as_ref().is_some_and(|prompt| {
                    event_is_permission_pending(&event, prompt)
                }) {
                    match &event.payload {
                        CoreEvent::PermissionPending { id, session_id, tool, path, .. } => {
                            Some((id.clone(), session_id.clone(), tool.clone(), path.clone()))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some((native_id, session_id, tool, path)) = permission {
                    let prompt_request_id = active.as_ref().map(|prompt| prompt.request_id.clone());
                    if active.as_ref().is_some_and(|prompt| prompt.cancel_requested) {
                        if let Some(client) = client.as_ref() {
                            let _ = respond_permission(client, &native_id, PERMISSION_FALLBACK_CHOICE).await;
                        }
                        continue;
                    }
                    if prompt_request_id.as_ref().is_some_and(|prompt_id| {
                        prompt_has_pending_permission(&pending_permissions, prompt_id)
                    }) {
                        if let Some(client) = client.as_ref() {
                            let _ = respond_permission(client, &native_id, "deny").await;
                        }
                        deny_pending_permissions(
                            client.as_ref(),
                            &mut pending_permissions,
                            Some(&session_id),
                            prompt_request_id.as_ref(),
                        )
                        .await;
                        if let Some(prompt) = active.as_mut() {
                            prompt.cancel(false);
                            cancel_if_ready(client.as_ref(), prompt).await;
                        }
                        continue;
                    }
                    let request_id = match send_permission_request(
                        &stdout,
                        &session_id,
                        &native_id,
                        &tool,
                        path.as_deref(),
                    )
                    .await
                    {
                        Ok(request_id) => request_id,
                        Err(error) => {
                            if let Some(client) = client.as_ref() {
                                let _ = respond_permission(
                                    client,
                                    &native_id,
                                    PERMISSION_FALLBACK_CHOICE,
                                )
                                .await;
                            }
                            if let Some(prompt) = active
                                .as_mut()
                                .filter(|prompt| prompt.session_id == session_id)
                            {
                                prompt.cancel(false);
                                cancel_if_ready(client.as_ref(), prompt).await;
                            }
                            return Err(error);
                        }
                    };
                    if let Some(prompt_request_id) = prompt_request_id {
                        pending_permissions.insert(request_id, PendingPermission {
                            native_id,
                            session_id,
                            prompt_request_id,
                            deadline: Instant::now() + PERMISSION_RESPONSE_TIMEOUT,
                        });
                    }
                }
                if let Some(prompt) = active.as_ref() {
                    if event_is_terminal(&event, prompt) {
                        deny_pending_permissions(
                            client.as_ref(),
                            &mut pending_permissions,
                            Some(&prompt.session_id),
                            Some(&prompt.request_id),
                        ).await;
                        let prompt = active.take().unwrap();
                        match terminal_stop_reason(&event) {
                            Some(completed_reason) => {
                                // The turn's outcome is reported as it is, and
                                // the gap is reported alongside it when the
                                // observation had a hole in it. The consumer
                                // decides what an incomplete observation means;
                                // the adapter's job is to say that it is
                                // incomplete.
                                let mut result = json!({"stopReason": completed_reason,
                                    "codeggUsage": terminal_usage(&event)});
                                if prompt.gap_dropped > 0 {
                                    result["codeggEventGap"] =
                                        json!({"dropped": prompt.gap_dropped});
                                }
                                write_result(&stdout, prompt.request_id, result).await?;
                            }
                            None => {
                                let failure_data = terminal_failure_data(&prompt, &event);
                                write_error_with_data(
                                    &stdout,
                                    prompt.request_id,
                                    ACP_TURN_FAILED_CODE,
                                    "native turn failed",
                                    failure_data,
                                ).await?;
                            }
                        }
                    }
                }
            }
        }
    }
    deny_pending_permissions(client.as_ref(), &mut pending_permissions, None, None).await;
    if let Some(prompt) = active.as_mut() {
        prompt.cancel(true);
        cancel_if_ready(client.as_ref(), prompt).await;
    }
    if let Some(client) = client.as_ref() {
        for binding in sessions.into_values() {
            if let Some(subscription_id) = binding.subscription_id {
                let _ = client
                    .request(new_request(
                        uuid::Uuid::new_v4().to_string(),
                        CoreRequest::ProjectionUnsubscribe { subscription_id },
                    ))
                    .await;
            }
        }
    }
    Ok(())
}

fn drain_event_floor(events: &mut mpsc::Receiver<ClientEvent>) -> u64 {
    let mut floor = 0;
    while let Ok(event) = events.try_recv() {
        if let ClientEvent::Event(envelope) = event {
            floor = floor.max(envelope.event_seq);
        }
    }
    floor
}

async fn cancel_if_ready(client: Option<&Arc<SocketCoreClient>>, prompt: &mut ActivePrompt) {
    if !prompt.cancel_requested || prompt.cancel_sent {
        return;
    }
    let Some(turn_id) = prompt.turn_id.clone() else {
        return;
    };
    let Some(client) = client else { return };
    prompt.cancel_sent = true;
    let _ = client
        .request(new_request(
            uuid::Uuid::new_v4().to_string(),
            CoreRequest::TurnCancel {
                session_id: prompt.session_id.clone(),
                turn_id,
            },
        ))
        .await;
}

fn permission_response_choice(result: &Value) -> Option<&'static str> {
    let outcome = result.get("outcome")?;
    if outcome.get("outcome")?.as_str()? != "selected" {
        return None;
    }
    match outcome.get("optionId")?.as_str()? {
        "allow_once" => Some("allow"),
        "allow_always" => Some("always_allow"),
        "reject_once" => Some("deny"),
        "reject_always" => Some("always_deny"),
        _ => None,
    }
}

fn permission_response_decision(result: Option<&Value>, is_error: bool) -> (&'static str, bool) {
    if is_error {
        return (PERMISSION_FALLBACK_CHOICE, true);
    }
    result
        .and_then(permission_response_choice)
        .map(|choice| (choice, false))
        .unwrap_or((PERMISSION_FALLBACK_CHOICE, true))
}

fn prompt_has_pending_permission(
    pending: &HashMap<String, PendingPermission>,
    prompt_request_id: &Value,
) -> bool {
    pending
        .values()
        .any(|permission| &permission.prompt_request_id == prompt_request_id)
}

fn expired_permission_request_ids(
    pending: &HashMap<String, PendingPermission>,
    now: Instant,
) -> Vec<String> {
    pending
        .iter()
        .filter(|(_, permission)| permission.deadline <= now)
        .map(|(id, _)| id.clone())
        .collect()
}

async fn respond_permission(client: &Arc<SocketCoreClient>, native_id: &str, choice: &str) -> bool {
    matches!(
        client
            .request(new_request(
                uuid::Uuid::new_v4().to_string(),
                CoreRequest::PermissionRespond {
                    id: native_id.to_owned(),
                    choice: choice.to_owned(),
                },
            ))
            .await,
        Ok(CoreResponse::Ack)
    )
}

async fn deny_pending_permissions(
    client: Option<&Arc<SocketCoreClient>>,
    pending: &mut HashMap<String, PendingPermission>,
    session_id: Option<&str>,
    prompt_request_id: Option<&Value>,
) {
    let ids = pending
        .iter()
        .filter(|(_, permission)| {
            session_id.is_none_or(|sid| permission.session_id == sid)
                && prompt_request_id.is_none_or(|id| &permission.prompt_request_id == id)
        })
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    for id in ids {
        if let Some(permission) = pending.remove(&id) {
            if let Some(client) = client {
                let _ =
                    respond_permission(client, &permission.native_id, PERMISSION_FALLBACK_CHOICE)
                        .await;
            }
        }
    }
}

async fn send_permission_request(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    session_id: &str,
    native_id: &str,
    tool: &str,
    path: Option<&str>,
) -> Result<String, crate::error::AppError> {
    let request_id = format!("acp-permission-{}", uuid::Uuid::new_v4());
    let frame = permission_request_frame(&request_id, session_id, native_id, tool, path);
    write_frame(stdout, frame).await?;
    Ok(request_id)
}

fn permission_request_frame(
    request_id: &str,
    session_id: &str,
    native_id: &str,
    tool: &str,
    path: Option<&str>,
) -> Value {
    let tool_name = bounded_acp_text(tool, 128);
    let mut tool_call = json!({
        "toolCallId": native_id,
        "title": format!("Permission request for {tool_name}"),
        "name": tool_name,
        "kind": acp_tool_kind(tool),
        "status": "pending"
    });
    if let Some(path) = path.filter(|path| !path.is_empty() && path.len() <= 4096) {
        let path = bounded_acp_text(path, 4096);
        tool_call["locations"] = json!([{ "path": path }]);
        tool_call["rawInput"] = json!({"path": path});
    }
    json!({
        "jsonrpc": "2.0",
        "id": request_id,
        "method": "session/request_permission",
        "params": {
            "sessionId": session_id,
            "toolCall": tool_call,
            "options": [
                {"optionId":"allow_once", "name":"Allow once", "kind":"allow_once"},
                {"optionId":"allow_always", "name":"Allow always", "kind":"allow_always"},
                {"optionId":"reject_once", "name":"Reject once", "kind":"reject_once"},
                {"optionId":"reject_always", "name":"Reject always", "kind":"reject_always"}
            ]
        }
    })
}

fn bounded_acp_text(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = 0;
    for (index, character) in value.char_indices() {
        let next = index + character.len_utf8();
        if next > max_bytes {
            break;
        }
        end = next;
    }
    value[..end].to_owned()
}

fn acp_tool_kind(tool: &str) -> &'static str {
    let tool = tool.to_ascii_lowercase();
    if tool.contains("read") || tool == "glob" || tool == "list" {
        "read"
    } else if tool.contains("delete") || tool.contains("remove") {
        "delete"
    } else if tool.contains("move") || tool.contains("rename") {
        "move"
    } else if tool.contains("search") || tool == "grep" {
        "search"
    } else if tool.contains("edit") || tool.contains("write") || tool.contains("patch") {
        "edit"
    } else if tool.contains("bash") || tool.contains("shell") || tool.contains("test") {
        "execute"
    } else if tool.contains("fetch") || tool.contains("web") {
        "fetch"
    } else if tool.contains("plan") || tool.contains("think") {
        "think"
    } else {
        "other"
    }
}

fn acp_agent_capabilities() -> Value {
    json!({
        "loadSession": true,
        "sessionCapabilities": {"close": {}, "list": {}, "resume": {}},
        "promptCapabilities": {"image": false, "audio": false, "embeddedContext": false}
    })
}

fn mcp_servers_unsupported(params: &Value) -> bool {
    params
        .get("mcpServers")
        .is_some_and(|servers| !servers.as_array().is_some_and(Vec::is_empty))
}

fn acp_session_list(sessions: &HashMap<String, SessionBinding>) -> Vec<Value> {
    let mut ordered: Vec<_> = sessions.iter().collect();
    ordered.sort_by_key(|(_, binding)| binding.opened_order);
    ordered
        .into_iter()
        .map(|(session_id, binding)| {
            let mut entry = json!({"sessionId": session_id});
            if let Some(cwd) = binding.root.as_ref() {
                entry["cwd"] = json!(cwd.to_string_lossy());
            }
            if let Some(title) = binding.title.as_deref() {
                entry["title"] = json!(title);
            }
            entry
        })
        .collect()
}

fn acp_mode_state() -> Value {
    json!({
        "currentModeId": "default",
        "availableModes": [{"id":"default", "name":"Default"}]
    })
}

async fn emit_available_commands(
    client: &Arc<SocketCoreClient>,
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    session_id: &str,
    project_id: &str,
    workspace_id: &str,
) -> Result<(), crate::error::AppError> {
    let response = client
        .request(new_request(
            uuid::Uuid::new_v4().to_string(),
            CoreRequest::CommandCatalog {
                scope: crate::protocol::core::CommandCatalogScopeDto {
                    project_id: project_id.to_owned(),
                    workspace_id: workspace_id.to_owned(),
                    session_id: Some(session_id.to_owned()),
                },
            },
        ))
        .await;
    let Ok(CoreResponse::CommandCatalog { catalog }) = response else {
        return Ok(());
    };
    let commands = catalog
        .commands
        .into_iter()
        .map(|command| {
            let name = command.name.strip_prefix('/').unwrap_or(&command.name);
            let mut value = json!({"name": name, "description": command.description});
            if let Some(form) = command
                .forms
                .iter()
                .find(|form| form.form.is_empty())
                .or_else(|| command.forms.first())
                .filter(|form| !form.argument_hint.trim().is_empty())
            {
                value["input"] = json!({"hint": form.argument_hint});
            }
            value
        })
        .collect::<Vec<_>>();
    update(
        stdout,
        session_id,
        json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": commands
        }),
    )
    .await
}

fn acp_plan_entries(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .take(128)
        .filter_map(|item| {
            let content = item
                .get("content")
                .or_else(|| item.get("description"))
                .or_else(|| item.get("title"))
                .and_then(Value::as_str)?;
            if content.is_empty() {
                return None;
            }
            let status = match item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending")
            {
                "done" | "complete" | "completed" => "completed",
                "in_progress" | "doing" => "in_progress",
                _ => "pending",
            };
            let priority = match item
                .get("priority")
                .and_then(Value::as_str)
                .unwrap_or("medium")
            {
                "high" | "low" => item
                    .get("priority")
                    .and_then(Value::as_str)
                    .unwrap_or("medium"),
                _ => "medium",
            };
            Some(json!({
                "content": bounded_acp_text(content, 1024),
                "priority": priority,
                "status": status
            }))
        })
        .collect()
}

async fn ensure_client(
    client: &mut Option<Arc<SocketCoreClient>>,
    events: &mut mpsc::Receiver<ClientEvent>,
    policy: Option<crate::policy_surface::CliPolicyOverride>,
    policy_applied: &mut bool,
    policy_lease: &mut Option<AcpPolicyLease>,
    policy_snapshot: &mut Option<crate::protocol::core::ExecutionPolicySnapshotDto>,
) -> Result<Arc<SocketCoreClient>, crate::error::AppError> {
    if let Some(client) = client {
        return Ok(Arc::clone(client));
    }
    if policy.is_some() && !*policy_applied {
        *policy_lease = Some(acquire_policy_lease()?);
    }
    let outcome = connect_or_start_daemon(ConnectOrStartOptions::for_default_paths())
        .await
        .map_err(|e| crate::error::AppError::Other(anyhow::anyhow!(e.to_string())))?;
    let connected = Arc::new(outcome.client);
    // The loss-aware subscription: a dropped event must reach the adapter as
    // a fact, so the adapter can tell the consumer its stream had a hole.
    *events = connected.subscribe_events();
    if let Some(policy) = policy {
        if !*policy_applied {
            *policy_snapshot = Some(apply_and_verify_policy(&connected, policy).await?);
            *policy_applied = true;
        }
    }
    *client = Some(Arc::clone(&connected));
    Ok(connected)
}

#[derive(Debug)]
struct AcpPolicyLease {
    _file: File,
}

fn acquire_policy_lease() -> Result<AcpPolicyLease, crate::error::AppError> {
    let root = std::env::var_os("CODEGG_DAEMON_HOME").ok_or_else(|| {
        crate::error::AppError::Other(anyhow::anyhow!(
            "explicit ACP policy overrides require a private CODEGG_DAEMON_HOME; refusing to mutate the default user daemon"
        ))
    })?;
    let root = PathBuf::from(root);
    std::fs::create_dir_all(&root)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("acp-policy-lease.lock"))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(crate::error::AppError::Other(anyhow::anyhow!(
                "another ACP policy trial is already active for this daemon root"
            )));
        }
        Err(std::fs::TryLockError::Error(error)) => {
            return Err(crate::error::AppError::Other(anyhow::anyhow!(
                "could not lock ACP policy trial admission: {error}"
            )));
        }
    }
    Ok(AcpPolicyLease { _file: file })
}

async fn apply_and_verify_policy(
    client: &Arc<SocketCoreClient>,
    policy: crate::policy_surface::CliPolicyOverride,
) -> Result<crate::protocol::core::ExecutionPolicySnapshotDto, crate::error::AppError> {
    use crate::protocol::core::{ApprovalModeDto, SandboxProfileDto};
    let (Some(approval_mode), Some(sandbox_profile)) =
        (policy.approval_mode, policy.sandbox_profile)
    else {
        return Err(crate::error::AppError::Other(anyhow::anyhow!(
            "ACP unattended policy requires both --approval-mode yolo and --sandbox full-host|workspace-write"
        )));
    };
    if approval_mode != codegg_core::approval::ApprovalMode::Yolo
        || !matches!(
            sandbox_profile,
            codegg_core::approval::SandboxProfile::FullHost
                | codegg_core::approval::SandboxProfile::WorkspaceWrite
        )
    {
        return Err(crate::error::AppError::Other(anyhow::anyhow!(
            "ACP unattended policy requires yolo with full-host or workspace-write"
        )));
    }
    let current_preference = client
        .request(new_request(
            uuid::Uuid::new_v4().to_string(),
            CoreRequest::ApprovalPreferenceGet,
        ))
        .await?;
    let expected_revision = match current_preference {
        CoreResponse::ApprovalPreference { preference } => Some(preference.revision),
        CoreResponse::Error { code, .. } if code == "preference_unavailable" => None,
        _ => {
            return Err(crate::error::AppError::Other(anyhow::anyhow!(
                "daemon could not read the current ACP policy revision"
            )));
        }
    };
    let set = client
        .request(new_request(
            uuid::Uuid::new_v4().to_string(),
            CoreRequest::RuntimePolicySet {
                approval_mode: Some(approval_mode.as_str().to_string()),
                sandbox_profile: Some(sandbox_profile.as_str().to_string()),
                expected_revision,
            },
        ))
        .await?;
    if !matches!(set, CoreResponse::ApprovalPreference { .. }) {
        return Err(crate::error::AppError::Other(anyhow::anyhow!(
            "daemon rejected explicit ACP runtime policy"
        )));
    }
    let effective = client
        .request(new_request(
            uuid::Uuid::new_v4().to_string(),
            CoreRequest::ExecutionPolicyGet { session_id: None },
        ))
        .await?;
    let CoreResponse::ExecutionPolicy { snapshot } = effective else {
        return Err(crate::error::AppError::Other(anyhow::anyhow!(
            "daemon did not return an effective ACP policy snapshot"
        )));
    };
    let expected_mode = match approval_mode {
        codegg_core::approval::ApprovalMode::Interactive => ApprovalModeDto::Interactive,
        codegg_core::approval::ApprovalMode::Automatic => ApprovalModeDto::Automatic,
        codegg_core::approval::ApprovalMode::Yolo => ApprovalModeDto::Yolo,
    };
    let expected_profile = match sandbox_profile {
        codegg_core::approval::SandboxProfile::ReadOnly => SandboxProfileDto::ReadOnly,
        codegg_core::approval::SandboxProfile::WorkspaceWrite => SandboxProfileDto::WorkspaceWrite,
        codegg_core::approval::SandboxProfile::FullHost => SandboxProfileDto::FullHost,
    };
    if snapshot.approval_mode != expected_mode || snapshot.sandbox_profile != expected_profile {
        return Err(crate::error::AppError::Other(anyhow::anyhow!(
            "daemon narrowed explicit ACP policy (requested approval={} sandbox={}, effective approval={} sandbox={}); refusing the trial",
            expected_mode.as_str(), expected_profile.as_str(), snapshot.approval_mode.as_str(), snapshot.sandbox_profile.as_str()
        )));
    }
    tracing::info!(
        requested_approval = expected_mode.as_str(),
        effective_approval = snapshot.approval_mode.as_str(),
        requested_sandbox = expected_profile.as_str(),
        effective_sandbox = snapshot.sandbox_profile.as_str(),
        policy_revision = ?snapshot.policy_revision,
        "verified daemon ACP policy"
    );
    Ok(snapshot)
}

fn absolute_cwd(params: &Value) -> Result<PathBuf, String> {
    let raw = params
        .get("cwd")
        .and_then(Value::as_str)
        .ok_or("session/new requires cwd")?;
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err("cwd must be absolute".into());
    }
    let canonical = path
        .canonicalize()
        .map_err(|e| format!("cwd is not accessible: {e}"))?;
    if !canonical.is_dir() {
        return Err("cwd must be a directory".into());
    }
    Ok(canonical)
}

fn session_id(params: &Value) -> Result<String, (i64, &'static str)> {
    params
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|session_id| !session_id.is_empty())
        .map(str::to_owned)
        .ok_or(ACP_SESSION_ID_REQUIRED)
}

fn session_binding_error(
    session_id: &str,
    sessions: &HashMap<String, SessionBinding>,
) -> Option<(i64, &'static str)> {
    (!sessions.contains_key(session_id)).then_some(ACP_SESSION_NOT_BOUND)
}

fn session_limit_error(
    session_id: &str,
    sessions: &HashMap<String, SessionBinding>,
) -> Option<(i64, &'static str)> {
    (!sessions.contains_key(session_id) && sessions.len() >= MAX_ACP_SESSIONS)
        .then_some(ACP_SESSION_LIMIT_REACHED)
}

async fn update_session_binding<F, Fut>(
    sessions: &mut HashMap<String, SessionBinding>,
    session_id: &str,
    replacement: Result<Option<SessionBinding>, crate::error::AppError>,
    mut unsubscribe: F,
) -> Result<(), crate::error::AppError>
where
    F: FnMut(CoreRequest) -> Fut,
    Fut: Future<Output = ()>,
{
    let replacement = replacement?;
    if let Some(previous) = sessions.remove(session_id) {
        if let Some(subscription_id) = previous.subscription_id {
            unsubscribe(CoreRequest::ProjectionUnsubscribe { subscription_id }).await;
        }
    }
    if let Some(binding) = replacement {
        sessions.insert(session_id.to_owned(), binding);
    }
    Ok(())
}

fn prompt_text(params: &Value) -> Result<String, crate::error::AppError> {
    let prompt = params
        .get("prompt")
        .and_then(Value::as_array)
        .ok_or_else(|| crate::error::AppError::Other(anyhow::anyhow!("prompt must be an array")))?;
    let mut out = String::new();
    for block in prompt {
        let block_type = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let text = match block_type {
            "text" => block
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    crate::error::AppError::Other(anyhow::anyhow!("text block is missing text"))
                })?
                .to_owned(),
            "resource_link" => {
                let uri = block.get("uri").and_then(Value::as_str).ok_or_else(|| {
                    crate::error::AppError::Other(anyhow::anyhow!(
                        "resource_link block is missing uri"
                    ))
                })?;
                let name = block.get("name").and_then(Value::as_str).ok_or_else(|| {
                    crate::error::AppError::Other(anyhow::anyhow!(
                        "resource_link block is missing name"
                    ))
                })?;
                let mut reference = format!(
                    "[Resource link: {}; uri: {}",
                    bounded_acp_text(name, 2048),
                    bounded_acp_text(uri, 4096)
                );
                if let Some(description) = block.get("description").and_then(Value::as_str) {
                    reference.push_str("; description: ");
                    reference.push_str(&bounded_acp_text(description, 4096));
                }
                if let Some(mime_type) = block.get("mimeType").and_then(Value::as_str) {
                    reference.push_str("; mimeType: ");
                    reference.push_str(&bounded_acp_text(mime_type, 256));
                }
                reference.push(']');
                reference
            }
            unsupported => {
                return Err(crate::error::AppError::Other(anyhow::anyhow!(
                    "unsupported prompt block type: {unsupported}"
                )));
            }
        };
        if out.len().saturating_add(text.len()) > MAX_FRAME_BYTES {
            return Err(crate::error::AppError::Other(anyhow::anyhow!(
                "prompt exceeds the 1 MiB limit"
            )));
        }
        out.push_str(&text);
    }
    Ok(out)
}

/// The agents, the names the caller may select, and the default agent name.
type NativeAgents = (
    Vec<crate::protocol::dto::Agent>,
    Vec<String>,
    Option<String>,
);

fn native_agents(
    _session_id: &str,
    project_root: Option<&Path>,
) -> Result<NativeAgents, crate::error::AppError> {
    let config = crate::core::load_config_or_default();
    let agents = agent::resolve_agents_with_context(&config, project_root)
        .map_err(|e| crate::error::AppError::Other(anyhow::anyhow!(e.to_string())))?;
    let selectable_agents = agents
        .iter()
        .filter(|agent| agent.resolved_axes().0)
        .map(|agent| agent.name.clone())
        .collect();
    let default_agent =
        agent::file_agents::find_default_agent(&agents).map(|agent| agent.name.clone());
    let agents = agents
        .into_iter()
        .map(|a| {
            serde_json::from_value(serde_json::to_value(a).unwrap_or_default())
                .map_err(crate::error::AppError::Json)
        })
        .collect::<Result<_, _>>()?;
    Ok((agents, selectable_agents, default_agent))
}

fn resolve_acp_agent_index(
    agents: &[crate::protocol::dto::Agent],
    selectable_agents: &[String],
    default_agent: Option<&str>,
    requested_agent: Option<&str>,
) -> Result<usize, &'static str> {
    if let Some(name) = requested_agent {
        let Some(index) = agents.iter().position(|agent| agent.name == name) else {
            return Err("requested CodeGG agent is unavailable");
        };
        if selectable_agents
            .iter()
            .any(|selectable| selectable == name)
        {
            return Ok(index);
        }
        return Err("requested CodeGG agent is not selectable");
    }

    default_agent
        .and_then(|name| agents.iter().position(|agent| agent.name == name))
        .or_else(|| {
            agents.iter().position(|agent| {
                selectable_agents
                    .iter()
                    .any(|selectable| selectable == &agent.name)
            })
        })
        .or_else(|| (!agents.is_empty()).then_some(0))
        .ok_or("no CodeGG agent is available")
}

async fn subscribe(
    client: &Arc<SocketCoreClient>,
    session_id: &str,
    cursor: Option<crate::protocol::projection::replay::ProjectionCursor>,
) -> Result<
    (
        Option<crate::protocol::projection::replay::ProjectionCursor>,
        Option<crate::protocol::projection::replay::ProjectionSubscriptionId>,
        Option<crate::protocol::projection::replay::ProjectionSnapshotBundle>,
    ),
    crate::error::AppError,
> {
    let response = client
        .request(new_request(
            uuid::Uuid::new_v4().to_string(),
            CoreRequest::ProjectionSubscribe {
                request: ProjectionSubscriptionRequest {
                    scope: ProjectionStreamKind::Session,
                    scope_id: session_id.to_owned(),
                    cursor,
                    projection_version: 1,
                },
            },
        ))
        .await?;
    match response {
        CoreResponse::ProjectionSubscribed {
            subscription_id,
            cursor,
            snapshot,
            ..
        } => Ok((Some(cursor), Some(subscription_id), Some(snapshot))),
        CoreResponse::Error { code, message } => Err(crate::error::AppError::Other(
            anyhow::anyhow!("{code}: {message}"),
        )),
        other => Err(crate::error::AppError::Other(anyhow::anyhow!(
            "unexpected projection subscription response: {other:?}"
        ))),
    }
}

async fn replay_snapshot(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    id: Value,
    sid: &str,
    snapshot: Option<crate::protocol::projection::replay::ProjectionSnapshotBundle>,
) -> Result<(), crate::error::AppError> {
    let Some(crate::protocol::projection::replay::ProjectionSnapshotBundle::One { snapshot }) =
        snapshot
    else {
        return write_result(stdout, id, json!({"sessionId": sid})).await;
    };
    let mut turns: Vec<_> = snapshot.recent_turns.iter().cloned().collect();
    if let Some(active) = snapshot.active_turn.clone() {
        turns.push(active);
    }
    turns.sort_by_key(|turn| turn.started_at);
    for turn in turns {
        for message in turn.messages {
            if message.visibility != crate::protocol::projection::dto::VisibilityClass::Public {
                continue;
            }
            let session_update = match message.role {
                crate::protocol::projection::dto::MessageRole::User => "user_message_chunk",
                crate::protocol::projection::dto::MessageRole::Assistant => "agent_message_chunk",
                crate::protocol::projection::dto::MessageRole::Tool
                | crate::protocol::projection::dto::MessageRole::System
                | crate::protocol::projection::dto::MessageRole::Reasoning => continue,
            };
            update(
                stdout,
                sid,
                json!({
                    "sessionUpdate": session_update,
                    "content": {"type": "text", "text": message.text}
                }),
            )
            .await?;
        }
    }
    write_result(stdout, id, json!({"sessionId": sid})).await
}

/// Report a hole in the event stream to the consumer.
///
/// The report rides an **optional**, namespaced session-update kind. A
/// consumer that does not know the kind ignores it and keeps working; a
/// consumer that does know it marks the affected span unmeasured. The turn
/// that was running, if any, also records the gap so the turn's own result
/// carries the fact.
async fn report_event_gap(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    prompt: Option<&mut ActivePrompt>,
    dropped: u64,
    source: &str,
) -> Result<(), crate::error::AppError> {
    tracing::warn!(dropped, source, "ACP event stream gap");
    if let Some(prompt) = prompt {
        prompt.gap_dropped = prompt.gap_dropped.saturating_add(dropped);
        update(
            stdout,
            &prompt.session_id,
            json!({
                "sessionUpdate": EVENT_GAP_SESSION_UPDATE,
                "dropped": dropped,
                "source": source,
            }),
        )
        .await?;
    }
    Ok(())
}

fn projection_argument_value(
    arguments: &crate::protocol::projection::dto::ToolArgumentProjection,
) -> Option<Value> {
    match arguments {
        crate::protocol::projection::dto::ToolArgumentProjection::Inline { arguments } => {
            Some(serde_json::from_str(arguments).unwrap_or_else(|_| json!(arguments)))
        }
        crate::protocol::projection::dto::ToolArgumentProjection::Summary { summary } => {
            Some(json!(summary))
        }
        crate::protocol::projection::dto::ToolArgumentProjection::TruncatedArguments { .. }
        | crate::protocol::projection::dto::ToolArgumentProjection::Handle { .. } => None,
    }
}

fn projection_output_text(
    output: &crate::protocol::projection::dto::ToolOutputProjection,
) -> Option<&str> {
    match output {
        crate::protocol::projection::dto::ToolOutputProjection::Inline { output } => Some(output),
        crate::protocol::projection::dto::ToolOutputProjection::Summary { summary } => {
            Some(summary)
        }
        crate::protocol::projection::dto::ToolOutputProjection::TruncatedOutput {
            preview, ..
        } => Some(preview),
        crate::protocol::projection::dto::ToolOutputProjection::Pending
        | crate::protocol::projection::dto::ToolOutputProjection::Handle { .. } => None,
    }
}

fn tool_location(root: Option<&Path>, arguments: &Value) -> Option<String> {
    let raw = arguments
        .as_object()?
        .get("path")
        .or_else(|| arguments.get("file_path"))
        .or_else(|| arguments.get("filePath"))?
        .as_str()?;
    if raw.is_empty() || raw.len() > 4096 {
        return None;
    }
    let root = root?;
    let supplied = Path::new(raw);
    if supplied
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    let resolved = if supplied.is_absolute() {
        supplied.to_path_buf()
    } else {
        root.join(supplied)
    };
    resolved
        .starts_with(root)
        .then(|| resolved.to_string_lossy().into_owned())
}

fn acp_usage_update(
    input_tokens: Option<usize>,
    output_tokens: Option<usize>,
    context_limit: Option<usize>,
) -> Option<Value> {
    let (Some(input), Some(output), Some(size)) = (input_tokens, output_tokens, context_limit)
    else {
        return None;
    };
    Some(json!({
        "sessionUpdate": "usage_update",
        "used": input.saturating_add(output),
        "size": size
    }))
}

async fn emit_projection_tool_start(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    prompt: &mut ActivePrompt,
    tool: &crate::protocol::projection::dto::ToolProjection,
) -> Result<(), crate::error::AppError> {
    if tool.visibility != crate::protocol::projection::dto::VisibilityClass::Public
        || prompt.safe_tool_metadata.contains_key(&tool.tool_id)
    {
        return Ok(());
    }
    let title = bounded_acp_text(&tool.tool_name, 256);
    prompt.safe_tool_metadata.insert(
        tool.tool_id.clone(),
        SafeToolMetadata {
            title: tool.tool_name.clone(),
            action: None,
            task_agent: None,
        },
    );
    let arguments = projection_argument_value(&tool.arguments);
    update(stdout, &prompt.session_id, {
        let mut value = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": tool.tool_id,
            "title": title,
            "name": tool.tool_name,
            "kind": acp_tool_kind(&tool.tool_name),
            "status": "in_progress"
        });
        if let Some(arguments) = arguments.as_ref() {
            value["rawInput"] = arguments.clone();
            if let Some(path) = tool_location(prompt.root.as_deref(), arguments) {
                value["locations"] = json!([{ "path": path }]);
            }
        }
        value
    })
    .await
}

async fn emit_projection_tool_finish(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    prompt: &mut ActivePrompt,
    tool_id: &str,
    status: &str,
    output: Option<&str>,
) -> Result<(), crate::error::AppError> {
    if prompt.safe_tool_metadata.remove(tool_id).is_none() || prompt.close_requested {
        return Ok(());
    }
    let output = output.map(|text| bounded_acp_text(text, 16 * 1024));
    update(stdout, &prompt.session_id, {
        let mut value = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": tool_id,
            "status": status
        });
        if let Some(output) = output {
            value["rawOutput"] = json!(output);
            value["content"] = json!([{
                "type": "content",
                "content": {"type": "text", "text": output}
            }]);
        }
        value
    })
    .await
}

async fn handle_event(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    prompt: &mut ActivePrompt,
    event: &EventEnvelope<CoreEvent>,
) -> Result<bool, crate::error::AppError> {
    let is_projection = matches!(event.payload, CoreEvent::ProjectionStreamEvent { .. });
    if is_projection {
        if !projection_event_matches(event, prompt) {
            return Ok(false);
        }
    } else if !prompt.can_accept(event) {
        return Ok(false);
    }
    if let CoreEvent::ProjectionStreamEvent { envelope, .. } = &event.payload {
        let Some(turn_id) = envelope.turn_id.as_deref() else {
            return Ok(false);
        };
        if !prompt.bind_turn(turn_id) {
            return Ok(false);
        }
        if prompt.close_requested {
            return Ok(true);
        }
        match &envelope.payload {
            ProjectionEvent::MessageAppended { message }
                if message.visibility
                    == crate::protocol::projection::dto::VisibilityClass::Public =>
            {
                let session_update = match &message.role {
                    crate::protocol::projection::dto::MessageRole::User => {
                        Some("user_message_chunk")
                    }
                    crate::protocol::projection::dto::MessageRole::Assistant => {
                        Some("agent_message_chunk")
                    }
                    crate::protocol::projection::dto::MessageRole::Tool
                    | crate::protocol::projection::dto::MessageRole::System
                    | crate::protocol::projection::dto::MessageRole::Reasoning => None,
                };
                if let Some(session_update) = session_update {
                    update(stdout, &prompt.session_id, json!({
                        "sessionUpdate": session_update,
                        "content": {"type": "text", "text": bounded_acp_text(&message.text, 16 * 1024)}
                    })).await?;
                }
            }
            ProjectionEvent::ToolStarted { tool } => {
                emit_projection_tool_start(stdout, prompt, tool).await?;
            }
            ProjectionEvent::ToolCompleted {
                tool_id,
                output,
                success,
                ..
            } => {
                emit_projection_tool_finish(
                    stdout,
                    prompt,
                    tool_id,
                    acp_tool_terminal_status(*success),
                    projection_output_text(output),
                )
                .await?;
            }
            ProjectionEvent::ToolFailed { tool_id, error, .. } => {
                emit_projection_tool_finish(stdout, prompt, tool_id, "failed", Some(error)).await?;
            }
            ProjectionEvent::WorkPlanUpdated { plan, .. } => {
                let items = plan
                    .items
                    .iter()
                    .map(|item| {
                        json!({
                            "content": item.description,
                            "status": item.status,
                            "priority": "medium"
                        })
                    })
                    .collect::<Vec<_>>();
                update(
                    stdout,
                    &prompt.session_id,
                    json!({
                        "sessionUpdate": "plan",
                        "entries": acp_plan_entries(&items)
                    }),
                )
                .await?;
            }
            ProjectionEvent::TurnCompleted {
                input_tokens,
                output_tokens,
                context_limit,
                ..
            } => {
                if let Some(usage) = acp_usage_update(*input_tokens, *output_tokens, *context_limit)
                {
                    update(stdout, &prompt.session_id, usage).await?;
                }
            }
            _ => {}
        }
    } else {
        match &event.payload {
            CoreEvent::TurnStarted { turn_id, .. } => {
                if !prompt.bind_turn(turn_id) {
                    return Ok(false);
                }
            }
            CoreEvent::TodoListUpdated { items, .. } => {
                update(
                    stdout,
                    &prompt.session_id,
                    json!({
                        "sessionUpdate": "plan",
                        "entries": acp_plan_entries(items)
                    }),
                )
                .await?;
            }
            CoreEvent::ToolStarted {
                turn_id,
                tool_name,
                tool_id,
                arguments,
                ..
            } => {
                let Some(turn_id) = turn_id.as_deref() else {
                    return Ok(false);
                };
                if !prompt.bind_turn(turn_id) {
                    return Ok(false);
                }
                if !prompt.close_requested {
                    if let Some(existing) = prompt.safe_tool_metadata.get_mut(tool_id) {
                        existing.action = safe_native_action(tool_name, arguments);
                        existing.task_agent =
                            if tool_name == "task" && existing.action.as_deref() == Some("spawn") {
                                safe_task_spawn_agent(arguments)
                            } else {
                                None
                            };
                        return Ok(true);
                    }
                    let placement_observation =
                        safe_task_placement_observation(tool_name, arguments);
                    let safe_action = safe_native_action(tool_name, arguments);
                    let task_agent =
                        if tool_name == "task" && safe_action.as_deref() == Some("spawn") {
                            safe_task_spawn_agent(arguments)
                        } else {
                            None
                        };
                    prompt.safe_tool_metadata.insert(
                        tool_id.clone(),
                        SafeToolMetadata {
                            title: tool_name.clone(),
                            action: safe_action.clone(),
                            task_agent,
                        },
                    );
                    update(stdout, &prompt.session_id, {
                        let mut update = json!({
                            "sessionUpdate":"tool_call",
                            "toolCallId":tool_id,
                            "title":tool_name,
                            "kind":acp_tool_kind(tool_name),
                            "status":"in_progress",
                            "codeggArgumentsSha256":sha256_text(arguments),
                            "codeggAction":safe_action,
                        });
                        if let Some(observation) = placement_observation {
                            update["codeggTaskPlacement"] = observation;
                        }
                        if tool_name == "job" {
                            update["codeggJobIdArgumentState"] =
                                json!(safe_job_id_argument_state(arguments));
                            if let Some(job_id_sha256) = safe_job_id_argument_sha256(arguments) {
                                update["codeggJobIdArgumentSha256"] = json!(job_id_sha256);
                            }
                        }
                        if tool_name == "task" && safe_action.as_deref() == Some("get") {
                            if let Some(task_id_sha256) = safe_task_get_id_sha256(arguments) {
                                update["codeggTaskIdSha256"] = json!(task_id_sha256);
                            }
                        }
                        if tool_name == "task"
                            && matches!(
                                safe_action.as_deref(),
                                Some("status" | "wait" | "continue")
                            )
                        {
                            if let Some(run_id_sha256) = safe_task_run_id_sha256(arguments) {
                                update["codeggTaskRunIdSha256"] = json!(run_id_sha256);
                            }
                        }
                        update
                    })
                    .await?;
                }
            }
            CoreEvent::ToolCompleted {
                turn_id,
                tool_id,
                output,
                success,
                ..
            } => {
                let Some(turn_id) = turn_id.as_deref() else {
                    return Ok(false);
                };
                if !prompt.bind_turn(turn_id) {
                    return Ok(false);
                }
                let safe_tool = prompt.safe_tool_metadata.remove(tool_id);
                if !prompt.close_requested && safe_tool.is_some() {
                    let placement_accepted =
                        output.contains("Placement rationale:") && output.contains("Run: ");
                    update(stdout, &prompt.session_id, {
                        let output_preview = bounded_acp_text(output, 16 * 1024);
                        let mut update = json!({
                        "sessionUpdate":"tool_call_update",
                        "toolCallId":tool_id,
                        "status":acp_tool_terminal_status(*success),
                        "rawOutput":output_preview,
                        "content":[{"type":"content", "content":{"type":"text", "text":output_preview}}],
                        });
                        if let Some(error_class) = safe_test_submit_error_class(
                            safe_tool.as_ref().map(|tool| tool.title.as_str()),
                            safe_tool.as_ref().and_then(|tool| tool.action.as_deref()),
                            *success,
                            output,
                        ) {
                            update["codeggToolErrorClass"] = json!(error_class);
                        }
                        if placement_accepted {
                            update["codeggPlacementAccepted"] = json!(true);
                        }
                        if safe_tool.as_ref().is_some_and(|tool| {
                            tool.title == "task" && tool.action.as_deref() == Some("spawn")
                        }) {
                            if let Some(mut task_ids) = safe_task_spawn_metadata(output) {
                                task_ids["agent"] = json!(safe_tool
                                    .as_ref()
                                    .and_then(|tool| tool.task_agent.as_deref())
                                    .unwrap_or("other"));
                                update["codeggTaskSpawn"] = task_ids;
                            }
                        }
                        if safe_tool.as_ref().is_some_and(|tool| {
                            tool.title == "task" && tool.action.as_deref() == Some("get")
                        }) {
                            if let Some(task_result) = safe_task_result_metadata(output) {
                                update["codeggTaskResult"] = task_result;
                            }
                        }
                        update
                    })
                    .await?;
                }
            }
            _ => {}
        }
    }
    Ok(true)
}

fn safe_native_action(tool_name: &str, arguments: &str) -> Option<String> {
    match tool_name {
        "job" => serde_json::from_str::<Value>(arguments)
            .ok()
            .and_then(|value| {
                value
                    .get("action")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .filter(|action| matches!(action.as_str(), "status" | "wait" | "output" | "cancel")),
        "task" => safe_task_action(arguments),
        "test" => Some("submit".to_owned()),
        _ => None,
    }
}

fn safe_task_action(arguments: &str) -> Option<String> {
    let input: Value = serde_json::from_str(arguments).ok()?;
    let action = input
        .as_object()?
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("spawn");
    matches!(action, "spawn" | "get" | "status" | "wait" | "continue").then(|| action.to_owned())
}

fn safe_test_submit_error_class(
    tool: Option<&str>,
    action: Option<&str>,
    success: bool,
    output: &str,
) -> Option<&'static str> {
    if success || tool != Some("test") || action != Some("submit") {
        return None;
    }

    let output = output
        .trim_start()
        .strip_prefix("Error: ")
        .unwrap_or(output.trim_start());
    Some(if output.starts_with("tool not found:") {
        "tool_not_found"
    } else if output.starts_with("tool execution failed:") {
        "tool_execution_failed"
    } else if output.starts_with("tool timeout:") {
        "tool_timeout"
    } else if output.starts_with("permission denied:") {
        "permission_denied"
    } else if output.starts_with("tool formatting failed:") {
        "tool_formatting_failed"
    } else if output.starts_with("tool disabled:") {
        "tool_disabled"
    } else if output.starts_with("no workspace root was resolved") {
        "missing_workspace_root"
    } else if output.starts_with("refusing to start a ") {
        "shared_process_denied"
    } else if output.starts_with("execution backend unavailable:") {
        "execution_backend_unavailable"
    } else if output.starts_with("I/O error:") {
        "io_error"
    } else if output.starts_with("network error:") {
        "network_error"
    } else {
        "unclassified"
    })
}

fn safe_job_id_argument_state(arguments: &str) -> &'static str {
    let Ok(input) = serde_json::from_str::<Value>(arguments) else {
        return "invalid_json";
    };
    let Some(object) = input.as_object() else {
        return "not_object";
    };
    match object.get("job_id") {
        None => "missing",
        Some(Value::String(value)) if value.is_empty() => "empty_string",
        Some(Value::String(_)) => "string",
        Some(_) => "non_string",
    }
}

fn safe_job_id_argument_sha256(arguments: &str) -> Option<String> {
    let input: Value = serde_json::from_str(arguments).ok()?;
    let object = input.as_object()?;
    let action = object.get("action").and_then(Value::as_str)?;
    if !matches!(action, "status" | "wait" | "output" | "cancel") {
        return None;
    }
    let job_id = object.get("job_id").and_then(Value::as_str)?;
    if job_id.is_empty() || job_id.len() > 256 {
        return None;
    }
    let canonical = uuid::Uuid::parse_str(job_id)
        .map(|id| id.hyphenated().to_string())
        .unwrap_or_else(|_| job_id.to_owned());
    Some(sha256_text(&canonical))
}

fn safe_task_get_id_sha256(arguments: &str) -> Option<String> {
    let input: Value = serde_json::from_str(arguments).ok()?;
    let object = input.as_object()?;
    if object.get("action").and_then(Value::as_str) != Some("get") {
        return None;
    }
    let task_id = object.get("task_id").and_then(Value::as_str)?;
    valid_opaque_task_id(task_id).then(|| sha256_text(task_id))
}

fn safe_task_run_id_sha256(arguments: &str) -> Option<String> {
    let input: Value = serde_json::from_str(arguments).ok()?;
    let object = input.as_object()?;
    if !matches!(
        object.get("action").and_then(Value::as_str),
        Some("status" | "wait" | "continue")
    ) {
        return None;
    }
    let run_id = object.get("run_id").and_then(Value::as_str)?;
    valid_opaque_task_id(run_id).then(|| sha256_text(run_id))
}

fn safe_task_spawn_agent(arguments: &str) -> Option<String> {
    let input: Value = serde_json::from_str(arguments).ok()?;
    let object = input.as_object()?;
    if object
        .get("action")
        .and_then(Value::as_str)
        .is_some_and(|action| action != "spawn")
    {
        return None;
    }
    let agent = object
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or(crate::agent::names::GENERAL);
    Some(if agent == crate::agent::names::VERIFIER {
        "verifier".to_owned()
    } else {
        "other".to_owned()
    })
}

fn valid_opaque_task_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn task_result_identity(output: &str) -> Option<(&str, &str, &str)> {
    // Durable task-get responses place these three typed fields after the
    // result reference. The child result itself is arbitrary text, so parse
    // only the final bounded metadata block and never persist its contents.
    let metadata_start = output.rfind("\nResult ref: ")?;
    let metadata = &output[metadata_start + 1..];
    let task_id = metadata
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("Task: "))?;
    let run_id = metadata
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("Run: "))?;
    let status = metadata
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("Status: "))?;
    let status = status.split_whitespace().next()?;
    let allowed_status = matches!(
        status,
        "created"
            | "queued"
            | "preparing"
            | "running"
            | "waiting"
            | "cancelling"
            | "completed"
            | "failed"
            | "interrupted"
            | "cancelled"
    );
    (task_id != run_id
        && valid_opaque_task_id(task_id)
        && valid_opaque_task_id(run_id)
        && allowed_status)
        .then_some((task_id, run_id, status))
}

fn safe_task_spawn_metadata(output: &str) -> Option<Value> {
    if !output.starts_with("Task queued\n") {
        return None;
    }
    let (task_id, run_id, status) = task_result_identity_for_spawn(output)?;
    Some(json!({
        "task_id_sha256": sha256_text(task_id),
        "run_id_sha256": sha256_text(run_id),
        "run_status": status,
    }))
}

fn task_result_identity_for_spawn(output: &str) -> Option<(&str, &str, &str)> {
    let task_id = output
        .lines()
        .find_map(|line| line.strip_prefix("Task: "))?;
    let run_id = output.lines().find_map(|line| line.strip_prefix("Run: "))?;
    let status = output
        .lines()
        .find_map(|line| line.strip_prefix("Status: "))?;
    let status = status.split_whitespace().next()?;
    let allowed_status = matches!(status, "queued" | "running" | "completed" | "failed");
    (task_id != run_id
        && valid_opaque_task_id(task_id)
        && valid_opaque_task_id(run_id)
        && allowed_status)
        .then_some((task_id, run_id, status))
}

fn safe_task_result_metadata(output: &str) -> Option<Value> {
    // Durable TaskTool::get returns a JSON envelope whose `text` member holds
    // the human-readable record. Inspect only that typed member; the recorded
    // child summary is arbitrary and may itself contain misleading labels.
    let parsed = serde_json::from_str::<Value>(output).ok();
    let text = match parsed.as_ref() {
        Some(Value::Object(object)) => object.get("text")?.as_str()?,
        _ => output,
    };
    if !text.starts_with("Recorded result") {
        return None;
    }
    let (task_id, run_id, status) = task_result_identity(text)?;
    Some(json!({
        "task_id_sha256": sha256_text(task_id),
        "run_id_sha256": sha256_text(run_id),
        "run_status": status,
    }))
}

fn safe_task_placement_observation(tool_name: &str, arguments: &str) -> Option<Value> {
    if tool_name != "task" {
        return None;
    }
    let input: Value = serde_json::from_str(arguments).ok()?;
    let object = input.as_object()?;
    let action = object.get("action")?.as_str()?;
    if action == "spawn" {
        let placement = object
            .get("placement")
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let allowed = [
            "auto",
            "isolated_new",
            "serialized_shared",
            "existing_managed_read_only",
        ];
        return Some(json!({
            "action": action,
            "requested": if allowed.contains(&placement) { placement } else { "invalid" },
            "worktree_id_present": object.get("worktree_id").is_some_and(Value::is_string),
        }));
    }
    if action == "spawn_many" {
        let group_placement = object
            .get("placement")
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let allowed = [
            "auto",
            "isolated_new",
            "serialized_shared",
            "existing_managed_read_only",
        ];
        let requests = object
            .get("requests")
            .and_then(Value::as_array)
            .map(|requests| {
                requests
                    .iter()
                    .map(|request| {
                        let child = request.as_object();
                        let placement = child
                            .and_then(|child| child.get("placement"))
                            .and_then(Value::as_str)
                            .unwrap_or(group_placement);
                        json!({
                            "requested": if allowed.contains(&placement) { placement } else { "invalid" },
                            "worktree_id_present": child
                                .and_then(|child| child.get("worktree_id"))
                                .is_some_and(Value::is_string),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        return Some(json!({ "action": action, "requests": requests }));
    }
    None
}

fn sha256_text(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn event_is_terminal(event: &EventEnvelope<CoreEvent>, prompt: &ActivePrompt) -> bool {
    match &event.payload {
        CoreEvent::TurnCompleted { turn_id, .. } => {
            prompt.can_accept(event)
                && event.session_id.as_deref() == Some(prompt.session_id.as_str())
                && prompt.turn_id.as_deref() == Some(turn_id.as_str())
        }
        CoreEvent::TurnFailed { turn_id, .. } => {
            prompt.can_accept(event)
                && event.session_id.as_deref() == Some(prompt.session_id.as_str())
                && turn_id.as_deref() == prompt.turn_id.as_deref()
        }
        CoreEvent::ProjectionStreamEvent { envelope, .. } => match (
            projection_event_matches(event, prompt),
            envelope.turn_id.as_deref(),
            &envelope.payload,
        ) {
            (true, Some(event_turn), ProjectionEvent::TurnCompleted { turn_id, .. })
            | (true, Some(event_turn), ProjectionEvent::TurnFailed { turn_id, .. }) => {
                prompt.turn_id.as_deref() == Some(event_turn) && turn_id == event_turn
            }
            _ => false,
        },
        _ => false,
    }
}

fn projection_event_matches(event: &EventEnvelope<CoreEvent>, prompt: &ActivePrompt) -> bool {
    let CoreEvent::ProjectionStreamEvent {
        subscription_id,
        envelope,
        ..
    } = &event.payload
    else {
        return false;
    };
    let Some(expected_subscription) = prompt.projection_subscription_id.as_ref() else {
        return false;
    };
    subscription_id == expected_subscription
        && envelope.session_id.as_deref() == Some(prompt.session_id.as_str())
        && envelope.event_seq > prompt.projection_event_floor
        && envelope.turn_id.as_deref().is_some_and(|turn| {
            prompt
                .turn_id
                .as_deref()
                .is_none_or(|expected| expected == turn)
        })
}

fn event_is_permission_pending(event: &EventEnvelope<CoreEvent>, prompt: &ActivePrompt) -> bool {
    if !prompt.can_accept(event) || event.session_id.as_deref() != Some(prompt.session_id.as_str())
    {
        return false;
    }
    match &event.payload {
        CoreEvent::PermissionPending {
            session_id,
            turn_id: Some(turn_id),
            ..
        } => {
            session_id == &prompt.session_id && prompt.turn_id.as_deref() == Some(turn_id.as_str())
        }
        _ => false,
    }
}

fn terminal_stop_reason(event: &EventEnvelope<CoreEvent>) -> Option<&'static str> {
    match &event.payload {
        CoreEvent::TurnCompleted { stop_reason, .. } => Some(map_acp_stop_reason(stop_reason)),
        CoreEvent::TurnFailed { .. } => None,
        CoreEvent::ProjectionStreamEvent { envelope, .. } => match &envelope.payload {
            ProjectionEvent::TurnCompleted { stop_reason, .. } => {
                Some(map_acp_stop_reason(stop_reason))
            }
            ProjectionEvent::TurnFailed { .. } => None,
            _ => None,
        },
        _ => None,
    }
}

fn terminal_usage(event: &EventEnvelope<CoreEvent>) -> Value {
    let usage = match &event.payload {
        CoreEvent::TurnCompleted {
            turn_id,
            input_tokens,
            output_tokens,
            cached_tokens,
            reasoning_tokens,
            provider_allowance_micros,
            context_limit,
            ..
        } => Some((
            turn_id.as_str(),
            input_tokens,
            output_tokens,
            cached_tokens,
            reasoning_tokens,
            context_limit,
            provider_allowance_micros,
        )),
        CoreEvent::ProjectionStreamEvent { envelope, .. } => match &envelope.payload {
            ProjectionEvent::TurnCompleted {
                turn_id,
                input_tokens,
                output_tokens,
                cached_tokens,
                reasoning_tokens,
                provider_allowance_micros,
                context_limit,
                ..
            } => Some((
                turn_id.as_str(),
                input_tokens,
                output_tokens,
                cached_tokens,
                reasoning_tokens,
                context_limit,
                provider_allowance_micros,
            )),
            _ => None,
        },
        _ => None,
    };
    match usage {
        Some((turn_id, input, output, cached, reasoning, context, allowance)) => json!({
            "turnId": turn_id,
            "inputTokens": input,
            "outputTokens": output,
            "cachedTokens": cached,
            "reasoningTokens": reasoning,
            "contextLimit": context,
            "providerAllowanceUsd": allowance.map(|micros| micros as f64 / 1_000_000.0),
        }),
        None => Value::Null,
    }
}

/// Build the `-32010` JSON-RPC error `data` payload for a failed turn.
///
/// The payload carries the redacted failure class and the usage
/// provenance, and nothing else. It NEVER carries
/// `CoreEvent::TurnFailed.message`: that message embeds upstream provider
/// text and can carry credentials, so it stays in the local transcript.
///
/// The usage provenance distinguishes four facts that are easy to
/// conflate:
///
/// - `reported` — the provider reported token counts
/// - `not_observed` — the turn ended before any provider response
/// - `not_provided` — a provider response arrived but reported no tokens
/// - `lost_at_projection` — the native layer had usage, but this event
///   came through the projection stream, which does not carry it
/// - `unspecified` — availability could not be established
fn terminal_failure_data(prompt: &ActivePrompt, event: &EventEnvelope<CoreEvent>) -> Value {
    use crate::protocol::core::{TurnFailureCategory, UsageAvailability};

    let (category, usage, absent_reason) = match &event.payload {
        CoreEvent::TurnFailed {
            category, usage, ..
        } => (*category, *usage, UsageAvailability::Unspecified),
        CoreEvent::ProjectionStreamEvent { envelope, .. } => match &envelope.payload {
            ProjectionEvent::TurnFailed {
                category, usage, ..
            } => (*category, *usage, UsageAvailability::LostAtProjection),
            _ => (None, None, UsageAvailability::Unspecified),
        },
        _ => (None, None, UsageAvailability::Unspecified),
    };

    let category = category.unwrap_or(TurnFailureCategory::NativeFailureUnspecified);
    let (counts, reason) = match usage {
        Some(usage) => (Some(usage), usage.availability),
        None => (None, absent_reason),
    };

    // `codeggUsage` is null whenever the provider reported neither token
    // counts nor an OpenCode Go allowance. Missing fields stay null.
    let usage_value = match counts {
        Some(usage)
            if usage.input_tokens.is_some()
                || usage.output_tokens.is_some()
                || usage.cached_tokens.is_some()
                || usage.reasoning_tokens.is_some()
                || usage.provider_allowance_micros.is_some() =>
        {
            json!({
                "inputTokens": usage.input_tokens,
                "outputTokens": usage.output_tokens,
                "cachedTokens": usage.cached_tokens,
                "reasoningTokens": usage.reasoning_tokens,
                "providerAllowanceUsd": usage
                    .provider_allowance_micros
                    .map(|micros| micros as f64 / 1_000_000.0),
            })
        }
        _ => Value::Null,
    };

    json!({
        "kind": "turn_failed",
        "sessionId": prompt.session_id,
        "turnId": prompt.turn_id,
        "codeggFailureCategory": category.as_str(),
        "codeggUsage": usage_value,
        "codeggUsageReason": reason.as_str(),
    })
}

#[cfg(test)]
fn tool_arguments_sha256(arguments: &ToolArgumentProjection) -> Option<String> {
    let text = match arguments {
        ToolArgumentProjection::Inline { arguments } => arguments,
        ToolArgumentProjection::Summary { summary } => summary,
        ToolArgumentProjection::TruncatedArguments { preview, .. } => preview,
        ToolArgumentProjection::Handle { .. } => return None,
    };
    Some(format!("{:x}", Sha256::digest(text.as_bytes())))
}

fn map_acp_stop_reason(native: &str) -> &'static str {
    match native {
        "cancelled" | "canceled" => "cancelled",
        "max_tokens" => "max_tokens",
        "max_turn_requests" => "max_turn_requests",
        "refusal" => "refusal",
        _ => "end_turn",
    }
}

async fn update(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    sid: &str,
    update: Value,
) -> Result<(), crate::error::AppError> {
    write_notification(
        stdout,
        "session/update",
        json!({"sessionId":sid,"update":update}),
    )
    .await
}
async fn write_result(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    id: Value,
    result: Value,
) -> Result<(), crate::error::AppError> {
    write_frame(stdout, json!({"jsonrpc":"2.0","id":id,"result":result})).await
}
async fn write_error(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    id: Value,
    code: i64,
    message: &str,
) -> Result<(), crate::error::AppError> {
    write_error_with_data(stdout, id, code, message, Value::Null).await
}

async fn write_error_with_data(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    id: Value,
    code: i64,
    message: &str,
    data: Value,
) -> Result<(), crate::error::AppError> {
    write_frame(stdout, error_frame(id, code, message, data)).await
}

/// Build the JSON-RPC error frame.
///
/// Pure so the wire shape (code, message, data) can be asserted without a
/// stdout writer.
fn error_frame(id: Value, code: i64, message: &str, data: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message,"data":data}})
}
async fn write_notification(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    method: &str,
    params: Value,
) -> Result<(), crate::error::AppError> {
    write_frame(
        stdout,
        json!({"jsonrpc":"2.0","method":method,"params":params}),
    )
    .await
}
async fn write_frame(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    frame: Value,
) -> Result<(), crate::error::AppError> {
    let text = serde_json::to_string(&frame).map_err(crate::error::AppError::Json)?;
    let mut out = stdout.lock().await;
    out.write_all(text.as_bytes())
        .await
        .map_err(crate::error::AppError::Io)?;
    out.write_all(b"\n")
        .await
        .map_err(crate::error::AppError::Io)?;
    out.flush().await.map_err(crate::error::AppError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session_binding(
        subscription_id: Option<crate::protocol::projection::replay::ProjectionSubscriptionId>,
        opened_order: usize,
    ) -> SessionBinding {
        SessionBinding {
            subscription_id,
            cursor: None,
            root: None,
            title: None,
            opened_order,
        }
    }

    #[test]
    fn prompt_rejects_a_session_bound_only_on_another_connection() {
        let other_connection =
            HashMap::from([("session-other".to_owned(), test_session_binding(None, 0))]);
        let connection = HashMap::new();

        assert!(other_connection.contains_key("session-other"));
        assert_eq!(
            session_binding_error("session-other", &connection),
            Some(ACP_SESSION_NOT_BOUND)
        );
        assert!(connection.is_empty());
        assert_eq!(
            session_id(&json!({"sessionId":""})),
            Err(ACP_SESSION_ID_REQUIRED)
        );
    }

    #[test]
    fn load_and_resume_cap_refuses_new_ids_but_allows_rebinding() {
        let sessions: HashMap<_, _> = (0..MAX_ACP_SESSIONS)
            .map(|index| {
                let session_id = format!("session-{index}");
                (session_id, test_session_binding(None, index))
            })
            .collect();

        assert_eq!(
            session_limit_error("new-session", &sessions),
            Some(ACP_SESSION_LIMIT_REACHED)
        );
        assert_eq!(session_limit_error("session-0", &sessions), None);
        assert_eq!(sessions.len(), MAX_ACP_SESSIONS);
    }

    #[tokio::test]
    async fn rebind_and_close_unsubscribe_the_previous_and_current_subscriptions() {
        let old_subscription =
            crate::protocol::projection::replay::ProjectionSubscriptionId::new("old-subscription");
        let new_subscription =
            crate::protocol::projection::replay::ProjectionSubscriptionId::new("new-subscription");
        let mut sessions = HashMap::from([(
            "session-1".to_owned(),
            test_session_binding(Some(old_subscription.clone()), 0),
        )]);
        let unsubscribed = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let observed = Arc::clone(&unsubscribed);

        update_session_binding(
            &mut sessions,
            "session-1",
            Ok(Some(test_session_binding(
                Some(new_subscription.clone()),
                1,
            ))),
            move |request| {
                let observed = Arc::clone(&observed);
                async move {
                    match request {
                        CoreRequest::ProjectionUnsubscribe { subscription_id } => {
                            observed.lock().await.push(subscription_id);
                        }
                        other => panic!("unexpected request: {other:?}"),
                    }
                }
            },
        )
        .await
        .expect("replace session binding");

        assert_eq!(sessions.len(), 1);
        assert_eq!(
            sessions["session-1"].subscription_id,
            Some(new_subscription.clone())
        );
        assert_eq!(
            unsubscribed.lock().await.as_slice(),
            &[old_subscription.clone()]
        );

        let observed = Arc::clone(&unsubscribed);
        update_session_binding(&mut sessions, "session-1", Ok(None), move |request| {
            let observed = Arc::clone(&observed);
            async move {
                match request {
                    CoreRequest::ProjectionUnsubscribe { subscription_id } => {
                        observed.lock().await.push(subscription_id);
                    }
                    other => panic!("unexpected request: {other:?}"),
                }
            }
        })
        .await
        .expect("close session binding");

        assert!(sessions.is_empty());
        assert_eq!(
            unsubscribed.lock().await.as_slice(),
            &[old_subscription, new_subscription]
        );
    }

    #[tokio::test]
    async fn failed_binding_replacement_keeps_the_previous_subscription() {
        let old_subscription =
            crate::protocol::projection::replay::ProjectionSubscriptionId::new("old-subscription");
        let mut sessions = HashMap::from([(
            "session-1".to_owned(),
            test_session_binding(Some(old_subscription.clone()), 0),
        )]);

        let result = update_session_binding(
            &mut sessions,
            "session-1",
            Err(crate::error::AppError::Other(anyhow::anyhow!(
                "subscription failed"
            ))),
            |_| async {},
        )
        .await;

        assert!(result.is_err());
        assert_eq!(sessions.len(), 1);
        assert_eq!(
            sessions["session-1"].subscription_id,
            Some(old_subscription)
        );
    }

    #[test]
    fn task_action_telemetry_is_typed_and_does_not_expose_arguments() {
        assert_eq!(
            safe_task_action(r#"{"action":"spawn","prompt":"private reviewer instructions"}"#),
            Some("spawn".to_owned())
        );
        assert_eq!(
            safe_task_action(r#"{"action":"get","task_id":"task-1"}"#),
            Some("get".to_owned())
        );
        assert_eq!(
            safe_task_action(r#"{"action":"continue","run_id":"private-run"}"#),
            Some("continue".to_owned())
        );
        let run_id = "private-run";
        let digest =
            safe_task_run_id_sha256(&json!({"action":"continue","run_id":run_id}).to_string())
                .expect("continue run identity digest");
        assert_eq!(digest, sha256_text(run_id));
        assert!(!digest.contains(run_id));
        assert_eq!(safe_task_action(r#"{"action":"board"}"#), None);
        assert_eq!(
            safe_task_action(r#"{"prompt":"legacy default spawn"}"#),
            Some("spawn".to_owned())
        );
    }

    #[test]
    fn failed_background_test_submit_projects_only_allowlisted_error_class() {
        let private_detail = "Error: tool execution failed: PRIVATE_PATH and PRIVATE_TEST";
        let class =
            safe_test_submit_error_class(Some("test"), Some("submit"), false, private_detail);
        assert_eq!(class, Some("tool_execution_failed"));
        let encoded = serde_json::to_string(&class).expect("serialize safe class");
        assert!(!encoded.contains("PRIVATE_PATH"));
        assert!(!encoded.contains("PRIVATE_TEST"));

        assert_eq!(
            safe_test_submit_error_class(
                Some("test"),
                Some("submit"),
                false,
                "Error: permission denied: secret"
            ),
            Some("permission_denied")
        );
        assert_eq!(
            safe_test_submit_error_class(Some("test"), Some("submit"), false, "novel secret"),
            Some("unclassified")
        );
        assert_eq!(
            safe_test_submit_error_class(
                Some("test"),
                Some("submit"),
                true,
                "tool execution failed: detail"
            ),
            None
        );
        assert_eq!(
            safe_test_submit_error_class(
                Some("bash"),
                Some("submit"),
                false,
                "tool execution failed: detail"
            ),
            None
        );
    }

    #[test]
    fn job_id_argument_telemetry_keeps_only_shape_and_presence() {
        assert_eq!(
            safe_job_id_argument_state(r#"{"action":"status"}"#),
            "missing"
        );
        assert_eq!(
            safe_job_id_argument_state(r#"{"action":"status","job_id":7}"#),
            "non_string"
        );
        assert_eq!(
            safe_job_id_argument_state(r#"{"action":"status","job_id":""}"#),
            "empty_string"
        );
        let projected =
            safe_job_id_argument_state(r#"{"action":"status","job_id":"private-job-id"}"#);
        assert_eq!(projected, "string");
        assert!(!projected.contains("private-job-id"));
        assert_eq!(safe_job_id_argument_state("not-json"), "invalid_json");
        assert_eq!(safe_job_id_argument_state("[]"), "not_object");
    }

    #[test]
    fn job_id_argument_digest_is_action_scoped_and_never_exposes_the_id() {
        let id = "5a4c2d88-29a7-4ea7-b617-1833bcb6c80b";
        let args = format!(r#"{{"action":"status","job_id":"{id}"}}"#);
        let digest = safe_job_id_argument_sha256(&args).expect("status ID digest");
        assert_eq!(digest, sha256_text(id));
        assert!(!digest.contains(id));

        let uppercase = format!(r#"{{"action":"wait","job_id":"{}"}}"#, id.to_uppercase());
        assert_eq!(
            safe_job_id_argument_sha256(&uppercase),
            Some(sha256_text(id))
        );
        assert!(safe_job_id_argument_sha256(r#"{"action":"submit","job_id":"x"}"#).is_none());
        assert!(safe_job_id_argument_sha256(r#"{"action":"status"}"#).is_none());
        assert!(safe_job_id_argument_sha256(r#"{"action":"status","job_id":7}"#).is_none());
        assert!(safe_job_id_argument_sha256(&format!(
            r#"{{"action":"status","job_id":"{}"}}"#,
            "x".repeat(257)
        ))
        .is_none());
    }

    #[test]
    fn durable_task_get_projection_hashes_ids_and_keeps_only_terminal_metadata() {
        let task_id = "task-123";
        let run_id = "run-456";
        let args = format!(r#"{{"action":"get","task_id":"{task_id}"}}"#);
        let text = format!("Recorded result (completed)\nNo reproducible findings.\nResult ref: agent-run-result:{run_id}\nTask: {task_id}\nRun: {run_id}\nStatus: completed");
        let output = json!({
            "recorded_result": "No reproducible findings.",
            "result_ref": format!("agent-run-result:{run_id}"),
            "text": text,
        })
        .to_string();
        assert_eq!(safe_task_get_id_sha256(&args), Some(sha256_text(task_id)));
        let metadata = safe_task_result_metadata(&output).expect("durable task result");
        assert_eq!(metadata["task_id_sha256"], sha256_text(task_id));
        assert_eq!(metadata["run_id_sha256"], sha256_text(run_id));
        assert_eq!(metadata["run_status"], "completed");
        assert!(!metadata.to_string().contains(task_id));
        assert!(!metadata.to_string().contains(run_id));
        assert!(safe_task_result_metadata("Status: completed\nordinary output").is_none());
        assert!(safe_task_result_metadata(
            r#"{"recorded_result":"Task: task-123\nRun: run-456\nStatus: completed","text":"Recorded result: absent"}"#
        )
        .is_none());
        assert!(safe_task_result_metadata(
            &("Recorded result (completed)\nResult ref: x\nTask: invalid id\n".to_owned()
                + "Run: run-456\nStatus: completed")
        )
        .is_none());
    }

    #[test]
    fn task_run_observation_hashes_only_explicit_status_wait_or_continue_run_ids() {
        assert_eq!(
            safe_task_run_id_sha256(r#"{"action":"status","run_id":"run-456"}"#),
            Some(sha256_text("run-456"))
        );
        assert_eq!(
            safe_task_run_id_sha256(r#"{"action":"wait","run_id":"run-456"}"#),
            Some(sha256_text("run-456"))
        );
        assert_eq!(
            safe_task_run_id_sha256(r#"{"action":"continue","run_id":"run-456"}"#),
            Some(sha256_text("run-456"))
        );
        assert_eq!(
            safe_task_run_id_sha256(r#"{"action":"status","task_id":"task-123"}"#),
            None
        );
        assert_eq!(
            safe_task_run_id_sha256(r#"{"action":"get","run_id":"run-456"}"#),
            None
        );
    }

    #[test]
    fn task_spawn_projection_hashes_returned_ids_without_persisting_them() {
        let output = "Task queued\nTask: task-123\nRun: run-456\nStatus: queued";
        let metadata = safe_task_spawn_metadata(output).expect("durable task spawn");
        assert_eq!(metadata["task_id_sha256"], sha256_text("task-123"));
        assert_eq!(metadata["run_id_sha256"], sha256_text("run-456"));
        assert_eq!(metadata["run_status"], "queued");
        assert!(!metadata.to_string().contains("task-123"));
        assert!(!metadata.to_string().contains("run-456"));
        assert!(safe_task_spawn_metadata("Task queued\nTask: x\nRun: x\nStatus: queued").is_none());
    }

    #[test]
    fn acp_selection_requires_selectable_agent_and_defaults_by_declaration() {
        let agents = vec![
            crate::protocol::dto::Agent {
                name: "build".to_string(),
                ..Default::default()
            },
            crate::protocol::dto::Agent {
                name: "general".to_string(),
                ..Default::default()
            },
        ];
        let selectable = vec!["general".to_string()];
        assert_eq!(
            resolve_acp_agent_index(&agents, &selectable, Some("build"), None),
            Ok(0),
        );
        assert_eq!(
            resolve_acp_agent_index(&agents, &selectable, Some("build"), Some("build")),
            Err("requested CodeGG agent is not selectable"),
        );
        assert_eq!(
            resolve_acp_agent_index(&agents, &selectable, Some("build"), Some("general")),
            Ok(1),
        );
    }

    #[test]
    fn task_spawn_agent_projection_only_distinguishes_the_read_only_verifier() {
        assert_eq!(
            safe_task_spawn_agent(r#"{"action":"spawn","agent":"verifier"}"#),
            Some("verifier".to_owned())
        );
        assert_eq!(
            safe_task_spawn_agent(r#"{"action":"spawn","agent":"research"}"#),
            Some("other".to_owned())
        );
        assert_eq!(
            safe_task_spawn_agent(r#"{"action":"spawn"}"#),
            Some("other".to_owned())
        );
        assert_eq!(
            safe_task_spawn_agent(r#"{"action":"get","agent":"verifier"}"#),
            None
        );
    }

    #[test]
    fn task_placement_telemetry_keeps_only_the_typed_mode_and_id_presence() {
        let projected = safe_task_placement_observation(
            "task",
            r#"{"action":"spawn","placement":"existing_managed_read_only","worktree_id":"private-id"}"#,
        )
        .expect("task placement should be projected");
        assert_eq!(projected["requested"], "existing_managed_read_only");
        assert_eq!(projected["worktree_id_present"], true);
        assert!(!projected.to_string().contains("private-id"));
        assert!(safe_task_placement_observation("read", r#"{"path":"private/path"}"#).is_none());
    }

    #[test]
    fn spawn_many_placement_telemetry_resolves_per_child_enum_without_ids() {
        let projected = safe_task_placement_observation(
            "task",
            r#"{"action":"spawn_many","placement":"auto","requests":[{"placement":"isolated_new"},{"placement":"existing_managed_read_only","worktree_id":"private-id"}]}"#,
        )
        .expect("group placement should be projected");
        assert_eq!(projected["requests"][0]["requested"], "isolated_new");
        assert_eq!(
            projected["requests"][1]["requested"],
            "existing_managed_read_only"
        );
        assert_eq!(projected["requests"][1]["worktree_id_present"], true);
        assert!(!projected.to_string().contains("private-id"));
    }

    fn prompt() -> ActivePrompt {
        ActivePrompt {
            request_id: json!(1),
            session_id: "session-1".into(),
            submission_event_floor: 10,
            projection_event_floor: 10,
            projection_subscription_id: Some(
                crate::protocol::projection::replay::ProjectionSubscriptionId("sub-1".into()),
            ),
            root: None,
            turn_id: None,
            cancel_requested: false,
            close_requested: false,
            cancel_sent: false,
            gap_dropped: 0,
            safe_tool_metadata: HashMap::new(),
        }
    }

    fn event(seq: u64, session_id: &str, payload: CoreEvent) -> EventEnvelope<CoreEvent> {
        EventEnvelope {
            protocol_version: 1,
            event_seq: seq,
            timestamp_ms: 0,
            session_id: Some(session_id.into()),
            turn_id: None,
            payload,
        }
    }

    fn projection_event(
        seq: u64,
        subscription: &str,
        session: &str,
        turn: &str,
        payload: ProjectionEvent,
    ) -> EventEnvelope<CoreEvent> {
        EventEnvelope {
            protocol_version: 1,
            event_seq: 0,
            timestamp_ms: 0,
            session_id: None,
            turn_id: None,
            payload: CoreEvent::ProjectionStreamEvent {
                subscription_id: crate::protocol::projection::replay::ProjectionSubscriptionId(
                    subscription.into(),
                ),
                stream_id: crate::protocol::projection::replay::ProjectionStreamId(
                    "stream-1".into(),
                ),
                envelope: crate::protocol::projection::event::ProjectionEnvelope {
                    protocol_version: 1,
                    event_seq: seq,
                    timestamp_ms: 0,
                    session_id: Some(session.into()),
                    turn_id: Some(turn.into()),
                    scope: crate::protocol::projection::event::ProjectionStreamScope::Session,
                    payload,
                },
            },
        }
    }

    #[test]
    fn projection_stream_uses_nested_session_turn_subscription_and_cursor() {
        let mut active = prompt();
        active.turn_id = Some("turn-1".into());
        let terminal = projection_event(
            11,
            "sub-1",
            "session-1",
            "turn-1",
            ProjectionEvent::TurnCompleted {
                turn_id: "turn-1".into(),
                stop_reason: "stop".into(),
                completed_at: 0,
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                reasoning_tokens: None,
                provider_allowance_micros: None,
                context_limit: None,
            },
        );
        assert!(projection_event_matches(&terminal, &active));
        assert!(event_is_terminal(&terminal, &active));
        assert!(!projection_event_matches(
            &projection_event(
                10,
                "sub-1",
                "session-1",
                "turn-1",
                ProjectionEvent::TurnCompleted {
                    turn_id: "turn-1".into(),
                    stop_reason: "stop".into(),
                    completed_at: 0,
                    input_tokens: None,
                    output_tokens: None,
                    cached_tokens: None,
                    reasoning_tokens: None,
                    provider_allowance_micros: None,
                    context_limit: None,
                }
            ),
            &active
        ));
        assert!(!projection_event_matches(
            &projection_event(
                11,
                "other-sub",
                "session-1",
                "turn-1",
                ProjectionEvent::TurnCompleted {
                    turn_id: "turn-1".into(),
                    stop_reason: "stop".into(),
                    completed_at: 0,
                    input_tokens: None,
                    output_tokens: None,
                    cached_tokens: None,
                    reasoning_tokens: None,
                    provider_allowance_micros: None,
                    context_limit: None,
                }
            ),
            &active
        ));
    }

    #[test]
    fn acp_harness_extensions_expose_turn_usage_and_argument_fingerprint() {
        let completed = event(
            13,
            "session-1",
            CoreEvent::TurnCompleted {
                session_id: "session-1".into(),
                turn_id: "turn-1".into(),
                stop_reason: "end_turn".into(),
                input_tokens: Some(120),
                output_tokens: Some(35),
                cached_tokens: Some(20),
                reasoning_tokens: Some(8),
                provider_allowance_micros: Some(1_250_000),
                context_limit: Some(8192),
            },
        );
        assert_eq!(terminal_usage(&completed)["inputTokens"], 120);
        assert_eq!(terminal_usage(&completed)["outputTokens"], 35);
        assert_eq!(terminal_usage(&completed)["providerAllowanceUsd"], 1.25);
        assert!(tool_arguments_sha256(&ToolArgumentProjection::Inline {
            arguments: "{\"path\":\"src/lib.rs\"}".into(),
        })
        .is_some());
        assert_eq!(
            sha256_text("{\"path\":\"src/lib.rs\"}"),
            tool_arguments_sha256(&ToolArgumentProjection::Inline {
                arguments: "{\"path\":\"src/lib.rs\"}".into(),
            })
            .unwrap()
        );
        assert_eq!(
            tool_arguments_sha256(&ToolArgumentProjection::Handle {
                handle: "private".into(),
                byte_length: 10,
            }),
            None
        );

        // The SUCCESS path's `codeggUsage` shape is frozen: the failure
        // class and the usage reason belong to the failure payload only.
        let success_usage = terminal_usage(&completed);
        let keys: Vec<&str> = success_usage
            .as_object()
            .expect("success usage is an object")
            .keys()
            .map(String::as_str)
            .collect();
        for expected in [
            "turnId",
            "inputTokens",
            "outputTokens",
            "cachedTokens",
            "reasoningTokens",
            "providerAllowanceUsd",
            "contextLimit",
        ] {
            assert!(keys.contains(&expected), "missing {expected} in {keys:?}");
        }
        for forbidden in ["codeggFailureCategory", "codeggUsageReason"] {
            assert!(
                !keys.contains(&forbidden),
                "success usage must not carry {forbidden}"
            );
        }
    }

    #[test]
    fn acp_turn_failed_error_carries_the_redacted_category_and_usage() {
        use crate::protocol::core::{TurnFailureCategory, TurnUsage, UsageAvailability};

        let mut active = prompt();
        active.turn_id = Some("turn-1".into());
        let failed = event(
            11,
            "session-1",
            CoreEvent::TurnFailed {
                session_id: "session-1".into(),
                turn_id: Some("turn-1".into()),
                // A provider message with a credential-shaped string in it:
                // none of this may reach the wire payload.
                message: "Agent error: provider error: 529 overloaded sk-live-SECRET".into(),
                category: Some(TurnFailureCategory::ProviderRequestBudget),
                usage: Some(TurnUsage {
                    input_tokens: Some(120),
                    output_tokens: Some(35),
                    cached_tokens: Some(20),
                    reasoning_tokens: None,
                    provider_allowance_micros: None,
                    availability: UsageAvailability::Reported,
                }),
            },
        );

        let data = terminal_failure_data(&active, &failed);
        let frame = error_frame(
            json!(1),
            ACP_TURN_FAILED_CODE,
            "native turn failed",
            data.clone(),
        );

        assert_eq!(frame["error"]["code"], -32010);
        assert_eq!(data["kind"], "turn_failed");
        assert_eq!(data["sessionId"], "session-1");
        assert_eq!(data["turnId"], "turn-1");
        assert_eq!(data["codeggFailureCategory"], "provider_request_budget");
        assert_eq!(data["codeggUsage"]["inputTokens"], 120);
        assert_eq!(data["codeggUsage"]["outputTokens"], 35);
        assert_eq!(data["codeggUsage"]["cachedTokens"], 20);
        assert_eq!(data["codeggUsage"]["reasoningTokens"], Value::Null);
        assert_eq!(data["codeggUsageReason"], "reported");

        // The provider message is never projected into the payload.
        let rendered = data.to_string();
        assert!(
            !rendered.contains("SECRET"),
            "the payload must not carry provider text: {rendered}"
        );
        assert!(
            !rendered.contains("529"),
            "the payload must not carry the provider message: {rendered}"
        );
    }

    #[test]
    fn acp_native_turn_failure_without_usage_reports_unspecified() {
        let mut active = prompt();
        active.turn_id = Some("turn-1".into());
        let failed = event(
            11,
            "session-1",
            CoreEvent::TurnFailed {
                session_id: "session-1".into(),
                turn_id: Some("turn-1".into()),
                message: "Agent error: provider turn cancelled".into(),
                category: Some(crate::protocol::core::TurnFailureCategory::Cancelled),
                usage: None,
            },
        );

        let data = terminal_failure_data(&active, &failed);
        assert_eq!(data["codeggFailureCategory"], "cancelled");
        assert_eq!(data["codeggUsage"], Value::Null);
        assert_eq!(data["codeggUsageReason"], "unspecified");
    }

    #[test]
    fn acp_projection_turn_failure_without_usage_reports_lost_at_projection() {
        let mut active = prompt();
        active.turn_id = Some("turn-1".into());
        let failed = projection_event(
            11,
            "sub-1",
            "session-1",
            "turn-1",
            ProjectionEvent::TurnFailed {
                turn_id: "turn-1".into(),
                message: "projection carried failure".into(),
                failed_at: 0,
                category: None,
                usage: None,
            },
        );

        let data = terminal_failure_data(&active, &failed);
        assert_eq!(data["kind"], "turn_failed");
        assert_eq!(data["sessionId"], "session-1");
        assert_eq!(data["turnId"], "turn-1");
        assert_eq!(data["codeggUsage"], Value::Null);
        assert_eq!(data["codeggUsageReason"], "lost_at_projection");
        assert_eq!(data["codeggFailureCategory"], "native_failure_unspecified");
    }

    #[test]
    fn acp_projection_turn_failure_keeps_a_reported_category_and_usage() {
        use crate::protocol::core::{TurnFailureCategory, TurnUsage, UsageAvailability};

        let mut active = prompt();
        active.turn_id = Some("turn-1".into());
        let failed = projection_event(
            11,
            "sub-1",
            "session-1",
            "turn-1",
            ProjectionEvent::TurnFailed {
                turn_id: "turn-1".into(),
                message: "projection carried failure".into(),
                failed_at: 0,
                category: Some(TurnFailureCategory::ProviderTransport),
                usage: Some(TurnUsage {
                    input_tokens: Some(11),
                    output_tokens: None,
                    cached_tokens: None,
                    reasoning_tokens: None,
                    provider_allowance_micros: None,
                    availability: UsageAvailability::Reported,
                }),
            },
        );

        let data = terminal_failure_data(&active, &failed);
        assert_eq!(data["codeggFailureCategory"], "provider_transport");
        assert_eq!(data["codeggUsage"]["inputTokens"], 11);
        assert_eq!(data["codeggUsage"]["outputTokens"], Value::Null);
        assert_eq!(data["codeggUsageReason"], "reported");
    }

    #[test]
    fn lifecycle_rejects_pre_submission_and_neighbor_events() {
        let active = prompt();
        let before = event(
            10,
            "session-1",
            CoreEvent::TurnStarted {
                session_id: "session-1".into(),
                turn_id: "turn-1".into(),
            },
        );
        assert!(!active.can_accept(&before));
        let neighbor = event(
            11,
            "session-2",
            CoreEvent::TurnStarted {
                session_id: "session-2".into(),
                turn_id: "turn-2".into(),
            },
        );
        assert!(!active.can_accept(&neighbor));
        assert!(active.turn_id.is_none());
    }

    #[test]
    fn lifecycle_binds_one_turn_and_rejects_stale_terminal_events() {
        let mut active = prompt();
        let started = event(
            11,
            "session-1",
            CoreEvent::TurnStarted {
                session_id: "session-1".into(),
                turn_id: "turn-1".into(),
            },
        );
        assert!(active.can_accept(&started));
        assert!(active.bind_turn("turn-1"));
        assert!(!active.bind_turn("turn-2"));

        let stale = event(
            12,
            "session-1",
            CoreEvent::TurnCompleted {
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                reasoning_tokens: None,
                provider_allowance_micros: None,
                context_limit: None,
                session_id: "session-1".into(),
                turn_id: "turn-2".into(),
                stop_reason: "end_turn".into(),
            },
        );
        assert!(!event_is_terminal(&stale, &active));
        let terminal = event(
            13,
            "session-1",
            CoreEvent::TurnCompleted {
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                reasoning_tokens: None,
                provider_allowance_micros: None,
                context_limit: None,
                session_id: "session-1".into(),
                turn_id: "turn-1".into(),
                stop_reason: "end_turn".into(),
            },
        );
        assert!(event_is_terminal(&terminal, &active));
    }

    #[test]
    fn cancellation_and_close_are_pending_and_idempotent() {
        let mut active = prompt();
        active.cancel(false);
        active.cancel(true);
        assert!(active.cancel_requested);
        assert!(active.close_requested);
        assert!(!active.cancel_sent);
        assert!(active.bind_turn("turn-1"));
        active.cancel_sent = true;
        active.cancel(true);
        assert!(active.cancel_sent);
    }

    #[test]
    fn permission_pending_is_correlated_to_the_active_session_and_turn() {
        let mut active = prompt();
        active.bind_turn("turn-1");
        let pending = event(
            11,
            "session-1",
            CoreEvent::PermissionPending {
                id: "permission-1".into(),
                session_id: "session-1".into(),
                turn_id: Some("turn-1".into()),
                tool: "bash".into(),
                path: None,
            },
        );
        assert!(event_is_permission_pending(&pending, &active));
        let stale = event(
            12,
            "session-1",
            CoreEvent::PermissionPending {
                id: "permission-2".into(),
                session_id: "session-1".into(),
                turn_id: Some("turn-2".into()),
                tool: "bash".into(),
                path: None,
            },
        );
        assert!(!event_is_permission_pending(&stale, &active));
    }

    #[test]
    fn terminal_outcome_does_not_mislabel_failure_as_cancellation() {
        let failed = event(
            11,
            "session-1",
            CoreEvent::TurnFailed {
                session_id: "session-1".into(),
                turn_id: Some("turn-1".into()),
                message: "provider unavailable".into(),
                category: None,
                usage: None,
            },
        );
        assert_eq!(terminal_stop_reason(&failed), None);

        let completed = event(
            12,
            "session-1",
            CoreEvent::TurnCompleted {
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                reasoning_tokens: None,
                provider_allowance_micros: None,
                context_limit: None,
                session_id: "session-1".into(),
                turn_id: "turn-1".into(),
                stop_reason: "end_turn".into(),
            },
        );
        assert_eq!(terminal_stop_reason(&completed), Some("end_turn"));
    }

    #[test]
    fn acp_maps_only_known_standard_stop_reasons() {
        assert_eq!(map_acp_stop_reason("max_tokens"), "max_tokens");
        assert_eq!(
            map_acp_stop_reason("max_turn_requests"),
            "max_turn_requests"
        );
        assert_eq!(map_acp_stop_reason("refusal"), "refusal");
        assert_eq!(map_acp_stop_reason("cancelled"), "cancelled");
        assert_eq!(map_acp_stop_reason("vendor_specific"), "end_turn");
    }

    #[test]
    fn permission_request_and_response_mapping_are_fail_closed() {
        let request = permission_request_frame(
            "acp-permission-1",
            "session-1",
            "permission-1",
            "bash",
            Some("src/main.rs"),
        );
        assert_eq!(request["method"], "session/request_permission");
        assert_eq!(request["params"]["sessionId"], "session-1");
        assert_eq!(request["params"]["toolCall"]["toolCallId"], "permission-1");
        assert_eq!(request["params"]["toolCall"]["kind"], "execute");
        assert_eq!(
            request["params"]["toolCall"]["locations"][0]["path"],
            "src/main.rs"
        );
        assert_eq!(request["params"]["options"].as_array().unwrap().len(), 4);

        for (option, choice) in [
            ("allow_once", "allow"),
            ("allow_always", "always_allow"),
            ("reject_once", "deny"),
            ("reject_always", "always_deny"),
        ] {
            let result = json!({"outcome":{"outcome":"selected", "optionId":option}});
            assert_eq!(
                permission_response_decision(Some(&result), false),
                (choice, false)
            );
        }
        let cancelled = json!({"outcome":{"outcome":"cancelled"}});
        assert_eq!(
            permission_response_decision(Some(&cancelled), false),
            ("deny", true)
        );
        assert_eq!(permission_response_decision(None, true), ("deny", true));
        let invalid = json!({"outcome":{"outcome":"selected", "optionId":"unknown"}});
        assert_eq!(
            permission_response_decision(Some(&invalid), false),
            ("deny", true)
        );
    }

    #[test]
    fn a_prompt_has_only_one_pending_permission_and_timeout_is_bounded() {
        let now = Instant::now();
        let mut pending = HashMap::new();
        pending.insert(
            "rpc-1".into(),
            PendingPermission {
                native_id: "native-1".into(),
                session_id: "session-1".into(),
                prompt_request_id: json!(1),
                deadline: now - Duration::from_secs(1),
            },
        );
        pending.insert(
            "rpc-2".into(),
            PendingPermission {
                native_id: "native-2".into(),
                session_id: "session-1".into(),
                prompt_request_id: json!(2),
                deadline: now + Duration::from_secs(1),
            },
        );
        assert!(prompt_has_pending_permission(&pending, &json!(1)));
        assert!(!prompt_has_pending_permission(&pending, &json!(3)));
        assert_eq!(expired_permission_request_ids(&pending, now), vec!["rpc-1"]);
        assert_eq!(PERMISSION_FALLBACK_CHOICE, "deny");
    }

    #[test]
    fn session_capabilities_and_bound_session_list_match_supported_methods() {
        let capabilities = acp_agent_capabilities();
        assert_eq!(capabilities["loadSession"], true);
        assert_eq!(capabilities["sessionCapabilities"]["list"], json!({}));
        assert_eq!(capabilities["sessionCapabilities"]["close"], json!({}));
        assert_eq!(capabilities["sessionCapabilities"]["resume"], json!({}));
        assert_eq!(capabilities["promptCapabilities"]["image"], false);

        let mut sessions = HashMap::new();
        for (id, order, title) in [("session-2", 2, "Second"), ("session-1", 1, "First")] {
            sessions.insert(
                id.to_owned(),
                SessionBinding {
                    subscription_id: None,
                    cursor: None,
                    root: Some(PathBuf::from(format!("/workspace/{id}"))),
                    title: Some(title.to_owned()),
                    opened_order: order,
                },
            );
        }
        let entries = acp_session_list(&sessions);
        assert_eq!(entries[0]["sessionId"], "session-1");
        assert_eq!(entries[0]["cwd"], "/workspace/session-1");
        assert_eq!(entries[0]["title"], "First");
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn mode_mcp_plan_and_usage_mappings_are_truthful_and_bounded() {
        assert_eq!(acp_mode_state()["availableModes"][0]["id"], "default");
        assert!(!mcp_servers_unsupported(&json!({"mcpServers":[]})));
        assert!(mcp_servers_unsupported(
            &json!({"mcpServers":[{"name":"x"}]})
        ));
        assert!(mcp_servers_unsupported(&json!({"mcpServers":{}})));
        assert_eq!(
            acp_plan_entries(&[json!({"content":"ship", "status":"done", "priority":"high"})]),
            vec![json!({"content":"ship", "status":"completed", "priority":"high"})]
        );
        assert_eq!(
            acp_usage_update(Some(3), Some(4), Some(10)),
            Some(json!({
                "sessionUpdate":"usage_update", "used":7, "size":10
            }))
        );
        assert_eq!(acp_usage_update(Some(3), None, Some(10)), None);
    }

    #[test]
    fn tool_failure_projection_remains_failed_in_acp() {
        assert_eq!(acp_tool_terminal_status(true), "completed");
        assert_eq!(acp_tool_terminal_status(false), "failed");
    }
}

async fn write_core_error(
    stdout: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>,
    id: Value,
    response: CoreResponse,
) -> Result<(), crate::error::AppError> {
    match response {
        CoreResponse::Error { code, message } => {
            write_error(stdout, id, -32000, &format!("{code}: {message}")).await
        }
        _ => write_error(stdout, id, -32000, "native daemon rejected the request").await,
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;

    #[test]
    fn rejects_relative_and_missing_cwd() {
        assert!(absolute_cwd(&json!({"cwd":"relative"})).is_err());
        assert!(absolute_cwd(&json!({})).is_err());
    }

    #[test]
    fn accepts_text_prompt_and_rejects_named_unsupported_blocks() {
        let text = prompt_text(&json!({"prompt":[{"type":"text","text":"hello"}]})).unwrap();
        assert_eq!(text, "hello");
        let error = prompt_text(&json!({"prompt":[{"type":"image","data":"x"}]}))
            .expect_err("image blocks remain unsupported");
        assert!(error.to_string().contains("image"));
    }

    #[test]
    fn resource_links_become_bounded_prompt_text_without_fetching() {
        let text = prompt_text(&json!({"prompt":[
            {"type":"text","text":"inspect "},
            {"type":"resource_link","uri":"file:///outside/private.txt","name":"private.txt",
             "description":"reference only", "mimeType":"text/plain"}
        ]}))
        .unwrap();
        assert!(
            text.contains("inspect [Resource link: private.txt; uri: file:///outside/private.txt")
        );
        assert!(text.contains("description: reference only; mimeType: text/plain"));
        assert!(text.len() < 16 * 1024);
    }

    #[test]
    fn rejects_oversized_prompt() {
        let text = "x".repeat(MAX_FRAME_BYTES + 1);
        assert!(prompt_text(&json!({"prompt":[{"type":"text","text":text}]})).is_err());
    }
}
