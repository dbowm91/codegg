use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Snapshot of a single todo item suitable for TUI display.
///
/// Mirrors the fields that the TUI sidebar needs to render and check off
/// a todo entry. Kept deliberately small so the bus event stays cheap to
/// fan out to subscribers (TUI, remote clients, loggers).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TodoItemSnapshot {
    pub id: String,
    pub content: String,
    pub status: String,
    pub priority: String,
}

/// Snapshot of a goal for TUI display and remote clients.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GoalSnapshot {
    pub id: String,
    pub session_id: String,
    pub project_id: String,
    pub title: String,
    pub objective: String,
    pub status: String,
    pub current_phase: Option<String>,
    pub progress_summary: String,
    pub next_action: Option<String>,
    pub completion_criteria: Vec<String>,
    pub open_questions: Vec<String>,
    pub budget: GoalBudgetSnapshot,
    pub usage: GoalUsageSnapshot,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub completed_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GoalBudgetSnapshot {
    pub max_turns: Option<i64>,
    pub max_model_tokens: Option<i64>,
    pub max_tool_calls: Option<i64>,
    /// Wall-clock budget in seconds. Mirrors `max_model_tokens` /
    /// `max_tool_calls` as a third enforcement axis.
    pub max_wallclock_secs: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GoalUsageSnapshot {
    pub turns_used: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub tool_calls: i64,
    /// Wall-clock seconds spent on the active goal. Reset when the goal
    /// transitions to a non-active state.
    pub wallclock_secs: i64,
}

/// Bounded WorkPlan snapshot for TUI status and remote clients.
///
/// Frontends are read/projection consumers: they render this snapshot but
/// never own WorkPlan state or determine completion. All text is preview
/// bounded; the full durable plan stays in `codegg-core::work_plan`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkPlanSnapshot {
    pub plan_id: String,
    pub revision: i64,
    pub status: String,
    pub objective_preview: String,
    pub current_phase: Option<String>,
    pub current_item_id: Option<String>,
    pub total_items: usize,
    pub actionable_count: usize,
    pub blocked_count: usize,
    pub in_progress_count: usize,
    pub assessment: String,
    /// When the plan was last updated, in epoch milliseconds.
    pub updated_at_ms: i64,
    /// The plan's items, in the daemon's own order. M007-H (D3): the list
    /// is bounded, because the snapshot is what every frontend receives.
    #[serde(default)]
    pub items: Vec<WorkPlanItemSnapshot>,
}

/// One work item in the published work plan. M007-H (D3): the item's status
/// is the daemon's own vocabulary, not a frontend's rendering of it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkPlanItemSnapshot {
    pub item_id: String,
    pub description: String,
    pub status: String,
    #[serde(default)]
    pub blocker: Option<String>,
    #[serde(default)]
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AppEvent {
    /// A new session was created.
    SessionCreated { id: String, project_id: String },
    /// Session metadata was updated.
    SessionUpdated { id: String },
    /// Session was archived.
    SessionArchived { id: String },
    /// Session was forked into a new session.
    SessionForked { parent_id: String, child_id: String },
    /// Session was shared via URL.
    SessionShared { id: String, url: String },
    /// Session sharing was disabled.
    SessionUnshared { id: String },
    /// Session was reverted to a previous message.
    SessionReverted { id: String, to_message: String },
    /// A new message was added to the session.
    MessageAdded {
        session_id: String,
        message_id: String,
    },
    /// A message was deleted from the session.
    MessageDeleted {
        session_id: String,
        message_id: String,
    },
    /// A tool was invoked.
    ToolCalled { tool: String, session_id: String },
    /// A tool finished execution.
    ToolResult {
        tool_id: String,
        tool_name: String,
        session_id: String,
        output: String,
        success: bool,
    },
    /// An MCP server connected.
    McpServerConnected { name: String },
    /// An MCP server disconnected.
    McpServerDisconnected { name: String },
    /// MCP server's available tools changed.
    McpToolListChanged { name: String },
    /// Application configuration changed.
    ConfigChanged,
    /// Todo list was updated. Carries the full snapshot so the TUI can
    /// render without re-reading from the agent loop. `revision` is scoped to
    /// the current turn and does not order updates across turns.
    TodoUpdated {
        session_id: String,
        revision: u64,
        items: Vec<TodoItemSnapshot>,
    },
    /// The active goal was created, modified, or transitioned.
    ///
    /// Published by the goal create/clear/done/pause/resume handlers. A
    /// `None` snapshot signals that there is no active goal for the
    /// session (e.g. after `GoalClear`).
    GoalUpdated {
        session_id: String,
        goal: Box<Option<GoalSnapshot>>,
    },
    /// A goal's usage counters were advanced (turn finished, tool calls
    /// executed, etc). The TUI uses this to keep the budget meter live
    /// without re-reading the database.
    GoalUsageUpdated {
        session_id: String,
        goal_id: String,
        usage: GoalUsageSnapshot,
        budget: GoalBudgetSnapshot,
    },
    /// A goal was transitioned to `BudgetLimited` because one of the
    /// budget axes was exceeded. The agent should wrap up immediately.
    GoalBudgetLimited {
        session_id: String,
        goal_id: String,
        reason: String,
    },
    /// A goal was marked `Complete` by the model.
    GoalCompleted {
        session_id: String,
        goal_id: String,
        evidence: String,
    },
    /// A fresh provider-visible context epoch started from authoritative
    /// host state (long-horizon M004). The durable session history is
    /// unchanged; this event only carries bounded lineage (IDs, revisions,
    /// counts, reason codes) so frontends can explain why a clean context
    /// began. Never carries payload contents, user text, or secrets.
    ContextEpochStarted {
        session_id: String,
        reason: String,
        trigger: String,
        checkpoint_id: String,
        checkpoint_sequence: i64,
        work_plan_id: Option<String>,
        work_plan_revision: Option<i64>,
        prior_compaction_count: usize,
        profile_id: String,
    },
    /// Bounded WorkPlan progress update. The durable plan remains the
    /// authority; this event only carries a frontend summary so TUI status
    /// can render without re-reading the store. Model tools and the daemon
    /// service own mutations.
    WorkPlanUpdated {
        session_id: String,
        plan: WorkPlanSnapshot,
    },
    /// The agent was changed.
    AgentChanged { name: String },
    /// The model was changed (e.g. via auto-routing).
    ModelChanged { model: String, complexity: String },
    /// Session compaction was triggered.
    CompactionTriggered {
        session_id: String,
        tokens_before: usize,
        tokens_after: usize,
    },
    /// An error occurred.
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        message: String,
    },
    /// An informational message.
    Info { message: String },
    /// A question is pending user response.
    QuestionPending {
        session_id: String,
        question_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        questions: String,
    },
    /// A question was answered by the user.
    QuestionAnswered { session_id: String, answers: String },
    /// A permission is pending user decision.
    PermissionPending {
        session_id: String,
        perm_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        tool: String,
        path: Option<String>,
        args: Option<serde_json::Value>,
    },
    /// A file diff is pending user review.
    DiffPending {
        session_id: String,
        path: String,
        old_content: String,
        new_content: String,
    },
    /// User accepted or rejected a diff.
    DiffResponded {
        session_id: String,
        path: String,
        accepted: bool,
    },
    /// User responded to a permission request.
    PermissionResponded {
        session_id: String,
        tool: String,
        allowed: bool,
    },
    /// Text delta received during streaming.
    TextDelta {
        session_id: Arc<str>,
        delta: Arc<str>,
    },
    /// Reasoning delta received during extended thinking.
    ReasoningDelta { session_id: Arc<str>, delta: String },
    /// A tool call started execution.
    ToolCallStarted {
        session_id: String,
        tool_name: String,
        tool_id: String,
        arguments: String,
    },
    /// A provider-turn stream attempt started. `attempt_id` is stable for
    /// exactly one replay of the logical turn; `attempt_index` is the
    /// zero-based retry ordinal. Frontends use this to attribute streamed
    /// deltas to an attempt; older clients may ignore it.
    ProviderAttemptStarted {
        session_id: String,
        attempt_id: String,
        attempt_index: usize,
    },
    /// A provider-turn stream attempt failed. `error_class` is the
    /// secret-safe taxonomy class (never credentials/URLs);
    /// `visible_output` reports whether externally visible deltas had
    /// already been emitted for this attempt; `will_retry` reports
    /// whether the turn loop will make another attempt.
    ProviderAttemptFailed {
        session_id: String,
        attempt_id: String,
        attempt_index: usize,
        error_class: String,
        visible_output: bool,
        will_retry: bool,
    },
    /// A provider-turn attempt that emitted visible output was abandoned
    /// without replay, so the frontend must not merge a later generation
    /// into it. Emitted instead of a silent replay after visible output.
    ProviderAttemptSuperseded {
        session_id: String,
        attempt_id: String,
        attempt_index: usize,
        reason: String,
    },
    /// The agent finished processing.
    AgentFinished {
        session_id: String,
        stop_reason: String,
        input_tokens: Option<usize>,
        output_tokens: Option<usize>,
        cached_tokens: Option<usize>,
        reasoning_tokens: Option<usize>,
    },
    /// A file was modified externally.
    FileChanged {
        path: String,
        action: String,
        old_content: Option<String>,
    },
    /// A plugin produced a UI effect through a lifecycle hook or command.
    PluginUiEffect {
        session_id: Option<String>,
        plugin_id: String,
        invocation_id: Option<String>,
        effect: codegg_protocol::ui::UiEffect,
    },
    /// A subagent started.
    SubagentStarted {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        #[serde(default)]
        originating_turn_id: Option<String>,
        task_id: u64,
        agent: String,
        description: String,
        /// Human-readable display name drawn once at spawn and released when
        /// the subagent finishes. Travels in the event so projection replay
        /// is deterministic; never re-minted downstream.
        display_name: Option<String>,
        /// The leased pool entry's character description, e.g. Greg's
        /// "Generalist who has seen something like this before".
        ///
        /// Travels in the event for the same reason as `display_name`: the
        /// projection is a pure function of its input, so it copies this
        /// verbatim and never re-derives it from a name it cannot resolve.
        /// `None` when the name was not drawn from the pool, or when the node
        /// predates descriptors.
        profile: Option<String>,
        /// The leased pool entry's candid operational guidance.
        ///
        /// Carried alongside `profile` for the same determinism reason. The
        /// subagent row renders `profile`; this is the operational half, held
        /// on the node so a consumer that can address a subagent has it.
        usefulness: Option<String>,
        /// Durable run id when the subagent is scheduler-owned.
        run_id: Option<String>,
    },
    /// A subagent sent progress.
    SubagentProgress {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        task_id: u64,
        agent: String,
        message: String,
    },
    /// A subagent completed.
    SubagentCompleted {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        task_id: u64,
        agent: String,
        result_summary: String,
    },
    /// A subagent failed.
    SubagentFailed {
        session_id: String,
        #[serde(default)]
        child_instance_id: String,
        task_id: u64,
        agent: String,
        error: String,
    },
    /// Derived durable-run projection update. The run store remains the
    /// authority; this event only carries a bounded frontend summary.
    AgentRunUpdated {
        session_id: String,
        run: codegg_protocol::projection::dto::AgentRunSummary,
    },
    AgentRunProgress {
        session_id: String,
        run_id: String,
        status: Option<String>,
        progress: String,
    },
    AgentRunTerminal {
        session_id: String,
        run_id: String,
        status: String,
        terminal_summary: String,
        result_commit: Option<String>,
        validation_summary: Option<String>,
        attention_required: bool,
    },
    AgentRunControlUpdated {
        session_id: String,
        run_id: String,
        control_status: String,
        cancellation_requested: bool,
    },
    WorktreeUpdated {
        session_id: String,
        worktree: codegg_protocol::projection::dto::WorktreeSummaryProjection,
    },
    AgentRunGroupUpdated {
        session_id: String,
        group: codegg_protocol::projection::dto::AgentRunGroupSummaryProjection,
    },
    /// Bounded durable claim hint for same-group agent loops. Consumers must
    /// filter by their own run ID before forming model-visible context.
    WorkstreamClaimUpdated {
        session_id: String,
        group_id: String,
        member_run_ids: Vec<String>,
        claim: codegg_protocol::projection::WorkstreamClaimProjection,
        action: String,
    },
    /// M007: a coarse, scheduler-owned job status for same-group
    /// consumers.
    ///
    /// Carries only the job identity, the typed job kind and a bounded
    /// phase label. The command line, environment values, logs, cache
    /// contents and artifact paths are deliberately absent: this event
    /// reaches every member of a group, so it must never carry anything
    /// the group is not entitled to see.
    ///
    /// A consumer must confirm the session scope and the observer's own
    /// group membership before forming model-visible context.
    JobStatusObserved {
        session_id: String,
        /// The turn that submitted the job, when the scheduler recorded
        /// one. A consumer uses it to tell a peer's job from its own.
        #[serde(default)]
        turn_id: Option<String>,
        job_id: String,
        /// The typed job kind, e.g. `build`.
        kind: String,
        /// Bounded phase label: `running`, `completed`, `failed`,
        /// `cancelled`, `timed_out` or `interrupted`.
        phase: String,
    },
    /// Bounded Git/result evidence derived from the durable AgentRunResult.
    /// Internal peer hint only; it is not a new client or authority surface.
    AgentRunEvidenceObserved {
        session_id: String,
        run_id: String,
        status: String,
        result_commit: Option<String>,
        changed_paths: Vec<String>,
        validation: Vec<(String, String)>,
    },
    /// Durable bounded convergence summary for session projections.
    ConvergenceUpdated {
        session_id: String,
        convergence: codegg_protocol::projection::dto::ConvergenceSummaryProjection,
    },
    /// A supervised test run started.
    TestRunStarted {
        session_id: String,
        job_id: String,
        command: String,
        cwd: String,
    },
    /// Progress during a supervised test run.
    TestRunProgress {
        session_id: String,
        job_id: String,
        message: String,
    },
    /// A supervised test run completed.
    TestRunCompleted {
        session_id: String,
        job_id: String,
        status: String,
        summary: String,
        log_dir: Option<String>,
        #[serde(default)]
        run_id: Option<String>,
        #[serde(default)]
        parent_run_id: Option<String>,
    },
    /// A completed rerun child was durably linked to its historical parent.
    RunRerunLinked {
        session_id: String,
        parent_run_id: String,
        child_run_id: String,
    },
    /// Context window usage updated.
    ContextUpdated {
        session_id: String,
        context_tokens: usize,
        context_limit: usize,
    },
}

impl AppEvent {
    pub fn event_type(&self) -> &'static str {
        match self {
            AppEvent::SessionCreated { .. } => "session:created",
            AppEvent::SessionUpdated { .. } => "session:updated",
            AppEvent::SessionArchived { .. } => "session:archived",
            AppEvent::SessionForked { .. } => "session:forked",
            AppEvent::SessionShared { .. } => "session:shared",
            AppEvent::SessionUnshared { .. } => "session:unshared",
            AppEvent::SessionReverted { .. } => "session:reverted",
            AppEvent::MessageAdded { .. } => "message:added",
            AppEvent::MessageDeleted { .. } => "message:deleted",
            AppEvent::ToolCalled { .. } => "tool:called",
            AppEvent::ToolResult { .. } => "tool:result",
            AppEvent::McpServerConnected { .. } => "mcp:connected",
            AppEvent::McpServerDisconnected { .. } => "mcp:disconnected",
            AppEvent::McpToolListChanged { .. } => "mcp:tool_list_changed",
            AppEvent::ConfigChanged => "config:changed",
            AppEvent::TodoUpdated { .. } => "todo:updated",
            AppEvent::GoalUpdated { .. } => "goal:updated",
            AppEvent::GoalUsageUpdated { .. } => "goal:usage_updated",
            AppEvent::GoalBudgetLimited { .. } => "goal:budget_limited",
            AppEvent::GoalCompleted { .. } => "goal:completed",
            AppEvent::ContextEpochStarted { .. } => "context_epoch:started",
            AppEvent::WorkPlanUpdated { .. } => "work_plan:updated",
            AppEvent::AgentChanged { .. } => "agent:changed",
            AppEvent::ModelChanged { .. } => "model:changed",
            AppEvent::CompactionTriggered { .. } => "compaction:triggered",
            AppEvent::Error { .. } => "error",
            AppEvent::Info { .. } => "info",
            AppEvent::QuestionPending { .. } => "question:pending",
            AppEvent::QuestionAnswered { .. } => "question:answered",
            AppEvent::PermissionPending { .. } => "permission:pending",
            AppEvent::PermissionResponded { .. } => "permission:responded",
            AppEvent::DiffPending { .. } => "diff:pending",
            AppEvent::DiffResponded { .. } => "diff:responded",
            AppEvent::TextDelta { .. } => "text:delta",
            AppEvent::ReasoningDelta { .. } => "reasoning:delta",
            AppEvent::ToolCallStarted { .. } => "tool_call:started",
            AppEvent::ProviderAttemptStarted { .. } => "provider_attempt:started",
            AppEvent::ProviderAttemptFailed { .. } => "provider_attempt:failed",
            AppEvent::ProviderAttemptSuperseded { .. } => "provider_attempt:superseded",
            AppEvent::AgentFinished { .. } => "agent:finished",
            AppEvent::FileChanged { .. } => "file:changed",
            AppEvent::PluginUiEffect { .. } => "plugin:ui_effect",
            AppEvent::SubagentStarted { .. } => "subagent:started",
            AppEvent::SubagentProgress { .. } => "subagent:progress",
            AppEvent::SubagentCompleted { .. } => "subagent:completed",
            AppEvent::SubagentFailed { .. } => "subagent:failed",
            AppEvent::AgentRunUpdated { .. } => "agent_run:updated",
            AppEvent::AgentRunProgress { .. } => "agent_run:progress",
            AppEvent::AgentRunTerminal { .. } => "agent_run:terminal",
            AppEvent::AgentRunControlUpdated { .. } => "agent_run:control_updated",
            AppEvent::WorktreeUpdated { .. } => "worktree:updated",
            AppEvent::AgentRunGroupUpdated { .. } => "agent_run_group:updated",
            AppEvent::JobStatusObserved { .. } => "job:status_observed",
            AppEvent::WorkstreamClaimUpdated { .. } => "workstream_claim:updated",
            AppEvent::AgentRunEvidenceObserved { .. } => "agent_run:evidence_observed",
            AppEvent::ConvergenceUpdated { .. } => "convergence:updated",
            AppEvent::TestRunStarted { .. } => "test_run:started",
            AppEvent::TestRunProgress { .. } => "test_run:progress",
            AppEvent::TestRunCompleted { .. } => "test_run:completed",
            AppEvent::RunRerunLinked { .. } => "run:rerun_linked",
            AppEvent::ContextUpdated { .. } => "context:updated",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_started_event_has_event_type() {
        let event = AppEvent::TestRunStarted {
            session_id: "s1".into(),
            job_id: "j1".into(),
            command: "cargo test".into(),
            cwd: "/tmp".into(),
        };
        assert_eq!(event.event_type(), "test_run:started");
    }

    #[test]
    fn test_run_progress_event_has_event_type() {
        let event = AppEvent::TestRunProgress {
            session_id: "s1".into(),
            job_id: "j1".into(),
            message: "running tests...".into(),
        };
        assert_eq!(event.event_type(), "test_run:progress");
    }

    #[test]
    fn test_run_completed_event_has_event_type() {
        let event = AppEvent::TestRunCompleted {
            session_id: "s1".into(),
            job_id: "j1".into(),
            status: "passed".into(),
            summary: "42 passed, 0 failed".into(),
            log_dir: Some("/tmp/test-runs".into()),
            run_id: None,
            parent_run_id: None,
        };
        assert_eq!(event.event_type(), "test_run:completed");
    }
}
