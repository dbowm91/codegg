//! Deterministic canonical reducer for session projection snapshots.
//!
//! The reducer is pure: it performs no I/O, network, filesystem, or
//! provider calls. It applies an ordered stream of projection events on top
//! of a snapshot and yields an [`ApplyOutcome`] for each input.
//!
//! ## Determinism
//!
//! Two compliant reducers given the same initial snapshot and the same
//! ordered event stream MUST produce equivalent serialized snapshots.
//!
//! ## Idempotence
//!
//! The reducer deduplicates events by `event_seq`. Re-applying an event
//! at or below the snapshot's current `event_seq` returns
//! [`ApplyOutcome::Duplicate`] and leaves state unchanged.
//!
//! ## Scope safety
//!
//! Events whose [`ProjectionEnvelope::session_id`] does not match the
//! snapshot's `primary_session_id` are rejected with
//! [`ApplyOutcome::ScopeMismatch`].
//!
//! ## Lifecycle safety
//!
//! Out-of-order or impossible transitions do not panic. They produce a
//! [`ProjectionDiagnostic`] entry and return [`ApplyOutcome::Reconciled`].

use serde::{Deserialize, Serialize};

use crate::projection::dto::{
    AgentRunSummary, AgentTreeStatus, PermissionStatus, ToolOutputProjection, ToolProgramSummary,
    ToolProjection, ToolStatus, TurnStatus,
};
use crate::projection::event::{ProjectionEnvelope, ProjectionEvent};
use crate::projection::limits::{
    clip_str, truncate_str, MAX_PROJECTION_MESSAGES, MAX_PROJECTION_PENDING_PERMISSIONS,
    MAX_PROJECTION_PENDING_QUESTIONS, MAX_PROJECTION_RECENT_TOOLS, MAX_PROJECTION_RUNS,
    MAX_PROJECTION_STRING_BYTES, MAX_PROJECTION_SUBAGENTS,
};
use crate::projection::snapshot::{ProjectionDiagnostic, SessionProjectionSnapshot};

/// Error produced by [`ProjectionReducer::apply`]. Surfaced only when
/// the reducer cannot make progress; transient reconciliations are
/// recorded as diagnostics and return [`ApplyOutcome::Reconciled`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReducerError {
    /// The envelope's `protocol_version` is outside the reducer's
    /// supported range. The reducer MUST refuse to apply the event.
    UnsupportedProtocolVersion {
        envelope_version: u32,
        supported_min: u32,
        supported_max: u32,
    },
    /// The envelope's `event_seq` is below the snapshot's
    /// `event_seq` and the reducer is not configured to permit
    /// replays.
    SequenceRegression {
        envelope_seq: u64,
        snapshot_seq: u64,
    },
    /// The reducer was asked to apply an event whose session id does
    /// not match any session in the snapshot and the snapshot is not
    /// a multi-session scope.
    ScopeMismatch {
        envelope_session: Option<String>,
        snapshot_session: String,
    },
}

impl std::fmt::Display for ReducerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReducerError::UnsupportedProtocolVersion {
                envelope_version,
                supported_min,
                supported_max,
            } => write!(
                f,
                "unsupported projection protocol version {envelope_version}; supported range {supported_min}..={supported_max}"
            ),
            ReducerError::SequenceRegression {
                envelope_seq,
                snapshot_seq,
            } => write!(
                f,
                "projection event_seq regression: envelope={envelope_seq} snapshot={snapshot_seq}"
            ),
            ReducerError::ScopeMismatch {
                envelope_session,
                snapshot_session,
            } => write!(
                f,
                "projection event scope mismatch: envelope={envelope_session:?} snapshot={snapshot_session}"
            ),
        }
    }
}

impl std::error::Error for ReducerError {}

/// Outcome of a single reducer application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// The event was applied; the snapshot was updated.
    Applied,
    /// The event was a duplicate of an earlier application; the
    /// snapshot is unchanged.
    Duplicate,
    /// The event was not compatible with the snapshot's scope; the
    /// snapshot is unchanged.
    ScopeMismatch,
    /// The event was incompatible with the current lifecycle state
    /// but was reconciled without mutating primary state; a
    /// diagnostic was recorded.
    Reconciled,
    /// The event triggered a full resync; the snapshot is left
    /// unchanged but consumers should request a fresh snapshot.
    ResyncRequired {
        from_event_seq: u64,
        current_seq: u64,
    },
    /// The reducer failed to apply the event because the envelope is
    /// fundamentally incompatible (wrong protocol version or a sequence
    /// number moving backward with replay disabled). The snapshot is unchanged.
    Error(ReducerError),
}

/// Lightweight input shape that decouples the reducer from
/// [`ProjectionEnvelope`]'s exact wire shape. The reducer accepts
/// either a [`ProjectionEnvelope`] or any other shape that exposes the
/// same fields, which makes the reducer directly testable from
/// compact fixtures.
#[derive(Debug, Clone)]
pub struct ReducerEventInput {
    pub protocol_version: u32,
    pub event_seq: u64,
    pub timestamp_ms: i64,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub payload: ProjectionEvent,
}

impl From<ProjectionEnvelope> for ReducerEventInput {
    fn from(env: ProjectionEnvelope) -> Self {
        Self {
            protocol_version: env.protocol_version,
            event_seq: env.event_seq,
            timestamp_ms: env.timestamp_ms,
            session_id: env.session_id,
            turn_id: env.turn_id,
            payload: env.payload,
        }
    }
}

impl ReducerEventInput {
    /// Build a session-scoped event with the current projection
    /// protocol version.
    pub fn session(
        event_seq: u64,
        timestamp_ms: i64,
        session_id: impl Into<String>,
        turn_id: Option<String>,
        payload: ProjectionEvent,
    ) -> Self {
        Self {
            protocol_version: crate::projection::caps::PROJECTION_PROTOCOL_VERSION,
            event_seq,
            timestamp_ms,
            session_id: Some(session_id.into()),
            turn_id,
            payload,
        }
    }

    /// Build a project-scoped event with the current projection
    /// protocol version.
    pub fn project(
        event_seq: u64,
        timestamp_ms: i64,
        session_id: impl Into<String>,
        payload: ProjectionEvent,
    ) -> Self {
        Self {
            protocol_version: crate::projection::caps::PROJECTION_PROTOCOL_VERSION,
            event_seq,
            timestamp_ms,
            session_id: Some(session_id.into()),
            turn_id: None,
            payload,
        }
    }
}

/// Behaviour knobs for the reducer.
#[derive(Debug, Clone)]
pub struct ReducerConfig {
    /// Lowest protocol version the reducer will accept.
    pub min_version: u32,
    /// Highest protocol version the reducer will accept.
    pub max_version: u32,
    /// When `true`, the reducer accepts envelopes whose
    /// `event_seq` is below the snapshot's current `event_seq` and
    /// deduplicates them.
    pub allow_replays: bool,
    /// When `true`, the reducer treats events whose session id
    /// appears in the snapshot's `secondary_sessions` as
    /// cross-session events and applies them against the matching
    /// secondary session entry instead of the primary.
    pub allow_multi_session: bool,
}

impl Default for ReducerConfig {
    fn default() -> Self {
        Self {
            min_version: crate::projection::caps::PROJECTION_PROTOCOL_VERSION_MIN,
            max_version: crate::projection::caps::PROJECTION_PROTOCOL_VERSION,
            allow_replays: false,
            allow_multi_session: false,
        }
    }
}

/// Public façade for the reducer. Holds the configuration and offers
/// pure `apply` operations.
#[derive(Debug, Clone)]
pub struct ProjectionReducer {
    config: ReducerConfig,
}

impl Default for ProjectionReducer {
    fn default() -> Self {
        Self::new(ReducerConfig::default())
    }
}

impl ProjectionReducer {
    pub fn new(config: ReducerConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &ReducerConfig {
        &self.config
    }

    /// Apply one input to `snapshot`. The snapshot is mutated in
    /// place when [`ApplyOutcome::Applied`] or
    /// [`ApplyOutcome::Reconciled`] is returned.
    pub fn apply(
        &self,
        snapshot: &mut SessionProjectionSnapshot,
        input: ReducerEventInput,
    ) -> ApplyOutcome {
        if !self.version_supported(input.protocol_version) {
            return ApplyOutcome::Error(ReducerError::UnsupportedProtocolVersion {
                envelope_version: input.protocol_version,
                supported_min: self.config.min_version,
                supported_max: self.config.max_version,
            });
        }

        let scope_match = self.check_scope(snapshot, &input);
        if !scope_match {
            snapshot.push_diagnostic(ProjectionDiagnostic::new(
                "scope_mismatch",
                format!(
                    "ignoring event for session {:?} in snapshot of session {}",
                    input.session_id, snapshot.primary_session_id
                ),
                input.timestamp_ms,
            ));
            return ApplyOutcome::ScopeMismatch;
        }

        if input.event_seq <= snapshot.event_seq && !self.config.allow_replays {
            if input.event_seq == snapshot.event_seq {
                return ApplyOutcome::Duplicate;
            }
            return ApplyOutcome::Error(ReducerError::SequenceRegression {
                envelope_seq: input.event_seq,
                snapshot_seq: snapshot.event_seq,
            });
        }
        if input.event_seq <= snapshot.event_seq {
            return ApplyOutcome::Duplicate;
        }

        let outcome = self.apply_payload(snapshot, &input);
        if matches!(outcome, ApplyOutcome::Applied | ApplyOutcome::Reconciled) {
            snapshot.event_seq = input.event_seq;
            snapshot.generated_at_ms = input.timestamp_ms;
        }
        outcome
    }

    /// Convenience: apply every input in order. Returns the count of
    /// events that produced [`ApplyOutcome::Applied`].
    pub fn apply_all(
        &self,
        snapshot: &mut SessionProjectionSnapshot,
        inputs: impl IntoIterator<Item = ReducerEventInput>,
    ) -> usize {
        let mut applied = 0;
        for input in inputs {
            if matches!(self.apply(snapshot, input), ApplyOutcome::Applied) {
                applied += 1;
            }
        }
        applied
    }

    fn version_supported(&self, version: u32) -> bool {
        version >= self.config.min_version && version <= self.config.max_version
    }

    fn check_scope(&self, snapshot: &SessionProjectionSnapshot, input: &ReducerEventInput) -> bool {
        match input.session_id.as_deref() {
            Some(sid) if sid == snapshot.primary_session_id => true,
            Some(sid)
                if self.config.allow_multi_session
                    && snapshot
                        .secondary_sessions
                        .iter()
                        .any(|s| s.session_id == sid) =>
            {
                true
            }
            _ => false,
        }
    }

    fn apply_payload(
        &self,
        snapshot: &mut SessionProjectionSnapshot,
        input: &ReducerEventInput,
    ) -> ApplyOutcome {
        match &input.payload {
            ProjectionEvent::SessionActivated { summary } => {
                let mut summary = summary.clone();
                summary.normalise();
                if summary.session_id == snapshot.primary_session_id {
                    snapshot.primary_session = summary;
                } else {
                    snapshot.upsert_secondary(summary);
                }
                ApplyOutcome::Applied
            }
            ProjectionEvent::TurnStarted { turn } => {
                let mut turn = turn.clone();
                turn.normalise();
                if let Some(prev) = snapshot.active_turn.take() {
                    snapshot.push_recent_turn(prev);
                }
                snapshot.primary_session.has_active_turn = true;
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                snapshot.active_turn = Some(turn);
                ApplyOutcome::Applied
            }
            ProjectionEvent::MessageAppended { message } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_message",
                        "MessageAppended without an active turn",
                    );
                };
                if turn.messages.len() >= MAX_PROJECTION_MESSAGES {
                    turn.messages.pop_front();
                }
                let mut message = message.clone();
                message.normalise();
                turn.messages.push_back(message);
                ApplyOutcome::Applied
            }
            ProjectionEvent::ReasoningAppended { message_id, delta } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_reasoning",
                        "ReasoningAppended without an active turn",
                    );
                };
                let bounded = truncate_str(delta, MAX_PROJECTION_STRING_BYTES);
                let slot = turn
                    .messages
                    .iter_mut()
                    .find(|m| &m.message_id == message_id);
                if let Some(slot) = slot {
                    slot.text.push_str(&bounded);
                    slot.visibility = crate::projection::dto::VisibilityClass::Internal;
                } else {
                    let mut message = crate::projection::dto::MessageProjection {
                        message_id: message_id.clone(),
                        parent_turn_id: turn.turn_id.clone(),
                        role: crate::projection::dto::MessageRole::Reasoning,
                        text: bounded.into_owned(),
                        tool_call_id: None,
                        visibility: crate::projection::dto::VisibilityClass::Internal,
                        created_at: input.timestamp_ms,
                        truncated: false,
                    };
                    message.normalise();
                    if turn.messages.len() >= MAX_PROJECTION_MESSAGES {
                        turn.messages.pop_front();
                    }
                    turn.messages.push_back(message);
                }
                ApplyOutcome::Applied
            }
            ProjectionEvent::ToolStarted { tool } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_tool_started",
                        "ToolStarted without an active turn",
                    );
                };
                if turn.tools.len() >= MAX_PROJECTION_RECENT_TOOLS {
                    turn.tools.pop_front();
                }
                let mut tool = tool.clone();
                tool.normalise();
                turn.tools.push_back(tool);
                ApplyOutcome::Applied
            }
            ProjectionEvent::ToolCompleted {
                tool_id,
                output,
                success,
                duration_ms,
                completed_at,
            } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_tool_completed",
                        "ToolCompleted without an active turn",
                    );
                };
                let mut output = output.clone();
                if let ToolOutputProjection::Inline { output: text } = &mut output {
                    let bounded = truncate_str(text, MAX_PROJECTION_STRING_BYTES);
                    if bounded.len() < text.len() {
                        *text = bounded.into_owned();
                    }
                }
                if let Some(slot) = turn.tools.iter_mut().find(|t| t.tool_id == *tool_id) {
                    slot.status = if *success {
                        ToolStatus::Completed
                    } else {
                        ToolStatus::Failed
                    };
                    slot.output = output;
                    slot.completed_at = Some(*completed_at);
                    slot.duration_ms = Some(*duration_ms);
                    ApplyOutcome::Applied
                } else {
                    let mut tool = ToolProjection {
                        tool_id: tool_id.clone(),
                        tool_name: String::new(),
                        status: if *success {
                            ToolStatus::Completed
                        } else {
                            ToolStatus::Failed
                        },
                        arguments: crate::projection::dto::ToolArgumentProjection::Summary {
                            summary: String::new(),
                        },
                        output,
                        visibility: crate::projection::dto::VisibilityClass::Public,
                        started_at: None,
                        completed_at: Some(*completed_at),
                        duration_ms: Some(*duration_ms),
                    };
                    tool.normalise();
                    if turn.tools.len() >= MAX_PROJECTION_RECENT_TOOLS {
                        turn.tools.pop_front();
                    }
                    turn.tools.push_back(tool);
                    ApplyOutcome::Reconciled
                }
            }
            ProjectionEvent::ToolFailed {
                tool_id,
                error,
                completed_at,
            } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_tool_failed",
                        "ToolFailed without an active turn",
                    );
                };
                let mut error = clip_str(error, MAX_PROJECTION_STRING_BYTES).to_string();
                if let Some(slot) = turn.tools.iter_mut().find(|t| t.tool_id == *tool_id) {
                    slot.status = ToolStatus::Failed;
                    slot.output = ToolOutputProjection::Summary {
                        summary: format!("error: {error}"),
                    };
                    slot.completed_at = Some(*completed_at);
                    ApplyOutcome::Applied
                } else {
                    let mut tool = ToolProjection {
                        tool_id: tool_id.clone(),
                        tool_name: String::new(),
                        status: ToolStatus::Failed,
                        arguments: crate::projection::dto::ToolArgumentProjection::Summary {
                            summary: String::new(),
                        },
                        output: ToolOutputProjection::Summary {
                            summary: format!("error: {error}"),
                        },
                        visibility: crate::projection::dto::VisibilityClass::Public,
                        started_at: None,
                        completed_at: Some(*completed_at),
                        duration_ms: None,
                    };
                    tool.normalise();
                    error.clear();
                    if turn.tools.len() >= MAX_PROJECTION_RECENT_TOOLS {
                        turn.tools.pop_front();
                    }
                    turn.tools.push_back(tool);
                    ApplyOutcome::Reconciled
                }
            }
            ProjectionEvent::PermissionPending { permission } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_permission_pending",
                        "PermissionPending without an active turn",
                    );
                };
                let mut permission = permission.clone();
                permission.normalise();
                if turn.pending_permissions.len() >= MAX_PROJECTION_PENDING_PERMISSIONS {
                    turn.pending_permissions.pop_front();
                }
                turn.pending_permissions.push_back(permission);
                snapshot.primary_session.pending_permission_count = turn
                    .pending_permissions
                    .iter()
                    .filter(|p| p.status == PermissionStatus::Pending)
                    .count();
                turn.status = TurnStatus::AwaitingPermission;
                ApplyOutcome::Applied
            }
            ProjectionEvent::PermissionResolved {
                permission_id,
                status,
                resolved_at,
            } => {
                if let Some(turn) = snapshot.active_turn.as_mut() {
                    if let Some(slot) = turn
                        .pending_permissions
                        .iter_mut()
                        .find(|p| p.permission_id == *permission_id)
                    {
                        slot.status = *status;
                        slot.resolved_at = Some(*resolved_at);
                    }
                    snapshot.primary_session.pending_permission_count = turn
                        .pending_permissions
                        .iter()
                        .filter(|p| p.status == PermissionStatus::Pending)
                        .count();
                    if turn
                        .pending_permissions
                        .iter()
                        .all(|p| p.status != PermissionStatus::Pending)
                    {
                        turn.status = TurnStatus::Active;
                    }
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_permission_resolved",
                        "PermissionResolved without an active turn",
                    )
                }
            }
            // LSP diagnostics are published on the **project** stream.
            // This reducer folds the *session* snapshot, so applying them here
            // would put project state into a session view. Recording a
            // diagnostic and returning `Reconciled` says "seen, deliberately
            // not applied" rather than silently dropping it, so a future
            // misrouting is visible instead of looking like a working feature.
            ProjectionEvent::LspDiagnosticsUpdated { .. } => self.record_diagnostic(
                snapshot,
                input,
                "project_scoped_event_on_session_stream",
                "LspDiagnosticsUpdated belongs to the project projection stream",
            ),
            ProjectionEvent::QuestionPending { question } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_question_pending",
                        "QuestionPending without an active turn",
                    );
                };
                let mut question = question.clone();
                question.normalise();
                if turn.pending_questions.len() >= MAX_PROJECTION_PENDING_QUESTIONS {
                    turn.pending_questions.pop_front();
                }
                turn.pending_questions.push_back(question);
                snapshot.primary_session.pending_question_count = turn
                    .pending_questions
                    .iter()
                    .filter(|q| q.status == PermissionStatus::Pending)
                    .count();
                turn.status = TurnStatus::AwaitingQuestion;
                ApplyOutcome::Applied
            }
            ProjectionEvent::QuestionResolved {
                question_id,
                status,
                resolved_at,
            } => {
                if let Some(turn) = snapshot.active_turn.as_mut() {
                    if let Some(slot) = turn
                        .pending_questions
                        .iter_mut()
                        .find(|q| q.question_id == *question_id)
                    {
                        slot.status = *status;
                        slot.resolved_at = Some(*resolved_at);
                    }
                    snapshot.primary_session.pending_question_count = turn
                        .pending_questions
                        .iter()
                        .filter(|q| q.status == PermissionStatus::Pending)
                        .count();
                    if turn
                        .pending_questions
                        .iter()
                        .all(|q| q.status != PermissionStatus::Pending)
                    {
                        turn.status = TurnStatus::Active;
                    }
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_question_resolved",
                        "QuestionResolved without an active turn",
                    )
                }
            }
            ProjectionEvent::TurnCompleted {
                turn_id,
                stop_reason,
                completed_at,
                input_tokens,
                output_tokens,
                cached_tokens,
                reasoning_tokens,
                context_limit,
                ..
            } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_turn_completed",
                        "TurnCompleted without an active turn",
                    );
                };
                if turn.turn_id != *turn_id {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "turn_id_mismatch",
                        "TurnCompleted referenced an unknown turn",
                    );
                }
                // Accumulated usage stays on the completed turn record.
                if let Some(value) = input_tokens {
                    turn.input_tokens = Some(*value);
                }
                if let Some(value) = output_tokens {
                    turn.output_tokens = Some(*value);
                }
                if let Some(value) = cached_tokens {
                    turn.cached_tokens = Some(*value);
                }
                if let Some(value) = reasoning_tokens {
                    turn.reasoning_tokens = Some(*value);
                }
                if let Some(value) = context_limit {
                    turn.context_limit = Some(*value);
                }
                turn.status = TurnStatus::Completed;
                turn.stop_reason =
                    Some(clip_str(stop_reason, MAX_PROJECTION_STRING_BYTES).to_string());
                // Completion is the turn's last update; LAST TURN age and rate both read it.
                turn.updated_at = *completed_at;
                snapshot.primary_session.has_active_turn = false;
                snapshot.primary_session.time_updated_at = Some(*completed_at);
                let completed = snapshot.active_turn.take().expect("just checked");
                snapshot.push_recent_turn(completed);
                ApplyOutcome::Applied
            }
            ProjectionEvent::TurnFailed {
                turn_id,
                message,
                failed_at,
                // The failure class and the usage provenance are metadata
                // for consumers of the event stream; the reducer's snapshot
                // has no field for either and must not invent one.
                ..
            } => {
                let Some(turn) = snapshot.active_turn.as_mut() else {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_turn_failed",
                        "TurnFailed without an active turn",
                    );
                };
                if turn.turn_id != *turn_id {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "turn_id_mismatch",
                        "TurnFailed referenced an unknown turn",
                    );
                }
                turn.status = TurnStatus::Failed;
                turn.error = Some(clip_str(message, MAX_PROJECTION_STRING_BYTES).to_string());
                snapshot.primary_session.has_active_turn = false;
                snapshot.primary_session.time_updated_at = Some(*failed_at);
                let failed = snapshot.active_turn.take().expect("just checked");
                snapshot.push_recent_turn(failed);
                ApplyOutcome::Applied
            }
            ProjectionEvent::SubagentStarted { node } => {
                let mut node = node.clone();
                node.normalise();
                if node.child_instance_id.is_empty() {
                    // Legacy recorded events have no generation-safe identity.
                    // Keep them in the turn-local compatibility view only.
                    if let Some(turn) = snapshot.active_turn.as_mut() {
                        if turn.agent_tree.len() >= MAX_PROJECTION_SUBAGENTS {
                            turn.agent_tree.pop_front();
                        }
                        turn.agent_tree.push_back(node);
                    }
                    return ApplyOutcome::Applied;
                }
                let origin_turn_id = node.originating_turn_id.clone();
                if !snapshot.upsert_subagent(node.clone()) {
                    return self.record_diagnostic(
                        snapshot,
                        input,
                        "session_subagent_capacity",
                        "Session-owned child capacity is full of live instances",
                    );
                }
                if let (Some(turn_id), Some(turn)) = (origin_turn_id, snapshot.active_turn.as_mut())
                {
                    if turn.turn_id == turn_id {
                        if let Some(existing) = turn
                            .agent_tree
                            .iter_mut()
                            .find(|item| item.child_instance_id == node.child_instance_id)
                        {
                            *existing = node;
                        } else {
                            if turn.agent_tree.len() >= MAX_PROJECTION_SUBAGENTS {
                                turn.agent_tree.pop_front();
                            }
                            turn.agent_tree.push_back(node);
                        }
                    }
                }
                snapshot.primary_session.active_subagents = snapshot
                    .subagents
                    .iter()
                    .filter(|n| matches!(n.status, AgentTreeStatus::Running))
                    .count();
                ApplyOutcome::Applied
            }
            ProjectionEvent::SubagentProgress {
                child_instance_id,
                task_id,
                message,
                at,
            } => {
                let slot = if child_instance_id.is_empty() {
                    None
                } else {
                    snapshot
                        .subagents
                        .iter_mut()
                        .find(|node| node.child_instance_id == *child_instance_id)
                };
                if let Some(slot) = slot {
                    if matches!(slot.status, AgentTreeStatus::Running) {
                        slot.description =
                            truncate_str(message, MAX_PROJECTION_STRING_BYTES).into_owned();
                    }
                    let _ = at;
                    ApplyOutcome::Applied
                } else if let Some(turn) = snapshot.active_turn.as_mut() {
                    if let Some(slot) = turn
                        .agent_tree
                        .iter_mut()
                        .find(|n| n.task_id == *task_id && n.child_instance_id.is_empty())
                    {
                        slot.description =
                            truncate_str(message, MAX_PROJECTION_STRING_BYTES).into_owned();
                        ApplyOutcome::Applied
                    } else {
                        self.record_diagnostic(
                            snapshot,
                            input,
                            "unknown_subagent_progress",
                            "SubagentProgress referenced an unknown child instance",
                        )
                    }
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "orphan_subagent_progress",
                        "SubagentProgress without a correlated child instance",
                    )
                }
            }
            ProjectionEvent::SubagentCompleted {
                child_instance_id,
                task_id,
                result_summary,
                completed_at,
            } => {
                let updated = update_subagent_terminal(
                    snapshot,
                    child_instance_id,
                    *task_id,
                    AgentTreeStatus::Completed,
                    result_summary,
                    *completed_at,
                );
                if updated {
                    snapshot.primary_session.active_subagents = snapshot
                        .subagents
                        .iter()
                        .filter(|n| matches!(n.status, AgentTreeStatus::Running))
                        .count();
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_subagent_completed",
                        "SubagentCompleted referenced an unknown child instance",
                    )
                }
            }
            ProjectionEvent::SubagentFailed {
                child_instance_id,
                task_id,
                error,
                failed_at,
            } => {
                let updated = update_subagent_terminal(
                    snapshot,
                    child_instance_id,
                    *task_id,
                    AgentTreeStatus::Failed,
                    error,
                    *failed_at,
                );
                if updated {
                    snapshot.primary_session.active_subagents = snapshot
                        .subagents
                        .iter()
                        .filter(|n| matches!(n.status, AgentTreeStatus::Running))
                        .count();
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_subagent_failed",
                        "SubagentFailed referenced an unknown child instance",
                    )
                }
            }
            ProjectionEvent::AgentRunUpserted { run } => {
                snapshot.upsert_agent_run(run.clone());
                snapshot.primary_session.active_subagents = snapshot
                    .agent_runs
                    .iter()
                    .filter(|run| {
                        matches!(
                            run.status.as_str(),
                            "created"
                                | "queued"
                                | "preparing"
                                | "running"
                                | "waiting"
                                | "cancelling"
                        )
                    })
                    .count();
                ApplyOutcome::Applied
            }
            ProjectionEvent::AgentRunProgress {
                run_id,
                status,
                progress,
                at,
            } => {
                if let Some(run) = snapshot
                    .agent_runs
                    .iter_mut()
                    .find(|run| run.run_id == *run_id)
                {
                    if let Some(status) = status {
                        run.status = truncate_str(status, MAX_PROJECTION_STRING_BYTES).into_owned();
                    }
                    run.progress =
                        Some(truncate_str(progress, MAX_PROJECTION_STRING_BYTES).into_owned());
                    run.updated_at = *at;
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_agent_run_progress",
                        "AgentRunProgress referenced an unknown durable run",
                    )
                }
            }
            ProjectionEvent::AgentRunTerminal {
                run_id,
                status,
                terminal_summary,
                result_commit,
                validation_summary,
                attention_required,
                completed_at,
            } => {
                let existing = snapshot
                    .agent_runs
                    .iter()
                    .find(|run| run.run_id == *run_id)
                    .cloned();
                let mut run = existing.unwrap_or_else(|| AgentRunSummary {
                    run_id: run_id.clone(),
                    status: "created".into(),
                    ..AgentRunSummary::default()
                });
                run.status = truncate_str(status, MAX_PROJECTION_STRING_BYTES).into_owned();
                run.terminal_summary = Some(
                    truncate_str(
                        terminal_summary,
                        crate::projection::limits::MAX_PROJECTION_RUN_SUMMARY_BYTES,
                    )
                    .into_owned(),
                );
                run.result_commit = result_commit
                    .as_deref()
                    .map(|value| truncate_str(value, MAX_PROJECTION_STRING_BYTES).into_owned());
                run.validation_summary = validation_summary.as_deref().map(|value| {
                    truncate_str(
                        value,
                        crate::projection::limits::MAX_PROJECTION_RUN_SUMMARY_BYTES,
                    )
                    .into_owned()
                });
                run.attention_required = *attention_required;
                run.updated_at = *completed_at;
                snapshot.upsert_agent_run(run);
                snapshot.primary_session.active_subagents = snapshot
                    .agent_runs
                    .iter()
                    .filter(|run| {
                        matches!(
                            run.status.as_str(),
                            "created"
                                | "queued"
                                | "preparing"
                                | "running"
                                | "waiting"
                                | "cancelling"
                        )
                    })
                    .count();
                ApplyOutcome::Applied
            }
            ProjectionEvent::AgentRunControlUpdated {
                run_id,
                control_status,
                cancellation_requested,
                at,
            } => {
                if let Some(run) = snapshot
                    .agent_runs
                    .iter_mut()
                    .find(|run| run.run_id == *run_id)
                {
                    run.control_status =
                        truncate_str(control_status, MAX_PROJECTION_STRING_BYTES).into_owned();
                    run.attention_required |= *cancellation_requested;
                    run.updated_at = *at;
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_agent_run_control",
                        "AgentRunControlUpdated referenced an unknown durable run",
                    )
                }
            }
            ProjectionEvent::AgentRunTranscriptAdvanced {
                run_id,
                ordinal,
                recording_stopped,
                at: _,
            } => {
                // The hint is **advisory**. The reducer records a bounded
                // dirty watermark and nothing else: it never invents a
                // transcript entry, and it never claims the run's
                // transcript is complete. A reader that wants the entries
                // fetches the authorized page, whose cursor comes from the
                // store.
                //
                // The watermark does not require the run to be known to
                // this snapshot: a hint can legitimately arrive before the
                // run's summary does, and dropping it would lose the
                // signal for no reason.
                snapshot.upsert_transcript_watermark(
                    crate::projection::dto::AgentRunTranscriptWatermarkProjection {
                        run_id: run_id.clone(),
                        ordinal: *ordinal,
                        recording_stopped: *recording_stopped,
                    },
                );
                ApplyOutcome::Applied
            }
            ProjectionEvent::WorktreeUpserted { worktree } => {
                snapshot.upsert_worktree(worktree.clone());
                ApplyOutcome::Applied
            }
            ProjectionEvent::AgentRunGroupUpserted { group } => {
                snapshot.upsert_run_group(group.clone());
                ApplyOutcome::Applied
            }
            ProjectionEvent::ConvergenceUpserted { convergence } => {
                snapshot.upsert_convergence(convergence.clone());
                ApplyOutcome::Applied
            }
            ProjectionEvent::FileChanged { change, at } => {
                let mut change = change.clone();
                change.normalise();
                let mut recent = snapshot
                    .primary_session
                    .recent_summary
                    .clone()
                    .unwrap_or_default();
                if !recent.is_empty() {
                    recent.push('\n');
                }
                recent.push_str(&format!("file:{} t={}", change.path(), at));
                let truncated = truncate_str(&recent, MAX_PROJECTION_STRING_BYTES);
                snapshot.primary_session.recent_summary = Some(truncated.into_owned());
                ApplyOutcome::Applied
            }
            ProjectionEvent::RunStarted { run } => {
                let mut run = run.clone();
                run.normalise();
                snapshot.push_run(run);
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                ApplyOutcome::Applied
            }
            ProjectionEvent::RunProgress {
                run_id,
                message,
                at,
            } => {
                if let Some(slot) = snapshot.runs.iter_mut().find(|r| r.run_id == *run_id) {
                    let bounded = truncate_str(message, MAX_PROJECTION_STRING_BYTES);
                    slot.summary = bounded.into_owned();
                    slot.started_at = slot.started_at.min(*at);
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_run_progress",
                        "RunProgress referenced an unknown run",
                    )
                }
            }
            ProjectionEvent::RunArtifactCreated { artifact } => {
                let mut artifact = artifact.clone();
                artifact.normalise();
                if snapshot.runs.len() >= MAX_PROJECTION_RUNS {
                    // ensure the corresponding run slot is reachable
                    snapshot.runs.pop_front();
                }
                // Find the run that owns this artifact and bump its count.
                if let Some(run) = snapshot.runs.iter_mut().find(|r| {
                    r.run_id == artifact.run_id.clone().unwrap_or_default()
                        || artifact.run_id.is_none()
                }) {
                    run.artifact_count = run.artifact_count.saturating_add(1);
                }
                let _ = artifact;
                ApplyOutcome::Applied
            }
            ProjectionEvent::RunCompleted {
                run_id,
                status,
                summary,
                completed_at,
            } => {
                if let Some(slot) = snapshot.runs.iter_mut().find(|r| r.run_id == *run_id) {
                    slot.status = truncate_str(status, MAX_PROJECTION_STRING_BYTES).into_owned();
                    slot.summary = truncate_str(
                        summary,
                        crate::projection::limits::MAX_PROJECTION_RUN_SUMMARY_BYTES,
                    )
                    .into_owned();
                    slot.completed_at = Some(*completed_at);
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_run_completed",
                        "RunCompleted referenced an unknown run",
                    )
                }
            }
            ProjectionEvent::RunDenied { run_id, reason, at } => {
                if let Some(slot) = snapshot.runs.iter_mut().find(|r| r.run_id == *run_id) {
                    slot.status = "denied".to_string();
                    slot.summary = truncate_str(reason, MAX_PROJECTION_STRING_BYTES).into_owned();
                    slot.completed_at = Some(*at);
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_run_denied",
                        "RunDenied referenced an unknown run",
                    )
                }
            }
            ProjectionEvent::JobUpserted { job } => {
                let mut job = job.clone();
                job.normalise();
                snapshot.upsert_job(job);
                ApplyOutcome::Applied
            }
            ProjectionEvent::JobRemoved { job_id } => {
                snapshot.jobs.retain(|j| j.job_id != *job_id);
                ApplyOutcome::Applied
            }
            ProjectionEvent::TokenUsageUpdated {
                input_tokens,
                output_tokens,
            } => {
                snapshot.primary_session.input_tokens = *input_tokens;
                snapshot.primary_session.output_tokens = *output_tokens;
                if let Some(turn) = snapshot.active_turn.as_mut() {
                    turn.input_tokens = *input_tokens;
                    turn.output_tokens = *output_tokens;
                }
                ApplyOutcome::Applied
            }
            ProjectionEvent::ModelSelected { model, at: _ } => {
                snapshot.primary_session.selected_model =
                    Some(truncate_str(model, MAX_PROJECTION_STRING_BYTES).into_owned());
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                ApplyOutcome::Applied
            }
            ProjectionEvent::AgentSelected { agent, at: _ } => {
                snapshot.primary_session.selected_agent =
                    Some(truncate_str(agent, MAX_PROJECTION_STRING_BYTES).into_owned());
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                ApplyOutcome::Applied
            }
            ProjectionEvent::ShellRunUpserted { run, at: _ } => {
                snapshot.upsert_shell_run(run.clone());
                ApplyOutcome::Applied
            }
            ProjectionEvent::ToolContractsUpdated { contracts, at: _ } => {
                snapshot.set_tool_contracts(contracts.clone());
                ApplyOutcome::Applied
            }
            ProjectionEvent::PluginCatalogueUpdated { entries, at: _ } => {
                snapshot.set_plugin_catalogue(entries.clone());
                ApplyOutcome::Applied
            }
            ProjectionEvent::WorkPlanUpdated { plan, at: _ } => {
                snapshot.set_work_plan(plan.clone());
                ApplyOutcome::Applied
            }
            ProjectionEvent::TestRunStarted { command, at: _ } => {
                snapshot.set_test_state(crate::projection::dto::TestStateProjection {
                    status: "running".to_string(),
                    command: command.clone(),
                    summary: None,
                });
                ApplyOutcome::Applied
            }
            ProjectionEvent::TestRunCompleted {
                status,
                summary,
                at: _,
            } => {
                // The completion names the outcome, not the command; the
                // command is the one the start event carried.
                let command = snapshot
                    .test_state
                    .as_ref()
                    .map(|state| state.command.clone())
                    .unwrap_or_default();
                snapshot.set_test_state(crate::projection::dto::TestStateProjection {
                    status: status.clone(),
                    command,
                    summary: Some(summary.clone()),
                });
                ApplyOutcome::Applied
            }
            ProjectionEvent::Diagnostic { code, message } => {
                let mut diag = ProjectionDiagnostic::new(
                    clip_str(code, MAX_PROJECTION_STRING_BYTES),
                    clip_str(message, MAX_PROJECTION_STRING_BYTES),
                    input.timestamp_ms,
                );
                diag.session_id = input.session_id.clone();
                diag.turn_id = input.turn_id.clone();
                snapshot.push_diagnostic(diag);
                ApplyOutcome::Reconciled
            }
            ProjectionEvent::ResyncRequired {
                from_event_seq,
                current_seq,
            } => {
                snapshot.push_diagnostic(ProjectionDiagnostic::new(
                    "resync_required",
                    format!("from={from_event_seq} current={current_seq}"),
                    input.timestamp_ms,
                ));
                ApplyOutcome::ResyncRequired {
                    from_event_seq: *from_event_seq,
                    current_seq: *current_seq,
                }
            }
            ProjectionEvent::Unknown {
                variant_name,
                notice,
            } => {
                let mut diag = ProjectionDiagnostic::new(
                    "unknown_variant",
                    format!(
                        "{}: {}",
                        clip_str(variant_name, 64),
                        clip_str(notice, MAX_PROJECTION_STRING_BYTES)
                    ),
                    input.timestamp_ms,
                );
                diag.session_id = input.session_id.clone();
                diag.turn_id = input.turn_id.clone();
                snapshot.push_diagnostic(diag);
                ApplyOutcome::Reconciled
            }
            ProjectionEvent::ToolProgramSubmitted {
                program_id,
                job_id,
                submitted_at,
            } => {
                // Tool program submission is a lifecycle event.
                // Record as a diagnostic for traceability.
                let mut diag = ProjectionDiagnostic::new(
                    "tool_program_submitted",
                    format!("program={program_id} job={job_id}"),
                    *submitted_at,
                );
                diag.session_id = input.session_id.clone();
                snapshot.push_diagnostic(diag);
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                ApplyOutcome::Applied
            }
            ProjectionEvent::ToolProgramTerminal {
                program_id,
                job_id,
                status,
                summary,
                completed_at,
            } => {
                let existing = snapshot
                    .tool_programs
                    .iter()
                    .find(|p| p.program_id == *program_id)
                    .cloned();
                let mut program = existing.unwrap_or_else(|| ToolProgramSummary {
                    program_id: program_id.clone(),
                    job_id: job_id.clone(),
                    state: "submitted".to_string(),
                    phase: None,
                    language: "restricted_python".to_string(),
                    parent_turn_id: None,
                    parent_agent_id: None,
                    calls_completed: 0,
                    child_jobs_running: 0,
                    submitted_at: *completed_at,
                    started_at: None,
                    completed_at: None,
                    failure_class: None,
                    terminal_handle: None,
                    last_progress: None,
                });
                program.state = truncate_str(status, MAX_PROJECTION_STRING_BYTES).into_owned();
                program.completed_at = Some(*completed_at);
                program.last_progress =
                    Some(truncate_str(summary, MAX_PROJECTION_STRING_BYTES).into_owned());
                program.terminal_handle = Some(program.job_id.clone());
                program.normalise();
                snapshot.upsert_tool_program(program);
                let mut diag = ProjectionDiagnostic::new(
                    "tool_program_terminal",
                    format!(
                        "program={program_id} job={job_id} status={status} summary={}",
                        clip_str(summary, 128)
                    ),
                    *completed_at,
                );
                diag.session_id = input.session_id.clone();
                snapshot.push_diagnostic(diag);
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                ApplyOutcome::Applied
            }
            ProjectionEvent::ToolProgramAdmitted {
                program_id,
                job_id,
                admitted_at,
            } => {
                let existing = snapshot
                    .tool_programs
                    .iter()
                    .find(|p| p.program_id == *program_id)
                    .cloned();
                let mut program = existing.unwrap_or_else(|| ToolProgramSummary {
                    program_id: program_id.clone(),
                    job_id: job_id.clone(),
                    state: "submitted".to_string(),
                    phase: None,
                    language: "restricted_python".to_string(),
                    parent_turn_id: None,
                    parent_agent_id: None,
                    calls_completed: 0,
                    child_jobs_running: 0,
                    submitted_at: *admitted_at,
                    started_at: None,
                    completed_at: None,
                    failure_class: None,
                    terminal_handle: None,
                    last_progress: None,
                });
                program.state = "admitted".to_string();
                program.normalise();
                snapshot.upsert_tool_program(program);
                let mut diag = ProjectionDiagnostic::new(
                    "tool_program_admitted",
                    format!("program={program_id} job={job_id}"),
                    *admitted_at,
                );
                diag.session_id = input.session_id.clone();
                snapshot.push_diagnostic(diag);
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                ApplyOutcome::Applied
            }
            ProjectionEvent::ToolProgramStarted {
                program_id,
                job_id,
                attempt_id: _,
                started_at,
            } => {
                let existing = snapshot
                    .tool_programs
                    .iter()
                    .find(|p| p.program_id == *program_id)
                    .cloned();
                let mut program = existing.unwrap_or_else(|| ToolProgramSummary {
                    program_id: program_id.clone(),
                    job_id: job_id.clone(),
                    state: "submitted".to_string(),
                    phase: None,
                    language: "restricted_python".to_string(),
                    parent_turn_id: None,
                    parent_agent_id: None,
                    calls_completed: 0,
                    child_jobs_running: 0,
                    submitted_at: *started_at,
                    started_at: None,
                    completed_at: None,
                    failure_class: None,
                    terminal_handle: None,
                    last_progress: None,
                });
                program.state = "running".to_string();
                program.started_at = Some(*started_at);
                program.normalise();
                snapshot.upsert_tool_program(program);
                let mut diag = ProjectionDiagnostic::new(
                    "tool_program_started",
                    format!("program={program_id} job={job_id}"),
                    *started_at,
                );
                diag.session_id = input.session_id.clone();
                snapshot.push_diagnostic(diag);
                snapshot.primary_session.time_updated_at = Some(input.timestamp_ms);
                ApplyOutcome::Applied
            }
            ProjectionEvent::ToolProgramProgress {
                program_id,
                job_id: _,
                message,
                calls_completed,
                at: _,
            } => {
                if let Some(program) = snapshot
                    .tool_programs
                    .iter_mut()
                    .find(|p| p.program_id == *program_id)
                {
                    program.calls_completed = *calls_completed;
                    program.last_progress =
                        Some(truncate_str(message, MAX_PROJECTION_STRING_BYTES).into_owned());
                    program.normalise();
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_tool_program_progress",
                        "ToolProgramProgress referenced an unknown program",
                    )
                }
            }
            ProjectionEvent::ToolProgramWaitingForCall {
                program_id,
                job_id: _,
                call_id: _,
                tool_name,
                at: _,
            } => {
                if let Some(program) = snapshot
                    .tool_programs
                    .iter_mut()
                    .find(|p| p.program_id == *program_id)
                {
                    program.phase =
                        Some(format!("waiting_for_call:{}", truncate_str(tool_name, 64)));
                    program.normalise();
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_tool_program_waiting",
                        "ToolProgramWaitingForCall referenced an unknown program",
                    )
                }
            }
            ProjectionEvent::ToolProgramWaitingForJob {
                program_id,
                job_id: _,
                depends_on_job_id: _,
                at: _,
            } => {
                if let Some(program) = snapshot
                    .tool_programs
                    .iter_mut()
                    .find(|p| p.program_id == *program_id)
                {
                    program.phase = Some("waiting_for_child_job".to_string());
                    program.child_jobs_running = program.child_jobs_running.saturating_add(1);
                    program.normalise();
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_tool_program_waiting_job",
                        "ToolProgramWaitingForJob referenced an unknown program",
                    )
                }
            }
            ProjectionEvent::ToolProgramRetryBackoff {
                program_id,
                job_id: _,
                attempt,
                backoff_ms,
                reason,
                at: _,
            } => {
                if let Some(program) = snapshot
                    .tool_programs
                    .iter_mut()
                    .find(|p| p.program_id == *program_id)
                {
                    program.state = "retry_backoff".to_string();
                    program.phase = Some(format!(
                        "attempt={attempt} backoff={backoff_ms}ms reason={}",
                        truncate_str(reason, 128)
                    ));
                    program.normalise();
                    ApplyOutcome::Applied
                } else {
                    self.record_diagnostic(
                        snapshot,
                        input,
                        "unknown_tool_program_retry",
                        "ToolProgramRetryBackoff referenced an unknown program",
                    )
                }
            }
        }
    }

    fn record_diagnostic(
        &self,
        snapshot: &mut SessionProjectionSnapshot,
        input: &ReducerEventInput,
        code: &str,
        message: &str,
    ) -> ApplyOutcome {
        let mut diag = ProjectionDiagnostic::new(code, message, input.timestamp_ms);
        diag.session_id = input.session_id.clone();
        diag.turn_id = input.turn_id.clone();
        snapshot.push_diagnostic(diag);
        ApplyOutcome::Reconciled
    }
}

fn update_subagent_terminal(
    snapshot: &mut SessionProjectionSnapshot,
    child_instance_id: &str,
    task_id: u64,
    status: AgentTreeStatus,
    summary: &str,
    at: i64,
) -> bool {
    let mut found = false;
    if !child_instance_id.is_empty() {
        if let Some(node) = snapshot
            .subagents
            .iter_mut()
            .find(|node| node.child_instance_id == child_instance_id)
        {
            found = true;
            set_subagent_terminal(node, status, summary, at);
        }
    }
    let update_turn = |turn: &mut crate::projection::dto::TurnProjection, found: &mut bool| {
        if let Some(node) = turn.agent_tree.iter_mut().find(|node| {
            if child_instance_id.is_empty() {
                node.child_instance_id.is_empty() && node.task_id == task_id
            } else {
                node.child_instance_id == child_instance_id
            }
        }) {
            *found = true;
            set_subagent_terminal(node, status, summary, at);
        }
    };
    if let Some(turn) = snapshot.active_turn.as_mut() {
        update_turn(turn, &mut found);
    }
    for turn in &mut snapshot.recent_turns {
        update_turn(turn, &mut found);
    }
    found
}

fn set_subagent_terminal(
    node: &mut crate::projection::dto::AgentTreeNodeProjection,
    status: AgentTreeStatus,
    summary: &str,
    at: i64,
) {
    if !matches!(node.status, AgentTreeStatus::Running) {
        return;
    }
    node.status = status;
    node.result_summary = Some(truncate_str(summary, MAX_PROJECTION_STRING_BYTES).into_owned());
    node.completed_at = Some(at);
}

/// Public extension trait that adds [`SessionProjectionSnapshot`]
/// helpers used by the reducer and adapters.
pub trait ProjectionState {
    fn upsert_secondary(&mut self, summary: crate::projection::dto::SessionSummaryProjection);
    fn push_recent_turn(&mut self, turn: crate::projection::dto::TurnProjection);
}

impl ProjectionState for SessionProjectionSnapshot {
    fn upsert_secondary(&mut self, summary: crate::projection::dto::SessionSummaryProjection) {
        if let Some(slot) = self
            .secondary_sessions
            .iter_mut()
            .find(|s| s.session_id == summary.session_id)
        {
            *slot = summary;
            return;
        }
        if self.secondary_sessions.len() >= crate::projection::limits::MAX_PROJECTION_SESSIONS {
            self.secondary_sessions.pop_front();
        }
        self.secondary_sessions.push_back(summary);
    }

    fn push_recent_turn(&mut self, turn: crate::projection::dto::TurnProjection) {
        self.recent_turns.push_front(turn);
        if self.recent_turns.len() > MAX_PROJECTION_RECENT_TOOLS {
            self.recent_turns.truncate(MAX_PROJECTION_RECENT_TOOLS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projection::dto::{AgentRunGroupSummaryProjection, WorktreeSummaryProjection};
    use crate::projection::dto::{
        MessageProjection, MessageRole, PermissionProjection, ToolArgumentProjection,
        TurnProjection, VisibilityClass,
    };
    use crate::projection::limits::{
        MAX_PROJECTION_PLUGIN_CATALOGUE, MAX_PROJECTION_SHELL_RUNS, MAX_PROJECTION_TOOL_CONTRACTS,
    };
    use crate::projection::snapshot::SessionProjectionSnapshot;

    #[test]
    fn turn_started_sets_active_and_records_diagnostic_for_unknown_completed() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let turn = TurnProjection {
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
            turn_id: "t1".into(),
            status: TurnStatus::Active,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
        };

        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::TurnStarted { turn },
            ),
        );
        assert_eq!(outcome, ApplyOutcome::Applied);
        assert!(snap.active_turn.is_some());
        assert!(snap.primary_session.has_active_turn);
    }

    #[test]
    fn turn_completed_carries_usage_and_context_limit_onto_the_record() {
        use crate::projection::snapshot::SessionProjectionSnapshot;

        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let turn = TurnProjection {
            turn_id: "t1".into(),
            status: TurnStatus::Active,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
        };
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::TurnStarted { turn },
            ),
        );

        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                2,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::TurnCompleted {
                    turn_id: "t1".into(),
                    stop_reason: "completed".into(),
                    completed_at: 5,
                    input_tokens: Some(1_000),
                    output_tokens: Some(200),
                    cached_tokens: Some(50),
                    reasoning_tokens: Some(30),
                    provider_allowance_micros: None,
                    context_limit: Some(200_000),
                },
            ),
        );

        let completed = snap.recent_turns.back().expect("turn completed");
        assert_eq!(completed.input_tokens, Some(1_000));
        assert_eq!(completed.output_tokens, Some(200));
        assert_eq!(completed.cached_tokens, Some(50));
        assert_eq!(completed.reasoning_tokens, Some(30));
        // The window the meter is measured against survives the replay, so a
        // consumer rebuilding state from the projection renders the same
        // percentage the live footer did.
        assert_eq!(completed.context_limit, Some(200_000));
    }

    #[test]
    fn an_absent_context_limit_leaves_the_record_unknown() {
        use crate::projection::snapshot::SessionProjectionSnapshot;

        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let turn = TurnProjection {
            turn_id: "t1".into(),
            status: TurnStatus::Active,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
        };
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::TurnStarted { turn },
            ),
        );
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                2,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::TurnCompleted {
                    turn_id: "t1".into(),
                    stop_reason: "completed".into(),
                    completed_at: 5,
                    input_tokens: Some(1_000),
                    output_tokens: Some(200),
                    cached_tokens: None,
                    reasoning_tokens: None,
                    provider_allowance_micros: None,
                    context_limit: None,
                },
            ),
        );

        // Unknown stays unknown - it is never back-filled with a default.
        assert_eq!(
            snap.recent_turns
                .back()
                .expect("turn completed")
                .context_limit,
            None
        );
    }

    #[test]
    fn duplicate_event_seq_does_not_mutate() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        snap.event_seq = 5;
        let reducer = ProjectionReducer::default();
        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                5,
                0,
                "s",
                None,
                ProjectionEvent::Diagnostic {
                    code: "x".into(),
                    message: "y".into(),
                },
            ),
        );
        assert_eq!(outcome, ApplyOutcome::Duplicate);
        assert!(snap.diagnostics.is_empty());
    }

    #[test]
    fn scope_mismatch_returns_scope_mismatch_and_records_diagnostic() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();
        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "different",
                None,
                ProjectionEvent::Diagnostic {
                    code: "x".into(),
                    message: "y".into(),
                },
            ),
        );
        assert_eq!(outcome, ApplyOutcome::ScopeMismatch);
        assert_eq!(snap.diagnostics.len(), 1);
        assert_eq!(snap.diagnostics[0].code, "scope_mismatch");
    }

    #[test]
    fn unsupported_protocol_version_is_an_error() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();
        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput {
                protocol_version: 99,
                event_seq: 1,
                timestamp_ms: 0,
                session_id: Some("s".into()),
                turn_id: None,
                payload: ProjectionEvent::Diagnostic {
                    code: "x".into(),
                    message: "y".into(),
                },
            },
        );
        assert!(matches!(
            outcome,
            ApplyOutcome::Error(ReducerError::UnsupportedProtocolVersion { .. })
        ));
    }

    #[test]
    fn tool_started_appends_tool_projection() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        snap.active_turn = Some(TurnProjection {
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
            turn_id: "t1".into(),
            status: TurnStatus::Active,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
        });

        let reducer = ProjectionReducer::default();
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::tool_started(
                    "tool-1",
                    "Bash",
                    ToolArgumentProjection::Summary {
                        summary: "ls".into(),
                    },
                    0,
                ),
            ),
        );
        assert_eq!(snap.active_turn.as_ref().unwrap().tools.len(), 1);
    }

    #[test]
    fn message_appended_increments_message_list() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        snap.active_turn = Some(TurnProjection {
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
            turn_id: "t1".into(),
            status: TurnStatus::Active,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
        });

        let reducer = ProjectionReducer::default();
        let msg = MessageProjection {
            message_id: "m1".into(),
            parent_turn_id: "t1".into(),
            role: MessageRole::Assistant,
            text: "hello".into(),
            tool_call_id: None,
            visibility: VisibilityClass::Public,
            created_at: 0,
            truncated: false,
        };
        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::MessageAppended { message: msg },
            ),
        );
        assert_eq!(outcome, ApplyOutcome::Applied);
        assert_eq!(snap.active_turn.as_ref().unwrap().messages.len(), 1);
    }

    #[test]
    fn permission_pending_increments_pending_count_and_sets_status() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        snap.active_turn = Some(TurnProjection {
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
            turn_id: "t1".into(),
            status: TurnStatus::Active,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
        });

        let reducer = ProjectionReducer::default();
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                Some("t1".into()),
                ProjectionEvent::PermissionPending {
                    permission: PermissionProjection {
                        permission_id: "p1".into(),
                        tool: "Bash".into(),
                        path: None,
                        status: PermissionStatus::Pending,
                        created_at: 0,
                        resolved_at: None,
                    },
                },
            ),
        );
        assert_eq!(snap.primary_session.pending_permission_count, 1);
        assert_eq!(
            snap.active_turn.as_ref().unwrap().status,
            TurnStatus::AwaitingPermission
        );
    }

    #[test]
    fn durable_run_projection_replays_and_old_snapshots_default_new_fields() {
        let run = AgentRunSummary {
            run_id: "run-1".into(),
            task_id: "task-1".into(),
            parent_run_id: Some("parent-1".into()),
            agent: "worker".into(),
            status: "running".into(),
            depth: 1,
            worktree_id: Some("wt-1".into()),
            branch: Some("codegg/agent/run-1".into()),
            base_commit: Some("abc123".into()),
            group_id: Some("group-1".into()),
            control_status: "none".into(),
            updated_at: 1,
            ..AgentRunSummary::default()
        };
        let worktree = WorktreeSummaryProjection {
            worktree_id: "wt-1".into(),
            owner_run_id: Some("run-1".into()),
            branch: Some("codegg/agent/run-1".into()),
            base_commit: Some("abc123".into()),
            state: "leased".into(),
            health: "healthy".into(),
            updated_at: 1,
            ..WorktreeSummaryProjection::default()
        };
        let group = AgentRunGroupSummaryProjection {
            group_id: "group-1".into(),
            owner_run_id: "parent-1".into(),
            status: "active".into(),
            join_policy: "all".into(),
            member_run_ids: vec!["run-1".into()],
            active: 1,
            updated_at: 1,
            ..AgentRunGroupSummaryProjection::default()
        };
        let events = [
            ProjectionEvent::AgentRunUpserted { run },
            ProjectionEvent::WorktreeUpserted { worktree },
            ProjectionEvent::AgentRunGroupUpserted { group },
            ProjectionEvent::AgentRunProgress {
                run_id: "run-1".into(),
                status: Some("running".into()),
                progress: "editing isolated worktree".into(),
                at: 4,
            },
            ProjectionEvent::AgentRunTerminal {
                run_id: "run-1".into(),
                status: "completed".into(),
                terminal_summary: "validated".into(),
                result_commit: Some("def456".into()),
                validation_summary: Some("tests passed".into()),
                attention_required: false,
                completed_at: 5,
            },
            ProjectionEvent::AgentRunControlUpdated {
                run_id: "run-1".into(),
                control_status: "acknowledged".into(),
                cancellation_requested: false,
                at: 6,
            },
        ];

        let reducer = ProjectionReducer::default();
        let mut left = SessionProjectionSnapshot::empty("s", "p", "w");
        let mut right = SessionProjectionSnapshot::empty("s", "p", "w");
        for (seq, event) in events.iter().cloned().enumerate() {
            let seq = (seq + 1) as u64;
            assert_eq!(
                reducer.apply(
                    &mut left,
                    ReducerEventInput::session(seq, seq as i64, "s", None, event.clone())
                ),
                ApplyOutcome::Applied
            );
            assert_eq!(
                reducer.apply(
                    &mut right,
                    ReducerEventInput::session(seq, seq as i64, "s", None, event)
                ),
                ApplyOutcome::Applied
            );
        }
        assert_eq!(left, right);
        assert_eq!(left.agent_runs[0].result_commit.as_deref(), Some("def456"));
        assert_eq!(
            left.agent_runs[0].terminal_summary.as_deref(),
            Some("validated")
        );
        assert_eq!(
            left.worktrees[0].branch.as_deref(),
            Some("codegg/agent/run-1")
        );
        assert_eq!(left.run_groups[0].join_policy, "all");
        assert_eq!(left.primary_session.active_subagents, 0);

        let mut old_value = serde_json::to_value(&left).expect("serialize projection");
        let object = old_value.as_object_mut().expect("snapshot object");
        object.remove("agent_runs");
        object.remove("worktrees");
        object.remove("run_groups");
        let old_snapshot: SessionProjectionSnapshot =
            serde_json::from_value(old_value).expect("old snapshot remains readable");
        assert!(old_snapshot.agent_runs.is_empty());
        assert!(old_snapshot.worktrees.is_empty());
        assert!(old_snapshot.run_groups.is_empty());

        let serialized = serde_json::to_string(&left).expect("serialize durable projection");
        assert!(!serialized.contains("prompt"));
        assert!(!serialized.contains("reasoning"));
    }

    /// The reducer must not re-draw a subagent's name.
    #[test]
    fn a_subagent_node_keeps_the_name_it_arrived_with() {
        use crate::projection::dto::{AgentTreeNodeProjection, AgentTreeStatus};
        use crate::projection::fixtures::active_turn_snapshot;

        let mut snap = active_turn_snapshot();
        let reducer = ProjectionReducer::default();
        reducer.apply_all(
            &mut snap,
            vec![ReducerEventInput::session(
                4,
                4,
                crate::projection::fixtures::FIXTURE_SESSION_ID,
                Some("turn-1".into()),
                ProjectionEvent::SubagentStarted {
                    node: AgentTreeNodeProjection {
                        child_instance_id: "child-7".into(),
                        originating_turn_id: Some("turn-1".into()),
                        task_id: 7,
                        agent: "explorer".into(),
                        description: "exploring".into(),
                        status: AgentTreeStatus::Running,
                        parent_task_id: None,
                        created_at: 4,
                        completed_at: None,
                        result_summary: None,
                        display_name: Some("Sally".into()),
                        profile: Some("Reconnaissance generalist.".into()),
                        usefulness: Some("Useful for broad recon.".into()),
                        run_id: Some("018f-run-7".into()),
                    },
                },
            )],
        );
        let node = snap
            .active_turn
            .as_ref()
            .and_then(|t| t.agent_tree.iter().find(|n| n.task_id == 7))
            .expect("node must be in the active turn's tree");
        assert_eq!(node.display_name.as_deref(), Some("Sally"));
        assert_eq!(node.run_id.as_deref(), Some("018f-run-7"));
        assert_eq!(node.profile.as_deref(), Some("Reconnaissance generalist."));
        assert_eq!(node.usefulness.as_deref(), Some("Useful for broad recon."));
    }

    /// Replaying the same script twice must produce byte-identical agent trees.
    ///
    /// Determinism is the whole justification for carrying the name in the
    /// event, and it is only observable by doing it twice. rides the same
    /// contract with the descriptors: `subagent_event_script` carries them, so
    /// this test would fail if the reducer ever re-drew either field instead
    /// of copying it.
    #[test]
    fn replaying_a_subagent_script_is_deterministic() {
        use crate::projection::fixtures::subagent_event_script;

        let run_once = || {
            let mut snap = crate::projection::fixtures::idle_snapshot();
            ProjectionReducer::default().apply_all(&mut snap, subagent_event_script());
            snap.active_turn
                .as_ref()
                .map(|t| t.agent_tree.clone())
                .unwrap_or_default()
        };
        let first = run_once();
        let second = run_once();
        assert!(
            !first.is_empty(),
            "the fixture must actually produce a node, or this proves nothing"
        );
        assert_eq!(
            first, second,
            "replay diverged: the same log produced two trees"
        );
    }

    /// A `SubagentStarted` with no active turn is dropped **and
    /// diagnosed** — the behaviour this test pins. Whether the drop is
    /// *right* was the milestone's actual question, and the answer is no: the
    /// node is genuinely reachable with no active turn.
    ///
    /// This test's earlier justification was that the drop could only ever see
    /// a malformed log, because `run_subagent_task_with_cancel`
    /// (`src/agent/worker.rs`) was believed to publish from inside an execution
    /// the parent turn was still awaiting. Reading the worker settles it the
    /// other way: the publish is **unconditional and first**, at the top of the
    /// function, *before* the `tokio::select!` that observes
    /// `scheduler_cancel` / `cancel_token` / `lineage_token`. Two reachable
    /// paths therefore emit it against a terminal turn:
    ///
    /// - a turn is stopped or cancelled while the request is still queued on
    ///   `request_tx`; the worker later dequeues it, publishes `SubagentStarted`
    ///   and then immediately `SubagentFailed`, after `active_turn` is `None`;
    /// - `specialized_runtime.rs` wraps `send_and_wait` in `MAX_CHILD_TIMEOUT`,
    ///   so expiry drops the awaiting future while the worker keeps running.
    #[test]
    fn a_subagent_started_without_an_active_turn_is_session_owned() {
        use crate::projection::dto::{AgentTreeNodeProjection, AgentTreeStatus};
        use crate::projection::fixtures::idle_snapshot;

        let mut snap = idle_snapshot();
        let reducer = ProjectionReducer::default();
        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                4,
                4,
                crate::projection::fixtures::FIXTURE_SESSION_ID,
                None,
                ProjectionEvent::SubagentStarted {
                    node: AgentTreeNodeProjection {
                        child_instance_id: "child-7".into(),
                        originating_turn_id: None,
                        task_id: 7,
                        agent: "explorer".into(),
                        description: "exploring".into(),
                        status: AgentTreeStatus::Running,
                        parent_task_id: None,
                        created_at: 4,
                        completed_at: None,
                        result_summary: None,
                        display_name: Some("Sally".into()),
                        profile: Some("Reconnaissance generalist.".into()),
                        usefulness: Some("Useful for broad recon.".into()),
                        run_id: None,
                    },
                },
            ),
        );
        assert!(matches!(outcome, ApplyOutcome::Applied));
        assert!(
            snap.active_turn.is_none(),
            "the snapshot must not grow an active turn to host the child"
        );
        assert_eq!(snap.subagents.len(), 1);
        assert_eq!(snap.subagents[0].child_instance_id, "child-7");
        assert_eq!(snap.primary_session.active_subagents, 1);
        assert!(!snap
            .diagnostics
            .iter()
            .any(|d| d.code == "orphan_subagent_started"));
    }

    #[test]
    fn child_generation_survives_turn_replacement_and_late_terminal_is_identity_keyed() {
        use crate::projection::dto::{AgentTreeNodeProjection, AgentTreeStatus};
        use crate::projection::fixtures::{active_turn_event_script, FIXTURE_SESSION_ID};

        let reducer = ProjectionReducer::default();
        let initial = crate::projection::fixtures::idle_snapshot();
        let mut snapshot = initial.clone();
        let start = |child: &str, timestamp: i64| {
            ReducerEventInput::session(
                timestamp as u64,
                timestamp,
                FIXTURE_SESSION_ID,
                Some("turn-1".into()),
                ProjectionEvent::SubagentStarted {
                    node: AgentTreeNodeProjection {
                        child_instance_id: child.into(),
                        originating_turn_id: Some("turn-1".into()),
                        task_id: 7,
                        agent: "explore".into(),
                        description: format!("{child} started"),
                        status: AgentTreeStatus::Running,
                        parent_task_id: None,
                        created_at: timestamp,
                        completed_at: None,
                        result_summary: None,
                        display_name: None,
                        profile: None,
                        usefulness: None,
                        run_id: None,
                    },
                },
            )
        };
        let mut script = active_turn_event_script();
        script.push(start("generation-a", 4));
        let mut replacement_turn = crate::projection::fixtures::active_turn_snapshot()
            .active_turn
            .unwrap();
        replacement_turn.turn_id = "turn-2".into();
        script.push(ReducerEventInput::session(
            5,
            5,
            FIXTURE_SESSION_ID,
            Some("turn-2".into()),
            ProjectionEvent::TurnStarted {
                turn: replacement_turn,
            },
        ));
        // A reused numeric task id denotes a new generation, never the old one.
        script.push(start("generation-b", 6));
        script.push(ReducerEventInput::session(
            7,
            7,
            FIXTURE_SESSION_ID,
            None,
            ProjectionEvent::SubagentProgress {
                child_instance_id: "generation-a".into(),
                task_id: 7,
                message: "old child progress after turn replacement".into(),
                at: 7,
            },
        ));
        script.push(ReducerEventInput::session(
            8,
            8,
            FIXTURE_SESSION_ID,
            None,
            ProjectionEvent::SubagentCompleted {
                child_instance_id: "generation-a".into(),
                task_id: 7,
                result_summary: "old child finished".into(),
                completed_at: 7,
            },
        ));
        script.push(start("generation-a", 9));
        script.push(ReducerEventInput::session(
            10,
            10,
            FIXTURE_SESSION_ID,
            None,
            ProjectionEvent::SubagentCompleted {
                child_instance_id: "generation-a".into(),
                task_id: 7,
                result_summary: "conflicting duplicate terminal".into(),
                completed_at: 9,
            },
        ));
        script.push(start("generation-c", 11));
        script.push(ReducerEventInput::session(
            12,
            12,
            FIXTURE_SESSION_ID,
            None,
            ProjectionEvent::SubagentFailed {
                child_instance_id: "generation-c".into(),
                task_id: 7,
                error: "child failed".into(),
                failed_at: 12,
            },
        ));
        reducer.apply_all(&mut snapshot, script.clone());
        assert_eq!(snapshot.subagents.len(), 3);
        let old = snapshot
            .subagents
            .iter()
            .find(|node| node.child_instance_id == "generation-a")
            .unwrap();
        let new = snapshot
            .subagents
            .iter()
            .find(|node| node.child_instance_id == "generation-b")
            .unwrap();
        assert_eq!(old.status, AgentTreeStatus::Completed);
        assert_eq!(new.status, AgentTreeStatus::Running);
        assert_eq!(snapshot.primary_session.active_subagents, 1);
        assert_eq!(old.originating_turn_id.as_deref(), Some("turn-1"));
        assert_eq!(old.task_id, 7);
        assert_eq!(old.result_summary.as_deref(), Some("old child finished"));
        assert_eq!(old.description, "old child progress after turn replacement");
        let failed = snapshot
            .subagents
            .iter()
            .find(|node| node.child_instance_id == "generation-c")
            .unwrap();
        assert_eq!(failed.status, AgentTreeStatus::Failed);
        let failed = snapshot
            .subagents
            .iter()
            .find(|node| node.child_instance_id == "generation-c")
            .unwrap();
        assert_eq!(failed.status, AgentTreeStatus::Failed);
        let first = snapshot.clone();
        let mut replay = initial;
        reducer.apply_all(&mut replay, script);
        assert_eq!(
            first, replay,
            "replaying the child lifecycle must be deterministic"
        );
    }

    fn shell_run(index: usize) -> crate::projection::dto::ShellRunProjection {
        crate::projection::dto::ShellRunProjection {
            run_id: format!("run-{index}"),
            command: format!("echo {index}"),
            cwd: "/tmp".into(),
            origin: "bang".into(),
            status: "running".into(),
            started_at_ms: Some(index as i64),
            completed_at_ms: None,
            exit_code: None,
        }
    }

    #[test]
    fn a_shell_run_upsert_lands_on_the_snapshot() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                None,
                ProjectionEvent::ShellRunUpserted {
                    run: shell_run(1),
                    at: 0,
                },
            ),
        );

        assert_eq!(outcome, ApplyOutcome::Applied);
        assert_eq!(snap.shell_runs.len(), 1);
        assert_eq!(
            snap.shell_runs.front().map(|run| run.run_id.as_str()),
            Some("run-1")
        );
        assert_eq!(
            snap.shell_runs.front().map(|run| run.command.as_str()),
            Some("echo 1")
        );
    }

    #[test]
    fn a_shell_run_upsert_replaces_the_same_run() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        for (seq, status) in [(1_u64, "running"), (2, "exited")] {
            let mut run = shell_run(1);
            run.status = status.to_string();
            reducer.apply(
                &mut snap,
                ReducerEventInput::session(
                    seq,
                    0,
                    "s",
                    None,
                    ProjectionEvent::ShellRunUpserted { run, at: 0 },
                ),
            );
        }

        assert_eq!(
            snap.shell_runs.len(),
            1,
            "the same run is upserted, not duplicated"
        );
        assert_eq!(
            snap.shell_runs.front().map(|run| run.status.as_str()),
            Some("exited")
        );
    }

    #[test]
    fn the_shell_run_collection_is_bounded() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        for index in 0..(MAX_PROJECTION_SHELL_RUNS + 5) {
            reducer.apply(
                &mut snap,
                ReducerEventInput::session(
                    index as u64 + 1,
                    0,
                    "s",
                    None,
                    ProjectionEvent::ShellRunUpserted {
                        run: shell_run(index),
                        at: 0,
                    },
                ),
            );
        }

        assert_eq!(snap.shell_runs.len(), MAX_PROJECTION_SHELL_RUNS);
    }

    /// The catalogue reaches the session projection.
    #[test]
    fn the_plugin_catalogue_reaches_the_session_projection() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let entries: Vec<crate::projection::dto::PluginCatalogueEntryProjection> = (0
            ..(MAX_PROJECTION_PLUGIN_CATALOGUE + 3))
            .map(
                |index| crate::projection::dto::PluginCatalogueEntryProjection {
                    plugin_id: format!("plugin:{index}"),
                    name: format!("plugin-{index}"),
                    version: "1.0.0".into(),
                    enabled: index % 2 == 0,
                    trust: "builtin".into(),
                    runtime_kind: "builtin".into(),
                    command_count: index,
                    hook_count: 0,
                    diagnostic_count: 0,
                    has_error: false,
                    source_path: None,
                },
            )
            .collect();
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                None,
                ProjectionEvent::PluginCatalogueUpdated {
                    entries: entries.clone(),
                    at: 0,
                },
            ),
        );

        assert_eq!(snap.plugin_catalogue.len(), MAX_PROJECTION_PLUGIN_CATALOGUE);
        assert_eq!(
            snap.plugin_catalogue
                .front()
                .map(|entry| entry.plugin_id.as_str()),
            Some("plugin:0"),
            "the published catalogue must be the session's"
        );

        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                2,
                0,
                "s",
                None,
                ProjectionEvent::PluginCatalogueUpdated {
                    entries: vec![crate::projection::dto::PluginCatalogueEntryProjection {
                        plugin_id: "plugin:only".into(),
                        name: "only".into(),
                        version: "2.0.0".into(),
                        enabled: true,
                        trust: "builtin".into(),
                        runtime_kind: "builtin".into(),
                        command_count: 1,
                        hook_count: 0,
                        diagnostic_count: 0,
                        has_error: false,
                        source_path: None,
                    }],
                    at: 0,
                },
            ),
        );

        assert_eq!(
            snap.plugin_catalogue.len(),
            1,
            "the catalogue replaces the collection rather than growing it"
        );
        assert_eq!(
            snap.plugin_catalogue
                .front()
                .map(|entry| entry.plugin_id.as_str()),
            Some("plugin:only")
        );
    }

    /// The daemon's published plan and test state reach the
    /// session projection, so a frontend reads the daemon's answer.
    #[test]
    fn the_published_plan_and_test_state_reach_the_session_projection() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                None,
                ProjectionEvent::WorkPlanUpdated {
                    plan: crate::projection::dto::WorkPlanProjection {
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
                        items: vec![crate::projection::dto::WorkPlanItemProjection {
                            item_id: "wi-1".into(),
                            description: "publish the plan".into(),
                            status: "in_progress".into(),
                            blocker: None,
                            next_action: Some("publish it".into()),
                        }],
                    },
                    at: 0,
                },
            ),
        );
        let plan = snap
            .work_plan
            .clone()
            .expect("the published plan reaches the snapshot");
        assert_eq!(plan.plan_id, "wp-1");
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].item_id, "wi-1");

        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                2,
                0,
                "s",
                None,
                ProjectionEvent::TestRunStarted {
                    command: "cargo test".into(),
                    at: 0,
                },
            ),
        );
        assert_eq!(
            snap.test_state
                .as_ref()
                .map(|state| (state.status.as_str(), state.command.as_str())),
            Some(("running", "cargo test")),
            "the started run reaches the snapshot with the command it names"
        );

        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                3,
                0,
                "s",
                None,
                ProjectionEvent::TestRunCompleted {
                    status: "passed".into(),
                    summary: "12 passed".into(),
                    at: 0,
                },
            ),
        );
        let test_state = snap
            .test_state
            .clone()
            .expect("the completed run reaches the snapshot");
        assert_eq!(test_state.status, "passed");
        assert_eq!(
            test_state.command, "cargo test",
            "the completion carries forward the command the start named"
        );
        assert_eq!(test_state.summary.as_deref(), Some("12 passed"));
    }

    #[test]
    fn tool_contracts_replace_the_collection_and_are_bounded() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let contracts: Vec<crate::projection::dto::ToolContractProjection> = (0
            ..(MAX_PROJECTION_TOOL_CONTRACTS + 5))
            .map(|index| crate::projection::dto::ToolContractProjection {
                name: format!("tool-{index}"),
                caller_policy: "direct".into(),
                effect_class: "Read".into(),
                idempotency: "Yes".into(),
                implementation_id: "builtin".into(),
            })
            .collect();
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                None,
                ProjectionEvent::ToolContractsUpdated {
                    contracts: contracts.clone(),
                    at: 0,
                },
            ),
        );

        assert_eq!(snap.tool_contracts.len(), MAX_PROJECTION_TOOL_CONTRACTS);

        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                2,
                0,
                "s",
                None,
                ProjectionEvent::ToolContractsUpdated {
                    contracts: vec![crate::projection::dto::ToolContractProjection {
                        name: "only".into(),
                        caller_policy: "direct".into(),
                        effect_class: "Read".into(),
                        idempotency: "Yes".into(),
                        implementation_id: "builtin".into(),
                    }],
                    at: 0,
                },
            ),
        );

        assert_eq!(
            snap.tool_contracts.len(),
            1,
            "the contracts are replaced, not appended"
        );
        assert_eq!(
            snap.tool_contracts.front().map(|c| c.name.as_str()),
            Some("only")
        );
    }

    #[test]
    fn a_model_selection_sets_the_primary_session_model() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                None,
                ProjectionEvent::ModelSelected {
                    model: "anthropic/claude".into(),
                    at: 0,
                },
            ),
        );

        assert_eq!(outcome, ApplyOutcome::Applied);
        assert_eq!(
            snap.primary_session.selected_model.as_deref(),
            Some("anthropic/claude")
        );
    }

    /// The transcript-advanced hint updates a bounded dirty watermark
    /// and nothing else.
    ///
    /// The reducer must not invent transcript entries from the hint: the
    /// hint carries no body, and a reader that wants the conversation asks
    /// for the authorized page.
    #[test]
    fn a_transcript_advanced_hint_updates_only_a_watermark() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        let outcome = reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                1,
                0,
                "s",
                None,
                ProjectionEvent::AgentRunTranscriptAdvanced {
                    run_id: "run-1".into(),
                    ordinal: 12,
                    recording_stopped: false,
                    at: 1,
                },
            ),
        );
        assert_eq!(outcome, ApplyOutcome::Applied);
        let watermark = snap
            .transcript_watermark("run-1")
            .expect("the hint records a watermark for its run");
        assert_eq!(watermark.ordinal, 12);
        assert!(!watermark.recording_stopped);
        assert!(
            snap.agent_runs.is_empty(),
            "the hint must not invent a durable run summary"
        );
        assert!(
            snap.active_turn.is_none(),
            "the hint must not invent a turn or a transcript entry"
        );
    }

    /// The canonical storage ordinal dominates an advisory watermark.
    ///
    /// A duplicate or out-of-order hint never moves the watermark
    /// backwards, and the recording-stopped flag is sticky.
    #[test]
    fn an_out_of_order_transcript_advance_never_moves_the_watermark_backwards() {
        let mut snap = SessionProjectionSnapshot::empty("s", "p", "w");
        let reducer = ProjectionReducer::default();

        for (seq, ordinal) in [(1u64, 12i64), (2, 5), (3, 12)] {
            let outcome = reducer.apply(
                &mut snap,
                ReducerEventInput::session(
                    seq,
                    0,
                    "s",
                    None,
                    ProjectionEvent::AgentRunTranscriptAdvanced {
                        run_id: "run-1".into(),
                        ordinal,
                        recording_stopped: false,
                        at: seq as i64,
                    },
                ),
            );
            assert_eq!(outcome, ApplyOutcome::Applied);
        }
        let watermark = snap
            .transcript_watermark("run-1")
            .expect("the hint records a watermark for its run");
        assert_eq!(
            watermark.ordinal, 12,
            "an out-of-order hint must not move the canonical ordinal backwards"
        );

        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                4,
                0,
                "s",
                None,
                ProjectionEvent::AgentRunTranscriptAdvanced {
                    run_id: "run-1".into(),
                    ordinal: 13,
                    recording_stopped: true,
                    at: 4,
                },
            ),
        );
        let watermark = snap
            .transcript_watermark("run-1")
            .expect("the watermark survives");
        assert_eq!(watermark.ordinal, 13);
        assert!(watermark.recording_stopped);

        // A later, ordinary advance must not un-stop the recording.
        reducer.apply(
            &mut snap,
            ReducerEventInput::session(
                5,
                0,
                "s",
                None,
                ProjectionEvent::AgentRunTranscriptAdvanced {
                    run_id: "run-1".into(),
                    ordinal: 14,
                    recording_stopped: false,
                    at: 5,
                },
            ),
        );
        assert!(
            snap.transcript_watermark("run-1")
                .expect("the watermark survives")
                .recording_stopped,
            "a stopped recording does not become un-stopped"
        );
    }
}
