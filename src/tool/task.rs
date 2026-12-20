use async_trait::async_trait;
use codegg_core::jobs::ExecutionTarget;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

use crate::agent::run_control::{ControlActor, ControlOutcome, RunControlService};
use crate::agent::worker::{SubAgentRequest, SubAgentSpawner};
use crate::bus::global::GlobalEventBus;
use crate::error::ToolError;
use crate::tool::{StructuredToolResult, Tool, ToolCategory, ToolExecutionContext};
use codegg_core::agent_convergence::ConvergenceStore;
use codegg_core::agent_run::{AgentRunBudget, AgentRunStore, NewAgentRun, NewAgentTask};
use codegg_core::agent_run_control::AgentRunControlKind;
use codegg_core::agent_run_group::{
    AgentRunGroupOwner, AgentRunGroupService, AgentRunGroupSummary, GroupActor, NewAgentRunGroup,
    RunJoinPolicy, MAX_GROUP_MEMBERS,
};
use codegg_core::identity::{
    AgentRunGroupId, AgentRunId, AgentTaskId, ProjectId, RepositoryId, WorkspaceId,
    WorkstreamClaimId,
};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubAgentTask {
    pub id: u64,
    pub description: String,
    pub prompt: String,
    pub agent: String,
    pub status: TaskStatus,
    pub result: Option<String>,
    pub parent_id: Option<String>,
    pub denied_tools: Vec<String>,
    pub allowed_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Interrupted,
}

pub struct TaskStore {
    tasks: Mutex<HashMap<u64, SubAgentTask>>,
    next_id: AtomicU64,
    pool: Option<SqlitePool>,
}

impl TaskStore {
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            pool: None,
        }
    }

    pub fn set_pool(&mut self, pool: SqlitePool) {
        self.pool = Some(pool);
    }

    pub async fn save_task(&self, task: &SubAgentTask) -> Result<(), sqlx::Error> {
        if let Some(ref pool) = self.pool {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let denied_tools = serde_json::to_string(&task.denied_tools).unwrap_or_default();
            let allowed_paths = serde_json::to_string(&task.allowed_paths).unwrap_or_default();
            let status_str = match task.status {
                TaskStatus::Pending => "pending",
                TaskStatus::Running => "running",
                TaskStatus::Completed => "completed",
                TaskStatus::Failed => "failed",
                TaskStatus::Interrupted => "interrupted",
            };

            sqlx::query(
                r#"
                INSERT INTO task (parent_id, session_id, description, prompt, agent, status,
                                 result, denied_tools, allowed_paths, time_created, time_updated)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    status = excluded.status,
                    result = excluded.result,
                    time_updated = excluded.time_updated
                "#,
            )
            .bind(&task.parent_id)
            .bind(task.parent_id.clone().unwrap_or_default())
            .bind(&task.description)
            .bind(&task.prompt)
            .bind(&task.agent)
            .bind(status_str)
            .bind(&task.result)
            .bind(&denied_tools)
            .bind(&allowed_paths)
            .bind(now)
            .bind(now)
            .execute(pool)
            .await?;

            Ok(())
        } else {
            Ok(())
        }
    }

    pub async fn load_tasks(&self) -> Result<Vec<SubAgentTask>, sqlx::Error> {
        if let Some(ref pool) = self.pool {
            let rows = sqlx::query(
                r#"
                SELECT id, parent_id, session_id, description, prompt, agent, status,
                       result, denied_tools, allowed_paths, time_created, time_updated
                FROM task
                WHERE status IN ('pending', 'running')
                "#,
            )
            .fetch_all(pool)
            .await?;

            let mut tasks = Vec::new();
            for row in rows {
                let id: u64 = row.get("id");
                let parent_id: Option<String> = row.get("parent_id");
                let _session_id: String = row.get("session_id");
                let description: String = row.get("description");
                let prompt: String = row.get("prompt");
                let agent: String = row.get("agent");
                let status_str: String = row.get("status");
                let result: Option<String> = row.get("result");
                let denied_tools_str: Option<String> = row.get("denied_tools");
                let allowed_paths_str: Option<String> = row.get("allowed_paths");

                let status = match status_str.as_str() {
                    "running" => TaskStatus::Running,
                    "completed" => TaskStatus::Completed,
                    "failed" => TaskStatus::Failed,
                    "interrupted" => TaskStatus::Interrupted,
                    _ => TaskStatus::Pending,
                };

                let denied_tools: Vec<String> = denied_tools_str
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();

                let allowed_paths: Vec<String> = allowed_paths_str
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();

                tasks.push(SubAgentTask {
                    id,
                    description,
                    prompt,
                    agent,
                    status,
                    result,
                    parent_id,
                    denied_tools,
                    allowed_paths,
                });
            }

            Ok(tasks)
        } else {
            Ok(Vec::new())
        }
    }

    pub async fn update_status_in_db(
        &self,
        id: u64,
        status: &TaskStatus,
        result: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        if let Some(ref pool) = self.pool {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let status_str = match status {
                TaskStatus::Pending => "pending",
                TaskStatus::Running => "running",
                TaskStatus::Completed => "completed",
                TaskStatus::Failed => "failed",
                TaskStatus::Interrupted => "interrupted",
            };

            sqlx::query("UPDATE task SET status = ?, result = ?, time_updated = ? WHERE id = ?")
                .bind(status_str)
                .bind(result)
                .bind(now)
                .bind(id as i64)
                .execute(pool)
                .await?;

            Ok(())
        } else {
            Ok(())
        }
    }

    pub async fn create_task(
        &self,
        description: String,
        prompt: String,
        agent: String,
        parent_id: Option<String>,
        denied_tools: Vec<String>,
        allowed_paths: Vec<String>,
    ) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.create_task_with_id(
            id,
            description,
            prompt,
            agent,
            parent_id,
            denied_tools,
            allowed_paths,
        )
        .await;
        id
    }

    pub async fn create_task_with_id(
        &self,
        id: u64,
        description: String,
        prompt: String,
        agent: String,
        parent_id: Option<String>,
        denied_tools: Vec<String>,
        allowed_paths: Vec<String>,
    ) {
        let task = SubAgentTask {
            id,
            description,
            prompt,
            agent,
            status: TaskStatus::Pending,
            result: None,
            parent_id,
            denied_tools,
            allowed_paths,
        };
        self.tasks.lock().await.insert(id, task);
    }

    pub async fn update_status(&self, id: u64, status: TaskStatus) {
        if let Some(task) = self.tasks.lock().await.get_mut(&id) {
            task.status = status;
        }
    }

    pub async fn set_result(&self, id: u64, result: String) {
        let db_update = {
            let mut tasks = self.tasks.lock().await;
            if let Some(task) = tasks.get_mut(&id) {
                task.result = Some(result.clone());
                task.status = TaskStatus::Completed;
                Some((TaskStatus::Completed, result))
            } else {
                None
            }
        };
        if let Some((status, result)) = db_update {
            if let Err(e) = self.update_status_in_db(id, &status, Some(&result)).await {
                tracing::warn!(error = %e, id = %id, "failed to update task status");
            }
        }
    }

    pub async fn set_failed(&self, id: u64, error: String) {
        let db_update = {
            let mut tasks = self.tasks.lock().await;
            if let Some(task) = tasks.get_mut(&id) {
                task.result = Some(error.clone());
                task.status = TaskStatus::Failed;
                Some((TaskStatus::Failed, error))
            } else {
                None
            }
        };
        if let Some((status, error)) = db_update {
            if let Err(e) = self.update_status_in_db(id, &status, Some(&error)).await {
                tracing::warn!(error = %e, id = %id, "failed to update task status");
            }
        }
    }

    /// Set the task as interrupted with a custom message.
    /// This preserves the Interrupted status (unlike set_failed which sets Failed).
    pub async fn set_interrupted(&self, id: u64, msg: String) {
        let db_update = {
            let mut tasks = self.tasks.lock().await;
            if let Some(task) = tasks.get_mut(&id) {
                task.result = Some(msg.clone());
                task.status = TaskStatus::Interrupted;
                Some((TaskStatus::Interrupted, msg))
            } else {
                None
            }
        };
        if let Some((status, msg)) = db_update {
            if let Err(e) = self.update_status_in_db(id, &status, Some(&msg)).await {
                tracing::warn!(error = %e, id = %id, "failed to update task status");
            }
        }
    }

    /// Set the task as failed, but only if it's not already Interrupted.
    /// Returns true if the status was changed.
    pub async fn set_failed_if_not_interrupted(&self, id: u64, error: String) -> bool {
        let db_update = {
            let mut tasks = self.tasks.lock().await;
            if let Some(task) = tasks.get_mut(&id) {
                if task.status == TaskStatus::Interrupted {
                    return false;
                }
                task.result = Some(error.clone());
                task.status = TaskStatus::Failed;
                Some((TaskStatus::Failed, error))
            } else {
                None
            }
        };
        if let Some((status, error)) = db_update {
            if let Err(e) = self.update_status_in_db(id, &status, Some(&error)).await {
                tracing::warn!(error = %e, id = %id, "failed to update task status");
            }
            true
        } else {
            false
        }
    }

    pub async fn get_task(&self, id: u64) -> Option<SubAgentTask> {
        self.tasks.lock().await.get(&id).cloned()
    }

    pub fn format_task(&self, task: &SubAgentTask) -> String {
        let status = match task.status {
            TaskStatus::Pending => "pending",
            TaskStatus::Running => "running",
            TaskStatus::Completed => "completed",
            TaskStatus::Failed => "failed",
            TaskStatus::Interrupted => "interrupted",
        };
        let result = task
            .result
            .as_ref()
            .map(|r| format!("\nResult: {}", r))
            .unwrap_or_default();
        format!(
            "Task #{}: {}\nStatus: {}{}",
            task.id, task.description, status, result
        )
    }

    pub async fn get_and_format_task(&self, task_id: u64) -> Option<String> {
        let guard = self.tasks.lock().await;
        guard.get(&task_id).map(|task| self.format_task(task))
    }
}

impl Default for TaskStore {
    fn default() -> Self {
        Self::new()
    }
}

fn claim_lease_deadline(input: &serde_json::Value, now_ms: i64) -> Result<i64, ToolError> {
    let lease_seconds = match input.get("lease_seconds") {
        None => 3600,
        Some(value) => value
            .as_u64()
            .filter(|seconds| (1..=86_400).contains(seconds))
            .ok_or_else(|| {
                ToolError::Execution("lease_seconds must be an integer from 1 to 86400".into())
            })?,
    };
    Ok(now_ms.saturating_add(lease_seconds as i64 * 1000))
}

fn retain_mine_only_workstream_claims(
    board: &mut codegg_protocol::projection::AgentWorkstreamSnapshot,
    actor: &codegg_core::workstream_claim::ClaimActor,
) -> std::collections::HashSet<String> {
    let (owner_kind, owner_id) = match actor {
        codegg_core::workstream_claim::ClaimActor::Principal(id) => ("principal", id.as_str()),
        codegg_core::workstream_claim::ClaimActor::Run(id) => ("run", id.as_str()),
    };
    board
        .claims
        .retain(|claim| claim.owner_kind == owner_kind && claim.owner_id == owner_id);
    let visible_claim_ids = board
        .claims
        .iter()
        .map(|claim| claim.claim_id.clone())
        .collect::<std::collections::HashSet<_>>();
    board
        .dependencies
        .retain(|dependency| visible_claim_ids.contains(&dependency.claim_id));
    board.unavailable_claim_ids.clear();
    visible_claim_ids
}

#[derive(Clone)]
pub struct TaskTool {
    store: Arc<Mutex<TaskStore>>,
    spawner: Option<SubAgentSpawner>,
    spawnable_agents: Vec<String>,
    parent_session_id: Option<String>,
    denied_tools: Vec<String>,
    depth: usize,
    parent_model: Option<String>,
    submission: Option<Arc<crate::scheduler::JobSubmissionService>>,
    workspace_root: Option<std::path::PathBuf>,
    /// Remote execution binding inherited by delegated children when the
    /// parent turn runs against an SSH workspace. Remote delegation never
    /// carries a local workspace root or durable local scheduler placement.
    remote_execution: Option<Arc<crate::core::remote_execution::RemoteExecutionBinding>>,
    default_working_directory: Option<std::path::PathBuf>,
    workspace_locks: Option<Arc<codegg_core::workspace_services::WorkspaceLockTable>>,
    parent_allowed_paths: Vec<String>,
    agent_runs: Option<Arc<dyn AgentRunStore>>,
    project_id: Option<ProjectId>,
    repository_id: Option<RepositoryId>,
    parent_turn_id: Option<String>,
    run_control: Option<Arc<RunControlService>>,
    parent_run_id: Option<AgentRunId>,
    run_groups: Option<Arc<AgentRunGroupService>>,
    workstream_claims: Option<Arc<codegg_core::workstream_claim::WorkstreamClaimStore>>,
    workspace_id: Option<WorkspaceId>,
    orchestration_owner: Option<AgentOrchestrationOwner>,
    max_depth: u32,
    max_wall_clock_secs: Option<u64>,
    convergence_store: Option<Arc<dyn ConvergenceStore>>,
    orchestration_config: crate::config::schema::OrchestrationConfig,
    /// The parent's checkout writer fence.
    ///
    /// A nested subagent must write under the same fence its parent writes
    /// under. The containment-only fallback the worker used to substitute
    /// can never take the writer permit, so a nested child that inherited
    /// the parent's *managed* checkout under that fallback wrote into the
    /// shared checkout while a group sibling held the permit. The fence
    /// travels with the dispatch instead.
    writer_fence: Option<crate::tool::writer_fence::SharedWriterFence>,
    /// The durable job-terminal notifier (ADR-0031).
    ///
    /// `None` in a standalone harness: the delegated spawn then skips the
    /// subscription (logged) instead of failing. With a handle, the durable
    /// notice row is the authoritative channel for the child's terminal
    /// state — the in-band push is only a fast path.
    job_notifications: Option<Arc<crate::scheduler::job_notifications::JobNotificationService>>,
    /// The durable delegated-run transcript.
    ///
    /// A continuation seeds its child from the transcript **as it was
    /// recorded**: the rows are read back from this store, never rebuilt from
    /// a live in-memory channel, and their redaction is re-verified before
    /// they may be seeded.
    transcript_store: Option<Arc<dyn codegg_core::agent_run_transcript::AgentRunTranscriptStore>>,
}

/// Explicit owner of orchestration operations. A root turn owns its direct
/// fan-out; a durable run owns only its direct descendants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentOrchestrationOwner {
    Turn { session_id: String, turn_id: String },
    Run { run_id: AgentRunId },
}

fn resolve_allowed_path_entry(
    workspace_root: Option<&std::path::Path>,
    entry: &str,
) -> Result<String, String> {
    let trimmed = entry.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Err(
            "allowed_paths entries must name a directory (use an absolute path or a workspace-relative path, not '.' or '')"
                .to_string(),
        );
    }
    let path = std::path::Path::new(trimmed);
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        let Some(root) = workspace_root else {
            return Err("relative allowed_paths require a task workspace root".to_string());
        };
        root.join(path)
    };
    let normalized = normalize_lexical_path(&candidate);
    if let Some(root) = workspace_root {
        let root_normalized = normalize_lexical_path(root);
        if !normalized.starts_with(&root_normalized) {
            return Err("child allowed_paths exceed the workspace root".to_string());
        }
    }
    Ok(normalized.to_string_lossy().into_owned())
}

fn normalize_lexical_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut normalized = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn next_durable_depth(parent_depth: Option<u32>, max_depth: u32) -> Result<u32, String> {
    let depth = parent_depth.map_or(1, |depth| depth.saturating_add(1));
    if depth > max_depth {
        return Err(format!(
            "subagent max depth {} exceeded (requested depth: {})",
            max_depth, depth
        ));
    }
    Ok(depth)
}

fn mailbox_state_str(state: &codegg_core::agent_run_control::MailboxState) -> &'static str {
    match state {
        codegg_core::agent_run_control::MailboxState::Queued => "queued",
        codegg_core::agent_run_control::MailboxState::Delivered => "delivered",
        codegg_core::agent_run_control::MailboxState::Acknowledged => "acknowledged",
        codegg_core::agent_run_control::MailboxState::Superseded => "superseded",
    }
}

/// Seconds since `since_ms` (a millisecond wall-clock timestamp), or
/// `None` when the clock is unreadable. Progress ages are observational:
/// a missing clock degrades the field to null rather than failing `get`.
fn age_secs(since_ms: i64) -> Option<u64> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis();
    now_ms
        .checked_sub(since_ms.max(0) as u128)
        .map(|age_ms| (age_ms / 1000) as u64)
}

/// Q5/S1/S2/R7: normalize a pasted run/task ref.
///
/// Trims whitespace, strips every `agent-run-result:` prefix, then the caller
/// parses. Keeps `IdentityParseError` for the remainder: a stripped value
/// that still fails to parse returns the underlying parse error unchanged.
fn normalize_id_ref(raw: &str) -> String {
    let mut value = raw.trim().to_string();
    while let Some(rest) = value.strip_prefix("agent-run-result:") {
        value = rest.to_string();
    }
    value
}

/// Q5: whole-float-tolerant timeout coercion for `timeout_ms`.
///
/// Coerces finite whole floats (1000.0 -> 1000) via the shared tolerant
/// parser; rejects fractions, negatives, NaN, and non-numbers. Default
/// 1000, clamped to 1..=30000 as before.
fn coerce_timeout_ms(value: Option<&serde_json::Value>) -> Option<u64> {
    let v = value?;
    crate::tool::util::json_usize(v).map(|n| n as u64)
}

/// Bounds for the parent-visible transcript tail in `task action=get`:
/// the last few rows, hard-capped in characters.
const TRANSCRIPT_TAIL_LINES: usize = 20;
const TRANSCRIPT_TAIL_CHARS: usize = 2000;

/// Extract the tool name from a captured `ToolCall` transcript row body
/// (`tool_call_id=... tool=<name> arguments=...`), as captured in
/// `worker.rs`. Unknown shapes read as `unknown`, never fail `get`.
fn transcript_tool_name(body: &str) -> String {
    body.split_whitespace()
        .find_map(|token| token.strip_prefix("tool="))
        .unwrap_or("unknown")
        .to_string()
}

fn format_control_outcome(outcome: ControlOutcome) -> String {
    match outcome {
        ControlOutcome::Queued(message) => format!(
            "Control queued\nRun: {}\nKind: {}\nSequence: {}\nState: {}",
            message.run_id,
            message.kind.as_str(),
            message.sequence,
            mailbox_state_str(&message.state),
        ),
        ControlOutcome::DeliveryPending { message, reason } => {
            let base = format!(
                "Run: {}\nKind: {}\nSequence: {}\nState: {}",
                message.run_id,
                message.kind.as_str(),
                message.sequence,
                mailbox_state_str(&message.state),
            );
            // D7: a cancel the store already shows as cancelling/cancelled
            // (or flagged cancellation_requested) leads with acknowledgement
            // — the live-handoff detail is secondary. "Queued for later" is
            // reserved for a control with no live loop attached. The service
            // may already lead with the same acknowledgement; strip it so
            // the lead appears exactly once.
            let cancel_acknowledged = message.kind == AgentRunControlKind::Cancel
                && (reason.contains("cancelling")
                    || reason.contains("cancelled")
                    || reason.contains("cancellation_requested=true"));
            if cancel_acknowledged {
                let detail = reason
                    .strip_prefix("Cancel acknowledged, draining")
                    .and_then(|rest| rest.split_once("; ").map(|(_, tail)| tail))
                    .unwrap_or(&reason);
                format!(
                    "Cancel acknowledged, draining (run={})\n{base}\nDelivery detail: {detail}",
                    message.run_id
                )
            } else if reason.contains("no live run is attached") {
                format!("Control queued for later\n{base}\nDelivery detail: {reason}")
            } else {
                format!("Control queued (delivery pending: {reason})\n{base}")
            }
        }
        ControlOutcome::Terminal(status) => format!("Run is terminal: {}", status.as_str()),
        ControlOutcome::Status(run) => append_terminal_recovery_guidance(
            append_run_failure(
                format!(
                    "Run: {}\nStatus: {}\nTask: {}\nResult: {}",
                    run.run_id,
                    run.status.as_str(),
                    run.task_id,
                    run.result_ref.clone().unwrap_or_default()
                ),
                &run,
            ),
            &run,
            false,
        ),
        ControlOutcome::Wait { run, timed_out } => append_terminal_recovery_guidance(
            append_run_failure(
                format!(
                    "Run: {}\nStatus: {}\nTask: {}\nTimed out: {}\nResult: {}",
                    run.run_id,
                    run.status.as_str(),
                    run.task_id,
                    timed_out,
                    run.result_ref.clone().unwrap_or_default()
                ),
                &run,
            ),
            &run,
            false,
        ),
    }
}

fn append_terminal_recovery_guidance(
    mut output: String,
    run: &codegg_core::agent_run::AgentRunRecord,
    result_retrieved: bool,
) -> String {
    let Some(guidance) =
        terminal_recovery_guidance(run.status, run.failure_class.as_deref(), result_retrieved)
    else {
        return output;
    };
    output.push_str(guidance);
    output
}

fn terminal_recovery_guidance(
    status: codegg_core::agent_run::AgentRunStatus,
    failure_class: Option<&str>,
    result_retrieved: bool,
) -> Option<&'static str> {
    if !status.is_terminal() {
        return None;
    }

    let guidance = match status {
        codegg_core::agent_run::AgentRunStatus::Failed => {
            let class =
                codegg_core::agent_run_attempt::DelegatedFailureClass::classify(failure_class);
            if class.is_continuable() {
                if result_retrieved {
                    "\nTerminal recovery: do not call status or wait again. If this work is still wanted, use action=continue once for this recognized transient failure."
                } else {
                    "\nTerminal recovery: status and wait will not advance this run. Retrieve its recorded result once with action=get; if this work is still wanted and the failure class is transient, use action=continue once."
                }
            } else if result_retrieved {
                "\nTerminal recovery: do not call status or wait again. This failure class is not eligible for continuation."
            } else {
                "\nTerminal recovery: status and wait will not advance this run. Retrieve its recorded result once with action=get. This failure class is not eligible for continuation."
            }
        }
        codegg_core::agent_run::AgentRunStatus::Cancelled => {
            if result_retrieved {
                "\nTerminal recovery: this run was cancelled; do not call status or wait again, and do not continue a cancellation."
            } else {
                "\nTerminal recovery: this run was cancelled; status and wait will not advance it. Retrieve its result once with action=get if needed; cancellation cannot be continued."
            }
        }
        _ if result_retrieved => {
            "\nTerminal run: do not call status or wait again; its recorded result is already retrieved."
        }
        _ => {
            "\nTerminal run: status and wait will not advance it. Retrieve its recorded result once with action=get."
        }
    };
    Some(guidance)
}

fn append_run_failure(mut output: String, run: &codegg_core::agent_run::AgentRunRecord) -> String {
    if let Some(class) = run.failure_class.as_deref() {
        output.push_str(&format!("\nFailure stage/class: {class}"));
    }
    if let Some(message) = run.failure_message.as_deref() {
        output.push_str(&format!("\nFailure detail: {message}"));
    }
    output
}

impl TaskTool {
    fn workstream_actor(
        &self,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<codegg_core::workstream_claim::ClaimActor, ToolError> {
        if let Some(run_id) = &self.parent_run_id {
            return Ok(codegg_core::workstream_claim::ClaimActor::Run(
                run_id.clone(),
            ));
        }
        let principal = ctx
            .and_then(|ctx| ctx.origin_principal.as_deref())
            .and_then(|value| codegg_core::identity::PrincipalId::parse(value).ok())
            .ok_or_else(|| {
                ToolError::Execution("workstream action requires a bound group actor".into())
            })?;
        Ok(codegg_core::workstream_claim::ClaimActor::Principal(
            principal,
        ))
    }

    async fn execute_mine_only_workstream_board(
        &self,
        groups: &AgentRunGroupService,
        claims: &codegg_core::workstream_claim::WorkstreamClaimStore,
        actor: &codegg_core::workstream_claim::ClaimActor,
    ) -> Result<String, ToolError> {
        let owner = self.orchestration_owner.as_ref().ok_or_else(|| {
            ToolError::Execution("workstream actions require a bound group actor".into())
        })?;
        let expected_owner = match owner {
            AgentOrchestrationOwner::Run { run_id } => AgentRunGroupOwner::Run {
                run_id: run_id.clone(),
            },
            AgentOrchestrationOwner::Turn {
                session_id,
                turn_id,
            } => AgentRunGroupOwner::Turn {
                session_id: session_id.clone(),
                turn_id: turn_id.clone(),
            },
        };
        let mut group_records = match owner {
            AgentOrchestrationOwner::Run { run_id } => groups
                .groups_for_run(run_id)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?,
            AgentOrchestrationOwner::Turn {
                session_id,
                turn_id,
            } => {
                let run_store = self.agent_runs.as_ref().ok_or_else(|| {
                    ToolError::Execution("durable agent runs are unavailable".into())
                })?;
                let runs = run_store
                    .list_by_session(session_id)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let mut records = Vec::new();
                for run in runs {
                    records.extend(
                        groups
                            .groups_for_run(&run.run_id)
                            .await
                            .map_err(|error| ToolError::Execution(error.to_string()))?
                            .into_iter()
                            .filter(|group| {
                                matches!(
                                    &group.owner,
                                    AgentRunGroupOwner::Turn {
                                        session_id: group_session,
                                        turn_id: group_turn,
                                    } if group_session == session_id && group_turn == turn_id
                                )
                            }),
                    );
                }
                records
            }
        };
        group_records.retain(|group| group.owner == expected_owner);
        group_records.sort_by(|left, right| left.group_id.as_str().cmp(right.group_id.as_str()));
        group_records.dedup_by(|left, right| left.group_id == right.group_id);

        let mut projected_claims = Vec::new();
        let mut projected_dependencies = Vec::new();
        for group in group_records {
            let (project_id, workspace_id) = self.workstream_scope(&group.group_id).await?;
            let group_claims = claims
                .list_group(&group.group_id, &project_id, &workspace_id, actor)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            let mut visible_claim_ids = std::collections::HashSet::new();
            for claim in group_claims {
                if &claim.owner == actor {
                    visible_claim_ids.insert(claim.claim_id.to_string());
                    projected_claims.push(
                        claim
                            .to_projection()
                            .map_err(|error| ToolError::Execution(error.to_string()))?,
                    );
                }
            }
            if !visible_claim_ids.is_empty() {
                let dependencies = claims
                    .list_dependencies(&group.group_id, &project_id, &workspace_id, actor)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                projected_dependencies.extend(
                    dependencies
                        .into_iter()
                        .filter(|dependency| {
                            visible_claim_ids.contains(dependency.claim_id.as_str())
                        })
                        .map(|dependency| dependency.to_projection()),
                );
            }
        }
        serde_json::to_string(&json!({
            "mine_only": true,
            "claims": projected_claims,
            "dependencies": projected_dependencies
        }))
        .map_err(|error| ToolError::Execution(error.to_string()))
    }

    async fn execute_workstream_action(
        &self,
        input: &serde_json::Value,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let groups = self
            .run_groups
            .as_ref()
            .ok_or_else(|| ToolError::Execution("durable run groups are unavailable".into()))?;
        let claims = self.workstream_claims.as_ref().ok_or_else(|| {
            ToolError::Execution("durable workstream claims are unavailable".into())
        })?;
        let owner = self.orchestration_owner.as_ref().ok_or_else(|| {
            ToolError::Execution("workstream actions require a bound group actor".into())
        })?;
        let group_actor = match owner {
            AgentOrchestrationOwner::Run { run_id } => GroupActor {
                run_id: Some(run_id.clone()),
                session_id: None,
                turn_id: None,
            },
            AgentOrchestrationOwner::Turn {
                session_id,
                turn_id,
            } => GroupActor {
                run_id: None,
                session_id: Some(session_id.clone()),
                turn_id: Some(turn_id.clone()),
            },
        };
        let actor = self.workstream_actor(ctx)?;
        let action = input["action"].as_str().unwrap_or_default();
        let mine_only = input["mine_only"].as_bool().unwrap_or(false);
        let group_id = match input.get("group_id") {
            None | Some(serde_json::Value::Null) if action == "board" && mine_only => {
                return self
                    .execute_mine_only_workstream_board(groups.as_ref(), claims.as_ref(), &actor)
                    .await;
            }
            None | Some(serde_json::Value::Null) => {
                return Err(ToolError::Execution(
                    "workstream action requires group_id".into(),
                ));
            }
            Some(value) => {
                let raw = value
                    .as_str()
                    .ok_or_else(|| ToolError::Execution("group_id must be a string".into()))?;
                AgentRunGroupId::parse(raw)
                    .map_err(|error| ToolError::Execution(format!("invalid group_id: {error}")))?
            }
        };

        match action {
            "board" => {
                let summary = groups
                    .status(&group_actor, group_id.clone())
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let run_store = self.agent_runs.as_ref().ok_or_else(|| {
                    ToolError::Execution("durable agent runs are unavailable".into())
                })?;
                let mut scope: Option<(ProjectId, WorkspaceId)> = None;
                let mut snapshot = None;
                let mut summaries = Vec::with_capacity(summary.members.len());
                for member in &summary.members {
                    let run = run_store
                        .get_run(&member.run_id)
                        .await
                        .map_err(|error| ToolError::Execution(error.to_string()))?
                        .ok_or_else(|| {
                            ToolError::Execution("group member run is unavailable".into())
                        })?;
                    let task = run_store
                        .get_task(&run.task_id)
                        .await
                        .map_err(|error| ToolError::Execution(error.to_string()))?
                        .ok_or_else(|| {
                            ToolError::Execution("group member task is unavailable".into())
                        })?;
                    if let Some((project_id, workspace_id)) = &scope {
                        if project_id != &task.project_id || workspace_id != &task.workspace_id {
                            return Err(ToolError::Execution(
                                "group members span multiple project/workspace scopes".into(),
                            ));
                        }
                    } else {
                        scope = Some((task.project_id.clone(), task.workspace_id.clone()));
                    }
                    summaries.push(codegg_core::projection_replay::agent_run_summary(
                        &task,
                        &run,
                        None,
                        None,
                        Some(group_id.as_str()),
                    ));
                    if snapshot.is_none() {
                        snapshot = Some(
                            codegg_protocol::projection::SessionProjectionSnapshot::empty(
                                task.originating_session_id.as_str(),
                                task.project_id.as_str(),
                                task.workspace_id.as_str(),
                            ),
                        );
                    }
                }
                let mut snapshot = snapshot.ok_or_else(|| {
                    ToolError::Execution("group has no observable member runs".into())
                })?;
                snapshot
                    .run_groups
                    .push_back(codegg_core::projection_replay::run_group_summary(
                        &summary,
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|duration| duration.as_millis() as i64)
                            .unwrap_or_default(),
                    ));
                snapshot.agent_runs.extend(summaries);
                let mut board = claims
                    .project_group(&snapshot, &group_id, &actor)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let visible_claim_ids = if input["mine_only"].as_bool().unwrap_or(false) {
                    retain_mine_only_workstream_claims(&mut board, &actor)
                } else {
                    board
                        .claims
                        .iter()
                        .map(|claim| claim.claim_id.clone())
                        .collect()
                };
                let (project_id, workspace_id) = self.workstream_scope(&group_id).await?;
                let events = claims
                    .list_events(&group_id, &project_id, &workspace_id, &actor)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let handoff_requests = events
                    .iter()
                    .filter(|event| {
                        event.action == "handoff_requested"
                            && visible_claim_ids.contains(event.claim_id.as_str())
                    })
                    .rev()
                    .take(16)
                    .map(|event| {
                        let (requester_kind, requester_id) = match &event.actor {
                            codegg_core::workstream_claim::ClaimActor::Principal(id) => {
                                ("principal", id.to_string())
                            }
                            codegg_core::workstream_claim::ClaimActor::Run(id) => {
                                ("run", id.to_string())
                            }
                        };
                        serde_json::json!({
                            "claim_id": event.claim_id,
                            "requester_kind": requester_kind,
                            "requester_id": requester_id,
                            "claim_version": event.version,
                            "created_at": event.created_at
                        })
                    })
                    .collect::<Vec<_>>();
                let mut board = serde_json::to_value(&board)
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                if let Some(object) = board.as_object_mut() {
                    object.remove("revision");
                    object.insert(
                        "continuity".into(),
                        serde_json::Value::String("snapshot_only".into()),
                    );
                    object.insert(
                        "source_revision_available".into(),
                        serde_json::Value::Bool(false),
                    );
                    object.insert(
                        "handoff_requests".into(),
                        serde_json::Value::Array(handoff_requests),
                    );
                }
                serde_json::to_string(&board)
                    .map_err(|error| ToolError::Execution(error.to_string()))
            }
            "claim" => {
                let (project_id, workspace_id) = self.workstream_scope(&group_id).await?;
                let target_value = input["target"]
                    .as_str()
                    .ok_or_else(|| ToolError::Execution("claim requires a target".into()))?;
                let target = match input["target_kind"].as_str() {
                    Some("task") => codegg_core::workstream_claim::ClaimTarget::Task(
                        AgentTaskId::parse(target_value).map_err(|error| {
                            ToolError::Execution(format!("invalid task target: {error}"))
                        })?,
                    ),
                    Some("path") => {
                        codegg_core::workstream_claim::ClaimTarget::Path(target_value.into())
                    }
                    Some("interface") => {
                        codegg_core::workstream_claim::ClaimTarget::Interface(target_value.into())
                    }
                    _ => {
                        return Err(ToolError::Execution(
                            "target_kind must be task, path, or interface".into(),
                        ))
                    }
                };
                let idempotency_key = input["claim_idempotency_key"]
                    .as_str()
                    .filter(|value| !value.is_empty() && value.len() <= 128)
                    .ok_or_else(|| {
                        ToolError::Execution(
                            "claim requires a bounded claim_idempotency_key".into(),
                        )
                    })?;
                let lease_expires_at = Some(claim_lease_deadline(
                    input,
                    chrono::Utc::now().timestamp_millis(),
                )?);
                let note = match input.get("note") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(value) => Some(
                        value
                            .as_str()
                            .ok_or_else(|| ToolError::Execution("note must be a string".into()))?
                            .to_owned(),
                    ),
                };
                let instruction =
                    match input.get("instruction") {
                        None | Some(serde_json::Value::Null) => None,
                        Some(value) => Some(
                            serde_json::from_value::<
                                codegg_core::workstream_claim::ClaimInstructionRef,
                            >(value.clone())
                            .map_err(|error| {
                                ToolError::Execution(format!(
                                    "invalid instruction reference: {error}"
                                ))
                            })?,
                        ),
                    };
                let prerequisites = match input.get("prerequisites") {
                    None => Vec::new(),
                    Some(value) => serde_json::from_value::<
                        Vec<codegg_core::workstream_claim::ClaimPrerequisite>,
                    >(value.clone())
                    .map_err(|error| {
                        ToolError::Execution(format!("invalid claim prerequisites: {error}"))
                    })?,
                };
                let claim_actor = actor.clone();
                let claim_input = codegg_core::workstream_claim::NewWorkstreamClaim {
                    project_id,
                    workspace_id,
                    group_id,
                    actor,
                    target,
                    idempotency_key: idempotency_key.into(),
                    lease_expires_at,
                    note,
                    instruction,
                };
                let claim_result = if prerequisites.is_empty() {
                    claims.claim(claim_input).await
                } else {
                    claims
                        .claim_with_prerequisites(claim_input, prerequisites)
                        .await
                };
                let claim =
                    claim_result.map_err(|error| ToolError::Execution(error.to_string()))?;
                let group = groups
                    .status(&group_actor, claim.group_id.clone())
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_board_projection(&group, &claim_actor)
                    .await;
                let projection = claim
                    .to_projection()
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_claim_update(&group, projection.clone(), "claimed");
                serde_json::to_string(&projection)
                    .map_err(|error| ToolError::Execution(error.to_string()))
            }
            "release_claim" => {
                let claim_id =
                    WorkstreamClaimId::parse(input["claim_id"].as_str().unwrap_or_default())
                        .map_err(|error| {
                            ToolError::Execution(format!("invalid claim_id: {error}"))
                        })?;
                let expected_version = input["expected_version"].as_u64().ok_or_else(|| {
                    ToolError::Execution("release_claim requires expected_version".into())
                })?;
                let expected_lease_generation =
                    input["expected_lease_generation"].as_u64().ok_or_else(|| {
                        ToolError::Execution(
                            "release_claim requires expected_lease_generation".into(),
                        )
                    })?;
                let claim_actor = actor.clone();
                let claim = claims
                    .transition(codegg_core::workstream_claim::ClaimCas {
                        claim_id,
                        actor,
                        expected_version,
                        expected_lease_generation,
                        transition: codegg_core::workstream_claim::ClaimTransition::Release,
                        new_owner: None,
                        lease_expires_at: None,
                    })
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let group = groups
                    .status(&group_actor, claim.group_id.clone())
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_board_projection(&group, &claim_actor)
                    .await;
                let projection = claim
                    .to_projection()
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_claim_update(&group, projection.clone(), "released");
                serde_json::to_string(&projection)
                    .map_err(|error| ToolError::Execution(error.to_string()))
            }
            action @ ("complete_claim" | "block_claim" | "unblock_claim") => {
                let claim_id =
                    WorkstreamClaimId::parse(input["claim_id"].as_str().unwrap_or_default())
                        .map_err(|error| {
                            ToolError::Execution(format!("invalid claim_id: {error}"))
                        })?;
                let expected_version = input["expected_version"].as_u64().ok_or_else(|| {
                    ToolError::Execution(format!("{action} requires expected_version"))
                })?;
                let expected_lease_generation =
                    input["expected_lease_generation"].as_u64().ok_or_else(|| {
                        ToolError::Execution(format!("{action} requires expected_lease_generation"))
                    })?;
                let transition = match action {
                    "complete_claim" => codegg_core::workstream_claim::ClaimTransition::Complete,
                    "block_claim" => codegg_core::workstream_claim::ClaimTransition::Block,
                    _ => codegg_core::workstream_claim::ClaimTransition::Unblock,
                };
                let note = match input.get("note") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(value) => Some(
                        value
                            .as_str()
                            .ok_or_else(|| ToolError::Execution("note must be a string".into()))?
                            .to_owned(),
                    ),
                };
                let claim_actor = actor.clone();
                let claim = claims
                    .transition_with_note(
                        codegg_core::workstream_claim::ClaimCas {
                            claim_id,
                            actor,
                            expected_version,
                            expected_lease_generation,
                            transition,
                            new_owner: None,
                            lease_expires_at: None,
                        },
                        note,
                    )
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let group = groups
                    .status(&group_actor, claim.group_id.clone())
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_board_projection(&group, &claim_actor)
                    .await;
                let projection = claim
                    .to_projection()
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_claim_update(&group, projection.clone(), action);
                serde_json::to_string(&projection)
                    .map_err(|error| ToolError::Execution(error.to_string()))
            }
            "request_handoff" => {
                let claim_id =
                    WorkstreamClaimId::parse(input["claim_id"].as_str().unwrap_or_default())
                        .map_err(|error| {
                            ToolError::Execution(format!("invalid claim_id: {error}"))
                        })?;
                claims
                    .request_handoff(&claim_id, &actor)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                let (project_id, workspace_id) = self.workstream_scope(&group_id).await?;
                let claim = claims
                    .list_group(&group_id, &project_id, &workspace_id, &actor)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?
                    .into_iter()
                    .find(|claim| claim.claim_id == claim_id)
                    .ok_or_else(|| ToolError::Execution("claim no longer exists".into()))?;
                let group = groups
                    .status(&group_actor, group_id)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_board_projection(&group, &actor)
                    .await;
                let projection = claim
                    .to_projection()
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_workstream_claim_update(&group, projection, "handoff_requested");
                Ok(format!(
                    "Handoff requested for claim {claim_id}; ownership is unchanged."
                ))
            }
            _ => Err(ToolError::Execution("unsupported workstream action".into())),
        }
    }

    async fn workstream_scope(
        &self,
        group_id: &AgentRunGroupId,
    ) -> Result<(ProjectId, WorkspaceId), ToolError> {
        let groups = self
            .run_groups
            .as_ref()
            .ok_or_else(|| ToolError::Execution("durable run groups are unavailable".into()))?;
        let owner = self.orchestration_owner.as_ref().ok_or_else(|| {
            ToolError::Execution("workstream actions require a bound group actor".into())
        })?;
        let group_actor = match owner {
            AgentOrchestrationOwner::Run { run_id } => GroupActor {
                run_id: Some(run_id.clone()),
                session_id: None,
                turn_id: None,
            },
            AgentOrchestrationOwner::Turn {
                session_id,
                turn_id,
            } => GroupActor {
                run_id: None,
                session_id: Some(session_id.clone()),
                turn_id: Some(turn_id.clone()),
            },
        };
        let summary = groups
            .status(&group_actor, group_id.clone())
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        let run_id = summary
            .members
            .first()
            .ok_or_else(|| ToolError::Execution("group has no members".into()))?
            .run_id
            .clone();
        let run_store = self
            .agent_runs
            .as_ref()
            .ok_or_else(|| ToolError::Execution("durable agent runs are unavailable".into()))?;
        let run = run_store
            .get_run(&run_id)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?
            .ok_or_else(|| ToolError::Execution("group member run is unavailable".into()))?;
        let task = run_store
            .get_task(&run.task_id)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?
            .ok_or_else(|| ToolError::Execution("group member task is unavailable".into()))?;
        Ok((task.project_id, task.workspace_id))
    }

    fn publish_workstream_claim_update(
        &self,
        group: &AgentRunGroupSummary,
        claim: codegg_protocol::projection::WorkstreamClaimProjection,
        action: &str,
    ) {
        let Some(session_id) = self.parent_session_id.clone() else {
            return;
        };
        crate::bus::global::GlobalEventBus::publish(
            crate::bus::events::AppEvent::WorkstreamClaimUpdated {
                session_id,
                group_id: group.group.group_id.to_string(),
                member_run_ids: group
                    .group
                    .member_run_ids
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                claim,
                action: action.to_owned(),
            },
        );
    }

    async fn publish_workstream_board_projection(
        &self,
        group: &AgentRunGroupSummary,
        actor: &codegg_core::workstream_claim::ClaimActor,
    ) {
        let (Some(session_id), Some(claim_store)) = (
            self.parent_session_id.clone(),
            self.workstream_claims.as_ref(),
        ) else {
            return;
        };
        let group_id = &group.group.group_id;
        let Ok((project_id, workspace_id)) = self.workstream_scope(group_id).await else {
            return;
        };
        let Ok(claims) = claim_store
            .list_group(group_id, &project_id, &workspace_id, actor)
            .await
        else {
            return;
        };
        let Ok(dependencies) = claim_store
            .list_dependencies(group_id, &project_id, &workspace_id, actor)
            .await
        else {
            return;
        };
        let mut projection = codegg_core::projection_replay::run_group_summary(
            group,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_millis() as i64)
                .unwrap_or_default(),
        );
        projection.workstream_claims = claims
            .iter()
            .filter_map(|claim| claim.to_projection().ok())
            .take(codegg_protocol::projection::MAX_WORKSTREAM_CLAIMS)
            .collect();
        projection.workstream_dependencies = dependencies
            .iter()
            .map(codegg_core::workstream_claim::WorkstreamClaimDependency::to_projection)
            .take(codegg_protocol::projection::MAX_WORKSTREAM_DEPENDENCIES)
            .collect();
        projection.workstream_claims_updated_at = Some(projection.updated_at);
        crate::bus::global::GlobalEventBus::publish(
            crate::bus::events::AppEvent::AgentRunGroupUpdated {
                session_id,
                group: projection,
            },
        );
    }

    fn publish_group_projection(&self, summary: &AgentRunGroupSummary) {
        let Some(session_id) = self.parent_session_id.clone() else {
            return;
        };
        let updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or_default();
        crate::bus::global::GlobalEventBus::publish(
            crate::bus::events::AppEvent::AgentRunGroupUpdated {
                session_id,
                group: codegg_core::projection_replay::run_group_summary(summary, updated_at),
            },
        );
    }

    pub(crate) fn publish_convergence_projection(
        &self,
        summary: &codegg_core::agent_convergence::ConvergenceSummary,
    ) {
        let Some(session_id) = self.parent_session_id.clone() else {
            return;
        };
        let counts = &summary.producer_status_counts;
        let projection = codegg_protocol::projection::dto::ConvergenceSummaryProjection {
            convergence_id: summary.convergence_id.clone(),
            owner_summary: summary.owner_summary.clone(),
            status: summary.status.as_str().to_string(),
            cycle_ordinal: summary.cycle_ordinal,
            max_cycles: summary.max_cycles,
            remaining_cycles: summary.remaining_cycles,
            producer_run_ids: summary.producer_run_ids.clone(),
            producer_completed: counts.completed,
            producer_failed: counts.failed,
            producer_cancelled: counts.cancelled,
            producer_active: counts.active,
            verifier_run_id: summary.verifier_run_id.clone(),
            verdict_kind: summary.verdict_kind.clone(),
            verdict_summary: summary.verdict_summary.clone(),
            awaiting_decision: summary.awaiting_decision,
            terminal_reason_class: summary.terminal_reason_class.clone(),
            selected_run_id: summary.selected_run_id.clone(),
            selected_result_commit: summary.selected_result_commit.clone(),
            last_finding_count: summary.last_finding_count,
        };
        GlobalEventBus::publish(crate::bus::events::AppEvent::ConvergenceUpdated {
            session_id,
            convergence: projection,
        });
    }

    pub fn new(
        store: Arc<Mutex<TaskStore>>,
        spawner: Option<SubAgentSpawner>,
        parent_session_id: Option<String>,
        denied_tools: Vec<String>,
    ) -> Self {
        Self {
            store,
            spawner,
            spawnable_agents: Vec::new(),
            parent_session_id,
            denied_tools,
            depth: 0,
            parent_model: None,
            submission: None,
            workspace_root: None,
            remote_execution: None,
            default_working_directory: None,
            workspace_locks: None,
            parent_allowed_paths: Vec::new(),
            agent_runs: None,
            project_id: None,
            repository_id: None,
            parent_turn_id: None,
            run_control: None,
            parent_run_id: None,
            run_groups: None,
            workstream_claims: None,
            workspace_id: None,
            orchestration_owner: None,
            max_depth: 3,
            max_wall_clock_secs: None,
            convergence_store: None,
            orchestration_config: Default::default(),
            writer_fence: None,
            job_notifications: None,
            transcript_store: None,
        }
    }

    pub fn new_with_pool(
        pool: Arc<crate::agent::worker::SubAgentPool>,
        parent_session_id: Option<String>,
        denied_tools: Vec<String>,
    ) -> Self {
        Self {
            store: pool.task_store(),
            spawner: Some(pool.spawner()),
            spawnable_agents: pool.spawnable_agent_names(),
            parent_session_id,
            denied_tools,
            depth: 0,
            parent_model: None,
            submission: None,
            workspace_root: None,
            remote_execution: None,
            default_working_directory: None,
            workspace_locks: None,
            parent_allowed_paths: Vec::new(),
            agent_runs: None,
            project_id: None,
            repository_id: None,
            parent_turn_id: None,
            run_control: None,
            parent_run_id: None,
            run_groups: None,
            workstream_claims: None,
            workspace_id: None,
            orchestration_owner: None,
            max_depth: 3,
            max_wall_clock_secs: None,
            convergence_store: None,
            orchestration_config: Default::default(),
            writer_fence: None,
            job_notifications: None,
            transcript_store: None,
        }
    }

    pub fn with_spawnable_agents(mut self, mut agents: Vec<String>) -> Self {
        agents.sort();
        agents.dedup();
        self.spawnable_agents = agents;
        self
    }

    pub fn with_parent_model(mut self, model: Option<String>) -> Self {
        self.parent_model = model;
        self
    }

    pub fn with_depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    pub fn with_submission(
        mut self,
        submission: Arc<crate::scheduler::JobSubmissionService>,
        workspace_root: std::path::PathBuf,
    ) -> Self {
        self.submission = Some(submission);
        self.workspace_root = Some(workspace_root);
        self
    }

    pub fn with_agent_run_store(mut self, store: Arc<dyn AgentRunStore>) -> Self {
        self.agent_runs = Some(store);
        self
    }

    pub fn with_agent_run_store_opt(mut self, store: Option<Arc<dyn AgentRunStore>>) -> Self {
        self.agent_runs = store;
        self
    }

    /// Attach the durable job-terminal notifier (ADR-0031).
    ///
    /// With a handle, a delegated spawn subscribes for its own terminal
    /// notice, so the orchestrator hears about the child even when its turn
    /// has ended. `None` leaves the delegated spawn on the in-band push only
    /// (the standalone-harness case).
    pub fn with_job_notifications(
        mut self,
        service: Option<Arc<crate::scheduler::job_notifications::JobNotificationService>>,
    ) -> Self {
        self.job_notifications = service;
        self
    }

    pub fn with_run_control_opt(mut self, service: Option<Arc<RunControlService>>) -> Self {
        self.run_control = service;
        self
    }

    /// The durable delegated-run transcript a continuation seeds from.
    pub fn with_transcript_store(
        mut self,
        store: Option<Arc<dyn codegg_core::agent_run_transcript::AgentRunTranscriptStore>>,
    ) -> Self {
        self.transcript_store = store;
        self
    }

    pub fn with_parent_run_id(mut self, run_id: Option<AgentRunId>) -> Self {
        self.orchestration_owner = run_id
            .clone()
            .map(|run_id| AgentOrchestrationOwner::Run { run_id });
        self.parent_run_id = run_id;
        self
    }

    pub fn with_turn_owner(mut self, session_id: String, turn_id: String) -> Self {
        self.orchestration_owner = Some(AgentOrchestrationOwner::Turn {
            session_id,
            turn_id,
        });
        self
    }

    pub fn with_run_owner(mut self, run_id: AgentRunId) -> Self {
        self.orchestration_owner = Some(AgentOrchestrationOwner::Run {
            run_id: run_id.clone(),
        });
        self.parent_run_id = Some(run_id);
        self
    }

    pub fn with_max_depth(mut self, max_depth: u32) -> Self {
        self.max_depth = max_depth.max(1);
        self
    }

    pub fn with_max_wall_clock_secs(mut self, max_wall_clock_secs: u64) -> Self {
        self.max_wall_clock_secs = Some(max_wall_clock_secs);
        self
    }

    pub fn with_run_group_service(mut self, service: Option<Arc<AgentRunGroupService>>) -> Self {
        self.run_groups = service;
        self
    }

    pub fn with_workstream_claim_store(
        mut self,
        store: Option<Arc<codegg_core::workstream_claim::WorkstreamClaimStore>>,
    ) -> Self {
        self.workstream_claims = store;
        self
    }

    pub fn with_workspace_id(mut self, workspace_id: Option<WorkspaceId>) -> Self {
        self.workspace_id = workspace_id;
        self
    }

    pub fn with_default_working_directory(mut self, directory: Option<std::path::PathBuf>) -> Self {
        self.default_working_directory = directory;
        self
    }

    /// Carry the parent turn's remote execution binding into delegated
    /// children. A remote delegation runs against the same host/root and
    /// never falls back to a local workspace root.
    pub fn with_remote_execution(
        mut self,
        remote_execution: Option<Arc<crate::core::remote_execution::RemoteExecutionBinding>>,
    ) -> Self {
        self.remote_execution = remote_execution;
        self
    }

    pub fn with_convergence_store(mut self, store: Option<Arc<dyn ConvergenceStore>>) -> Self {
        self.convergence_store = store;
        self
    }

    pub fn with_orchestration_config(
        mut self,
        config: Option<crate::config::schema::OrchestrationConfig>,
    ) -> Self {
        self.orchestration_config = config.unwrap_or_default().bounded();
        self
    }

    pub(crate) fn with_additional_denied_tools(mut self, tools: &[&str]) -> Self {
        self.denied_tools
            .extend(tools.iter().map(|tool| (*tool).to_string()));
        self.denied_tools.sort();
        self.denied_tools.dedup();
        self
    }

    pub(crate) fn control_actor(&self) -> ControlActor {
        ControlActor {
            session_id: self.parent_session_id.clone(),
            run_id: self.parent_run_id.clone(),
            turn_id: self.parent_turn_id.clone(),
        }
    }

    pub(crate) fn agent_run_store(&self) -> Option<Arc<dyn AgentRunStore>> {
        self.agent_runs.clone()
    }

    pub(crate) fn run_control(&self) -> Option<Arc<RunControlService>> {
        self.run_control.clone()
    }

    pub(crate) fn convergence_coordinator(
        &self,
    ) -> Option<crate::agent::convergence::ConvergenceCoordinator> {
        self.convergence_store.as_ref().map(|store| {
            crate::agent::convergence::ConvergenceCoordinator::new(store.clone(), self.clone())
        })
    }

    pub(crate) async fn execute_convergence_child(
        &self,
        input: serde_json::Value,
        call_identity: String,
    ) -> Result<String, ToolError> {
        Box::pin(self.execute_impl(input, None, call_identity, None)).await
    }

    pub(crate) async fn execute_convergence_child_from_base(
        &self,
        input: serde_json::Value,
        call_identity: String,
        base_commit: String,
    ) -> Result<String, ToolError> {
        Box::pin(self.execute_impl(input, None, call_identity, Some(base_commit))).await
    }

    pub(crate) fn orchestration_owner(&self) -> Option<AgentOrchestrationOwner> {
        self.orchestration_owner.clone()
    }

    pub(crate) fn workspace_root(&self) -> Option<std::path::PathBuf> {
        self.workspace_root.clone()
    }

    pub(crate) fn repository_id(&self) -> Option<RepositoryId> {
        self.repository_id.clone()
    }

    pub(crate) fn orchestration_config(&self) -> &crate::config::schema::OrchestrationConfig {
        &self.orchestration_config
    }

    pub fn with_project_context(
        mut self,
        project_id: Option<ProjectId>,
        repository_id: Option<RepositoryId>,
        turn_id: Option<String>,
    ) -> Self {
        self.project_id = project_id;
        self.repository_id = repository_id;
        self.parent_turn_id = turn_id;
        self
    }

    /// Restrict descendant path requests to the scope inherited by this task.
    pub fn with_parent_allowed_paths(mut self, paths: Vec<String>) -> Self {
        self.parent_allowed_paths = paths;
        self
    }

    fn resolve_child_path(&self, entry: &str) -> Result<String, ToolError> {
        resolve_allowed_path_entry(self.workspace_root.as_deref(), entry)
            .map_err(ToolError::Execution)
    }

    fn resolve_allowed_paths(&self, requested: Vec<String>) -> Result<Vec<String>, ToolError> {
        requested
            .iter()
            .map(|entry| self.resolve_child_path(entry))
            .collect()
    }

    pub fn with_workspace_root(mut self, root: Option<std::path::PathBuf>) -> Self {
        self.workspace_root = root;
        self
    }

    pub fn with_workspace_locks(
        mut self,
        locks: Option<Arc<codegg_core::workspace_services::WorkspaceLockTable>>,
    ) -> Self {
        self.workspace_locks = locks;
        self
    }

    /// Bind the parent's checkout writer fence.
    ///
    /// The nested dispatch inherits the parent's fence, so the child writes
    /// under the same authority the parent writes under. The fence the
    /// execution context carries wins over this one; this is the fallback
    /// for a tool that was constructed with an explicit fence.
    pub fn with_writer_fence(
        mut self,
        fence: Option<crate::tool::writer_fence::SharedWriterFence>,
    ) -> Self {
        self.writer_fence = fence;
        self
    }

    /// The fence a nested dispatch inherits from its parent.
    ///
    /// The execution context's fence is authoritative — it is the loop's
    /// own fence, resolved for the checkout this run actually holds.
    fn inherited_writer_fence(
        &self,
        ctx: Option<&ToolExecutionContext>,
    ) -> Option<crate::tool::writer_fence::SharedWriterFence> {
        ctx.and_then(|context| context.writer_fence.clone())
            .or_else(|| self.writer_fence.clone())
    }

    /// Render a durable `task action=get` answer.
    ///
    /// Ordering is deliberate (F6): the recorded result, with its status and
    /// byte size, leads both the text and the JSON; the `result_ref` pointer
    /// follows for compatibility; the transcript tail comes last. Each value
    /// has one carrier - `recorded_result` holds the payload and
    /// `transcript_tail` the tail - and the prose names them rather than
    /// repeating them. An empty result says so plainly.
    ///
    /// The tail skips `Internal` rows, the ordinal-0 model message (the
    /// child's system prompt) and, when a payload is recorded, the terminal
    /// model message: that one is the answer, and `recorded_result` owns
    /// it. Both exclusions are marked, never silent. Every progress source
    /// degrades to a null or absent marker - a missing store never fails
    /// `get`.
    async fn format_durable_task_get(
        &self,
        task: &codegg_core::agent_run::AgentTaskRecord,
        run: &codegg_core::agent_run::AgentRunRecord,
        recorded: Option<codegg_core::run_result::AgentRunResult>,
    ) -> String {
        // Recorded result first: what succeeded, the payload, and its bound.
        let (state, note, body, recorded_status) = match recorded {
            Some(result) if !result.summary.trim().is_empty() => (
                "recorded",
                None,
                Some(result.summary),
                Some(format!("{:?}", result.status).to_lowercase()),
            ),
            Some(result) => (
                "empty",
                Some("this run recorded a result with no output text".to_string()),
                None,
                Some(format!("{:?}", result.status).to_lowercase()),
            ),
            None => (
                "absent",
                Some("this run recorded no result".to_string()),
                None,
                None,
            ),
        };
        let recorded_bytes = body.as_deref().map(str::len).unwrap_or(0);
        let result_ref = run.result_ref.clone().unwrap_or_default();
        // The payload is owned by `recorded_result`. Inlining it here as well
        // sent every poll's answer twice inside one result.
        let mut text = match &body {
            Some(_) => format!(
                "Recorded result ({}): {recorded_bytes} bytes (limit {}), see recorded_result",
                recorded_status.as_deref().unwrap_or("unknown"),
                codegg_core::run_result::MAX_RESULT_SUMMARY_BYTES,
            ),
            None => format!(
                "Recorded result: {}\n{}",
                state,
                note.as_deref().unwrap_or("")
            ),
        };
        text.push_str(&format!(
            "\nResult ref: {}\nTask: {}\nRun: {}\nStatus: {}",
            if result_ref.is_empty() {
                "(none)"
            } else {
                result_ref.as_str()
            },
            task.task_id,
            run.run_id,
            run.status.as_str(),
        ));
        text = append_run_failure(text, run);
        text = append_terminal_recovery_guidance(text, run, true);
        // Parent-visible liveness: whether a live run loop is attached right
        // now. A non-terminal run with no live loop is queued or between
        // attempts, not executing. Absent without a control service.
        let live_attached = match &self.run_control {
            Some(control) => control.is_live(&run.run_id).await,
            None => false,
        };
        let cancellation_requested = run.cancellation_requested;
        // Queue-vs-executing age from the scheduler job row, when the run
        // names one and the submission boundary is available, plus the job
        // heartbeat age (the attempt heartbeat the scheduler records).
        // Unavailable reads degrade to nulls rather than failing `get`.
        let mut job_state: Option<String> = None;
        let mut job_age_secs: Option<u64> = None;
        let mut job_cancel_requested = false;
        let mut heartbeat_age_secs: Option<u64> = None;
        if let (Some(job_id), Some(submission)) = (run.job_id.clone(), self.submission.clone()) {
            if let Ok(Some(job)) = submission.existing_job(&job_id).await {
                job_state = Some(job.state.as_str().to_string());
                job_age_secs = age_secs(job.created_at.timestamp_millis());
                job_cancel_requested = job.cancel_requested_at.is_some();
                // Heartbeat age from the attempt rows (`JobStore::
                // record_heartbeat`): the newest heartbeat across the job's
                // attempts. Unavailable reads degrade to null.
                if let Ok(attempts) = submission.scheduler().store().list_attempts(&job_id).await {
                    let newest = attempts
                        .iter()
                        .filter_map(|attempt| attempt.heartbeat_at.as_ref())
                        .max();
                    heartbeat_age_secs =
                        newest.and_then(|heartbeat| age_secs(heartbeat.timestamp_millis()));
                }
            }
        }
        let attempt_id = run
            .attempt_id
            .as_ref()
            .map(|attempt| attempt.as_str().to_string());
        let run_age_secs = age_secs(run.created_at);
        let run_started_age_secs = run.started_at.and_then(age_secs);
        // Bounded transcript tail: the last rows, hard-capped in
        // characters. `absent` is typed — a run recorded before transcripts
        // existed reads as "no transcript recorded", not as an empty one.
        // `Internal`-role rows and the ordinal-0 model message (the child's
        // system prompt, ~60% of a naive tail) are filtered behind the same
        // caps; the exclusion is marked, never silent.
        let mut transcript_state = "unavailable";
        let mut transcript_tail = String::new();
        let mut transcript_tail_truncated = false;
        let mut transcript_total_entries: Option<i64> = None;
        let mut transcript_excluded_system_prompt = false;
        let mut transcript_tail_excluded_terminal_answer = false;
        let mut last_child_tool_call: Option<String> = None;
        let mut last_child_tool_call_age_secs: Option<u64> = None;
        let mut turn_count: Option<u64> = None;
        let mut newest_visible_at: Option<i64> = None;
        let mut newest_model_at: Option<i64> = None;
        if let Some(store) = self.transcript_store.clone() {
            match store.read(&run.run_id, 0, 1).await {
                Ok(codegg_core::agent_run_transcript::AgentRunTranscriptRead::Present(page)) => {
                    transcript_total_entries = Some(page.total_entries);
                    if page.total_entries == 0 {
                        transcript_state = "empty";
                    } else {
                        // One bounded window holds the tail, the last tool
                        // call, and the turn count together: the newest
                        // rows, capped at the store's own read bound.
                        let window = page.total_entries.min(
                            codegg_core::agent_run_transcript::MAX_TRANSCRIPT_READ_LIMIT as i64,
                        );
                        let from = page.total_entries.saturating_sub(window);
                        match store.read(&run.run_id, from, window as usize).await {
                            Ok(
                                codegg_core::agent_run_transcript::AgentRunTranscriptRead::Present(
                                    tail,
                                ),
                            ) => {
                                transcript_state = "present";
                                let mut visible = Vec::with_capacity(tail.entries.len());
                                let mut excluded = 0u32;
                                for entry in &tail.entries {
                                    let is_system_prompt = entry.role
                                        == codegg_core::agent_run_transcript::TranscriptRole::Internal
                                        || (entry.ordinal == 0
                                            && entry.kind
                                                == codegg_core::agent_run_transcript::TranscriptKind::ModelMessage);
                                    if is_system_prompt {
                                        excluded += 1;
                                        continue;
                                    }
                                    visible.push(entry);
                                    newest_visible_at = Some(
                                        newest_visible_at.map_or(entry.created_at, |current| {
                                            current.max(entry.created_at)
                                        }),
                                    );
                                    if entry.kind
                                        == codegg_core::agent_run_transcript::TranscriptKind::ModelMessage
                                    {
                                        newest_model_at = Some(newest_model_at.map_or(
                                            entry.created_at,
                                            |current| current.max(entry.created_at),
                                        ));
                                    }
                                }
                                transcript_excluded_system_prompt = excluded > 0;
                                // Turn count derives from the visible
                                // orchestrator model messages; liveness is
                                // the newest tool call in the window.
                                turn_count = Some(
                                    visible
                                        .iter()
                                        .filter(|entry| {
                                            entry.kind
                                                == codegg_core::agent_run_transcript::TranscriptKind::ModelMessage
                                        })
                                        .count() as u64,
                                );
                                for entry in visible.iter().rev() {
                                    if entry.kind
                                        == codegg_core::agent_run_transcript::TranscriptKind::ToolCall
                                    {
                                        last_child_tool_call =
                                            Some(transcript_tool_name(&entry.redacted_body));
                                        last_child_tool_call_age_secs =
                                            age_secs(entry.created_at);
                                        break;
                                    }
                                }
                                transcript_tail_truncated = page.total_entries
                                    > TRANSCRIPT_TAIL_LINES as i64
                                    || tail.has_more;
                                let start = visible.len().saturating_sub(TRANSCRIPT_TAIL_LINES);
                                let mut tail_rows = visible[start..].to_vec();
                                // The recorded payload owns the answer: the
                                // tail's terminal message is the same fact
                                // twice, so it goes, and the drop is marked.
                                if body.is_some() {
                                    if let Some(last) = tail_rows.last() {
                                        if last.kind
                                            == codegg_core::agent_run_transcript::TranscriptKind::ModelMessage
                                        {
                                            tail_rows.pop();
                                            transcript_tail_excluded_terminal_answer = true;
                                        }
                                    }
                                }
                                let joined = tail_rows
                                    .iter()
                                    .map(|entry| {
                                        format!(
                                            "{} [{}:{}] {}",
                                            entry.ordinal,
                                            entry.role.as_str(),
                                            entry.kind.as_str(),
                                            entry.redacted_body
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                if joined.len() > TRANSCRIPT_TAIL_CHARS {
                                    let mut end = TRANSCRIPT_TAIL_CHARS;
                                    while end > 0 && !joined.is_char_boundary(end) {
                                        end -= 1;
                                    }
                                    transcript_tail = joined[..end].to_string();
                                    transcript_tail_truncated = true;
                                } else {
                                    transcript_tail = joined;
                                }
                            }
                            Ok(
                                codegg_core::agent_run_transcript::AgentRunTranscriptRead::Absent,
                            ) => {
                                transcript_state = "absent";
                            }
                            Err(_) => {}
                        }
                    }
                }
                Ok(codegg_core::agent_run_transcript::AgentRunTranscriptRead::Absent) => {
                    transcript_state = "absent";
                }
                Err(_) => {}
            }
        }
        text.push_str(&format!(
            "\nLive attached: {live_attached}\nCancellation requested: {cancellation_requested}\nJob: {}",
            match (&job_state, job_age_secs) {
                (Some(state), Some(age)) => format!("{state} (age {age}s)"),
                (Some(state), None) => state.clone(),
                (None, _) => "unknown".to_string(),
            },
        ));
        match (&last_child_tool_call, last_child_tool_call_age_secs) {
            (Some(tool), Some(age)) => {
                text.push_str(&format!("\nLast child tool call: {tool} ({age}s ago)"));
            }
            (Some(tool), None) => {
                text.push_str(&format!("\nLast child tool call: {tool}"));
            }
            (None, _) => {
                text.push_str("\nLast child tool call: none");
            }
        }
        if let Some(turns) = turn_count {
            text.push_str(&format!("\nTurn count: {turns}"));
        }
        match heartbeat_age_secs {
            Some(age) => text.push_str(&format!("\nHeartbeat: {age}s ago")),
            None => text.push_str("\nHeartbeat: unknown"),
        }
        let last_model_activity_age_secs = newest_model_at.and_then(age_secs);
        let no_progress_seconds = newest_visible_at
            .and_then(age_secs)
            .or(run_started_age_secs);
        let child_started = live_attached
            || transcript_state == "present"
            || last_child_tool_call.is_some()
            || run.started_at.is_some();
        let stall_warning = no_progress_warning(
            run.status.is_terminal(),
            live_attached,
            no_progress_seconds,
            transcript_state,
        );
        text.push_str(&format!("\nChild started: {child_started}"));
        match last_model_activity_age_secs {
            Some(age) => text.push_str(&format!("\nLast model activity: {age}s ago")),
            None => text.push_str("\nLast model activity: none"),
        }
        if let Some(age) = no_progress_seconds {
            text.push_str(&format!("\nNo progress: {age}s"));
        }
        if let Some(warning) = &stall_warning {
            text.push_str(&format!("\n{warning}"));
        }
        if !transcript_tail.is_empty() {
            // Same rule for the tail: `transcript_tail` owns it, and a
            // supervisor reading this prose is pointed at the field.
            text.push_str(&format!(
                "\nRecent transcript: see transcript_tail (system prompt excluded: {transcript_excluded_system_prompt}; terminal answer excluded: {transcript_tail_excluded_terminal_answer})"
            ));
        }
        serde_json::json!({
            "recorded_result": body,
            "recorded_result_state": state,
            "recorded_result_note": note,
            "recorded_result_status": recorded_status,
            "recorded_result_bytes": recorded_bytes,
            "recorded_result_limit_bytes": codegg_core::run_result::MAX_RESULT_SUMMARY_BYTES,
            "result_ref": result_ref,
            "task_id": task.task_id.to_string(),
            "run_id": run.run_id.to_string(),
            "status": run.status.as_str(),
            "text": text,
            "live_attached": live_attached,
            "cancellation_requested": cancellation_requested,
            "job_state": job_state,
            "job_age_secs": job_age_secs,
            "job_cancel_requested": job_cancel_requested,
            "heartbeat_age_secs": heartbeat_age_secs,
            "child_started": child_started,
            "last_model_activity_age_secs": last_model_activity_age_secs,
            "no_progress_seconds": no_progress_seconds,
            "last_child_tool_call": last_child_tool_call,
            "last_child_tool_call_age_secs": last_child_tool_call_age_secs,
            "turn_count": turn_count,
            "attempt_id": attempt_id,
            "run_age_secs": run_age_secs,
            "run_started_age_secs": run_started_age_secs,
            "transcript_state": transcript_state,
            "transcript_tail": transcript_tail,
            "transcript_tail_truncated": transcript_tail_truncated,
            "transcript_total_entries": transcript_total_entries,
            "transcript_excluded_system_prompt": transcript_excluded_system_prompt,
            "transcript_tail_excluded_terminal_answer": transcript_tail_excluded_terminal_answer,
        })
        .to_string()
    }

    /// The same snapshot `get` returns, reused when `wait` times out (D6):
    /// a timeout carries the recorded result, liveness and transcript tail
    /// instead of a bare timeout line. `None` when the durable stores are
    /// unavailable, in which case the caller falls back to the control
    /// outcome.
    async fn durable_get_snapshot(
        &self,
        run: &codegg_core::agent_run::AgentRunRecord,
    ) -> Option<String> {
        let agent_runs = self.agent_runs.clone()?;
        let task = agent_runs.get_task(&run.task_id).await.ok()??;
        let recorded = agent_runs.get_result(&run.run_id).await.ok()?;
        Some(self.format_durable_task_get(&task, run, recorded).await)
    }

    /// Subscribe the delegated job for its own durable terminal notice.
    ///
    /// The durable notice row is the authoritative channel: the in-band push
    /// (`RunControlService::record_terminal`) reaches a live parent turn only
    /// while its channel accepts, and reaches nobody once the turn has ended.
    /// The subscription is created with the same invocation key the submit
    /// used, so a retried spawn is idempotent and a crash between submit and
    /// subscribe is healed by that retry.
    ///
    /// A subscription failure never fails the delegated work: it is logged at
    /// `warn` and the orchestrator falls back to the in-band push. A
    /// *conflicting owner* on the same invocation key is the one exception —
    /// it fails the spawn rather than silently re-targeting the notice at
    /// another session.
    async fn subscribe_delegated_notice(
        &self,
        job_id: &codegg_core::jobs::JobId,
        invocation_key: &str,
        workspace_id: &WorkspaceId,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<(), ToolError> {
        use crate::scheduler::job_notifications::{
            JobCompletionDisposition, JobNotificationError, DELEGATED_JOB_KIND,
        };
        let Some(service) = self.job_notifications.clone() else {
            tracing::warn!(
                job_id = %job_id,
                "delegated run has no durable job notification service; delivery falls back to the in-band push"
            );
            return Ok(());
        };
        // The job's owning session is the parent's: the durable terminal
        // notice is refused when the subscription owner and the job owner
        // differ, so this must be the same identity the job was submitted
        // with. A missing parent session is a skip, not a fabrication.
        let Some(session_id) = self
            .parent_session_id
            .as_deref()
            .map(str::trim)
            .filter(|session| !session.is_empty())
        else {
            tracing::warn!(
                job_id = %job_id,
                "delegated run has no host-originated parent session; the durable terminal notice is skipped"
            );
            return Ok(());
        };
        let turn_id = ctx
            .and_then(|context| context.turn_id.clone())
            .or_else(|| self.parent_turn_id.clone());
        let owner_principal = ctx.and_then(|context| {
            context
                .origin_principal
                .clone()
                .or_else(|| context.principal_identity.clone())
        });
        match service
            .subscribe_with_options(
                job_id,
                DELEGATED_JOB_KIND,
                session_id,
                turn_id.as_deref(),
                invocation_key,
                JobCompletionDisposition::NotifyOnly,
                owner_principal.as_deref(),
                Some(workspace_id.as_str()),
                None,
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(JobNotificationError::Conflict(reason)) => Err(ToolError::Execution(format!(
                "delegated run notification subscription conflicts with an existing owner: {reason}"
            ))),
            Err(error) => {
                tracing::warn!(
                    job_id = %job_id,
                    %error,
                    "delegated run notification subscription failed; the durable notice is missing and delivery falls back to the in-band push"
                );
                Ok(())
            }
        }
    }

    pub fn store(&self) -> Arc<Mutex<TaskStore>> {
        self.store.clone()
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    async fn execute_with_context(
        &self,
        input: serde_json::Value,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        let call_identity = resolve_call_identity(&input, ctx);
        self.execute_impl(input, ctx, call_identity, None).await
    }
}

impl Default for TaskTool {
    fn default() -> Self {
        Self::new(
            Arc::new(Mutex::new(TaskStore::new())),
            None,
            None,
            Vec::new(),
        )
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "task"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("task")
    }

    fn description(&self) -> &str {
        concat!(
            "Never batch a wait with other work: a mixed batch rejects it, so it must be re-issued on its own. A solo wait holds no batch execution slot but is bounded by timeout_ms (clamped to 30s). ",
            "Workstream claims are the delegated assignment surface: claim defaults to a one-hour lease (maximum 24 hours), supports bounded prerequisites, a 512-character note and an opaque instruction reference, and complete_claim/block_claim/unblock_claim require the current version and lease generation. The note is a short status, never instruction text. For action=board, mine_only:true returns the calling actor's claims and may omit group_id; otherwise board requires group_id. ",
            "For background shell jobs use job. Spawn a subagent to handle a task independently. Use spawn_many for a bounded group of independent children, then wait_group/status_group/cancel_group. ",
            "For nonterminal runs, prefer wait or push notifications over polling status/get. A terminal run will not advance under more status/wait calls: retrieve its result once with get. Terminal status/wait/get results repeat this next-step guidance; if a terminal durable child failed with a recognized continuable class and the work is still wanted, use the single permitted action=continue. ",
            "Spawn returns both Task and Run ids (durable path: `Task: <task_id> Run: <run_id>`); status/wait use run_id and get uses task_id, with aliases accepted on the durable path. Example: spawn -> `Task: agt-abc Run: agr-def` -> wait {\"run_id\": \"agr-def\"} -> get {\"task_id\": \"agt-abc\"} returns recorded_result (bounded to 4096 bytes, see recorded_result_* fields) plus a transcript tail of the last 20 lines / 2000 chars. ",
            "On both the daemon-scheduled and legacy in-process paths, completion is persisted as a durable terminal notice and pushed at the next turn boundary; a parent failure, /retry, or follow-up does not lose it. Mutating durable runs receive a managed isolated worktree before model execution; read-only runs inherit the parent workspace. Child completion never merges automatically: inspect the structured result and request explicit typed integration. ",
            "Children run without a wall-clock timeout by default. Set wall_clock_timeout_secs only for an explicit per-spawn deadline (minimum 1200 seconds); omitting it never inherits a short parent default or run budget. ",
            "Continue/restart only a failed durable child with a recognized continuable class (provider timeout/deadline, rate limit or transient upstream error, budget exhaustion, or tool permission refusal). It starts one new attempt of the same run, seeded with the recorded transcript, under the same tools, paths, sandbox, worktree and model. Only the spawning parent may continue it, at most once per terminal failure, and continuation cannot widen authority. Authentication failure, cancellation, and unclassified failure cannot be continued. /retry never restarts a child; only the parent's explicit action=continue does."
        )
    }

    fn parameters(&self) -> serde_json::Value {
        let spawnable_agents = self.spawnable_agents.clone();
        let advisor_enabled = !(std::env::var_os("CODEGG_HARNESS_DISABLE_PLACEMENT_ADVISOR")
            .is_some()
            && std::env::var_os("CODEGG_HARNESS_MAX_PROVIDER_ALLOWANCE_USD").is_some());
        let placement_description = placement_schema_description(advisor_enabled);
        // An unconfigured roster has nothing to advertise. Emitting `"enum": []`
        // would describe a property no value can satisfy, so the constraint is
        // omitted rather than empty.
        let agent_property = if spawnable_agents.is_empty() {
            json!({
                "type": "string",
                "description": "Agent to use (default: general, action=spawn)"
            })
        } else {
            json!({
                "type": "string",
                "enum": spawnable_agents,
                "description": "Agent to use (default: general, action=spawn)"
            })
        };
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "description": "Action: create/revoke parent-owned shared scratch, spawn children, converge, manage groups/runs, or manage workstream claims. status/wait/message/interrupt/cancel address an AgentRunId through run_id (a durable task_id string is accepted as an alias and resolved to its run); continue starts one new attempt of a failed durable child through run_id; get retrieves a task through task_id (durable AgentTaskId string or legacy numeric ID; a run_id is accepted as an alias and resolved to its task). Group actions use group_id. A workstream board requires group_id unless mine_only:true, which searches all groups owned by the current run or turn.",
                    "enum": ["scratch_create", "scratch_revoke", "spawn", "converge", "convergence_status", "convergence_decide", "convergence_cancel", "spawn_many", "create_group", "status", "get", "message", "interrupt", "wait", "cancel", "continue", "status_group", "wait_group", "cancel_group", "board", "claim", "release_claim", "complete_claim", "block_claim", "unblock_claim", "request_handoff"]
                },
                "scratch_alias": { "type": "string", "maxLength": 32, "description": "Bounded env-safe name for a parent-owned shared scratch resource (action=scratch_create)" },
                "scratch_id": { "type": "string", "description": "Opaque ScratchId, never a path (action=scratch_revoke or spawn shared_scratch)" },
                "shared_scratch": {
                    "type": "array",
                    "maxItems": 8,
                    "description": "Explicit parent-owned ScratchId grants for this child; each entry requires id and alias",
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string", "maxLength": 128 },
                            "alias": { "type": "string", "maxLength": 32 }
                        },
                        "required": ["id", "alias"],
                        "additionalProperties": false
                    }
                },
                "objective": { "type": "string", "description": "Bounded convergence objective (action=converge)" },
                "criteria": { "type": "array", "maxItems": 32, "items": { "type": "string" }, "description": "Bounded acceptance criteria (action=converge)" },
                "producer": { "type": "object", "description": "Exactly one producer request (action=converge)" },
                "verifier_agent": { "type": "string", "description": "Read-only verifier agent (action=converge)" },
                "verifier_model": { "type": "string", "description": "Optional verifier model override" },
                "max_cycles": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Bounded convergence cycles (default: configured 2)" },
                "max_producers_per_cycle": { "type": "integer", "minimum": 1, "maximum": 3, "description": "Host-enforced producer width; single strategy currently uses one" },
                "strategy": { "type": "string", "enum": ["single"], "description": "Bounded convergence producer strategy" },
                "replan_base": { "type": "string", "enum": ["original", "last_clean_result"], "description": "Owner-selected validated replan base" },
                "convergence_id": { "type": "string", "description": "Durable convergence id" },
                "decision": { "type": "string", "enum": ["accept", "stop", "escalate", "repair", "replan"] },
                "description": {
                    "type": "string",
                    "description": "Description of the task for the subagent (action=spawn)"
                },
                "prompt": {
                    "type": "string",
                    "description": "Detailed prompt for the subagent (action=spawn)"
                },
                "agent": agent_property,
                "model": {
                    "type": "string",
                    "description": "Optional model override for the child"
                },
                "allowed_paths": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "List of directories the subagent is allowed to access (action=spawn). Mutating durable runs are narrowed to their managed worktree."
                },
                "wall_clock_timeout_secs": {
                    "type": "integer",
                    "minimum": 1200,
                    "description": "Opt-in wall-clock timeout for this child attempt in seconds (minimum 1200). Omit for no timeout; an explicit value is never clamped to the parent budget."
                },
                "task_id": {
                    "anyOf": [
                        {"type": "string", "minLength": 1},
                        {"type": "integer", "minimum": 0}
                    ],
                    "description": "Required for action=get: durable AgentTaskId string or legacy numeric task ID. A run_id (or `agent-run-result:<run_id>` pasted ref) is accepted as an alias and resolved to its task on the durable path. Do not use task_id for run status/control."
                },
                "run_id": {
                    "type": "string",
                    "description": "Required for action=status, wait, message, interrupt, or cancel: durable AgentRunId (or `agent-run-result:<run_id>` pasted ref). A durable task_id string is accepted as an alias and resolved to its run."
                },
                "message": {
                    "type": "string",
                    "description": "Bounded control message (action=message)"
                },
                "idempotency_key": {
                    "type": "string",
                    "description": "Stable retry key for a control operation"
                },
                "timeout_ms": {
                    "type": "integer",
                    "description": "Bounded wait timeout in milliseconds, clamped to 30000 (30s). Whole-valued floats coerced. Issue waits solo, never batched with other work: a wait holds no batch execution slot and head-of-line-blocks its siblings."
                },
                "requests": {
                    "type": "array",
                    "maxItems": 16,
                    "description": "Bounded child requests for action=spawn_many. Each item has description, prompt, optional agent, allowed_paths, and explicitly granted shared_scratch.",
                    "items": { "type": "object" }
                },
                "member_run_ids": {
                    "type": "array",
                    "maxItems": 16,
                    "items": { "type": "string" },
                    "description": "Accepted direct child AgentRunIds for action=create_group or spawn_many"
                },
                "group_id": {
                    "type": "string",
                    "description": "Required by status_group, wait_group, cancel_group, and workstream actions except action=board with mine_only:true; durable AgentRunGroupId."
                },
                "placement": {
                    "type": "string",
                    "enum": ["auto", "isolated_new", "serialized_shared", "existing_managed_read_only"],
                    "description": placement_description
                },
                "worktree_id": {
                    "type": "string",
                    "description": "Required for placement=existing_managed_read_only. Exact managed WorktreeId; identity only, never a path or authorization token. Supply per child in spawn_many."
                },
                "join_policy": {
                    "type": "string",
                    "enum": ["all", "any_successful", "first_completed", "detached"],
                    "description": "Deterministic group join policy"
                },
                "cancel_remaining_on_satisfaction": {
                    "type": "boolean",
                    "description": "For any_successful or first_completed, persist whether active siblings are cancelled after satisfaction"
                },
                "claim_id": {
                    "type": "string",
                    "description": "Durable WorkstreamClaimId (action=release_claim, complete_claim, block_claim, unblock_claim, or request_handoff)"
                },
                "expected_version": { "type": "integer", "minimum": 1 },
                "expected_lease_generation": { "type": "integer", "minimum": 1 },
                "target_kind": { "type": "string", "enum": ["task", "path", "interface"] },
                "target": { "type": "string", "maxLength": 256 },
                "claim_idempotency_key": { "type": "string", "maxLength": 128 },
                "lease_seconds": { "type": "integer", "minimum": 1, "maximum": 86400, "default": 3600, "description": "Claim lease duration in seconds (action=claim; default 3600, maximum 86400)" },
                "note": { "type": "string", "maxLength": 512, "description": "Bounded status note (claim or complete_claim/block_claim/unblock_claim); not instruction text" },
                "prerequisites": {
                    "type": "array",
                    "maxItems": 32,
                    "description": "Optional claim or run prerequisites (action=claim); claim prerequisites must name claims in this group",
                    "items": {
                        "type": "object",
                        "properties": {
                            "kind": { "type": "string", "enum": ["claim", "run"] },
                            "id": { "type": "string", "maxLength": 128 }
                        },
                        "required": ["kind", "id"],
                        "additionalProperties": false
                    }
                },
                "instruction": {
                    "type": "object",
                    "description": "Opaque document path and anchor (action=claim); the tool stores this reference but does not resolve it",
                    "properties": {
                        "document_path": { "type": "string", "maxLength": 256 },
                        "anchor": { "type": "string", "maxLength": 128 }
                    },
                    "required": ["document_path", "anchor"],
                    "additionalProperties": false
                },
                "mine_only": { "type": "boolean", "description": "For action=board, return only claims owned by the calling actor; group_id may be omitted to search all groups owned by the current run or turn" }
            },
            "required": ["action"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::Mutating
    }

    fn has_functional_backend(&self) -> bool {
        self.spawner.is_some() || self.submission.is_some()
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        self.execute_with_context(input, None).await
    }

    async fn execute_structured(
        &self,
        input: serde_json::Value,
        ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let output = self.execute_with_context(input, ctx.as_ref()).await?;
        Ok(StructuredToolResult::legacy(self.name(), output))
    }
}

impl TaskTool {
    /// Continue a delegated run that failed with a continuable failure.
    ///
    /// The flow is the plan's, in order, and every step is decided before any
    /// provider entry: resolve, authorize, classify, claim, read back, seed
    /// and dispatch. A refusal at any step is a typed reason, and the run's
    /// one continuation is not consumed by a refusal.
    async fn continue_delegated_run(
        &self,
        input: &serde_json::Value,
        ctx: Option<&ToolExecutionContext>,
    ) -> Result<String, ToolError> {
        use codegg_core::agent_run_attempt::{
            build_seeded_context, reverify_transcript_row, transcript_digest, AgentRunAttemptEvent,
            AgentRunAttemptKind, ContinuationClaimOutcome, ContinuationRefusal, NewAgentRunAttempt,
            NewContinuationClaim,
        };
        use codegg_core::agent_run_transcript::{
            AgentRunTranscriptRead, MAX_TRANSCRIPT_READ_LIMIT,
        };

        let Some(control) = self.run_control.clone() else {
            return Err(ToolError::Execution(
                "durable run control is unavailable".into(),
            ));
        };
        let Some(agent_runs) = self.agent_runs.clone() else {
            return Err(ToolError::Execution(
                "durable agent run store is unavailable".into(),
            ));
        };
        let Some(transcript_store) = self.transcript_store.clone() else {
            return Err(ToolError::Execution(
                "the durable delegated transcript is unavailable".into(),
            ));
        };
        let raw_run_id = input["run_id"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("missing 'run_id' parameter".into()))?;
        let run_id = AgentRunId::parse(&normalize_id_ref(raw_run_id))
            .map_err(|e| ToolError::Execution(format!("invalid run_id: {e}")))?;
        let actor = ControlActor {
            session_id: self.parent_session_id.clone(),
            run_id: self.parent_run_id.clone(),
            turn_id: self.parent_turn_id.clone(),
        };

        // 1-5. Resolve, authorize, classify. Every denial case is decided
        // here, before any provider entry.
        let grant = match control.authorize_continuation(&actor, &run_id).await {
            Ok(grant) => grant,
            Err(refusal) => return Ok(format_continuation_refusal(&run_id, &refusal)),
        };
        let attempt_store = agent_runs.attempt_store().await;

        // 6. Claim. The compare-and-swap decides exactly one winner: a
        // duplicate request is refused, never replayed.
        let claim = NewContinuationClaim {
            run_id: run_id.clone(),
            attempt_ordinal: grant.attempt_ordinal,
            attempt_kind: AgentRunAttemptKind::Continuation,
            continued_from_ordinal: Some(grant.attempt_ordinal - 1),
            principal: grant.principal.clone(),
            principal_turn_id: grant.principal_turn_id.clone(),
            authority_digest: grant.authority_digest.clone(),
            transcript_digest: None,
            failure_class: grant.failure_class,
        };
        match attempt_store.claim_continuation(claim).await {
            Ok(ContinuationClaimOutcome::Claimed(_)) => {}
            Ok(ContinuationClaimOutcome::AlreadyClaimed(_)) => {
                return Ok(format_continuation_refusal(
                    &run_id,
                    &ContinuationRefusal::AlreadyContinued,
                ));
            }
            Err(codegg_core::agent_run_attempt::AgentRunAttemptError::AlreadyClaimed) => {
                return Ok(format_continuation_refusal(
                    &run_id,
                    &ContinuationRefusal::AlreadyContinued,
                ));
            }
            Err(error) => return Err(ToolError::Execution(error.to_string())),
        }
        let release = {
            let run_id = run_id.clone();
            let ordinal = grant.attempt_ordinal;
            let store = attempt_store.clone();
            move || {
                let run_id = run_id.clone();
                let store = store.clone();
                async move {
                    let _ = store.release_claim(&run_id, ordinal).await;
                }
            }
        };

        // 7. Read back the recorded transcript and re-verify its redaction.
        // The seeded context is exactly what the store holds.
        let read = match transcript_store
            .read(&run_id, 0, MAX_TRANSCRIPT_READ_LIMIT)
            .await
        {
            Ok(read) => read,
            Err(error) => {
                release().await;
                return Err(ToolError::Execution(format!(
                    "the delegated transcript could not be read back: {error}"
                )));
            }
        };
        let page = match read {
            AgentRunTranscriptRead::Present(page) => page,
            AgentRunTranscriptRead::Absent => {
                release().await;
                return Ok(format_continuation_refusal(
                    &run_id,
                    &ContinuationRefusal::TranscriptAbsent,
                ));
            }
        };
        for entry in &page.entries {
            if reverify_transcript_row(entry.kind, &entry.redacted_body).is_err() {
                release().await;
                return Ok(format_continuation_refusal(
                    &run_id,
                    &ContinuationRefusal::TranscriptUnverified,
                ));
            }
        }
        let seeded_context = build_seeded_context(&page);
        let digest = transcript_digest(&page.entries);

        // 8. The ceiling: the attempt's own payload, carried through
        // unchanged. A continuation may narrow it; it may never widen it.
        let Some(ceiling_json) = grant.ceiling_json.clone() else {
            release().await;
            return Ok(format_continuation_refusal(
                &run_id,
                &ContinuationRefusal::CeilingUnavailable,
            ));
        };
        let payload: codegg_core::jobs::JobPayload =
            serde_json::from_str(&ceiling_json).map_err(|error| {
                ToolError::Execution(format!("the attempt's ceiling is unreadable: {error}"))
            })?;
        let recorded_paths = match &payload {
            codegg_core::jobs::JobPayload::SubagentRun { allowed_paths, .. } => {
                allowed_paths.clone()
            }
            _ => {
                release().await;
                return Err(ToolError::Execution(
                    "the attempt's ceiling is not a delegated run's payload".into(),
                ));
            }
        };
        if let Some(requested) = input["allowed_paths"].as_array() {
            for path in requested {
                let path = path.as_str().unwrap_or_default();
                let within = recorded_paths.iter().any(|allowed| {
                    path == allowed
                        || path
                            .strip_prefix(allowed.as_str())
                            .is_some_and(|rest| rest.starts_with('/'))
                });
                if !within {
                    release().await;
                    return Ok(format_continuation_refusal(
                        &run_id,
                        &ContinuationRefusal::CeilingWidened,
                    ));
                }
            }
        }

        // The continuation's own delegation key: a new attempt of the same
        // run, not a second submission of the first attempt.
        let continuation_key = format!(
            "{}#continue#{}",
            delegation_key_of(&payload)?,
            grant.attempt_ordinal
        );
        let payload = continuation_payload(payload, continuation_key.clone())
            .ok_or_else(|| ToolError::Execution("the attempt's ceiling is unreadable".into()))?;

        // The attempt's record. It is written before the dispatch so the
        // attempt's own provenance is durable before the attempt can run.
        let attempt = NewAgentRunAttempt {
            run_id: run_id.clone(),
            attempt_ordinal: grant.attempt_ordinal,
            event: AgentRunAttemptEvent::Attempt,
            attempt_kind: AgentRunAttemptKind::Continuation,
            continued_from_ordinal: Some(grant.attempt_ordinal - 1),
            principal: grant.principal.clone(),
            principal_turn_id: grant.principal_turn_id.clone(),
            authority_digest: grant.authority_digest.clone(),
            transcript_digest: Some(digest),
            failure_class: Some(grant.failure_class),
            ceiling_json: Some(ceiling_json),
            outcome: None,
            detail: None,
        };
        if let Err(error) = attempt_store.append_attempt(attempt).await {
            release().await;
            return Err(ToolError::Execution(format!(
                "the delegated run's attempt could not be recorded: {error}"
            )));
        }

        // 9. Seed and dispatch: a new attempt under the parent's authority.
        let Some(submission) = self.submission.clone() else {
            release().await;
            return Err(ToolError::Execution(
                "the durable job submission path is unavailable".into(),
            ));
        };
        let run = agent_runs
            .get_run(&run_id)
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?
            .ok_or_else(|| ToolError::Execution("the delegated run does not exist".into()))?;
        let key = crate::scheduler::SubmissionKey::new(continuation_key.clone())
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        let submitted = submission
            .submit(
                Some(key),
                codegg_core::jobs::NewJob {
                    workspace_id: run.workspace_id.clone(),
                    session_id: self.parent_session_id.clone(),
                    turn_id: self.parent_turn_id.clone(),
                    kind: codegg_core::jobs::JobKind::Subagent,
                    source: codegg_core::jobs::JobSource::AgentDelegated,
                    priority: codegg_core::jobs::JobPriority::Interactive,
                    payload,
                    resource_request: codegg_core::jobs::ResourceRequest::for_kind(
                        codegg_core::jobs::JobKind::Subagent,
                    ),
                    timeout: None,
                    // A continuation is an explicitly authorized new attempt of
                    // the same run, not the scheduler retrying a `no_retry`
                    // job. The delegated job's retry policy and idempotency
                    // class are unchanged by it.
                    retry_policy: codegg_core::jobs::RetryPolicy::no_retry(),
                    idempotency: codegg_core::jobs::IdempotencyClass::NonIdempotent,
                    not_before: None,
                    deadline: None,
                    schedule_id: None,
                    depends_on: Vec::new(),
                    parent_job_id: None,
                    parent_attempt_id: None,
                    parent_call_id: None,
                    parent_program_id: None,
                    parent_instruction_sequence: None,
                    relation_kind: None,
                    target: ExecutionTarget::default(),
                },
            )
            .await;
        let submitted = match submitted {
            Ok(submitted) => submitted,
            Err(error) => {
                release().await;
                return Err(ToolError::Execution(format!(
                    "the continuation could not be dispatched: {error}"
                )));
            }
        };
        let _ = attempt_store
            .mark_dispatched(&run_id, grant.attempt_ordinal)
            .await;
        let _ = agent_runs
            .attach_job(&run_id, submitted.job_id.clone())
            .await;
        // The continuation's outcome arrives on the **same** durable notice
        // channel the first attempt's outcome arrived on: the dispatched job
        // subscribes for its own terminal notice, keyed by the continuation's
        // own invocation key. No second channel is created.
        self.subscribe_delegated_notice(
            &submitted.job_id,
            &continuation_key,
            &run.workspace_id,
            ctx,
        )
        .await?;
        Ok(format_continuation_accepted(
            &run_id,
            grant.attempt_ordinal,
            page.entries.len(),
            seeded_context.len(),
        ))
    }
}

/// The delegation key a delegated run's payload carries.
fn delegation_key_of(payload: &codegg_core::jobs::JobPayload) -> Result<String, ToolError> {
    match payload {
        codegg_core::jobs::JobPayload::SubagentRun { delegation_key, .. } => {
            Ok(delegation_key.clone())
        }
        _ => Err(ToolError::Execution(
            "the attempt's ceiling is not a delegated run's payload".into(),
        )),
    }
}

fn parent_approval_mode_from_context(
    ctx: Option<&ToolExecutionContext>,
) -> Option<codegg_core::approval::ApprovalMode> {
    ctx.and_then(|context| context.execution_authorization.as_ref())
        .map(|authorization| authorization.snapshot.approval_mode())
}

/// The payload a continuation runs under: the attempt's own payload, with
/// only the delegation key changed.
fn continuation_payload(
    payload: codegg_core::jobs::JobPayload,
    delegation_key: String,
) -> Option<codegg_core::jobs::JobPayload> {
    match payload {
        codegg_core::jobs::JobPayload::SubagentRun {
            prompt,
            agent,
            model,
            parent_id,
            denied_tools,
            allowed_paths,
            max_tool_calls,
            task_id,
            run_id,
            delegation_key: _,
            base_commit,
            placement,
            default_working_directory,
            parent_approval_mode,
        } => Some(codegg_core::jobs::JobPayload::SubagentRun {
            prompt,
            agent,
            model,
            parent_id,
            denied_tools,
            allowed_paths,
            max_tool_calls,
            task_id,
            run_id,
            delegation_key,
            base_commit,
            placement,
            default_working_directory,
            parent_approval_mode,
        }),
        _ => None,
    }
}

/// A continuation's refusal: the run, and the typed reason.
fn format_continuation_refusal(
    run_id: &AgentRunId,
    refusal: &codegg_core::agent_run_attempt::ContinuationRefusal,
) -> String {
    format!(
        "Continuation refused\nRun: {run_id}\nReason: {}: {refusal}",
        refusal.code()
    )
}

/// A continuation's acceptance: the run, the attempt, and what was seeded.
fn format_continuation_accepted(
    run_id: &AgentRunId,
    attempt_ordinal: i64,
    entries: usize,
    context_bytes: usize,
) -> String {
    format!(
        "Continuation accepted\nRun: {run_id}\nAttempt: {attempt_ordinal}\nSeeded context: \
         {entries} transcript entries ({context_bytes} bytes)"
    )
}

impl TaskTool {
    async fn execute_impl(
        &self,
        input: serde_json::Value,
        ctx: Option<&ToolExecutionContext>,
        call_identity: String,
        explicit_base_commit: Option<String>,
    ) -> Result<String, ToolError> {
        let action = input["action"].as_str().unwrap_or("spawn");

        if matches!(action, "scratch_create" | "scratch_revoke") {
            let agent_runs = self.agent_runs.as_ref().ok_or_else(|| {
                ToolError::Execution("durable scratch ownership is unavailable".into())
            })?;
            let (session_id, owner_run_id) = match self.orchestration_owner.as_ref() {
                Some(AgentOrchestrationOwner::Turn { session_id, .. }) => {
                    (session_id.clone(), None)
                }
                Some(AgentOrchestrationOwner::Run { run_id }) => (
                    self.parent_session_id.clone().unwrap_or_default(),
                    Some(run_id.clone()),
                ),
                None => {
                    return Err(ToolError::Execution(
                        "shared scratch requires a host-owned session or run parent".into(),
                    ));
                }
            };
            return if action == "scratch_create" {
                let alias = input["scratch_alias"].as_str().ok_or_else(|| {
                    ToolError::Execution("scratch_create requires scratch_alias".into())
                })?;
                let resource = agent_runs
                    .create_scratch_resource(
                        &session_id,
                        owner_run_id.as_ref(),
                        alias,
                        &call_identity,
                    )
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                Ok(format!(
                    "Shared scratch created\nScratchId: {}\nAlias: {}\nShare only with direct child runs by including this id and a child-local alias in shared_scratch.",
                    resource.scratch_id, resource.alias
                ))
            } else {
                let id = input["scratch_id"]
                    .as_str()
                    .ok_or_else(|| {
                        ToolError::Execution("scratch_revoke requires scratch_id".into())
                    })
                    .and_then(|value| {
                        codegg_core::identity::ScratchId::parse(value)
                            .map_err(|error| ToolError::Execution(error.to_string()))
                    })?;
                let resource = agent_runs
                    .revoke_scratch_resource(&id, &session_id, owner_run_id.as_ref())
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                if !agent_runs
                    .has_scratch_leases(&resource.scratch_id)
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?
                {
                    crate::scratch::reclaim_shared_scratch_dir(&session_id, &resource.scratch_id)
                        .map_err(|error| ToolError::Execution(error.to_string()))?;
                }
                Ok(format!("Shared scratch revoked\nScratchId: {id}"))
            };
        }

        if matches!(
            action,
            "board"
                | "claim"
                | "release_claim"
                | "complete_claim"
                | "block_claim"
                | "unblock_claim"
                | "request_handoff"
        ) {
            return self.execute_workstream_action(&input, ctx).await;
        }

        if matches!(
            action,
            "converge" | "convergence_status" | "convergence_decide" | "convergence_cancel"
        ) {
            let coordinator = self
                .convergence_coordinator()
                .ok_or_else(|| ToolError::Execution("durable convergence is unavailable".into()))?;
            return match action {
                "converge" => coordinator.start(input, call_identity).await,
                "convergence_status" => coordinator.status(&input).await,
                "convergence_decide" => coordinator.decide(&input).await,
                "convergence_cancel" => coordinator.cancel(&input).await,
                _ => {
                    return Err(ToolError::Execution(format!(
                        "unsupported convergence action '{action}'"
                    )));
                }
            };
        }

        if matches!(
            action,
            "spawn_many" | "create_group" | "status_group" | "wait_group" | "cancel_group"
        ) {
            let Some(groups) = self.run_groups.clone() else {
                return Err(ToolError::Execution(
                    "durable run groups are unavailable".into(),
                ));
            };
            let owner = self.orchestration_owner.clone().ok_or_else(|| {
                ToolError::Execution("group actions require an orchestration owner".into())
            })?;
            let (owner_run_id, actor, group_owner) = match owner {
                AgentOrchestrationOwner::Run { run_id } => (
                    run_id.clone(),
                    GroupActor {
                        run_id: Some(run_id.clone()),
                        session_id: None,
                        turn_id: None,
                    },
                    AgentRunGroupOwner::Run { run_id },
                ),
                AgentOrchestrationOwner::Turn {
                    session_id,
                    turn_id,
                } => (
                    AgentRunId::new(),
                    GroupActor {
                        run_id: None,
                        session_id: Some(session_id.clone()),
                        turn_id: Some(turn_id.clone()),
                    },
                    AgentRunGroupOwner::Turn {
                        session_id,
                        turn_id,
                    },
                ),
            };
            if matches!(action, "spawn_many" | "create_group") {
                // The group's identity is settled
                // **before** any child is spawned, because a child placed on
                // the shared checkout names that group in its own durable
                // payload, and the payload is written before the job is
                // submitted. The group record itself is created once the
                // children have their durable run handles.
                let group_id = input["group_id"]
                    .as_str()
                    .map(AgentRunGroupId::parse)
                    .transpose()
                    .map_err(|e| ToolError::Execution(format!("invalid group_id: {e}")))?
                    .unwrap_or_else(AgentRunGroupId::new);
                let mut placement_reasons = Vec::new();
                let (accepted, rejected) = if action == "spawn_many" {
                    let requests = input["requests"].as_array().ok_or_else(|| {
                        ToolError::Execution("spawn_many requires a requests array".into())
                    })?;
                    if requests.is_empty() || requests.len() > MAX_GROUP_MEMBERS {
                        return Err(ToolError::Execution(format!(
                            "spawn_many requires 1 to {MAX_GROUP_MEMBERS} requests"
                        )));
                    }
                    let mut accepted = Vec::with_capacity(requests.len());
                    let mut rejected = Vec::new();
                    let group_id_text = group_id.to_string();
                    for (index, request) in requests.iter().enumerate() {
                        let mut child = request.clone();
                        let object = child.as_object_mut().ok_or_else(|| {
                            ToolError::Execution("each spawn_many request must be an object".into())
                        })?;
                        object.insert("action".into(), serde_json::Value::String("spawn".into()));
                        // A child's placement is the
                        // request's own placement, falling back to the
                        // group's placement. A shared child is bound to the
                        // group that this call is about to create, so the
                        // group identity travels with the child.
                        //
                        // The effective placement must
                        // reach the child **object**, not only the
                        // `group_id` decision. It used to be computed here
                        // and then discarded, so the nested spawn re-read
                        // `input["placement"]`, found the key absent, and
                        // parsed `Auto` — the documented group-level form
                        // was inert. The value written back is the
                        // **parsed** form, so the child carries the same
                        // canonical string the parser accepts and the shared
                        // tool narrowing is applied.
                        let effective_placement = object
                            .get("placement")
                            .and_then(|value| value.as_str())
                            .or_else(|| input["placement"].as_str());
                        let target_worktree = object
                            .get("worktree_id")
                            .and_then(serde_json::Value::as_str);
                        let placement = match effective_child_placement(
                            effective_placement,
                            group_id_text.as_str(),
                            target_worktree,
                        ) {
                            Ok(placement) => placement,
                            Err(error) => {
                                // An unhonourable placement is
                                // reported as a rejected child, never as an
                                // accepted one, and never leaves the group
                                // half-created.
                                rejected.push(format!("child {index}: {error}"));
                                continue;
                            }
                        };
                        object.insert(
                            "placement".into(),
                            serde_json::Value::String(placement.as_str().to_string()),
                        );
                        if let Some(worktree_id) = placement.existing_worktree_id() {
                            object.insert(
                                "worktree_id".into(),
                                serde_json::Value::String(worktree_id.as_str().to_string()),
                            );
                        }
                        if placement.is_shared() {
                            object.insert(
                                "group_id".into(),
                                serde_json::Value::String(group_id.to_string()),
                            );
                        }
                        let member_identity = format!("{call_identity}/member/{index}");
                        match Box::pin(self.execute_impl(child, ctx, member_identity, None)).await {
                            Ok(output) => {
                                if let Some(run_id) = output.lines().find_map(|line| {
                                    line.strip_prefix("Run: ")
                                        .and_then(|value| AgentRunId::parse(value.trim()).ok())
                                }) {
                                    placement_reasons.push(format!(
                                        "{run_id}: {}",
                                        placement_rationale(&placement)
                                    ));
                                    accepted.push(run_id);
                                } else {
                                    rejected.push(
                                        "child did not return a durable run handle".to_string(),
                                    );
                                }
                            }
                            Err(error) => rejected.push(error.to_string()),
                        }
                    }
                    (accepted, rejected)
                } else {
                    let values = input["member_run_ids"].as_array().ok_or_else(|| {
                        ToolError::Execution("create_group requires a member_run_ids array".into())
                    })?;
                    if values.is_empty() || values.len() > MAX_GROUP_MEMBERS {
                        return Err(ToolError::Execution(format!(
                            "create_group requires 1 to {MAX_GROUP_MEMBERS} member_run_ids"
                        )));
                    }
                    let mut accepted = Vec::with_capacity(values.len());
                    for value in values {
                        let raw = value.as_str().ok_or_else(|| {
                            ToolError::Execution("member_run_ids must contain strings".into())
                        })?;
                        accepted.push(AgentRunId::parse(&normalize_id_ref(raw)).map_err(
                            |error| ToolError::Execution(format!("invalid member run_id: {error}")),
                        )?);
                    }
                    (accepted, Vec::new())
                };
                if accepted.is_empty() {
                    return Err(ToolError::Execution(format!(
                        "spawn_many accepted no children: {}",
                        rejected.join("; ")
                    )));
                }
                let policy = parse_join_policy(input["join_policy"].as_str().unwrap_or("all"))?;
                let key = input["idempotency_key"]
                    .as_str()
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| {
                        let owner_key = match &self.orchestration_owner {
                            Some(AgentOrchestrationOwner::Turn {
                                session_id,
                                turn_id,
                            }) => format!("turn:{session_id}:{turn_id}"),
                            Some(AgentOrchestrationOwner::Run { run_id }) => run_id.to_string(),
                            None => owner_run_id.to_string(),
                        };
                        format!("group:{call_identity}:{action}:{owner_key}")
                    });
                let root_run_id = if matches!(&group_owner, AgentRunGroupOwner::Run { .. }) {
                    self.agent_runs
                        .as_ref()
                        .ok_or_else(|| {
                            ToolError::Execution("group requires a durable run store".into())
                        })?
                        .get_run(&owner_run_id)
                        .await
                        .map_err(|error| ToolError::Execution(error.to_string()))?
                        .ok_or_else(|| ToolError::Execution("owner run no longer exists".into()))?
                        .root_run_id
                } else {
                    accepted.first().cloned().ok_or_else(|| {
                        ToolError::Execution("group has no accepted members".into())
                    })?
                };
                let summary = groups
                    .create(NewAgentRunGroup {
                        group_id,
                        root_run_id,
                        owner_run_id: accepted.first().cloned().unwrap_or(owner_run_id.clone()),
                        owner: group_owner,
                        member_run_ids: accepted,
                        join_policy: policy,
                        cancel_remaining_on_satisfaction: input["cancel_remaining_on_satisfaction"]
                            .as_bool()
                            .unwrap_or(false),
                        idempotency_key: key,
                    })
                    .await
                    .map_err(|error| ToolError::Execution(error.to_string()))?;
                self.publish_group_projection(&summary);
                let progress = group_member_progress(&self, &summary).await;
                let mut output =
                    format_group_summary(&summary, !rejected.is_empty(), &rejected, &progress);
                if !placement_reasons.is_empty() {
                    output.push_str("\nPlacement rationale:\n");
                    output.push_str(&placement_reasons.join("\n"));
                }
                return Ok(output);
            }
            let raw_group_id = input["group_id"]
                .as_str()
                .ok_or_else(|| ToolError::Execution("group action requires a group_id".into()))?;
            let group_id = AgentRunGroupId::parse(raw_group_id)
                .map_err(|e| ToolError::Execution(format!("invalid group_id: {e}")))?;
            let result = match action {
                "status_group" => groups.status(&actor, group_id).await,
                "wait_group" => {
                    let timeout = coerce_timeout_ms(input.get("timeout_ms"))
                        .unwrap_or(1000)
                        .clamp(1, 30_000);
                    groups
                        .wait(&actor, group_id, std::time::Duration::from_millis(timeout))
                        .await
                }
                "cancel_group" => groups.cancel(&actor, group_id).await,
                other => {
                    return Err(ToolError::Execution(format!(
                        "unknown group action: {other}"
                    )))
                }
            };
            return match result {
                Ok(summary) => {
                    // Unified with `RunControl::wait`: a timeout is the
                    // current summary with `timed_out: true`, not an error.
                    let timed_out = summary.timed_out;
                    if let Ok(claim_actor) = self.workstream_actor(ctx) {
                        self.publish_workstream_board_projection(&summary, &claim_actor)
                            .await;
                    } else {
                        self.publish_group_projection(&summary);
                    }
                    let progress = group_member_progress(&self, &summary).await;
                    Ok(format_group_summary(&summary, timed_out, &[], &progress))
                }
                // Legacy path: `wait` used to return `WaitTimedOut(summary)`.
                // No production caller constructs it anymore, but the shape
                // is handled so an older summary still renders as timed out.
                Err(codegg_core::agent_run_group::AgentRunGroupError::WaitTimedOut(summary)) => {
                    if let Ok(claim_actor) = self.workstream_actor(ctx) {
                        self.publish_workstream_board_projection(&summary, &claim_actor)
                            .await;
                    } else {
                        self.publish_group_projection(&summary);
                    }
                    let progress = group_member_progress(&self, &summary).await;
                    Ok(format_group_summary(&summary, true, &[], &progress))
                }
                Err(error) => Err(ToolError::Execution(error.to_string())),
            };
        }

        if matches!(
            action,
            "status" | "message" | "interrupt" | "wait" | "cancel"
        ) {
            let Some(control) = self.run_control.clone() else {
                return Err(ToolError::Execution(
                    "durable run control is unavailable".into(),
                ));
            };
            let run_id = match input["run_id"].as_str() {
                Some(raw) => AgentRunId::parse(&normalize_id_ref(raw))
                    .map_err(|e| ToolError::Execution(format!("invalid run_id: {e}")))?,
                None => {
                    let raw_task = input["task_id"].as_str().ok_or_else(|| {
                        ToolError::Execution("missing 'run_id' parameter (a durable task_id is accepted as an alias)".into())
                    })?;
                    let agent_runs = self.agent_runs.clone().ok_or_else(|| {
                        ToolError::Execution("durable agent run store is unavailable".into())
                    })?;
                    let task_id = AgentTaskId::parse(&normalize_id_ref(raw_task))
                        .map_err(|e| ToolError::Execution(format!("invalid task_id alias: {e}")))?;
                    agent_runs
                        .get_run_for_task(&task_id)
                        .await
                        .map_err(|e| ToolError::Execution(e.to_string()))?
                        .ok_or_else(|| {
                            ToolError::Execution(format!("Task {task_id} has no run yet"))
                        })?
                        .run_id
                }
            };
            let actor = ControlActor {
                session_id: self.parent_session_id.clone(),
                run_id: self.parent_run_id.clone(),
                turn_id: self.parent_turn_id.clone(),
            };
            let outcome = match action {
                "status" => control.status(&actor, run_id).await,
                "wait" => {
                    let timeout = coerce_timeout_ms(input.get("timeout_ms"))
                        .unwrap_or(1000)
                        .clamp(1, 30_000);
                    control
                        .wait(&actor, run_id, std::time::Duration::from_millis(timeout))
                        .await
                }
                "message" | "interrupt" | "cancel" => {
                    let kind = match action {
                        "message" => AgentRunControlKind::Message,
                        "interrupt" => AgentRunControlKind::Interrupt,
                        "cancel" => AgentRunControlKind::Cancel,
                        other => {
                            return Err(ToolError::Execution(format!(
                                "unknown run control action: {other}"
                            )))
                        }
                    };
                    let payload = input["message"].as_str().unwrap_or_default().to_string();
                    let key = input["idempotency_key"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| format!("control:{call_identity}:{action}:{run_id}"));
                    control.send(&actor, run_id, kind, payload, key).await
                }
                other => {
                    return Err(ToolError::Execution(format!(
                        "unknown run control action: {other}"
                    )))
                }
            }
            .map_err(|e| ToolError::Execution(e.to_string()))?;
            // D6: a `wait` timeout returns the same snapshot `get` would —
            // recorded result, liveness, transcript tail — instead of a bare
            // timeout line. A parent deciding cancel-vs-keep needs the
            // evidence, and the timeout is when it most needs it.
            if action == "wait" {
                if let ControlOutcome::Wait {
                    run,
                    timed_out: true,
                } = &outcome
                {
                    if let Some(snapshot) = self.durable_get_snapshot(run).await {
                        return Ok(format!("Timed out: true\n{snapshot}"));
                    }
                }
            }
            return Ok(format_control_outcome(outcome));
        }

        if action == "continue" {
            return self.continue_delegated_run(&input, ctx).await;
        }

        if action == "get" {
            // Alias: a run_id (or pasted `agent-run-result:<run>` ref, which
            // `normalize_id_ref` strips) is resolved to its task so callers
            // holding only the wait/status Run id can fetch the recorded
            // result. A pasted ref in `task_id` is also accepted as a run
            // alias so the `Result ref: agent-run-result:<run>` line the
            // tool emits pastes back into either field and the loop closes.
            //
            // Both id kinds share one lexical contract, so a bare run UUID
            // also parses as a task id. A `task_id` that names no task must
            // therefore fall through to the run lookup below instead of
            // returning "not found" here.
            let resolved_task_id = if let Some(raw_task) = input["task_id"].as_str() {
                let had_prefix = raw_task.trim().starts_with("agent-run-result:");
                let normalized = normalize_id_ref(raw_task);
                if had_prefix {
                    // Pasted `Result: agent-run-result:<run>` — resolve as a
                    // run first so the alias holds even though the UUID also
                    // parses as a task id.
                    if let Ok(run_id) = AgentRunId::parse(&normalized) {
                        let agent_runs = self.agent_runs.clone().ok_or_else(|| {
                            ToolError::Execution("missing 'task_id' parameter".to_string())
                        })?;
                        let run = agent_runs
                            .get_run(&run_id)
                            .await
                            .map_err(|e| ToolError::Execution(e.to_string()))?
                            .ok_or_else(|| {
                                ToolError::Execution(format!("Run {run_id} not found"))
                            })?;
                        Some(run.task_id.to_string())
                    } else {
                        // Leave the normalized value for the parse below so
                        // the remainder keeps its `IdentityParseError`.
                        Some(normalized)
                    }
                } else if AgentTaskId::parse(&normalized).is_ok() {
                    // Defer to the task fetch below, which falls back to a
                    // run lookup when no task bears this id.
                    Some(normalized)
                } else if let Ok(run_id) = AgentRunId::parse(&normalized) {
                    let agent_runs = self.agent_runs.clone().ok_or_else(|| {
                        ToolError::Execution("missing 'task_id' parameter".to_string())
                    })?;
                    let run = agent_runs
                        .get_run(&run_id)
                        .await
                        .map_err(|e| ToolError::Execution(e.to_string()))?
                        .ok_or_else(|| ToolError::Execution(format!("Run {run_id} not found")))?;
                    Some(run.task_id.to_string())
                } else {
                    // Leave the normalized value for the parse below so the
                    // remainder keeps its `IdentityParseError`.
                    Some(normalized)
                }
            } else if let Some(raw_run) = input["run_id"].as_str() {
                let agent_runs = self.agent_runs.clone().ok_or_else(|| {
                    ToolError::Execution("missing 'task_id' parameter".to_string())
                })?;
                let run_id = AgentRunId::parse(&normalize_id_ref(raw_run))
                    .map_err(|e| ToolError::Execution(format!("invalid run_id alias: {e}")))?;
                let run = agent_runs
                    .get_run(&run_id)
                    .await
                    .map_err(|e| ToolError::Execution(e.to_string()))?
                    .ok_or_else(|| ToolError::Execution(format!("Run {run_id} not found")))?;
                Some(run.task_id.to_string())
            } else {
                None
            };
            let effective_input = if let Some(resolved) = resolved_task_id {
                let mut owned = input.clone();
                if let Some(object) = owned.as_object_mut() {
                    object.insert("task_id".to_string(), serde_json::Value::String(resolved));
                }
                owned
            } else {
                input.clone()
            };
            if let (Some(raw_id), Some(agent_runs)) =
                (effective_input["task_id"].as_str(), self.agent_runs.clone())
            {
                let task_id = AgentTaskId::parse(&normalize_id_ref(raw_id))
                    .map_err(|e| ToolError::Execution(format!("invalid durable task_id: {e}")))?;
                let task = agent_runs
                    .get_task(&task_id)
                    .await
                    .map_err(|e| ToolError::Execution(e.to_string()))?;
                let Some(task) = task else {
                    // No task bears this id, but both id kinds share one
                    // lexical contract: a bare run UUID also parses as a task
                    // id. Fall back to the run lookup so `get(task_id=<run>)`
                    // resolves as documented instead of reporting "not found"
                    // for an id the caller legitimately holds.
                    if let Ok(run_id) = AgentRunId::parse(&normalize_id_ref(raw_id)) {
                        if let Ok(Some(run)) = agent_runs.get_run(&run_id).await {
                            let aliased = agent_runs
                                .get_task(&run.task_id)
                                .await
                                .map_err(|e| ToolError::Execution(e.to_string()))?;
                            if let Some(aliased) = aliased {
                                if self.parent_session_id.as_deref().is_some_and(|session| {
                                    aliased.originating_session_id != session
                                }) {
                                    return Ok(format!("Task {} not found", task_id));
                                }
                                let run_for_task = agent_runs
                                    .get_run_for_task(&aliased.task_id)
                                    .await
                                    .map_err(|e| ToolError::Execution(e.to_string()))?;
                                if let Some(run_for_task) = run_for_task {
                                    let recorded = agent_runs
                                        .get_result(&run_for_task.run_id)
                                        .await
                                        .map_err(|e| ToolError::Execution(e.to_string()))?;
                                    return Ok(self
                                        .format_durable_task_get(&aliased, &run_for_task, recorded)
                                        .await);
                                }
                                return Ok(format!(
                                    "Task: {}\nStatus: {}",
                                    aliased.task_id,
                                    aliased.status.as_str()
                                ));
                            }
                        }
                    }
                    return Ok(format!("Task {} not found", task_id));
                };
                if self
                    .parent_session_id
                    .as_deref()
                    .is_some_and(|session| task.originating_session_id != session)
                {
                    return Ok(format!("Task {} not found", task_id));
                }
                let run = agent_runs
                    .get_run_for_task(&task_id)
                    .await
                    .map_err(|e| ToolError::Execution(e.to_string()))?;
                return Ok(match run {
                    Some(run) => {
                        // The recorded result is the child's own durable
                        // outcome, read from the run-result store and bounded
                        // by that store's own bound. A pointer alone leaves
                        // the orchestrator guessing what the child produced.
                        let recorded = agent_runs
                            .get_result(&run.run_id)
                            .await
                            .map_err(|e| ToolError::Execution(e.to_string()))?;
                        self.format_durable_task_get(&task, &run, recorded).await
                    }
                    None => format!("Task: {}\nStatus: {}", task.task_id, task.status.as_str()),
                });
            }
            let task_id = effective_input["task_id"]
                .as_u64()
                .ok_or_else(|| ToolError::Execution("missing 'task_id' parameter (a run_id is accepted as an alias on the durable path)".to_string()))?;

            if let Some(formatted) = self.store.lock().await.get_and_format_task(task_id).await {
                Ok(formatted)
            } else {
                Ok(format!("Task #{} not found", task_id))
            }
        } else {
            let description = input["description"]
                .as_str()
                .ok_or_else(|| ToolError::Execution("missing 'description' parameter".to_string()))?
                .to_string();

            let prompt = input["prompt"]
                .as_str()
                .ok_or_else(|| ToolError::Execution("missing 'prompt' parameter".to_string()))?
                .to_string();

            let agent = input["agent"]
                .as_str()
                .unwrap_or(crate::agent::names::GENERAL)
                .to_string();
            // An unconfigured roster cannot answer "who is spawnable". Both
            // production constructors supply the pool's set, so this arm is
            // reached only by a tool that was never given one, and refusing
            // there would refuse every spawn instead of the excluded ones.
            if !self.spawnable_agents.is_empty()
                && !self.spawnable_agents.iter().any(|name| name == &agent)
            {
                return Err(ToolError::Permission(format!(
                    "agent '{agent}' is not declared as spawnable"
                )));
            }
            let child_model = input["model"]
                .as_str()
                .map(ToOwned::to_owned)
                .or_else(|| self.parent_model.clone());
            let spawn_wall_clock_secs = match input.get("wall_clock_timeout_secs") {
                None | Some(serde_json::Value::Null) => self.max_wall_clock_secs,
                Some(value) => Some(value.as_u64().ok_or_else(|| {
                    ToolError::Execution(
                        "'wall_clock_timeout_secs' must be a positive integer".to_string(),
                    )
                })?),
            };
            if let Some(seconds) = spawn_wall_clock_secs {
                let floor = crate::config::schema::MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS;
                if seconds < floor {
                    return Err(ToolError::Execution(format!(
                        "subagent wall-clock timeout must be at least {floor} seconds (or omit it for no timeout)"
                    )));
                }
            }

            // The placement decides how this child is
            // bound to a checkout.
            //
            // A shared placement is refused outright on a platform with no
            // native containment evidence, and it **narrows the child's
            // effective tool profile**: every process-capable tool is denied
            // for the child before it runs, which is the profile-level half
            // of the process deny contract. The other half — the
            // admission authority — still refuses the launch at execution.
            let placement = parse_run_placement(
                input["placement"].as_str(),
                input["group_id"].as_str(),
                input["worktree_id"].as_str(),
            )?;
            let denied_tools = if placement.is_shared() {
                crate::tool::process_capability::shared_profile_denied_tools(&self.denied_tools)
            } else {
                self.denied_tools.clone()
            };

            let raw_allowed_paths: Vec<String> = input["allowed_paths"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let allowed_paths = self.resolve_allowed_paths(raw_allowed_paths)?;
            let allowed_paths = if self.parent_allowed_paths.is_empty() {
                allowed_paths
            } else if allowed_paths.is_empty() {
                self.parent_allowed_paths.clone()
            } else {
                let parent_scope = self.resolve_allowed_paths(self.parent_allowed_paths.clone())?;
                if allowed_paths.iter().any(|requested| {
                    !parent_scope.iter().any(|parent| {
                        requested == parent || requested.starts_with(&format!("{parent}/"))
                    })
                }) {
                    return Err(ToolError::Execution(
                        "child allowed_paths exceed the parent path scope".to_string(),
                    ));
                }
                allowed_paths
            };
            let shared_scratch = parse_shared_scratch_grants(&input["shared_scratch"])?;
            if !shared_scratch.is_empty() && self.agent_runs.is_none() {
                return Err(ToolError::Execution(
                    "shared scratch grants require durable AgentRun ownership".into(),
                ));
            }
            let parent_approval_mode = parent_approval_mode_from_context(ctx);

            if self.remote_execution.is_some()
                && (self.submission.is_some() || self.workspace_root.is_some())
            {
                return Err(ToolError::Execution(
                    "remote delegated execution must not carry a local scheduler placement or workspace root".into(),
                ));
            }

            if let (Some(submission), Some(workspace_root)) =
                (self.submission.clone(), self.workspace_root.clone())
            {
                let workspace_id = submission
                    .workspace_id_for_root(&workspace_root)
                    .await
                    .map_err(|e| ToolError::Execution(e.to_string()))?;
                // The subscription's workspace: the parent's, resolved once
                // for both the first submit and a retry after a restart.
                let notification_workspace_id = workspace_id.clone();
                let durable = if let Some(agent_runs) = self.agent_runs.clone() {
                    let delegation_key = delegation_key(&call_identity);
                    let project_id = self.project_id.clone().unwrap_or_default();
                    let provider = child_model
                        .as_deref()
                        .and_then(|model| model.split('/').next())
                        .unwrap_or("unknown")
                        .to_string();
                    let authority_digest = authority_digest(&denied_tools, &allowed_paths);
                    let parent_run = match &self.orchestration_owner {
                        Some(AgentOrchestrationOwner::Run { run_id }) => agent_runs
                            .get_run(run_id)
                            .await
                            .map_err(|e| ToolError::Execution(e.to_string()))?,
                        _ => None,
                    };
                    let parent_run_id = parent_run.as_ref().map(|run| run.run_id.clone());
                    let request_fingerprint = spawn_request_fingerprint(
                        &agent,
                        &description,
                        &prompt,
                        &allowed_paths,
                        parent_run_id.as_ref(),
                        &shared_scratch,
                        &placement,
                        &denied_tools,
                    );
                    let depth = next_durable_depth(
                        parent_run.as_ref().map(|run| run.depth),
                        self.max_depth,
                    )
                    .map_err(ToolError::Execution)?;
                    let created = agent_runs
                        .create_or_get(
                            NewAgentTask {
                                task_id: AgentTaskId::new(),
                                parent_task_id: if let Some(parent_run_id) = parent_run_id.as_ref()
                                {
                                    agent_runs
                                        .get_run(parent_run_id)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|run| run.task_id)
                                } else {
                                    None
                                },
                                originating_session_id: self
                                    .parent_session_id
                                    .clone()
                                    .unwrap_or_default(),
                                originating_turn_id: self.parent_turn_id.clone(),
                                project_id,
                                repository_id: self.repository_id.clone(),
                                workspace_id: workspace_id.clone(),
                                requested_agent: agent.clone(),
                                delegation_key: delegation_key.clone(),
                                request_fingerprint,
                                description: description.clone(),
                            },
                            NewAgentRun {
                                run_id: AgentRunId::new(),
                                parent_run_id,
                                workspace_id: workspace_id.clone(),
                                agent_name: agent.clone(),
                                agent_digest: None,
                                provider,
                                model: child_model.clone().unwrap_or_default(),
                                authority_digest,
                                budget: AgentRunBudget {
                                    max_depth: Some(self.max_depth),
                                    max_wall_clock_secs: spawn_wall_clock_secs,
                                    ..Default::default()
                                },
                                shared_scratch: shared_scratch.clone(),
                                depth,
                            },
                        )
                        .await
                        .map_err(|e| ToolError::Execution(e.to_string()))?;
                    if created.created {
                        if let Some(control) = self.run_control.as_ref() {
                            control
                                .append(
                                    created.run.run_id.clone(),
                                    codegg_core::agent_run_control::AgentRunJournalEventKind::RunCreated,
                                    None,
                                    None,
                                    [("task_id".into(), created.task.task_id.to_string())],
                                )
                                .await
                                .map_err(|e| ToolError::Execution(e.to_string()))?;
                        }
                    }
                    if created.run.job_id.is_some() || created.run.status.is_terminal() {
                        // A retry after a restart: the job is already
                        // submitted, so the subscription the interrupted
                        // attempt may never have created is completed here.
                        // The invocation key is the one the submit used, so
                        // an existing subscription is reused rather than
                        // duplicated.
                        if let Some(existing_job_id) = created.run.job_id.clone() {
                            self.subscribe_delegated_notice(
                                &existing_job_id,
                                &delegation_key,
                                &notification_workspace_id,
                                ctx,
                            )
                            .await?;
                        }
                        return Ok(format!(
                            "Task status\nTask: {}\nRun: {}\nStatus: {}",
                            created.task.task_id,
                            created.run.run_id,
                            created.run.status.as_str()
                        ));
                    }
                    agent_runs
                        .transition_task(
                            &created.task.task_id,
                            codegg_core::agent_run::AgentTaskStatus::Queued,
                        )
                        .await
                        .map_err(|e| ToolError::Execution(e.to_string()))?;
                    if let Some(control) = self.run_control.as_ref() {
                        control
                            .append(
                                created.run.run_id.clone(),
                                codegg_core::agent_run_control::AgentRunJournalEventKind::RunQueued,
                                None,
                                None,
                                [],
                            )
                            .await
                            .map_err(|e| ToolError::Execution(e.to_string()))?;
                    }
                    agent_runs
                        .transition(
                            &created.run.run_id,
                            codegg_core::agent_run::AgentRunStatus::Queued,
                        )
                        .await
                        .map_err(|e| ToolError::Execution(e.to_string()))?;
                    Some((created.task.task_id, created.run.run_id, delegation_key))
                } else {
                    None
                };
                let submitted = match submission
                    .submit(
                        durable.as_ref().and_then(|(_, _, key)| {
                            crate::scheduler::SubmissionKey::new(key.clone()).ok()
                        }),
                        codegg_core::jobs::NewJob {
                            workspace_id,
                            session_id: self.parent_session_id.clone(),
                            turn_id: self.parent_turn_id.clone(),
                            kind: codegg_core::jobs::JobKind::Subagent,
                            source: codegg_core::jobs::JobSource::AgentDelegated,
                            priority: codegg_core::jobs::JobPriority::Interactive,
                            payload: if let Some((task_id, run_id, delegation_key)) =
                                durable.clone()
                            {
                                codegg_core::jobs::JobPayload::SubagentRun {
                                    prompt,
                                    agent,
                                    model: child_model.clone(),
                                    parent_id: self.parent_session_id.clone(),
                                    denied_tools: denied_tools.clone(),
                                    allowed_paths: if allowed_paths.is_empty() {
                                        vec![workspace_root.to_string_lossy().into_owned()]
                                    } else {
                                        allowed_paths.clone()
                                    },
                                    max_tool_calls: None,
                                    task_id,
                                    run_id,
                                    delegation_key,
                                    base_commit: explicit_base_commit.clone(),
                                    placement: placement.clone(),
                                    default_working_directory: self
                                        .default_working_directory
                                        .as_ref()
                                        .and_then(|path| {
                                            self.workspace_root
                                                .as_ref()
                                                .and_then(|root| path.strip_prefix(root).ok())
                                        })
                                        .filter(|path| !path.as_os_str().is_empty())
                                        .map(|path| path.to_string_lossy().into_owned()),
                                    parent_approval_mode,
                                }
                            } else {
                                codegg_core::jobs::JobPayload::Subagent {
                                    prompt,
                                    agent,
                                    model: child_model.clone(),
                                    parent_id: self.parent_session_id.clone(),
                                    denied_tools: denied_tools.clone(),
                                    allowed_paths: if allowed_paths.is_empty() {
                                        vec![workspace_root.to_string_lossy().into_owned()]
                                    } else {
                                        allowed_paths.clone()
                                    },
                                    max_tool_calls: None,
                                    parent_approval_mode,
                                }
                            },
                            resource_request: codegg_core::jobs::ResourceRequest::for_kind(
                                codegg_core::jobs::JobKind::Subagent,
                            ),
                            timeout: None,
                            retry_policy: codegg_core::jobs::RetryPolicy::no_retry(),
                            idempotency: codegg_core::jobs::IdempotencyClass::NonIdempotent,
                            not_before: None,
                            deadline: None,
                            schedule_id: None,
                            depends_on: Vec::new(),
                            parent_job_id: None,
                            parent_attempt_id: None,
                            parent_call_id: None,
                            parent_program_id: None,
                            parent_instruction_sequence: None,
                            relation_kind: None,
                            target: ExecutionTarget::default(),
                        },
                    )
                    .await
                {
                    Ok(submitted) => submitted,
                    Err(error) => {
                        if let Some((_, run_id, _)) = durable.as_ref() {
                            if let Some(agent_runs) = self.agent_runs.clone() {
                                let _ = agent_runs
                                    .finish(
                                        run_id,
                                        codegg_core::agent_run::AgentRunTerminalOutcome::Failed,
                                        None,
                                        Some("submission".into()),
                                        Some(error.to_string()),
                                    )
                                    .await;
                            }
                        }
                        return Err(ToolError::Execution(error.to_string()));
                    }
                };
                let durable_ids = durable
                    .as_ref()
                    .map(|(task_id, run_id, _)| (task_id.clone(), run_id.clone()));
                // Durable subscription before reporting acceptance. A retried
                // spawn reuses the same invocation key, so it re-subscribes
                // the same job instead of creating a second notice.
                if let Some((_, _, delegation_key)) = durable.as_ref() {
                    self.subscribe_delegated_notice(
                        &submitted.job_id,
                        delegation_key,
                        &notification_workspace_id,
                        ctx,
                    )
                    .await?;
                }
                if let Some((_, run_id, _)) = durable {
                    if let Some(agent_runs) = self.agent_runs.clone() {
                        agent_runs
                            .attach_job(&run_id, submitted.job_id.clone())
                            .await
                            .map_err(|e| ToolError::Execution(e.to_string()))?;
                    }
                }
                let task_id = submitted
                    .job_id
                    .as_str()
                    .bytes()
                    .take(8)
                    .fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u64));
                self.store
                    .lock()
                    .await
                    .create_task_with_id(
                        task_id,
                        description,
                        input["prompt"].as_str().unwrap_or_default().to_string(),
                        input["agent"]
                            .as_str()
                            .unwrap_or(crate::agent::names::GENERAL)
                            .to_string(),
                        self.parent_session_id.clone(),
                        input["allowed_paths"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        Vec::new(),
                    )
                    .await;
                let _ = (task_id, &submitted);
                if let Some((durable_task_id, durable_run_id)) = durable_ids {
                    return Ok(format!(
                        "Task queued\nTask: {}\nRun: {}\nStatus: queued\nPlacement rationale: {}",
                        durable_task_id,
                        durable_run_id,
                        placement_rationale(&placement),
                    ));
                }
                return Ok(format!(
                    "Task queued\nPlacement rationale: {}",
                    placement_rationale(&placement)
                ));
            }

            if explicit_placement_requires_durable_scheduler(&placement) {
                return Err(ToolError::Execution(
                    "explicit placement requires the durable scheduler placement authority".into(),
                ));
            }

            let task_id = self
                .store
                .lock()
                .await
                .create_task(
                    description.clone(),
                    prompt.clone(),
                    agent.clone(),
                    self.parent_session_id.clone(),
                    denied_tools.clone(),
                    allowed_paths.clone(),
                )
                .await;

            if let Some(ref spawner) = self.spawner {
                // Parent sandbox ceiling comes from the captured batch
                // snapshot threaded through ToolExecutionContext. Approval
                // mode never mutates it; unknown/missing defaults to
                // WorkspaceWrite (never FullHost).
                let parent_sandbox = ctx
                    .and_then(|c| c.sandbox_profile.as_deref())
                    .and_then(codegg_core::approval::SandboxProfile::parse)
                    .unwrap_or(codegg_core::approval::SandboxProfile::WorkspaceWrite);
                let req = SubAgentRequest {
                    task_id,
                    child_instance_id: String::new(),
                    originating_turn_id: self.parent_turn_id.clone(),
                    run_id: None,
                    description: description.clone(),
                    prompt,
                    agent,
                    parent_id: self.parent_session_id.clone(),
                    parent_run_id: self.parent_run_id.clone(),
                    denied_tools,
                    allowed_paths,
                    depth: self.depth + 1,
                    max_tool_calls: None,
                    max_wall_clock_secs: spawn_wall_clock_secs,
                    parent_model: child_model,
                    workspace_root: if self.remote_execution.is_some() {
                        None
                    } else {
                        self.workspace_root.clone()
                    },
                    default_working_directory: if self.remote_execution.is_some() {
                        None
                    } else {
                        self.default_working_directory
                            .as_ref()
                            .and_then(|path| {
                                self.workspace_root
                                    .as_ref()
                                    .and_then(|root| path.strip_prefix(root).ok())
                            })
                            .filter(|path| !path.as_os_str().is_empty())
                            .map(std::path::Path::to_path_buf)
                    },
                    remote_execution: self.remote_execution.clone(),
                    workspace_id: self.workspace_id.clone(),
                    workspace_locks: self.workspace_locks.clone(),
                    parent_sandbox_profile: Some(parent_sandbox),
                    parent_approval_mode,
                    // Inherit parent by default; worker narrows for
                    // read-only/shared paths and enforces the ceiling.
                    sandbox_profile: None,
                    // A nested subagent inherits the
                    // parent's process admission policy, so it can never be
                    // handed a wider profile than its parent.
                    process_admission: if self.remote_execution.is_some() {
                        None
                    } else {
                        ctx.and_then(|c| c.process_admission.clone())
                    },
                    // Forward the parent's checkout
                    // writer fence. The nested child inherits the parent's
                    // workspace root, which for a delegated run IS the
                    // managed checkout; dropping the fence here left the
                    // child writing into the shared checkout without
                    // taking the writer permit, overlapping the group
                    // sibling that holds it.
                    writer_fence: if self.remote_execution.is_some() {
                        None
                    } else {
                        self.inherited_writer_fence(ctx)
                    },
                    // The nested child runs on behalf of
                    // the same actor as this execution, so it carries the
                    // same trusted attribution. The nested child has no turn
                    // of its own to resolve an actor from.
                    execution_audit: ctx.and_then(|c| c.execution_audit().cloned()),
                };
                if let (Some(notifications), Some(parent_session)) = (
                    self.job_notifications.clone(),
                    self.parent_session_id.clone(),
                ) {
                    let notice_job_id = codegg_core::jobs::JobId::new_unchecked(format!(
                        "legacy-subagent-{}",
                        uuid::Uuid::new_v4()
                    ));
                    let turn_id = self
                        .parent_turn_id
                        .as_deref()
                        .filter(|turn_id| !turn_id.is_empty());
                    notifications
                        .subscribe(
                            &notice_job_id,
                            crate::scheduler::job_notifications::DELEGATED_JOB_KIND,
                            &parent_session,
                            turn_id,
                            &format!("legacy-subagent:invoke:{}", notice_job_id.as_str()),
                        )
                        .await
                        .map_err(|e| {
                            ToolError::Execution(format!(
                                "failed to subscribe legacy subagent notice: {e}"
                            ))
                        })?;
                    spawner
                        .send_async_with_notice(
                            req,
                            notifications,
                            notice_job_id,
                            parent_session,
                            self.parent_turn_id.clone(),
                        )
                        .await
                        .map_err(|e| {
                            ToolError::Execution(format!("failed to queue subagent: {}", e))
                        })?;
                } else {
                    spawner.send_async(req).await.map_err(|e| {
                        ToolError::Execution(format!("failed to queue subagent: {}", e))
                    })?;
                }

                self.store
                    .lock()
                    .await
                    .update_status(task_id, TaskStatus::Running)
                    .await;

                Ok(format!(
                    "<task_result>\nSubagent spawned for task: {}\nTask ID: {}\nStatus: running\nPlacement rationale: {}\nParent session: {}\n</task_result>",
                    description,
                    task_id,
                    placement_rationale(&placement),
                    self.parent_session_id.as_deref().unwrap_or("none")
                ))
            } else {
                self.store
                    .lock()
                    .await
                    .set_result(
                        task_id,
                        "Subagent spawner not configured - task queued but not executed"
                            .to_string(),
                    )
                    .await;

                Ok(format!(
                    "<task_result>\nSubagent queued for task: {}\nTask ID: {}\nStatus: pending (no spawner configured)\nParent session: {}\n</task_result>",
                    description,
                    task_id,
                    self.parent_session_id.as_deref().unwrap_or("none")
                ))
            }
        }
    }
}

fn no_progress_warning(
    terminal: bool,
    live_attached: bool,
    no_progress_seconds: Option<u64>,
    transcript_state: &str,
) -> Option<String> {
    if terminal || live_attached {
        return None;
    }
    let age = no_progress_seconds?;
    if age < 60 {
        return None;
    }
    Some(format!(
        "No progress warning: no visible child activity or live loop for {age}s; the child may be stalled or not started (transcript_state={transcript_state})"
    ))
}

#[cfg(test)]
mod identity_tests {
    use super::next_durable_depth;

    #[test]
    fn durable_depth_enforces_last_allowed_level() {
        assert_eq!(next_durable_depth(None, 1), Ok(1));
        assert_eq!(next_durable_depth(Some(1), 2), Ok(2));
        assert!(next_durable_depth(Some(2), 2).is_err());
    }
}

fn parse_join_policy(value: &str) -> Result<RunJoinPolicy, ToolError> {
    match value {
        "all" => Ok(RunJoinPolicy::All),
        "any_successful" => Ok(RunJoinPolicy::AnySuccessful),
        "first_completed" => Ok(RunJoinPolicy::FirstCompleted),
        "detached" => Ok(RunJoinPolicy::Detached),
        other => Err(ToolError::Execution(format!(
            "unknown join_policy '{other}'"
        ))),
    }
}

/// Parse the placement request, returning the child's own placement when it
/// has one and the group's otherwise, in the **parsed** form: the caller
/// writes back a canonical value, the shared narrowing is applied, and the
/// nested spawn reads exactly what the parser accepts.
///
/// The shared profile is opt-in and platform-gated: a platform with no native
/// containment evidence refuses it here, naming the missing evidence rather
/// than degrading to a profile that was never qualified. A placement that
/// cannot be honoured is an **error**, not a silent `Auto`.
fn effective_child_placement(
    effective_placement: Option<&str>,
    group_id: &str,
    worktree_id: Option<&str>,
) -> Result<codegg_core::run_placement::RunPlacement, ToolError> {
    parse_run_placement(effective_placement, Some(group_id), worktree_id)
}

fn parse_run_placement(
    placement: Option<&str>,
    group_id: Option<&str>,
    worktree_id: Option<&str>,
) -> Result<codegg_core::run_placement::RunPlacement, ToolError> {
    if worktree_id.is_some() && placement != Some("existing_managed_read_only") {
        return Err(ToolError::Execution(
            "worktree_id is only valid with placement=existing_managed_read_only".into(),
        ));
    }
    match placement {
        None | Some("auto") => Ok(codegg_core::run_placement::RunPlacement::Auto),
        Some("isolated_new") => Ok(codegg_core::run_placement::RunPlacement::IsolatedNew),
        Some("serialized_shared") => {
            let availability = codegg_core::run_placement::shared_checkout_availability();
            if !availability.is_available() {
                return Err(ToolError::Execution(format!(
                    "the shared checkout profile is unavailable: {}",
                    availability
                        .reason()
                        .unwrap_or("this platform has no native containment evidence")
                )));
            }
            let raw = group_id.ok_or_else(|| {
                ToolError::Execution(
                    "placement=serialized_shared requires the group_id of the group to share"
                        .into(),
                )
            })?;
            let group_id = AgentRunGroupId::parse(raw).map_err(|error| {
                ToolError::Execution(format!("invalid group_id for a shared placement: {error}"))
            })?;
            Ok(codegg_core::run_placement::RunPlacement::SerializedShared { group_id })
        }
        Some("existing_managed_read_only") => {
            let raw = worktree_id.ok_or_else(|| {
                ToolError::Execution(
                    "placement=existing_managed_read_only requires worktree_id".into(),
                )
            })?;
            let worktree_id = codegg_core::identity::WorktreeId::parse(raw)
                .map_err(|error| ToolError::Execution(format!("invalid worktree_id: {error}")))?;
            Ok(codegg_core::run_placement::RunPlacement::ExistingManagedReadOnly { worktree_id })
        }
        Some(other) => Err(ToolError::Execution(format!("unknown placement '{other}'"))),
    }
}

fn placement_rationale(placement: &codegg_core::run_placement::RunPlacement) -> &'static str {
    match placement {
        codegg_core::run_placement::RunPlacement::Auto => {
            "auto keeps the configured scheduler default because no alternate checkout was directed"
        }
        codegg_core::run_placement::RunPlacement::IsolatedNew => {
            "a new managed checkout keeps independent edits isolated"
        }
        codegg_core::run_placement::RunPlacement::SerializedShared { .. } => {
            "the deliberately selected group checkout remains process-restricted"
        }
        codegg_core::run_placement::RunPlacement::ExistingManagedReadOnly { .. } => {
            "the exact existing managed checkout is leased exclusively for read-only inspection"
        }
    }
}

fn placement_schema_description(advisor_enabled: bool) -> &'static str {
    if advisor_enabled {
        "Conservative placement guide: use auto unless the user directs another checkout strategy; use isolated_new for independent edits when isolation is requested; use existing_managed_read_only only for user-directed inspection when the exact per-child worktree_id is known; use serialized_shared only for a deliberately created supported group. Existing read-only placement takes an exclusive run-owned lease and exposes only read/list/glob, refusing occupied, dirty, foreign, unmanaged or unavailable targets. Serialized shared denies process-class tools. Placement never enables Cargo cache reuse or shared target directories."
    } else {
        "Placement strategy: auto (the compatible default), isolated_new, serialized_shared, or existing_managed_read_only. Existing managed placement requires an exact WorktreeId and remains read-only; invalid or unavailable targets refuse without fallback. Serialized sharing remains limited to its supported profile."
    }
}

fn explicit_placement_requires_durable_scheduler(
    placement: &codegg_core::run_placement::RunPlacement,
) -> bool {
    !matches!(placement, codegg_core::run_placement::RunPlacement::Auto)
}

#[derive(Default)]
struct GroupMemberProgress {
    turn_count: Option<u64>,
    last_child_tool_call_age_secs: Option<u64>,
    no_progress_seconds: Option<u64>,
    stall_warning: Option<String>,
}

/// Bounded per-member progress, using the same transcript windows and
/// stall threshold as `task get`.
async fn group_member_progress(
    tool: &TaskTool,
    summary: &AgentRunGroupSummary,
) -> Vec<GroupMemberProgress> {
    let mut progress = Vec::with_capacity(summary.members.len());
    for member in &summary.members {
        progress.push(member_progress_snapshot(tool, member).await);
    }
    progress
}

async fn member_progress_snapshot(
    tool: &TaskTool,
    member: &codegg_core::agent_run_group::AgentRunGroupMemberSummary,
) -> GroupMemberProgress {
    let live_attached = match &tool.run_control {
        Some(control) => control.is_live(&member.run_id).await,
        None => false,
    };
    let mut turn_count: Option<u64> = None;
    let mut last_child_tool_call_age_secs: Option<u64> = None;
    let mut newest_visible_at: Option<i64> = None;
    let mut transcript_state = "unavailable";
    if let Some(store) = tool.transcript_store.clone() {
        match store.read(&member.run_id, 0, 1).await {
            Ok(codegg_core::agent_run_transcript::AgentRunTranscriptRead::Present(page)) => {
                if page.total_entries == 0 {
                    transcript_state = "empty";
                } else {
                    let window = page
                        .total_entries
                        .min(codegg_core::agent_run_transcript::MAX_TRANSCRIPT_READ_LIMIT as i64);
                    let from = page.total_entries.saturating_sub(window);
                    match store.read(&member.run_id, from, window as usize).await {
                        Ok(codegg_core::agent_run_transcript::AgentRunTranscriptRead::Present(
                            tail,
                        )) => {
                            transcript_state = "present";
                            let mut visible_turns = 0u64;
                            for entry in &tail.entries {
                                let is_system_prompt = entry.role
                                    == codegg_core::agent_run_transcript::TranscriptRole::Internal
                                    || (entry.ordinal == 0
                                        && entry.kind
                                            == codegg_core::agent_run_transcript::TranscriptKind::ModelMessage);
                                if is_system_prompt {
                                    continue;
                                }
                                newest_visible_at =
                                    Some(newest_visible_at.map_or(entry.created_at, |current| {
                                        current.max(entry.created_at)
                                    }));
                                if entry.kind
                                    == codegg_core::agent_run_transcript::TranscriptKind::ModelMessage
                                {
                                    visible_turns += 1;
                                }
                            }
                            turn_count = Some(visible_turns);
                            for entry in tail.entries.iter().rev() {
                                if entry.kind
                                    == codegg_core::agent_run_transcript::TranscriptKind::ToolCall
                                {
                                    last_child_tool_call_age_secs = age_secs(entry.created_at);
                                    break;
                                }
                            }
                        }
                        Ok(codegg_core::agent_run_transcript::AgentRunTranscriptRead::Absent) => {
                            transcript_state = "absent";
                        }
                        Err(_) => {}
                    }
                }
            }
            Ok(codegg_core::agent_run_transcript::AgentRunTranscriptRead::Absent) => {
                transcript_state = "absent";
            }
            Err(_) => {}
        }
    }
    let run_started_age_secs = match &tool.agent_runs {
        Some(store) => match store.get_run(&member.run_id).await {
            Ok(Some(run)) => run.started_at.and_then(age_secs),
            _ => None,
        },
        None => None,
    };
    let no_progress_seconds = newest_visible_at
        .and_then(age_secs)
        .or(run_started_age_secs);
    let stall_warning = no_progress_warning(
        member.status.is_terminal(),
        live_attached,
        no_progress_seconds,
        transcript_state,
    );
    GroupMemberProgress {
        turn_count,
        last_child_tool_call_age_secs,
        no_progress_seconds,
        stall_warning,
    }
}

fn format_group_summary(
    summary: &AgentRunGroupSummary,
    timed_out: bool,
    rejected: &[String],
    progress: &[GroupMemberProgress],
) -> String {
    let mut lines = vec![
        format!("Group: {}", summary.group.group_id),
        format!("Status: {}", summary.group.status.as_str()),
        format!("Policy: {}", summary.group.join_policy.as_str()),
        format!(
            "Members: {} (successful {}, failed {}, active {})",
            summary.members.len(),
            summary.successful,
            summary.failed,
            summary.active
        ),
    ];
    if timed_out {
        lines.push("Timed out: true (group remains active)".into());
    }
    if let Some(winner) = &summary.group.winner_run_id {
        lines.push(format!("Winner: {winner}"));
    }
    for (index, member) in summary.members.iter().enumerate() {
        let member_progress = progress.get(index);
        let turn_count = member_progress
            .and_then(|value| value.turn_count)
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let last_tool_age = member_progress
            .and_then(|value| value.last_child_tool_call_age_secs)
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let no_progress = member_progress
            .and_then(|value| value.no_progress_seconds)
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        lines.push(format!(
            "- {}: {}{}, turn_count={turn_count}, last_child_tool_call_age_secs={last_tool_age}, no_progress_seconds={no_progress}",
            member.run_id,
            member.status.as_str(),
            member
                .result_ref
                .as_deref()
                .map(|value| format!(", result {value}"))
                .unwrap_or_default()
        ));
        if let Some(warning) = member_progress.and_then(|value| value.stall_warning.as_deref()) {
            lines.push(format!("  {warning}"));
        }
    }
    if !rejected.is_empty() {
        lines.push(format!("Rejected children: {}", rejected.len()));
    }
    lines.join("\n")
}

fn delegation_key(call_identity: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"agent-delegation-v3");
    hasher.update([0]);
    hasher.update(call_identity.as_bytes());
    hasher.update([0]);
    hasher.update(b"spawn");
    format!("agent-delegation-{:x}", hasher.finalize())
}

fn spawn_request_fingerprint(
    agent: &str,
    description: &str,
    prompt: &str,
    allowed_paths: &[String],
    parent_run_id: Option<&AgentRunId>,
    shared_scratch: &[codegg_core::agent_run::SharedScratchGrant],
    placement: &codegg_core::run_placement::RunPlacement,
    denied_tools: &[String],
) -> String {
    let mut normalized_paths = allowed_paths.to_vec();
    normalized_paths.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"spawn-request-v2");
    hasher.update(serde_json::to_vec(placement).unwrap_or_default());
    for value in [agent, description, prompt] {
        hasher.update((value.len() as u64).to_le_bytes());
        hasher.update(value.as_bytes());
    }
    if let Some(parent_run_id) = parent_run_id {
        hasher.update(parent_run_id.to_string().as_bytes());
    }
    for path in normalized_paths {
        hasher.update((path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
    }
    let mut denied_tools = denied_tools.to_vec();
    denied_tools.sort();
    denied_tools.dedup();
    for tool in denied_tools {
        hasher.update((tool.len() as u64).to_le_bytes());
        hasher.update(tool.as_bytes());
    }
    let mut grants = shared_scratch.to_vec();
    grants.sort_by(|left, right| {
        left.alias
            .to_ascii_lowercase()
            .cmp(&right.alias.to_ascii_lowercase())
            .then_with(|| left.scratch_id.cmp(&right.scratch_id))
    });
    for grant in grants {
        hasher.update(grant.scratch_id.as_str().as_bytes());
        hasher.update([0]);
        hasher.update(grant.alias.to_ascii_lowercase().as_bytes());
        hasher.update([0]);
    }
    format!("spawn-request-{:x}", hasher.finalize())
}

fn parse_shared_scratch_grants(
    value: &serde_json::Value,
) -> Result<Vec<codegg_core::agent_run::SharedScratchGrant>, ToolError> {
    let Some(values) = value.as_array() else {
        if value.is_null() {
            return Ok(Vec::new());
        }
        return Err(ToolError::Execution(
            "shared_scratch must be an array".into(),
        ));
    };
    if values.len() > 8 {
        return Err(ToolError::Execution(
            "shared_scratch exceeds the 8-resource limit".into(),
        ));
    }
    let mut grants = Vec::with_capacity(values.len());
    let mut aliases = std::collections::HashSet::new();
    let mut env_keys = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    for value in values {
        let id = value["id"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("shared_scratch entries require an id".into()))?;
        let scratch_id = codegg_core::identity::ScratchId::parse(id)
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        let alias = value["alias"].as_str().ok_or_else(|| {
            ToolError::Execution("shared_scratch entries require an alias".into())
        })?;
        if alias.is_empty()
            || alias.len() > 32
            || !alias
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            || !aliases.insert(alias.to_ascii_lowercase())
            || !env_keys.insert(alias.to_ascii_uppercase().replace('-', "_"))
            || !ids.insert(scratch_id.clone())
        {
            return Err(ToolError::Execution(
                "shared_scratch aliases must be unique bounded ASCII names and ids cannot repeat"
                    .into(),
            ));
        }
        grants.push(codegg_core::agent_run::SharedScratchGrant {
            scratch_id,
            alias: alias.to_owned(),
        });
    }
    Ok(grants)
}

fn resolve_call_identity(input: &serde_json::Value, ctx: Option<&ToolExecutionContext>) -> String {
    let candidate = input["idempotency_key"]
        .as_str()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            ctx.and_then(|ctx| ctx.invocation_key.as_deref())
                .filter(|value| !value.is_empty())
        });
    let value = candidate
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("legacy-{}", uuid::Uuid::new_v4()));
    if value.len() <= 256 {
        value
    } else {
        format!("identity-digest-{:x}", Sha256::digest(value.as_bytes()))
    }
}

fn authority_digest(denied_tools: &[String], allowed_paths: &[String]) -> String {
    let mut hasher = Sha256::new();
    for value in denied_tools.iter().chain(allowed_paths.iter()) {
        hasher.update(value.as_bytes());
        hasher.update([0]);
    }
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The nested dispatch inherits the parent's fence.
    ///
    /// The containment-only fence the worker used to substitute can never take
    /// the writer permit, so a nested child that inherited the parent's
    /// *managed* checkout under that fallback wrote into the shared checkout
    /// while a group sibling held the permit. The fence travels with the
    /// dispatch instead.
    ///
    /// The wiring — that the `SubAgentRequest` really carries this value —
    /// is owned by the static guard
    /// `scripts/check_writer_fence_completeness.py`; this test owns the
    /// resolution.
    #[test]
    fn the_nested_dispatch_inherits_the_parents_writer_fence() {
        let fence: crate::tool::writer_fence::SharedWriterFence =
            Arc::new(crate::tool::writer_fence::WorkspaceWriterFence::new(
                std::path::PathBuf::from("/tmp/codegg-c009-parent-checkout"),
            ));

        let mut context = ToolExecutionContext::with_backend(crate::tool::ToolBackendKind::Native);
        context.writer_fence = Some(fence.clone());

        let tool = TaskTool::default();
        assert!(
            tool.inherited_writer_fence(Some(&context)).is_some(),
            "the execution context's fence must reach the nested dispatch"
        );
        assert!(
            tool.inherited_writer_fence(None).is_none(),
            "a dispatch with no fence available must not invent one"
        );

        let bound = tool.clone().with_writer_fence(Some(fence));
        assert!(
            bound.inherited_writer_fence(None).is_some(),
            "a tool bound to a fence must use it when the context carries none"
        );
    }

    /// The group-level placement must reach the
    /// child.
    ///
    /// It used to be computed and then discarded, so the nested spawn re-read
    /// `input["placement"]`, found the key absent, and parsed `Auto` — the
    /// documented group-level form was inert.
    #[test]
    fn the_group_level_placement_reaches_the_child() {
        let group_id = AgentRunGroupId::new();

        // The group's placement, with no placement on the child.
        let placement =
            effective_child_placement(Some("auto"), group_id.to_string().as_str(), None)
                .expect("the group's auto placement resolves");
        assert_eq!(
            placement,
            codegg_core::run_placement::RunPlacement::Auto,
            "a group with no shared placement leaves the child on the default profile",
        );

        // The child's own placement wins over the group's.
        let placement =
            effective_child_placement(Some("isolated_new"), group_id.to_string().as_str(), None)
                .expect("the child's own placement resolves");
        assert_eq!(
            placement,
            codegg_core::run_placement::RunPlacement::IsolatedNew,
            "the child's own placement is not overridden by the group's",
        );

        // A placement that cannot be honoured is an error, never a silent
        // `Auto`.
        let error =
            effective_child_placement(Some("not_a_placement"), group_id.to_string().as_str(), None)
                .expect_err("an unknown placement must be refused");
        assert!(
            matches!(error, ToolError::Execution(_)),
            "the refusal must be typed, got {error:?}",
        );
    }

    #[test]
    fn existing_read_only_placement_requires_and_carries_each_child_worktree_id() {
        let worktree_id = codegg_core::identity::WorktreeId::new();
        let id = worktree_id.to_string();
        let placement = effective_child_placement(
            Some("existing_managed_read_only"),
            "unused-group",
            Some(&id),
        )
        .expect("a valid target ID resolves");
        assert_eq!(
            placement,
            codegg_core::run_placement::RunPlacement::ExistingManagedReadOnly { worktree_id }
        );
        assert!(effective_child_placement(
            Some("existing_managed_read_only"),
            "unused-group",
            None
        )
        .is_err());
        assert!(effective_child_placement(Some("auto"), "unused-group", Some(&id)).is_err());
    }

    #[test]
    fn placement_rationale_preserves_conservative_authority_boundaries() {
        use codegg_core::run_placement::RunPlacement;

        let auto = placement_rationale(&RunPlacement::Auto);
        assert!(auto.contains("configured scheduler default"));
        let isolated = placement_rationale(&RunPlacement::IsolatedNew);
        assert!(isolated.contains("edits"));
        let shared = placement_rationale(&RunPlacement::SerializedShared {
            group_id: AgentRunGroupId::new(),
        });
        assert!(shared.contains("process-restricted"));
        let existing = placement_rationale(&RunPlacement::ExistingManagedReadOnly {
            worktree_id: codegg_core::identity::WorktreeId::new(),
        });
        assert!(existing.contains("read-only inspection"));
        assert!(placement_schema_description(true).contains("Conservative placement guide"));
        assert!(!placement_schema_description(false).contains("Conservative placement guide"));
        assert!(placement_schema_description(false).contains("refuse without fallback"));
        assert!(![auto, isolated, shared, existing,]
            .iter()
            .any(|reason| reason.contains("cache")));
        assert!(!explicit_placement_requires_durable_scheduler(
            &RunPlacement::Auto
        ));
        assert!(explicit_placement_requires_durable_scheduler(
            &RunPlacement::IsolatedNew
        ));
    }

    /// The shared placement the group asked for
    /// reaches the child as the **parsed** form, carrying the group's
    /// identity.
    ///
    /// The shared profile is unavailable on a platform without native
    /// containment evidence, so this asserts the *rule* — the child's own
    /// placement wins, and an absent placement falls back to the group's —
    /// and the shared form is asserted where the platform supports it.
    #[test]
    fn the_shared_placement_carries_the_groups_identity() {
        let group_id = AgentRunGroupId::new();
        let parsed = effective_child_placement(
            Some("serialized_shared"),
            group_id.to_string().as_str(),
            None,
        );
        match parsed {
            Ok(placement) => {
                assert_eq!(
                    placement,
                    codegg_core::run_placement::RunPlacement::SerializedShared {
                        group_id: group_id.clone(),
                    },
                    "the shared placement must carry the group it is bound to",
                );
            }
            Err(error) => {
                // The shared profile is unavailable on a platform without
                // native containment evidence. The refusal is still the
                // contract: an unhonourable placement is an error, not a
                // silent `Auto`.
                assert!(
                    matches!(error, ToolError::Execution(_)),
                    "the refusal must be typed, got {error:?}",
                );
                assert!(
                    !codegg_core::run_placement::shared_checkout_availability().is_available(),
                    "the shared profile is only refused where it is unavailable",
                );
            }
        }
    }

    #[test]
    fn call_identity_prefers_explicit_key_then_context_then_fresh_legacy_key() {
        let mut context = ToolExecutionContext::with_backend(crate::tool::ToolBackendKind::Native);
        context.invocation_key = Some("provider-call-1".into());
        let input = serde_json::json!({
            "action": "message",
            "idempotency_key": "explicit-key"
        });
        assert_eq!(
            resolve_call_identity(&input, Some(&context)),
            "explicit-key"
        );

        let without_explicit = serde_json::json!({"action": "message"});
        assert_eq!(
            resolve_call_identity(&without_explicit, Some(&context)),
            "provider-call-1"
        );
        let first = resolve_call_identity(&without_explicit, None);
        let second = resolve_call_identity(&without_explicit, None);
        assert_ne!(first, second);
    }

    #[test]
    fn continuation_payload_preserves_parent_approval_mode() {
        use codegg_core::approval::ApprovalMode;
        let payload = codegg_core::jobs::JobPayload::SubagentRun {
            prompt: "p".into(),
            agent: "worker".into(),
            model: None,
            parent_id: None,
            denied_tools: vec![],
            allowed_paths: vec![],
            max_tool_calls: None,
            task_id: codegg_core::identity::AgentTaskId::new(),
            run_id: codegg_core::identity::AgentRunId::new(),
            delegation_key: "original".into(),
            base_commit: None,
            placement: Default::default(),
            default_working_directory: None,
            parent_approval_mode: Some(ApprovalMode::Yolo),
        };
        let continued = continuation_payload(payload, "continued".into())
            .expect("a delegated run payload is continuable");
        match continued {
            codegg_core::jobs::JobPayload::SubagentRun {
                delegation_key,
                parent_approval_mode,
                ..
            } => {
                assert_eq!(delegation_key, "continued");
                assert_eq!(parent_approval_mode, Some(ApprovalMode::Yolo));
            }
            _ => panic!("continuation must preserve the SubagentRun variant"),
        }
    }

    #[test]
    fn parent_approval_mode_comes_only_from_accepted_authorization() {
        use codegg_core::approval::{ApprovalMode, ExecutionPolicySnapshot, SandboxProfile};
        let mut context =
            crate::tool::ToolExecutionContext::with_backend(crate::tool::ToolBackendKind::Native);
        assert_eq!(parent_approval_mode_from_context(None), None);
        assert_eq!(parent_approval_mode_from_context(Some(&context)), None);
        context.execution_authorization =
            Some(crate::tool::authorization::ExecutionAuthorizationContext {
                snapshot: ExecutionPolicySnapshot::capture(
                    ApprovalMode::Yolo,
                    SandboxProfile::WorkspaceWrite,
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
                receipt: crate::permission::PermissionDecisionReceipt::allowed("test", None),
                command_preflight: None,
                scratch_scope: None,
            });
        assert_eq!(
            parent_approval_mode_from_context(Some(&context)),
            Some(ApprovalMode::Yolo)
        );
    }

    #[test]
    fn mine_only_workstream_board_filters_claims_and_their_edges() {
        use codegg_core::workstream_claim::ClaimActor;
        use codegg_protocol::projection::{
            AgentRunGroupSummaryProjection, AgentWorkstreamSnapshot, WorkstreamClaimProjection,
            WorkstreamDependencyProjection,
        };

        let actor = ClaimActor::Run(AgentRunId::new());
        let actor_id = match &actor {
            ClaimActor::Run(id) => id.to_string(),
            ClaimActor::Principal(_) => unreachable!(),
        };
        let other_id = AgentRunId::new().to_string();
        let claim = |claim_id: &str, owner_id: &str| WorkstreamClaimProjection {
            claim_id: claim_id.into(),
            project_id: "project-a".into(),
            workspace_id: "workspace-a".into(),
            group_id: "group-a".into(),
            kind: "path".into(),
            target: format!("src/{claim_id}.rs"),
            state: "claimed".into(),
            owner_kind: "run".into(),
            owner_id: owner_id.into(),
            version: 1,
            lease_generation: 1,
            lease_expires_at: None,
            note: None,
            instruction: None,
            updated_at: 1,
        };
        let mut board = AgentWorkstreamSnapshot {
            project_id: "project-a".into(),
            workspace_id: "workspace-a".into(),
            source_session_id: "session-a".into(),
            revision: 1,
            group: AgentRunGroupSummaryProjection::default(),
            members: vec![],
            claims: vec![claim("mine", &actor_id), claim("other", &other_id)],
            dependencies: vec![
                WorkstreamDependencyProjection {
                    claim_id: "mine".into(),
                    prerequisite_kind: "claim".into(),
                    prerequisite_id: "prereq-a".into(),
                    created_at: 1,
                },
                WorkstreamDependencyProjection {
                    claim_id: "other".into(),
                    prerequisite_kind: "claim".into(),
                    prerequisite_id: "prereq-b".into(),
                    created_at: 1,
                },
            ],
            unavailable_claim_ids: vec!["unavailable".into()],
            unavailable_member_run_ids: vec![],
            truncated: false,
            claims_truncated: false,
        };

        let visible = retain_mine_only_workstream_claims(&mut board, &actor);
        assert_eq!(visible, ["mine".to_owned()].into_iter().collect());
        assert_eq!(
            board
                .claims
                .iter()
                .map(|item| item.claim_id.as_str())
                .collect::<Vec<_>>(),
            ["mine"]
        );
        assert_eq!(board.dependencies.len(), 1);
        assert_eq!(board.dependencies[0].claim_id, "mine");
        assert!(board.unavailable_claim_ids.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unscoped_mine_only_board_lists_callers_claims() {
        async fn add_running_run(
            runs: &dyn codegg_core::agent_run::AgentRunStore,
            project_id: &ProjectId,
            workspace_id: &WorkspaceId,
            parent: Option<(&AgentRunId, &AgentTaskId)>,
            key: &str,
        ) -> (AgentTaskId, AgentRunId) {
            let task_id = AgentTaskId::new();
            let run_id = AgentRunId::new();
            runs.create_or_get(
                NewAgentTask {
                    task_id: task_id.clone(),
                    parent_task_id: parent.map(|(_, task)| task.clone()),
                    originating_session_id: "mine-only-session".into(),
                    originating_turn_id: None,
                    project_id: project_id.clone(),
                    repository_id: None,
                    workspace_id: workspace_id.clone(),
                    requested_agent: "worker".into(),
                    delegation_key: key.into(),
                    request_fingerprint: key.into(),
                    description: key.into(),
                },
                NewAgentRun {
                    run_id: run_id.clone(),
                    parent_run_id: parent.map(|(run, _)| run.clone()),
                    depth: if parent.is_some() { 2 } else { 1 },
                    workspace_id: workspace_id.clone(),
                    agent_name: "worker".into(),
                    agent_digest: None,
                    provider: "test".into(),
                    model: "test".into(),
                    authority_digest: "test".into(),
                    budget: AgentRunBudget::default(),
                    shared_scratch: Vec::new(),
                },
            )
            .await
            .expect("create the durable test run");
            runs.transition_task(&task_id, codegg_core::agent_run::AgentTaskStatus::Queued)
                .await
                .expect("queue the durable test task");
            for status in [
                codegg_core::agent_run::AgentRunStatus::Queued,
                codegg_core::agent_run::AgentRunStatus::Preparing,
                codegg_core::agent_run::AgentRunStatus::Running,
            ] {
                runs.transition(&run_id, status)
                    .await
                    .expect("advance the durable test run");
            }
            (task_id, run_id)
        }

        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory workstream database");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrate workstream database");
        let runs: Arc<dyn codegg_core::agent_run::AgentRunStore> = Arc::new(
            codegg_core::agent_run::SqliteAgentRunStore::new(pool.clone()),
        );
        let project_id = ProjectId::new();
        let workspace_id = WorkspaceId::new();
        let (owner_task_id, owner_run_id) =
            add_running_run(runs.as_ref(), &project_id, &workspace_id, None, "owner").await;
        let (_, member_run_id) = add_running_run(
            runs.as_ref(),
            &project_id,
            &workspace_id,
            Some((&owner_run_id, &owner_task_id)),
            "member",
        )
        .await;
        let groups = AgentRunGroupService::with_pool(runs.clone(), pool.clone());
        let group_id = AgentRunGroupId::new();
        groups
            .create(NewAgentRunGroup {
                group_id: group_id.clone(),
                root_run_id: owner_run_id.clone(),
                owner_run_id: owner_run_id.clone(),
                owner: AgentRunGroupOwner::Run {
                    run_id: owner_run_id.clone(),
                },
                member_run_ids: vec![member_run_id.clone()],
                join_policy: RunJoinPolicy::All,
                cancel_remaining_on_satisfaction: false,
                idempotency_key: "mine-only-group".into(),
            })
            .await
            .expect("create the owner's group");
        let claims = codegg_core::workstream_claim::WorkstreamClaimStore::new(pool.clone());
        let own_claim = claims
            .claim(codegg_core::workstream_claim::NewWorkstreamClaim {
                project_id: project_id.clone(),
                workspace_id: workspace_id.clone(),
                group_id: group_id.clone(),
                actor: codegg_core::workstream_claim::ClaimActor::Run(owner_run_id.clone()),
                target: codegg_core::workstream_claim::ClaimTarget::Path("src/owned.rs".into()),
                idempotency_key: "mine-only-owned".into(),
                lease_expires_at: None,
                note: None,
                instruction: None,
            })
            .await
            .expect("create the caller's claim");
        let peer_claim = claims
            .claim(codegg_core::workstream_claim::NewWorkstreamClaim {
                project_id,
                workspace_id,
                group_id,
                actor: codegg_core::workstream_claim::ClaimActor::Run(member_run_id),
                target: codegg_core::workstream_claim::ClaimTarget::Path("src/peer.rs".into()),
                idempotency_key: "mine-only-peer".into(),
                lease_expires_at: None,
                note: None,
                instruction: None,
            })
            .await
            .expect("create the peer's claim");
        let tool = TaskTool::default()
            .with_agent_run_store(runs)
            .with_run_group_service(Some(groups))
            .with_workstream_claim_store(Some(claims))
            .with_run_owner(owner_run_id);
        let schema = tool.parameters();
        let group_id_description = schema["properties"]["group_id"]["description"]
            .as_str()
            .expect("group_id description");
        assert!(group_id_description.contains("action=board with mine_only:true"));

        let output = tool
            .execute(serde_json::json!({"action": "board", "mine_only": true}))
            .await
            .expect("mine_only board without group_id");
        let board: serde_json::Value = serde_json::from_str(&output).expect("board JSON");
        let claim_ids = board["claims"]
            .as_array()
            .expect("claims list")
            .iter()
            .map(|claim| claim["claim_id"].as_str().expect("claim id").to_owned())
            .collect::<Vec<_>>();
        assert_eq!(board["mine_only"], true);
        assert_eq!(claim_ids, [own_claim.claim_id.to_string()]);
        assert!(!claim_ids.contains(&peer_claim.claim_id.to_string()));
    }

    #[test]
    fn claim_lease_defaults_to_one_hour_and_enforces_the_24_hour_ceiling() {
        assert_eq!(
            claim_lease_deadline(&serde_json::json!({}), 1_000).unwrap(),
            3_601_000
        );
        assert_eq!(
            claim_lease_deadline(&serde_json::json!({"lease_seconds": 86400}), 1_000).unwrap(),
            86_401_000
        );
        for value in [
            serde_json::json!({"lease_seconds": 0}),
            serde_json::json!({"lease_seconds": 86401}),
            serde_json::json!({"lease_seconds": -1}),
            serde_json::json!({"lease_seconds": 1.5}),
        ] {
            assert!(claim_lease_deadline(&value, 1_000).is_err());
        }
    }

    #[test]
    fn task_tool_exposes_bounded_coordination_actions_without_handoff_control() {
        let parameters = TaskTool::default().parameters();
        let actions = parameters["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>();
        assert_eq!(
            actions,
            vec![
                "scratch_create",
                "scratch_revoke",
                "spawn",
                "converge",
                "convergence_status",
                "convergence_decide",
                "convergence_cancel",
                "spawn_many",
                "create_group",
                "status",
                "get",
                "message",
                "interrupt",
                "wait",
                "cancel",
                "continue",
                "status_group",
                "wait_group",
                "cancel_group",
                "board",
                "claim",
                "release_claim",
                "complete_claim",
                "block_claim",
                "unblock_claim",
                "request_handoff",
            ]
        );
        assert_eq!(parameters["properties"]["lease_seconds"]["default"], 3600);
        assert_eq!(parameters["properties"]["lease_seconds"]["maximum"], 86400);
        assert_eq!(parameters["properties"]["note"]["maxLength"], 512);
        assert_eq!(parameters["properties"]["prerequisites"]["maxItems"], 32);
        assert_eq!(
            parameters["properties"]["prerequisites"]["items"]["properties"]["kind"]["enum"],
            serde_json::json!(["claim", "run"])
        );
        assert!(parameters["properties"]["mine_only"].is_object());
        assert_eq!(
            parameters["properties"]["wall_clock_timeout_secs"]["minimum"],
            1200
        );
        assert_eq!(
            parameters["properties"]["wall_clock_timeout_secs"]["type"],
            "integer"
        );
    }

    #[test]
    fn task_schema_distinguishes_task_run_and_group_identifiers() {
        let schema = TaskTool::default().parameters();
        let task_id = &schema["properties"]["task_id"];
        assert_eq!(task_id["anyOf"][0]["type"], "string");
        assert_eq!(task_id["anyOf"][1]["type"], "integer");
        assert!(task_id["description"]
            .as_str()
            .unwrap()
            .contains("action=get"));
        assert!(schema["properties"]["run_id"]["description"]
            .as_str()
            .unwrap()
            .contains("AgentRunId"));
        assert!(schema["properties"]["group_id"].is_object());
        assert!(!schema["properties"]["action"]["description"]
            .as_str()
            .unwrap()
            .contains("status (get alias)"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn non_spawnable_agent_is_refused_before_task_or_run_creation() {
        use codegg_core::agent_run::InMemoryAgentRunStore;

        let runs: Arc<dyn AgentRunStore> = Arc::new(InMemoryAgentRunStore::new());
        let tool = TaskTool::new(
            Arc::new(Mutex::new(TaskStore::new())),
            None,
            Some("roster-refusal".into()),
            Vec::new(),
        )
        .with_agent_run_store(runs.clone())
        .with_spawnable_agents(vec!["general".into(), "research".into()]);

        let schema = tool.parameters();
        assert_eq!(
            schema["properties"]["agent"]["enum"],
            serde_json::json!(["general", "research"]),
            "the model schema exposes exactly the configured spawnable set"
        );

        let error = tool
            .execute(serde_json::json!({
                "action": "spawn",
                "agent": "plan",
                "description": "must be refused",
                "prompt": "do not create a run"
            }))
            .await
            .expect_err("a selectable-only agent is not spawnable");
        assert!(
            matches!(error, ToolError::Permission(_)),
            "roster refusal is typed as a permission error, got {error:?}"
        );
        assert!(
            tool.store.lock().await.tasks.lock().await.is_empty(),
            "the refusal precedes task-row creation"
        );
        assert!(
            runs.list_by_session("roster-refusal")
                .await
                .expect("query durable runs")
                .is_empty(),
            "the refusal precedes durable AgentRun creation"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_unconfigured_roster_advertises_nothing_and_refuses_nothing() {
        let tool = TaskTool::new(
            Arc::new(Mutex::new(TaskStore::new())),
            None,
            Some("roster-unconfigured".into()),
            Vec::new(),
        );

        let schema = tool.parameters();
        assert!(
            schema["properties"]["agent"].get("enum").is_none(),
            "an unconfigured roster must not emit an empty enum: {}",
            schema["properties"]["agent"]
        );

        let result = tool
            .execute(serde_json::json!({
                "action": "spawn",
                "agent": "general",
                "description": "no spawner is attached",
                "prompt": "do not execute"
            }))
            .await;
        assert!(
            result.is_ok(),
            "an unconfigured roster must not refuse the spawn: {result:?}"
        );
    }

    #[test]
    fn identical_spawn_payloads_are_distinguished_by_call_identity() {
        let first = delegation_key("call-a");
        let second = delegation_key("call-b");
        assert_ne!(first, second);
        assert_eq!(delegation_key("call-a"), delegation_key("call-a"));
        assert_eq!(
            spawn_request_fingerprint(
                "general",
                "same description",
                "same prompt",
                &["src".into()],
                None,
                &[],
                &codegg_core::run_placement::RunPlacement::Auto,
                &[],
            ),
            spawn_request_fingerprint(
                "general",
                "same description",
                "same prompt",
                &["src".into()],
                None,
                &[],
                &codegg_core::run_placement::RunPlacement::Auto,
                &[],
            )
        );
    }

    #[test]
    fn delegation_identity_excludes_request_body() {
        assert_eq!(
            delegation_key("accepted-call"),
            delegation_key("accepted-call")
        );
        assert_ne!(
            delegation_key("accepted-call"),
            delegation_key("other-call")
        );
        assert_ne!(
            spawn_request_fingerprint(
                "general",
                "description-a",
                "prompt",
                &[],
                None,
                &[],
                &codegg_core::run_placement::RunPlacement::Auto,
                &[]
            ),
            spawn_request_fingerprint(
                "general",
                "description-b",
                "prompt",
                &[],
                None,
                &[],
                &codegg_core::run_placement::RunPlacement::Auto,
                &[]
            )
        );
    }

    // ── The delegated run's durable terminal notice ────────────────────────

    use crate::scheduler::job_notifications::{JobCompletionDisposition, JobNotificationService};
    use codegg_core::jobs::JobId;
    use codegg_core::workspace::WorkspaceId;

    fn parent_tool(service: Arc<JobNotificationService>) -> TaskTool {
        TaskTool::new(
            Arc::new(Mutex::new(TaskStore::new())),
            None,
            Some("sess-parent".to_string()),
            Vec::new(),
        )
        .with_project_context(None, None, Some("turn-parent".to_string()))
        .with_job_notifications(Some(service))
    }

    fn parent_context() -> ToolExecutionContext {
        let mut context = ToolExecutionContext::with_backend(crate::tool::ToolBackendKind::Native);
        context.session_id = Some("sess-parent".to_string());
        context.turn_id = Some("turn-parent".to_string());
        context.origin_principal = Some("principal-parent".to_string());
        context
    }

    /// The subscription must carry the owner the plan names, so the notice
    /// lands in the parent's session and no one else's.
    #[tokio::test(flavor = "current_thread")]
    async fn the_delegated_subscription_records_the_agreed_owner() {
        let service = Arc::new(JobNotificationService::new());
        let tool = parent_tool(service.clone());
        let job_id = JobId::new_unchecked("job-c001-owner");
        let workspace_id = WorkspaceId::new_unchecked("ws-c001");

        tool.subscribe_delegated_notice(
            &job_id,
            "invocation-c001",
            &workspace_id,
            Some(&parent_context()),
        )
        .await
        .expect("the delegated spawn subscribes");

        let subscription = service
            .get_subscription(job_id.as_str())
            .await
            .expect("subscription lookup")
            .expect("the delegated job is subscribed");
        assert_eq!(subscription.kind, "subagent");
        assert_eq!(subscription.session_id, "sess-parent");
        assert_eq!(subscription.turn_id.as_deref(), Some("turn-parent"));
        assert_eq!(subscription.invocation_key, "invocation-c001");
        assert_eq!(
            subscription.disposition,
            JobCompletionDisposition::NotifyOnly,
            "a delegated run asks for a notice, never for a continuation"
        );
        assert_eq!(
            subscription.owner_principal.as_deref(),
            Some("principal-parent")
        );
        assert_eq!(subscription.workspace_id.as_deref(), Some("ws-c001"));
    }

    /// No host-originated parent session means no owner to notify. The
    /// subscription is skipped, not fabricated, and the spawn still succeeds.
    #[tokio::test(flavor = "current_thread")]
    async fn a_delegated_spawn_without_a_parent_session_skips_the_subscription() {
        let service = Arc::new(JobNotificationService::new());
        let tool = TaskTool::default().with_job_notifications(Some(service.clone()));
        let job_id = JobId::new_unchecked("job-c001-no-session");
        let workspace_id = WorkspaceId::new_unchecked("ws-c001");

        tool.subscribe_delegated_notice(&job_id, "invocation-c001", &workspace_id, None)
            .await
            .expect("a missing parent session must not fail the spawn");

        assert!(
            service
                .get_subscription(job_id.as_str())
                .await
                .expect("subscription lookup")
                .is_none(),
            "no subscription may be created without an owning session"
        );
    }

    /// Another owner already holds the job: the spawn fails rather than
    /// silently re-targeting the notice at a session that did not ask.
    #[tokio::test(flavor = "current_thread")]
    async fn a_conflicting_owner_fails_the_delegated_spawn() {
        let service = Arc::new(JobNotificationService::new());
        let job_id = JobId::new_unchecked("job-c001-conflict");
        service
            .subscribe(&job_id, "subagent", "sess-other", None, "invocation-other")
            .await
            .expect("the first owner subscribes");
        let tool = parent_tool(service.clone());

        let error = tool
            .subscribe_delegated_notice(
                &job_id,
                "invocation-c001",
                &WorkspaceId::new_unchecked("ws-c001"),
                Some(&parent_context()),
            )
            .await
            .expect_err("a conflicting owner must fail the spawn");
        assert!(
            error.to_string().contains("conflicts"),
            "the refusal must name the conflict, got {error}"
        );
    }

    /// A notification store that cannot answer must not take the delegated
    /// work down with it: the failure is logged at `warn` and the spawn
    /// proceeds on the in-band push.
    #[test]
    fn a_failed_subscription_does_not_fail_the_delegated_spawn() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let pool = runtime.block_on(async {
            let name = format!("c001_notify_{}", uuid::Uuid::new_v4().simple());
            let url = format!("file:{name}?mode=memory&cache=shared");
            let options = <sqlx::sqlite::SqliteConnectOptions as std::str::FromStr>::from_str(&url)
                .expect("valid sqlite options")
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options)
                .await
                .expect("connect");
            crate::session::schema::migrate(&pool)
                .await
                .expect("migrate");
            pool
        });
        let service = Arc::new(JobNotificationService::with_pool(pool.clone()));
        runtime.block_on(pool.close());
        let tool = parent_tool(service.clone());
        let capture = LogCapture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            .with_ansi(false)
            .finish();

        let outcome = tracing::subscriber::with_default(subscriber, || {
            runtime.block_on(async {
                tool.subscribe_delegated_notice(
                    &JobId::new_unchecked("job-c001-store-failure"),
                    "invocation-c001",
                    &WorkspaceId::new_unchecked("ws-c001"),
                    Some(&parent_context()),
                )
                .await
            })
        });

        assert!(
            outcome.is_ok(),
            "a failed subscription must not fail the delegated work, got {outcome:?}"
        );
        let logged = capture.text();
        assert!(
            logged.contains("WARN"),
            "the failed subscription must be logged at warn, got: {logged}"
        );
        assert!(
            logged.contains("job-c001-store-failure"),
            "the warn must name the job, got: {logged}"
        );
    }

    /// Captures the daemon's own account of what it did.
    #[derive(Clone, Default)]
    struct LogCapture(Arc<std::sync::Mutex<Vec<u8>>>);

    impl LogCapture {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().expect("log lock").clone()).unwrap_or_default()
        }
    }

    impl std::io::Write for LogCapture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log lock").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogCapture {
        type Writer = LogCapture;

        fn make_writer(&self) -> Self::Writer {
            self.clone()
        }
    }

    // ── F6/D6/D7: get ordering, liveness, wait snapshot, cancel wording ──

    fn pending_cancel_message() -> codegg_core::agent_run_control::AgentRunMailboxMessage {
        codegg_core::agent_run_control::AgentRunMailboxMessage {
            message_id: codegg_core::identity::AgentRunMessageId::new(),
            run_id: codegg_core::identity::AgentRunId::new(),
            sender_run_id: None,
            kind: codegg_core::agent_run_control::AgentRunControlKind::Cancel,
            payload: String::new(),
            sequence: 1,
            state: codegg_core::agent_run_control::MailboxState::Queued,
            idempotency_key: "cancel-1".to_string(),
            causation_id: None,
            created_at: 0,
            delivered_at: None,
            acknowledged_at: None,
        }
    }

    #[test]
    fn cancel_acknowledged_leads_and_demotes_handoff_detail() {
        let message = pending_cancel_message();
        let run_id = message.run_id.clone();
        let reason = "live handoff failed (live run control channel is unavailable) (run status 'cancelling', cancellation_requested=true); the cancel itself is durably recorded; the control stays queued and replays on attach".to_string();
        let text = format_control_outcome(ControlOutcome::DeliveryPending { message, reason });
        assert!(
            text.starts_with(&format!("Cancel acknowledged, draining (run={run_id})")),
            "cancel must lead with acknowledgement, got: {text}"
        );
        assert!(
            text.contains("live handoff failed"),
            "handoff detail is demoted, not dropped, got: {text}"
        );
        assert!(
            !text.starts_with("Control queued"),
            "an acknowledged cancel is never 'queued', got: {text}"
        );
    }

    #[test]
    fn unattached_control_is_queued_for_later() {
        let message = pending_cancel_message();
        let reason = "no live run is attached (run status 'queued', cancellation_requested=false); the control stays queued and replays on attach".to_string();
        let text = format_control_outcome(ControlOutcome::DeliveryPending { message, reason });
        assert!(
            text.starts_with("Control queued for later"),
            "unattached controls wait for a loop, got: {text}"
        );
    }

    #[test]
    fn other_delivery_pending_keeps_queued_wording() {
        let mut message = pending_cancel_message();
        message.kind = codegg_core::agent_run_control::AgentRunControlKind::Message;
        let reason = "live handoff failed (channel full) (run status 'running', cancellation_requested=false); the control stays queued and replays on attach".to_string();
        let text = format_control_outcome(ControlOutcome::DeliveryPending { message, reason });
        assert!(
            text.starts_with("Control queued (delivery pending:"),
            "non-cancel pending keeps the queued wording, got: {text}"
        );
    }

    #[test]
    fn terminal_run_guidance_stops_polling_and_bounds_continuation() {
        use codegg_core::agent_run::AgentRunStatus;

        let failed =
            terminal_recovery_guidance(AgentRunStatus::Failed, Some("deadline_exceeded"), false)
                .expect("terminal failure guidance");
        assert!(failed.contains("status and wait will not advance"));
        assert!(failed.contains("action=get"));
        assert!(failed.contains("action=continue once"));

        let retrieved =
            terminal_recovery_guidance(AgentRunStatus::Failed, Some("provider_transient"), true)
                .expect("retrieved terminal failure guidance");
        assert!(retrieved.contains("do not call status or wait again"));
        assert!(retrieved.contains("action=continue once"));

        for class in ["provider_authentication", "unclassified"] {
            let guidance = terminal_recovery_guidance(AgentRunStatus::Failed, Some(class), false)
                .expect("non-continuable terminal guidance");
            assert!(guidance.contains("not eligible for continuation"));
            assert!(!guidance.contains("action=continue once"));
        }

        let cancelled =
            terminal_recovery_guidance(AgentRunStatus::Cancelled, Some("cancelled"), false)
                .expect("cancelled terminal guidance");
        assert!(cancelled.contains("cancellation cannot be continued"));
        assert!(terminal_recovery_guidance(AgentRunStatus::Running, None, false).is_none());

        let task_tool = TaskTool::default();
        let description = task_tool.description();
        assert!(
            description.contains("A terminal run will not advance under more status/wait calls")
        );
        assert!(description.contains("run without a wall-clock timeout by default"));
        assert!(description.contains("/retry never restarts a child"));
    }

    #[test]
    fn transcript_tool_name_parses_the_captured_shape() {
        assert_eq!(
            transcript_tool_name("tool_call_id=call-1 tool=read arguments={\"path\":\"x\"}"),
            "read"
        );
        assert_eq!(transcript_tool_name("no tool marker here"), "unknown");
    }

    /// F6: recorded result first, system prompt filtered, liveness exposed.
    #[tokio::test(flavor = "current_thread")]
    async fn durable_get_orders_recorded_first_and_filters_system_prompt() {
        use codegg_core::agent_run::{
            AgentRunStatus, AgentTaskStatus, InMemoryAgentRunStore, NewAgentRun, NewAgentTask,
        };
        use codegg_core::agent_run_transcript::{
            AgentRunTranscriptStore, InMemoryAgentRunTranscriptStore, TranscriptKind,
            TranscriptRole,
        };
        use codegg_core::identity::AgentTaskId;
        use codegg_core::run_result::{
            AgentRunResult, AgentRunResultStatus, RepositoryState, Retryability,
        };

        let runs: Arc<dyn AgentRunStore> = Arc::new(InMemoryAgentRunStore::new());
        let transcript: Arc<dyn AgentRunTranscriptStore> =
            Arc::new(InMemoryAgentRunTranscriptStore::new());
        let tag = format!("f6-{}", uuid::Uuid::new_v4());
        let created = runs
            .create_or_get(
                NewAgentTask {
                    task_id: AgentTaskId::new(),
                    parent_task_id: None,
                    originating_session_id: "sess-f6".to_string(),
                    originating_turn_id: Some("turn-f6".to_string()),
                    project_id: ProjectId::new(),
                    repository_id: None,
                    workspace_id: WorkspaceId::new_unchecked("ws-f6"),
                    requested_agent: "general".to_string(),
                    delegation_key: format!("delegation-{tag}"),
                    request_fingerprint: format!("fingerprint-{tag}"),
                    description: "f6 probe".to_string(),
                },
                NewAgentRun {
                    run_id: AgentRunId::new(),
                    parent_run_id: None,
                    depth: 1,
                    workspace_id: WorkspaceId::new_unchecked("ws-f6"),
                    agent_name: "general".to_string(),
                    agent_digest: None,
                    provider: "test".to_string(),
                    model: "test".to_string(),
                    authority_digest: "authority".to_string(),
                    budget: AgentRunBudget::default(),
                    shared_scratch: Vec::new(),
                },
            )
            .await
            .expect("create delegated run");
        runs.transition_task(&created.task.task_id, AgentTaskStatus::Queued)
            .await
            .expect("queue task");
        for status in [
            AgentRunStatus::Queued,
            AgentRunStatus::Preparing,
            AgentRunStatus::Running,
        ] {
            runs.transition(&created.run.run_id, status)
                .await
                .expect("advance run");
        }
        // Ordinal 0: the child's internal system prompt. It must never
        // dominate the parent-visible tail.
        transcript
            .append(
                &created.run.run_id,
                TranscriptRole::Internal,
                TranscriptKind::ModelMessage,
                "SYSTEM PROMPT BODY: you are a subagent with secret instructions",
            )
            .await
            .expect("append system prompt");
        transcript
            .append(
                &created.run.run_id,
                TranscriptRole::Orchestrator,
                TranscriptKind::ModelMessage,
                "the parent prompt",
            )
            .await
            .expect("append prompt");
        transcript
            .append(
                &created.run.run_id,
                TranscriptRole::Orchestrator,
                TranscriptKind::ToolCall,
                "tool_call_id=call-1 tool=read arguments={\"path\":\"x\"}",
            )
            .await
            .expect("append tool call");
        transcript
            .append(
                &created.run.run_id,
                TranscriptRole::Orchestrator,
                TranscriptKind::ToolResult,
                "tool_call_id=call-1 tool=read success=true output_truncated=false output=hello",
            )
            .await
            .expect("append tool result");
        transcript
            .append(
                &created.run.run_id,
                TranscriptRole::Orchestrator,
                TranscriptKind::ModelMessage,
                "final answer PROBE_OK",
            )
            .await
            .expect("append final message");
        runs.save_result(AgentRunResult {
            run_id: created.run.run_id.clone(),
            status: AgentRunResultStatus::Succeeded,
            summary: "PROBE_OK".to_string(),
            peer_fenced_response_aborted: false,
            worktree_id: None,
            base_commit: None,
            result_commit: None,
            changed_paths: Vec::new(),
            validation: Vec::new(),
            findings: Vec::new(),
            artifacts: Vec::new(),
            repository_state: RepositoryState::Clean,
            retryability: Retryability::NotRetryable,
            recovery_hint: None,
        })
        .await
        .expect("save recorded result");

        let tool = TaskTool::new(
            Arc::new(Mutex::new(TaskStore::new())),
            None,
            Some("sess-f6".to_string()),
            Vec::new(),
        )
        .with_agent_run_store(runs.clone())
        .with_transcript_store(Some(transcript));
        let task = runs
            .get_task(&created.task.task_id)
            .await
            .expect("task lookup")
            .expect("the task");
        let run = runs
            .get_run_for_task(&created.task.task_id)
            .await
            .expect("run lookup")
            .expect("the run");
        let recorded = runs
            .get_result(&created.run.run_id)
            .await
            .expect("result lookup");
        let output = tool.format_durable_task_get(&task, &run, recorded).await;
        let parsed: serde_json::Value = serde_json::from_str(&output)
            .unwrap_or_else(|_| panic!("get returns JSON, got: {output}"));
        let text = parsed["text"].as_str().expect("text field");

        assert!(
            text.starts_with("Recorded result (succeeded)"),
            "recorded result leads the text, got: {text}"
        );
        // The payload and the tail are each owned by their own field; the
        // prose names where they are instead of repeating them.
        assert!(
            !text.contains("PROBE_OK"),
            "the prose must not repeat the recorded payload, got: {text}"
        );
        assert!(
            !output.contains("SYSTEM PROMPT BODY"),
            "the system prompt must not leak into the tail, got: {output}"
        );
        assert!(
            parsed["transcript_tail"]
                .as_str()
                .expect("transcript tail")
                .contains("the parent prompt"),
            "the tail keeps orchestrator rows, got: {output}"
        );
        assert!(
            !parsed["transcript_tail"]
                .as_str()
                .expect("transcript tail")
                .contains("PROBE_OK"),
            "the recorded payload owns the answer, so the tail does not repeat it, got: {output}"
        );
        assert_eq!(
            output.matches("PROBE_OK").count(),
            1,
            "the answer is carried once, got: {output}"
        );
        assert_eq!(
            parsed["transcript_tail_excluded_terminal_answer"],
            serde_json::Value::Bool(true),
            "the exclusion is marked, got: {output}"
        );
        let first_key = parsed
            .as_object()
            .expect("object")
            .keys()
            .next()
            .expect("a first key")
            .clone();
        assert_eq!(
            first_key, "recorded_result",
            "recorded_result is the first JSON key"
        );
        assert_eq!(
            parsed["recorded_result"].as_str(),
            Some("PROBE_OK"),
            "the payload is returned, got: {output}"
        );
        assert!(
            parsed.get("result_ref").is_some(),
            "the result_ref pointer survives for compatibility, got: {output}"
        );
        assert_eq!(
            parsed["transcript_excluded_system_prompt"],
            serde_json::Value::Bool(true),
            "the exclusion is marked, got: {output}"
        );
        assert_eq!(
            parsed["last_child_tool_call"].as_str(),
            Some("read"),
            "liveness names the last child tool call, got: {output}"
        );
        assert_eq!(
            parsed["turn_count"].as_u64(),
            Some(2),
            "turn count derives from orchestrator model messages, got: {output}"
        );
        assert_eq!(
            parsed["child_started"],
            serde_json::Value::Bool(true),
            "a run with a transcript has started, got: {output}"
        );
        assert!(
            parsed["last_model_activity_age_secs"].is_u64(),
            "last model activity age is reported, got: {output}"
        );
        assert!(
            parsed["no_progress_seconds"].is_u64(),
            "no-progress age is reported, got: {output}"
        );
        assert!(
            !text.contains("No progress warning"),
            "a terminal snapshot does not warn, got: {text}"
        );

        // D6: the wait-timeout snapshot is this same answer.
        let snapshot = tool
            .durable_get_snapshot(&run)
            .await
            .expect("wait-timeout snapshot");
        assert!(
            snapshot.contains("PROBE_OK"),
            "the timeout snapshot carries the recorded result, got: {snapshot}"
        );
    }

    #[test]
    fn relative_allowed_paths_resolve_against_workspace_root() {
        let root = std::path::Path::new("/tmp/task-workspace");
        assert_eq!(
            resolve_allowed_path_entry(Some(root), "src").expect("relative path resolves"),
            "/tmp/task-workspace/src"
        );
        assert!(resolve_allowed_path_entry(Some(root), ".").is_err());
        assert!(resolve_allowed_path_entry(Some(root), "../outside").is_err());
        assert!(resolve_allowed_path_entry(None, "src").is_err());
    }

    #[test]
    fn normalize_id_ref_strips_every_pasted_prefix() {
        // `Result: agent-run-result:<id>` must paste directly into `get`.
        assert_eq!(normalize_id_ref("  agent-run-result:abc-123  "), "abc-123");
        assert_eq!(
            normalize_id_ref("agent-run-result:agent-run-result:abc-123"),
            "abc-123"
        );
        assert_eq!(normalize_id_ref("abc-123"), "abc-123");
    }

    #[test]
    fn snapshot_stall_warning_reports_no_progress() {
        let warning = super::no_progress_warning(false, false, Some(120), "absent")
            .expect("a stalled run warns");
        assert!(warning.contains("No progress warning"), "{warning}");
        assert!(warning.contains("120s"), "{warning}");
        assert!(warning.contains("transcript_state=absent"), "{warning}");
        assert!(super::no_progress_warning(false, false, Some(30), "absent").is_none());
        assert!(super::no_progress_warning(true, false, Some(120), "absent").is_none());
        assert!(super::no_progress_warning(false, true, Some(120), "present").is_none());
    }

    #[test]
    fn group_summary_reports_per_member_progress_and_stall_warning() {
        use codegg_core::agent_run::AgentRunStatus;
        use codegg_core::agent_run_group::{
            AgentRunGroupMemberSummary, AgentRunGroupOwner, AgentRunGroupRecord,
            AgentRunGroupSummary, RunGroupStatus, RunJoinPolicy,
        };
        use codegg_core::identity::AgentRunGroupId;
        let run_id = AgentRunId::new();
        let summary = AgentRunGroupSummary {
            group: AgentRunGroupRecord {
                group_id: AgentRunGroupId::new(),
                root_run_id: run_id.clone(),
                owner_run_id: run_id.clone(),
                owner: AgentRunGroupOwner::Turn {
                    session_id: "session".to_string(),
                    turn_id: "turn".to_string(),
                },
                member_run_ids: vec![run_id.clone()],
                join_policy: RunJoinPolicy::All,
                cancel_remaining_on_satisfaction: false,
                status: RunGroupStatus::Running,
                created_at: 0,
                completed_at: None,
                winner_run_id: None,
                idempotency_key: "group-key".to_string(),
            },
            members: vec![AgentRunGroupMemberSummary {
                ordinal: 0,
                run_id: run_id.clone(),
                status: AgentRunStatus::Running,
                result_ref: None,
                failure_class: None,
                failure_message: None,
            }],
            successful: 0,
            failed: 0,
            active: 1,
            timed_out: true,
        };
        let progress = vec![super::GroupMemberProgress {
            turn_count: Some(2),
            last_child_tool_call_age_secs: Some(7),
            no_progress_seconds: Some(120),
            stall_warning: super::no_progress_warning(false, false, Some(120), "present"),
        }];
        let output = super::format_group_summary(&summary, true, &[], &progress);
        assert!(output.contains("turn_count=2"), "{output}");
        assert!(
            output.contains("last_child_tool_call_age_secs=7"),
            "{output}"
        );
        assert!(output.contains("no_progress_seconds=120"), "{output}");
        assert!(output.contains("No progress warning"), "{output}");
        let idle = vec![super::GroupMemberProgress::default()];
        let idle_output = super::format_group_summary(&summary, false, &[], &idle);
        assert!(idle_output.contains("turn_count=unknown"), "{idle_output}");
        assert!(
            !idle_output.contains("No progress warning"),
            "{idle_output}"
        );
    }
}
