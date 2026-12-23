//! [`JobStore`] trait surface plus concrete SQLite and in-memory
//! implementations.
//!
//! The SQLite-backed implementation is authoritative in production. The
//! in-memory implementation provides a hermetic conformance surface for
//! state-machine tests and migration tests that do not need to
//! round-trip through SQL.

use std::collections::{BTreeMap, HashMap, HashSet};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};
use tokio::sync::Mutex as AsyncMutex;

use crate::error::StorageError;
use crate::jobs::{
    AttemptCompletion, AttemptId, AttemptState, CancelOutcome, CancelReason, CancelResult,
    DaemonGeneration, ExecutionSubjectDisposition, ExecutionSubjectProvenance, ExecutionTarget,
    IdempotencyClass, JobAttempt, JobErrorRecord, JobId, JobKind, JobPayload, JobPriority,
    JobRecord, JobSource, NewJob, RecoveryPolicy, RecoveryReport, RemoteExecutionHandle,
    ResourceRequest, RetryPolicy,
};
use crate::workspace::WorkspaceId;

use super::{JobState, JobStore, JobStoreError};

/// The durable id for a job that is about to be created.
///
/// A **scheduled** job's id is derived from its occurrence, so the
/// `job.id` primary key is the durable uniqueness constraint for that
/// occurrence: materializing the same occurrence twice collides with the
/// row an earlier attempt already wrote instead of creating a second job.
/// Every other job keeps a random UUID v4, which cannot collide.
///
/// Because the id is a pure function of the spec, `create_job` can be
/// **idempotent**: creating a job whose id already exists returns the
/// existing job rather than failing or overwriting it. That is what
/// makes a schedule occurrence survive a crash between "the job row was
/// written" and "the occurrence row was written".
fn new_job_id(source: &JobSource) -> JobId {
    match source {
        JobSource::Scheduled {
            schedule_id,
            occurrence,
        } => super::schedule::occurrence_job_id(schedule_id, *occurrence),
        _ => JobId::new_unchecked(uuid::Uuid::new_v4().to_string()),
    }
}

/// Query parameters for [`JobStore::list_jobs`].
#[derive(Debug, Clone, Default)]
pub struct JobStoreQuery {
    pub workspace_id: Option<WorkspaceId>,
    pub states: Vec<JobState>,
    pub kinds: Vec<JobKind>,
    pub session_id: Option<String>,
    pub limit: Option<u32>,
}

/// Compact summary returned by [`JobStore::list_jobs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobSummary {
    pub job_id: JobId,
    pub workspace_id: WorkspaceId,
    pub kind: JobKind,
    pub priority: JobPriority,
    pub state: JobState,
    pub attempt_count: u32,
    pub current_attempt_id: Option<AttemptId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub schedule_id: Option<crate::jobs::ScheduleId>,
    pub cancel_requested_at: Option<DateTime<Utc>>,
    /// `Some(node_id)` for jobs whose target is an Eggwork remote
    /// node; `None` for local jobs. Useful for list views without
    /// exposing the full `ExecutionTarget` payload.
    pub target_node_id: Option<String>,
}

pub fn job_state_to_str(s: JobState) -> &'static str {
    s.as_str()
}

pub fn attempt_state_to_str(s: AttemptState) -> &'static str {
    s.as_str()
}

/// Validate a job-state transition. Returns `Ok(())` if the transition
/// is permitted by the documented state machine.
pub fn validate_state_transition(from: JobState, to: JobState) -> Result<(), JobStoreError> {
    let allowed = job_state_transitions(from);
    if allowed.contains(&to) {
        Ok(())
    } else {
        Err(JobStoreError::InvalidTransition {
            job: String::new(),
            from,
            to,
        })
    }
}

/// The full set of job states a given state may transition into.
/// Centralized here so tests can exhaustively assert against the
/// rules.
pub fn job_state_transitions(from: JobState) -> &'static [JobState] {
    use JobState::*;
    match from {
        Scheduled => &[Queued, Cancelled, Expired],
        Queued => &[Running, Cancelled, Expired, Blocked],
        Running => &[Completed, Failed, Cancelled, TimedOut, Interrupted],
        Completed => &[],
        Failed => &[Queued],
        Cancelled => &[],
        TimedOut => &[Queued],
        Interrupted => &[Queued],
        Blocked => &[Queued, Cancelled, Expired],
        Expired => &[],
    }
}

/// Attempt-state transition table for validating transitions before persistence.
pub fn attempt_state_transitions(from: AttemptState) -> &'static [AttemptState] {
    use AttemptState::*;
    match from {
        Created => &[Admitted, Running, Failed, Cancelled, Interrupted],
        Admitted => &[Running, Failed, Cancelled, Interrupted],
        Running => &[Completed, Failed, Cancelled, TimedOut, Interrupted],
        Completed => &[],
        Failed => &[],
        Cancelled => &[],
        TimedOut => &[],
        Interrupted => &[],
    }
}

/// Validate an attempt-state transition.
pub fn validate_attempt_transition(
    from: AttemptState,
    to: AttemptState,
) -> Result<(), JobStoreError> {
    let allowed = attempt_state_transitions(from);
    if allowed.contains(&to) {
        Ok(())
    } else {
        Err(JobStoreError::InvalidAttemptTransition {
            attempt: String::new(),
            from,
            to,
        })
    }
}

fn serialize_payload(payload: &JobPayload) -> Result<String, JobStoreError> {
    serde_json::to_string(payload).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn deserialize_payload(s: &str) -> Result<JobPayload, JobStoreError> {
    serde_json::from_str(s).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn serialize_source(source: &JobSource) -> Result<String, JobStoreError> {
    serde_json::to_string(source).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn deserialize_source(s: &str) -> Result<JobSource, JobStoreError> {
    serde_json::from_str(s).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn serialize_retry(p: &RetryPolicy) -> Result<String, JobStoreError> {
    serde_json::to_string(p).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn deserialize_retry(s: &str) -> Result<RetryPolicy, JobStoreError> {
    serde_json::from_str(s).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn serialize_resources(r: &ResourceRequest) -> Result<String, JobStoreError> {
    serde_json::to_string(r).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn deserialize_resources(s: &str) -> Result<ResourceRequest, JobStoreError> {
    serde_json::from_str(s).map_err(|e| JobStoreError::Serialization(e.to_string()))
}

fn serialize_error(e: &Option<JobErrorRecord>) -> Result<Option<String>, JobStoreError> {
    match e {
        Some(rec) => serde_json::to_string(rec)
            .map(Some)
            .map_err(|e| JobStoreError::Serialization(e.to_string())),
        None => Ok(None),
    }
}

fn deserialize_error(s: Option<String>) -> Result<Option<JobErrorRecord>, JobStoreError> {
    match s {
        Some(s) => serde_json::from_str(&s)
            .map(Some)
            .map_err(|e| JobStoreError::Serialization(e.to_string())),
        None => Ok(None),
    }
}

fn priority_to_str(p: JobPriority) -> &'static str {
    p.as_str()
}

fn priority_from_str(s: &str) -> JobPriority {
    JobPriority::from_str_lossy(s)
}

/// Convert a persisted i64 counter to its `u32` domain type without
/// silent truncation of corrupt/hostile rows.
fn u32_from_i64(v: i64) -> Result<u32, JobStoreError> {
    u32::try_from(v)
        .map_err(|_| JobStoreError::Storage(StorageError::Database(format!("u32 overflow: {v}"))))
}

/// Map an `ExecutionTarget` to its bounded `target_kind` discriminator.
/// `Local` is the legacy default; `EggworkNode` requires a non-empty
/// `target_node_id` (validated by `ExecutionTarget::validate`).
fn target_kind(target: &ExecutionTarget) -> &'static str {
    match target {
        ExecutionTarget::Local => "local",
        ExecutionTarget::EggworkNode { .. } => "eggwork_node",
    }
}

/// Map an `ExecutionTarget` to its persisted `target_node_id`. `Local`
/// persists as `None` so legacy rows that pre-date the column are
/// indistinguishable from a fresh default.
fn target_node_id(target: &ExecutionTarget) -> Option<&str> {
    target.eggwork_node_id()
}

fn target_from_parts(kind: Option<&str>, node_id: Option<&str>) -> ExecutionTarget {
    match kind {
        Some("eggwork_node") => match node_id {
            Some(node_id) if !node_id.is_empty() => ExecutionTarget::EggworkNode {
                node_id: node_id.to_owned(),
            },
            _ => ExecutionTarget::Local,
        },
        _ => ExecutionTarget::Local,
    }
}

/// Apply the four filter predicates shared by `list_jobs` and
/// `list_job_records`. Centralising the filter keeps the two callers
/// in lock-step when new query fields are added.
fn matches_query(r: &JobRecord, query: &JobStoreQuery) -> bool {
    if let Some(w) = &query.workspace_id {
        if r.workspace_id != *w {
            return false;
        }
    }
    if !query.states.is_empty() && !query.states.contains(&r.state) {
        return false;
    }
    if !query.kinds.is_empty() && !query.kinds.contains(&r.kind) {
        return false;
    }
    if let Some(s) = &query.session_id {
        if r.session_id.as_deref() != Some(s.as_str()) {
            return false;
        }
    }
    true
}

// ── In-memory implementation ──────────────────────────────────────────────

/// In-memory job store. Used for state-machine unit tests and as a
/// fast default for tests that don't need durability. Operations are
/// serialized through an `AsyncMutex` so concurrent attempts to begin
/// a new attempt are correctly single-flighted.
pub struct InMemoryJobStore {
    inner: AsyncMutex<Inner>,
}

#[derive(Default)]
struct Inner {
    jobs: HashMap<JobId, JobRecord>,
    attempts: HashMap<AttemptId, JobAttempt>,
    attempts_by_job: HashMap<JobId, Vec<AttemptId>>,
}

fn begin_attempt_locked(
    guard: &mut Inner,
    id: &JobId,
    generation: &DaemonGeneration,
) -> Result<JobAttempt, JobStoreError> {
    let job = guard
        .jobs
        .get(id)
        .cloned()
        .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
    if matches!(job.state, JobState::Running) {
        return Err(JobStoreError::JobAlreadyRunning(
            id.to_string(),
            job.current_attempt_id
                .map(|a| a.to_string())
                .unwrap_or_default(),
        ));
    }
    if job.state.is_terminal() {
        return Err(JobStoreError::AlreadyTerminal(id.to_string(), job.state));
    }
    validate_state_transition(job.state, JobState::Running).map_err(|mut e| {
        if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
            *s = id.to_string();
        }
        e
    })?;
    let now = Utc::now();
    let attempt_id = AttemptId::new_unchecked(uuid::Uuid::new_v4().to_string());
    let next_seq = job.attempt_count + 1;
    let attempt = JobAttempt {
        attempt_id: attempt_id.clone(),
        job_id: id.clone(),
        sequence: next_seq,
        state: AttemptState::Created,
        daemon_generation: generation.clone(),
        executor: None,
        run_id: None,
        heartbeat_at: None,
        started_at: None,
        completed_at: None,
        error: None,
        created_at: now,
        updated_at: now,
        remote_handle: None,
        source_subject: None,
    };
    let updated_job = JobRecord {
        state: JobState::Running,
        attempt_count: next_seq,
        current_attempt_id: Some(attempt_id.clone()),
        updated_at: now,
        ..job
    };
    guard.attempts.insert(attempt_id.clone(), attempt.clone());
    guard
        .attempts_by_job
        .entry(id.clone())
        .or_default()
        .push(attempt_id);
    guard.jobs.insert(id.clone(), updated_job);
    Ok(attempt)
}

impl InMemoryJobStore {
    pub fn new() -> Self {
        Self {
            inner: AsyncMutex::new(Inner::default()),
        }
    }
}

impl Default for InMemoryJobStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl JobStore for InMemoryJobStore {
    async fn create_job(&self, spec: NewJob) -> Result<JobRecord, JobStoreError> {
        let mut guard = self.inner.lock().await;
        let now = Utc::now();
        let job_id = new_job_id(&spec.source);
        // Idempotent create: a scheduled job's id is a pure function of
        // its occurrence, so a replayed materialization must return the
        // job that already exists rather than overwrite it.
        if let Some(existing) = guard.jobs.get(&job_id) {
            return Ok(existing.clone());
        }
        let record = JobRecord {
            job_id: job_id.clone(),
            workspace_id: spec.workspace_id,
            session_id: spec.session_id,
            turn_id: spec.turn_id,
            kind: spec.kind,
            source: spec.source,
            priority: spec.priority,
            payload: spec.payload,
            resource_request: spec.resource_request,
            timeout: spec.timeout,
            retry_policy: spec.retry_policy,
            idempotency: spec.idempotency,
            state: JobState::Queued,
            current_attempt_id: None,
            attempt_count: 0,
            not_before: spec.not_before,
            deadline: spec.deadline,
            schedule_id: spec.schedule_id,
            created_at: now,
            updated_at: now,
            terminal_at: None,
            cancel_requested_at: None,
            cancel_reason: None,
            depends_on: spec.depends_on,
            labels: HashMap::new(),
            parent_job_id: spec.parent_job_id,
            parent_attempt_id: spec.parent_attempt_id,
            parent_call_id: spec.parent_call_id,
            parent_program_id: spec.parent_program_id,
            parent_instruction_sequence: spec.parent_instruction_sequence,
            relation_kind: spec.relation_kind,
            target: spec.target,
        };
        guard.jobs.insert(job_id.clone(), record.clone());
        Ok(record)
    }

    async fn get_job(&self, id: &JobId) -> Result<Option<JobRecord>, JobStoreError> {
        let guard = self.inner.lock().await;
        Ok(guard.jobs.get(id).cloned())
    }

    async fn set_job_labels(
        &self,
        id: &JobId,
        labels: HashMap<String, String>,
    ) -> Result<JobRecord, JobStoreError> {
        let mut guard = self.inner.lock().await;
        let job = guard
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        let updated = JobRecord { labels, ..job };
        guard.jobs.insert(id.clone(), updated.clone());
        Ok(updated)
    }

    async fn get_jobs(&self, ids: &[JobId]) -> Result<Vec<JobRecord>, JobStoreError> {
        let guard = self.inner.lock().await;
        Ok(ids
            .iter()
            .filter_map(|id| guard.jobs.get(id).cloned())
            .collect())
    }

    async fn list_jobs(&self, query: JobStoreQuery) -> Result<Vec<JobSummary>, JobStoreError> {
        let guard = self.inner.lock().await;
        let mut out: Vec<JobSummary> = guard
            .jobs
            .values()
            .filter(|r| matches_query(r, &query))
            .map(|r| JobSummary {
                job_id: r.job_id.clone(),
                workspace_id: r.workspace_id.clone(),
                kind: r.kind,
                priority: r.priority,
                state: r.state,
                attempt_count: r.attempt_count,
                current_attempt_id: r.current_attempt_id.clone(),
                created_at: r.created_at,
                updated_at: r.updated_at,
                schedule_id: r.schedule_id.clone(),
                cancel_requested_at: r.cancel_requested_at,
                target_node_id: r.target.eggwork_node_id().map(str::to_owned),
            })
            .collect();
        out.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
        if let Some(limit) = query.limit {
            out.truncate(limit as usize);
        }
        Ok(out)
    }

    async fn list_job_records(
        &self,
        query: JobStoreQuery,
    ) -> Result<Vec<JobRecord>, JobStoreError> {
        let guard = self.inner.lock().await;
        let mut out: Vec<JobRecord> = guard
            .jobs
            .values()
            .filter(|r| matches_query(r, &query))
            .cloned()
            .collect();
        out.sort_by_key(|r| std::cmp::Reverse(r.updated_at));
        if let Some(limit) = query.limit {
            out.truncate(limit as usize);
        }
        Ok(out)
    }

    async fn count_jobs_by_kind_state(
        &self,
        states: &[JobState],
    ) -> Result<BTreeMap<String, usize>, JobStoreError> {
        let guard = self.inner.lock().await;
        let mut counts = BTreeMap::new();
        for job in guard.jobs.values() {
            if states.contains(&job.state) {
                *counts.entry(job.kind.as_str().to_string()).or_insert(0) += 1;
            }
        }
        Ok(counts)
    }

    async fn list_attempts(&self, job_id: &JobId) -> Result<Vec<JobAttempt>, JobStoreError> {
        let guard = self.inner.lock().await;
        let ids = match guard.attempts_by_job.get(job_id) {
            Some(ids) => ids.clone(),
            None => return Ok(Vec::new()),
        };
        let mut attempts: Vec<JobAttempt> = ids
            .iter()
            .filter_map(|aid| guard.attempts.get(aid).cloned())
            .collect();
        attempts.sort_by_key(|a| a.sequence);
        Ok(attempts)
    }

    async fn enqueue(&self, id: &JobId) -> Result<JobRecord, JobStoreError> {
        let mut guard = self.inner.lock().await;
        let job = guard
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        validate_state_transition(job.state, JobState::Queued).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = id.to_string();
            }
            e
        })?;
        let now = Utc::now();
        let updated = JobRecord {
            state: JobState::Queued,
            updated_at: now,
            ..job
        };
        guard.jobs.insert(id.clone(), updated.clone());
        Ok(updated)
    }

    async fn begin_attempt(
        &self,
        id: &JobId,
        generation: &DaemonGeneration,
    ) -> Result<JobAttempt, JobStoreError> {
        let mut guard = self.inner.lock().await;
        begin_attempt_locked(&mut guard, id, generation)
    }

    async fn mark_attempt_running(&self, attempt_id: &AttemptId) -> Result<(), JobStoreError> {
        let mut guard = self.inner.lock().await;
        let attempt = guard
            .attempts
            .get(attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(attempt_id.to_string()))?;
        if attempt.state == AttemptState::Running {
            return Ok(());
        }
        validate_attempt_transition(attempt.state, AttemptState::Running).map_err(|mut e| {
            if let JobStoreError::InvalidAttemptTransition {
                attempt: ref mut s, ..
            } = e
            {
                *s = attempt_id.to_string();
            }
            e
        })?;
        let now = Utc::now();
        let updated = JobAttempt {
            state: AttemptState::Running,
            started_at: Some(now),
            heartbeat_at: Some(now),
            updated_at: now,
            ..attempt
        };
        guard.attempts.insert(attempt_id.clone(), updated);
        Ok(())
    }

    async fn set_attempt_executor(
        &self,
        attempt_id: &AttemptId,
        executor: &str,
    ) -> Result<(), JobStoreError> {
        let mut guard = self.inner.lock().await;
        let attempt = guard
            .attempts
            .get(attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(attempt_id.to_string()))?;
        guard.attempts.insert(
            attempt_id.clone(),
            JobAttempt {
                executor: Some(executor.to_string()),
                updated_at: Utc::now(),
                ..attempt
            },
        );
        Ok(())
    }

    async fn set_attempt_remote_handle(
        &self,
        attempt_id: &AttemptId,
        handle: Option<&RemoteExecutionHandle>,
    ) -> Result<(), JobStoreError> {
        let mut guard = self.inner.lock().await;
        let attempt = guard
            .attempts
            .get(attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(attempt_id.to_string()))?;
        guard.attempts.insert(
            attempt_id.clone(),
            JobAttempt {
                remote_handle: handle.cloned(),
                updated_at: Utc::now(),
                ..attempt
            },
        );
        Ok(())
    }

    async fn set_attempt_source_subject_started(
        &self,
        attempt_id: &AttemptId,
        provenance: &ExecutionSubjectProvenance,
    ) -> Result<(), JobStoreError> {
        let json = serde_json::to_string(provenance)
            .map_err(|e| JobStoreError::Serialization(e.to_string()))?;
        if !provenance.validate_started()
            || json.len() > ExecutionSubjectProvenance::MAX_SERIALIZED_BYTES
        {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        let mut guard = self.inner.lock().await;
        let attempt = guard
            .attempts
            .get(attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(attempt_id.to_string()))?;
        if attempt
            .source_subject
            .as_ref()
            .is_some_and(|p| p != provenance)
        {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        guard.attempts.insert(
            attempt_id.clone(),
            JobAttempt {
                source_subject: Some(provenance.clone()),
                updated_at: Utc::now(),
                ..attempt
            },
        );
        Ok(())
    }

    async fn seal_attempt_source_subject(
        &self,
        attempt_id: &AttemptId,
        provenance: &ExecutionSubjectProvenance,
    ) -> Result<(), JobStoreError> {
        if !provenance.validate_sealed() {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        let mut guard = self.inner.lock().await;
        let attempt = guard
            .attempts
            .get(attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(attempt_id.to_string()))?;
        let started = attempt
            .source_subject
            .as_ref()
            .ok_or_else(|| JobStoreError::Conflict(attempt_id.to_string()))?;
        if started.captured != provenance.captured
            || started.sealed.is_some()
            || matches!(provenance.disposition, ExecutionSubjectDisposition::Started)
        {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        guard.attempts.insert(
            attempt_id.clone(),
            JobAttempt {
                source_subject: Some(provenance.clone()),
                updated_at: Utc::now(),
                ..attempt
            },
        );
        Ok(())
    }

    async fn record_heartbeat(
        &self,
        attempt_id: &AttemptId,
        at: DateTime<Utc>,
    ) -> Result<(), JobStoreError> {
        let mut guard = self.inner.lock().await;
        let attempt = guard
            .attempts
            .get(attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(attempt_id.to_string()))?;
        if attempt.state.is_terminal() {
            return Err(JobStoreError::InvalidAttemptTransition {
                attempt: attempt_id.to_string(),
                from: attempt.state,
                to: AttemptState::Running,
            });
        }
        let updated = JobAttempt {
            heartbeat_at: Some(at),
            updated_at: at,
            ..attempt
        };
        guard.attempts.insert(attempt_id.clone(), updated);
        Ok(())
    }

    async fn finish_attempt(
        &self,
        completion: AttemptCompletion,
    ) -> Result<JobRecord, JobStoreError> {
        let mut guard = self.inner.lock().await;
        let attempt = guard
            .attempts
            .get(&completion.attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(completion.attempt_id.to_string()))?;
        validate_attempt_transition(attempt.state, completion.state).map_err(|mut e| {
            if let JobStoreError::InvalidAttemptTransition {
                attempt: ref mut s, ..
            } = e
            {
                *s = completion.attempt_id.to_string();
            }
            e
        })?;
        let job = guard
            .jobs
            .get(&attempt.job_id)
            .cloned()
            .ok_or_else(|| JobStoreError::JobNotFound(attempt.job_id.to_string()))?;
        let now = Utc::now();
        let new_attempt = JobAttempt {
            state: completion.state,
            run_id: completion.run_id.or(attempt.run_id.clone()),
            completed_at: Some(now),
            heartbeat_at: Some(now),
            error: completion.error.clone().or(attempt.error.clone()),
            updated_at: now,
            ..attempt.clone()
        };

        let new_job_state = match completion.state {
            AttemptState::Completed => JobState::Completed,
            AttemptState::Failed => JobState::Failed,
            AttemptState::Cancelled => JobState::Cancelled,
            AttemptState::TimedOut => JobState::TimedOut,
            AttemptState::Interrupted => JobState::Interrupted,
            // Non-terminal completion states do not advance the job.
            AttemptState::Created | AttemptState::Admitted | AttemptState::Running => job.state,
        };
        validate_state_transition(job.state, new_job_state).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = job.job_id.to_string();
            }
            e
        })?;
        guard
            .attempts
            .insert(completion.attempt_id.clone(), new_attempt);
        let terminal = new_job_state.is_terminal();
        let updated_job = JobRecord {
            state: new_job_state,
            current_attempt_id: if terminal {
                None
            } else {
                job.current_attempt_id.clone()
            },
            updated_at: now,
            terminal_at: if terminal { Some(now) } else { job.terminal_at },
            ..job.clone()
        };
        guard
            .jobs
            .insert(updated_job.job_id.clone(), updated_job.clone());
        Ok(updated_job)
    }

    async fn request_cancel(
        &self,
        id: &JobId,
        reason: CancelReason,
    ) -> Result<CancelResult, JobStoreError> {
        let mut guard = self.inner.lock().await;
        let job = guard
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        let now = Utc::now();
        match job.state {
            JobState::Scheduled | JobState::Queued | JobState::Blocked => {
                validate_state_transition(job.state, JobState::Cancelled).map_err(|mut e| {
                    if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                        *s = id.to_string();
                    }
                    e
                })?;
                let updated = JobRecord {
                    state: JobState::Cancelled,
                    cancel_requested_at: Some(now),
                    cancel_reason: Some(reason.reason.clone()),
                    terminal_at: Some(now),
                    updated_at: now,
                    ..job
                };
                guard.jobs.insert(id.clone(), updated);
                Ok(CancelResult {
                    job_id: id.clone(),
                    state: CancelOutcome::Cancelled,
                    terminal: true,
                })
            }
            JobState::Running => {
                let updated = JobRecord {
                    cancel_requested_at: Some(now),
                    cancel_reason: Some(reason.reason.clone()),
                    updated_at: now,
                    ..job
                };
                guard.jobs.insert(id.clone(), updated);
                Ok(CancelResult {
                    job_id: id.clone(),
                    state: CancelOutcome::Requested,
                    terminal: false,
                })
            }
            JobState::Completed
            | JobState::Failed
            | JobState::Cancelled
            | JobState::TimedOut
            | JobState::Expired
            | JobState::Interrupted => Ok(CancelResult {
                job_id: id.clone(),
                state: CancelOutcome::AlreadyTerminal,
                terminal: true,
            }),
        }
    }

    async fn retry_job(
        &self,
        id: &JobId,
        generation: &DaemonGeneration,
        _prior_attempt_id: &AttemptId,
    ) -> Result<JobAttempt, JobStoreError> {
        // `retry_job` is a thin convenience wrapper: re-enqueue (if
        // currently Failed/TimedOut/Interrupted) and start a new
        // attempt. Eligibility is gated by the persisted retry policy.
        let mut guard = self.inner.lock().await;
        let job = guard
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        let prior_attempt = guard
            .attempts
            .get(_prior_attempt_id)
            .cloned()
            .ok_or_else(|| JobStoreError::AttemptNotFound(_prior_attempt_id.to_string()))?;
        if prior_attempt.job_id != *id {
            return Err(JobStoreError::Conflict(id.to_string()));
        }
        let eligible_states = [JobState::Failed, JobState::TimedOut, JobState::Interrupted];
        if !eligible_states.contains(&job.state) {
            return Err(JobStoreError::InvalidTransition {
                job: id.to_string(),
                from: job.state,
                to: JobState::Queued,
            });
        }
        if job.attempt_count >= job.retry_policy.max_attempts {
            return Err(JobStoreError::InvalidPayload(format!(
                "max attempts {} exhausted",
                job.retry_policy.max_attempts
            )));
        }
        if !job.idempotency.is_retry_eligible()
            && !matches!(job.idempotency, IdempotencyClass::Conditional)
        {
            return Err(JobStoreError::InvalidPayload(format!(
                "idempotency {:?} is not auto-retry eligible",
                job.idempotency
            )));
        }
        validate_state_transition(job.state, JobState::Queued).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = id.to_string();
            }
            e
        })?;
        let updated = JobRecord {
            state: JobState::Queued,
            updated_at: Utc::now(),
            ..job
        };
        guard.jobs.insert(id.clone(), updated);
        begin_attempt_locked(&mut guard, id, generation)
    }

    async fn block_job(&self, id: &JobId) -> Result<JobRecord, JobStoreError> {
        let mut guard = self.inner.lock().await;
        let job = guard
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        validate_state_transition(job.state, JobState::Blocked).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = id.to_string();
            }
            e
        })?;
        let now = Utc::now();
        let updated = JobRecord {
            state: JobState::Blocked,
            updated_at: now,
            ..job
        };
        guard.jobs.insert(id.clone(), updated.clone());
        Ok(updated)
    }

    async fn recover_generation(
        &self,
        stale: &DaemonGeneration,
        policy: &RecoveryPolicy,
    ) -> Result<RecoveryReport, JobStoreError> {
        let mut guard = self.inner.lock().await;
        let mut interrupted: u32 = 0;
        let mut requeued: u32 = 0;
        let mut terminals: u32 = 0;
        let now = Utc::now();
        // The `stale` parameter is the *new* daemon generation; we
        // interrupt any non-terminal attempt that originated from a
        // prior generation. This matches the SqliteJobStore
        // implementation: `WHERE daemon_generation != ?`.
        let attempt_ids: Vec<AttemptId> = guard
            .attempts
            .iter()
            .filter_map(|(aid, a)| {
                if a.daemon_generation != *stale && !a.state.is_terminal() {
                    Some(aid.clone())
                } else {
                    None
                }
            })
            .collect();
        let mut touched: HashSet<JobId> = HashSet::new();
        for aid in attempt_ids {
            let Some(attempt) = guard.attempts.get(&aid).cloned() else {
                continue;
            };
            let updated_attempt = JobAttempt {
                state: AttemptState::Interrupted,
                completed_at: Some(now),
                updated_at: now,
                ..attempt.clone()
            };
            guard.attempts.insert(aid.clone(), updated_attempt);
            interrupted += 1;
            touched.insert(attempt.job_id.clone());
        }
        for job_id in &touched {
            let Some(mut job) = guard.jobs.get(job_id).cloned() else {
                continue;
            };
            let eligible = match job.idempotency {
                IdempotencyClass::ReadOnly => policy.requeue_read_only,
                IdempotencyClass::SafeRepeat => policy.requeue_safe_repeat,
                IdempotencyClass::Conditional => policy.requeue_conditional,
                IdempotencyClass::NonIdempotent => policy.requeue_non_idempotent,
                IdempotencyClass::Destructive => policy.requeue_destructive,
            };
            let resumable_tool_program = matches!(job.kind, JobKind::ToolProgram)
                && job.idempotency.is_retry_eligible()
                && job.deadline.is_some_and(|deadline| deadline > now);
            let wants_requeue = eligible
                && job.cancel_requested_at.is_none()
                && (job.attempt_count < job.retry_policy.max_attempts || resumable_tool_program);
            // Route every write through the documented transition
            // table (`validate_state_transition`). States without a
            // legal edge are left untouched rather than corrupted.
            let mut handled = false;
            if wants_requeue
                && (job.state == JobState::Interrupted
                    || validate_state_transition(job.state, JobState::Interrupted).is_ok())
            {
                // Park the stale job on `Interrupted`, then enqueue a
                // fresh attempt via the normal `Interrupted -> Queued`
                // edge.
                if job.state != JobState::Interrupted {
                    job.state = JobState::Interrupted;
                    job.updated_at = now;
                    guard.jobs.insert(job_id.clone(), job.clone());
                }
                debug_assert!(
                    validate_state_transition(JobState::Interrupted, JobState::Queued).is_ok()
                );
                job.state = JobState::Queued;
                job.current_attempt_id = None;
                job.cancel_requested_at = None;
                job.cancel_reason = None;
                job.updated_at = now;
                guard.jobs.insert(job_id.clone(), job.clone());
                requeued += 1;
                handled = true;
            }
            if !handled && job.cancel_requested_at.is_some() {
                // A pending cancel request settles the job on
                // `Cancelled`, reachable from every pre-terminal
                // scheduling state.
                if validate_state_transition(job.state, JobState::Cancelled).is_ok() {
                    job.state = JobState::Cancelled;
                    job.current_attempt_id = None;
                    job.terminal_at = Some(now);
                    job.updated_at = now;
                    guard.jobs.insert(job_id.clone(), job.clone());
                    terminals += 1;
                }
                handled = true;
            }
            if !handled && validate_state_transition(job.state, JobState::Failed).is_ok() {
                // Exhausted/non-requeueable work fails through the
                // normal `Running -> Failed` edge.
                job.state = JobState::Failed;
                job.current_attempt_id = None;
                job.terminal_at = Some(now);
                job.updated_at = now;
                guard.jobs.insert(job_id.clone(), job.clone());
                terminals += 1;
            }
        }
        Ok(RecoveryReport {
            interrupted_attempts: interrupted,
            requeued_jobs: requeued,
            terminal_jobs: terminals,
            schedules_reconciled: 0,
        })
    }

    /// Find all non-terminal direct descendants of a parent job.
    async fn find_descendants(
        &self,
        parent_job_id: &JobId,
    ) -> Result<Vec<JobSummary>, JobStoreError> {
        let guard = self.inner.lock().await;
        // Recursive descendant enumeration via BFS. Finds all
        // non-terminal descendants (children, grandchildren, etc.) of the
        // given parent job.
        let mut summaries = Vec::new();
        let mut queue: Vec<JobId> = vec![parent_job_id.clone()];
        let mut visited: std::collections::HashSet<JobId> = std::collections::HashSet::new();
        visited.insert(parent_job_id.clone());
        while let Some(current) = queue.pop() {
            let mut children = guard
                .jobs
                .values()
                .filter(|job| job.parent_job_id.as_ref().is_some_and(|p| p == &current))
                .collect::<Vec<_>>();
            children.sort_by(|left, right| {
                left.created_at
                    .cmp(&right.created_at)
                    .then_with(|| left.job_id.as_str().cmp(right.job_id.as_str()))
            });
            // Reverse because `queue` is a stack and callers require stable
            // creation/id order.
            for job in children.into_iter().rev() {
                if !visited.insert(job.job_id.clone()) {
                    tracing::warn!(
                        root_job_id = %parent_job_id,
                        current_job_id = %current,
                        repeated_job_id = %job.job_id,
                        "bounded malformed job-lineage cycle while finding descendants"
                    );
                    continue;
                }
                queue.push(job.job_id.clone());
                if !job.state.is_terminal() {
                    summaries.push(JobSummary {
                        job_id: job.job_id.clone(),
                        workspace_id: job.workspace_id.clone(),
                        kind: job.kind,
                        priority: job.priority,
                        state: job.state,
                        attempt_count: job.attempt_count,
                        current_attempt_id: job.current_attempt_id.clone(),
                        created_at: job.created_at,
                        updated_at: job.updated_at,
                        schedule_id: job.schedule_id.clone(),
                        cancel_requested_at: job.cancel_requested_at,
                        target_node_id: job.target.eggwork_node_id().map(str::to_owned),
                    });
                }
            }
        }
        summaries.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.job_id.as_str().cmp(right.job_id.as_str()))
        });
        Ok(summaries)
    }

    /// Cancel all non-terminal descendants of a parent job.
    async fn cancel_descendants(
        &self,
        parent_job_id: &JobId,
        reason: CancelReason,
    ) -> Result<u32, JobStoreError> {
        // Keep the lineage walk and all cancellations under the same lock so
        // no child can be created or transition between the snapshot and the
        // updates.
        let mut guard = self.inner.lock().await;
        let mut queue = vec![parent_job_id.clone()];
        let mut visited = HashSet::from([parent_job_id.clone()]);
        let mut descendants = Vec::new();
        while let Some(current) = queue.pop() {
            let mut children = guard
                .jobs
                .values()
                .filter(|job| job.parent_job_id.as_ref().is_some_and(|p| p == &current))
                .map(|job| (job.job_id.clone(), job.created_at))
                .collect::<Vec<_>>();
            children.sort_by(|left, right| {
                left.1
                    .cmp(&right.1)
                    .then_with(|| left.0.as_str().cmp(right.0.as_str()))
            });
            for (child_id, _) in children.into_iter().rev() {
                if visited.insert(child_id.clone()) {
                    queue.push(child_id.clone());
                    descendants.push(child_id);
                }
            }
        }

        let now = Utc::now();
        let mut cancelled = 0u32;
        for descendant_id in descendants {
            let Some(job) = guard.jobs.get(&descendant_id).cloned() else {
                continue;
            };
            match job.state {
                JobState::Scheduled | JobState::Queued | JobState::Blocked => {
                    guard.jobs.insert(
                        descendant_id.clone(),
                        JobRecord {
                            state: JobState::Cancelled,
                            cancel_requested_at: Some(now),
                            cancel_reason: Some(reason.reason.clone()),
                            terminal_at: Some(now),
                            updated_at: now,
                            ..job
                        },
                    );
                    cancelled += 1;
                }
                JobState::Running => {
                    guard.jobs.insert(
                        descendant_id.clone(),
                        JobRecord {
                            cancel_requested_at: Some(now),
                            cancel_reason: Some(reason.reason.clone()),
                            updated_at: now,
                            ..job
                        },
                    );
                    cancelled += 1;
                }
                _ => {}
            }
        }
        Ok(cancelled)
    }
}

// ── SQLite implementation ─────────────────────────────────────────────────

/// SQLite-backed implementation of [`JobStore`].
pub struct SqliteJobStore {
    pool: SqlitePool,
}

impl SqliteJobStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

#[async_trait]
impl JobStore for SqliteJobStore {
    async fn create_job(&self, spec: NewJob) -> Result<JobRecord, JobStoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let now = Utc::now();
        let job_id = new_job_id(&spec.source);
        let payload_json = serialize_payload(&spec.payload)?;
        let source_json = serialize_source(&spec.source)?;
        let retry_json = serialize_retry(&spec.retry_policy)?;
        let resource_json = serialize_resources(&spec.resource_request)?;
        let kind_str = spec.kind.as_str();
        let priority_str = priority_to_str(spec.priority);
        let timeout_ms = spec
            .timeout
            .map(|timeout| {
                i64::try_from(timeout.as_millis()).map_err(|_| {
                    JobStoreError::InvalidPayload("job timeout exceeds SQLite range".to_string())
                })
            })
            .transpose()?;
        let idempotency_str = match spec.idempotency {
            IdempotencyClass::ReadOnly => "read_only",
            IdempotencyClass::SafeRepeat => "safe_repeat",
            IdempotencyClass::Conditional => "conditional",
            IdempotencyClass::NonIdempotent => "non_idempotent",
            IdempotencyClass::Destructive => "destructive",
        };
        let execute = sqlx::query(
            r#"
            INSERT INTO job (
                id, workspace_id, session_id, turn_id, kind, source_json,
                priority, payload_json, resource_json, retry_json,
                idempotency, state, current_attempt_id, attempt_count,
                not_before, deadline, timeout_ms, schedule_id,
                time_created, time_updated, time_terminal,
                cancel_requested_at, cancel_reason, labels_json,
                parent_job_id, parent_attempt_id, parent_call_id,
                parent_program_id, parent_instruction_sequence, relation_kind,
                target_kind, target_node_id
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued', NULL, 0,
                      ?, ?, ?, ?, ?, ?, NULL, NULL, '{}', '{}', ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(job_id.as_str())
        .bind(spec.workspace_id.as_str())
        .bind(spec.session_id.as_deref())
        .bind(spec.turn_id.as_deref())
        .bind(kind_str)
        .bind(&source_json)
        .bind(priority_str)
        .bind(&payload_json)
        .bind(&resource_json)
        .bind(&retry_json)
        .bind(idempotency_str)
        .bind(spec.not_before.map(|d| d.timestamp_millis()))
        .bind(spec.deadline.map(|d| d.timestamp_millis()))
        .bind(timeout_ms)
        .bind(spec.schedule_id.as_ref().map(|s| s.as_str()))
        .bind(now.timestamp_millis())
        .bind(now.timestamp_millis())
        .bind(spec.parent_job_id.as_ref().map(|id| id.as_str()))
        .bind(spec.parent_attempt_id.as_ref().map(|id| id.as_str()))
        .bind(spec.parent_call_id.as_deref())
        .bind(spec.parent_program_id.as_deref())
        .bind(spec.parent_instruction_sequence.map(i64::from))
        .bind(spec.relation_kind.as_deref())
        .bind(target_kind(&spec.target))
        .bind(target_node_id(&spec.target))
        .execute(&mut *tx)
        .await;
        match execute {
            Ok(_) => {}
            Err(e) => {
                // Idempotent create: a scheduled job's id is a pure
                // function of its occurrence, so a replayed
                // materialization collides with the row an earlier
                // attempt wrote. The `job.id` primary key is the
                // durable uniqueness constraint — return that job
                // instead of creating a second one.
                let duplicate_id = e
                    .as_database_error()
                    .map(|db| db.is_unique_violation())
                    .unwrap_or(false);
                if !duplicate_id {
                    return Err(JobStoreError::Storage(StorageError::Database(
                        e.to_string(),
                    )));
                }
                tx.rollback()
                    .await
                    .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                return self
                    .get_job(&job_id)
                    .await?
                    .ok_or_else(|| JobStoreError::JobNotFound(job_id.to_string()));
            }
        }
        for dep in &spec.depends_on {
            let dep_id = uuid::Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT OR IGNORE INTO job_dependency (id, job_id, depends_on_job_id, condition) VALUES (?, ?, ?, 'completed')"
            )
            .bind(&dep_id)
            .bind(job_id.as_str())
            .bind(dep.as_str())
            .execute(&mut *tx)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        }
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let record = JobRecord {
            job_id,
            workspace_id: spec.workspace_id,
            session_id: spec.session_id,
            turn_id: spec.turn_id,
            kind: spec.kind,
            source: spec.source,
            priority: spec.priority,
            payload: spec.payload,
            resource_request: spec.resource_request,
            timeout: spec.timeout,
            retry_policy: spec.retry_policy,
            idempotency: spec.idempotency,
            state: JobState::Queued,
            current_attempt_id: None,
            attempt_count: 0,
            not_before: spec.not_before,
            deadline: spec.deadline,
            schedule_id: spec.schedule_id,
            created_at: now,
            updated_at: now,
            terminal_at: None,
            cancel_requested_at: None,
            cancel_reason: None,
            depends_on: spec.depends_on,
            labels: HashMap::new(),
            parent_job_id: spec.parent_job_id,
            parent_attempt_id: spec.parent_attempt_id,
            parent_call_id: spec.parent_call_id,
            parent_program_id: spec.parent_program_id,
            parent_instruction_sequence: spec.parent_instruction_sequence,
            relation_kind: spec.relation_kind,
            target: spec.target,
        };
        Ok(record)
    }

    async fn get_job(&self, id: &JobId) -> Result<Option<JobRecord>, JobStoreError> {
        let row = sqlx::query(
            r#"
            SELECT id, workspace_id, session_id, turn_id, kind, source_json,
                   priority, payload_json, resource_json, retry_json,
                   idempotency, state, current_attempt_id, attempt_count,
                   not_before, deadline, timeout_ms, schedule_id,
                   time_created, time_updated, time_terminal,
                   cancel_requested_at, cancel_reason, labels_json,
                   parent_job_id, parent_attempt_id, parent_call_id,
                   parent_program_id, parent_instruction_sequence, relation_kind,
                   target_kind, target_node_id,
                   (SELECT GROUP_CONCAT(depends_on_job_id, ',')
                    FROM job_dependency WHERE job_id = job.id) AS depends_on_csv
            FROM job WHERE id = ?
            "#,
        )
        .bind(id.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(row_to_job(&row)?))
    }

    async fn set_job_labels(
        &self,
        id: &JobId,
        labels: HashMap<String, String>,
    ) -> Result<JobRecord, JobStoreError> {
        let labels_json = serde_json::to_string(&labels)
            .map_err(|e| JobStoreError::Serialization(e.to_string()))?;
        let result = sqlx::query("UPDATE job SET labels_json = ? WHERE id = ?")
            .bind(labels_json)
            .bind(id.as_str())
            .execute(&self.pool)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            return Err(JobStoreError::JobNotFound(id.to_string()));
        }
        self.get_job(id)
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))
    }

    async fn get_jobs(&self, ids: &[JobId]) -> Result<Vec<JobRecord>, JobStoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        const MAX_IDS_PER_QUERY: usize = 900;
        let mut records = Vec::new();
        for batch in ids.chunks(MAX_IDS_PER_QUERY) {
            let placeholders = std::iter::repeat_n("?", batch.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                r#"
                SELECT id, workspace_id, session_id, turn_id, kind, source_json,
                       priority, payload_json, resource_json, retry_json,
                       idempotency, state, current_attempt_id, attempt_count,
                       not_before, deadline, timeout_ms, schedule_id,
                       time_created, time_updated, time_terminal,
                       cancel_requested_at, cancel_reason, labels_json,
                       parent_job_id, parent_attempt_id, parent_call_id,
                       parent_program_id, parent_instruction_sequence, relation_kind,
                       target_kind, target_node_id,
                       (SELECT GROUP_CONCAT(depends_on_job_id, ',')
                        FROM job_dependency WHERE job_id = job.id) AS depends_on_csv
                FROM job WHERE id IN ({placeholders})
                "#
            );
            let mut query = sqlx::query(&sql);
            for id in batch {
                query = query.bind(id.as_str());
            }
            let rows = query
                .fetch_all(&self.pool)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
            records.extend(rows.iter().map(row_to_job).collect::<Result<Vec<_>, _>>()?);
        }
        Ok(records)
    }

    async fn list_jobs(&self, query: JobStoreQuery) -> Result<Vec<JobSummary>, JobStoreError> {
        let mut sql = String::from(
            r#"
            SELECT id, workspace_id, kind, priority, state, attempt_count,
                   current_attempt_id, time_created, time_updated,
                   schedule_id, cancel_requested_at,
                   target_kind, target_node_id
            FROM job WHERE 1=1
            "#,
        );
        if query.workspace_id.is_some() {
            sql.push_str(" AND workspace_id = ?");
        }
        if !query.states.is_empty() {
            sql.push_str(&format!(
                " AND state IN ({})",
                query
                    .states
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if !query.kinds.is_empty() {
            sql.push_str(&format!(
                " AND kind IN ({})",
                query
                    .kinds
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if query.session_id.is_some() {
            sql.push_str(" AND session_id = ?");
        }
        sql.push_str(" ORDER BY time_updated DESC");
        if query.limit.is_some() {
            sql.push_str(" LIMIT ?");
        }
        let mut q = sqlx::query(&sql);
        if let Some(w) = &query.workspace_id {
            q = q.bind(w.as_str());
        }
        for s in &query.states {
            q = q.bind(s.as_str());
        }
        for k in &query.kinds {
            q = q.bind(k.as_str());
        }
        if let Some(s) = &query.session_id {
            q = q.bind(s);
        }
        if let Some(limit) = query.limit {
            q = q.bind(limit as i64);
        }
        let rows = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let out: Vec<JobSummary> = rows
            .into_iter()
            .map(|row| -> Result<JobSummary, JobStoreError> {
                let job_id: String = row.get("id");
                let workspace_id: String = row.get("workspace_id");
                let kind: String = row.get("kind");
                let priority: String = row.get("priority");
                let state: String = row.get("state");
                let attempt_count: i64 = row.get("attempt_count");
                let current_attempt_id: Option<String> = row.get("current_attempt_id");
                let time_created: i64 = row.get("time_created");
                let time_updated: i64 = row.get("time_updated");
                let schedule_id: Option<String> = row.get("schedule_id");
                let cancel_requested_at: Option<i64> = row.get("cancel_requested_at");
                let target_kind: Option<String> = row.get("target_kind");
                let target_node_id: Option<String> = row.get("target_node_id");
                Ok(JobSummary {
                    job_id: JobId::new_unchecked(job_id),
                    workspace_id: WorkspaceId::new_unchecked(workspace_id),
                    kind: JobKind::from_str_lossy(&kind),
                    priority: priority_from_str(&priority),
                    state: JobState::from_str_lossy(&state),
                    attempt_count: u32_from_i64(attempt_count)?,
                    current_attempt_id: current_attempt_id.map(AttemptId::new_unchecked),
                    created_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_created)
                        .unwrap_or_else(Utc::now),
                    updated_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_updated)
                        .unwrap_or_else(Utc::now),
                    schedule_id: schedule_id.map(crate::jobs::ScheduleId::new_unchecked),
                    cancel_requested_at: cancel_requested_at
                        .and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
                    target_node_id: target_from_parts(
                        target_kind.as_deref(),
                        target_node_id.as_deref(),
                    )
                    .eggwork_node_id()
                    .map(str::to_owned),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(out)
    }

    async fn count_jobs_by_kind_state(
        &self,
        states: &[JobState],
    ) -> Result<BTreeMap<String, usize>, JobStoreError> {
        if states.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT kind, COUNT(*) AS count FROM job WHERE state IN (",
        );
        {
            let mut separated = query.separated(", ");
            for state in states {
                separated.push_bind(state.as_str());
            }
        }
        query.push(") GROUP BY kind");
        let rows = query
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let mut counts = BTreeMap::new();
        for row in rows {
            let kind: String = row.get("kind");
            let count: i64 = row.get("count");
            let count = usize::try_from(count).map_err(|_| {
                JobStoreError::Storage(StorageError::Database(format!(
                    "job kind count overflow: {count}"
                )))
            })?;
            counts.insert(kind, count);
        }
        Ok(counts)
    }

    async fn list_job_records(
        &self,
        query: JobStoreQuery,
    ) -> Result<Vec<JobRecord>, JobStoreError> {
        let mut sql = String::from(
            r#"
            SELECT id, workspace_id, session_id, turn_id, kind, source_json,
                   priority, payload_json, resource_json, retry_json,
                   idempotency, state, current_attempt_id, attempt_count,
                   not_before, deadline, timeout_ms, schedule_id,
                   time_created, time_updated, time_terminal,
                   cancel_requested_at, cancel_reason, labels_json,
                   parent_job_id, parent_attempt_id, parent_call_id,
                   parent_program_id, parent_instruction_sequence, relation_kind,
                   target_kind, target_node_id,
                   (SELECT GROUP_CONCAT(depends_on_job_id, ',')
                    FROM job_dependency WHERE job_id = job.id) AS depends_on_csv
            FROM job WHERE 1=1
            "#,
        );
        if query.workspace_id.is_some() {
            sql.push_str(" AND workspace_id = ?");
        }
        if !query.states.is_empty() {
            sql.push_str(&format!(
                " AND state IN ({})",
                query
                    .states
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if !query.kinds.is_empty() {
            sql.push_str(&format!(
                " AND kind IN ({})",
                query
                    .kinds
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if query.session_id.is_some() {
            sql.push_str(" AND session_id = ?");
        }
        sql.push_str(" ORDER BY time_updated DESC");
        if query.limit.is_some() {
            sql.push_str(" LIMIT ?");
        }
        let mut q = sqlx::query(&sql);
        if let Some(w) = &query.workspace_id {
            q = q.bind(w.as_str());
        }
        for s in &query.states {
            q = q.bind(s.as_str());
        }
        for k in &query.kinds {
            q = q.bind(k.as_str());
        }
        if let Some(s) = &query.session_id {
            q = q.bind(s);
        }
        if let Some(limit) = query.limit {
            q = q.bind(limit as i64);
        }
        let rows = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        rows.into_iter().map(|row| row_to_job(&row)).collect()
    }

    async fn list_attempts(&self, job_id: &JobId) -> Result<Vec<JobAttempt>, JobStoreError> {
        let rows = sqlx::query(
            r#"
            SELECT id, job_id, sequence, state, daemon_generation, executor,
                   run_id, heartbeat_at, time_started, time_completed,
                   error_json, time_created, time_updated, remote_handle_json, source_subject_json
            FROM job_attempt
            WHERE job_id = ?
            ORDER BY sequence ASC
            "#,
        )
        .bind(job_id.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let mut attempts = Vec::with_capacity(rows.len());
        for row in rows {
            attempts.push(row_to_attempt(&row)?);
        }
        Ok(attempts)
    }

    async fn enqueue(&self, id: &JobId) -> Result<JobRecord, JobStoreError> {
        let existing = self
            .get_job(id)
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        validate_state_transition(existing.state, JobState::Queued).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = id.to_string();
            }
            e
        })?;
        let now = Utc::now();
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let result = sqlx::query(
            r#"
            UPDATE job SET state = 'queued', time_updated = ?
            WHERE id = ? AND state IN ('scheduled', 'blocked', 'failed',
                                       'timed_out', 'interrupted')
            "#,
        )
        .bind(now.timestamp_millis())
        .bind(id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            drop(tx);
            let current = self
                .get_job(id)
                .await?
                .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
            return Err(JobStoreError::InvalidTransition {
                job: id.to_string(),
                from: current.state,
                to: JobState::Queued,
            });
        }
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        self.get_job(id)
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))
    }

    async fn begin_attempt(
        &self,
        id: &JobId,
        generation: &DaemonGeneration,
    ) -> Result<JobAttempt, JobStoreError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        // Read the authoritative row inside the transaction so a
        // racing transition surfaces as the SQL guard's `Conflict`
        // rather than a misleading pre-transaction
        // `InvalidTransition` classification.
        let row = sqlx::query(
            r#"
            SELECT id, workspace_id, session_id, turn_id, kind, source_json,
                   priority, payload_json, resource_json, retry_json,
                   idempotency, state, current_attempt_id, attempt_count,
                   not_before, deadline, timeout_ms, schedule_id,
                   time_created, time_updated, time_terminal,
                   cancel_requested_at, cancel_reason, labels_json,
                   parent_job_id, parent_attempt_id, parent_call_id,
                   parent_program_id, parent_instruction_sequence, relation_kind,
                   target_kind, target_node_id,
                   (SELECT GROUP_CONCAT(depends_on_job_id, ',')
                    FROM job_dependency WHERE job_id = job.id) AS depends_on_csv
            FROM job WHERE id = ?
            "#,
        )
        .bind(id.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let job = row
            .map(|row| row_to_job(&row))
            .transpose()?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        if matches!(job.state, JobState::Running) {
            return Err(JobStoreError::JobAlreadyRunning(
                id.to_string(),
                job.current_attempt_id
                    .map(|a| a.to_string())
                    .unwrap_or_default(),
            ));
        }
        if job.state.is_terminal() {
            return Err(JobStoreError::AlreadyTerminal(id.to_string(), job.state));
        }
        validate_state_transition(job.state, JobState::Running).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = id.to_string();
            }
            e
        })?;
        let now = Utc::now();
        let attempt_id = AttemptId::new_unchecked(uuid::Uuid::new_v4().to_string());
        let next_seq = job.attempt_count + 1;
        sqlx::query(
            r#"
            INSERT INTO job_attempt (
                id, job_id, sequence, state, daemon_generation, executor,
                run_id, heartbeat_at, time_started, time_completed,
                error_json, time_created, time_updated
            ) VALUES (?, ?, ?, 'created', ?, NULL, NULL, ?, NULL, NULL,
                      NULL, ?, ?)
            "#,
        )
        .bind(attempt_id.as_str())
        .bind(id.as_str())
        .bind(next_seq as i64)
        .bind(generation.as_str())
        .bind(now.timestamp_millis())
        .bind(now.timestamp_millis())
        .bind(now.timestamp_millis())
        .execute(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let updated = sqlx::query(
            r#"
            UPDATE job SET state = 'running', attempt_count = ?,
                           current_attempt_id = ?, time_updated = ?
            WHERE id = ? AND state NOT IN ('running', 'completed', 'failed',
                                           'cancelled', 'timed_out', 'expired')
            "#,
        )
        .bind(next_seq as i64)
        .bind(attempt_id.as_str())
        .bind(now.timestamp_millis())
        .bind(id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if updated.rows_affected() == 0 {
            return Err(JobStoreError::Conflict(id.to_string()));
        }
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        Ok(JobAttempt {
            attempt_id,
            job_id: id.clone(),
            sequence: next_seq,
            state: AttemptState::Created,
            daemon_generation: generation.clone(),
            executor: None,
            run_id: None,
            heartbeat_at: Some(now),
            started_at: None,
            completed_at: None,
            error: None,
            created_at: now,
            updated_at: now,
            remote_handle: None,
            source_subject: None,
        })
    }

    async fn mark_attempt_running(&self, attempt_id: &AttemptId) -> Result<(), JobStoreError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let now = Utc::now();
        let result = sqlx::query(
            r#"
            UPDATE job_attempt
            SET state = 'running', time_started = ?, heartbeat_at = ?,
                time_updated = ?
            WHERE id = ? AND state IN ('created', 'admitted')
            "#,
        )
        .bind(now.timestamp_millis())
        .bind(now.timestamp_millis())
        .bind(now.timestamp_millis())
        .bind(attempt_id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            let row = sqlx::query("SELECT state FROM job_attempt WHERE id = ?")
                .bind(attempt_id.as_str())
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
            let Some(row) = row else {
                return Err(JobStoreError::AttemptNotFound(attempt_id.to_string()));
            };
            let state = AttemptState::from_str_lossy(row.get("state"));
            return Err(JobStoreError::InvalidAttemptTransition {
                attempt: attempt_id.to_string(),
                from: state,
                to: AttemptState::Running,
            });
        }
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        Ok(())
    }

    async fn set_attempt_executor(
        &self,
        attempt_id: &AttemptId,
        executor: &str,
    ) -> Result<(), JobStoreError> {
        let result =
            sqlx::query("UPDATE job_attempt SET executor = ?, time_updated = ? WHERE id = ?")
                .bind(executor)
                .bind(Utc::now().timestamp_millis())
                .bind(attempt_id.as_str())
                .execute(&self.pool)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            return Err(JobStoreError::AttemptNotFound(attempt_id.to_string()));
        }
        Ok(())
    }

    async fn set_attempt_remote_handle(
        &self,
        attempt_id: &AttemptId,
        handle: Option<&RemoteExecutionHandle>,
    ) -> Result<(), JobStoreError> {
        let json = match handle {
            Some(handle) => Some(
                serde_json::to_string(handle)
                    .map_err(|e| JobStoreError::Serialization(e.to_string()))?,
            ),
            None => None,
        };
        let result = sqlx::query(
            "UPDATE job_attempt SET remote_handle_json = ?, time_updated = ? WHERE id = ?",
        )
        .bind(json)
        .bind(Utc::now().timestamp_millis())
        .bind(attempt_id.as_str())
        .execute(&self.pool)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            return Err(JobStoreError::AttemptNotFound(attempt_id.to_string()));
        }
        Ok(())
    }

    async fn set_attempt_source_subject_started(
        &self,
        attempt_id: &AttemptId,
        provenance: &ExecutionSubjectProvenance,
    ) -> Result<(), JobStoreError> {
        let json = serde_json::to_string(provenance)
            .map_err(|e| JobStoreError::Serialization(e.to_string()))?;
        if !provenance.validate_started()
            || json.len() > ExecutionSubjectProvenance::MAX_SERIALIZED_BYTES
        {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        let result = sqlx::query("UPDATE job_attempt SET source_subject_json = ?, time_updated = ? WHERE id = ? AND source_subject_json IS NULL")
            .bind(json).bind(Utc::now().timestamp_millis()).bind(attempt_id.as_str()).execute(&self.pool).await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        Ok(())
    }

    async fn seal_attempt_source_subject(
        &self,
        attempt_id: &AttemptId,
        provenance: &ExecutionSubjectProvenance,
    ) -> Result<(), JobStoreError> {
        if !provenance.validate_sealed() {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        let json = serde_json::to_string(provenance)
            .map_err(|e| JobStoreError::Serialization(e.to_string()))?;
        if json.len() > ExecutionSubjectProvenance::MAX_SERIALIZED_BYTES {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        let started = ExecutionSubjectProvenance {
            schema_version: provenance.schema_version,
            captured: provenance.captured.clone(),
            sealed: None,
            disposition: ExecutionSubjectDisposition::Started,
            seal_kind: provenance.seal_kind,
            unavailable_reason: provenance
                .captured
                .is_none()
                .then_some(provenance.unavailable_reason)
                .flatten(),
            materialization: None,
        };
        let started_json = serde_json::to_string(&started)
            .map_err(|e| JobStoreError::Serialization(e.to_string()))?;
        let result = sqlx::query("UPDATE job_attempt SET source_subject_json = ?, time_updated = ? WHERE id = ? AND source_subject_json = ?")
            .bind(json).bind(Utc::now().timestamp_millis()).bind(attempt_id.as_str()).bind(started_json)
            .execute(&self.pool).await.map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            return Err(JobStoreError::Conflict(attempt_id.to_string()));
        }
        Ok(())
    }

    async fn record_heartbeat(
        &self,
        attempt_id: &AttemptId,
        at: DateTime<Utc>,
    ) -> Result<(), JobStoreError> {
        let result = sqlx::query(
            "UPDATE job_attempt SET heartbeat_at = ?, time_updated = ? \
             WHERE id = ? AND state IN ('created', 'admitted', 'running')",
        )
        .bind(at.timestamp_millis())
        .bind(at.timestamp_millis())
        .bind(attempt_id.as_str())
        .execute(&self.pool)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            let row = sqlx::query("SELECT state FROM job_attempt WHERE id = ?")
                .bind(attempt_id.as_str())
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
            let Some(row) = row else {
                return Err(JobStoreError::AttemptNotFound(attempt_id.to_string()));
            };
            let state = AttemptState::from_str_lossy(row.get("state"));
            return Err(JobStoreError::InvalidAttemptTransition {
                attempt: attempt_id.to_string(),
                from: state,
                to: AttemptState::Running,
            });
        }
        Ok(())
    }

    async fn finish_attempt(
        &self,
        completion: AttemptCompletion,
    ) -> Result<JobRecord, JobStoreError> {
        let now = Utc::now();
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let attempt_row = sqlx::query("SELECT job_id, state FROM job_attempt WHERE id = ?")
            .bind(completion.attempt_id.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let attempt_row = attempt_row
            .ok_or_else(|| JobStoreError::AttemptNotFound(completion.attempt_id.to_string()))?;
        let job_id_str: String = attempt_row.get("job_id");
        let attempt_state_str: String = attempt_row.get("state");
        let attempt_state = AttemptState::from_str_lossy(&attempt_state_str);
        validate_attempt_transition(attempt_state, completion.state).map_err(|mut e| {
            if let JobStoreError::InvalidAttemptTransition {
                attempt: ref mut s, ..
            } = e
            {
                *s = completion.attempt_id.to_string();
            }
            e
        })?;
        let new_job_state = match completion.state {
            AttemptState::Completed => JobState::Completed,
            AttemptState::Failed => JobState::Failed,
            AttemptState::Cancelled => JobState::Cancelled,
            AttemptState::TimedOut => JobState::TimedOut,
            AttemptState::Interrupted => JobState::Interrupted,
            _ => {
                return Err(JobStoreError::InvalidAttemptTransition {
                    attempt: completion.attempt_id.to_string(),
                    from: attempt_state,
                    to: completion.state,
                })
            }
        };
        let job_state_row = sqlx::query("SELECT state FROM job WHERE id = ?")
            .bind(&job_id_str)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?
            .ok_or_else(|| JobStoreError::JobNotFound(job_id_str.clone()))?;
        let job_state_str: String = job_state_row.get("state");
        let job_state = JobState::from_str_lossy(&job_state_str);
        validate_state_transition(job_state, new_job_state).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = job_id_str.clone();
            }
            e
        })?;
        let error_json = serialize_error(&completion.error)?;
        sqlx::query(
            r#"
            UPDATE job_attempt SET state = ?, run_id = COALESCE(?, run_id),
                                   time_completed = ?, time_updated = ?,
                                   error_json = ?, heartbeat_at = ?
            WHERE id = ?
            "#,
        )
        .bind(completion.state.as_str())
        .bind(completion.run_id.as_ref().map(|r| r.as_str()))
        .bind(now.timestamp_millis())
        .bind(now.timestamp_millis())
        .bind(error_json.as_deref())
        .bind(now.timestamp_millis())
        .bind(completion.attempt_id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let terminal = new_job_state.is_terminal();
        let query = if terminal {
            sqlx::query(
                r#"
                UPDATE job SET state = ?, current_attempt_id = NULL,
                               time_updated = ?, time_terminal = ?
                WHERE id = ?
                "#,
            )
        } else {
            sqlx::query(
                r#"
                UPDATE job SET state = ?, time_updated = ?
                WHERE id = ?
                "#,
            )
        };
        let q = query
            .bind(new_job_state.as_str())
            .bind(now.timestamp_millis());
        let q = if terminal {
            q.bind(now.timestamp_millis()).bind(job_id_str.clone())
        } else {
            q.bind(job_id_str.clone())
        };
        let result = q
            .execute(&mut *tx)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            return Err(JobStoreError::Conflict(job_id_str.clone()));
        }
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        self.get_job(&JobId::new_unchecked(job_id_str))
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound("<unknown>".to_string()))
    }

    async fn request_cancel(
        &self,
        id: &JobId,
        reason: CancelReason,
    ) -> Result<CancelResult, JobStoreError> {
        let existing = self
            .get_job(id)
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        let now = Utc::now();
        match existing.state {
            JobState::Scheduled | JobState::Queued | JobState::Blocked => {
                validate_state_transition(existing.state, JobState::Cancelled).map_err(
                    |mut e| {
                        if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                            *s = id.to_string();
                        }
                        e
                    },
                )?;
                let mut tx =
                    self.pool.begin().await.map_err(|e| {
                        JobStoreError::Storage(StorageError::Database(e.to_string()))
                    })?;
                let result = sqlx::query(
                    r#"
                    UPDATE job SET state = 'cancelled', cancel_requested_at = ?,
                                   cancel_reason = ?, time_updated = ?,
                                   time_terminal = ?
                    WHERE id = ? AND state IN ('scheduled', 'queued', 'blocked')
                    "#,
                )
                .bind(now.timestamp_millis())
                .bind(&reason.reason)
                .bind(now.timestamp_millis())
                .bind(now.timestamp_millis())
                .bind(id.as_str())
                .execute(&mut *tx)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                if result.rows_affected() == 0 {
                    // A concurrent transition moved the job out of the
                    // cancellable set between the read above and this
                    // update; refuse to overwrite it.
                    return Err(JobStoreError::Conflict(id.to_string()));
                }
                tx.commit()
                    .await
                    .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                Ok(CancelResult {
                    job_id: id.clone(),
                    state: CancelOutcome::Cancelled,
                    terminal: true,
                })
            }
            JobState::Running => {
                let result = sqlx::query(
                    r#"
                    UPDATE job SET cancel_requested_at = ?, cancel_reason = ?,
                                   time_updated = ?
                    WHERE id = ? AND state = 'running'
                    "#,
                )
                .bind(now.timestamp_millis())
                .bind(&reason.reason)
                .bind(now.timestamp_millis())
                .bind(id.as_str())
                .execute(&self.pool)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                if result.rows_affected() == 0 {
                    return Err(JobStoreError::Conflict(id.to_string()));
                }
                Ok(CancelResult {
                    job_id: id.clone(),
                    state: CancelOutcome::Requested,
                    terminal: false,
                })
            }
            _ => Ok(CancelResult {
                job_id: id.clone(),
                state: CancelOutcome::AlreadyTerminal,
                terminal: true,
            }),
        }
    }

    async fn retry_job(
        &self,
        id: &JobId,
        generation: &DaemonGeneration,
        prior_attempt_id: &AttemptId,
    ) -> Result<JobAttempt, JobStoreError> {
        let existing = self
            .get_job(id)
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        let prior = sqlx::query("SELECT job_id FROM job_attempt WHERE id = ?")
            .bind(prior_attempt_id.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let prior =
            prior.ok_or_else(|| JobStoreError::AttemptNotFound(prior_attempt_id.to_string()))?;
        let prior_job: String = prior.get("job_id");
        if prior_job != id.as_str() {
            return Err(JobStoreError::Conflict(id.to_string()));
        }
        let eligible_states = [JobState::Failed, JobState::TimedOut, JobState::Interrupted];
        if !eligible_states.contains(&existing.state) {
            return Err(JobStoreError::InvalidTransition {
                job: id.to_string(),
                from: existing.state,
                to: JobState::Queued,
            });
        }
        if existing.attempt_count >= existing.retry_policy.max_attempts {
            return Err(JobStoreError::InvalidPayload(format!(
                "max attempts {} exhausted",
                existing.retry_policy.max_attempts
            )));
        }
        if !existing.idempotency.is_retry_eligible()
            && !matches!(existing.idempotency, IdempotencyClass::Conditional)
        {
            return Err(JobStoreError::InvalidPayload(format!(
                "idempotency {:?} is not auto-retry eligible",
                existing.idempotency
            )));
        }
        self.enqueue(id).await?;
        self.begin_attempt(id, generation).await
    }

    async fn block_job(&self, id: &JobId) -> Result<JobRecord, JobStoreError> {
        let existing = self
            .get_job(id)
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))?;
        validate_state_transition(existing.state, JobState::Blocked).map_err(|mut e| {
            if let JobStoreError::InvalidTransition { job: ref mut s, .. } = e {
                *s = id.to_string();
            }
            e
        })?;
        let now = Utc::now();
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let result = sqlx::query(
            "UPDATE job SET state = 'blocked', time_updated = ? WHERE id = ? AND state = 'queued'",
        )
        .bind(now.timestamp_millis())
        .bind(id.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        if result.rows_affected() == 0 {
            // A concurrent transition moved the job out of `queued`
            // between the read above and this update.
            return Err(JobStoreError::InvalidTransition {
                job: id.to_string(),
                from: existing.state,
                to: JobState::Blocked,
            });
        }
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        self.get_job(id)
            .await?
            .ok_or_else(|| JobStoreError::JobNotFound(id.to_string()))
    }

    async fn recover_generation(
        &self,
        stale: &DaemonGeneration,
        policy: &RecoveryPolicy,
    ) -> Result<RecoveryReport, JobStoreError> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let now = Utc::now();
        let attempt_rows = sqlx::query(
            r#"
            SELECT id, job_id FROM job_attempt
            WHERE daemon_generation != ? AND state IN ('created', 'admitted', 'running')
            "#,
        )
        .bind(stale.as_str())
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let mut interrupted: u32 = 0;
        let mut requeued: u32 = 0;
        let mut terminals: u32 = 0;
        let mut touched: std::collections::HashSet<String> = std::collections::HashSet::new();
        for row in attempt_rows {
            let attempt_id: String = row.get("id");
            let job_id: String = row.get("job_id");
            sqlx::query(
                r#"
                UPDATE job_attempt SET state = 'interrupted', time_completed = ?,
                                       time_updated = ?, heartbeat_at = ?
                WHERE id = ?
                "#,
            )
            .bind(now.timestamp_millis())
            .bind(now.timestamp_millis())
            .bind(now.timestamp_millis())
            .bind(&attempt_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
            interrupted += 1;
            touched.insert(job_id);
        }
        for job_id in &touched {
            let job_row = sqlx::query(
                r#"
                SELECT state, kind, attempt_count, retry_json, idempotency,
                       current_attempt_id, deadline, cancel_requested_at
                FROM job WHERE id = ?
                "#,
            )
            .bind(job_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
            let current_state: String = job_row.get("state");
            let kind = JobKind::from_str_lossy(job_row.get::<String, _>("kind").as_str());
            let attempt_count: i64 = job_row.get("attempt_count");
            let retry_json: String = job_row.get("retry_json");
            let idempotency_str: String = job_row.get("idempotency");
            let current_attempt_id: Option<String> = job_row.get("current_attempt_id");
            let deadline = job_row
                .get::<Option<i64>, _>("deadline")
                .and_then(chrono::DateTime::<Utc>::from_timestamp_millis);
            let cancel_requested_at: Option<i64> = job_row.get("cancel_requested_at");
            let retry_policy: RetryPolicy = deserialize_retry(&retry_json)?;
            let idempotency = match idempotency_str.as_str() {
                "read_only" => IdempotencyClass::ReadOnly,
                "safe_repeat" => IdempotencyClass::SafeRepeat,
                "conditional" => IdempotencyClass::Conditional,
                "non_idempotent" => IdempotencyClass::NonIdempotent,
                "destructive" => IdempotencyClass::Destructive,
                _ => IdempotencyClass::NonIdempotent,
            };
            let eligible = match idempotency {
                IdempotencyClass::ReadOnly => policy.requeue_read_only,
                IdempotencyClass::SafeRepeat => policy.requeue_safe_repeat,
                IdempotencyClass::Conditional => policy.requeue_conditional,
                IdempotencyClass::NonIdempotent => policy.requeue_non_idempotent,
                IdempotencyClass::Destructive => policy.requeue_destructive,
            };
            if JobState::from_str_lossy(&current_state).is_terminal() {
                continue;
            }
            let current = JobState::from_str_lossy(&current_state);
            let resumable_tool_program = matches!(kind, JobKind::ToolProgram)
                && idempotency.is_retry_eligible()
                && deadline.is_some_and(|deadline| deadline > now);
            let wants_requeue = eligible
                && cancel_requested_at.is_none()
                && ((attempt_count as u32) < retry_policy.max_attempts || resumable_tool_program);
            // Route every write through the documented transition
            // table (`validate_state_transition`). States without a
            // legal edge are left untouched rather than corrupted.
            let mut handled = false;
            if wants_requeue
                && (current == JobState::Interrupted
                    || validate_state_transition(current, JobState::Interrupted).is_ok())
            {
                // Two UPDATEs in the same transaction: park the stale
                // job on 'interrupted', then enqueue a fresh attempt
                // via the normal `Interrupted -> Queued` edge.
                if current != JobState::Interrupted {
                    sqlx::query(
                        "UPDATE job SET state = 'interrupted', current_attempt_id = NULL,
                                        time_updated = ?
                         WHERE id = ? AND state NOT IN ('completed', 'failed', 'cancelled',
                                                        'timed_out', 'expired')",
                    )
                    .bind(now.timestamp_millis())
                    .bind(job_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                }
                debug_assert!(
                    validate_state_transition(JobState::Interrupted, JobState::Queued).is_ok()
                );
                sqlx::query(
                    "UPDATE job SET state = 'queued', current_attempt_id = NULL,
                                    cancel_requested_at = NULL,
                                    cancel_reason = NULL, time_updated = ?
                     WHERE id = ? AND state = 'interrupted'",
                )
                .bind(now.timestamp_millis())
                .bind(job_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                requeued += 1;
                handled = true;
            }
            if !handled && cancel_requested_at.is_some() {
                // A pending cancel request settles the job on
                // `Cancelled`, reachable from every pre-terminal
                // scheduling state.
                if validate_state_transition(current, JobState::Cancelled).is_ok() {
                    sqlx::query(
                        "UPDATE job SET state = 'cancelled', current_attempt_id = NULL,
                                        time_updated = ?, time_terminal = ?
                         WHERE id = ?",
                    )
                    .bind(now.timestamp_millis())
                    .bind(now.timestamp_millis())
                    .bind(job_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                    terminals += 1;
                }
                handled = true;
            }
            if !handled && validate_state_transition(current, JobState::Failed).is_ok() {
                // Exhausted/non-requeueable work fails through the
                // normal `Running -> Failed` edge.
                sqlx::query(
                    "UPDATE job SET state = 'failed', current_attempt_id = NULL,
                                    time_updated = ?, time_terminal = ?
                     WHERE id = ?",
                )
                .bind(now.timestamp_millis())
                .bind(now.timestamp_millis())
                .bind(job_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
                terminals += 1;
            }
            let _ = current_attempt_id; // suppress unused
        }
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        Ok(RecoveryReport {
            interrupted_attempts: interrupted,
            requeued_jobs: requeued,
            terminal_jobs: terminals,
            schedules_reconciled: 0,
        })
    }

    /// Find all non-terminal descendants of a parent job recursively
    /// (children, grandchildren, etc.) via iterative BFS using the
    /// `parent_job_id` lineage column.
    async fn find_descendants(
        &self,
        parent_job_id: &JobId,
    ) -> Result<Vec<JobSummary>, JobStoreError> {
        let mut summaries = Vec::new();
        let mut queue: Vec<String> = vec![parent_job_id.as_str().to_string()];
        let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
        visited.insert(parent_job_id.as_str().to_string());
        while let Some(current) = queue.pop() {
            let rows = sqlx::query(
                r#"
                SELECT j.id, j.workspace_id, j.kind, j.priority, j.state,
                       j.attempt_count, j.current_attempt_id,
                       j.time_created, j.time_updated, j.schedule_id,
                       j.cancel_requested_at, j.target_kind, j.target_node_id
                FROM job j
                WHERE j.parent_job_id = ?
                ORDER BY j.time_created ASC, j.id ASC
                "#,
            )
            .bind(&current)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;

            for row in rows {
                let job_id: String = row.get("id");
                if !visited.insert(job_id.clone()) {
                    tracing::warn!(
                        root_job_id = %parent_job_id,
                        current_job_id = %current,
                        repeated_job_id = %job_id,
                        "bounded malformed job-lineage cycle while finding descendants"
                    );
                    continue;
                }
                let workspace_id: String = row.get("workspace_id");
                let kind: String = row.get("kind");
                let priority: String = row.get("priority");
                let state: String = row.get("state");
                let attempt_count: i64 = row.get("attempt_count");
                let current_attempt_id: Option<String> = row.get("current_attempt_id");
                let time_created: i64 = row.get("time_created");
                let time_updated: i64 = row.get("time_updated");
                let schedule_id: Option<String> = row.get("schedule_id");
                let cancel_requested_at: Option<i64> = row.get("cancel_requested_at");
                queue.push(job_id.clone());
                let state = JobState::from_str_lossy(&state);
                if !state.is_terminal() {
                    let target_kind: Option<String> = row.get("target_kind");
                    let target_node_id: Option<String> = row.get("target_node_id");
                    summaries.push(JobSummary {
                        job_id: JobId::new_unchecked(job_id),
                        workspace_id: WorkspaceId::new_unchecked(workspace_id),
                        kind: JobKind::from_str_lossy(&kind),
                        priority: priority_from_str(&priority),
                        state,
                        attempt_count: u32_from_i64(attempt_count)?,
                        current_attempt_id: current_attempt_id.map(AttemptId::new_unchecked),
                        created_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_created)
                            .unwrap_or_else(Utc::now),
                        updated_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_updated)
                            .unwrap_or_else(Utc::now),
                        schedule_id: schedule_id.map(crate::jobs::ScheduleId::new_unchecked),
                        cancel_requested_at: cancel_requested_at
                            .and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
                        target_node_id: target_from_parts(
                            target_kind.as_deref(),
                            target_node_id.as_deref(),
                        )
                        .eggwork_node_id()
                        .map(str::to_owned),
                    });
                }
            }
        }
        summaries.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.job_id.as_str().cmp(right.job_id.as_str()))
        });
        Ok(summaries)
    }

    /// Cancel all non-terminal descendants of a parent job.
    async fn cancel_descendants(
        &self,
        parent_job_id: &JobId,
        reason: CancelReason,
    ) -> Result<u32, JobStoreError> {
        // The recursive CTE and update run in one transaction. This avoids a
        // snapshot-then-loop race and keeps high-fanout cancellation to one
        // database operation.
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        let now = Utc::now();
        let result = sqlx::query(
            r#"
            WITH RECURSIVE descendants(id, path) AS (
                SELECT id, ',' || id || ','
                FROM job
                WHERE parent_job_id = ?
                UNION ALL
                SELECT child.id, descendants.path || child.id || ','
                FROM job child
                JOIN descendants ON child.parent_job_id = descendants.id
                WHERE instr(descendants.path, ',' || child.id || ',') = 0
            )
            UPDATE job
            SET state = CASE WHEN state = 'running' THEN state ELSE 'cancelled' END,
                cancel_requested_at = ?,
                cancel_reason = ?,
                time_updated = ?,
                time_terminal = CASE WHEN state = 'running' THEN time_terminal ELSE ? END
            WHERE id IN (SELECT id FROM descendants)
              AND state IN ('scheduled', 'queued', 'blocked', 'running')
            "#,
        )
        .bind(parent_job_id.as_str())
        .bind(now.timestamp_millis())
        .bind(&reason.reason)
        .bind(now.timestamp_millis())
        .bind(now.timestamp_millis())
        .execute(&mut *tx)
        .await
        .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        tx.commit()
            .await
            .map_err(|e| JobStoreError::Storage(StorageError::Database(e.to_string())))?;
        u32::try_from(result.rows_affected())
            .map_err(|_| JobStoreError::InvalidPayload("too many cancelled descendants".into()))
    }
}

// ── Row helpers ───────────────────────────────────────────────────────────

fn row_to_job(row: &sqlx::sqlite::SqliteRow) -> Result<JobRecord, JobStoreError> {
    let id: String = row.get("id");
    let workspace_id: String = row.get("workspace_id");
    let session_id: Option<String> = row.get("session_id");
    let turn_id: Option<String> = row.get("turn_id");
    let kind_str: String = row.get("kind");
    let source_json: String = row.get("source_json");
    let priority_str: String = row.get("priority");
    let payload_json: String = row.get("payload_json");
    let resource_json: String = row.get("resource_json");
    let retry_json: String = row.get("retry_json");
    let idempotency_str: String = row.get("idempotency");
    let state_str: String = row.get("state");
    let current_attempt_id: Option<String> = row.get("current_attempt_id");
    let attempt_count: i64 = row.get("attempt_count");
    let not_before_ms: Option<i64> = row.get("not_before");
    let deadline_ms: Option<i64> = row.get("deadline");
    let schedule_id: Option<String> = row.get("schedule_id");
    let time_created: i64 = row.get("time_created");
    let time_updated: i64 = row.get("time_updated");
    let time_terminal: Option<i64> = row.get("time_terminal");
    let cancel_requested_at: Option<i64> = row.get("cancel_requested_at");
    let cancel_reason: Option<String> = row.get("cancel_reason");
    let labels_json: String = row
        .try_get::<String, _>("labels_json")
        .unwrap_or_else(|_| "{}".to_string());
    let source: JobSource = deserialize_source(&source_json)?;
    let payload: JobPayload = deserialize_payload(&payload_json)?;
    let resource_request: ResourceRequest = deserialize_resources(&resource_json)?;
    let retry_policy: RetryPolicy = deserialize_retry(&retry_json)?;
    let timeout_ms: Option<i64> = row.get("timeout_ms");
    let idempotency = match idempotency_str.as_str() {
        "read_only" => IdempotencyClass::ReadOnly,
        "safe_repeat" => IdempotencyClass::SafeRepeat,
        "conditional" => IdempotencyClass::Conditional,
        "non_idempotent" => IdempotencyClass::NonIdempotent,
        "destructive" => IdempotencyClass::Destructive,
        _ => IdempotencyClass::NonIdempotent,
    };
    let labels: HashMap<String, String> = serde_json::from_str(&labels_json)
        .map_err(|e| JobStoreError::Serialization(e.to_string()))?;
    let depends_on: Vec<JobId> = row
        .try_get::<Option<String>, _>("depends_on_csv")
        .unwrap_or(None)
        .map(|csv| {
            csv.split(',')
                .filter(|s| !s.is_empty())
                .map(JobId::new_unchecked)
                .collect()
        })
        .unwrap_or_default();
    Ok(JobRecord {
        job_id: JobId::new_unchecked(id),
        workspace_id: WorkspaceId::new_unchecked(workspace_id),
        session_id,
        turn_id,
        kind: JobKind::from_str_lossy(&kind_str),
        source,
        priority: priority_from_str(&priority_str),
        payload,
        resource_request,
        timeout: timeout_ms
            .map(|ms| {
                u64::try_from(ms)
                    .map(std::time::Duration::from_millis)
                    .map_err(|_| {
                        JobStoreError::Storage(StorageError::Database(
                            "negative job timeout".to_string(),
                        ))
                    })
            })
            .transpose()?,
        retry_policy,
        idempotency,
        state: JobState::from_str_lossy(&state_str),
        current_attempt_id: current_attempt_id.map(AttemptId::new_unchecked),
        attempt_count: u32_from_i64(attempt_count)?,
        not_before: not_before_ms.and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
        deadline: deadline_ms.and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
        schedule_id: schedule_id.map(crate::jobs::ScheduleId::new_unchecked),
        created_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_created)
            .unwrap_or_else(Utc::now),
        updated_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_updated)
            .unwrap_or_else(Utc::now),
        terminal_at: time_terminal.and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
        cancel_requested_at: cancel_requested_at
            .and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
        cancel_reason,
        depends_on,
        parent_job_id: row
            .try_get::<Option<String>, _>("parent_job_id")
            .unwrap_or(None)
            .map(JobId::new_unchecked),
        parent_attempt_id: row
            .try_get::<Option<String>, _>("parent_attempt_id")
            .unwrap_or(None)
            .map(AttemptId::new_unchecked),
        parent_call_id: row
            .try_get::<Option<String>, _>("parent_call_id")
            .unwrap_or(None),
        parent_program_id: row
            .try_get::<Option<String>, _>("parent_program_id")
            .unwrap_or(None),
        parent_instruction_sequence: row
            .try_get::<Option<i64>, _>("parent_instruction_sequence")
            .unwrap_or(None)
            .map(|v| v as u32),
        relation_kind: row
            .try_get::<Option<String>, _>("relation_kind")
            .unwrap_or(None),
        target: target_from_parts(
            row.try_get::<Option<String>, _>("target_kind")
                .unwrap_or(None)
                .as_deref(),
            row.try_get::<Option<String>, _>("target_node_id")
                .unwrap_or(None)
                .as_deref(),
        ),
        labels,
    })
}

fn row_to_attempt(row: &sqlx::sqlite::SqliteRow) -> Result<JobAttempt, JobStoreError> {
    let id: String = row.get("id");
    let job_id: String = row.get("job_id");
    let sequence: i64 = row.get("sequence");
    let state_str: String = row.get("state");
    let daemon_generation: String = row.get("daemon_generation");
    let executor: Option<String> = row.get("executor");
    let run_id: Option<String> = row.get("run_id");
    let heartbeat_at: Option<i64> = row.get("heartbeat_at");
    let time_started: Option<i64> = row.get("time_started");
    let time_completed: Option<i64> = row.get("time_completed");
    let error_json: Option<String> = row.get("error_json");
    let time_created: i64 = row.get("time_created");
    let time_updated: i64 = row.get("time_updated");
    let remote_handle_json: Option<String> = row
        .try_get::<Option<String>, _>("remote_handle_json")
        .unwrap_or(None);
    let remote_handle: Option<RemoteExecutionHandle> = match remote_handle_json {
        Some(json) if !json.is_empty() => Some(
            serde_json::from_str(&json).map_err(|e| JobStoreError::Serialization(e.to_string()))?,
        ),
        _ => None,
    };
    Ok(JobAttempt {
        attempt_id: AttemptId::new_unchecked(id),
        job_id: JobId::new_unchecked(job_id),
        sequence: u32_from_i64(sequence)?,
        state: AttemptState::from_str_lossy(&state_str),
        daemon_generation: DaemonGeneration::new_unchecked(daemon_generation),
        executor,
        run_id: run_id.map(crate::run_store::RunId),
        heartbeat_at: heartbeat_at.and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
        started_at: time_started.and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
        completed_at: time_completed.and_then(chrono::DateTime::<Utc>::from_timestamp_millis),
        error: deserialize_error(error_json)?,
        created_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_created)
            .unwrap_or_else(Utc::now),
        updated_at: chrono::DateTime::<Utc>::from_timestamp_millis(time_updated)
            .unwrap_or_else(Utc::now),
        remote_handle,
        source_subject: row
            .try_get::<Option<String>, _>("source_subject_json")
            .unwrap_or(None)
            .map(|json| {
                serde_json::from_str(&json).map_err(|e| JobStoreError::Serialization(e.to_string()))
            })
            .transpose()?,
    })
}

#[cfg(test)]
mod source_subject_tests {
    use super::*;
    use crate::jobs::{
        ExecutionSubjectKind, ExecutionSubjectRevision, ExecutionSubjectSealKind,
        ExecutionSubjectState,
    };
    use std::sync::Arc;

    fn test_job() -> NewJob {
        NewJob {
            workspace_id: WorkspaceId::new_unchecked("ws-test"),
            session_id: None,
            turn_id: None,
            kind: JobKind::Build,
            source: crate::jobs::JobSource::Interactive,
            priority: crate::jobs::JobPriority::Normal,
            payload: crate::jobs::JobPayload::Maintenance {
                task: "subject-test".into(),
            },
            resource_request: crate::jobs::ResourceRequest::default(),
            timeout: None,
            retry_policy: crate::jobs::RetryPolicy::default(),
            idempotency: crate::jobs::IdempotencyClass::ReadOnly,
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
            target: crate::jobs::ExecutionTarget::Local,
        }
    }

    fn start_provenance() -> ExecutionSubjectProvenance {
        ExecutionSubjectProvenance {
            schema_version: 1,
            captured: Some(ExecutionSubjectRevision {
                schema_version: 1,
                subject_kind: ExecutionSubjectKind::Git,
                repository_identity: "codegg-workspace:ws-test".into(),
                revision: "a".repeat(40),
                state: ExecutionSubjectState::Clean,
                dirty_digest: None,
                // Historical v1 shape: no Eggplan-compatible digest. The
                // store must keep accepting it.
                eggplan_dirty_digest: None,
            }),
            sealed: None,
            disposition: ExecutionSubjectDisposition::Started,
            seal_kind: ExecutionSubjectSealKind::LiveExecutionEnd,
            unavailable_reason: None,
            materialization: None,
        }
    }

    #[tokio::test]
    async fn in_memory_invalid_job_completion_leaves_attempt_and_job_unchanged() {
        let store = InMemoryJobStore::new();
        let job = store.create_job(test_job()).await.unwrap();
        let attempt = store
            .begin_attempt(
                &job.job_id,
                &crate::jobs::DaemonGeneration::new_unchecked("generation"),
            )
            .await
            .unwrap();
        store
            .mark_attempt_running(&attempt.attempt_id)
            .await
            .unwrap();
        {
            let mut guard = store.inner.lock().await;
            guard.jobs.get_mut(&job.job_id).unwrap().state = JobState::Completed;
        }
        let job_before = store.get_job(&job.job_id).await.unwrap().unwrap();
        let attempts_before = store.list_attempts(&job.job_id).await.unwrap();

        let error = store
            .finish_attempt(AttemptCompletion {
                attempt_id: attempt.attempt_id,
                state: AttemptState::Completed,
                error: None,
                run_id: None,
            })
            .await
            .expect_err("a stale job completion must be rejected");
        assert!(matches!(
            error,
            JobStoreError::InvalidTransition {
                from: JobState::Completed,
                to: JobState::Completed,
                ..
            }
        ));
        assert_eq!(store.get_job(&job.job_id).await.unwrap(), Some(job_before));
        assert_eq!(
            store.list_attempts(&job.job_id).await.unwrap(),
            attempts_before
        );
    }

    #[tokio::test]
    async fn sqlite_invalid_job_completion_leaves_attempt_and_job_unchanged() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::session::schema::migrate(&pool).await.unwrap();
        let store = SqliteJobStore::new(pool);
        let job = store.create_job(test_job()).await.unwrap();
        let attempt = store
            .begin_attempt(
                &job.job_id,
                &crate::jobs::DaemonGeneration::new_unchecked("generation"),
            )
            .await
            .unwrap();
        store
            .mark_attempt_running(&attempt.attempt_id)
            .await
            .unwrap();
        sqlx::query("UPDATE job SET state = 'completed' WHERE id = ?")
            .bind(job.job_id.as_str())
            .execute(&store.pool)
            .await
            .unwrap();
        let job_before = store.get_job(&job.job_id).await.unwrap().unwrap();
        let attempts_before = store.list_attempts(&job.job_id).await.unwrap();

        let error = store
            .finish_attempt(AttemptCompletion {
                attempt_id: attempt.attempt_id,
                state: AttemptState::Completed,
                error: None,
                run_id: None,
            })
            .await
            .expect_err("a stale job completion must be rejected");
        assert!(matches!(
            error,
            JobStoreError::InvalidTransition {
                from: JobState::Completed,
                to: JobState::Completed,
                ..
            }
        ));
        assert_eq!(store.get_job(&job.job_id).await.unwrap(), Some(job_before));
        assert_eq!(
            store.list_attempts(&job.job_id).await.unwrap(),
            attempts_before
        );
    }

    #[tokio::test]
    async fn in_memory_attempt_subject_is_attempt_scoped_and_terminally_immutable() {
        let store = InMemoryJobStore::new();
        let job = store.create_job(test_job()).await.unwrap();
        let generation = crate::jobs::DaemonGeneration::new_unchecked("generation");
        let attempt = store.begin_attempt(&job.job_id, &generation).await.unwrap();
        let started = start_provenance();
        store
            .set_attempt_source_subject_started(&attempt.attempt_id, &started)
            .await
            .unwrap();
        let mut sealed = started.clone();
        sealed.sealed = started.captured.clone();
        sealed.disposition = ExecutionSubjectDisposition::Stable;
        store
            .seal_attempt_source_subject(&attempt.attempt_id, &sealed)
            .await
            .unwrap();
        assert_eq!(
            store.list_attempts(&job.job_id).await.unwrap()[0].source_subject,
            Some(sealed.clone())
        );
        assert!(store
            .seal_attempt_source_subject(&attempt.attempt_id, &sealed)
            .await
            .is_err());
    }
    #[tokio::test]
    async fn sqlite_v67_round_trips_attempt_subject() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::session::schema::migrate(&pool).await.unwrap();
        let store = SqliteJobStore::new(pool);
        let job = store.create_job(test_job()).await.unwrap();
        let attempt = store
            .begin_attempt(
                &job.job_id,
                &crate::jobs::DaemonGeneration::new_unchecked("gen"),
            )
            .await
            .unwrap();
        let started = start_provenance();
        store
            .set_attempt_source_subject_started(&attempt.attempt_id, &started)
            .await
            .unwrap();
        let mut sealed = started.clone();
        sealed.sealed = started.captured.clone();
        sealed.disposition = ExecutionSubjectDisposition::Stable;
        store
            .seal_attempt_source_subject(&attempt.attempt_id, &sealed)
            .await
            .unwrap();
        assert_eq!(
            store.list_attempts(&job.job_id).await.unwrap()[0].source_subject,
            Some(sealed.clone())
        );
        assert!(store
            .seal_attempt_source_subject(&attempt.attempt_id, &sealed)
            .await
            .is_err());
    }

    /// The `source_subject_json` roundtrip preserves the nested v2
    /// Eggplan-compatible digest, so daemon restart keeps bound dirty
    /// evidence translatable.
    #[tokio::test]
    async fn sqlite_round_trips_v2_eggplan_digest() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::session::schema::migrate(&pool).await.unwrap();
        let store = SqliteJobStore::new(pool);
        let job = store.create_job(test_job()).await.unwrap();
        let attempt = store
            .begin_attempt(
                &job.job_id,
                &crate::jobs::DaemonGeneration::new_unchecked("gen"),
            )
            .await
            .unwrap();
        let revision = ExecutionSubjectRevision {
            schema_version: ExecutionSubjectRevision::SCHEMA_VERSION,
            subject_kind: ExecutionSubjectKind::Git,
            repository_identity: "codegg-workspace:ws-test".into(),
            revision: "a".repeat(40),
            state: ExecutionSubjectState::Dirty,
            dirty_digest: Some("b".repeat(64)),
            eggplan_dirty_digest: Some(format!("sha256:{}", "c".repeat(64))),
        };
        assert!(revision.validate());
        let started = ExecutionSubjectProvenance {
            schema_version: 1,
            captured: Some(revision.clone()),
            sealed: None,
            disposition: crate::jobs::ExecutionSubjectDisposition::Started,
            seal_kind: ExecutionSubjectSealKind::LiveExecutionEnd,
            unavailable_reason: None,
            materialization: None,
        };
        store
            .set_attempt_source_subject_started(&attempt.attempt_id, &started)
            .await
            .unwrap();
        let sealed = ExecutionSubjectProvenance {
            sealed: Some(revision.clone()),
            disposition: crate::jobs::ExecutionSubjectDisposition::Stable,
            ..started.clone()
        };
        store
            .seal_attempt_source_subject(&attempt.attempt_id, &sealed)
            .await
            .unwrap();
        let loaded = store.list_attempts(&job.job_id).await.unwrap()[0]
            .source_subject
            .clone()
            .unwrap();
        assert_eq!(loaded, sealed);
        assert_eq!(
            loaded.sealed.as_ref().unwrap().eggplan_dirty_digest,
            Some(format!("sha256:{}", "c".repeat(64)))
        );
    }

    #[tokio::test]
    async fn sqlite_recovery_reports_forced_writer_lock_as_storage_failure() {
        use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
        use std::time::Duration;

        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("jobs.sqlite");
        let connect = || {
            SqliteConnectOptions::new()
                .filename(&database)
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal)
                .busy_timeout(Duration::from_millis(25))
        };
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(connect())
            .await
            .unwrap();
        crate::session::schema::migrate(&pool).await.unwrap();
        let store = SqliteJobStore::new(pool);
        let job = store.create_job(test_job()).await.unwrap();
        store
            .begin_attempt(
                &job.job_id,
                &crate::jobs::DaemonGeneration::new_unchecked("prior-generation"),
            )
            .await
            .unwrap();

        let lock_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(connect())
            .await
            .unwrap();
        let mut lock_connection = lock_pool.acquire().await.unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *lock_connection)
            .await
            .unwrap();

        let error = store
            .recover_generation(
                &crate::jobs::DaemonGeneration::new_unchecked("recovery-generation"),
                &RecoveryPolicy::default(),
            )
            .await
            .expect_err("recovery must preserve forced SQLite writer contention");
        let JobStoreError::Storage(crate::error::StorageError::Database(message)) = error else {
            panic!("expected typed storage failure, got {error:?}");
        };
        let message = message.to_ascii_lowercase();
        assert!(
            message.contains("locked") || message.contains("busy"),
            "forced writer contention must remain identifiable, got: {message}"
        );

        sqlx::query("ROLLBACK")
            .execute(&mut *lock_connection)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn sqlite_recovery_waits_for_an_existing_writer_before_reading_rows() {
        use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
        use std::time::Duration;

        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("jobs.sqlite");
        let connect = || {
            SqliteConnectOptions::new()
                .filename(&database)
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal)
                .busy_timeout(Duration::from_secs(2))
        };
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(connect())
            .await
            .unwrap();
        crate::session::schema::migrate(&pool).await.unwrap();
        let store = Arc::new(SqliteJobStore::new(pool));
        let job = store.create_job(test_job()).await.unwrap();
        store
            .begin_attempt(
                &job.job_id,
                &crate::jobs::DaemonGeneration::new_unchecked("prior-generation"),
            )
            .await
            .unwrap();

        let lock_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(connect())
            .await
            .unwrap();
        let mut lock_connection = lock_pool.acquire().await.unwrap();
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *lock_connection)
            .await
            .unwrap();

        let recovery_store = store.clone();
        let recovery = tokio::spawn(async move {
            recovery_store
                .recover_generation(
                    &crate::jobs::DaemonGeneration::new_unchecked("recovery-generation"),
                    &RecoveryPolicy::default(),
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !recovery.is_finished(),
            "recovery should wait for the active writer before reading its snapshot"
        );
        sqlx::query("ROLLBACK")
            .execute(&mut *lock_connection)
            .await
            .unwrap();

        let report = recovery
            .await
            .unwrap()
            .expect("recovery after writer release");
        assert_eq!(report.interrupted_attempts, 1);
    }
}
